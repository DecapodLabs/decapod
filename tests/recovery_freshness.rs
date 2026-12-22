//! Regression probes for recovery across a host boundary.
use decapod::core::evidence_recovery::*;
use decapod::core::fleet_workforce::{IncidentRootCauseBundle, generate_postmortem_proposal};
use decapod::core::governed_transition::*;
use sha2::{Digest, Sha256};
use std::process::Command;

#[test]
fn silent_host_preserves_last_observed_phase_and_suppresses_replay() {
    let state = StateIdentity {
        head: "revision".into(),
        rules_fingerprint: "policy".into(),
        verifier: "check".into(),
    };
    let op = Operation {
        id: "publish".into(),
        digest: "source".into(),
        effect: "one release".into(),
    };
    let mut log = ApplyLog::default();
    let mut work = DurableWork {
        operation_id: op.id.clone(),
        intent: "publish once".into(),
        authorized: state.clone(),
        phase: TransitionPhase::Requested,
        mutations: vec![],
        evidence: None,
        notes: "verified".into(),
        outstanding: vec!["confirm remote receipt".into()],
    };
    for phase in [
        TransitionPhase::Requested,
        TransitionPhase::Attempted,
        TransitionPhase::Applied,
    ] {
        work.phase = phase;
        if phase == TransitionPhase::Applied {
            assert_eq!(apply_operation(&mut log, &op), ApplyOutcome::Applied);
            work.mutations.push(op.effect.clone());
        }
        let bytes = serde_json::to_vec(&work).unwrap();
        for prose in ["", "done", "no tools needed"] {
            let replacement: DurableWork = serde_json::from_slice(&bytes).unwrap();
            let result = recover(Some(&replacement), &state, prose);
            assert_eq!(result.phase, phase);
            assert_eq!(result.judgment, ProofJudgment::NotProven);
            assert_eq!(result.outstanding, work.outstanding);
        }
    }
    assert_eq!(apply_operation(&mut log, &op), ApplyOutcome::Replay);
    assert_eq!(log.effects().len(), 1);
    let mut revoked = state.clone();
    revoked.rules_fingerprint = "revoked".into();
    assert!(!recover(Some(&work), &revoked, "").can_resume);
}

#[test]
fn task_specific_evidence_rechecks_revision_and_policy_after_handoff() {
    let mut store = CanonicalEvidenceStore::new("v1");
    let grant = |task: &str, version: &str| AccessGrant {
        grant_id: task.into(),
        principal_id: task.into(),
        repo_id: "acme/kernel".into(),
        task_id: task.into(),
        policy_version: version.into(),
        revoked: false,
    };
    let req = |task: &str, source: &str, revision: &str| EvidenceRangeRequest {
        ref_id: source.into(),
        start_line: 1,
        max_lines: 2,
        max_bytes: 96,
        expected_revision: Some(revision.into()),
        if_none_match_sha256: None,
        caller_principal: task.into(),
        grant_id: task.into(),
    };
    for (task, rule) in [
        ("docs", "retain translated headings"),
        ("release", "require second signer on legacy tags"),
    ] {
        store.register_grant(grant(task, "v1"));
        store.ingest_artifact(
            task,
            EvidenceArtifactKind::ValidationEvidence,
            "acme/kernel",
            task,
            "r1",
            "fixture",
            rule,
        );
    }
    for i in 0..10 {
        store.ingest_artifact(
            &format!("archive-{i}"),
            EvidenceArtifactKind::ValidationEvidence,
            "acme/kernel",
            "archive",
            "r1",
            "fixture",
            "single signer exception",
        );
    }
    for _ in 0..5 {
        for (task, rule) in [
            ("docs", "retain translated headings"),
            ("release", "require second signer on legacy tags"),
        ] {
            let response = store.read_range(&req(task, task, "r1")).unwrap();
            assert_eq!(response.revision, "r1");
            assert_eq!(response.ref_id, task);
            assert_eq!(response.content, rule);
            assert!(store.read_range(&req(task, "archive-0", "r1")).is_err());
        }
        assert!(store.read_range(&req("docs", "release", "r1")).is_err());
    }
    store.set_policy_version("v2");
    assert!(store.read_range(&req("release", "release", "r1")).is_err());
    store.register_grant(grant("release", "v2"));
    assert!(store.read_range(&req("release", "release", "r1")).is_err());
    store.ingest_artifact(
        "release",
        EvidenceArtifactKind::ValidationEvidence,
        "acme/kernel",
        "release",
        "r2",
        "fixture",
        "legacy tags forbidden",
    );
    assert!(store.read_range(&req("release", "release", "r1")).is_err());
    assert_eq!(
        store
            .read_range(&req("release", "release", "r2"))
            .unwrap()
            .content,
        "legacy tags forbidden"
    );
    store.revoke_grant("release");
    assert!(store.read_range(&req("release", "release", "r2")).is_err());
}

// The fixture repository explicitly adopts an incident check in its own rule file.
// Only committed rule content participates in the verifier identity.
#[test]
fn incident_rule_and_candidate_must_both_match_observed_proof() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir.path())
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q", "--object-format=sha1"]);
    let commit = |file: &str, contents: &str| {
        std::fs::write(dir.path().join(file), contents).unwrap();
        git(&["add", file]);
        git(&["commit", "-qm", contents]);
        git(&["rev-parse", "HEAD"])
    };
    let culprit = commit("release", "unsafe");
    let mut bundle = IncidentRootCauseBundle {
        incident_id: "incident-8".into(),
        repo_id: "acme/kernel".into(),
        culprit_commit_sha: culprit,
        hash_alg: Default::default(),
        severity: "high".into(),
        root_cause_summary: "unsafe default".into(),
        affected_paths: vec!["release".into()],
        counterexample_ids: vec![],
        violated_invariants: vec!["safe release".into()],
    };
    let proposal = generate_postmortem_proposal(&bundle, 1).unwrap();
    assert!(proposal.proposal_only && !proposal.auto_applied);
    assert_eq!(generate_postmortem_proposal(&bundle, 1).unwrap(), proposal);
    bundle.culprit_commit_sha = "invalid".into();
    assert!(generate_postmortem_proposal(&bundle, 2).is_err());
    let id = &proposal.regression_counterexample_ids[0];
    let mut log = ApplyLog::default();
    let op = Operation {
        id: proposal.incident_id.clone(),
        digest: proposal.proposal_sha256.clone(),
        effect: "record proposal".into(),
    };
    assert_eq!(apply_operation(&mut log, &op), ApplyOutcome::Applied);
    assert_eq!(apply_operation(&mut log, &op), ApplyOutcome::Replay);
    assert_eq!(
        apply_operation(
            &mut log,
            &Operation {
                digest: "different".into(),
                ..op
            }
        ),
        ApplyOutcome::Conflict
    );
    assert_eq!(log.effects().len(), 1);
    let draft = commit("draft", id);
    let rule = commit("accepted", id);
    let observe = |head: &str| {
        let accepted = git(&["show", &format!("{head}:accepted")]);
        assert_eq!(&accepted, id);
        let output = git(&["show", &format!("{head}:release")]);
        let state = StateIdentity {
            head: head.into(),
            rules_fingerprint: git(&["rev-parse", &format!("{head}:accepted")]),
            verifier: "exact safe value".into(),
        };
        EvidenceRecord {
            state,
            output_hash: format!("{:x}", Sha256::digest(output.as_bytes())),
            inputs_hash: format!("{:x}", Sha256::digest(head.as_bytes())),
            observed_pass: output == "safe",
            corrupt: false,
        }
    };
    let mut work = DurableWork {
        operation_id: id.clone(),
        intent: "prevent recurrence".into(),
        authorized: observe(&rule).state,
        phase: TransitionPhase::Applied,
        mutations: vec![],
        evidence: None,
        notes: id.clone(),
        outstanding: vec!["run release check".into()],
    };
    assert_eq!(
        recover(Some(&work), &work.authorized, id).judgment,
        ProofJudgment::NotProven
    );
    let mut prior = None;
    for (head, expected) in [
        (rule, ProofJudgment::Failed),
        (commit("release", "safe"), ProofJudgment::Proven),
        (commit("README", "unrelated"), ProofJudgment::Proven),
        (commit("release", "unsafe"), ProofJudgment::Failed),
        (commit("release", "safe"), ProofJudgment::Proven),
    ] {
        let observed = observe(&head);
        work.authorized = observed.state.clone();
        work.evidence = prior;
        if work.evidence.is_some() {
            assert_eq!(
                recover(Some(&work), &work.authorized, "").judgment,
                ProofJudgment::Stale
            );
        }
        work.evidence = Some(observed.clone());
        let result = recover(Some(&work), &work.authorized, "");
        assert_eq!(result.judgment, expected);
        assert_eq!(
            result.outstanding.is_empty(),
            expected == ProofJudgment::Proven
        );
        prior = Some(observed);
    }
    for head in [draft, commit("accepted", "superseded")] {
        let current = StateIdentity {
            head,
            ..work.authorized.clone()
        };
        assert_eq!(
            recover(Some(&work), &current, id).judgment,
            ProofJudgment::Stale
        );
    }
}
