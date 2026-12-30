// Moved from src/decapod/core/work_claim.rs
use super::*;

fn task(status: &str, assigned_to: &str) -> Task {
    Task {
        id: "feat_01claim00000001".to_string(),
        hash: "01clai".to_string(),
        title: "bounded work".to_string(),
        description: String::new(),
        tags: String::new(),
        owner: assigned_to.to_string(),
        due: None,
        r#ref: "github:686".to_string(),
        status: status.to_string(),
        created_at: "2026-07-22T00:00:00Z".to_string(),
        updated_at: "2026-07-22T00:01:00Z".to_string(),
        completed_at: None,
        closed_at: None,
        dir_path: "src/decapod/core/todo.rs".to_string(),
        scope: "src/**".to_string(),
        parent_task_id: None,
        priority: "medium".to_string(),
        depends_on: String::new(),
        blocks: String::new(),
        category: "feature".to_string(),
        component: String::new(),
        assigned_to: assigned_to.to_string(),
        assigned_at: None,
        owners: Vec::new(),
        comments: Vec::new(),
        one_shot: 0,
        revision: 0,
    }
}

fn bound_verification(task: &Task) -> WorkClaimVerification {
    WorkClaimVerification {
        last_verified_status: Some("pass".to_string()),
        verification_artifacts: Some(serde_json::json!({
            "task_id": task.id,
            "task_revision": task.revision,
            "proof_plan_results": [{
                "proof_gate": "validate_passes",
                "output_hash": "sha256:deadbeef"
            }],
            "file_artifacts": [{
                "path": "AGENTS.md",
                "hash": "sha256:cafebabe"
            }]
        })),
    }
}

#[test]
fn legacy_todo_mapping_preserves_scope_and_ownership() {
    let claim = from_todo(
        &task("open", "agent-a"),
        &WorkClaimVerification::default(),
        Some("run-1".to_string()),
    );

    assert_eq!(claim.claim_id, "todo:feat_01claim00000001");
    assert_eq!(claim.intent_id, "intent:todo:feat_01claim00000001");
    assert_eq!(claim.status, WorkClaimStatus::Active);
    assert_eq!(claim.agent.as_deref(), Some("agent-a"));
    assert_eq!(claim.trajectory_id.as_deref(), Some("run-1"));
    assert_eq!(claim.paths, vec!["src/decapod/core/todo.rs"]);
    assert_eq!(claim.validation_status, WorkClaimValidationStatus::Missing);
}

#[test]
fn failed_validation_blocks_done_claim_and_keeps_proof_refs() {
    let verification = WorkClaimVerification {
        last_verified_status: Some("fail".to_string()),
        verification_artifacts: Some(serde_json::json!({
            "proof_plan_results": [{
                "proof_gate": "validate_passes",
                "output_hash": "sha256:deadbeef"
            }],
            "file_artifacts": [{
                "path": "AGENTS.md",
                "hash": "sha256:cafebabe"
            }]
        })),
    };
    let claim = from_todo(&task("done", "agent-a"), &verification, None);

    assert_eq!(claim.status, WorkClaimStatus::Blocked);
    assert_eq!(claim.validation_status, WorkClaimValidationStatus::Failed);
    assert_eq!(
        claim.proof_refs,
        vec![
            "artifact:AGENTS.md:sha256:cafebabe",
            "proof:feat_01claim00000001:validate_passes:sha256:deadbeef"
        ]
    );
}

#[test]
fn status_and_boolean_without_proof_do_not_complete() {
    let task = task("done", "agent-a");
    let verification = WorkClaimVerification {
        last_verified_status: Some("pass".to_string()),
        verification_artifacts: Some(serde_json::json!({
            "task_id": task.id,
            "task_revision": task.revision,
            "passes": true,
            "notes": "previous agent marked this done"
        })),
    };
    let claim = from_todo(&task, &verification, None);
    assert_eq!(claim.status, WorkClaimStatus::Blocked);
    assert_ne!(claim.validation_status, WorkClaimValidationStatus::Passed);

    let bare = from_todo(
        &task,
        &WorkClaimVerification {
            last_verified_status: Some("done".to_string()),
            verification_artifacts: None,
        },
        None,
    );
    assert_eq!(bare.status, WorkClaimStatus::Blocked);
}

#[test]
fn passed_validation_completes_done_claim_and_archive_abandons() {
    let verification = bound_verification(&task("done", "agent-a"));
    assert_eq!(
        from_todo(&task("done", "agent-a"), &verification, None).status,
        WorkClaimStatus::Complete
    );
    assert_eq!(
        from_todo(&task("archived", "agent-a"), &verification, None).status,
        WorkClaimStatus::Abandoned
    );
}

#[test]
fn current_task_binding_accepts_passing_status_aliases() {
    let mut task = task("done", "agent-a");
    task.revision = 7;
    for status in ["pass", "passed", "verified", "PASS", "VERIFIED"] {
        let mut verification = bound_verification(&task);
        verification.last_verified_status = Some(status.to_string());
        let claim = from_todo(&task, &verification, None);

        assert_eq!(claim.status, WorkClaimStatus::Complete, "{status}");
        assert_eq!(
            claim.validation_status,
            WorkClaimValidationStatus::Passed,
            "{status}"
        );
        assert_eq!(claim.proof_refs.len(), 2, "{status}");
    }
}

#[test]
fn passing_status_without_an_artifact_object_is_stale() {
    let task = task("done", "agent-a");
    for (label, artifacts) in [
        ("missing", None),
        ("null", Some(serde_json::Value::Null)),
        ("string", Some(serde_json::json!("legacy evidence"))),
        ("array", Some(serde_json::json!([]))),
        ("empty object", Some(serde_json::json!({}))),
    ] {
        let verification = WorkClaimVerification {
            last_verified_status: Some("pass".to_string()),
            verification_artifacts: artifacts,
        };
        let claim = from_todo(&task, &verification, None);

        assert_eq!(claim.status, WorkClaimStatus::Blocked, "{label}");
        assert_eq!(
            claim.validation_status,
            WorkClaimValidationStatus::Stale,
            "{label}"
        );
        assert!(claim.proof_refs.is_empty(), "{label}");
    }
}

#[test]
fn invalid_task_binding_is_stale_and_keeps_historical_proof_refs() {
    let mut task = task("done", "agent-a");
    task.revision = 7;
    let baseline = bound_verification(&task);
    let expected_refs = from_todo(&task, &baseline, None).proof_refs;
    for (label, binding) in [
        ("legacy unbound", serde_json::json!({})),
        ("missing task id", serde_json::json!({"task_revision": 7})),
        ("missing revision", serde_json::json!({"task_id": task.id})),
        (
            "null task id",
            serde_json::json!({"task_id": null, "task_revision": 7}),
        ),
        (
            "numeric task id",
            serde_json::json!({"task_id": 7, "task_revision": 7}),
        ),
        (
            "wrong task id",
            serde_json::json!({"task_id": "feat_other_task", "task_revision": 7}),
        ),
        (
            "null revision",
            serde_json::json!({"task_id": task.id, "task_revision": null}),
        ),
        (
            "string revision",
            serde_json::json!({"task_id": task.id, "task_revision": "7"}),
        ),
        (
            "fractional revision",
            serde_json::json!({"task_id": task.id, "task_revision": 7.5}),
        ),
        (
            "out of range revision",
            serde_json::json!({"task_id": task.id, "task_revision": u64::MAX}),
        ),
        (
            "negative revision",
            serde_json::json!({"task_id": task.id, "task_revision": -1}),
        ),
        (
            "older revision",
            serde_json::json!({"task_id": task.id, "task_revision": 6}),
        ),
        (
            "future revision",
            serde_json::json!({"task_id": task.id, "task_revision": 8}),
        ),
    ] {
        let mut artifacts = baseline.verification_artifacts.clone().unwrap();
        let object = artifacts.as_object_mut().unwrap();
        object.remove("task_id");
        object.remove("task_revision");
        object.extend(binding.as_object().unwrap().clone());
        let verification = WorkClaimVerification {
            last_verified_status: Some("pass".to_string()),
            verification_artifacts: Some(artifacts),
        };
        let claim = from_todo(&task, &verification, None);

        assert_eq!(claim.status, WorkClaimStatus::Blocked, "{label}");
        assert_eq!(
            claim.validation_status,
            WorkClaimValidationStatus::Stale,
            "{label}"
        );
        assert_eq!(claim.proof_refs, expected_refs, "{label}");
    }
}

#[test]
fn matching_negative_task_revision_cannot_authorize_completion() {
    let mut task = task("done", "agent-a");
    task.revision = -1;
    let claim = from_todo(&task, &bound_verification(&task), None);

    assert_eq!(claim.status, WorkClaimStatus::Blocked);
    assert_eq!(claim.validation_status, WorkClaimValidationStatus::Stale);
    assert_eq!(claim.proof_refs.len(), 2);
}

#[test]
fn edited_task_revision_cannot_reuse_prior_passing_proof() {
    let mut task = task("done", "agent-a");
    task.revision = 7;
    let prior_verification = bound_verification(&task);
    let prior_claim = from_todo(&task, &prior_verification, None);
    assert_eq!(prior_claim.status, WorkClaimStatus::Complete);

    task.description = "Changed completion requirements".to_string();
    task.revision += 1;
    let stale_claim = from_todo(&task, &prior_verification, None);
    assert_eq!(stale_claim.status, WorkClaimStatus::Blocked);
    assert_eq!(
        stale_claim.validation_status,
        WorkClaimValidationStatus::Stale
    );
    assert_eq!(stale_claim.proof_refs, prior_claim.proof_refs);

    let current_claim = from_todo(&task, &bound_verification(&task), None);
    assert_eq!(current_claim.status, WorkClaimStatus::Complete);
    assert_eq!(
        current_claim.validation_status,
        WorkClaimValidationStatus::Passed
    );
}

#[test]
fn terminal_assignment_and_an_unread_graph_never_imply_execution() {
    for actor in ["agent-a", ""] {
        let mut row = task("completed", actor);
        row.depends_on = "other".into();
        let mut claim = from_todo(&row, &WorkClaimVerification::default(), None);
        assert_eq!(claim.status, WorkClaimStatus::Blocked);
        assert!(!claim.dependency_readiness.is_ready());
        row.status = "done".into();
        assert_eq!(
            claim,
            from_todo(&row, &WorkClaimVerification::default(), None)
        );
        let mut omitted = serde_json::to_value(&claim).unwrap();
        omitted
            .as_object_mut()
            .unwrap()
            .remove("dependency_readiness");
        claim = serde_json::from_value(omitted).unwrap();
        assert!(!claim.dependency_readiness.is_ready());
        assert!(serde_json::from_str::<DependencyReadiness>("{}").is_err());
        assert!(!DependencyReadiness::unobserved().is_ready());
        assert!(DependencyReadiness::ready().is_ready());
        row.status = "completed".into();
        assert_eq!(
            from_todo(&row, &bound_verification(&row), None).status,
            WorkClaimStatus::Complete
        );
    }
}

#[test]
fn work_claim_projects_lease_fields() {
    let claim = from_todo_with_lease(
        &task("open", "agent-a"),
        &WorkClaimVerification::default(),
        None,
        Some("250Z".to_string()),
        Some("200Z"),
    );
    assert_eq!(claim.lease_expires_at.as_deref(), Some("250Z"));
    assert_eq!(claim.lease_state.as_deref(), Some("active"));

    let expired = from_todo_with_lease(
        &task("open", "agent-a"),
        &WorkClaimVerification::default(),
        None,
        Some("150Z".to_string()),
        Some("200Z"),
    );
    assert_eq!(expired.lease_state.as_deref(), Some("expired"));

    let released = from_todo_with_lease(
        &task("open", ""),
        &WorkClaimVerification::default(),
        None,
        Some("250Z".to_string()),
        Some("200Z"),
    );
    assert_eq!(released.agent, None);
    assert_eq!(released.lease_expires_at, None);
    assert_eq!(released.lease_state.as_deref(), Some("unspecified"));
}

#[test]
fn dependency_readiness_blocks_active_work_claims() {
    let mut claim = from_todo(
        &task("open", "agent-a"),
        &WorkClaimVerification::default(),
        Some("run-1".to_string()),
    );
    apply_dependency_readiness(
        &mut claim,
        crate::core::fleet_coord::DependencyReadiness {
            state: crate::core::fleet_coord::DependencyReadinessState::ProofBlocked,
            blockers: vec![crate::core::fleet_coord::DependencyBlocker {
                task_id: "feat_01dependency01".to_string(),
                reason: "dependency_proof_not_passed".to_string(),
                status: "done".to_string(),
                validation_status: Some("claimed".to_string()),
            }],
            ..crate::core::fleet_coord::DependencyReadiness::ready()
        },
    );

    assert_eq!(claim.status, WorkClaimStatus::Blocked);
    assert_eq!(
        claim.dependency_readiness.state,
        crate::core::fleet_coord::DependencyReadinessState::ProofBlocked
    );
}

#[test]
fn completed_is_terminal_and_an_unobserved_graph_cannot_be_ready() {
    for assigned in ["", "agent"] {
        let done = task("done", assigned);
        for status in [
            None,
            Some("failed"),
            Some("pass"),
            Some("stale"),
            Some("claimed"),
            Some("revoked"),
            Some("superseded"),
            Some("unknown"),
        ] {
            let mut proof = bound_verification(&done);
            proof.last_verified_status = status.map(String::from);
            let claim = from_todo(&task("completed", assigned), &proof, None);
            assert_eq!(claim.status, from_todo(&done, &proof, None).status);
            assert_eq!(
                claim.dependency_readiness.state,
                crate::core::fleet_coord::DependencyReadinessState::Unobserved
            );
            assert!(!claim.dependency_readiness.is_ready());
        }
    }
    // Preserve positive active/claimed controls, archived behavior, and explicit unknown status.
    assert_eq!(
        from_todo(
            &task("open", "agent"),
            &WorkClaimVerification::default(),
            None
        )
        .status,
        WorkClaimStatus::Active
    );
    assert_eq!(
        from_todo(&task("open", ""), &WorkClaimVerification::default(), None).status,
        WorkClaimStatus::Claimed
    );
    assert_eq!(
        from_todo(
            &task("archived", "agent"),
            &WorkClaimVerification::default(),
            None
        )
        .status,
        WorkClaimStatus::Abandoned
    );
    assert_eq!(
        from_todo(
            &task("unsupported_lifecycle", "agent"),
            &WorkClaimVerification::default(),
            None
        )
        .status,
        WorkClaimStatus::Unknown
    );
}

#[test]
fn distinguish_recorded_runs_without_changing_reference_identity() {
    let t = task("done", "agent");
    let mut p = bound_verification(&t);
    let row = |run: &str, status: &str, input: &str| {
        serde_json::json!({
            "proof_gate":"parser", "input_digest":format!("sha256:{}",input.repeat(64)),
            "output_hash":format!("sha256:{}","d".repeat(64)),"run_id":run,"status":status,
            "command":"sensitive-test-data"
        })
    };
    let a = row("a", "pass", "a");
    let b = row("b", "fail", "b");
    p.verification_artifacts =
        Some(serde_json::json!({"task_id":t.id,"task_revision":0,"proof_plan_results":[a,b,a]}));
    let claim = from_todo(&t, &p, None);
    assert_eq!(claim.proof_refs.len(), 1);
    let d = claim.verification_details.unwrap();
    assert_eq!(d.rows.len(), 2);
    assert_eq!(d.rows[0].outcome, Some(true));
    assert_eq!(d.rows[1].outcome, Some(false));
    assert_ne!(d.rows[0].input_digest, d.rows[1].input_digest);
    assert!(
        !serde_json::to_string(&d)
            .unwrap()
            .contains("sensitive-test-data")
    );
    p.verification_artifacts.as_mut().unwrap()["proof_plan_results"] = serde_json::json!([b, a]);
    assert_eq!(from_todo(&t, &p, None).verification_details.unwrap(), d);
    let mut old = t.clone();
    old.revision += 1;
    p.verification_artifacts.as_mut().unwrap()["proof_plan_results"] =
        serde_json::json!([a, row("a", "fail", "a")]);
    let result = from_todo(&old, &p, None).verification_details.unwrap();
    assert!(result.rows.iter().all(|row| row.conflicting));
    assert_eq!(result.binding, "stale");
    let mut legacy = a;
    legacy.as_object_mut().unwrap().remove("run_id");
    legacy.as_object_mut().unwrap().remove("input_digest");
    let mut rows = vec![legacy; 40];
    rows.push(serde_json::json!({"proof_gate":"bad","output_hash":"/secret"}));
    p.verification_artifacts.as_mut().unwrap()["proof_plan_results"] = serde_json::json!(rows);
    let result = from_todo(&t, &p, None).verification_details.unwrap();
    assert!(result.truncated);
    assert_eq!(result.malformed_rows, 1);
    assert_eq!(result.rows.len(), 32);
    assert!(
        result
            .rows
            .iter()
            .all(|row| row.run_id.is_none() && row.input_digest.is_none())
    );
    let mut old_json = serde_json::to_value(from_todo(&t, &p, None)).unwrap();
    for key in [
        "lease_generation",
        "attempt_known",
        "dependency_readiness",
        "verification_details",
        "task_revision",
        "lease_lifecycle",
    ] {
        old_json.as_object_mut().unwrap().remove(key);
    }
    let read = serde_json::from_value::<WorkClaim>(old_json).unwrap();
    assert!(
        !read.attempt_known
            && read.lease_generation.is_none()
            && !read.dependency_readiness.is_ready()
            && read.dependency_readiness.state
                == crate::core::fleet_coord::DependencyReadinessState::Unobserved
    );
}
