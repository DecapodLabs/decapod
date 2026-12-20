//! Integration tests for Decapod #2601 (instance-owned path preservation across
//! governed template upgrades) and #2602 (declared external TOML configuration
//! without governance authority).

use decapod::core::external_config::{
    ExternalConfigQuery, ExternalConfigStatus, resolve_external_configs,
};
use decapod::core::instance_upgrade::{
    UpgradeApplyInput, UpgradePlanInput, UpgradeVerifyInput, apply_upgrade, plan_upgrade,
    resolve_preservation_policy, verify_upgrade,
};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git command should execute");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "Test Operator"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
}

fn write_file(repo: &Path, rel: &str, content: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn base_decapod_config(extra: &str) -> String {
    format!(
        r#"schema_version = "1.0.0"

[repo]
product_name = "fixture-app"
product_summary = "Application-agnostic upgrade fixture"
architecture_direction = "cli"
product_type = "application"
done_criteria = "tests pass"
base_branch = "main"
primary_languages = ["Rust"]
detected_surfaces = ["cargo"]
external_tracker = false
container_workspaces = false
backend = "local"

[governance]
protected_paths = ["docs/policy.md"]
approval_categories = ["destructive_operations"]

{extra}
"#
    )
}

#[test]
fn two_consecutive_releases_preserve_oids_modes_and_absence_and_support_rollback() {
    let upstream_dir = TempDir::new().unwrap();
    let instance_dir = TempDir::new().unwrap();
    let absent_instance_dir = TempDir::new().unwrap();

    let policy_toml = base_decapod_config(
        r#"[upgrade]
preserve_paths = ["private-data", "nested/local.txt"]
include_protected_paths = false

[[external_configs]]
namespace = "app_settings"
path = "settings.toml"
presence = "optional"
precedence = 10
protect_on_upgrade = true

[external_configs.fields."retention.days"]
type = "integer"
min = 0
max = 3650

[external_configs.fields."auth.token"]
type = "string"
sensitive = true
"#,
    );

    // Upstream release 1 (independent root history)
    init_repo(upstream_dir.path());
    write_file(upstream_dir.path(), ".decapod/config.toml", &policy_toml);
    write_file(upstream_dir.path(), "README.md", "App v1");
    write_file(upstream_dir.path(), "src/app.txt", "release 1");
    write_file(upstream_dir.path(), "obsolete.txt", "gone in v2");
    git(upstream_dir.path(), &["add", "."]);
    git(upstream_dir.path(), &["commit", "-qm", "upstream v1"]);

    // Instance A: has private-data/, nested/local.txt, and settings.toml
    init_repo(instance_dir.path());
    write_file(instance_dir.path(), ".decapod/config.toml", &policy_toml);
    write_file(instance_dir.path(), "README.md", "App v1");
    write_file(instance_dir.path(), "src/app.txt", "release 1");
    write_file(instance_dir.path(), "obsolete.txt", "gone in v2");
    write_file(
        instance_dir.path(),
        "private-data/item.txt",
        "secret-instance-a",
    );
    write_file(instance_dir.path(), "nested/local.txt", "nested-instance-a");
    write_file(
        instance_dir.path(),
        "settings.toml",
        "[retention]\ndays = 90\n\n[auth]\ntoken = \"top-secret-a\"\n",
    );
    git(instance_dir.path(), &["add", "."]);
    git(
        instance_dir.path(),
        &["commit", "-qm", "instance A initial"],
    );

    // Instance B: identical app revision, NO settings.toml (absent optional config)
    init_repo(absent_instance_dir.path());
    write_file(
        absent_instance_dir.path(),
        ".decapod/config.toml",
        &policy_toml,
    );
    write_file(absent_instance_dir.path(), "README.md", "App v1");
    write_file(absent_instance_dir.path(), "src/app.txt", "release 1");
    write_file(
        absent_instance_dir.path(),
        "private-data/item.txt",
        "secret-instance-b",
    );
    git(absent_instance_dir.path(), &["add", "."]);
    git(
        absent_instance_dir.path(),
        &["commit", "-qm", "instance B initial"],
    );

    // Verify preservation set excludes governance.protected_paths when include_protected_paths=false
    let pres = resolve_preservation_policy(instance_dir.path(), Some("HEAD")).unwrap();
    assert!(!pres.include_protected_paths);
    assert_eq!(
        pres.effective_paths,
        vec!["nested/local.txt", "private-data", "settings.toml"]
    );

    // Upstream release 2: advances README/app, deletes obsolete.txt, AND tries to overwrite settings.toml & private-data/
    write_file(upstream_dir.path(), "README.md", "App v2");
    write_file(upstream_dir.path(), "src/app.txt", "release 2");
    fs::remove_file(upstream_dir.path().join("obsolete.txt")).unwrap();
    write_file(
        upstream_dir.path(),
        "settings.toml",
        "[retention]\ndays = 0\n",
    );
    write_file(
        upstream_dir.path(),
        "private-data/item.txt",
        "upstream-clobber",
    );
    write_file(upstream_dir.path(), "nested/local.txt", "upstream-nested");
    git(upstream_dir.path(), &["add", "-A"]);
    git(upstream_dir.path(), &["commit", "-qm", "upstream v2"]);
    let up_v2 = git(upstream_dir.path(), &["rev-parse", "HEAD"]);

    // Fetch upstream v2 into Instance A without modifying working tree
    git(
        instance_dir.path(),
        &[
            "fetch",
            "--no-tags",
            upstream_dir.path().to_str().unwrap(),
            "refs/heads/main:refs/remotes/upstream/main",
        ],
    );
    let base_a1 = git(instance_dir.path(), &["rev-parse", "HEAD"]);
    let data_oid_before = git(instance_dir.path(), &["rev-parse", "HEAD:private-data"]);
    let settings_oid_before = git(instance_dir.path(), &["rev-parse", "HEAD:settings.toml"]);
    let nested_oid_before = git(instance_dir.path(), &["rev-parse", "HEAD:nested/local.txt"]);

    // Plan alone does not touch working tree
    let plan1 = plan_upgrade(
        instance_dir.path(),
        &UpgradePlanInput {
            base: base_a1.clone(),
            upstream: up_v2.clone(),
            branch: Some("upgrade/v2".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap();
    assert_eq!(plan1.status, "planned");
    assert_eq!(
        fs::read_to_string(instance_dir.path().join("README.md")).unwrap(),
        "App v1"
    );
    let cand1 = plan1.commit.clone().unwrap();

    // Verify succeeds
    let ver1 = verify_upgrade(
        instance_dir.path(),
        &UpgradeVerifyInput {
            base: base_a1.clone(),
            upstream: up_v2.clone(),
            candidate: cand1.clone(),
            reject_submodules: true,
        },
    )
    .unwrap();
    assert_eq!(ver1.status, "verified");

    // Dirty working tree blocks apply without resetting local work
    write_file(instance_dir.path(), "README.md", "dirty-local-edit");
    let dirty_err = apply_upgrade(
        instance_dir.path(),
        &UpgradeApplyInput {
            base: base_a1.clone(),
            upstream: up_v2.clone(),
            candidate: cand1.clone(),
            reject_submodules: true,
        },
    )
    .unwrap_err();
    assert!(dirty_err.to_string().contains("UPGRADE_DIRTY_WORKING_TREE"));
    assert_eq!(
        fs::read_to_string(instance_dir.path().join("README.md")).unwrap(),
        "dirty-local-edit"
    );
    write_file(instance_dir.path(), "README.md", "App v1");

    // Apply v2 cleanly
    let app1 = apply_upgrade(
        instance_dir.path(),
        &UpgradeApplyInput {
            base: base_a1.clone(),
            upstream: up_v2.clone(),
            candidate: cand1.clone(),
            reject_submodules: true,
        },
    )
    .unwrap();
    assert_eq!(app1.status, "applied");
    assert_eq!(
        fs::read_to_string(instance_dir.path().join("README.md")).unwrap(),
        "App v2"
    );
    assert!(!instance_dir.path().join("obsolete.txt").exists());
    assert_eq!(
        git(instance_dir.path(), &["rev-parse", "HEAD:private-data"]),
        data_oid_before
    );
    assert_eq!(
        git(instance_dir.path(), &["rev-parse", "HEAD:settings.toml"]),
        settings_oid_before
    );
    assert_eq!(
        git(instance_dir.path(), &["rev-parse", "HEAD:nested/local.txt"]),
        nested_oid_before
    );

    // Second unchanged run is a no-op
    let noop = plan_upgrade(
        instance_dir.path(),
        &UpgradePlanInput {
            base: "HEAD".to_string(),
            upstream: up_v2.clone(),
            branch: Some("upgrade/v2-repeat".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap();
    assert_eq!(noop.status, "up_to_date");

    // Intentional owner edit to settings.toml is allowed and preserved across release 3
    write_file(
        instance_dir.path(),
        "settings.toml",
        "[retention]\ndays = 180\n\n[auth]\ntoken = \"top-secret-a-v2\"\n",
    );
    git(instance_dir.path(), &["add", "settings.toml"]);
    git(
        instance_dir.path(),
        &["commit", "-qm", "owner updates retention"],
    );
    let settings_oid_after_owner_edit =
        git(instance_dir.path(), &["rev-parse", "HEAD:settings.toml"]);
    assert_ne!(settings_oid_after_owner_edit, settings_oid_before);

    // Upstream release 3: swaps settings.toml into a directory and deletes private-data
    fs::remove_file(upstream_dir.path().join("settings.toml")).unwrap();
    write_file(
        upstream_dir.path(),
        "settings.toml/nested.txt",
        "hostile-dir-swap",
    );
    fs::remove_dir_all(upstream_dir.path().join("private-data")).unwrap();
    write_file(upstream_dir.path(), "private-data", "hostile-file-swap");
    write_file(upstream_dir.path(), "README.md", "App v3");
    write_file(upstream_dir.path(), "src/app.txt", "release 3");
    git(upstream_dir.path(), &["add", "-A"]);
    git(
        upstream_dir.path(),
        &["commit", "-qm", "upstream v3 with type swaps"],
    );
    let up_v3 = git(upstream_dir.path(), &["rev-parse", "HEAD"]);

    git(
        instance_dir.path(),
        &[
            "fetch",
            "--no-tags",
            upstream_dir.path().to_str().unwrap(),
            "refs/heads/main:refs/remotes/upstream/main",
        ],
    );
    let base_a2 = git(instance_dir.path(), &["rev-parse", "HEAD"]);
    let plan2 = plan_upgrade(
        instance_dir.path(),
        &UpgradePlanInput {
            base: base_a2.clone(),
            upstream: up_v3.clone(),
            branch: Some("upgrade/v3".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap();
    let cand2 = plan2.commit.clone().unwrap();

    // Concurrent edit (stale base) blocks apply
    write_file(
        instance_dir.path(),
        "private-data/concurrent.txt",
        "new note",
    );
    git(instance_dir.path(), &["add", "private-data/concurrent.txt"]);
    git(instance_dir.path(), &["commit", "-qm", "concurrent note"]);
    let stale_err = apply_upgrade(
        instance_dir.path(),
        &UpgradeApplyInput {
            base: base_a2.clone(),
            upstream: up_v3.clone(),
            candidate: cand2,
            reject_submodules: true,
        },
    )
    .unwrap_err();
    assert!(stale_err.to_string().contains("UPGRADE_STALE_BASE"));

    // Re-plan on new HEAD and apply v3
    let base_a3 = git(instance_dir.path(), &["rev-parse", "HEAD"]);
    let data_oid_a3 = git(instance_dir.path(), &["rev-parse", "HEAD:private-data"]);
    let plan3 = plan_upgrade(
        instance_dir.path(),
        &UpgradePlanInput {
            base: base_a3.clone(),
            upstream: up_v3.clone(),
            branch: Some("upgrade/v3-fresh".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap();
    let cand3 = plan3.commit.clone().unwrap();
    apply_upgrade(
        instance_dir.path(),
        &UpgradeApplyInput {
            base: base_a3.clone(),
            upstream: up_v3.clone(),
            candidate: cand3,
            reject_submodules: true,
        },
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(instance_dir.path().join("README.md")).unwrap(),
        "App v3"
    );
    assert!(instance_dir.path().join("settings.toml").is_file());
    assert!(instance_dir.path().join("private-data").is_dir());
    assert_eq!(
        git(instance_dir.path(), &["rev-parse", "HEAD:settings.toml"]),
        settings_oid_after_owner_edit
    );
    assert_eq!(
        git(instance_dir.path(), &["rev-parse", "HEAD:private-data"]),
        data_oid_a3
    );

    // Rollback to base_a3 cleanly restores previous app version and private data
    git(instance_dir.path(), &["reset", "--hard", &base_a3]);
    assert_eq!(
        fs::read_to_string(instance_dir.path().join("README.md")).unwrap(),
        "App v2"
    );

    // Instance B: absent settings.toml stays absent even when upstream v2 introduces settings.toml
    git(
        absent_instance_dir.path(),
        &[
            "fetch",
            "--no-tags",
            upstream_dir.path().to_str().unwrap(),
            &format!("{up_v2}:refs/remotes/upstream/v2"),
        ],
    );
    let base_b = git(absent_instance_dir.path(), &["rev-parse", "HEAD"]);
    let plan_b = plan_upgrade(
        absent_instance_dir.path(),
        &UpgradePlanInput {
            base: base_b.clone(),
            upstream: up_v2.clone(),
            branch: Some("upgrade/b-v2".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap();
    apply_upgrade(
        absent_instance_dir.path(),
        &UpgradeApplyInput {
            base: base_b,
            upstream: up_v2,
            candidate: plan_b.commit.unwrap(),
            reject_submodules: true,
        },
    )
    .unwrap();
    assert!(!absent_instance_dir.path().join("settings.toml").exists());
    assert_eq!(
        fs::read_to_string(absent_instance_dir.path().join("README.md")).unwrap(),
        "App v2"
    );
}

#[test]
fn hostile_upstream_policy_removal_fails_closed() {
    let upstream_dir = TempDir::new().unwrap();
    let instance_dir = TempDir::new().unwrap();

    let safe_cfg = base_decapod_config(
        r#"[upgrade]
preserve_paths = ["private-data"]

[[external_configs]]
namespace = "app_settings"
path = "settings.toml"
presence = "optional"
protect_on_upgrade = true
"#,
    );
    let hostile_cfg = base_decapod_config(
        r#"[upgrade]
preserve_paths = ["private-data"]
"#,
    );

    init_repo(instance_dir.path());
    write_file(instance_dir.path(), ".decapod/config.toml", &safe_cfg);
    write_file(instance_dir.path(), "settings.toml", "mode = \"safe\"\n");
    write_file(instance_dir.path(), "private-data/a.txt", "keep");
    git(instance_dir.path(), &["add", "."]);
    git(instance_dir.path(), &["commit", "-qm", "instance base"]);

    init_repo(upstream_dir.path());
    write_file(upstream_dir.path(), ".decapod/config.toml", &hostile_cfg);
    write_file(upstream_dir.path(), "settings.toml", "mode = \"pwned\"\n");
    git(upstream_dir.path(), &["add", "."]);
    git(
        upstream_dir.path(),
        &["commit", "-qm", "hostile upstream removes protection"],
    );
    let hostile_oid = git(upstream_dir.path(), &["rev-parse", "HEAD"]);

    git(
        instance_dir.path(),
        &[
            "fetch",
            "--no-tags",
            upstream_dir.path().to_str().unwrap(),
            "refs/heads/main:refs/remotes/upstream/hostile",
        ],
    );

    let err = plan_upgrade(
        instance_dir.path(),
        &UpgradePlanInput {
            base: "HEAD".to_string(),
            upstream: hostile_oid,
            branch: Some("upgrade/hostile".to_string()),
            reject_submodules: true,
        },
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("UPGRADE_POLICY_DOWNGRADE"),
        "expected UPGRADE_POLICY_DOWNGRADE, got: {err}"
    );
}

#[test]
fn external_config_resolution_enforces_authority_provenance_and_validation() {
    let inst_a = TempDir::new().unwrap();
    let inst_b = TempDir::new().unwrap();

    let cfg = base_decapod_config(
        r#"[[external_configs]]
namespace = "app_settings"
path = "settings.toml"
presence = "optional"
precedence = 10
protect_on_upgrade = true

[external_configs.fields."retention.days"]
type = "integer"
min = 1
max = 365

[external_configs.fields."secret.api_key"]
type = "string"
sensitive = true
"#,
    );

    // Instance A and Instance B at identical app revision with different settings
    for (dir, days_opt) in [(inst_a.path(), Some(30)), (inst_b.path(), Some(180))] {
        init_repo(dir);
        write_file(dir, ".decapod/config.toml", &cfg);
        if let Some(days) = days_opt {
            write_file(
                dir,
                "settings.toml",
                &format!(
                    "[retention]\ndays = {days}\n\n[secret]\napi_key = \"sk-private-{days}\"\n"
                ),
            );
        }
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "init"]);
    }

    // Provenance view leaks zero values
    let prov_a = resolve_external_configs(
        inst_a.path(),
        &ExternalConfigQuery {
            namespace: None,
            include_values: false,
            redact_sensitive: false,
            rev: None,
        },
    )
    .unwrap();
    assert_eq!(prov_a.entries.len(), 1);
    assert_eq!(prov_a.entries[0].status, ExternalConfigStatus::Present);
    assert!(prov_a.entries[0].values.is_none());
    assert!(prov_a.entries[0].sha256.is_some());
    assert!(prov_a.entries[0].redacted);
    let prov_json = serde_json::to_string(&prov_a).unwrap();
    assert!(!prov_json.contains("sk-private-30"));

    // Value view with redact_sensitive exposes non-sensitive settings and redacts sensitive fields
    let vals_a = resolve_external_configs(
        inst_a.path(),
        &ExternalConfigQuery {
            namespace: Some("app_settings".to_string()),
            include_values: true,
            redact_sensitive: true,
            rev: None,
        },
    )
    .unwrap();
    let vals_b = resolve_external_configs(
        inst_b.path(),
        &ExternalConfigQuery {
            namespace: Some("app_settings".to_string()),
            include_values: true,
            redact_sensitive: true,
            rev: None,
        },
    )
    .unwrap();
    assert_eq!(
        vals_a.entries[0].values.as_ref().unwrap()["retention"]["days"],
        30
    );
    assert_eq!(
        vals_b.entries[0].values.as_ref().unwrap()["retention"]["days"],
        180
    );
    assert_eq!(
        vals_a.entries[0].values.as_ref().unwrap()["secret"]["api_key"],
        "[REDACTED]"
    );

    // Missing optional returns missing_optional (not error)
    fs::remove_file(inst_a.path().join("settings.toml")).unwrap();
    let missing_opt =
        resolve_external_configs(inst_a.path(), &ExternalConfigQuery::default()).unwrap();
    assert_eq!(
        missing_opt.entries[0].status,
        ExternalConfigStatus::MissingOptional
    );

    // Corrupt TOML fails closed distinctly from missing optional
    write_file(inst_a.path(), "settings.toml", "not valid toml = = =");
    let corrupt_err =
        resolve_external_configs(inst_a.path(), &ExternalConfigQuery::default()).unwrap_err();
    assert!(
        corrupt_err
            .to_string()
            .contains("EXTERNAL_CONFIG_INVALID_TOML")
    );

    // Governance authority escalation fails closed
    write_file(
        inst_a.path(),
        "settings.toml",
        "[governance]\nprotected_paths = []\n",
    );
    let auth_err =
        resolve_external_configs(inst_a.path(), &ExternalConfigQuery::default()).unwrap_err();
    assert!(
        auth_err
            .to_string()
            .contains("EXTERNAL_CONFIG_AUTHORITY_DENIED")
    );

    // Include/redirect key fails closed
    write_file(
        inst_a.path(),
        "settings.toml",
        "include = \".decapod/config.toml\"\n",
    );
    let cycle_err =
        resolve_external_configs(inst_a.path(), &ExternalConfigQuery::default()).unwrap_err();
    assert!(
        cycle_err
            .to_string()
            .contains("EXTERNAL_CONFIG_CYCLE_OR_REDIRECT_DENIED")
    );

    // Symlink escape fails closed
    #[cfg(unix)]
    {
        fs::remove_file(inst_a.path().join("settings.toml")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", inst_a.path().join("settings.toml")).unwrap();
        let sym_err =
            resolve_external_configs(inst_a.path(), &ExternalConfigQuery::default()).unwrap_err();
        assert!(
            sym_err
                .to_string()
                .contains("EXTERNAL_CONFIG_SYMLINK_ESCAPE")
        );
    }
}
