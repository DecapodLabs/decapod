// Moved from src/decapod/core/completion_evidence.rs
use super::*;
use tempfile::tempdir;

fn fixture() -> CompletionEvidenceRecord {
    CompletionEvidenceRecord {
        schema_version: COMPLETION_EVIDENCE_SCHEMA_VERSION.to_string(),
        task_id: "task-1".to_string(),
        workunit_hash: "sha256:workunit".to_string(),
        intent_ref: "INTENT.md".to_string(),
        spec_refs: vec!["b".to_string(), "a".to_string(), "a".to_string()],
        state_refs: vec!["state.json".to_string()],
        proof_plan: vec!["b".to_string(), "a".to_string()],
        proof_results: vec![CompletionProofEvidence {
            gate: "a".to_string(),
            status: "pass".to_string(),
            artifact_ref: None,
            artifact: None,
        }],
        capsule: CapsuleEvidence {
            path: ".decapod/managed/context/task-1.json".to_string(),
            capsule_hash: "sha256:capsule".to_string(),
            policy_hash: "sha256:policy".to_string(),
            policy_version: "1".to_string(),
            repo_revision: "revision".to_string(),
        },
        repository: RepositoryEvidence {
            head_revision: "head".to_string(),
            base_revision: Some("base".to_string()),
            changed_paths: vec!["b".to_string(), "a".to_string()],
            working_tree: Vec::new(),
        },
        validation_epoch: ValidationEpochEvidence {
            epoch_id: "epoch".to_string(),
            epoch_hash: "sha256:epoch".to_string(),
        },
        unresolved_claims: vec![UnresolvedClaim {
            kind: "unknown".to_string(),
            text: "later".to_string(),
        }],
        plan_hash: None,
        evidence_hash: String::new(),
    }
}

#[test]
fn canonical_hash_is_stable_and_excludes_stored_hash() {
    let record = fixture();
    let hashed = record.with_recomputed_hash().expect("hash record");
    assert_eq!(
        record.computed_hash_hex().unwrap(),
        hashed.computed_hash_hex().unwrap()
    );
    assert_eq!(hashed.evidence_hash, hashed.computed_hash_hex().unwrap());
}

#[test]
fn canonical_hash_ignores_order_of_repeated_fields() {
    let record = fixture();
    let mut reordered = record.clone();
    reordered.spec_refs.reverse();
    reordered.proof_plan.reverse();
    reordered.repository.changed_paths.reverse();
    assert_eq!(
        record.computed_hash_hex().unwrap(),
        reordered.computed_hash_hex().unwrap()
    );
}

#[test]
fn proof_artifact_changes_are_reported_as_altered() {
    let directory = tempdir().expect("temp directory");
    let artifact_path = directory.path().join("proof.txt");
    fs::write(&artifact_path, "original").expect("write artifact");
    let digest = digest_reference(directory.path(), "proof.txt").expect("digest artifact");
    let result = CompletionProofEvidence {
        gate: "proof".to_string(),
        status: "pass".to_string(),
        artifact_ref: Some("proof.txt".to_string()),
        artifact: Some(digest),
    };
    fs::write(&artifact_path, "altered").expect("alter artifact");
    let mut checks = Vec::new();
    assert_eq!(
        verify_proof_artifacts(directory.path(), &[result], &mut checks),
        "altered"
    );
    assert_eq!(checks[0].status, "fail");
}

#[test]
fn missing_proof_artifact_is_reported_as_incomplete() {
    let directory = tempdir().expect("temp directory");
    let result = CompletionProofEvidence {
        gate: "proof".to_string(),
        status: "pass".to_string(),
        artifact_ref: Some("missing.txt".to_string()),
        artifact: None,
    };
    let mut checks = Vec::new();
    assert_eq!(
        verify_proof_artifacts(directory.path(), &[result], &mut checks),
        "incomplete"
    );
    assert_eq!(checks[0].status, "fail");
}

#[test]
fn artifact_reference_cannot_escape_repository_root() {
    let directory = tempdir().expect("temp directory");
    assert!(safe_reference_path(directory.path(), "../outside.txt").is_err());
}

#[test]
fn portable_source_repository_id_does_not_carry_remote_credentials() {
    assert_eq!(
        sanitized_source_repository_id("https://token:secret@github.com/org/repo.git"),
        Some("https://github.com/org/repo.git".to_string())
    );
    assert_eq!(
        sanitized_source_repository_id("git@github.com:org/repo.git"),
        Some("ssh://github.com/org/repo.git".to_string())
    );
}

#[test]
fn portable_envelope_is_tamper_evident_and_fails_closed_without_local_binding() {
    let record = fixture().with_recomputed_hash().expect("record hash");
    let envelope = PortableCompletionEvidence {
        schema_version: COMPLETION_EVIDENCE_SCHEMA_VERSION.to_string(),
        source_repository: SourceRepositoryBinding {
            repository_id: Some("https://example.invalid/source".to_string()),
            head_revision: record.repository.head_revision.clone(),
            base_revision: record.repository.base_revision.clone(),
        },
        record,
        capsule_artifact: FileDigest {
            path: ".decapod/managed/context/task-1.json".to_string(),
            sha256: "sha256:capsule".to_string(),
            size: 1,
        },
        proof_artifacts: Vec::new(),
        artifact_contents: Vec::new(),
        envelope_hash: String::new(),
    }
    .with_recomputed_hash()
    .expect("envelope hash");
    validate_portable_evidence(&envelope).expect("valid envelope");

    let directory = tempdir().expect("temp directory");
    let report = verify_portable_evidence(
        directory.path(),
        "task-1",
        &envelope,
        &directory.path().join("import.json"),
    )
    .expect("portable report");
    assert_eq!(report.structural_status, "structurally_valid");
    assert_eq!(report.local_decision, "rejected");

    let mut tampered = envelope;
    tampered.source_repository.repository_id = Some("tampered".to_string());
    assert!(validate_portable_evidence(&tampered).is_err());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn local_record_replays_and_detects_artifact_change() {
    let (_directory, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let root = root.as_path();
    let proof_path = root.join(".decapod/data/portable-proof.txt");

    let record = build_record(root, task).expect("build record");
    let record_path = write_record(root, &record).expect("write record");
    let report = verify_record(root, task, &record_path).expect("verify record");
    assert_eq!(report.status, "current");
    assert!(
        report
            .checks
            .iter()
            .any(|check| check.name == "living_specs_evidence" && check.status == "pass"),
        "completion evidence must evaluate living-specs proof material: {:?}",
        report.checks
    );

    // Export outside the source repository, but never directly into the
    // shared system temp directory or a filename shared by parallel tests.
    let export_directory = tempdir().expect("portable evidence directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(export_directory.path(), fs::Permissions::from_mode(0o700))
            .expect("private portable evidence fixture");
    }
    let portable_path = export_directory.path().join("completion-evidence.json");
    assert!(!portable_path.starts_with(root));
    let envelope =
        export_record(root, task, &record_path, &portable_path).expect("export portable evidence");
    assert_eq!(envelope.record.evidence_hash, record.evidence_hash);
    assert_eq!(envelope.artifact_contents.len(), 2);
    let imported = read_portable_evidence(&portable_path).expect("read portable evidence");
    assert_eq!(imported.envelope_hash, envelope.envelope_hash);
    let (_, report) = import_record(root, task, &portable_path).expect("import evidence");
    // Importing genuine current evidence into its own governed repository is
    // admissible only because the receiver independently reconstructs the
    // existing canonical proof. The portable envelope grants no new authority.
    assert_eq!(report.local_decision, "accepted");
    assert!(report.decision_path.ends_with(".decision.json"));
    assert_eq!(report.custody_paths.len(), 2);
    let decision_path = root.join(&report.decision_path);
    let original_decision = fs::read(&decision_path).expect("original receiver decision");

    fs::write(&proof_path, "altered\n").expect("alter proof");
    let report = verify_record(root, task, &record_path).expect("verify altered record");
    assert_eq!(report.status, "altered");
    let report = verify_portable_evidence(root, task, &imported, &portable_path)
        .expect("reconstruct current receiver decision");
    assert_eq!(report.local_decision, "rejected");
    assert!(
        report.checks.iter().any(|check| {
            check.name == "local:proof_artifact:.decapod/data/portable-proof.txt"
                && check.status == "fail"
        }),
        "the imported original bytes must not repair the receiver's altered artifact: {:?}",
        report.checks
    );
    let error =
        import_record(root, task, &portable_path).expect_err("retain immutable old decision");
    assert!(error.to_string().contains("receiver decision is immutable"));
    assert_eq!(fs::read(&decision_path).unwrap(), original_decision);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn issue_2526_staged_index_divergence_and_working_state_transitions_invalidate_receipts() {
    // Part 1: Direct regression for leading-space preservation on first-line unstaged
    // `git status --porcelain` entries and staged-vs-unstaged (`MM`) index binding.
    let scratch = tempdir().expect("scratch repo");
    let sroot = scratch.path();
    let run_git_in = |dir: &Path, args: &[&str]| -> String {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    run_git_in(sroot, &["init", "-b", "master"]);
    fs::write(sroot.join("src_first.txt"), "baseline-0\n").unwrap();
    run_git_in(sroot, &["add", "src_first.txt"]);
    run_git_in(sroot, &["commit", "-m", "baseline"]);

    // First-line unstaged modification (" M src_first.txt") must preserve full path!
    fs::write(sroot.join("src_first.txt"), "state-A\n").unwrap();
    let entries_unstaged = capture_working_tree_entries(sroot, Path::new("")).unwrap();
    assert_eq!(entries_unstaged.len(), 1);
    assert_eq!(entries_unstaged[0].path, "src_first.txt");
    assert_eq!(entries_unstaged[0].git_status.as_deref(), Some(" M"));
    assert_eq!(entries_unstaged[0].index_sha256, None);

    // Stage state-B in Git index, then restore disk bytes back to state-A ("MM"):
    // disk bytes match state-A, yet `git_status` + `index_sha256` distinguish the states!
    fs::write(sroot.join("src_first.txt"), "state-B\n").unwrap();
    run_git_in(sroot, &["add", "src_first.txt"]);
    fs::write(sroot.join("src_first.txt"), "state-A\n").unwrap();
    let entries_mm = capture_working_tree_entries(sroot, Path::new("")).unwrap();
    assert_eq!(entries_mm.len(), 1);
    assert_eq!(entries_mm[0].path, "src_first.txt");
    assert_eq!(entries_mm[0].git_status.as_deref(), Some("MM"));
    assert_eq!(entries_mm[0].sha256, entries_unstaged[0].sha256);
    assert_eq!(
        entries_mm[0].index_sha256.as_deref(),
        Some(format!("sha256:{:x}", Sha256::digest(b"state-B\n")).as_str())
    );
    assert_ne!(entries_unstaged, entries_mm);

    // Part 2: End-to-end verified completion evidence transitions at unchanged HEAD.
    let (_directory, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let root = root.as_path();

    // Baseline verified clean state A: build and verify record for state A.
    let record_a = build_record(root, task).expect("build record state A");
    let record_path = write_record(root, &record_a).expect("write record A");
    assert_eq!(
        verify_record(root, task, &record_path).unwrap().status,
        "current"
    );

    // Select an existing tracked source file in the verified fixture.
    let tracked_list = run_git_in(root, &["ls-files"]);
    let rel_target = tracked_list
        .lines()
        .find(|p| !p.starts_with(".decapod/") && *p != ".gitignore" && !p.is_empty())
        .expect("tracked source file in verified fixture")
        .to_string();
    let target = root.join(&rel_target);
    let orig_bytes = fs::read(&target).expect("read original tracked file");
    let head_before = run_git_in(root, &["rev-parse", "HEAD"]);

    // 1. Relevant unstaged edit produces state B while HEAD is unchanged -> state_mismatch.
    let mut state_b = orig_bytes.clone();
    state_b.extend_from_slice(b"\n# state-B-2526\n");
    fs::write(&target, &state_b).unwrap();
    assert_eq!(head_before, run_git_in(root, &["rev-parse", "HEAD"]));
    let dirty_entries = capture_working_tree_entries(root, &record_path).unwrap();
    let dirty_entry = dirty_entries
        .iter()
        .find(|e| e.path == rel_target)
        .expect("modified tracked file present with intact filename");
    assert_eq!(dirty_entry.git_status.as_deref(), Some(" M"));
    let rep_b = verify_record(root, task, &record_path).unwrap();
    assert_ne!(
        rep_b.status, "current",
        "unstaged edit B at unchanged HEAD must invalidate prior receipt A: {:?}",
        rep_b.checks
    );
    assert!(
        rep_b
            .checks
            .iter()
            .any(|c| c.name == "repository_state" && c.status == "fail"),
        "unstaged edit B must fail repository_state check: {:?}",
        rep_b.checks
    );

    // 2. Staged vs unstaged split (`MM`): stage state B into Git index, then restore disk
    //    bytes back to state A -> MUST stay `state_mismatch` because staged index holds B!
    run_git_in(root, &["add", &rel_target]);
    fs::write(&target, &orig_bytes).unwrap();
    let mm_entries = capture_working_tree_entries(root, &record_path).unwrap();
    let mm_entry = mm_entries
        .iter()
        .find(|e| e.path == rel_target)
        .expect("staged+restored file present as MM");
    assert_eq!(mm_entry.git_status.as_deref(), Some("MM"));
    assert_eq!(
        mm_entry.index_sha256.as_deref(),
        Some(format!("sha256:{:x}", Sha256::digest(&state_b)).as_str())
    );
    let rep_mm = verify_record(root, task, &record_path).unwrap();
    assert_ne!(
        rep_mm.status, "current",
        "staged index holding B while disk holds A must not satisfy state A receipt: {:?}",
        rep_mm.checks
    );
    assert!(
        rep_mm
            .checks
            .iter()
            .any(|c| c.name == "repository_state" && c.status == "fail"),
        "staged-vs-unstaged MM split must fail repository_state check: {:?}",
        rep_mm.checks
    );

    // 3. Changed-and-restored state (unstage index back to HEAD + disk restored to A):
    //    matches state A again cleanly!
    run_git_in(root, &["reset", "HEAD", "--", &rel_target]);
    assert_eq!(
        verify_record(root, task, &record_path).unwrap().status,
        "current"
    );

    // 4. Partial observation (deleted proof artifact) -> incomplete, then restore -> current.
    let proof_path = root.join(".decapod/data/portable-proof.txt");
    let orig_proof = fs::read(&proof_path).unwrap();
    fs::remove_file(&proof_path).unwrap();
    assert_eq!(
        verify_record(root, task, &record_path).unwrap().status,
        "incomplete"
    );
    fs::write(&proof_path, orig_proof).unwrap();
    assert_eq!(
        verify_record(root, task, &record_path).unwrap().status,
        "current"
    );

    // 5. Changed check requirement (additional gate in workunit proof_plan) -> altered.
    let mut gates = workunit::load_workunit(root, task).unwrap().proof_plan;
    gates.push("new_required_gate".to_string());
    workunit::set_proof_plan(root, task, &gates).unwrap();
    assert_eq!(
        verify_record(root, task, &record_path).unwrap().status,
        "altered"
    );
}
