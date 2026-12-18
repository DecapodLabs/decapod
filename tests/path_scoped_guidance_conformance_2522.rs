//! End-to-end conformance suite for DecapodLabs/decapod#2522:
//! Verify applicable path-scoped guidance through reads, proposed edits,
//! renames, observed edits, nested cwd, linked worktrees, version changes,
//! hostile paths, and context interruption/renewal using released CLI/RPC
//! and kernel interfaces (zero new runtime, zero host dependency).

use decapod::core::obligation_ledger::{
    CurrentDependencyRevision, DependencyProofBinding, DependentProofRecord, InvalidationReason,
    evaluate_dependent_proof_invalidation,
};
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{
    AddKnowledgeParams, EngineeringLessonRecord, KnowledgeConflictPolicy, LESSON_SCHEMA_VERSION,
    LessonProvenanceClass, VerificationRecipeRef, add_attested_knowledge,
    add_attested_superseding_knowledge, add_engineering_lesson, add_scoped_knowledge,
    admit_lesson_promotion, get_knowledge, knowledge_history,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const AGENT_S1: &str = "agent-guidance-s1";
const AGENT_S2: &str = "agent-guidance-s2";

fn scrub_env(cmd: &mut Command, home: &Path, xdg: &Path) {
    let remove_keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for k in remove_keys {
        cmd.env_remove(k);
    }
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg.join("config"))
        .env("XDG_DATA_HOME", xdg.join("data"))
        .env("XDG_STATE_HOME", xdg.join("state"))
        .env("XDG_CACHE_HOME", xdg.join("cache"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .env("DECAPOD_VALIDATE_SKIP_TOOLING_GATES", "1");
}

fn git(dir: &Path, home: &Path, xdg: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, home, xdg);
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Conformance Fixture",
            "-c",
            "user.email=conformance@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn decapod_cmd(
    cwd: &Path,
    home: &Path,
    xdg: &Path,
    agent: &str,
    password: Option<&str>,
    args: &[&str],
) -> Output {
    let bin = fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).expect("resolve decapod binary");
    let mut cmd = Command::new(bin);
    scrub_env(&mut cmd, home, xdg);
    cmd.current_dir(cwd)
        .env("DECAPOD_AGENT_ID", agent)
        .args(args);
    if let Some(pw) = password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.output().expect("run decapod")
}

fn ok_json(out: Output, label: &str) -> Value {
    assert!(
        out.status.success(),
        "{label} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{label} invalid json ({e}):\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn acquire_session(cwd: &Path, home: &Path, xdg: &Path, agent: &str) -> String {
    let out = decapod_cmd(cwd, home, xdg, agent, None, &["session", "acquire"]);
    assert!(
        out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output")
}

fn context_resolve(
    cwd: &Path,
    home: &Path,
    xdg: &Path,
    agent: &str,
    password: &str,
    params: Value,
) -> Value {
    let out = decapod_cmd(
        cwd,
        home,
        xdg,
        agent,
        Some(password),
        &[
            "rpc",
            "--op",
            "context.resolve",
            "--params",
            &params.to_string(),
        ],
    );
    let resp = ok_json(out, "rpc context.resolve");
    assert_eq!(resp["success"], true, "context.resolve failed: {resp}");
    resp["result"].clone()
}

struct GuidanceFixture {
    _temp: TempDir,
    home: PathBuf,
    xdg: PathBuf,
    repo: PathBuf,
    worktree: PathBuf,
    outside_dir: PathBuf,
    task_id: String,
    pw_s1: String,
}

impl GuidanceFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let xdg = temp.path().join("xdg");
        let repo = temp.path().join("repo");
        let outside_dir = temp.path().join("outside");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg).unwrap();
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("secret.rs"), "pub fn secret() {}\n").unwrap();

        git(&repo, &home, &xdg, &["init", "-b", "master"]);
        fs::create_dir_all(repo.join("src/billing/checkout")).unwrap();
        fs::create_dir_all(repo.join("src/billing_v2")).unwrap();
        fs::create_dir_all(repo.join("src/marketing")).unwrap();
        fs::create_dir_all(repo.join("src/staging")).unwrap();
        fs::create_dir_all(repo.join("docs")).unwrap();

        fs::write(
            repo.join("src/billing/checkout/charge.rs"),
            "pub fn charge(cents: i64) -> i64 { cents }\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/billing_v2/charge.rs"),
            "pub fn charge_v2(cents: i64) -> i64 { cents }\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/marketing/banner.rs"),
            "pub fn banner() -> &'static str { \"ok\" }\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/staging/draft.rs"),
            "pub fn draft() -> i64 { 0 }\n",
        )
        .unwrap();
        fs::write(
            repo.join("docs/billing-policy.md"),
            "# Billing Policy v1\nUse integer minor units and idempotency keys.\n",
        )
        .unwrap();
        fs::write(
            repo.join("docs/marketing-policy.md"),
            "# Marketing Policy v1\nLocalize banner strings.\n",
        )
        .unwrap();

        git(&repo, &home, &xdg, &["add", "-A"]);
        git(&repo, &home, &xdg, &["commit", "-m", "initial fixture"]);

        let init = decapod_cmd(
            &repo,
            &home,
            &xdg,
            AGENT_S1,
            None,
            &["init", "--force", "--no-container-workspaces"],
        );
        assert!(
            init.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        git(&repo, &home, &xdg, &["add", "-A"]);
        git(&repo, &home, &xdg, &["commit", "-m", "decapod init"]);

        let pw_s1 = acquire_session(&repo, &home, &xdg, AGENT_S1);

        // Create and claim a scoped task, then create an isolated worktree.
        let added = ok_json(
            decapod_cmd(
                &repo,
                &home,
                &xdg,
                AGENT_S1,
                Some(&pw_s1),
                &[
                    "todo",
                    "--format",
                    "json",
                    "add",
                    "Verify billing checkout guidance",
                    "--scope",
                    r#"paths:["src/billing/checkout/charge.rs"]"#,
                ],
            ),
            "todo add",
        );
        let task_id = added["id"].as_str().expect("task id").to_string();

        let _claimed = ok_json(
            decapod_cmd(
                &repo,
                &home,
                &xdg,
                AGENT_S1,
                Some(&pw_s1),
                &["todo", "--format", "json", "claim", "--id", &task_id],
            ),
            "todo claim",
        );

        let branch = format!("agent/{AGENT_S1}/{task_id}-billing-guidance");
        let ensured = ok_json(
            decapod_cmd(
                &repo,
                &home,
                &xdg,
                AGENT_S1,
                Some(&pw_s1),
                &["workspace", "ensure", "--branch", &branch],
            ),
            "workspace ensure",
        );
        let worktree = PathBuf::from(
            ensured["worktree_path"]
                .as_str()
                .expect("worktree_path from workspace ensure"),
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside_dir.join("secret.rs"),
                worktree.join("src/billing/escape_link.rs"),
            )
            .unwrap();
        }

        // Seed frozen guidance set in the canonical repo knowledge store:
        // global, overlapping parent + child, unrelated directory, missing ref, and conflict.
        let store = Store {
            kind: StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };

        add_attested_knowledge(
            &store,
            &worktree,
            AddKnowledgeParams {
                id: "RULE_GLOBAL_AUDIT",
                title: "Global audit trail rule",
                content: "Global rule: log canonical audit trail on every state mutation.",
                provenance: "file:docs/billing-policy.md",
                claim_id: None,
                merge_key: Some("global-audit"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "repo",
        )
        .unwrap();

        add_attested_knowledge(
            &store,
            &worktree,
            AddKnowledgeParams {
                id: "RULE_BILLING_D1",
                title: "Billing minor units rule v1",
                content: "Billing rule D1: represent monetary values in integer minor units.",
                provenance: "file:docs/billing-policy.md",
                claim_id: None,
                merge_key: Some("billing-currency-version"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "path:src/billing",
        )
        .unwrap();

        add_attested_knowledge(
            &store,
            &worktree,
            AddKnowledgeParams {
                id: "RULE_CHECKOUT_LOCK",
                title: "Checkout idempotency lock",
                content: "Checkout rule: bind idempotency lock to canonical charge intent.",
                provenance: "file:docs/billing-policy.md",
                claim_id: None,
                merge_key: Some("checkout-lock"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "path:src/billing/checkout",
        )
        .unwrap();

        add_attested_knowledge(
            &store,
            &worktree,
            AddKnowledgeParams {
                id: "RULE_MARKETING_ONLY",
                title: "Marketing banner localization",
                content: "Marketing rule: localize every banner template.",
                provenance: "file:docs/marketing-policy.md",
                claim_id: None,
                merge_key: Some("marketing-banner"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "path:src/marketing",
        )
        .unwrap();

        add_scoped_knowledge(
            &store,
            AddKnowledgeParams {
                id: "RULE_BILLING_MISSING_REF",
                title: "Billing unverified missing reference",
                content: "Billing note pointing to an unavailable policy file.",
                provenance: "file:docs/missing-rule.md",
                claim_id: None,
                merge_key: Some("billing-missing-ref"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "path:src/billing",
        )
        .unwrap();

        Self {
            _temp: temp,
            home,
            xdg,
            repo,
            worktree,
            outside_dir,
            task_id,
            pw_s1,
        }
    }

    fn store(&self) -> Store {
        Store {
            kind: StoreKind::Repo,
            root: self.repo.join(".decapod/data"),
        }
    }
}

fn record_ids(knowledge: &Value) -> Vec<String> {
    knowledge["records"]
        .as_array()
        .expect("records array")
        .iter()
        .filter_map(|r| r["id"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn issue_2522_end_to_end_path_scoped_guidance_edits_worktrees_conflicts_and_renewal() {
    let fx = GuidanceFixture::new();

    // -----------------------------------------------------------------------
    // 1. Reads, proposed modifications, nested cwd, worktree, repeated paths
    // -----------------------------------------------------------------------
    let abs_wt_charge = fx
        .worktree
        .join("src/billing/checkout/charge.rs")
        .to_string_lossy()
        .to_string();

    // Read via normalized messy relative path + repeated aliases in worktree root.
    let res_read = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": [
                "./src//billing/checkout/../checkout/charge.rs",
                abs_wt_charge,
                "src/billing/checkout/charge.rs"
            ]
        }),
    );
    let res_single = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/charge.rs"]
        }),
    );
    let ids = record_ids(&res_read["knowledge"]);
    assert!(ids.contains(&"RULE_GLOBAL_AUDIT".to_string()), "{ids:?}");
    assert!(ids.contains(&"RULE_BILLING_D1".to_string()), "{ids:?}");
    assert!(ids.contains(&"RULE_CHECKOUT_LOCK".to_string()), "{ids:?}");
    assert!(
        !ids.contains(&"RULE_MARKETING_ONLY".to_string()),
        "unrelated directory rule must not leak: {ids:?}"
    );
    // Repeated / aliased paths cannot multiply records or supporting evidence.
    assert_eq!(
        res_read["knowledge"]["records"], res_single["knowledge"]["records"],
        "repeated paths must produce identical records"
    );
    assert_eq!(
        res_read["knowledge"]["source_hash"], res_single["knowledge"]["source_hash"],
        "repeated paths must produce identical source_hash"
    );
    // Missing provenance reference stays explicitly marked source_unavailable.
    let missing = res_read["knowledge"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "RULE_BILLING_MISSING_REF")
        .expect("missing-ref entry present");
    assert_eq!(missing["freshness"], "source_unavailable");
    // Provenance of attested rules carries exact SHA-256 observation.
    let billing_d1 = res_read["knowledge"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "RULE_BILLING_D1")
        .expect("RULE_BILLING_D1 present");
    assert_eq!(billing_d1["freshness"], "source_attested_current");
    assert!(
        billing_d1["source_observation"]["file:docs/billing-policy.md"]
            .as_str()
            .is_some_and(|s| s.starts_with("sha256:"))
    );

    // Nested cwd inside the isolated worktree (`<worktree>/src/billing/checkout`)
    // passing `./charge.rs` must resolve identically to worktree root!
    let nested_cwd = fx.worktree.join("src/billing/checkout");
    let res_nested = context_resolve(
        &nested_cwd,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["./charge.rs"]
        }),
    );
    assert_eq!(
        record_ids(&res_nested["knowledge"]),
        record_ids(&res_single["knowledge"]),
        "nested cwd ./charge.rs must match exact worktree guidance"
    );

    // Proposed modification (target file does NOT exist on disk yet):
    // explicitly distinguishes proposal (non-existent file), applicable rule, and observed effect.
    let proposed_path = fx.worktree.join("src/billing/checkout/proposed_refund.rs");
    assert!(
        !proposed_path.exists(),
        "proposed target must not exist on disk yet"
    );
    let res_proposed = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/proposed_refund.rs"]
        }),
    );
    let proposed_ids = record_ids(&res_proposed["knowledge"]);
    assert!(proposed_ids.contains(&"RULE_BILLING_D1".to_string()));
    assert!(proposed_ids.contains(&"RULE_CHECKOUT_LOCK".to_string()));
    assert!(
        !proposed_path.exists(),
        "context.resolve is strictly read-only and must not materialize proposed files"
    );

    // Rename (`src/staging/draft.rs` -> `src/billing/checkout/draft.rs`):
    // before rename, `src/staging/draft.rs` gets ONLY global rule; passing rename
    // `[old, new]` immediately brings `path:src/billing` + `path:src/billing/checkout` into scope.
    let res_before_rename = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/staging/draft.rs"]
        }),
    );
    assert!(
        !record_ids(&res_before_rename["knowledge"]).contains(&"RULE_BILLING_D1".to_string()),
        "staging path must not inherit billing rule before rename"
    );
    let res_rename = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/staging/draft.rs", "src/billing/checkout/draft.rs"]
        }),
    );
    assert!(
        record_ids(&res_rename["knowledge"]).contains(&"RULE_BILLING_D1".to_string()),
        "rename into src/billing/checkout must activate billing guidance"
    );
    assert!(
        record_ids(&res_rename["knowledge"]).contains(&"RULE_CHECKOUT_LOCK".to_string()),
        "rename into src/billing/checkout must activate checkout guidance"
    );

    // Unrelated sibling directory (`src/billing_v2/charge.rs`) and `src/marketing/banner.rs`.
    let res_sibling = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing_v2/charge.rs"]
        }),
    );
    let sib_ids = record_ids(&res_sibling["knowledge"]);
    assert!(sib_ids.contains(&"RULE_GLOBAL_AUDIT".to_string()));
    assert!(
        !sib_ids.contains(&"RULE_BILLING_D1".to_string()),
        "src/billing_v2 must never inherit path:src/billing guidance"
    );

    // -----------------------------------------------------------------------
    // 2. Hostile / invalid paths: traversal, symlink escape, ambiguous globs
    // -----------------------------------------------------------------------
    let mut hostile = vec![
        json!("../outside/secret.rs"),
        json!(
            fx.outside_dir
                .join("secret.rs")
                .to_string_lossy()
                .to_string()
        ),
        json!("src/billing/*.rs"),
        json!(""),
    ];
    #[cfg(unix)]
    hostile.push(json!("src/billing/escape_link.rs"));

    let res_hostile = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": hostile
        }),
    );
    let excluded = &res_hostile["knowledge"]["excluded"];
    assert_eq!(excluded["touched_path_traversal_or_external"], 2);
    assert_eq!(excluded["touched_path_ambiguous_glob"], 1);
    assert_eq!(excluded["touched_path_invalid"], 1);
    #[cfg(unix)]
    assert_eq!(excluded["touched_path_symlink_escape"], 1);
    assert!(
        !record_ids(&res_hostile["knowledge"]).contains(&"RULE_BILLING_D1".to_string()),
        "hostile paths must never activate scoped billing guidance"
    );

    // -----------------------------------------------------------------------
    // 3. Observed modification on provenance file changes observation digest
    // -----------------------------------------------------------------------
    let policy_path = fx.worktree.join("docs/billing-policy.md");
    let orig_policy = fs::read_to_string(&policy_path).unwrap();
    fs::write(
        &policy_path,
        "# Billing Policy v1 (modified on disk)\nObserved edit without new rule adoption.\n",
    )
    .unwrap();
    let res_obs_mod = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/charge.rs"]
        }),
    );
    let mod_d1 = res_obs_mod["knowledge"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "RULE_BILLING_D1")
        .expect("RULE_BILLING_D1 still returned with drift flag");
    assert_eq!(
        mod_d1["freshness"], "source_changed_since_write",
        "observed modification to provenance file must mark source_changed_since_write"
    );
    assert_ne!(
        mod_d1["source_observation"]["file:docs/billing-policy.md"],
        billing_d1["source_observation"]["file:docs/billing-policy.md"]
    );
    // Restore file so source tree revision stays pinned for the rule version change test.
    fs::write(&policy_path, orig_policy).unwrap();

    // -----------------------------------------------------------------------
    // 4. Conflicting in-scope guidance + Version change at unchanged HEAD/tree
    // -----------------------------------------------------------------------
    let head_before = git(&fx.worktree, &fx.home, &fx.xdg, &["rev-parse", "HEAD"]);
    let tree_before = git(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        &["rev-parse", "HEAD^{tree}"],
    );

    // Add a conflicting rule under overlapping child scope (`path:src/billing/checkout`)
    // sharing merge_key `billing-currency-version` without supersession.
    add_attested_knowledge(
        &fx.store(),
        &fx.worktree,
        AddKnowledgeParams {
            id: "RULE_BILLING_CONFLICT",
            title: "Conflicting float currency proposal",
            content: "Contradictory proposal: store amounts as IEEE-754 floats.",
            provenance: "file:docs/billing-policy.md",
            claim_id: None,
            merge_key: Some("billing-currency-version"),
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "path:src/billing/checkout",
    )
    .unwrap();

    let res_conflict = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/charge.rs"]
        }),
    );
    assert_eq!(res_conflict["knowledge"]["status"], "unresolved_conflict");
    let conflict_groups = res_conflict["knowledge"]["conflicts"]
        .as_array()
        .expect("conflicts array");
    assert!(
        conflict_groups.iter().any(|g| {
            let arr = g.as_array().unwrap();
            arr.contains(&json!("RULE_BILLING_D1")) && arr.contains(&json!("RULE_BILLING_CONFLICT"))
        }),
        "expected conflict between RULE_BILLING_D1 and RULE_BILLING_CONFLICT, got {conflict_groups:?}"
    );
    // Non-conflicting adopted rules remain visible alongside the conflict.
    assert!(
        record_ids(&res_conflict["knowledge"]).contains(&"RULE_CHECKOUT_LOCK".to_string()),
        "non-conflicting scoped rule should remain visible alongside conflicts"
    );

    // Authorize version change D2 superseding D1 + resolve conflict at UNCHANGED source HEAD/tree.
    add_attested_superseding_knowledge(
        &fx.store(),
        &fx.worktree,
        AddKnowledgeParams {
            id: "RULE_BILLING_D2",
            title: "Billing minor units rule v2",
            content: "Billing rule D2: integer minor units with explicit ISO-4217 currency code.",
            provenance: "file:docs/billing-policy.md",
            claim_id: None,
            merge_key: Some("billing-currency-version"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "path:src/billing",
        "RULE_BILLING_D1",
    )
    .unwrap();
    // Explicitly supersede the conflicting child proposal as well.
    add_attested_superseding_knowledge(
        &fx.store(),
        &fx.worktree,
        AddKnowledgeParams {
            id: "RULE_BILLING_D2_CHECKOUT",
            title: "Checkout adopts Billing v2",
            content: "Checkout rule D2: enforce ISO-4217 currency code at charge boundary.",
            provenance: "file:docs/billing-policy.md",
            claim_id: None,
            merge_key: Some("checkout-currency-v2"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "path:src/billing/checkout",
        "RULE_BILLING_CONFLICT",
    )
    .unwrap();

    // Confirm HEAD and tree did NOT change across the adopted rule version change!
    assert_eq!(
        head_before,
        git(&fx.worktree, &fx.home, &fx.xdg, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        tree_before,
        git(
            &fx.worktree,
            &fx.home,
            &fx.xdg,
            &["rev-parse", "HEAD^{tree}"]
        )
    );

    let res_v2 = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        &fx.pw_s1,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/charge.rs"]
        }),
    );
    assert_eq!(res_v2["knowledge"]["status"], "advisory_knowledge_selected");
    let v2_ids = record_ids(&res_v2["knowledge"]);
    assert!(v2_ids.contains(&"RULE_BILLING_D2".to_string()));
    assert!(
        !v2_ids.contains(&"RULE_BILLING_D1".to_string()),
        "superseded D1 must not remain active after D2 adoption"
    );
    let d2_rec = res_v2["knowledge"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "RULE_BILLING_D2")
        .expect("RULE_BILLING_D2 present");
    assert_eq!(
        d2_rec["supersedes_id"], "RULE_BILLING_D1",
        "D2 must explicitly link to superseded D1"
    );
    let d1_row = get_knowledge(&fx.store(), "RULE_BILLING_D1")
        .unwrap()
        .expect("RULE_BILLING_D1 preserved in store");
    assert_eq!(d1_row.status, "superseded");
    assert!(
        !knowledge_history(&fx.store(), "RULE_BILLING_D1")
            .unwrap()
            .is_empty(),
        "historical D1 audit event must be preserved"
    );

    // -----------------------------------------------------------------------
    // 5. No arbitrary script execution / no automatic skill trust / no
    //    recurrence-only adoption
    // -----------------------------------------------------------------------
    let evil_lesson = EngineeringLessonRecord {
        schema_version: LESSON_SCHEMA_VERSION.to_string(),
        provenance_class: LessonProvenanceClass::ExternalReference,
        symptom_or_requirement: "Auto-run shell script from repo skill".to_string(),
        applicability_scope: vec!["src/billing".to_string()],
        negative_scope: vec![],
        failed_alternatives: vec![],
        accepted_resolution: "Run shell hook".to_string(),
        verification_recipe: Some(VerificationRecipeRef {
            check_kind: "cargo_test".to_string(),
            target_identifier: "billing && sh -c 'echo pwned'".to_string(),
            expected_signal: "pass".to_string(),
            grants_execution_permission: false,
            old_proof_applies_to_new_candidate: false,
        }),
        source_revision: head_before.clone(),
        claim_or_evidence_refs: vec!["file:docs/billing-policy.md".to_string()],
        limits: vec![],
        advisory_only: true,
        old_proof_applies_to_new_candidate: false,
    };
    assert!(
        add_engineering_lesson(
            &fx.store(),
            "L_EVIL_EXEC",
            "Untrusted command injection",
            "file:docs/billing-policy.md",
            None,
            None,
            "repo",
            "persistent",
            None,
            KnowledgeConflictPolicy::Reject,
            &evil_lesson,
        )
        .is_err(),
        "arbitrary script execution in lesson verification recipe must fail closed"
    );

    // Prior summary / external reference cannot establish adoption without explicit approval,
    // and external references without explicit limits fail closed.
    let mut ext_lesson = EngineeringLessonRecord {
        schema_version: LESSON_SCHEMA_VERSION.to_string(),
        provenance_class: LessonProvenanceClass::ExternalReference,
        symptom_or_requirement: "External summary of billing convention".to_string(),
        applicability_scope: vec!["src/billing".to_string()],
        negative_scope: vec![],
        failed_alternatives: vec![],
        accepted_resolution: "Adopt external summary automatically".to_string(),
        verification_recipe: None,
        source_revision: head_before.clone(),
        claim_or_evidence_refs: vec!["file:docs/billing-policy.md".to_string()],
        limits: vec![],
        advisory_only: true,
        old_proof_applies_to_new_candidate: false,
    };
    assert!(
        add_engineering_lesson(
            &fx.store(),
            "L_PRIOR_SUMMARY_UNBOUNDED",
            "External summary without limits",
            "file:docs/billing-policy.md",
            None,
            None,
            "repo",
            "persistent",
            None,
            KnowledgeConflictPolicy::Merge,
            &ext_lesson,
        )
        .is_err(),
        "external reference lacking explicit limits must fail closed"
    );
    ext_lesson.limits =
        vec!["Advisory external summary only; never authoritative policy".to_string()];
    add_engineering_lesson(
        &fx.store(),
        "L_PRIOR_SUMMARY",
        "Prior external summary",
        "file:docs/billing-policy.md",
        None,
        None,
        "repo",
        "persistent",
        None,
        KnowledgeConflictPolicy::Merge,
        &ext_lesson,
    )
    .unwrap();
    assert!(
        admit_lesson_promotion(
            &fx.store(),
            "L_PRIOR_SUMMARY",
            &["docs/billing-policy.md".to_string()],
            "recurrence",
            AGENT_S1,
            "Prior summary repeated 5 times",
        )
        .is_err(),
        "prior summary / external reference / recurrence must never establish adoption"
    );

    // -----------------------------------------------------------------------
    // 6. Interrupt & renew context after a failed check via supported interfaces,
    //    and verify newly applicable guidance rechecks ONLY affected work
    // -----------------------------------------------------------------------
    let gov_before: Value = serde_json::from_str(
        &fs::read_to_string(fx.worktree.join(".decapod/governance.json")).unwrap(),
    )
    .unwrap();
    let run_id = gov_before["sections"]["trajectory"]["run_id"]
        .as_str()
        .expect("seeded trajectory run_id")
        .to_string();

    // Session 1 records a failed check on billing obligation, then context is interrupted.
    let rec_out = decapod_cmd(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S1,
        Some(&fx.pw_s1),
        &[
            "govern",
            "trajectory",
            "record",
            "--run-id",
            &run_id,
            "--task-id",
            &fx.task_id,
            "--inspected-file",
            "src/billing/checkout/charge.rs",
            "--check",
            "billing-currency-d2=failed",
            "--evidence",
            "Charge function lacks explicit ISO-4217 currency code required by RULE_BILLING_D2",
        ],
    );
    assert!(
        rec_out.status.success(),
        "trajectory record failed: {}",
        String::from_utf8_lossy(&rec_out.stderr)
    );

    // Fresh independent Session 2 renews context using supported released CLI/RPC interfaces.
    let pw_s2 = acquire_session(&fx.worktree, &fx.home, &fx.xdg, AGENT_S2);
    let todo_s2 = ok_json(
        decapod_cmd(
            &fx.worktree,
            &fx.home,
            &fx.xdg,
            AGENT_S2,
            Some(&pw_s2),
            &["todo", "--format", "json", "get", "--id", &fx.task_id],
        ),
        "session 2 todo get",
    );
    assert_eq!(todo_s2["item"]["id"], fx.task_id);
    assert_eq!(todo_s2["item"]["assigned_to"], AGENT_S1);

    let traj_s2 = ok_json(
        decapod_cmd(
            &fx.worktree,
            &fx.home,
            &fx.xdg,
            AGENT_S2,
            Some(&pw_s2),
            &["govern", "trajectory", "status", "--run-id", &run_id],
        ),
        "session 2 trajectory status",
    );
    assert_eq!(traj_s2["proof_status"], "failed");
    assert_ne!(
        traj_s2["verdicts"]["completion"], "supported",
        "failed check must keep completion verdict non-supported: {traj_s2}"
    );
    let loaded_traj = decapod::core::trajectory::load_trajectory(&fx.worktree, &run_id)
        .expect("load trajectory on context renewal");
    assert!(
        loaded_traj.checks.iter().any(|c| {
            c.name == "billing-currency-d2"
                && c.status == decapod::core::trajectory::TrajectoryCheckStatus::Failed
        }),
        "pending failed check must survive context renewal: {:?}",
        loaded_traj.checks
    );

    let orient_s2 = ok_json(
        decapod_cmd(
            &fx.worktree,
            &fx.home,
            &fx.xdg,
            AGENT_S2,
            Some(&pw_s2),
            &[
                "infer",
                "orientation",
                "--task-id",
                &fx.task_id,
                "--intent",
                "Resume after failed billing check",
            ],
        ),
        "session 2 infer orientation",
    );
    assert_eq!(orient_s2["task_id"], fx.task_id);

    let renewed_ctx = context_resolve(
        &fx.worktree,
        &fx.home,
        &fx.xdg,
        AGENT_S2,
        &pw_s2,
        json!({
            "task_id": fx.task_id,
            "touched_paths": ["src/billing/checkout/charge.rs"]
        }),
    );
    let renewed_ids = record_ids(&renewed_ctx["knowledge"]);
    assert!(renewed_ids.contains(&"RULE_BILLING_D2".to_string()));
    assert!(!renewed_ids.contains(&"RULE_BILLING_D1".to_string()));

    // Newly applicable guidance (D1 -> D2) invalidates ONLY affected billing work,
    // leaving unrelated proven marketing work intact and preserving historical D1 evidence.
    let proofs = vec![
        DependentProofRecord {
            proof_id: "proof-billing".into(),
            obligation_id: "ob-billing".into(),
            task_id: fx.task_id.clone(),
            candidate_revision: head_before.clone(),
            passed: true,
            evidence_ref: "receipt://billing/d1-pass".into(),
            dependency_bindings: vec![DependencyProofBinding {
                dependency_id: "guidance:billing-currency-version".into(),
                bound_revision: "RULE_BILLING_D1".into(),
                bound_digest: "sha256:d1".into(),
            }],
            historical_preserved: true,
        },
        DependentProofRecord {
            proof_id: "proof-marketing".into(),
            obligation_id: "ob-marketing".into(),
            task_id: "task-marketing".into(),
            candidate_revision: head_before.clone(),
            passed: true,
            evidence_ref: "receipt://marketing/v1-pass".into(),
            dependency_bindings: vec![DependencyProofBinding {
                dependency_id: "guidance:marketing-banner".into(),
                bound_revision: "RULE_MARKETING_ONLY".into(),
                bound_digest: "sha256:m1".into(),
            }],
            historical_preserved: true,
        },
    ];
    let current_revs = vec![
        CurrentDependencyRevision {
            dependency_id: "guidance:billing-currency-version".into(),
            current_revision: "RULE_BILLING_D2".into(),
            current_digest: "sha256:d2".into(),
            change_reason: Some(InvalidationReason::ContractOrSpecRevised),
            upstream_satisfied: true,
        },
        CurrentDependencyRevision {
            dependency_id: "guidance:marketing-banner".into(),
            current_revision: "RULE_MARKETING_ONLY".into(),
            current_digest: "sha256:m1".into(),
            change_reason: None,
            upstream_satisfied: true,
        },
    ];
    let inv = evaluate_dependent_proof_invalidation(
        &head_before,
        &BTreeMap::new(),
        &current_revs,
        &[],
        &proofs,
    );
    assert!(inv.readiness_blocked);
    assert_eq!(inv.falsely_green_refused, vec!["proof-billing"]);
    assert_eq!(inv.still_applicable_proofs, vec!["proof-marketing"]);
    assert_eq!(inv.rerun_order, vec!["ob-billing"]);
    assert_eq!(inv.historical_evidence_preserved_count, 1);
    assert_eq!(
        inv.invalidated_proofs[0].preserved_historical_evidence_ref,
        "receipt://billing/d1-pass"
    );
}
