//! Regression tests for:
//! - #2477: Canonical governance document source provenance, per-commit unchanged-journal
//!   qualification, typed validation receipt qualification, and Git-backed hash-linked
//!   governance history deterministic read-only replay.
//! - #2606: Optional offline portable signed observation import/export adapter extending
//!   `native_boundary.rs` with zero elevation of readiness, custody, publication, or merge.

use decapod::core::custody;
use decapod::core::governance_document::{
    self, ActiveClaim, ChangeIdentity, Checkpoint, GovernanceDocument,
    checkpoint_history::{self, GovernanceHistoryRevisionStatus},
    merge_reconcile,
};
use decapod::core::interop::{
    native_boundary::{
        self, Boundary, HostGovernanceEntryRequest, Request as NativeBoundaryRequest,
    },
    portable_observation::{
        self, ConfiguredTrustStatus, LocalObservationContext, LocalValidationStatus,
        MAX_PORTABLE_OBSERVATION_BYTES, PortableObservationEnvelope, RedactedArtifactOmission,
        RingEd25519Verifier, SignatureStatus, SignerAssertedObservation,
        SubjectApplicabilityStatus, TrustedSignerKey, UnavailableObservationVerifier,
        WitnessIndependenceStatus,
    },
};
use decapod::core::observability_projections as obs;
use decapod::core::trajectory::{
    TrajectoryArtifact, TrajectoryProofStatus, TrajectoryVerdict, TrajectoryVerdicts,
};
use decapod::core::validate::ValidationReceipt;
use decapod::core::validation_epoch::ValidationEpochMetadata;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git_commit_as(root: &Path, author: &str, email: &str, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", author)
        .env("GIT_AUTHOR_EMAIL", email)
        .env("GIT_COMMITTER_NAME", author)
        .env("GIT_COMMITTER_EMAIL", email)
        .args(args)
        .output()
        .expect("git commit");
    assert!(
        out.status.success(),
        "git commit {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    git(root, &["rev-parse", "HEAD"])
}

fn init_repo() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path().to_path_buf();
    git(&root, &["init", "-b", "master"]);
    git(&root, &["config", "user.name", "Test Author"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    fs::create_dir_all(root.join(".decapod/data")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join(".gitignore"),
        ".decapod/data/\n.decapod/managed/governance-document.lock\n",
    )
    .unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbase_branch = \"master\"\nbackend = \"local\"\n",
    )
    .unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn base() -> u32 { 1 }\n").unwrap();
    git(&root, &["add", "."]);
    let base = git_commit_as(
        &root,
        "Base Author",
        "base@example.com",
        &["commit", "-m", "chore: base"],
    );
    (tmp, root, base)
}

fn canonical_doc(
    change_id: &str,
    base_commit: &str,
    run_id: &str,
    task_id: &str,
    modified_path: &str,
    intent_id: &str,
    claim_id: &str,
) -> GovernanceDocument {
    let mut doc = GovernanceDocument {
        change: Some(ChangeIdentity {
            id: change_id.to_string(),
            base_commit: base_commit.to_string(),
            target_base: "master".to_string(),
        }),
        ..GovernanceDocument::default()
    };
    let custody = custody::bootstrap_intent(
        intent_id,
        format!("Maintain invariant in {modified_path}"),
        format!("Enforce canonical source provenance for {modified_path}"),
        vec!["read-only".to_string()],
        vec![modified_path.to_string()],
    )
    .expect("bootstrap_intent");
    for (k, v) in &custody.intents {
        doc.intents
            .insert(k.clone(), serde_json::to_value(v).unwrap());
    }
    doc.claims.insert(
        claim_id.to_string(),
        ActiveClaim {
            statement: format!("{modified_path} satisfies canonical provenance"),
            falsifier: "Missing or unverified provenance link".to_string(),
            status: "supported".to_string(),
            proof_refs: vec![modified_path.to_string()],
            ..ActiveClaim::default()
        },
    );
    let mut traj = TrajectoryArtifact {
        schema_version: "1.1.0".to_string(),
        run_id: run_id.to_string(),
        intent_id: Some(intent_id.to_string()),
        task_id: Some(task_id.to_string()),
        original_intent: format!("Maintain invariant in {modified_path}"),
        derived_intent: format!("Enforce canonical source provenance for {modified_path}"),
        destination: Some("PR ready".to_string()),
        current_phase: Some("validation".to_string()),
        next_transitions: vec!["publish".to_string()],
        blockers: vec![],
        active_boundaries: vec!["read-only".to_string()],
        repo_scope: vec![modified_path.to_string()],
        inspected_files: vec![modified_path.to_string()],
        modified_files: vec![modified_path.to_string()],
        declared_commands: vec!["cargo test".to_string()],
        tool_calls: vec!["read_file".to_string()],
        loops: vec![],
        checks: vec![],
        evidence: vec![],
        shortcut_risk_signals: vec![],
        unresolved_assumptions: vec![],
        completion_claim: None,
        proof_status: TrajectoryProofStatus::NoChecksRun,
        verdicts: TrajectoryVerdicts {
            intent_alignment: TrajectoryVerdict::Unassessed,
            boundary_discipline: TrajectoryVerdict::Unassessed,
            shortcut_risk: TrajectoryVerdict::Unassessed,
            completion_proof: TrajectoryVerdict::Unassessed,
        },
        custody,
        execution_checkpoints: vec![],
        defect_dispositions: vec![],
        dependent_proofs: vec![],
        check_disclosures: vec![],
        intent_alignment_assessment: None,
        artifact_hash: String::new(),
    };
    traj.artifact_hash = traj.computed_hash_hex().unwrap();
    doc.sections.insert(
        "trajectory".to_string(),
        serde_json::to_value(&traj).unwrap(),
    );
    doc.sections.insert(
        "plan".to_string(),
        json!({
            "schema_version": "1.1.0",
            "title": format!("Canonical plan for {modified_path}"),
            "intent": format!("Enforce canonical source provenance for {modified_path}"),
            "state": "APPROVED",
            "todo_ids": [task_id],
            "proof_hooks": ["cargo test"],
            "unknowns": [],
            "human_questions": [],
            "stop_conditions": [],
            "unresolved_contradictions": [],
            "deferred_questions": [],
            "constraints": { "forbidden_paths": [], "file_touch_budget": null },
            "phases": [],
            "updated_at": "2026-12-20T00:00:00Z"
        }),
    );
    doc
}

fn make_typed_receipt(git_revision: &str, status: &str, fail_count: u32) -> ValidationReceipt {
    let epoch = ValidationEpochMetadata {
        schema_version: "1.0.0".to_string(),
        epoch_id: "ep_2477".to_string(),
        evaluator_identity: "decapod:0.196.4".to_string(),
        evaluator_set_hash: "sha256:eval".to_string(),
        constitution_version: "0.196.4".to_string(),
        constitution_hash: "sha256:const".to_string(),
        validation_profile: "default".to_string(),
        validation_profile_hash: "sha256:prof".to_string(),
        proof_rubric: "default".to_string(),
        proof_rubric_hash: "sha256:rub".to_string(),
        generated_specs_manifest_hash: "sha256:man".to_string(),
        generated_specs_fingerprint: "sha256:fp".to_string(),
        material_hashes: BTreeMap::new(),
    };
    let receipt = ValidationReceipt {
        schema_version: "1.0.0".to_string(),
        kind: "validation_receipt".to_string(),
        decapod_release: "0.196.4".to_string(),
        git_revision: git_revision.to_string(),
        repo_signal_fingerprint:
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
        trajectory_run_id: Some("run-canonical-1".to_string()),
        trajectory_artifact_hash: Some(
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        ),
        validation_epoch: epoch,
        status: status.to_string(),
        pass_count: if fail_count == 0 { 5 } else { 4 },
        fail_count,
        warn_count: 0,
        elapsed_ms: 42,
        drift_findings: Vec::new(),
        temporary_artifacts_cleaned: 0,
        failures: Some(Vec::new()),
        warnings: Some(Vec::new()),
        gate_timings: None,
        parallelism: Some(1),
        ci_prediction: None,
        receipt_hash: String::new(),
    };
    receipt
        .with_recomputed_hash()
        .expect("recompute receipt hash")
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .to_string();
            if rel == ".git" || rel.starts_with(".git/") {
                continue;
            }
            if path.is_dir() {
                walk(base, &path, out);
            } else if path.is_file() {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    walk(root, root, &mut out);
    out
}

#[test]
fn governance_history_2477_canonical_source_provenance_and_receipt_qualification() {
    let (_tmp, root, base) = init_repo();

    // Commit A: canonical GovernanceDocument with keyed intent, keyed claim, trajectory
    // modifying src/target.rs, and a valid typed ValidationReceipt for base (earlier commit).
    fs::write(root.join("src/target.rs"), "pub fn v1() -> u32 { 1 }\n").unwrap();
    let mut doc_a = canonical_doc(
        "change_2477_canonical",
        &base,
        "run-2477-a",
        "feat_2477_task_a",
        "src/target.rs",
        "intent_2477_a",
        "claim_2477_a",
    );
    let earlier_receipt = make_typed_receipt(&base, "ok", 0);
    doc_a.sections.insert(
        "validation".to_string(),
        serde_json::to_value(&earlier_receipt).unwrap(),
    );
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_a).unwrap(),
    )
    .unwrap();
    git(&root, &["add", "src/target.rs", ".decapod/governance.json"]);
    let digest_a = governance_document::material_digest(&root, &doc_a, None).unwrap();
    doc_a.checkpoints.push(Checkpoint {
        id: "cp-2477-a".to_string(),
        summary: "Canonical commit A".to_string(),
        input_digest: digest_a,
        proof_refs: vec!["src/target.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_a).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let commit_a = git_commit_as(
        &root,
        "Alice Canonical",
        "alice@example.com",
        &["commit", "-m", "feat: canonical commit A"],
    );

    // Commit B: unchanged .decapod/governance.json across a material edit without a new trailer.
    fs::write(
        root.join("src/target.rs"),
        "pub fn v2_unchanged_gov() -> u32 { 2 }\n",
    )
    .unwrap();
    git(&root, &["add", "src/target.rs"]);
    let commit_b = git_commit_as(
        &root,
        "Bob Uncheckpointed",
        "bob@example.com",
        &[
            "commit",
            "-m",
            "Revert \"feat: canonical commit A\"",
            "-m",
            &format!("This reverts commit {commit_a}."),
        ],
    );

    // Commit C: positive independently bound continuation using a structured Decapod-Checkpoint trailer.
    fs::write(
        root.join("src/target.rs"),
        "pub fn v3_trailer_bound() -> u32 { 3 }\n",
    )
    .unwrap();
    git(&root, &["add", "src/target.rs"]);
    let trailer_c = checkpoint_history::checkpoint_trailer(
        &root,
        "cp-2477-c-trailer",
        "fix: independently bound continuation C",
        vec!["src/target.rs".to_string()],
    )
    .expect("generate structured trailer for C");
    let commit_c = git_commit_as(
        &root,
        "Carol Bound",
        "carol@example.com",
        &[
            "commit",
            "-m",
            "fix: independently bound continuation C",
            "-m",
            &trailer_c,
        ],
    );

    // Commit D: canonical doc with malformed digest in typed ValidationReceipt + changed policy.
    fs::write(
        root.join("src/target.rs"),
        "pub fn v4_bad_receipt() -> u32 { 4 }\n",
    )
    .unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbase_branch = \"master\"\nbackend = \"local\"\n# policy changed\n",
    )
    .unwrap();
    let mut doc_d = doc_a.clone();
    let mut bad_receipt = make_typed_receipt(&commit_c, "ok", 0);
    bad_receipt.receipt_hash =
        "sha256:000000000000000000000000000000000000000000000000000000000000dead".to_string();
    doc_d.sections.insert(
        "validation".to_string(),
        serde_json::to_value(&bad_receipt).unwrap(),
    );
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_d).unwrap(),
    )
    .unwrap();
    git(
        &root,
        &[
            "add",
            "src/target.rs",
            ".decapod/config.toml",
            ".decapod/governance.json",
        ],
    );
    let commit_d = git_commit_as(
        &root,
        "Dave BadReceipt",
        "dave@example.com",
        &["commit", "-m", "chore: malformed receipt digest D"],
    );

    let before_snap = snapshot_tree(&root);

    // Query A: canonical keyed intent, keyed claim, trajectory run & task, earlier typed receipt.
    let proj_a = obs::project_evidence_ref(
        &root,
        &obs::EvidenceRefQuery {
            source_trace: Some(obs::SourceProvenanceQuery {
                commit: commit_a.clone(),
                path: "src/target.rs".to_string(),
                content_sha256: None,
                line_start: None,
                line_end: None,
                expected_repo_id: None,
                limit: 64,
                cursor: None,
                max_commits_scanned: 64,
            }),
            ..Default::default()
        },
    )
    .expect("project A");
    let sp_a = proj_a.source_provenance.as_ref().unwrap();
    assert!(sp_a.applicability.historical_governance_present);
    assert!(sp_a.applicability.historical_proof_receipt_present);
    assert_eq!(sp_a.applicability.historical_proof_passed, Some(true));
    assert!(!sp_a.applicability.grants_current_readiness);
    assert!(sp_a.applicability.policy_changed_since_revision);
    assert!(
        sp_a.links.iter().any(|l| {
            l.relationship_kind == "intent"
                && l.target_id == "intent_2477_a"
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Canonical keyed intent_2477_a must be resolved"
    );
    assert!(
        sp_a.links.iter().any(|l| {
            l.relationship_kind == "claim"
                && l.target_id == "claim_2477_a"
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Canonical keyed claim_2477_a must be resolved"
    );
    assert!(
        sp_a.links.iter().any(|l| {
            l.relationship_kind == "run"
                && l.target_id == "run-2477-a"
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Canonical trajectory run must be resolved"
    );
    assert!(
        sp_a.links.iter().any(|l| {
            l.relationship_kind == "task"
                && l.target_id == "feat_2477_task_a"
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Canonical trajectory task must be resolved"
    );
    assert!(
        sp_a.coverage
            .missing_or_unsupported_notes
            .iter()
            .any(|n| n.contains("evaluated commit") && n.contains(&base)),
        "Earlier receipt must explicitly disclose that it evaluated base, not commit A"
    );

    // Query B: inherited unchanged governance.json without trailer MUST NOT inherit A's executor/task/checkpoint.
    let proj_b = obs::project_evidence_ref(
        &root,
        &obs::EvidenceRefQuery {
            source_trace: Some(obs::SourceProvenanceQuery {
                commit: commit_b.clone(),
                path: "src/target.rs".to_string(),
                content_sha256: None,
                line_start: None,
                line_end: None,
                expected_repo_id: None,
                limit: 64,
                cursor: None,
                max_commits_scanned: 64,
            }),
            ..Default::default()
        },
    )
    .expect("project B");
    let sp_b = proj_b.source_provenance.as_ref().unwrap();
    let contrib_b = sp_b
        .links
        .iter()
        .find(|l| l.target_id == commit_b && l.is_revert)
        .expect("B revert contribution");
    assert_eq!(
        contrib_b.roles.author.as_deref(),
        Some("Bob Uncheckpointed <bob@example.com>")
    );
    assert_eq!(contrib_b.roles.executor, None);
    assert_eq!(contrib_b.roles.custody_holder, None);
    assert!(
        !sp_b.links.iter().any(|l| {
            l.commit_sha.as_deref() == Some(commit_b.as_str())
                && matches!(l.relationship_kind.as_str(), "task" | "run" | "checkpoint")
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Uncheckpointed child B must not inherit A's explicit task/run/checkpoint"
    );
    // A's facts remain discoverable under A!
    assert!(
        sp_b.links.iter().any(|l| {
            l.commit_sha.as_deref() == Some(commit_a.as_str())
                && l.relationship_kind == "checkpoint"
                && l.target_id == "cp-2477-a"
        }),
        "A's checkpoint must remain discoverable under commit A"
    );

    // Query C: positive independently bound continuation via structured Decapod-Checkpoint trailer.
    let proj_c = obs::project_evidence_ref(
        &root,
        &obs::EvidenceRefQuery {
            source_trace: Some(obs::SourceProvenanceQuery {
                commit: commit_c.clone(),
                path: "src/target.rs".to_string(),
                content_sha256: None,
                line_start: None,
                line_end: None,
                expected_repo_id: None,
                limit: 64,
                cursor: None,
                max_commits_scanned: 64,
            }),
            ..Default::default()
        },
    )
    .expect("project C");
    let sp_c = proj_c.source_provenance.as_ref().unwrap();
    assert!(
        sp_c.links.iter().any(|l| {
            l.commit_sha.as_deref() == Some(commit_c.as_str())
                && l.relationship_kind == "checkpoint"
                && l.target_id == "cp-2477-c-trailer"
                && l.link_class == obs::ProvenanceLinkClass::Explicit
        }),
        "Structured trailer on C must produce an explicit checkpoint bound to C"
    );

    // Query D: malformed digest in typed ValidationReceipt MUST NOT pass.
    let proj_d = obs::project_evidence_ref(
        &root,
        &obs::EvidenceRefQuery {
            source_trace: Some(obs::SourceProvenanceQuery {
                commit: commit_d.clone(),
                path: "src/target.rs".to_string(),
                content_sha256: None,
                line_start: None,
                line_end: None,
                expected_repo_id: None,
                limit: 64,
                cursor: None,
                max_commits_scanned: 64,
            }),
            ..Default::default()
        },
    )
    .expect("project D");
    let sp_d = proj_d.source_provenance.as_ref().unwrap();
    assert!(sp_d.applicability.historical_proof_receipt_present);
    assert_eq!(sp_d.applicability.historical_proof_passed, Some(false));
    assert!(!sp_d.applicability.grants_current_readiness);
    assert!(
        sp_d.coverage
            .missing_or_unsupported_notes
            .iter()
            .any(|n| n.contains("malformed_digest")),
        "Malformed receipt digest must be explicitly disclosed"
    );

    // Strictly read-only: working tree & .decapod files must be byte-identical.
    assert_eq!(before_snap, snapshot_tree(&root));
}

#[test]
fn governance_history_2477_git_backed_replay_fixture_matrix() {
    let (_tmp, root, base) = init_repo();

    // Branch 1: A -> B -> A (revert back to A's content) + unchanged journal across material change.
    fs::write(
        root.join("src/app.rs"),
        "pub fn state() -> &'static str { \"A\" }\n",
    )
    .unwrap();
    let mut doc_a = canonical_doc(
        "change_2477_replay",
        &base,
        "run-replay-1",
        "feat_replay_1",
        "src/app.rs",
        "intent_replay_1",
        "claim_replay_1",
    );
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_a).unwrap(),
    )
    .unwrap();
    git(&root, &["add", "src/app.rs", ".decapod/governance.json"]);
    let dig_a = governance_document::material_digest(&root, &doc_a, None).unwrap();
    doc_a.checkpoints.push(Checkpoint {
        id: "cp-a".to_string(),
        summary: "State A".to_string(),
        input_digest: dig_a,
        proof_refs: vec!["src/app.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_a).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let commit_a = git_commit_as(
        &root,
        "Alice",
        "a@example.com",
        &["commit", "-m", "feat: state A"],
    );

    // State B with new checkpoint
    fs::write(
        root.join("src/app.rs"),
        "pub fn state() -> &'static str { \"B\" }\n",
    )
    .unwrap();
    git(&root, &["add", "src/app.rs"]);
    let mut doc_b = doc_a.clone();
    let dig_b = governance_document::material_digest(&root, &doc_b, None).unwrap();
    doc_b.checkpoints.push(Checkpoint {
        id: "cp-b".to_string(),
        summary: "State B".to_string(),
        input_digest: dig_b,
        proof_refs: vec!["src/app.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_b).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let commit_b = git_commit_as(
        &root,
        "Alice",
        "a@example.com",
        &["commit", "-m", "feat: state B"],
    );

    // Revert back to A (A -> B -> A) with new checkpoint
    fs::write(
        root.join("src/app.rs"),
        "pub fn state() -> &'static str { \"A\" }\n",
    )
    .unwrap();
    git(&root, &["add", "src/app.rs"]);
    let mut doc_a2 = doc_b.clone();
    let dig_a2 = governance_document::material_digest(&root, &doc_a2, None).unwrap();
    doc_a2.checkpoints.push(Checkpoint {
        id: "cp-a2".to_string(),
        summary: "Revert back to state A".to_string(),
        input_digest: dig_a2,
        proof_refs: vec!["src/app.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_a2).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let commit_a2 = git_commit_as(
        &root,
        "Alice",
        "a@example.com",
        &["commit", "-m", "revert: back to A"],
    );

    // Unchanged journal across a material change (must be Unverified!)
    fs::write(
        root.join("src/app.rs"),
        "pub fn state() -> &'static str { \"UNCHECKPOINTED\" }\n",
    )
    .unwrap();
    git(&root, &["add", "src/app.rs"]);
    let commit_unchanged = git_commit_as(
        &root,
        "Bob",
        "b@example.com",
        &["commit", "-m", "fix: edit without checkpoint"],
    );

    // Replay with trusted commit = base
    let before = snapshot_tree(&root);
    let replay1 = checkpoint_history::replay_governance_history(&root, "HEAD", Some(&base), 64)
        .expect("replay linear history");
    let replay2 = checkpoint_history::replay_governance_history(&root, "HEAD", Some(&base), 64)
        .expect("replay linear history repeat");
    assert_eq!(
        replay1, replay2,
        "Deterministic read-only replay must be identical"
    );
    assert_eq!(replay1.digest, replay2.digest);
    assert!(replay1.read_only);
    assert!(!replay1.diverged_from_trusted);
    assert!(!replay1.shallow_or_grafted);
    assert_eq!(before, snapshot_tree(&root));

    let find = |sha: &str| replay1.revisions.iter().find(|n| n.commit == sha).unwrap();
    assert_eq!(find(&base).status, GovernanceHistoryRevisionStatus::Absent);
    assert_eq!(
        find(&commit_a).status,
        GovernanceHistoryRevisionStatus::Verified
    );
    assert_eq!(
        find(&commit_b).status,
        GovernanceHistoryRevisionStatus::Verified
    );
    assert_eq!(
        find(&commit_a2).status,
        GovernanceHistoryRevisionStatus::Verified
    );
    assert_ne!(
        find(&commit_a).journal_blob_oid,
        find(&commit_a2).journal_blob_oid,
        "A -> B -> A must preserve distinct journal blob identities"
    );
    assert_eq!(
        find(&commit_unchanged).status,
        GovernanceHistoryRevisionStatus::Unverified
    );
    assert!(!find(&commit_unchanged).journal_changed_from_parents);
    assert!(find(&commit_unchanged).material_changed_from_parents);

    // Concurrent parents with independent proof + reconciliation via merge_reconcile!
    git(&root, &["checkout", "-b", "branch-left", &commit_a]);
    fs::write(root.join("src/left.rs"), "pub fn left() -> u32 { 10 }\n").unwrap();
    git(&root, &["add", "src/left.rs"]);
    let mut doc_left = doc_a.clone();
    let dig_left = governance_document::material_digest(&root, &doc_left, None).unwrap();
    doc_left.checkpoints.push(Checkpoint {
        id: "cp-left".to_string(),
        summary: "Left branch proof".to_string(),
        input_digest: dig_left,
        proof_refs: vec!["src/left.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_left).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let _commit_left = git_commit_as(
        &root,
        "Left",
        "left@example.com",
        &["commit", "-m", "feat: left"],
    );

    git(&root, &["checkout", "-b", "branch-right", &commit_a]);
    fs::write(root.join("src/right.rs"), "pub fn right() -> u32 { 20 }\n").unwrap();
    git(&root, &["add", "src/right.rs"]);
    let mut doc_right = doc_a.clone();
    let dig_right = governance_document::material_digest(&root, &doc_right, None).unwrap();
    doc_right.checkpoints.push(Checkpoint {
        id: "cp-right".to_string(),
        summary: "Right branch proof".to_string(),
        input_digest: dig_right,
        proof_refs: vec!["src/right.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&doc_right).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let _commit_right = git_commit_as(
        &root,
        "Right",
        "right@example.com",
        &["commit", "-m", "feat: right"],
    );

    // Merge branch-left into branch-right and reconcile .decapod/governance.json
    let merge_out = Command::new("git")
        .current_dir(&root)
        .args(["merge", "--no-commit", "--no-ff", "branch-left"])
        .output()
        .expect("git merge");
    assert!(
        !merge_out.status.success(),
        "governance.json should conflict before reconciliation"
    );
    let mut reconciled = merge_reconcile::reconcile_merge(&root).expect("reconcile_merge succeeds");
    git(
        &root,
        &[
            "add",
            "src/left.rs",
            "src/right.rs",
            ".decapod/governance.json",
        ],
    );
    let dig_merge = governance_document::material_digest(&root, &reconciled, None).unwrap();
    reconciled.checkpoints.push(Checkpoint {
        id: "cp-merge".to_string(),
        summary: "Reconciled concurrent parents".to_string(),
        input_digest: dig_merge,
        proof_refs: vec!["src/left.rs".to_string(), "src/right.rs".to_string()],
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&reconciled).unwrap(),
    )
    .unwrap();
    git(&root, &["add", ".decapod/governance.json"]);
    let commit_merge = git_commit_as(
        &root,
        "Merger",
        "m@example.com",
        &["commit", "-m", "merge: reconcile left and right"],
    );

    let merge_replay =
        checkpoint_history::replay_governance_history(&root, &commit_merge, Some(&base), 64)
            .expect("replay reconciled merge");
    let merge_node = merge_replay
        .revisions
        .iter()
        .find(|n| n.commit == commit_merge)
        .unwrap();
    assert_eq!(merge_node.parents.len(), 2);
    assert_eq!(merge_node.status, GovernanceHistoryRevisionStatus::Verified);
    assert!(merge_node.checkpoint_ids.contains(&"cp-left".to_string()));
    assert!(merge_node.checkpoint_ids.contains(&"cp-right".to_string()));
    assert!(merge_node.checkpoint_ids.contains(&"cp-merge".to_string()));

    // Divergence from a caller-supplied trusted commit (commit_b is NOT an ancestor of commit_merge)
    let diverged =
        checkpoint_history::replay_governance_history(&root, &commit_merge, Some(&commit_b), 64)
            .expect("replay diverged");
    assert!(diverged.diverged_from_trusted);
    assert!(
        diverged
            .revisions
            .iter()
            .all(|n| n.status == GovernanceHistoryRevisionStatus::DivergedFromTrusted)
    );

    // Shallow clone (--depth=1): must distinguish inaccessible history!
    let shallow_tmp = TempDir::new().expect("shallow tempdir");
    let shallow_dir = shallow_tmp.path().join("shallow");
    let clone_url = format!("file://{}", root.display());
    let clone_out = Command::new("git")
        .args(["clone", "--depth=1", "--no-single-branch", &clone_url])
        .arg(&shallow_dir)
        .output()
        .expect("shallow clone");
    assert!(
        clone_out.status.success(),
        "shallow clone failed: {}",
        String::from_utf8_lossy(&clone_out.stderr)
    );
    let shallow_replay =
        checkpoint_history::replay_governance_history(&shallow_dir, "HEAD", None, 64)
            .expect("replay shallow");
    assert!(shallow_replay.shallow_or_grafted);
    assert!(
        shallow_replay
            .revisions
            .iter()
            .all(|n| n.status == GovernanceHistoryRevisionStatus::Inaccessible)
    );
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sign_envelope(
    keypair: &Ed25519KeyPair,
    signer_id: &str,
    profile_version: &str,
    obs: &SignerAssertedObservation,
) -> Vec<u8> {
    let payload_json = serde_json::to_string(obs).unwrap();
    let sig = keypair.sign(payload_json.as_bytes());
    let env = PortableObservationEnvelope {
        profile_version: profile_version.to_string(),
        algorithm: "ed25519".to_string(),
        signer_id: signer_id.to_string(),
        public_key_hex: hex_encode(keypair.public_key().as_ref()),
        payload_json,
        signature_hex: hex_encode(sig.as_ref()),
    };
    serde_json::to_vec(&env).unwrap()
}

#[test]
fn portable_observation_2606_offline_import_export_and_zero_elevation() {
    let (_tmp, root, base) = init_repo();
    let data_root = root.join(".decapod/data");
    let base_tree = git(&root, &["rev-parse", &format!("{base}^{{tree}}")]);

    // Compatibility report must record supported versions, atrib ref, fixture licensing, zero elevation.
    let report = portable_observation::compatibility_report();
    assert_eq!(
        report.atrib_conformance_reference_commit,
        "4a4eb11c72c5cd2892eb08c556855f3396be693f"
    );
    assert!(
        report
            .supported_versions
            .contains(&"atrib.observation.v1".to_string())
    );
    assert!(!report.requires_network);
    assert!(!report.requires_new_signing_infrastructure);
    assert!(!report.authority_limits.grants_validation_credit);
    assert!(!report.authority_limits.grants_readiness);
    assert!(!report.authority_limits.grants_custody);
    assert!(!report.authority_limits.grants_publication_authority);
    assert!(!report.authority_limits.grants_merge_authority);

    let rng = SystemRandom::new();
    let trusted_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let trusted_kp = Ed25519KeyPair::from_pkcs8(trusted_pkcs8.as_ref()).unwrap();
    let unknown_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let unknown_kp = Ed25519KeyPair::from_pkcs8(unknown_pkcs8.as_ref()).unwrap();

    let trusted_signers = vec![TrustedSignerKey {
        signer_id: "ci-witness-ed25519".to_string(),
        public_key_hex: hex_encode(trusted_kp.public_key().as_ref()),
        trusted: true,
        independent_witness: true,
    }];
    let local_ctx = LocalObservationContext {
        local_repo_id: "DecapodLabs/decapod".to_string(),
        local_revision: Some(base.clone()),
        local_tree: Some(base_tree.clone()),
        local_run_id: Some("local-run-01".to_string()),
        local_validation: LocalValidationStatus::NotEvaluated,
    };

    // Snapshot governance.json (absent) and host entry/readiness decision BEFORE any imports.
    let entry_req = HostGovernanceEntryRequest {
        project_trusted: true,
        expected_release: String::new(),
        explicit_init_permitted: false,
        cloud_authorization_present: false,
    };
    let entry_before = native_boundary::evaluate_host_governance_entry(&root, &entry_req);
    let gov_exists_before = root.join(".decapod/governance.json").exists();

    // 1. Valid signed observation + offline export + idempotent re-import.
    let valid_obs = SignerAssertedObservation {
        event_id: "evt-atrib-001".to_string(),
        source: Some("atrib-synthetic-harness".to_string()),
        subject_repo: Some("DecapodLabs/decapod".to_string()),
        revision: Some(base.clone()),
        tree: Some(base_tree.clone()),
        run_id: Some("ext-run-1".to_string()),
        action: Some("cargo_test".to_string()),
        scope: Some("unit".to_string()),
        outcome: Some("passed".to_string()),
        summary: Some("Synthetic atrib-compatible observation".to_string()),
        recorded_at: Some("2026-12-20T22:00:00Z".to_string()),
        redacted_artifacts: vec![RedactedArtifactOmission {
            artifact_id: "private-ci-log-1".to_string(),
            digest_sha256: "a".repeat(64),
            omission_reason: "non-disclosable private runner log omitted by policy".to_string(),
        }],
    };
    let raw_valid = sign_envelope(
        &trusted_kp,
        "ci-witness-ed25519",
        "atrib.observation.v1",
        &valid_obs,
    );
    let rec1 = portable_observation::import_portable_observation(
        &data_root,
        &raw_valid,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import valid observation");
    assert_eq!(rec1.signature_status, SignatureStatus::Verified);
    assert_eq!(
        rec1.configured_trust,
        ConfiguredTrustStatus::ConfiguredTrusted
    );
    assert_eq!(
        rec1.subject_applicability,
        SubjectApplicabilityStatus::MatchesCurrentSubject
    );
    assert_eq!(
        rec1.witness_independence,
        WitnessIndependenceStatus::ExternalSignedObservation
    );
    assert_eq!(rec1.local_validation, LocalValidationStatus::NotEvaluated);
    assert!(!rec1.idempotent_replay);
    assert!(!rec1.authority_limits.grants_validation_credit);
    assert!(!rec1.authority_limits.grants_readiness);
    assert!(!rec1.authority_limits.grants_custody);
    assert!(!rec1.authority_limits.grants_publication_authority);
    assert!(!rec1.authority_limits.grants_merge_authority);
    assert!(!rec1.authority_limits.admits_effects);
    assert!(!rec1.authority_limits.available_for_proof);

    // Offline export round-trip preserves exact signed bytes; repeated import is idempotent.
    let (exported_bytes, exported_rec) =
        portable_observation::export_portable_observation(&data_root, &rec1.raw_envelope_sha256)
            .expect("export observation");
    assert_eq!(exported_bytes, raw_valid);
    assert_eq!(exported_rec.raw_envelope_sha256, rec1.raw_envelope_sha256);
    let rec1_repeat = portable_observation::import_portable_observation(
        &data_root,
        &exported_bytes,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("idempotent re-import");
    assert!(rec1_repeat.idempotent_replay);
    assert_eq!(rec1_repeat.raw_envelope_sha256, rec1.raw_envelope_sha256);

    // 2. Unknown signer.
    let mut unknown_obs = valid_obs.clone();
    unknown_obs.event_id = "evt-unknown-signer".to_string();
    let raw_unknown = sign_envelope(&unknown_kp, "stranger-signer", "1.0.0", &unknown_obs);
    let rec_unknown = portable_observation::import_portable_observation(
        &data_root,
        &raw_unknown,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import unknown signer");
    assert_eq!(rec_unknown.signature_status, SignatureStatus::Verified);
    assert_eq!(
        rec_unknown.configured_trust,
        ConfiguredTrustStatus::UnknownSigner
    );
    assert_eq!(
        rec_unknown.witness_independence,
        WitnessIndependenceStatus::Unknown
    );

    // 3. Corrupt signature bytes.
    let mut env_corrupt: PortableObservationEnvelope = serde_json::from_slice(&raw_valid).unwrap();
    env_corrupt.signature_hex = "00".repeat(64);
    let raw_corrupt = serde_json::to_vec(&env_corrupt).unwrap();
    let rec_corrupt = portable_observation::import_portable_observation(
        &data_root,
        &raw_corrupt,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import corrupt signature");
    assert_eq!(
        rec_corrupt.signature_status,
        SignatureStatus::InvalidSignature
    );

    // 4. Wrong revision.
    let mut wrong_rev_obs = valid_obs.clone();
    wrong_rev_obs.event_id = "evt-wrong-rev".to_string();
    wrong_rev_obs.revision = Some("1111111111111111111111111111111111111111".to_string());
    let raw_wrong_rev = sign_envelope(&trusted_kp, "ci-witness-ed25519", "1.0.0", &wrong_rev_obs);
    let rec_wrong_rev = portable_observation::import_portable_observation(
        &data_root,
        &raw_wrong_rev,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import wrong rev");
    assert_eq!(
        rec_wrong_rev.subject_applicability,
        SubjectApplicabilityStatus::WrongRevision
    );
    assert!(!rec_wrong_rev.local_association.matched_revision);

    // 5. Repeated event across runs.
    let mut repeat_run_obs = valid_obs.clone();
    repeat_run_obs.run_id = Some("ext-run-2".to_string());
    let raw_repeat_run = sign_envelope(&trusted_kp, "ci-witness-ed25519", "1.0.0", &repeat_run_obs);
    let rec_repeat_run = portable_observation::import_portable_observation(
        &data_root,
        &raw_repeat_run,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import repeated event across runs");
    assert!(rec_repeat_run.repeated_event_across_runs);
    assert!(
        rec_repeat_run
            .prior_run_ids_for_event
            .contains(&"ext-run-1".to_string())
    );

    // 6. Conflicting claim + valid signed report of a FAILED check MUST remain failed!
    let mut failed_obs = valid_obs.clone();
    failed_obs.event_id = "evt-valid-signed-fail".to_string();
    failed_obs.outcome = Some("failed".to_string());
    let raw_failed = sign_envelope(&trusted_kp, "ci-witness-ed25519", "1.0.0", &failed_obs);
    let rec_failed = portable_observation::import_portable_observation(
        &data_root,
        &raw_failed,
        &trusted_signers,
        &local_ctx,
        &RingEd25519Verifier,
    )
    .expect("import valid signed failed check");
    assert_eq!(rec_failed.signature_status, SignatureStatus::Verified);
    assert_eq!(
        rec_failed.signer_asserted.outcome.as_deref(),
        Some("failed")
    );
    assert!(
        !rec_failed.conflicting_claims.is_empty(),
        "Conflicting passed vs failed claim for same subject/action/scope must be surfaced"
    );

    // 7. Unavailable verifier.
    let mut unavail_obs = valid_obs.clone();
    unavail_obs.event_id = "evt-unavail-verifier".to_string();
    let raw_unavail = sign_envelope(&trusted_kp, "ci-witness-ed25519", "1.0.0", &unavail_obs);
    let rec_unavail = portable_observation::import_portable_observation(
        &data_root,
        &raw_unavail,
        &trusted_signers,
        &local_ctx,
        &UnavailableObservationVerifier,
    )
    .expect("import with unavailable verifier");
    assert_eq!(
        rec_unavail.signature_status,
        SignatureStatus::VerifierUnavailable
    );

    // 8. Oversized, malformed, unsupported version, and secret-bearing payloads rejected BEFORE persistence.
    let oversized = vec![b' '; MAX_PORTABLE_OBSERVATION_BYTES + 1];
    assert!(
        portable_observation::import_portable_observation(
            &data_root,
            &oversized,
            &trusted_signers,
            &local_ctx,
            &RingEd25519Verifier,
        )
        .is_err()
    );
    assert!(
        portable_observation::import_portable_observation(
            &data_root,
            b"{not valid json",
            &trusted_signers,
            &local_ctx,
            &RingEd25519Verifier,
        )
        .is_err()
    );
    let raw_unsupported_ver =
        sign_envelope(&trusted_kp, "ci-witness-ed25519", "99.0.0", &valid_obs);
    assert!(
        portable_observation::import_portable_observation(
            &data_root,
            &raw_unsupported_ver,
            &trusted_signers,
            &local_ctx,
            &RingEd25519Verifier,
        )
        .is_err()
    );
    let mut secret_obs = valid_obs.clone();
    secret_obs.event_id = "evt-secret".to_string();
    secret_obs.summary = Some("leaked token ghp_123456789012345678901234567890123456".to_string());
    let raw_secret = sign_envelope(&trusted_kp, "ci-witness-ed25519", "1.0.0", &secret_obs);
    assert!(
        portable_observation::import_portable_observation(
            &data_root,
            &raw_secret,
            &trusted_signers,
            &local_ctx,
            &RingEd25519Verifier,
        )
        .is_err()
    );

    // 9. NativeBoundary integration: import + export through native_boundary::execute never elevates
    //    publication_ready or merge_authorized!
    let nb_import = native_boundary::execute(
        &root,
        NativeBoundaryRequest {
            schema_version: "decapod.native-boundary.v1".to_string(),
            agent_id: "host-adapter-test".to_string(),
            timeout_seconds: 30,
            boundary: Boundary::ImportPortableObservation {
                raw_envelope_json: String::from_utf8(raw_valid.clone()).unwrap(),
                trusted_signers: trusted_signers.clone(),
                local_context: local_ctx.clone(),
                verifier_available: true,
            },
        },
    )
    .expect("native boundary import");
    assert!(!nb_import.publication_ready);
    assert!(!nb_import.merge_authorized);

    let nb_export = native_boundary::execute(
        &root,
        NativeBoundaryRequest {
            schema_version: "decapod.native-boundary.v1".to_string(),
            agent_id: "host-adapter-test".to_string(),
            timeout_seconds: 30,
            boundary: Boundary::ExportPortableObservation {
                raw_envelope_sha256: rec1.raw_envelope_sha256.clone(),
            },
        },
    )
    .expect("native boundary export");
    assert!(!nb_export.publication_ready);
    assert!(!nb_export.merge_authorized);

    // 10. Zero-elevation proof: host entry/readiness/custody decision and governance.json state
    //     are IDENTICAL before and after every import!
    let entry_after = native_boundary::evaluate_host_governance_entry(&root, &entry_req);
    assert_eq!(entry_before, entry_after);
    assert_eq!(
        gov_exists_before,
        root.join(".decapod/governance.json").exists()
    );
}
