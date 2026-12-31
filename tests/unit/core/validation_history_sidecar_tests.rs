use super::*;
use crate::core::sidecar_state::SidecarStateRepo;
use crate::core::state_backend::{FrontierTask, FrontierTodoStore, StateBackendKind};
use crate::core::todo::HistoricalTaskBinding;
use std::process::Command;

fn run_git_in(dir: &Path, args: &[&str]) -> String {
    let git_bin = crate::readiness_installed_tool(dir, "git").unwrap();
    let out = Command::new(&git_bin)
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Sidecar Verify Test")
        .env("GIT_COMMITTER_NAME", "Sidecar Verify Test")
        .env("GIT_AUTHOR_EMAIL", "sidecar-verify@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "sidecar-verify@example.invalid")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn write_sidecar_project_config(repo_dir: &Path, sidecar_path: &Path, remote_url: Option<&str>) {
    std::fs::create_dir_all(repo_dir.join(".decapod")).unwrap();
    let mut cfg = crate::cli::DecapodProjectConfig::default();
    cfg.state.backend = Some(StateBackendKind::Sidecar);
    cfg.state.local_path = Some(sidecar_path.display().to_string());
    cfg.state.remote_url = remote_url.map(ToOwned::to_owned);
    std::fs::write(
        repo_dir.join(".decapod/config.toml"),
        toml::to_string(&cfg).unwrap(),
    )
    .unwrap();
}

fn build_completion_record(
    repo_identity: &str,
    head_sha: &str,
    base_sha: &str,
    event_id: &str,
    task_binding: &HistoricalTaskBinding,
    target_scope: Option<TargetProofScope>,
) -> CompletionRecord {
    let mut base = super::tests::record_for_sidecar_tests();
    let mut plan = base.proof.expected_plan.clone();
    plan.checks.truncate(1);
    plan.checks[0].kind = evidence::CheckKind::RepositoryLocal;
    plan.checks[0].executor = evidence::Provider::Native;
    plan.checks[0].key = evidence::CheckKey {
        provider: evidence::Provider::Native,
        workflow: ".decapod/config.toml".into(),
        job: if let Some(ref ts) = target_scope {
            format!("check-{}", ts.target)
        } else {
            "check-full".into()
        },
        matrix: BTreeMap::new(),
        profile: super::super::repository_profile::REQUIRED_PROFILE.into(),
    };
    let mut result = base.proof.suite.results[0].clone();
    result.key = plan.checks[0].key.clone();
    if let evidence::Observation::Executed {
        artifact_digest, ..
    } = &mut result.observation
    {
        *artifact_digest = None;
    }

    let mut material = base.proof.material.clone();
    material.repository = repo_identity.to_string();
    material.head_revision = head_sha.to_string();
    material.accepted_base_revision = base_sha.to_string();

    let mut suite = base.proof.suite.clone();
    suite.expected_plan_digest = plan.digest().unwrap();
    suite.before = material.clone();
    suite.after = material.clone();
    result.identity = material.clone();
    suite.results = vec![result];

    let mut laya = base.proof.laya.clone();
    laya.binding.material = material.clone();
    laya.binding.proof_plan_digest = plan.digest().unwrap();
    laya.binding.evidence_digest = evidence::digest(&suite).unwrap();
    laya.request_id = evidence::digest(&laya.binding).unwrap();

    let scope = match (
        target_scope.is_some(),
        repo_identity.starts_with("local-git:sha256:"),
    ) {
        (true, true) => super::super::repository_profile::LOCAL_GIT_TARGET_READINESS_SCOPE,
        (true, false) => super::super::repository_profile::TARGET_READINESS_SCOPE,
        (false, true) => super::super::repository_profile::LOCAL_GIT_READINESS_SCOPE,
        (false, false) => super::super::repository_profile::READINESS_SCOPE,
    };

    let completed = CompletedReadinessEvidence::from_runtime(
        event_id,
        scope,
        target_scope,
        &material,
        &base.proof.governance_digest,
        &base.proof.trajectory_digest,
        &plan,
        &suite,
        &laya,
        None,
    )
    .unwrap();

    base.event_id = event_id.to_string();
    base.actor = task_binding.assignee.clone();
    base.candidate_sha = head_sha.to_string();
    base.task_binding = task_binding.clone();
    base.proof = completed;
    base.workunit_subject = None;
    base.record_digest = base.calculated_digest().unwrap();
    base.verify().unwrap();
    base
}

fn append_record_to_sidecar(
    sidecar: &SidecarStateRepo,
    rec: &CompletionRecord,
    recorded_at_secs: u64,
) {
    let payload_json = serde_json::to_string(rec).unwrap();
    sidecar
        .append_validation_history_event(
            &rec.event_id,
            &rec.actor,
            &rec.candidate_sha,
            EVENT_TYPE,
            &rec.record_digest,
            &payload_json,
            recorded_at_secs,
        )
        .unwrap();
}

#[test]
fn sidecar_lookup_for_target_and_workunit_real_commits_isolated_clone_lifecycle() {
    let root = tempfile::tempdir().unwrap();
    let remote_git = root.path().join("upstream-project.git");
    let remote_sidecar = root.path().join("upstream-sidecar.git");
    let clone1 = root.path().join("clone1");
    let clone2 = root.path().join("clone2");
    let sidecar1_dir = root.path().join("clone1.decapod");
    let sidecar2_dir = root.path().join("clone2.decapod");

    std::fs::create_dir_all(&remote_git).unwrap();
    std::fs::create_dir_all(&remote_sidecar).unwrap();
    std::fs::create_dir_all(&clone1).unwrap();
    run_git_in(&remote_git, &["init", "--bare", "-b", "master"]);
    run_git_in(&remote_sidecar, &["init", "--bare"]);

    let remote_sidecar_url = remote_sidecar.display().to_string();

    // Clone 1: real Git commits A (base), B (candidate), C (same-tree different-commit).
    run_git_in(&clone1, &["init", "-b", "master"]);
    run_git_in(
        &clone1,
        &["remote", "add", "origin", &remote_git.display().to_string()],
    );
    write_sidecar_project_config(&clone1, &sidecar1_dir, Some(&remote_sidecar_url));
    std::fs::write(clone1.join("lib.rs"), "pub fn base() -> u32 { 1 }\n").unwrap();
    run_git_in(&clone1, &["add", "."]);
    run_git_in(&clone1, &["commit", "-m", "commit A base"]);
    let commit_a = run_git_in(&clone1, &["rev-parse", "HEAD"]);

    std::fs::write(clone1.join("lib.rs"), "pub fn candidate() -> u32 { 2 }\n").unwrap();
    run_git_in(&clone1, &["add", "lib.rs"]);
    run_git_in(&clone1, &["commit", "-m", "commit B candidate"]);
    let commit_b = run_git_in(&clone1, &["rev-parse", "HEAD"]);
    let tree_b = run_git_in(&clone1, &["rev-parse", "HEAD^{tree}"]);

    // Commit C has the EXACT SAME TREE as B, but is a distinct Git commit!
    run_git_in(
        &clone1,
        &["commit", "--allow-empty", "-m", "commit C same tree as B"],
    );
    let commit_c = run_git_in(&clone1, &["rev-parse", "HEAD"]);
    let tree_c = run_git_in(&clone1, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(commit_b, commit_c);
    assert_eq!(tree_b, tree_c);
    run_git_in(&clone1, &["push", "-u", "origin", "master"]);

    // Initialize Clone 1 sidecar and attach bare sidecar remote (zero legacy SQLite DB).
    let mut sidecar1 = SidecarStateRepo::init_or_open(&sidecar1_dir, "clone1", true).unwrap();
    sidecar1.attach_remote_url(&remote_sidecar_url).unwrap();

    // Seed primary task and an unrelated sibling task on the sidecar frontier.
    let task_id = "task_2868_primary";
    let sibling_id = "task_2868_sibling";
    let now_secs = 1_798_600_000u64;
    let make_task = |id: &str, title: &str, description: &str, owner: &str| FrontierTask {
        id: id.to_string(),
        hash: id.to_string(),
        title: title.to_string(),
        description: description.to_string(),
        status: "open".to_string(),
        priority: "high".to_string(),
        category: "backend".to_string(),
        component: String::new(),
        scope: "repo".to_string(),
        dir_path: String::new(),
        owner: owner.to_string(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: Vec::new(),
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: format!("intent:todo:{id}"),
        created_at: now_secs,
        updated_at: now_secs,
        completed_at: None,
    };
    sidecar1
        .add_task(make_task(
            task_id,
            "Primary verification task",
            "",
            "agent-a",
        ))
        .unwrap();
    sidecar1
        .add_task(make_task(
            sibling_id,
            "Unrelated sibling task",
            "Must remain untouched across verification updates",
            "agent-sibling",
        ))
        .unwrap();
    let _ = sidecar1
        .claim_task(task_id, "agent-a", 3600, &[], now_secs + 1)
        .unwrap();

    // Clone 2: second authorized clone with C checked out, ONLY sidecar refs, ZERO legacy SQLite DB.
    run_git_in(
        root.path(),
        &[
            "clone",
            &remote_git.display().to_string(),
            &clone2.display().to_string(),
        ],
    );
    // Bind both clones to the same canonical readiness repository identity after cloning real Git history.
    run_git_in(
        &clone1,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );
    run_git_in(
        &clone2,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );
    write_sidecar_project_config(&clone2, &sidecar2_dir, Some(&remote_sidecar_url));
    let mut sidecar2 = SidecarStateRepo::init_or_open(&sidecar2_dir, "clone2", true).unwrap();
    sidecar2.attach_remote_url(&remote_sidecar_url).unwrap();
    sidecar2.fetch_control_refs().unwrap();
    assert_eq!(run_git_in(&clone2, &["rev-parse", "HEAD"]), commit_c);

    let store2 = Store {
        kind: super::super::store::StoreKind::Repo,
        root: clone2.join(".decapod/data"),
    };
    let repo_id = repository_identity(&clone2).unwrap().canonical_name;
    let task_binding = HistoricalTaskBinding {
        task_id: task_id.to_string(),
        revision: 2,
        status: "in_progress".to_string(),
        assignee: "agent-a".to_string(),
        lease_generation: 1,
        contract_digest: "sha256:1111111111111111111111111111111111111111111111111111111111111111"
            .to_string(),
        checkpoint_digest:
            "sha256:2222222222222222222222222222222222222222222222222222222222222222".to_string(),
    };
    let base_rec = super::tests::record_for_sidecar_tests();
    let binding_b = ValidationBinding {
        repository: repo_id.clone(),
        candidate_sha: commit_b.clone(),
        governance_digest: base_rec.proof.governance_digest.clone(),
        trajectory_digest: base_rec.proof.trajectory_digest.clone(),
        trajectory_run_id: "run-2868".into(),
        task: task_binding.clone(),
        epoch: base_rec.validation_epoch.clone(),
        workunit_subject: None,
        requirement_binding: None,
    };

    // 1. B with no receipt -> all lookups fail closed.
    assert!(lookup(&clone2, &store2, &commit_b).is_err());
    assert!(lookup_for_target(&clone2, &store2, &commit_b, "linux").is_err());
    assert!(lookup_current_workunit(&clone2, &store2, &binding_b).is_err());

    // 2. Passing C receipts ONLY (same tree as B, different commit!) -> B STILL has zero credit.
    let rec_c_full = build_completion_record(
        &repo_id,
        &commit_c,
        &commit_a,
        "inv-c-full",
        &task_binding,
        None,
    );
    let rec_c_linux = build_completion_record(
        &repo_id,
        &commit_c,
        &commit_a,
        "inv-c-linux",
        &task_binding,
        Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into(), "shared".into()],
        }),
    );
    append_record_to_sidecar(&sidecar1, &rec_c_full, 1000);
    append_record_to_sidecar(&sidecar1, &rec_c_linux, 1001);

    // Clone 2 sees C's receipts, rejects wrong target for C, and refuses to credit B!
    assert_eq!(
        lookup(&clone2, &store2, &commit_c).unwrap().record_id(),
        "inv-c-full"
    );
    assert_eq!(
        lookup_for_target(&clone2, &store2, &commit_c, "linux")
            .unwrap()
            .record_id(),
        "inv-c-linux"
    );
    assert!(lookup_for_target(&clone2, &store2, &commit_c, "macos").is_err());
    assert!(lookup(&clone2, &store2, &commit_b).is_err());
    assert!(lookup_for_target(&clone2, &store2, &commit_b, "linux").is_err());
    assert!(lookup_current_workunit(&clone2, &store2, &binding_b).is_err());

    // 3. Passing applicable B receipts (while C remains checked out on Clone 2).
    let rec_b_full = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-full",
        &task_binding,
        None,
    );
    let rec_b_linux = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-linux",
        &task_binding,
        Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into(), "shared".into()],
        }),
    );
    append_record_to_sidecar(&sidecar1, &rec_b_full, 2000);
    append_record_to_sidecar(&sidecar1, &rec_b_linux, 2001);

    assert_eq!(
        lookup(&clone2, &store2, &commit_b).unwrap().record_id(),
        "inv-b-full"
    );
    assert_eq!(
        lookup_record(&clone2, &store2, &commit_b, "inv-b-full")
            .unwrap()
            .record_id(),
        "inv-b-full"
    );
    assert_eq!(
        lookup_for_target(&clone2, &store2, &commit_b, "linux")
            .unwrap()
            .record_id(),
        "inv-b-linux"
    );
    assert!(lookup_for_target(&clone2, &store2, &commit_b, "macos").is_err());
    assert_eq!(
        lookup_current_workunit(&clone2, &store2, &binding_b)
            .unwrap()
            .record_id(),
        "inv-b-full"
    );

    // 4. Revoke B full proof & supersede B linux target proof while leaving code history unchanged.
    revoke_sidecar_validation_proof(
        &sidecar1,
        &SidecarProofDispositionInput {
            target_record_id: &rec_b_full.event_id,
            target_record_digest: &rec_b_full.record_digest,
            target_task_id: task_id,
            candidate_sha: &commit_b,
            actor: "agent-a",
            reason: "post-hoc regression found",
            now_secs: 2500,
        },
    )
    .unwrap();
    supersede_sidecar_validation_proof(
        &sidecar1,
        &SidecarProofDispositionInput {
            target_record_id: &rec_b_linux.event_id,
            target_record_digest: &rec_b_linux.record_digest,
            target_task_id: task_id,
            candidate_sha: &commit_b,
            actor: "agent-a",
            reason: "superseded target check",
            now_secs: 2501,
        },
        None,
    )
    .unwrap();

    // Current-credit lookups MUST reject revoked/superseded B!
    let err_wu = lookup_current_workunit(&clone2, &store2, &binding_b)
        .unwrap_err()
        .to_string();
    assert!(err_wu.contains("WORKUNIT_PROOF_REVOKED"), "got: {err_wu}");
    let err_target = lookup_for_target(&clone2, &store2, &commit_b, "linux")
        .unwrap_err()
        .to_string();
    assert!(
        err_target.contains("TARGET_SCOPED_PROOF_SUPERSEDED"),
        "got: {err_target}"
    );
    // Retained historical evidence remains inspectable via lookup & lookup_record when authorized!
    let retained_full = lookup(&clone2, &store2, &commit_b).unwrap();
    assert_eq!(retained_full.record_id(), "inv-b-full");
    assert_eq!(
        lookup_record(&clone2, &store2, &commit_b, "inv-b-full")
            .unwrap()
            .record_digest(),
        rec_b_full.record_digest
    );
    // And completion applicability check explicitly rejects the revoked historical proof!
    assert!(
        check_sidecar_proof_applicable_for_completion(&sidecar2, &retained_full, &[], None)
            .is_err()
    );

    // 5. Out-of-order delivery: newer eligible proof first (ts=3000), older event delivered LAST (ts=1500).
    let rec_b_new = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-new",
        &task_binding,
        None,
    );
    let rec_b_older = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-older",
        &task_binding,
        None,
    );
    let rec_b_linux_new = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-linux-new",
        &task_binding,
        Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into(), "shared".into()],
        }),
    );
    let rec_b_linux_older = build_completion_record(
        &repo_id,
        &commit_b,
        &commit_a,
        "inv-b-linux-older",
        &task_binding,
        Some(TargetProofScope {
            target: "linux".into(),
            resolved_targets: vec!["linux".into(), "shared".into()],
        }),
    );
    append_record_to_sidecar(&sidecar1, &rec_b_new, 3000);
    append_record_to_sidecar(&sidecar1, &rec_b_linux_new, 3001);
    // Deliver older events LAST!
    append_record_to_sidecar(&sidecar1, &rec_b_older, 1500);
    append_record_to_sidecar(&sidecar1, &rec_b_linux_older, 1501);

    // Deterministic total order selects the newest eligible record (ts=3000/3001), NOT the last-delivered older one!
    assert_eq!(
        lookup(&clone2, &store2, &commit_b).unwrap().record_id(),
        "inv-b-new"
    );
    assert_eq!(
        lookup_current_workunit(&clone2, &store2, &binding_b)
            .unwrap()
            .record_id(),
        "inv-b-new"
    );
    assert_eq!(
        lookup_for_target(&clone2, &store2, &commit_b, "linux")
            .unwrap()
            .record_id(),
        "inv-b-linux-new"
    );

    // 6. Unrelated sibling task preserved & ZERO legacy SQLite DB created in either clone!
    let sidecar2_reopened = SidecarStateRepo::open(&sidecar2_dir).unwrap();
    let sibling = sidecar2_reopened
        .get_task(sibling_id)
        .unwrap()
        .expect("sibling task must be preserved");
    assert_eq!(sibling.title, "Unrelated sibling task");
    assert_eq!(sibling.status, "open");
    assert!(!clone1.join(".decapod/data/decapod.db").exists());
    assert!(!clone2.join(".decapod/data/decapod.db").exists());
}

#[test]
fn sidecar_lookups_fail_closed_for_hosted_cloud_backend() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("cloud-repo");
    std::fs::create_dir_all(repo.join(".decapod")).unwrap();
    let mut cfg = crate::cli::DecapodProjectConfig::default();
    cfg.repo.backend = Some(crate::cli::BackendType::Cloud);
    std::fs::write(
        repo.join(".decapod/config.toml"),
        toml::to_string(&cfg).unwrap(),
    )
    .unwrap();
    let store = Store {
        kind: super::super::store::StoreKind::Repo,
        root: repo.join(".decapod/data"),
    };
    let sha = "a".repeat(40);
    let err_target = lookup_for_target(&repo, &store, &sha, "linux")
        .unwrap_err()
        .to_string();
    assert!(
        err_target.contains("VALIDATION_HISTORY_BACKEND_UNSUPPORTED"),
        "expected fail-closed cloud rejection, got: {err_target}"
    );
    let base_rec = super::tests::record_for_sidecar_tests();
    let binding = ValidationBinding {
        repository: base_rec.proof.material.repository.clone(),
        candidate_sha: sha,
        governance_digest: base_rec.proof.governance_digest.clone(),
        trajectory_digest: base_rec.proof.trajectory_digest.clone(),
        trajectory_run_id: "run-cloud".into(),
        task: base_rec.task_binding.clone(),
        epoch: base_rec.validation_epoch.clone(),
        workunit_subject: None,
        requirement_binding: None,
    };
    let err_wu = lookup_current_workunit(&repo, &store, &binding)
        .unwrap_err()
        .to_string();
    assert!(
        err_wu.contains("VALIDATION_HISTORY_BACKEND_UNSUPPORTED"),
        "expected fail-closed cloud rejection, got: {err_wu}"
    );
}
