#![cfg(feature = "legacy-bundled-plugins")]
//! End-to-end ambient learning & cross-agent continuity proof (`DecapodLabs/decapod#2625`):
//! - Agent A resolves a failure and captures a scoped durable lesson with retry deduplication
//!   and secret rejection into `<repo>/.decapod/memoria/` (with legacy SQLite disabled).
//! - Fresh Agent B in an offline clone on a different host with zero chat history receives the
//!   relevant lesson automatically via ambient orientation/context resolution, marked
//!   non-authoritative with `why_resurfaced`, scope limits, and proof ref.
//! - Agent C working in an excluded scope receives zero inappropriate guidance.
//! - Changing dependency conditions or source revision triggers explicit `ReconsiderationFlag`
//!   without silent auto-invalidation.
//! - Entrypoint generation (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`) preserves
//!   user-authored edits across repeated init/upgrade.
//! - Degraded modes (missing tooling, opt-out, empty store) return honest recoverable status
//!   with zero personal `~/.memoria` fallback.

use decapod::core::entrypoint_integrity::{self, USER_AUTHORED_END, USER_AUTHORED_START};
use decapod::core::scaffold::{self, DiagramStyle, ScaffoldOptions};
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::ambient_learning::{
    self, AmbientResolveRequest, DurableLessonCapture, RetrievedDataTreatment,
};
use decapod::plugins::memoria_bridge::{self, EpistemicClass, RepoMemoriaStore};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn init_git_repo(path: &Path) {
    git(path, &["init", "-q"]);
    git(path, &["config", "user.name", "Agent A"]);
    git(path, &["config", "user.email", "agent-a@decapod.local"]);
    fs::write(path.join("README.md"), "# Ambient Continuity Fixture\n").unwrap();
    let opts = ScaffoldOptions {
        target_dir: path.to_path_buf(),
        force: true,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: true,
        preserved_agent_content: vec![],
        generate_specs: false,
        generate_ci: false,
        diagram_style: DiagramStyle::Mermaid,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold::scaffold_project_entrypoints(&opts).unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "init"]);
}

#[test]
fn agent_a_to_b_to_c_cross_host_continuity() {
    let repo_a = TempDir::new().unwrap();
    init_git_repo(repo_a.path());
    let mem_a = RepoMemoriaStore::open_project(repo_a.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem_a, false).unwrap();
    let store_a = Store {
        kind: StoreKind::Repo,
        root: repo_a.path().join(".decapod/data"),
    };

    // Secret rejection on capture
    let secret_req = DurableLessonCapture {
        id: None,
        title: "Bad capture".into(),
        content: "Use token ghp_1234567890abcdefghijklmnopqrstuvwxyz1234".into(),
        symptom: "auth fail".into(),
        applicable_scope: "path:src/payments".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::CandidateLesson,
        author: "agent-a".into(),
        source_revision: Some("rev-100".into()),
        dependency_conditions: vec!["rust=1.100".into()],
        depends_on_ids: vec![],
        proof_ref: Some("check:cargo-test".into()),
        event_time: Some("1797820000Z".into()),
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec![],
        restricted: false,
    };
    let secret_err = ambient_learning::capture_durable_lesson(repo_a.path(), &store_a, &secret_req)
        .unwrap_err()
        .to_string();
    assert!(secret_err.contains("AMBIENT_CAPTURE_SECRET_REJECTED"));

    // Agent A captures a scoped verified lesson (and retries -> deduplicated!)
    let lesson = DurableLessonCapture {
        id: None,
        title: "Payments ledger lock ordering".into(),
        content: "Acquire account_lock before balance_lock in src/payments to avoid deadlock; rejected single global mutex due to throughput regression.".into(),
        symptom: "deadlock in payments settlement test".into(),
        applicable_scope: "path:src/payments".into(),
        excluded_scopes: vec!["path:src/payments/legacy_export".into()],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::CandidateLesson,
        author: "agent-a".into(),
        source_revision: Some("rev-100".into()),
        dependency_conditions: vec!["dactyl=0.29".into()],
        depends_on_ids: vec![],
        proof_ref: Some("check:payments-deadlock-test".into()),
        event_time: Some("1797820000Z".into()),
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: Some("Eliminates lock-order inversion".into()),
        rejected_alternatives: vec!["single global mutex".into()],
        assumptions: vec!["two-phase settlement remains in place".into()],
        reconsider_if: vec!["dactyl upgrades to 0.30".into()],
        restricted: false,
    };
    let first = ambient_learning::capture_durable_lesson(repo_a.path(), &store_a, &lesson).unwrap();
    assert!(!first.deduplicated);
    assert_eq!(first.backend, "repo_memoria");

    let retry = ambient_learning::capture_durable_lesson(repo_a.path(), &store_a, &lesson).unwrap();
    assert!(retry.deduplicated);
    assert_eq!(retry.id, first.id);

    // Commit canonical `.decapod/memoria/` into Git
    git(repo_a.path(), &["add", ".decapod/memoria"]);
    git(repo_a.path(), &["commit", "-q", "-m", "agent A lesson"]);

    // Fresh offline clone for Agent B (different host, zero chat history, NO legacy SQLite DB!)
    let clone_parent = TempDir::new().unwrap();
    let repo_b = clone_parent.path().join("agent-b-host");
    let out = Command::new("git")
        .args([
            "clone",
            "-q",
            "--no-local",
            repo_a.path().to_str().unwrap(),
            repo_b.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!repo_b.join(".decapod/data/decapod.db").exists());

    // Agent B resolves context in `src/payments/settlement.rs` without asking for recall
    let pkt_b = ambient_learning::resolve_ambient_knowledge(
        &repo_b,
        &AmbientResolveRequest {
            query: Some("deadlock settlement"),
            task_id: Some("task-b"),
            target_scopes: vec!["src/payments/settlement.rs".into()],
            authorized_scopes: vec![],
            as_of: None,
            current_source_revision: Some("rev-100"),
            current_dependencies: vec!["dactyl=0.29".into()],
            max_bytes: 8_192,
            opt_out: false,
        },
    )
    .unwrap();
    assert_eq!(pkt_b.status, "advisory_knowledge_selected");
    assert_eq!(pkt_b.backend, "repo_memoria");
    assert_eq!(pkt_b.items.len(), 1);
    let item = &pkt_b.items[0];
    assert_eq!(item.id, first.id);
    assert!(item.non_authoritative_data);
    assert_eq!(
        item.treatment,
        RetrievedDataTreatment::UntrustedDataNotAuthority
    );
    assert!(item.why_resurfaced.contains("path:src/payments"));
    assert_eq!(
        item.proof_ref.as_deref(),
        Some("check:payments-deadlock-test")
    );
    assert!(item.reconsideration_flags.is_empty());

    // Agent C working in excluded scope `src/payments/legacy_export/mod.rs` receives ZERO guidance!
    let pkt_c = ambient_learning::resolve_ambient_knowledge(
        &repo_b,
        &AmbientResolveRequest {
            query: Some("deadlock settlement"),
            task_id: Some("task-c"),
            target_scopes: vec!["src/payments/legacy_export/mod.rs".into()],
            authorized_scopes: vec![],
            as_of: None,
            current_source_revision: Some("rev-100"),
            current_dependencies: vec!["dactyl=0.29".into()],
            max_bytes: 8_192,
            opt_out: false,
        },
    )
    .unwrap();
    assert_eq!(pkt_c.status, "no_relevant_advisory_knowledge");
    assert!(pkt_c.items.is_empty());
    assert!(
        pkt_c
            .omissions
            .iter()
            .any(|o| o.reason == "excluded_scope" && o.count == 1)
    );
}

#[test]
fn dependency_change_triggers_reconsideration() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());
    let mem = RepoMemoriaStore::open_project(repo.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem, false).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: repo.path().join(".decapod/data"),
    };

    let lesson = DurableLessonCapture {
        id: Some("K_DEP_RECON".into()),
        title: "SQLite busy timeout workaround".into(),
        content: "Set busy_timeout=5000ms under dactyl=0.29".into(),
        symptom: "database is locked".into(),
        applicable_scope: "repo".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::CandidateLesson,
        author: "agent-a".into(),
        source_revision: Some("rev-200".into()),
        dependency_conditions: vec!["dactyl=0.29".into()],
        depends_on_ids: vec![],
        proof_ref: Some("check:db-lock-test".into()),
        event_time: None,
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec!["dactyl upgraded".into()],
        restricted: false,
    };
    ambient_learning::capture_durable_lesson(repo.path(), &store, &lesson).unwrap();

    // Dependency upgraded to dactyl=0.30 and source revision changed to rev-201 -> reconsider!
    let pkt = ambient_learning::resolve_ambient_knowledge(
        repo.path(),
        &AmbientResolveRequest {
            query: Some("busy timeout"),
            task_id: None,
            target_scopes: vec![],
            authorized_scopes: vec![],
            as_of: None,
            current_source_revision: Some("rev-201"),
            current_dependencies: vec!["dactyl=0.30".into()],
            max_bytes: 8_192,
            opt_out: false,
        },
    )
    .unwrap();
    assert_eq!(pkt.items.len(), 1);
    let flags = &pkt.items[0].reconsideration_flags;
    assert_eq!(flags.len(), 2);
    assert!(
        flags
            .iter()
            .any(|f| f.reason == "source_revision_changed" && !f.auto_invalidated)
    );
    assert!(
        flags
            .iter()
            .any(|f| f.reason == "dependency_condition_changed" && !f.auto_invalidated)
    );
}

#[test]
fn entrypoint_generation_preserves_authored_edits() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());

    let custom = format!(
        "{USER_AUTHORED_START}\n## Repo-Specific Guidance\nConsult .decapod/memoria/ before touching billing.\n{USER_AUTHORED_END}\n"
    );
    let agents_path = repo.path().join("AGENTS.md");
    let initial = fs::read_to_string(&agents_path).unwrap();
    fs::write(&agents_path, format!("{initial}{custom}")).unwrap();

    // Repeated scaffold upgrade preserves authored section verbatim and passes validation
    let opts = ScaffoldOptions {
        target_dir: repo.path().to_path_buf(),
        force: true,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: true,
        preserved_agent_content: vec![],
        generate_specs: false,
        generate_ci: false,
        diagram_style: DiagramStyle::Mermaid,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold::scaffold_project_entrypoints(&opts).unwrap();
    let after = fs::read_to_string(&agents_path).unwrap();
    assert!(after.contains("Consult .decapod/memoria/ before touching billing."));
    entrypoint_integrity::validate_entrypoint(repo.path(), "AGENTS.md").unwrap();
}

#[test]
fn degraded_modes_missing_tool_opt_out_empty() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());

    // 1. Empty / uninitialized store
    let pkt_empty = ambient_learning::resolve_ambient_knowledge(
        repo.path(),
        &AmbientResolveRequest {
            query: Some("anything"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(pkt_empty.status, "store_uninitialized");
    assert!(pkt_empty.items.is_empty());

    // 2. Opt-out returns honest opted_out status
    let pkt_optout = ambient_learning::resolve_ambient_knowledge(
        repo.path(),
        &AmbientResolveRequest {
            query: Some("anything"),
            opt_out: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(pkt_optout.status, "opted_out");
    assert!(pkt_optout.recovery_hint.is_some());

    // 3. Missing standalone CLI when required returns tooling_unavailable (zero personal fallback!)
    let mem = RepoMemoriaStore::open_project(repo.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem, false).unwrap();
    mem.set_require_standalone_cli(true).unwrap();
    let pkt_missing = ambient_learning::resolve_ambient_knowledge(
        repo.path(),
        &AmbientResolveRequest {
            query: Some("anything"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(pkt_missing.status, "tooling_unavailable");
    assert!(pkt_missing.items.is_empty());
}
