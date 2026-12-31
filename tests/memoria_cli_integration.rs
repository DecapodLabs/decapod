use decapod::core::bounded_process::BoundedCommand;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(p) = Path::new(cargo_bin).canonicalize() {
        return p;
    }
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let p = Path::new(&runfiles_dir).join("_main").join("decapod");
        if p.exists() {
            return p;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
    {
        let p = parent.join("decapod");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from(cargo_bin)
}

fn run_decapod(dir: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> std::process::Output {
    let exe = resolve_decapod_bin();
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir)
        .env_remove("MEMORIA_STORE")
        .env_remove("MEMORIA_BIN")
        .env_remove("DECAPOD_MEMORIA_BIN")
        .args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.bounded_output(Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("decapod {args:?} failed to finish: {e}"))
}

fn init_git_repo(dir: &Path) {
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "Test Agent"][..],
        &["config", "user.email", "test@decapodlabs.local"][..],
        &["config", "commit.gpgsign", "false"][..],
        &["commit", "--allow-empty", "-m", "initial"][..],
    ] {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git invocation");
        if !out.status.success() && args[0] == "init" {
            let fallback = Command::new("git")
                .current_dir(dir)
                .args(["init"])
                .output()
                .expect("git init fallback");
            assert!(fallback.status.success(), "git init fallback failed");
        } else {
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn system_version_text_and_json_expose_embedded_memoria_core_without_mutating_state() {
    let tmp = TempDir::new().unwrap();
    let expected_core = decapod::core::memoria_cli::embedded_memoria_core_version();

    // Text output keeps exact backwards-compatible line 1 and reports embedded memoria-core.
    let text_out = run_decapod(tmp.path(), &["system", "version"], &[]);
    assert!(
        text_out.status.success(),
        "system version text failed: {}",
        String::from_utf8_lossy(&text_out.stderr)
    );
    assert!(text_out.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&text_out.stdout);
    assert!(
        stdout.starts_with(&format!("Decapod version: {}\n", env!("CARGO_PKG_VERSION"))),
        "unexpected text header: {stdout}"
    );
    assert!(
        stdout.contains(&format!("Embedded Memoria core: {expected_core}")),
        "missing embedded memoria-core version in text output: {stdout}"
    );

    // JSON output reports decapod version, memoria_core_version, and memoria metadata.
    let json_out = run_decapod(tmp.path(), &["system", "version", "--format", "json"], &[]);
    assert!(
        json_out.status.success(),
        "system version json failed: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    assert!(json_out.stderr.is_empty());
    let payload: Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    assert_eq!(payload["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(payload["memoria_core_version"], expected_core);
    assert_eq!(payload["memoria_core"]["crate"], "memoria-core");
    assert_eq!(payload["memoria_core"]["decapod_dependency"], false);
    assert_eq!(payload["memoria"]["cli_entrypoint"], "decapod memoria");

    // Confirm zero state mutation inside an empty directory.
    assert!(!tmp.path().join(".decapod").exists());
}

#[test]
fn capabilities_json_exposes_embedded_memoria_version_and_subsystem() {
    let tmp = TempDir::new().unwrap();
    let expected_core = decapod::core::memoria_cli::embedded_memoria_core_version();

    let out = run_decapod(tmp.path(), &["capabilities", "--format", "json"], &[]);
    assert!(
        out.status.success(),
        "capabilities --format json failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(report["memoria_core_version"], expected_core);
    assert_eq!(report["memoria"]["crate_name"], "memoria-core");
    assert_eq!(report["memoria"]["crate_version"], expected_core);
    assert_eq!(report["memoria"]["cli_entrypoint"], "decapod memoria");
    assert!(
        report["subsystems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "memoria"),
        "missing memoria subsystem in capabilities report"
    );
}

#[test]
fn memoria_discovery_commands_work_offline_without_repo_or_standalone_binary() {
    let tmp = TempDir::new().unwrap();
    let empty_bin_dir = tmp.path().join("empty-path");
    std::fs::create_dir_all(&empty_bin_dir).unwrap();
    let empty_path = empty_bin_dir.to_string_lossy().to_string();
    let env_override = [("PATH", empty_path.as_str())];

    let ver = run_decapod(tmp.path(), &["memoria", "version"], &env_override);
    assert!(ver.status.success());
    let ver_json: Value = serde_json::from_slice(&ver.stdout).unwrap();
    assert_eq!(ver_json["schema_version"], "decapod.memoria-version.v1");
    assert_eq!(ver_json["memoria"]["standalone_cli_available"], false);
    assert_eq!(ver_json["decapod_required_for_core"], false);

    let disc = run_decapod(tmp.path(), &["memoria", "discover"], &env_override);
    assert!(disc.status.success());
    let disc_json: Value = serde_json::from_slice(&disc.stdout).unwrap();
    assert_eq!(disc_json["embedded_in_decapod"], true);
    assert_eq!(disc_json["version"], 2);
    assert_eq!(disc_json["max_datagram_bytes"], 256);

    let schema = run_decapod(tmp.path(), &["memoria", "schema"], &env_override);
    assert!(schema.status.success());
    let schema_json: Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(schema_json["dimension_count"], 14);
}

#[test]
fn memoria_repo_store_lifecycle_works_without_standalone_memoria_binary() {
    let tmp = TempDir::new().unwrap();
    init_git_repo(tmp.path());

    let init = run_decapod(tmp.path(), &["memoria", "init"], &[]);
    assert!(
        init.status.success(),
        "memoria init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let init_json: Value = serde_json::from_slice(&init.stdout).unwrap();
    assert_eq!(init_json["status"], "ok");
    assert_eq!(init_json["mode"], "repo_memoria");

    let rem = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "remember",
            "--title",
            "Darkmatter Bundle Contract",
            "--content",
            "Darkmatter bundles Decapod which embeds memoria-core for offline knowledge recall",
            "--scope",
            "architecture",
            "--tags",
            "darkmatter,memoria",
        ],
        &[],
    );
    assert!(
        rem.status.success(),
        "memoria remember failed: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let rem_json: Value = serde_json::from_slice(&rem.stdout).unwrap();
    assert_eq!(rem_json["status"], "ok");
    assert_eq!(rem_json["mode"], "repo_memoria");

    let status = run_decapod(tmp.path(), &["memoria", "status"], &[]);
    assert!(status.status.success());
    let status_json: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status_json["active_entry_count"], 1);

    let recall = run_decapod(tmp.path(), &["memoria", "recall", "Darkmatter"], &[]);
    assert!(recall.status.success());
    let recall_json: Value = serde_json::from_slice(&recall.stdout).unwrap();
    assert_eq!(recall_json["count"], 1);
    assert!(
        recall_json["results"][0]["content"]
            .as_str()
            .unwrap()
            .contains("memoria-core")
    );
}

#[test]
fn memoria_external_git_store_lifecycle_and_nested_git_rejection() {
    let tmp = TempDir::new().unwrap();
    let ext_store = tmp.path().join("personal-memoria");
    let store_str = ext_store.to_string_lossy().to_string();

    let init = run_decapod(tmp.path(), &["memoria", "--store", &store_str, "init"], &[]);
    assert!(
        init.status.success(),
        "external memoria init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let rem = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "remember",
            "--store",
            &store_str,
            "--title",
            "Glacier Note",
            "--content",
            "Embedded memoria-core captures valid v2 datagrams without external memoria CLI",
            "--tags",
            "glacier,embedded",
        ],
        &[],
    );
    assert!(
        rem.status.success(),
        "external memoria remember failed: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let rem_json: Value = serde_json::from_slice(&rem.stdout).unwrap();
    assert_eq!(rem_json["mode"], "git_native_store");
    assert_eq!(rem_json["node_id"], 1);

    let status = run_decapod(
        tmp.path(),
        &["memoria", "status", "--store", &store_str],
        &[],
    );
    assert!(status.status.success());
    let st_json: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(st_json["store"]["nodes"], 1);

    let recall = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "recall",
            "Glacier datagrams",
            "--store",
            &store_str,
        ],
        &[],
    );
    assert!(
        recall.status.success(),
        "external memoria recall failed: {}",
        String::from_utf8_lossy(&recall.stderr)
    );
    let rec_json: Value = serde_json::from_slice(&recall.stdout).unwrap();
    assert!(!rec_json["result"]["hits"].as_array().unwrap().is_empty());

    let search = run_decapod(
        tmp.path(),
        &["memoria", "search", "datagrams", "--store", &store_str],
        &[],
    );
    assert!(
        search.status.success(),
        "external memoria search failed: {}",
        String::from_utf8_lossy(&search.stderr)
    );
    let search_json: Value = serde_json::from_slice(&search.stdout).unwrap();
    assert!(
        !search_json["result"]["nodes"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Nested git store inside `.decapod/` must fail closed.
    let nested = tmp.path().join(".decapod").join("memoria");
    let nested_str = nested.to_string_lossy().to_string();
    let bad = run_decapod(
        tmp.path(),
        &["memoria", "init", "--store", &nested_str],
        &[],
    );
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("MEMORIA_NESTED_GIT_FORBIDDEN"),
        "expected MEMORIA_NESTED_GIT_FORBIDDEN, got: {stderr}"
    );
}

#[test]
#[cfg(unix)]
fn memoria_exec_rejects_missing_and_checkout_supplied_binaries() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    init_git_repo(tmp.path());

    // 1. Checkout-supplied fake `memoria` executable MUST be rejected fail-closed.
    let fake_bin = tmp.path().join("memoria");
    std::fs::write(
        &fake_bin,
        "#!/bin/sh\necho '{\"version\":2,\"max_datagram_bytes\":256}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let fake_str = fake_bin.to_string_lossy().to_string();

    let untrusted = run_decapod(
        tmp.path(),
        &["memoria", "exec", "--", "--version"],
        &[("DECAPOD_MEMORIA_BIN", fake_str.as_str())],
    );
    assert!(!untrusted.status.success());
    let stderr = String::from_utf8_lossy(&untrusted.stderr);
    assert!(
        stderr.contains("MEMORIA_CLI_UNTRUSTED_BINARY"),
        "expected MEMORIA_CLI_UNTRUSTED_BINARY, got: {stderr}"
    );

    // 2. Missing standalone binary outside checkout fails closed with MEMORIA_CLI_UNAVAILABLE.
    let missing = tmp.path().join("nonexistent-memoria");
    let missing_str = missing.to_string_lossy().to_string();
    let unavailable = run_decapod(
        tmp.path(),
        &["memoria", "exec", "--", "--version"],
        &[("DECAPOD_MEMORIA_BIN", missing_str.as_str())],
    );
    assert!(!unavailable.status.success());
    let stderr_missing = String::from_utf8_lossy(&unavailable.stderr);
    assert!(
        stderr_missing.contains("MEMORIA_CLI_UNAVAILABLE"),
        "expected MEMORIA_CLI_UNAVAILABLE, got: {stderr_missing}"
    );
}

fn write_sidecar_config(repo_dir: &Path, sidecar_path: &Path, remote_url: Option<&str>) {
    std::fs::create_dir_all(repo_dir.join(".decapod")).unwrap();
    let mut toml_body = format!(
        "[repo]\nbackend = \"local\"\n\n[state]\nbackend = \"sidecar\"\nlocal_path = {:?}\n",
        sidecar_path.display().to_string()
    );
    if let Some(url) = remote_url {
        toml_body.push_str(&format!("remote_url = {:?}\n", url));
    }
    std::fs::write(repo_dir.join(".decapod/config.toml"), toml_body).unwrap();
}

#[test]
fn memoria_sidecar_branchless_status_remember_search_recall_zero_sqlite() {
    let tmp = TempDir::new().unwrap();
    let project = tmp.path().join("project");
    let sidecar_dir = tmp.path().join("project.decapod");
    let personal_store = tmp.path().join("personal-memoria");
    std::fs::create_dir_all(&project).unwrap();
    init_git_repo(&project);
    write_sidecar_config(&project, &sidecar_dir, None);

    // 1. Separate personal store initialized via --store must remain isolated from project discovery.
    let p_str = personal_store.to_string_lossy().to_string();
    assert!(
        run_decapod(tmp.path(), &["memoria", "--store", &p_str, "init"], &[])
            .status
            .success()
    );
    assert!(
        run_decapod(
            tmp.path(),
            &[
                "memoria",
                "--store",
                &p_str,
                "remember",
                "--title",
                "Personal Secret Recipe",
                "--content",
                "PERSONAL_STORE_ONLY_CANARY_TOKEN_2843",
            ],
            &[],
        )
        .status
        .success()
    );

    // 2. Before sidecar exists: `status` reports SidecarAuthoritative + missing_sidecar,
    //    never LegacySqliteAuthoritative, and creates ZERO SQLite files.
    let missing_st = run_decapod(&project, &["memoria", "status"], &[]);
    assert!(
        missing_st.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&missing_st.stderr)
    );
    let missing_json: Value = serde_json::from_slice(&missing_st.stdout).unwrap();
    assert_eq!(missing_json["mode"], "sidecar_memoria");
    assert_eq!(missing_json["authoritative_writer"], "SidecarMemoria");
    assert_eq!(missing_json["stage"], "SidecarAuthoritative");
    assert_eq!(missing_json["sidecar_present"], false);
    assert_eq!(missing_json["knowledge_state"], "missing_sidecar");
    assert!(!project.join(".decapod/data/decapod.db").exists());
    assert!(!sidecar_dir.exists());

    // 3. Init sidecar -> branchless (zero refs/heads/main or refs/heads/master), empty state.
    let init_out = run_decapod(&project, &["memoria", "init"], &[]);
    assert!(
        init_out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json: Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(init_json["mode"], "sidecar_memoria");
    assert_eq!(init_json["authoritative_writer"], "SidecarMemoria");
    assert_eq!(init_json["stage"], "SidecarAuthoritative");

    // Verify sidecar is branchless (no refs/heads/main or refs/heads/master).
    let heads = Command::new("git")
        .arg("-C")
        .arg(&sidecar_dir)
        .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
        .output()
        .unwrap();
    assert!(heads.status.success());
    assert!(
        String::from_utf8_lossy(&heads.stdout).trim().is_empty(),
        "sidecar must remain branchless, found refs/heads: {}",
        String::from_utf8_lossy(&heads.stdout)
    );

    let empty_st = run_decapod(&project, &["memoria", "status"], &[]);
    assert!(empty_st.status.success());
    let empty_json: Value = serde_json::from_slice(&empty_st.stdout).unwrap();
    assert_eq!(empty_json["mode"], "sidecar_memoria");
    assert_eq!(empty_json["knowledge_state"], "empty");
    assert_eq!(empty_json["active_entry_count"], 0);

    // 4. Remember -> Status -> Search -> Recall round-trip on sidecar.
    let rem = run_decapod(
        &project,
        &[
            "memoria",
            "remember",
            "--title",
            "Sidecar Cutover Decision",
            "--content",
            "All project knowledge persists on refs/decapod/writers without decapod.db",
            "--scope",
            "architecture",
            "--tags",
            "sidecar,cutover",
            "--provenance",
            "doc:architecture-adr-2843",
        ],
        &[("DECAPOD_AGENT_ID", "agent-one")],
    );
    assert!(
        rem.status.success(),
        "remember failed: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let rem_json: Value = serde_json::from_slice(&rem.stdout).unwrap();
    assert_eq!(rem_json["mode"], "sidecar_memoria");
    assert_eq!(rem_json["authoritative_writer"], "SidecarMemoria");
    assert_eq!(rem_json["source_ref"], "refs/decapod/writers/agent-one");

    let pop_st = run_decapod(&project, &["memoria", "status"], &[]);
    assert!(pop_st.status.success());
    let pop_json: Value = serde_json::from_slice(&pop_st.stdout).unwrap();
    assert_eq!(pop_json["knowledge_state"], "populated");
    assert_eq!(pop_json["active_entry_count"], 1);
    assert_eq!(pop_json["writer_ref_count"], 1);

    let search = run_decapod(&project, &["memoria", "search", "cutover"], &[]);
    assert!(search.status.success());
    let search_json: Value = serde_json::from_slice(&search.stdout).unwrap();
    assert_eq!(search_json["mode"], "sidecar_memoria");
    assert_eq!(search_json["count"], 1);
    assert_eq!(
        search_json["results"][0]["title"],
        "Sidecar Cutover Decision"
    );

    let recall = run_decapod(
        &project,
        &["memoria", "recall", "refs/decapod/writers"],
        &[],
    );
    assert!(recall.status.success());
    let recall_json: Value = serde_json::from_slice(&recall.stdout).unwrap();
    assert_eq!(recall_json["mode"], "sidecar_memoria");
    assert_eq!(recall_json["count"], 1);
    assert_eq!(
        recall_json["results"][0]["authority_plane"],
        "advisory_memory"
    );

    // 5. Personal store canary MUST NOT appear in project discovery.
    let personal_leak = run_decapod(
        &project,
        &["memoria", "search", "PERSONAL_STORE_ONLY_CANARY_TOKEN_2843"],
        &[],
    );
    assert!(personal_leak.status.success());
    let leak_json: Value = serde_json::from_slice(&personal_leak.stdout).unwrap();
    assert_eq!(leak_json["count"], 0);

    // 6. Zero SQLite database created anywhere under .decapod/data/!
    assert!(!project.join(".decapod/data/decapod.db").exists());
}

#[test]
fn memoria_sidecar_multi_agent_remote_sync_and_distinct_states() {
    use decapod::core::sidecar_state::SidecarStateRepo;
    use decapod::core::state_backend::{AdvisoryKnowledgeInput, AdvisoryKnowledgeMetadata};

    let tmp = TempDir::new().unwrap();
    let sidecar_remote = tmp.path().join("sidecar-remote.git");
    std::fs::create_dir_all(&sidecar_remote).unwrap();
    let init_bare = Command::new("git")
        .current_dir(&sidecar_remote)
        .args(["init", "--bare"])
        .output()
        .unwrap();
    assert!(init_bare.status.success());
    let remote_url = sidecar_remote.display().to_string();

    let clone_a = tmp.path().join("clone-a");
    let clone_b = tmp.path().join("clone-b");
    let clone_fresh = tmp.path().join("clone-fresh");
    let sidecar_a = tmp.path().join("clone-a.decapod");
    let sidecar_b = tmp.path().join("clone-b.decapod");
    let sidecar_fresh = tmp.path().join("clone-fresh.decapod");

    for (dir, sc) in [
        (&clone_a, &sidecar_a),
        (&clone_b, &sidecar_b),
        (&clone_fresh, &sidecar_fresh),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        init_git_repo(dir);
        write_sidecar_config(dir, sc, Some(&remote_url));
    }

    // Agent Alpha contributes initial decision with cited source.
    let rem_a = run_decapod(
        &clone_a,
        &[
            "memoria",
            "remember",
            "--title",
            "Cache Invalidation Policy",
            "--content",
            "Use epoch-tagged cache keys across sidecar clones",
            "--provenance",
            "src/decapod/core/sidecar_state.rs",
            "--tags",
            "cache,decision",
        ],
        &[("DECAPOD_AGENT_ID", "agent-alpha")],
    );
    assert!(
        rem_a.status.success(),
        "agent-alpha remember failed: {}",
        String::from_utf8_lossy(&rem_a.stderr)
    );

    // Agent Beta initializes/syncs sidecar, recalls Alpha's decision, and contributes a correction.
    assert!(
        run_decapod(
            &clone_b,
            &["memoria", "init"],
            &[("DECAPOD_AGENT_ID", "agent-beta")]
        )
        .status
        .success()
    );
    let beta_recall = run_decapod(
        &clone_b,
        &["memoria", "recall", "epoch-tagged cache keys"],
        &[("DECAPOD_AGENT_ID", "agent-beta")],
    );
    assert!(beta_recall.status.success());
    let beta_json: Value = serde_json::from_slice(&beta_recall.stdout).unwrap();
    assert_eq!(beta_json["count"], 1);
    assert_eq!(beta_json["results"][0]["writer_id"], "agent-alpha");

    let rem_b = run_decapod(
        &clone_b,
        &[
            "memoria",
            "remember",
            "--title",
            "Cache Invalidation Correction",
            "--content",
            "Correction: bind cache keys to exact commit OID as well as epoch",
            "--provenance",
            "src/decapod/core/validation_history.rs",
            "--tags",
            "cache,correction",
        ],
        &[("DECAPOD_AGENT_ID", "agent-beta")],
    );
    assert!(rem_b.status.success());

    // Fresh Clone 3 syncs from remote and observes both agents' refs and notes.
    assert!(
        run_decapod(&clone_fresh, &["memoria", "init"], &[])
            .status
            .success()
    );
    let fresh_st = run_decapod(&clone_fresh, &["memoria", "status"], &[]);
    assert!(fresh_st.status.success());
    let fresh_st_json: Value = serde_json::from_slice(&fresh_st.stdout).unwrap();
    assert_eq!(fresh_st_json["knowledge_state"], "populated");
    assert_eq!(fresh_st_json["sync_state"], "synced");
    assert_eq!(fresh_st_json["active_entry_count"], 2);
    assert_eq!(fresh_st_json["writer_ref_count"], 2);

    // Distinct state: pending proposal MUST NOT become an accepted answer.
    let pending_repo = tmp.path().join("pending-proj");
    let pending_sc = tmp.path().join("pending-proj.decapod");
    std::fs::create_dir_all(&pending_repo).unwrap();
    init_git_repo(&pending_repo);
    write_sidecar_config(&pending_repo, &pending_sc, None);
    let sc_repo = SidecarStateRepo::init_or_open(&pending_sc, "pending-proj", true).unwrap();
    sc_repo
        .capture_advisory_with_metadata(
            &AdvisoryKnowledgeInput {
                writer_id: "agent-draft".to_string(),
                title: "Pending Unaccepted Proposal".to_string(),
                body: "PENDING_PROPOSAL_CANARY_2843 must not appear as accepted answer".to_string(),
                source: "proposal:draft-1".to_string(),
                tags: vec!["proposal".to_string()],
                edges: vec![],
                event_time_secs: 1_798_600_100,
            },
            &AdvisoryKnowledgeMetadata {
                id: Some("mem_pending_1".to_string()),
                scope: "repo".to_string(),
                merge_key: Some("mem_pending_1".to_string()),
                supersedes_id: None,
                status: "pending".to_string(),
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                claim_id: None,
            },
            false,
        )
        .unwrap();
    let pend_st = run_decapod(&pending_repo, &["memoria", "status"], &[]);
    assert!(pend_st.status.success());
    let pend_st_json: Value = serde_json::from_slice(&pend_st.stdout).unwrap();
    assert_eq!(pend_st_json["knowledge_state"], "pending");
    assert_eq!(pend_st_json["active_entry_count"], 0);
    assert_eq!(pend_st_json["pending_entry_count"], 1);

    let pend_recall = run_decapod(
        &pending_repo,
        &["memoria", "recall", "PENDING_PROPOSAL_CANARY_2843"],
        &[],
    );
    assert!(pend_recall.status.success());
    let pend_recall_json: Value = serde_json::from_slice(&pend_recall.stdout).unwrap();
    assert_eq!(pend_recall_json["count"], 0);
    assert_eq!(pend_recall_json["pending_entry_count"], 1);

    // Distinct state: inaccessible remote with NO local entries -> `inaccessible`.
    let inacc_repo = tmp.path().join("inacc-proj");
    let inacc_sc = tmp.path().join("inacc-proj.decapod");
    let dead_remote = tmp.path().join("nonexistent-remote.git");
    std::fs::create_dir_all(&inacc_repo).unwrap();
    init_git_repo(&inacc_repo);
    write_sidecar_config(
        &inacc_repo,
        &inacc_sc,
        Some(&dead_remote.display().to_string()),
    );
    let mut sc_inacc = SidecarStateRepo::init_or_open(&inacc_sc, "inacc-proj", true).unwrap();
    sc_inacc
        .attach_remote_url(&dead_remote.display().to_string())
        .unwrap();
    let inacc_st = run_decapod(&inacc_repo, &["memoria", "status"], &[]);
    assert!(inacc_st.status.success());
    let inacc_json: Value = serde_json::from_slice(&inacc_st.stdout).unwrap();
    assert_eq!(inacc_json["knowledge_state"], "inaccessible");
    assert_eq!(inacc_json["sync_state"], "inaccessible");
    assert!(inacc_json["remote_error"].is_string());

    // Distinct state: inaccessible remote WITH cached local entries -> `stale`.
    let mut sc_fresh = SidecarStateRepo::open(&sidecar_fresh).unwrap();
    sc_fresh
        .attach_remote_url(&dead_remote.display().to_string())
        .unwrap();
    let stale_st = run_decapod(&clone_fresh, &["memoria", "status"], &[]);
    assert!(stale_st.status.success());
    let stale_json: Value = serde_json::from_slice(&stale_st.stdout).unwrap();
    assert_eq!(stale_json["knowledge_state"], "stale");
    assert_eq!(stale_json["sync_state"], "inaccessible");
    assert_eq!(stale_json["stale"], true);
    assert!(stale_json["remote_error"].is_string());

    // Zero SQLite created across all repos!
    for dir in [&clone_a, &clone_b, &clone_fresh, &pending_repo, &inacc_repo] {
        assert!(!dir.join(".decapod/data/decapod.db").exists());
    }
}
