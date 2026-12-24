// Moved from src/decapod/plugins/verify.rs
use super::{
    resolve_artifact_path_for_todo, validation_epoch_changed_reason, validation_proof_reason,
};
use std::fs;
use tempfile::tempdir;

fn readiness_document(run: &str) -> serde_json::Value {
    serde_json::json!({
        "status": "ok", "scope": "full", "publication_ready": true,
        "report": {
            "failures": [], "elapsed_ms": 15,
            "validation_epoch": {"epoch_id": "epoch-current"},
            "gate_timings": [{"name": "policy", "elapsed_ms": 3}, {"name": "specs", "elapsed_ms": 8}]
        },
        "readiness": {
            "evidence_path": format!("/private/tmp/decapod-readiness-{run}"),
            "ready": true, "proof_ready": true, "scope": "repository_local_readiness",
            "blockers": [], "stage_dispositions": [{"stage": "rust-tests", "disposition": "real"}],
            "laya_readiness": {
                "schema": "decapod.laya-readiness.v1", "mode": "disabled", "decision": "disabled",
                "request_id": format!("sha256:laya-request-{run}"),
                "binding": {
                    "evidence_digest": format!("sha256:laya-evidence-{run}"),
                    "material": {"head_revision": "head", "accepted_base_revision": "base",
                        "toolchain_digest": "tools", "tree_digest": "tree"},
                    "configuration_digest": "config", "governance_digest": "governance",
                    "proof_plan_digest": "plan"
                }
            }
        }
    })
}

#[test]
fn validation_replay_ignores_only_run_evidence_identity() {
    let first = readiness_document("first");
    let mut second = readiness_document("second");
    second["report"]["elapsed_ms"] = 900.into();
    second["report"]["gate_timings"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert_ne!(first, second);
    assert_eq!(
        super::normalize_validation_document(&first),
        super::normalize_validation_document(&second)
    );
    // Normalization operates on a copy; the complete execution receipt is kept.
    assert_eq!(
        first["readiness"]["laya_readiness"]["request_id"],
        "sha256:laya-request-first"
    );
}

#[test]
fn validation_replay_retains_material_policy_and_failure_changes() {
    let baseline = readiness_document("first");
    let expected = super::normalize_validation_document(&baseline);
    for pointer in [
        "/status",
        "/scope",
        "/publication_ready",
        "/report/validation_epoch/epoch_id",
        "/readiness/ready",
        "/readiness/proof_ready",
        "/readiness/scope",
        "/readiness/laya_readiness/mode",
        "/readiness/laya_readiness/decision",
        "/readiness/laya_readiness/binding/material/head_revision",
        "/readiness/laya_readiness/binding/configuration_digest",
        "/readiness/laya_readiness/binding/material/accepted_base_revision",
        "/readiness/laya_readiness/binding/material/toolchain_digest",
        "/readiness/laya_readiness/binding/material/tree_digest",
        "/readiness/laya_readiness/binding/governance_digest",
        "/readiness/laya_readiness/binding/proof_plan_digest",
        "/readiness/stage_dispositions/0/disposition",
    ] {
        let mut changed = baseline.clone();
        *changed.pointer_mut(pointer).unwrap() = "changed".into();
        assert_ne!(
            expected,
            super::normalize_validation_document(&changed),
            "{pointer}"
        );
    }
    for pointer in ["/report/failures", "/readiness/blockers"] {
        let mut changed = baseline.clone();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push("failed".into());
        assert_ne!(
            expected,
            super::normalize_validation_document(&changed),
            "{pointer}"
        );
    }
    let mut unknown = baseline.clone();
    unknown["evidence_digest"] = "new-semantic-field".into();
    assert_ne!(expected, super::normalize_validation_document(&unknown));
    let mut malformed = baseline.clone();
    malformed["readiness"]["evidence_path"] = serde_json::Value::Null;
    assert_ne!(expected, super::normalize_validation_document(&malformed));
}

#[test]
fn future_named_readiness_receipt_masks_only_execution_fields() {
    let mut first = readiness_document("first");
    let mut second = readiness_document("second");
    for (document, run) in [(&mut first, "first"), (&mut second, "second")] {
        document["readiness"]["next_readiness"] = serde_json::json!({
            "request_id": format!("request-{run}"),
            "binding": {
                "evidence_digest": format!("evidence-{run}"),
                "governance_digest": "stable-policy"
            },
            "decision": "ready"
        });
    }
    let expected = super::normalize_validation_document(&first);
    assert_eq!(expected, super::normalize_validation_document(&second));
    second["readiness"]["next_readiness"]["decision"] = "blocked".into();
    assert_ne!(expected, super::normalize_validation_document(&second));
}

#[test]
fn stable_failed_validation_remains_blocked_with_explicit_reason() {
    assert_eq!(
        validation_proof_reason(false, true, "bugs_01test"),
        "decapod validate did not pass; output hash is unchanged from the baseline, so verification remains blocked. Agent: run `decapod validate --format json` to inspect the current blockers, fix the reported validation gate, then run `decapod qa verify todo bugs_01test`"
    );
}

#[test]
fn failed_validation_with_changed_output_reports_validation_failure() {
    assert_eq!(
        validation_proof_reason(false, false, "bugs_01test"),
        "decapod validate did not pass. Agent: run `decapod validate --format json` to inspect the current blockers, fix the reported validation gate, then run `decapod qa verify todo bugs_01test`"
    );
}

#[test]
fn passing_validation_with_changed_output_reports_hash_drift() {
    assert_eq!(
        validation_proof_reason(true, false, "bugs_01test"),
        "validate output hash changed. Next: review the drift, then recapture with `decapod qa verify regen bugs_01test` if the change is intentional"
    );
}

#[test]
fn stale_epoch_reports_supported_aggregate_deadlock_recovery() {
    let reason = validation_epoch_changed_reason("epoch-old", "epoch-new", "bugs_01test");

    assert!(reason.contains("decapod qa verify recover"));
    assert!(reason.contains("--artifact bugs_01test=<current-file>"));
    assert!(reason.contains("without reopening"));
    assert!(reason.contains("actual passing validation"));
    assert!(!reason.contains("qa verify prune"));
    assert!(!reason.contains("todo claim"));
    assert!(!reason.contains("todo done"));
}

#[test]
fn artifact_path_resolves_inside_task_workspace_when_missing_from_parent() {
    let tmp = tempdir().expect("tmpdir");
    let host = tmp.path();
    let workspace = host
        .join(".decapod")
        .join("workspaces")
        .join("agent-unknown-bugs-01kzartxxx");
    fs::create_dir_all(workspace.join("tests")).expect("ws tests");
    fs::write(workspace.join("tests/storage_fixtures.rs"), "fn t() {}\n").expect("fixture");

    let resolved =
        resolve_artifact_path_for_todo(host, Some("bugs_01kzartxxx"), "tests/storage_fixtures.rs");
    assert_eq!(
        resolved,
        workspace.join("tests/storage_fixtures.rs"),
        "parent checkout must find the workspace-only artifact"
    );
}

#[test]
fn failed_child_diagnostics_are_bounded_fixed_labels_not_raw_output() {
    let diagnostic = super::safe_validation_failure_diagnostic(
        b"NEEDS_PLAN_APPROVAL: private task text secret=do-not-forward",
        b"READINESS_BLOCKED: https://secret.invalid/token?credential=private",
    );
    assert!(diagnostic.contains("NEEDS_PLAN_APPROVAL"));
    assert!(diagnostic.contains("READINESS_BLOCKED"));
    assert!(diagnostic.contains("decapod validate --format json"));
    assert!(!diagnostic.contains("private"));
    assert!(!diagnostic.contains("credential"));
    assert!(!diagnostic.contains("secret.invalid"));
    assert!(diagnostic.len() < 1024);

    let unknown = super::safe_validation_failure_diagnostic(b"unknown secret", b"raw error");
    assert!(unknown.contains("no recognized safe blocker label"));
    assert!(!unknown.contains("unknown secret"));
    let mut oversized = vec![b'x'; 1024 * 1024];
    oversized.extend_from_slice(b"NEEDS_PLAN_APPROVAL");
    assert!(
        !super::safe_validation_failure_diagnostic(&oversized, b"").contains("NEEDS_PLAN_APPROVAL")
    );
}

#[test]
fn scoped_validation_json_diagnostics_unwrap_nested_blockers_and_stages() {
    let remote_readiness = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "publication_ready": false,
        "report": null,
        "readiness": {
            "scope": "source_pr_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "PROOF_PROFILE_RECONCILIATION_REQUIRED: source inventory differs; path=/private/repo token=secret"
            }]
        }
    });
    let diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&remote_readiness).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(diag.stage, Some("readiness"));
    assert_eq!(diag.scope, Some("source_pr_readiness"));
    assert_eq!(
        diag.labels,
        vec!["PROOF_PROFILE_RECONCILIATION_REQUIRED", "READINESS_BLOCKED"]
    );
    assert!(diag.message.contains("stage=readiness"));
    assert!(diag.message.contains("scope=source_pr_readiness"));
    assert!(
        diag.message
            .contains("PROOF_PROFILE_RECONCILIATION_REQUIRED")
    );
    assert!(diag.message.contains("PROOF_HOOK_FAILED"));
    assert!(!diag.message.contains("/private/repo"));
    assert!(!diag.message.contains("secret"));
    assert!(diag.message.len() < 1024);

    let post_readiness = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "publication_ready": false,
        "report": { "status": "pass", "fail_count": 0, "failures": [] },
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": true,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "publication_readiness: Cannot publish: FINGERPRINT_ONLY_SPECS \u{2014} living specs unchanged vs master"
            }]
        }
    });
    let post_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&post_readiness).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(post_diag.stage, Some("post_validation_readiness"));
    assert_eq!(post_diag.scope, Some("repository_local_readiness"));
    assert_eq!(
        post_diag.labels,
        vec!["FINGERPRINT_ONLY_SPECS", "READINESS_BLOCKED"]
    );

    let untrusted_trajectory = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": true,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "publication_readiness: Cannot publish: trajectory 'evil-PROOF_HOOK_FAILED-id' has blockers: https://secret.invalid/leaked"
            }]
        }
    });
    let traj_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&untrusted_trajectory)
            .unwrap()
            .as_bytes(),
        b"",
    );
    assert_eq!(
        traj_diag.labels,
        vec!["TRAJECTORY_BLOCKERS_PRESENT", "READINESS_BLOCKED"]
    );
    assert!(!traj_diag.labels.contains(&"PROOF_HOOK_FAILED"));
    assert!(!traj_diag.message.contains("evil"));
    assert!(!traj_diag.message.contains("secret.invalid"));

    let gate_failure = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "report": {
            "status": "fail",
            "fail_count": 4,
            "failures": [
                "AUTOREMEDIABLE_VALIDATION_ERROR code=PR_MERGE_CONFLICT severity=blocking\nMerge conflict preflight failed for secret-branch",
                "Rule custom.secret_rule: Rule violated: path /Users/private/secret.txt",
                "AUTOREMEDIABLE_VALIDATION_ERROR code=cargo_fmt_failed severity=transient\nfmt failed in /private/src/secret.rs",
                "Intent spec still has placeholder product outcome; capture explicit intent before implementation."
            ]
        },
        "readiness": null
    });
    let gate_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&gate_failure).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(gate_diag.stage, Some("project_gates"));
    assert_eq!(gate_diag.scope, Some("publication_readiness"));
    assert_eq!(
        gate_diag.labels,
        vec![
            "PR_MERGE_CONFLICT",
            "VALIDATION_RULE_VIOLATED",
            "CARGO_FMT_FAILED",
            "LIVING_SPECS_INCOMPLETE"
        ]
    );
    assert!(!gate_diag.message.contains("secret"));
    assert!(!gate_diag.message.contains("custom.secret_rule"));

    let wp_failure = serde_json::json!({
        "success": false,
        "gate": "workspace_protection",
        "error": "Currently on protected branch 'secret-main'.",
        "is_protected": true
    });
    let wp_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&wp_failure).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(wp_diag.stage, Some("workspace_protection"));
    assert_eq!(
        wp_diag.labels,
        vec!["WORKSPACE_PROTECTION", "GOVERNANCE_PROTECTED_BRANCH"]
    );
    assert!(!wp_diag.message.contains("secret-main"));
}

#[test]
fn scoped_validation_diagnostics_respect_token_boundaries_large_json_and_untrusted_notes() {
    let subtoken = super::extract_safe_validation_diagnostic(
        b"LAYA_READINESS_BLOCKED: private repository detail",
        b"",
    );
    assert_eq!(subtoken.labels, vec!["LAYA_READINESS_BLOCKED"]);
    assert!(!subtoken.labels.contains(&"READINESS_BLOCKED"));
    assert!(!subtoken.message.contains("private"));

    let big_notes = "note mentioning PROOF_HOOK_FAILED ".repeat(40_000);
    assert!(big_notes.len() > 1024 * 1024);
    let large_json = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "report": {
            "status": "pass",
            "fail_count": 0,
            "notes": [big_notes],
            "failures": []
        },
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": true,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "publication_readiness: ACCEPTED_REPOSITORY_CONTRACT_CHANGED: local checks changed"
            }]
        }
    });
    let large_bytes = serde_json::to_vec(&large_json).unwrap();
    assert!(large_bytes.len() > 1024 * 1024);
    let large_diag = super::extract_safe_validation_diagnostic(&large_bytes, b"");
    assert_eq!(large_diag.stage, Some("post_validation_readiness"));
    assert_eq!(
        large_diag.labels,
        vec!["ACCEPTED_REPOSITORY_CONTRACT_CHANGED", "READINESS_BLOCKED"]
    );
    assert!(!large_diag.labels.contains(&"PROOF_HOOK_FAILED"));

    let many_blockers = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "readiness": {
            "scope": "source_pr_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [
                {"code": "READINESS_BLOCKED", "detail": "FINGERPRINT_ONLY_SPECS: x"},
                {"code": "STALE_SPEC_REVIEW", "detail": "x"},
                {"code": "GOVERNANCE_CHECKPOINT_MISSING", "detail": "x"},
                {"code": "PROOF_PROFILE_RECONCILIATION_REQUIRED", "detail": "x"},
                {"code": "ACCEPTED_REPOSITORY_CONTRACT_CHANGED", "detail": "x"},
                {"code": "CONTROLLER_CONTRACT_UNSUPPORTED", "detail": "x"},
                {"code": "SNAPSHOT_NOT_READY", "detail": "x"},
                {"code": "REQUIRED_PROOF_NOT_AUTHENTICATED", "detail": "x"},
                {"code": "SNAPSHOT_UPLOAD_PENDING", "detail": "x"}
            ]
        }
    });
    let capped = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&many_blockers).unwrap().as_bytes(),
        b"",
    );
    assert!(capped.labels.len() <= 8);
    assert!(!capped.labels.contains(&"READINESS_BLOCKED"));
    assert!(capped.message.len() < 1024);
}

#[test]
fn diagnose_task_includes_todo_scoped_tmp_cleanup_when_ready_to_publish() {
    use crate::core::{todo, workspace};

    let task = todo::Task {
        id: "bugs_01m7r4tqkjg4a8nh".to_string(),
        hash: "01m7r4".to_string(),
        title: "Test #1798".to_string(),
        description: String::new(),
        tags: String::new(),
        owner: String::new(),
        due: None,
        r#ref: String::new(),
        status: "open".to_string(),
        created_at: "1795032963Z".to_string(),
        updated_at: "1795032963Z".to_string(),
        completed_at: None,
        closed_at: None,
        dir_path: ".".to_string(),
        scope: "root".to_string(),
        parent_task_id: None,
        priority: "medium".to_string(),
        depends_on: String::new(),
        blocks: String::new(),
        category: "bugs".to_string(),
        component: String::new(),
        assigned_to: "swarm-tmpclean-1798".to_string(),
        assigned_at: Some("1795032963Z".to_string()),
        owners: Vec::new(),
        comments: Vec::new(),
        one_shot: 0,
        revision: 3,
    };
    let ws = workspace::WorkspaceStatus {
        can_work: true,
        git: workspace::GitStatus {
            current_branch: "agent/swarm-tmpclean-1798/bugs_01m7r4tqkjg4a8nh-tmp-cleanup"
                .to_string(),
            is_protected: false,
            in_worktree: true,
            worktree_path: None,
            is_main_repo: false,
            has_local_mods: false,
        },
        container: workspace::ContainerStatus {
            in_container: false,
            container_id: None,
            image: None,
            docker_available: false,
        },
        blockers: Vec::new(),
        required_actions: Vec::new(),
        root_isolation: None,
        credentials: None,
        ownership_kind: None,
        container_snapshot_blocker: None,
        target_drift: None,
    };

    // Before verification baseline exists, cleanup_guidance is null.
    let unverified = super::diagnose_task(&task, None, &ws, false, "master");
    assert!(unverified["cleanup_guidance"].is_null());
    assert_ne!(unverified["next_command"], "decapod workspace publish");

    // Once verification passes, next_command is `decapod workspace publish` and cleanup_guidance is populated.
    let artifacts = serde_json::json!({
        "completed_at": "1795033000Z",
        "task_id": "bugs_01m7r4tqkjg4a8nh",
        "task_revision": 3,
        "proof_plan_results": [
            {
                "proof_gate": "validate_passes",
                "command": "decapod validate",
                "status": "pass",
                "output_hash": "a".repeat(64)
            }
        ]
    });
    let target = super::VerifyTarget {
        todo_id: "bugs_01m7r4tqkjg4a8nh".to_string(),
        revision: 3,
        status: "open".to_string(),
        assigned_to: None,
        proof_plan: None,
        artifacts: Some(artifacts.to_string()),
        last_verified_at: Some("1795033000Z".to_string()),
        last_verified_status: Some("pass".to_string()),
        verification_policy_days: 90,
    };
    let ready = super::diagnose_task(&task, Some(&target), &ws, false, "master");
    assert_eq!(ready["next_command"], "decapod workspace publish");
    let guidance = ready["cleanup_guidance"]
        .as_str()
        .expect("cleanup_guidance must be present when ready to publish");
    assert!(guidance.contains("bugs_01m7r4tqkjg4a8nh"));
    assert!(guidance.contains("/tmp/decapod_validate/bugs_01m7r4tqkjg4a8nh"));
    assert!(guidance.contains("wildcard or root-level deletion of /tmp"));
    assert!(guidance.contains("/tmp/decapod"));
}

#[test]
fn scoped_validation_diagnostics_ignore_ttl_low_advisory_and_expose_execution_state_change() {
    let detail = "Validation error: EXECUTION_STATE_CHANGED: EXECUTION_POLICY_CHANGED: source, plan, intent, boundaries, policy or required approval changed; review the change and create a fresh checkpoint (`decapod govern workunit checkpoint --task-id code_01m7yeeq4kzbm5q8 --operation-id <id>` or `decapod govern trajectory checkpoint --run-id run_01 --checkpoint-id <id>`), private_path=/Users/secret/repo";
    let child_json = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "publication_ready": false,
        "report": {
            "status": "fail",
            "fail_count": 1,
            "failures": [
                format!("publication_readiness: READINESS_BLOCKED: {detail}")
            ]
        },
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": detail
            }]
        }
    });
    let stderr_warning = b"VALIDATION_LEASE_TTL_LOW: remaining task claim lease (3590s) for 'code_01m7yeeq4kzbm5q8' is shorter than the validation budget (7500s); validation continues without mutating custody, but a lease that expires mid-run fails with VALIDATION_HISTORY_TASK_STALE; run `decapod todo renew --id code_01m7yeeq4kzbm5q8 --lease-seconds 7500` and refresh any workunit/governance checkpoint before running validation\nVALIDATION_SESSION_TTL_LOW: the Local session for this checkout has 120s remaining against a 7200s validation budget. Session cleanup can release task custody before proof archival; run `decapod session renew` to extend the checkout session before validation.\n";

    let diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&child_json).unwrap().as_bytes(),
        stderr_warning,
    );
    assert_eq!(diag.stage, Some("readiness"));
    assert_eq!(diag.scope, Some("repository_local_readiness"));
    assert_eq!(
        diag.labels,
        vec![
            "EXECUTION_POLICY_CHANGED",
            "EXECUTION_STATE_CHANGED",
            "READINESS_BLOCKED"
        ]
    );
    assert!(
        !diag.labels.contains(&"VALIDATION_HISTORY_TASK_STALE"),
        "TTL advisory prose on stderr must never inject VALIDATION_HISTORY_TASK_STALE: {diag:?}"
    );
    assert!(!diag.message.contains("/Users/secret/repo"));
    assert!(diag.message.len() < 1024);

    // Non-JSON fallback must also filter VALIDATION_LEASE_TTL_LOW advisory lines.
    let non_json_diag = super::extract_safe_validation_diagnostic(
        b"I/O error: Validation error: EXECUTION_STATE_CHANGED: EXECUTION_TASK_CUSTODY_CHANGED: lease rotated secret=hidden",
        stderr_warning,
    );
    assert!(
        !non_json_diag
            .labels
            .contains(&"VALIDATION_HISTORY_TASK_STALE"),
        "non-JSON fallback must ignore VALIDATION_LEASE_TTL_LOW prose: {non_json_diag:?}"
    );
    assert!(
        non_json_diag
            .labels
            .contains(&"EXECUTION_TASK_CUSTODY_CHANGED"),
        "{non_json_diag:?}"
    );
    assert!(
        !non_json_diag.message.contains("hidden"),
        "{non_json_diag:?}"
    );
}

#[test]
fn scoped_validation_diagnostics_distinguish_all_task_history_and_unbound_preconditions() {
    let stale_cases = [
        (
            "TASK_PROOF_PLAN_MALFORMED",
            "malformed declared task proof plan",
        ),
        ("TASK_PROOF_PLAN_EMPTY", "empty declared task proof plan"),
        (
            "TASK_HISTORY_CHECKPOINT_MISSING",
            "missing canonical task history",
        ),
        (
            "TASK_LIVE_JOURNAL_DRIFT",
            "live task differs from its journal",
        ),
        (
            "TASK_CHANGED_DURING_VALIDATION",
            "task changed during validation",
        ),
        (
            "TASK_LEASE_EXPIRED_OR_RELEASED",
            "live validation custody expired or was released before archival",
        ),
        (
            "TASK_ADVANCED_DURING_VALIDATION",
            "task advanced during validation",
        ),
        (
            "TASK_CAPTURED_IDENTITY_MISMATCH",
            "captured task identity differs",
        ),
        (
            "TASK_CAPTURED_CHECKPOINT_ABSENT",
            "captured checkpoint is absent",
        ),
        (
            "TASK_CHRONOLOGY_RESTORED_OR_GAPPED",
            "restored or incomplete chronology requires new proof",
        ),
        (
            "TASK_LIFECYCLE_CUSTODY_CHANGED",
            "task intent, dependency, custody or chronology changed",
        ),
        ("TASK_CUSTODY_REACQUIRED", "released custody was reacquired"),
        (
            "TASK_ARCHIVED_REQUIRES_HISTORY",
            "archived tasks require their existing completion history",
        ),
    ];

    for (subcode, detail) in stale_cases {
        let blocker_detail = format!(
            "Validation error: VALIDATION_HISTORY_TASK_STALE: {subcode}: {detail}; secret=/private/db"
        );
        let doc = serde_json::json!({
            "status": "fail",
            "scope": "publication_readiness",
            "report": {
                "status": "fail",
                "fail_count": 1,
                "failures": [format!("publication_readiness: READINESS_BLOCKED: {blocker_detail}")]
            },
            "readiness": {
                "scope": "repository_local_readiness",
                "ready": false,
                "proof_ready": false,
                "blockers": [{
                    "code": "READINESS_BLOCKED",
                    "detail": blocker_detail
                }]
            }
        });
        let diag = super::extract_safe_validation_diagnostic(
            serde_json::to_string(&doc).unwrap().as_bytes(),
            b"",
        );
        assert_eq!(diag.stage, Some("readiness"), "subcode={subcode}");
        assert_eq!(
            diag.scope,
            Some("repository_local_readiness"),
            "subcode={subcode}"
        );
        assert_eq!(
            diag.labels,
            vec![
                subcode,
                "VALIDATION_HISTORY_TASK_STALE",
                "READINESS_BLOCKED"
            ],
            "subcode={subcode}"
        );
        assert!(!diag.message.contains("/private/db"));
        assert!(diag.message.len() < 1024);
    }

    let unbound_cases = [
        ("TASK_MISSING", "missing task"),
        (
            "TASK_HISTORY_CHECKPOINT_MISSING",
            "no complete canonical task checkpoint",
        ),
        (
            "TASK_LIVE_JOURNAL_DRIFT",
            "live task differs from its journal",
        ),
        (
            "TASK_EXCLUSIVE_CUSTODY_REQUIRED",
            "validation requires current exclusive task custody",
        ),
    ];
    for (subcode, detail) in unbound_cases {
        let blocker_detail = format!(
            "I/O error: Validation error: VALIDATION_HISTORY_TASK_UNBOUND: {subcode}: {detail}; path=/tmp/secret"
        );
        let doc = serde_json::json!({
            "status": "fail",
            "scope": "publication_readiness",
            "readiness": {
                "scope": "source_pr_readiness",
                "ready": false,
                "proof_ready": false,
                "blockers": [{
                    "code": "READINESS_BLOCKED",
                    "detail": blocker_detail
                }]
            }
        });
        let diag = super::extract_safe_validation_diagnostic(
            serde_json::to_string(&doc).unwrap().as_bytes(),
            b"",
        );
        assert_eq!(diag.stage, Some("readiness"), "subcode={subcode}");
        assert_eq!(diag.scope, Some("source_pr_readiness"), "subcode={subcode}");
        assert_eq!(
            diag.labels,
            vec![
                subcode,
                "VALIDATION_HISTORY_TASK_UNBOUND",
                "READINESS_BLOCKED"
            ],
            "subcode={subcode}"
        );
        assert!(!diag.message.contains("/tmp/secret"));
    }

    let incomplete_journal = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "Validation error: TASK_JOURNAL_INCOMPLETE_HISTORY: uncheckpointed domain-event suffix for code_secret"
            }]
        }
    });
    let diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&incomplete_journal)
            .unwrap()
            .as_bytes(),
        b"",
    );
    assert_eq!(
        diag.labels,
        vec!["TASK_JOURNAL_INCOMPLETE_HISTORY", "READINESS_BLOCKED"]
    );
    assert!(!diag.message.contains("code_secret"));
}

#[test]
fn scoped_recovery_gate_comes_from_structured_blockers() {
    let report = serde_json::json!({
        "status": "fail",
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "blockers": [
                {
                    "code": "READINESS_BLOCKED",
                    "failure_gate": "READINESS_GATE_EVIDENCE_STORAGE",
                    "detail": "READINESS_GATE_PROOF_PLANNING: secret child detail",
                },
            ],
        },
    });
    let stderr = b"READINESS_GATE_PROOF_EXECUTION: secret child detail";
    let diagnostic = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&report).unwrap().as_bytes(),
        stderr,
    );
    assert_eq!(
        diagnostic.labels,
        vec!["READINESS_GATE_EVIDENCE_STORAGE", "READINESS_BLOCKED"]
    );
    assert!(!diagnostic.message.contains("secret child detail"));
    let fallback = super::extract_safe_validation_diagnostic(b"", stderr);
    assert!(fallback.labels.is_empty());

    // Precise leaf blockers (including READINESS_GATE_OVERRIDE_UNSUPPORTED) keep
    // precedence and suppress the coarse fallback failure_gate label.
    let override_report = serde_json::json!({
        "status": "fail",
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "blockers": [
                {
                    "code": "READINESS_BLOCKED",
                    "failure_gate": "READINESS_GATE_INVOCATION",
                    "detail": "READINESS_GATE_OVERRIDE_UNSUPPORTED: secret override detail",
                },
            ],
        },
    });
    let override_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&override_report).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(
        override_diag.labels,
        vec!["READINESS_GATE_OVERRIDE_UNSUPPORTED", "READINESS_BLOCKED"]
    );
    assert!(!override_diag.message.contains("secret override detail"));
}

#[test]
fn scoped_validation_diagnostics_preserve_incompatible_native_executable_and_platform_codes() {
    // 1. Current runtime emits typed INCOMPATIBLE_NATIVE_EXECUTABLE alongside #1544 check/path detail.
    let den_typed = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "publication_ready": false,
        "report": {
            "status": "fail",
            "fail_count": 1,
            "failures": [
                "publication_readiness: INCOMPATIBLE_NATIVE_EXECUTABLE: fmt: /nix/store/secret-den-hash-alejandra-4.1.0/bin/alejandra is Mach-O arm64; native Linux validation requires ELF x86_64"
            ]
        },
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [{
                "code": "INCOMPATIBLE_NATIVE_EXECUTABLE",
                "detail": "fmt: /nix/store/secret-den-hash-alejandra-4.1.0/bin/alejandra is Mach-O arm64; native Linux validation requires ELF x86_64"
            }]
        }
    });
    let typed_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&den_typed).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(typed_diag.stage, Some("readiness"));
    assert_eq!(typed_diag.scope, Some("repository_local_readiness"));
    assert_eq!(typed_diag.labels, vec!["INCOMPATIBLE_NATIVE_EXECUTABLE"]);
    assert!(
        typed_diag
            .message
            .contains("INCOMPATIBLE_NATIVE_EXECUTABLE")
    );
    assert!(!typed_diag.message.contains("/nix/store"));
    assert!(!typed_diag.message.contains("alejandra"));
    assert!(typed_diag.message.len() < 1024);

    // 2. Legacy/wrapped READINESS_BLOCKED carrying #1544 executable-format text still surfaces INCOMPATIBLE_NATIVE_EXECUTABLE first.
    let den_wrapped = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "publication_ready": false,
        "report": {
            "status": "fail",
            "fail_count": 1,
            "failures": [
                "publication_readiness: READINESS_BLOCKED: shellcheck: /nix/store/secret-den-hash-shellcheck/bin/shellcheck is ELF x86_64 (64-bit); native macOS validation requires Mach-O arm64"
            ]
        },
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [{
                "code": "READINESS_BLOCKED",
                "detail": "shellcheck: /nix/store/secret-den-hash-shellcheck/bin/shellcheck is ELF x86_64 (64-bit); native macOS validation requires Mach-O arm64"
            }]
        }
    });
    let wrapped_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&den_wrapped).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(wrapped_diag.stage, Some("readiness"));
    assert_eq!(wrapped_diag.scope, Some("repository_local_readiness"));
    assert_eq!(
        wrapped_diag.labels,
        vec!["INCOMPATIBLE_NATIVE_EXECUTABLE", "READINESS_BLOCKED"]
    );
    assert!(!wrapped_diag.message.contains("/nix/store"));
    assert!(!wrapped_diag.message.contains("shellcheck"));

    // 3. Per-platform contract selection blockers also survive scoped recovery cleanly.
    let platform_doc = serde_json::json!({
        "status": "fail",
        "scope": "publication_readiness",
        "readiness": {
            "scope": "repository_local_readiness",
            "ready": false,
            "proof_ready": false,
            "blockers": [
                {
                    "code": "REPOSITORY_COMMAND_CONTRACT",
                    "detail": "MISSING_PLATFORM_EXECUTION: no reviewed execution entry for host platform linux-x86_64"
                },
                {
                    "code": "REPOSITORY_COMMAND_CONTRACT",
                    "detail": "INCOMPATIBLE_TARGET_EXECUTOR: deployment target \"macos-only\" requires platform [\"macos-aarch64\"]"
                }
            ]
        }
    });
    let platform_diag = super::extract_safe_validation_diagnostic(
        serde_json::to_string(&platform_doc).unwrap().as_bytes(),
        b"",
    );
    assert_eq!(
        platform_diag.labels,
        vec![
            "MISSING_PLATFORM_EXECUTION",
            "REPOSITORY_COMMAND_CONTRACT",
            "INCOMPATIBLE_TARGET_EXECUTOR"
        ]
    );
    assert!(!platform_diag.message.contains("macos-only"));
}

#[test]
fn qa_verify_lane_cli_and_rpc_roundtrips_and_anti_self_authorization() {
    use crate::core::deterministic_verification::{
        CurrentVerificationContext, DeterminismBoundary, ExplorationBudget, PinnedProviderBinary,
        ResourceCeiling, ReviewAuditStatus, VERIFICATION_LANE_SCHEMA, VerificationAssuranceClass,
        VerificationExecutionEnvironment, VerificationInputDigests, VerificationLaneConfig,
        VerificationObligation, VerificationProviderId, VerificationRunnerObservation,
        VerificationScopeKind, VerificationSubjectBinding, compute_verification_runner_attestation,
    };
    use crate::core::interop;
    use crate::core::store::{Store, StoreKind};
    use clap::Parser;
    use std::collections::BTreeMap;

    // 1. Verify interop manifest and RPC capability registration stay in lockstep.
    let manifest = interop::builtin_manifest();
    assert!(interop::validate_manifest(&manifest).is_ok());
    for op in [
        "verify.lane.capabilities",
        "verify.lane.run",
        "verify.lane.inspect",
        "verify.lane.replay",
    ] {
        assert!(
            interop::RPC_OPS.contains(&op),
            "interop::RPC_OPS missing {op}"
        );
        assert!(
            crate::core::rpc::generate_capabilities()
                .capabilities
                .iter()
                .any(|c| c.name == op),
            "rpc::generate_capabilities missing {op}"
        );
    }

    // 2. CLI parsing preserves existing commands and adds `qa verify lane <...>`.
    let parsed_caps = super::VerifyCli::try_parse_from([
        "verify",
        "--json",
        "lane",
        "capabilities",
        "--platform",
        "macos-aarch64",
    ])
    .expect("parse qa verify lane capabilities");
    assert!(super::is_read_only_lane_lookup(&parsed_caps));
    assert!(!super::is_commit_lookup(&parsed_caps));

    let parsed_commit = super::VerifyCli::try_parse_from(["verify", "commit", "8fd6a0de1"])
        .expect("existing commit subcommand preserved");
    assert!(super::is_commit_lookup(&parsed_commit));
    assert!(!super::is_read_only_lane_lookup(&parsed_commit));

    // 3. End-to-end CLI & in-process Library RPC round-trip in an isolated temp project.
    let tmp = tempdir().expect("tempdir");
    let decapod_dir = tmp.path().join(".decapod");
    let data_dir = decapod_dir.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::write(
        decapod_dir.join("config.toml"),
        "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\n",
    )
    .expect("config.toml");

    // Offline capabilities RPC works cleanly with zero providers configured.
    let caps_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-2380".to_string(),
            session_password: None,
            op: "verify.lane.capabilities".to_string(),
            params: serde_json::json!({ "host_platform": "macos-aarch64" }),
            request_id: Some("req-caps-2380".to_string()),
        },
        None,
    )
    .expect("verify.lane.capabilities rpc");
    assert!(caps_resp.success, "{caps_resp:?}");
    let caps_data = caps_resp.result.expect("caps payload");
    assert_eq!(caps_data["schema"], VERIFICATION_LANE_SCHEMA);
    assert_eq!(caps_data["ordinary_validate_impact"], "none");
    assert_eq!(caps_data["grants_validation_or_release_readiness"], false);

    // Prepare a pinned Anneal config + obligation + trusted observation AND adverse fixtures.
    let exe_sha = "sha256_anneal_pinned";
    let cfg = VerificationLaneConfig {
        enabled: true,
        providers: vec![PinnedProviderBinary {
            provider: VerificationProviderId::Anneal,
            pinned_revision: VerificationProviderId::Anneal.pinned_revision().to_string(),
            checker_version: "anneal-0.1.0-alpha+lean4.16".to_string(),
            executable_path: "/opt/verified/anneal".to_string(),
            executable_sha256: exe_sha.to_string(),
            lockfile_sha256: Some("lock_anneal".to_string()),
            allowed_flags: vec![],
            supported_platforms: vec!["linux-x86_64".to_string()],
            license_reviewed: true,
            supply_chain_reviewed: true,
            tcb_audit_status: ReviewAuditStatus::Unreviewed,
            spec_review_status: ReviewAuditStatus::Unreviewed,
        }],
        resource_ceiling: ResourceCeiling::default(),
        allow_network_install: false,
        allow_production_credentials: false,
    };
    let inputs = VerificationInputDigests {
        model_digest: "model_anneal_v1".to_string(),
        fixture_digest: None,
        config_digest: "cfg_anneal_v1".to_string(),
        schedule_digest: None,
        additional_digests: BTreeMap::new(),
    };
    let ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "ob_rpc_anneal_2380".to_string(),
        property_name: "conservation_theorem".to_string(),
        provider: VerificationProviderId::Anneal,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
            tree_sha: "tree_anneal_v1".to_string(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "issue:2380".to_string(),
            specification_revision: "spec_v1".to_string(),
            property_digest: "prop_anneal_v1".to_string(),
            declared_scope: "src/decapod/core/formal_obligations.rs::CapacityAccountingState"
                .to_string(),
            scope_kind: VerificationScopeKind::FunctionOrModuleSubset,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: VerificationProviderId::Anneal.pinned_revision().to_string(),
        expected_checker_version: "anneal-0.1.0-alpha+lean4.16".to_string(),
        expected_toolchain_digest: "lean4_tc_v1".to_string(),
        input_digests: inputs.clone(),
        determinism_boundary: DeterminismBoundary::default(),
        exploration_budget: None,
        assumptions: vec!["lean_kernel_soundness".to_string()],
        limitations: vec![],
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    // Adverse fixture: vacuous proof with `sorry` must fail closed as incomplete_or_unsupported.
    let sorry_stdout = "warning: declaration uses 'sorry'";
    let sorry_att = compute_verification_runner_attestation(
        &ob.obligation_id,
        VerificationProviderId::Anneal,
        &ob.expected_provider_revision,
        exe_sha,
        &ob.expected_toolchain_digest,
        &ob.subject.property_digest,
        &inputs,
        0,
        false,
        &[],
        sorry_stdout,
        "",
    );
    let sorry_obs = VerificationRunnerObservation {
        provider: VerificationProviderId::Anneal,
        provider_revision: ob.expected_provider_revision.clone(),
        checker_version: ob.expected_checker_version.clone(),
        observed_executable_sha256: exe_sha.to_string(),
        observed_toolchain_digest: ob.expected_toolchain_digest.clone(),
        observed_property_digest: ob.subject.property_digest.clone(),
        observed_input_digests: inputs.clone(),
        execution_environment: VerificationExecutionEnvironment {
            platform: "linux-x86_64".to_string(),
            isolation_boundary: "rootless_oci_container".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest: ob.expected_toolchain_digest.clone(),
        },
        exit_code: 0,
        timed_out: false,
        resource_ceiling_exceeded: false,
        sandbox_unavailable: false,
        unsupported_reason: None,
        counterexample_found: false,
        counterexample_trace: vec![],
        counterexample_seed: None,
        stdout: sorry_stdout.to_string(),
        stderr: String::new(),
        runtime_ms: 45,
        memory_mib: 128,
        output_bytes: 128,
        observed_budget: None,
        produced_by_trusted_runner: true,
        runner_attestation_sha256: sorry_att,
        evidence_refs: vec!["artifact://anneal/sorry".to_string()],
        vacuous_or_admitted_hole_detected: false,
    };
    let sorry_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-2380".to_string(),
            session_password: None,
            op: "verify.lane.run".to_string(),
            params: serde_json::json!({
                "config": cfg,
                "obligation": ob,
                "observation": sorry_obs,
                "persist": false
            }),
            request_id: Some("req-sorry-2380".to_string()),
        },
        None,
    )
    .expect("verify.lane.run sorry rpc");
    assert!(sorry_resp.success);
    let sorry_data = sorry_resp.result.unwrap();
    assert_eq!(sorry_data["assurance_class"], "incomplete_or_unsupported");
    assert!(
        sorry_data["rejection_codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "VACUOUS_OR_ADMITTED_HOLE_REJECTED")
    );

    // Positive trusted Anneal theorem persisted via `verify.lane.run`.
    let ok_stdout = "anneal: theorem conservation_theorem machine-checked in Lean 4";
    let ok_att = compute_verification_runner_attestation(
        &ob.obligation_id,
        VerificationProviderId::Anneal,
        &ob.expected_provider_revision,
        exe_sha,
        &ob.expected_toolchain_digest,
        &ob.subject.property_digest,
        &inputs,
        0,
        false,
        &[],
        ok_stdout,
        "",
    );
    let ok_obs = VerificationRunnerObservation {
        stdout: ok_stdout.to_string(),
        runner_attestation_sha256: ok_att,
        ..sorry_obs
    };
    let run_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-2380".to_string(),
            session_password: None,
            op: "verify.lane.run".to_string(),
            params: serde_json::json!({
                "config": cfg,
                "obligation": ob,
                "observation": ok_obs,
                "persist": true
            }),
            request_id: Some("req-run-2380".to_string()),
        },
        None,
    )
    .expect("verify.lane.run ok rpc");
    assert!(run_resp.success, "{run_resp:?}");
    let run_data = run_resp.result.unwrap();
    let evidence_id = run_data["evidence_id"].as_str().unwrap().to_string();
    assert_eq!(run_data["assurance_class"], "machine_checked_theorem");
    assert_eq!(run_data["is_universal_proof_unconditional"], false);
    assert_eq!(run_data["grants_validation_or_release_readiness"], false);
    assert_eq!(run_data["tcb_audit_status"], "unreviewed");
    assert_eq!(run_data["spec_review_status"], "unreviewed");

    // Inspect via `verify.lane.inspect` with stale context -> StaleOrInapplicable.
    let stale_ctx = CurrentVerificationContext {
        repository_id: ob.subject.repository_id.clone(),
        commit_sha: "different_commit".to_string(),
        tree_sha: ob.subject.tree_sha.clone(),
        property_digest: ob.subject.property_digest.clone(),
        model_digest: inputs.model_digest.clone(),
        config_digest: inputs.config_digest.clone(),
        toolchain_digest: ob.expected_toolchain_digest.clone(),
        provider_revision: ob.expected_provider_revision.clone(),
        custody_revoked: false,
    };
    let inspect_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-2380".to_string(),
            session_password: None,
            op: "verify.lane.inspect".to_string(),
            params: serde_json::json!({
                "filter": { "evidence_id": evidence_id },
                "current_context": stale_ctx
            }),
            request_id: Some("req-inspect-2380".to_string()),
        },
        None,
    )
    .expect("verify.lane.inspect rpc");
    assert!(inspect_resp.success);
    let inspect_data = inspect_resp.result.unwrap();
    assert_eq!(inspect_data["total_matched"], 1);
    assert_eq!(
        inspect_data["records"][0]["applicability"]["effective_class"],
        "stale_or_inapplicable"
    );

    // Replay via `verify.lane.replay` with matching trusted observation -> reproducible=true,
    // still distinct from correctness and never granting readiness.
    let replay_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-2380".to_string(),
            session_password: None,
            op: "verify.lane.replay".to_string(),
            params: serde_json::json!({
                "evidence_id": evidence_id,
                "replay_observation": ok_obs
            }),
            request_id: Some("req-replay-2380".to_string()),
        },
        None,
    )
    .expect("verify.lane.replay rpc");
    assert!(replay_resp.success, "{replay_resp:?}");
    let replay_data = replay_resp.result.unwrap();
    assert_eq!(replay_data["replay_executed"], true);
    assert_eq!(replay_data["reproducible"], true);
    assert_eq!(
        replay_data["reproducibility_distinct_from_correctness"],
        true
    );
    assert_eq!(replay_data["grants_validation_or_release_readiness"], false);

    // CLI `run_verify_cli` round-trip for `qa verify lane inspect --evidence-id ...`
    let store = Store {
        kind: StoreKind::Repo,
        root: data_dir,
    };
    let cli_inspect = super::VerifyCli::try_parse_from([
        "verify",
        "--json",
        "lane",
        "inspect",
        "--evidence-id",
        &evidence_id,
    ])
    .expect("parse inspect");
    super::run_verify_cli(&store, tmp.path(), cli_inspect).expect("run_verify_cli inspect");

    // Ensure ExplorationBudget type is exercised for budget-downgrade negative control too.
    let _ = ExplorationBudget {
        max_steps: 10,
        max_schedules: 2,
        max_depth: 4,
        seed_count: 1,
        observed_states_explored: 5,
        observed_transitions_covered: 3,
        observed_branches_covered: None,
        minimum_required_steps: Some(10),
        minimum_required_schedules: Some(2),
    };
    let _ = VerificationAssuranceClass::ObservedCounterexample;
}

#[test]
fn unified_2380_end_to_end_cli_rpc_anneal_tear_non_conflation_and_live_replay() {
    use crate::core::anneal_pilot::build_synthetic_valid_receipt_and_context;
    use crate::core::deterministic_verification::{
        ANNEAL_PINNED_REVISION, CurrentVerificationContext, DeterminismBoundary, ProviderRunInput,
        ResourceCeiling, TEAR_PINNED_REVISION, VERIFICATION_LANE_SCHEMA, VerificationInputDigests,
        VerificationObligation, VerificationProviderId, VerificationScopeKind,
        VerificationSubjectBinding,
    };
    use crate::core::store::{Store, StoreKind};
    use crate::core::tear_pilot::{
        TEAR_PILOT_TOKEN_PREFIX, TearExplorationConfig, TearFaultInjection,
        compute_custody_model_digest,
    };
    use clap::Parser;
    use std::collections::BTreeMap;

    // 1. Unconfigured repo orthogonality: read-only capabilities via CLI & RPC work
    //    offline without creating a database or altering ordinary repo state.
    let unconfigured = tempdir().expect("unconfigured repo");
    std::fs::create_dir_all(unconfigured.path().join(".decapod")).expect("unconfigured .decapod");
    let unconfigured_data = unconfigured.path().join(".decapod/data");
    let unconfigured_store = Store {
        kind: StoreKind::Repo,
        root: unconfigured_data.clone(),
    };
    let cli_caps = super::VerifyCli::try_parse_from([
        "verify",
        "--json",
        "lane",
        "capabilities",
        "--platform",
        "macos-aarch64",
    ])
    .expect("parse capabilities");
    assert!(super::is_read_only_lane_lookup(&cli_caps));
    super::run_verify_cli(&unconfigured_store, unconfigured.path(), cli_caps)
        .expect("unconfigured capabilities cli");
    assert!(
        !unconfigured_data.join("decapod.db").exists(),
        "read-only capability probe must not create decapod.db on unconfigured repo"
    );

    let caps_resp = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: unconfigured.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.capabilities".to_string(),
            params: serde_json::json!({ "host_platform": "macos-aarch64" }),
            request_id: Some("req-unified-caps".to_string()),
        },
        None,
    )
    .expect("verify.lane.capabilities rpc");
    assert!(caps_resp.success, "{caps_resp:?}");
    let caps_json = caps_resp.result.expect("caps payload");
    assert_eq!(caps_json["ordinary_validate_impact"], "none");
    assert_eq!(caps_json["grants_validation_or_release_readiness"], false);
    assert_eq!(caps_json["providers"].as_array().unwrap().len(), 2);
    for prov in caps_json["providers"].as_array().unwrap() {
        assert!(
            prov["provider_probe"].is_object(),
            "each provider must expose live adapter probe facts"
        );
    }

    // 2. Canonical SQLite repo workspace for end-to-end Anneal + Tear persistence & replay.
    let tmp = tempdir().expect("repo");
    let data_dir = tmp.path().join(".decapod/data");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let store = Store {
        kind: StoreKind::Repo,
        root: data_dir.clone(),
    };

    // 2a. Persist live Anneal Receipt v3 via `verify.lane.run` RPC.
    let (anneal_receipt_val, anneal_ctx) = build_synthetic_valid_receipt_and_context();
    let anneal_receipt_json = serde_json::to_string(&anneal_receipt_val).expect("receipt json");
    let commit_sha = anneal_ctx.candidate_commit_sha.clone();
    let tree_sha = anneal_ctx
        .expected_capture_sha256
        .clone()
        .expect("capture sha");
    let anneal_ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "obl-e2e-anneal".to_string(),
        property_name: "capacity_conservation_holds".to_string(),
        provider: VerificationProviderId::Anneal,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: Some(tree_sha.clone()),
            accepted_intent_ref: "intent:2380-e2e".to_string(),
            specification_revision: "spec-v1".to_string(),
            property_digest: anneal_ctx
                .expected_property
                .specification_manifest_sha256
                .clone(),
            declared_scope: "selected_unit".to_string(),
            scope_kind: VerificationScopeKind::FunctionOrModuleSubset,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: ANNEAL_PINNED_REVISION.to_string(),
        expected_checker_version: "anneal-0.2.0-alpha".to_string(),
        expected_toolchain_digest: anneal_ctx.expected_lean_toolchain.clone(),
        input_digests: VerificationInputDigests {
            model_digest: anneal_ctx.expected_model_manifest_sha256.clone(),
            fixture_digest: None,
            config_digest: "cfg_e2e_anneal".to_string(),
            schedule_digest: None,
            additional_digests: BTreeMap::new(),
        },
        determinism_boundary: DeterminismBoundary::default(),
        exploration_budget: None,
        assumptions: anneal_ctx.expected_assumptions.clone(),
        limitations: Vec::new(),
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    let anneal_run = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.run".to_string(),
            params: serde_json::json!({
                "obligation": anneal_ob,
                "provider_input": ProviderRunInput::AnnealReceiptV3 {
                    receipt_json: anneal_receipt_json,
                    context: Box::new(anneal_ctx),
                },
                "persist": true
            }),
            request_id: Some("req-e2e-anneal-run".to_string()),
        },
        None,
    )
    .expect("anneal verify.lane.run rpc");
    assert!(anneal_run.success, "{anneal_run:?}");
    let anneal_res = anneal_run.result.expect("anneal run payload");
    let anneal_id = anneal_res["evidence_id"].as_str().unwrap().to_string();
    assert_eq!(anneal_res["assurance_class"], "machine_checked_theorem");
    assert_eq!(anneal_res["grants_validation_or_release_readiness"], false);
    assert_eq!(anneal_res["tcb_audit_status"], "unreviewed");
    assert_eq!(anneal_res["spec_review_status"], "unreviewed");

    // 2b. Persist live Tear clean custody exploration via CLI `qa verify lane run --provider-input`.
    let mut clean_tear_cfg = TearExplorationConfig::canonical_custody_pilot(&commit_sha, 23);
    clean_tear_cfg.bounds.max_schedules = 2;
    clean_tear_cfg.bounds.max_steps_per_schedule = 6;
    let tear_model_digest = compute_custody_model_digest();
    let tear_clean_ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "obl-e2e-tear-clean".to_string(),
        property_name: "repository_local_custody_invariants".to_string(),
        provider: VerificationProviderId::Tear,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "intent:2380-e2e".to_string(),
            specification_revision: "custody-model-v1".to_string(),
            property_digest: tear_model_digest.clone(),
            declared_scope: "repository_local_custody_pilot".to_string(),
            scope_kind: VerificationScopeKind::BoundedStateMachineExploration,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: TEAR_PINNED_REVISION.to_string(),
        expected_checker_version: "tear-0.3.1".to_string(),
        expected_toolchain_digest: "tear-toolchain-0.3.1".to_string(),
        input_digests: VerificationInputDigests {
            model_digest: tear_model_digest.clone(),
            fixture_digest: None,
            config_digest: "cfg_e2e_tear".to_string(),
            schedule_digest: None,
            additional_digests: BTreeMap::new(),
        },
        determinism_boundary: DeterminismBoundary::default(),
        exploration_budget: None,
        assumptions: vec!["ring3_disposable_sqlite".to_string()],
        limitations: Vec::new(),
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    let tear_ob_path = tmp.path().join("tear_clean_ob.json");
    let tear_in_path = tmp.path().join("tear_clean_input.json");
    std::fs::write(
        &tear_ob_path,
        serde_json::to_string_pretty(&tear_clean_ob).unwrap(),
    )
    .expect("write tear ob");
    std::fs::write(
        &tear_in_path,
        serde_json::to_string_pretty(&ProviderRunInput::TearCustody {
            config: Box::new(clean_tear_cfg),
        })
        .unwrap(),
    )
    .expect("write tear input");
    let cli_run = super::VerifyCli::try_parse_from([
        "verify",
        "--json",
        "lane",
        "run",
        "--obligation",
        tear_ob_path.to_str().unwrap(),
        "--provider-input",
        tear_in_path.to_str().unwrap(),
    ])
    .expect("parse tear cli run");
    super::run_verify_cli(&store, tmp.path(), cli_run).expect("run tear cli");

    // Inspect both records side-by-side via `verify.lane.inspect`: non-conflated classes!
    let inspect_both = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.inspect".to_string(),
            params: serde_json::json!({ "filter": {} }),
            request_id: Some("req-e2e-inspect-both".to_string()),
        },
        None,
    )
    .expect("inspect both rpc");
    assert!(inspect_both.success, "{inspect_both:?}");
    let both_data = inspect_both.result.expect("both payload");
    assert_eq!(both_data["total_matched"], 2);
    assert_eq!(both_data["grants_validation_or_release_readiness"], false);
    let recs = both_data["records"].as_array().unwrap();
    let rec_anneal = recs
        .iter()
        .find(|r| r["record"]["provider_id"] == "anneal")
        .expect("anneal record");
    let rec_tear = recs
        .iter()
        .find(|r| r["record"]["provider_id"] == "tear")
        .expect("tear record");
    assert_eq!(
        rec_anneal["record"]["assurance_class"],
        "machine_checked_theorem"
    );
    assert_eq!(
        rec_tear["record"]["assurance_class"],
        "bounded_deterministic_exploration"
    );
    assert_ne!(
        rec_anneal["record"]["assurance_class"],
        rec_tear["record"]["assurance_class"]
    );
    assert_eq!(rec_anneal["record_digest_valid"], true);
    assert_eq!(rec_tear["record_digest_valid"], true);
    assert_eq!(
        rec_anneal["record"]["grants_validation_or_release_readiness"],
        false
    );
    assert_eq!(
        rec_tear["record"]["grants_validation_or_release_readiness"],
        false
    );
    let tear_clean_id = rec_tear["record"]["evidence_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. End-to-End Tear Counterexample Persist -> Inspect -> Live Deterministic Replay.
    let mut fault_cfg = TearExplorationConfig::canonical_custody_pilot(&commit_sha, 31);
    fault_cfg.bounds.max_schedules = 4;
    fault_cfg.bounds.max_steps_per_schedule = 8;
    fault_cfg.fault_injection = TearFaultInjection::BypassStaleGenerationFence;
    let mut tear_fault_ob = tear_clean_ob.clone();
    tear_fault_ob.obligation_id = "obl-e2e-tear-fault".to_string();

    let fault_run = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.run".to_string(),
            params: serde_json::json!({
                "obligation": tear_fault_ob,
                "provider_input": ProviderRunInput::TearCustody { config: Box::new(fault_cfg) },
                "persist": true
            }),
            request_id: Some("req-e2e-tear-fault".to_string()),
        },
        None,
    )
    .expect("tear fault verify.lane.run rpc");
    assert!(fault_run.success, "{fault_run:?}");
    let fault_res = fault_run.result.expect("fault payload");
    let fault_id = fault_res["evidence_id"].as_str().unwrap().to_string();
    assert_eq!(fault_res["assurance_class"], "observed_counterexample");
    assert_eq!(fault_res["grants_validation_or_release_readiness"], false);
    let replay_token = fault_res["replay_handle"]["replay_id"]
        .as_str()
        .expect("replay token");
    assert!(
        replay_token.starts_with(TEAR_PILOT_TOKEN_PREFIX),
        "expected tpbt1_decapod_ replay token, got {replay_token}"
    );

    // Inspect persisted fault record back from SQLite.
    let inspect_fault = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.inspect".to_string(),
            params: serde_json::json!({ "filter": { "evidence_id": fault_id } }),
            request_id: Some("req-e2e-inspect-fault".to_string()),
        },
        None,
    )
    .expect("inspect fault rpc");
    assert!(inspect_fault.success);
    let inspect_fault_data = inspect_fault.result.unwrap();
    assert_eq!(inspect_fault_data["total_matched"], 1);
    assert_eq!(
        inspect_fault_data["records"][0]["record"]["replay_handle"]["replay_id"],
        replay_token
    );

    // Live replay WITHOUT synthetic observation via `verify.lane.replay` RPC -> runs real
    // `tear_pilot::replay_from_token` in a fresh disposable SQLite store!
    let live_replay = crate::execute_library_rpc(
        crate::LibraryRpcRequest {
            cwd: tmp.path().to_path_buf(),
            agent_id: "test-agent-unified".to_string(),
            session_password: None,
            op: "verify.lane.replay".to_string(),
            params: serde_json::json!({ "evidence_id": fault_id }),
            request_id: Some("req-e2e-live-replay".to_string()),
        },
        None,
    )
    .expect("live tear replay rpc");
    assert!(live_replay.success, "{live_replay:?}");
    let live_replay_data = live_replay.result.unwrap();
    assert_eq!(live_replay_data["replay_executed"], true);
    assert_eq!(live_replay_data["reproducible"], true);
    assert_eq!(
        live_replay_data["reproducibility_distinct_from_correctness"],
        true
    );
    assert_eq!(
        live_replay_data["grants_validation_or_release_readiness"],
        false
    );
    assert_eq!(
        live_replay_data["original_assurance_class"],
        "observed_counterexample"
    );

    // Also exercise CLI `qa verify lane replay --evidence-id <fault_id>`!
    let cli_replay = super::VerifyCli::try_parse_from([
        "verify",
        "--json",
        "lane",
        "replay",
        "--evidence-id",
        &fault_id,
    ])
    .expect("parse cli replay");
    super::run_verify_cli(&store, tmp.path(), cli_replay).expect("cli live replay");

    // 4. Unified drift invalidation via `verify.lane.inspect` invalidates BOTH Anneal and Tear
    //    identically to `stale_or_inapplicable`.
    let drifted_ctx = CurrentVerificationContext {
        repository_id: "DecapodLabs/decapod".to_string(),
        commit_sha: "drifted_commit_sha".to_string(),
        tree_sha: "drifted_tree_sha".to_string(),
        property_digest: "drifted_property".to_string(),
        model_digest: "drifted_model".to_string(),
        config_digest: "drifted_cfg".to_string(),
        toolchain_digest: "drifted_toolchain".to_string(),
        provider_revision: "drifted_rev".to_string(),
        custody_revoked: false,
    };
    for (label, id) in [("anneal", &anneal_id), ("tear", &tear_clean_id)] {
        let stale_inspect = crate::execute_library_rpc(
            crate::LibraryRpcRequest {
                cwd: tmp.path().to_path_buf(),
                agent_id: "test-agent-unified".to_string(),
                session_password: None,
                op: "verify.lane.inspect".to_string(),
                params: serde_json::json!({
                    "filter": { "evidence_id": id },
                    "current_context": drifted_ctx
                }),
                request_id: Some(format!("req-stale-{label}")),
            },
            None,
        )
        .expect("stale inspect rpc");
        assert!(stale_inspect.success);
        let stale_data = stale_inspect.result.unwrap();
        assert_eq!(stale_data["total_matched"], 1);
        assert_eq!(
            stale_data["records"][0]["applicability"]["applicable"],
            false
        );
        assert_eq!(
            stale_data["records"][0]["applicability"]["effective_class"],
            "stale_or_inapplicable"
        );
        assert_eq!(
            stale_data["records"][0]["applicability"]["historical_record_preserved"],
            true
        );
    }
}

#[test]
fn extract_safe_diagnostic_codes_from_streams_emits_allowlisted_codes_without_leaking_secrets_2570()
{
    let stderr = concat!(
        "VALIDATION_LEASE_TTL_LOW: advisory line must not count\n",
        "Validation error: WORKSPACE_DISK_SPACE_LOW: available=10 required=100\n",
        "SECRET_SENTINEL_2570_DO_NOT_LEAK\n",
        "API_TOKEN=super_secret_env_value\n",
        "/Users/private/local/path/secret.txt\n"
    )
    .as_bytes();
    let stdout = b"raw command stdout output with READINESS_BLOCKED and /private/tmp/leak";

    let codes = super::extract_safe_diagnostic_codes_from_streams(stderr, stdout);
    assert_eq!(
        codes,
        vec!["WORKSPACE_DISK_SPACE_LOW", "READINESS_BLOCKED"],
        "leaf workspace code must be ranked ahead of generic READINESS_BLOCKED"
    );
    let joined = codes.join(" ");
    assert!(!joined.contains("SECRET_SENTINEL"));
    assert!(!joined.contains("super_secret"));
    assert!(!joined.contains("/Users/"));
    assert!(!joined.contains("/private/tmp"));
}
