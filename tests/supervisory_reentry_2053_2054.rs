//! Adversarial unit & integration tests for supervisory re-entry delta (#2053),
//! bounded actionable human dependencies (#2054 + P0 #1949/#2294), and #2277
//! Phase 2 read-side semantic observation operation coverage.

use decapod::core::db::Connection;
use decapod::core::observability_projections as obs;
use decapod::core::{events, obligation, schemas, storage_scope, todo};
use decapod::plugins::{decide, federation, health, policy};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test Author")
        .env("GIT_AUTHOR_EMAIL", "test@decapod.local")
        .env("GIT_COMMITTER_NAME", "Test Committer")
        .env("GIT_COMMITTER_EMAIL", "test@decapod.local")
        .args(args)
        .output()
        .expect("git invocation");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn init_git_repo_with_db(root: &Path) -> std::path::PathBuf {
    git(root, &["init", "-b", "master"]);
    fs::create_dir_all(root.join(".decapod/data")).unwrap();
    let data = root.join(".decapod/data");
    todo::initialize_todo_db(&data).unwrap();
    health::initialize_health_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    decide::initialize_decide_db(&data).unwrap();
    policy::initialize_policy_db(&data).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    storage_scope::ensure(&conn, &data).unwrap();
    events::ensure_tables(&conn).unwrap();
    data
}

fn write_governance(root: &Path, gov: serde_json::Value) {
    let path = root.join(".decapod/governance.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string_pretty(&gov).unwrap()).unwrap();
}

/// 1. Material delegated decision & supersession/correction delta from prior baseline (#2053).
#[test]
fn material_delegated_decision_and_supersession_delta_from_prior_baseline() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "change": {
                "id": "change_01TESTBASE",
                "base_commit": "0000000000000000000000000000000000000000",
                "target_base": "master"
            },
            "intents": {
                "intent:checkout-api": {
                    "id": "intent:checkout-api",
                    "raw_intent": "Expose deterministic checkout retry API without double-charging.",
                    "refined_intent": "Expose deterministic checkout retry API without double-charging.",
                    "constraints": ["idempotent_post_required", "legacy_v1_header_kept"],
                    "assumptions": ["retries_use_client_key"],
                    "status": "refined",
                    "updated_sequence": 1
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Checkout retry API",
                    "intent": "Expose deterministic checkout retry API without double-charging.",
                    "state": "APPROVED",
                    "instruction_revision": "rev-1",
                    "human_questions": [],
                    "unresolved_contradictions": []
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "baseline governance"]);
    let base_sha = git(root, &["rev-parse", "HEAD"]);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "change": {
                "id": "change_01TESTBASE",
                "base_commit": base_sha,
                "target_base": "master"
            },
            "intents": {
                "intent:checkout-api": {
                    "id": "intent:checkout-api",
                    "raw_intent": "Expose deterministic checkout retry API without double-charging.",
                    "refined_intent": "Expose deterministic checkout retry API with strict 24h idempotency window.",
                    "constraints": ["idempotent_post_required", "idempotency_ttl_24h"],
                    "assumptions": ["retries_use_client_key", "server_enforces_24h_ttl"],
                    "status": "refined",
                    "updated_sequence": 2
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Checkout retry API",
                    "intent": "Expose deterministic checkout retry API without double-charging.",
                    "state": "APPROVED",
                    "instruction_revision": "rev-2",
                    "human_questions": [],
                    "unresolved_contradictions": []
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(
        root,
        &["commit", "-m", "refined constraints and assumptions"],
    );

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, state_commit_root, status, created_at, updated_at)
         VALUES('obl-idempotency', 'intent:checkout-api', 'high', '[]', ?1, 'open', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z')",
        decapod::params![git(root, &["rev-parse", "HEAD"])],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
         VALUES('dec-default-ttl', 'decision', 'active', 'critical', 'agent_inferred',
                'Public API default idempotency TTL set to 1h',
                'Agent rationale: lower memory footprint under burst retries.',
                'public_interface', 'material,default', '2026-12-08T00:01:00Z', '2026-12-08T00:01:00Z', '', 'agent-a')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
         VALUES('dec-corrected-ttl', 'decision', 'active', 'critical', 'verified',
                'Corrected public API default idempotency TTL to 24h',
                'Corrected to prevent duplicate charges across overnight webhook retries.',
                'public_interface', 'material,default', '2026-12-08T00:02:00Z', '2026-12-08T00:02:00Z', '', 'agent-b')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
         VALUES('edge-corrects-1', 'dec-corrected-ttl', 'dec-default-ttl', 'corrects', '2026-12-08T00:02:01Z', 'agent-b')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
         VALUES('edge-obl-1', 'dec-corrected-ttl', 'obl-idempotency', 'affects_obligation', '2026-12-08T00:02:02Z', 'agent-b')",
        [],
    )
    .unwrap();

    events::append_on_conn(
        &conn,
        events::WORKUNIT,
        &json!({
            "event_id": "ev-base-1",
            "event_type": "workunit.started",
            "task_id": "task-1",
            "ts": "2026-12-08T00:00:00Z",
            "actor": "agent-a",
            "payload": {}
        }),
    )
    .unwrap();
    events::append_on_conn(
        &conn,
        events::WORKUNIT,
        &json!({
            "event_id": "ev-dec-2",
            "event_type": "decision.corrected",
            "task_id": "task-1",
            "ts": "2026-12-08T00:02:05Z",
            "actor": "agent-b",
            "payload": {
                "decision_id": "dec-event-ttl-24h",
                "decision": "Updated public API idempotency TTL default to 24h",
                "rationale": "Avoids retry window overlap with payment processor settlement.",
                "observed_effect": "commit_updated_retry_window_config",
                "affected_obligations": ["obl-idempotency"]
            }
        }),
    )
    .unwrap();

    let proj = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            baseline_ref: Some(base_sha.clone()),
            since_seq: Some(1),
            ..Default::default()
        },
    )
    .expect("project supervisory reentry");

    assert!(proj.read_only);
    assert!(!proj.authoritative);
    assert!(proj.baseline.is_observation_baseline_only);
    assert_eq!(
        proj.baseline.resolution_status,
        obs::BaselineResolutionStatus::Resolved
    );
    assert_eq!(
        proj.baseline.completeness,
        obs::HistoryCompleteness::Complete
    );
    assert_eq!(
        proj.baseline.resolved_baseline_commit.as_deref(),
        Some(base_sha.as_str())
    );

    assert!(proj.intent_constraint_delta.originating_request_preserved);
    assert_eq!(proj.intent_constraint_delta.intent_changed, Some(true));
    assert_eq!(
        proj.intent_constraint_delta.accepted_constraints_added,
        vec!["idempotency_ttl_24h"]
    );
    assert_eq!(
        proj.intent_constraint_delta.accepted_constraints_removed,
        vec!["legacy_v1_header_kept"]
    );

    let orig = proj
        .material_decisions
        .iter()
        .find(|d| d.decision_id == "dec-default-ttl")
        .expect("dec-default-ttl present");
    assert_eq!(
        orig.decision_class,
        obs::DecisionAuthorityClass::MaterialDelegated
    );
    assert!(orig.superseded);
    assert!(orig.corrected);
    assert_eq!(orig.superseded_by.as_deref(), Some("dec-corrected-ttl"));
    assert_eq!(orig.disposition, obs::DecisionDisposition::Corrected);
    assert!(orig.stated_rationale.is_some());
    assert!(orig.observed_effect.is_none());

    let ev_dec = proj
        .material_decisions
        .iter()
        .find(|d| d.decision_id == "dec-event-ttl-24h")
        .expect("event decision present");
    assert_eq!(
        ev_dec.observed_effect.as_deref(),
        Some("commit_updated_retry_window_config")
    );
    assert_eq!(ev_dec.affected_obligations, vec!["obl-idempotency"]);

    assert!(
        proj.epistemic_summary
            .observed_recorded_facts
            .iter()
            .all(|s| s.epistemic_class == obs::EpistemicClass::ObservedRecordedFact)
    );
    assert!(
        !proj.epistemic_summary.agent_declared_rationales.is_empty()
            && proj
                .epistemic_summary
                .agent_declared_rationales
                .iter()
                .all(|s| s.epistemic_class == obs::EpistemicClass::AgentDeclaredRationale)
    );
}

/// 2. Changed assumption & invalidated/stale proof detection (never trusting health_cache).
#[test]
fn changed_assumption_and_stale_or_failed_proof_detected_without_trusting_health_cache() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "intents": {
                "intent:sync": {
                    "id": "intent:sync",
                    "raw_intent": "Keep replica reads linearizable.",
                    "assumptions": ["single_writer_leader"],
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Linearizable reads",
                    "intent": "Keep replica reads linearizable.",
                    "state": "APPROVED",
                    "human_questions": [],
                    "unresolved_contradictions": []
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "initial"]);
    let old_sha = git(root, &["rev-parse", "HEAD"]);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "intents": {
                "intent:sync": {
                    "id": "intent:sync",
                    "raw_intent": "Keep replica reads linearizable.",
                    "assumptions": [],
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Linearizable reads",
                    "intent": "Keep replica reads linearizable.",
                    "state": "APPROVED",
                    "human_questions": [],
                    "unresolved_contradictions": []
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "second"]);

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO claims(id, subject, kind, provenance, created_at)
         VALUES('claim-lin-1', 'replica-linearizability', 'invariant', 'test', '2026-12-08T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds)
         VALUES('pe-fail-1', 'claim-lin-1', '1796780000Z', 'ci', 'fail', 3600)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO health_cache(claim_id, computed_state, reason, updated_at)
         VALUES('claim-lin-1', 'VERIFIED', 'stale cached pass', '2026-12-08T00:00:01Z')",
        [],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, state_commit_root, status, created_at, updated_at)
         VALUES('obl-lin-1', 'intent:sync', 'critical', '[\"claim-lin-1\"]', ?1, 'open', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z')",
        decapod::params![old_sha],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
         VALUES('asm-leader', 'assumption', 'disproved', 'critical', 'agent_inferred',
                'Assume single leader never splits', 'Disproved by failover test', 'repo', '', '2026-12-08T00:00:00Z', '2026-12-08T00:01:00Z', '', 'agent-a')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO node_edges(id, source_id, target_id, edge_type, created_at, actor)
         VALUES('edge-asm-obl', 'asm-leader', 'obl-lin-1', 'affects_obligation', '2026-12-08T00:01:01Z', 'agent-a')",
        [],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO tasks(id, hash, title, status, created_at, updated_at, dir_path, scope)
         VALUES('task-lin', '01lin0', 'Linearizability test', 'in_progress', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'root')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO task_verification(todo_id, last_verified_status, verification_artifacts, updated_at)
         VALUES('task-lin', 'passed', ?1, '2026-12-08T00:00:05Z')",
        decapod::params![json!({ "verified_commit_sha": old_sha }).to_string()],
    )
    .unwrap();

    let proj = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            baseline_ref: Some(old_sha.clone()),
            ..Default::default()
        },
    )
    .unwrap();

    let asm = proj
        .assumption_proof_delta
        .assumption_changes
        .iter()
        .find(|a| a.assumption_id == "asm-leader")
        .expect("disproved assumption present");
    assert_eq!(asm.status, "disproved");
    assert_eq!(asm.affected_obligations, vec!["obl-lin-1"]);

    assert!(
        proj.epistemic_summary
            .supported_potential_consequences
            .iter()
            .any(|s| s.code == "assumption_invalidation_obligation_impact"
                && s.epistemic_class == obs::EpistemicClass::SupportedPotentialConsequence)
    );

    let obl = proj
        .intent_constraint_delta
        .obligations_delta
        .iter()
        .find(|o| o.obligation_id == "obl-lin-1")
        .expect("obligation present");
    assert_eq!(
        obl.change_kind,
        obs::ObligationChangeKind::EvidenceInvalidated
    );
    assert_ne!(obl.evidence_applicability, obs::ProofApplicability::Proven);

    assert!(
        proj.assumption_proof_delta
            .proof_changes
            .iter()
            .any(|p| p.claim_id.as_deref() == Some("claim-lin-1")
                && p.current_applicability == obs::ProofApplicability::Failed
                && p.invalidated_or_stale)
    );
    assert!(
        proj.assumption_proof_delta
            .proof_changes
            .iter()
            .any(|p| p.subject_kind == "task_verification"
                && p.subject_id == "task-lin"
                && p.current_applicability == obs::ProofApplicability::Stale
                && p.reason == "verification_commit_mismatch_vs_current_head")
    );
}

/// 3. Partial / unavailable / missing baseline MUST NEVER return an empty "complete" delta.
#[test]
fn missing_unresolvable_or_gapped_baseline_reports_partial_or_unavailable_never_empty_delta() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    fs::write(root.join("README.md"), "hello\n").unwrap();
    git(root, &["add", "README.md"]);
    git(root, &["commit", "-m", "readme without governance"]);
    let no_gov_sha = git(root, &["rev-parse", "HEAD"]);

    let no_base =
        obs::project_supervisory_reentry(root, &obs::SupervisoryReentryQuery::default()).unwrap();
    assert!(no_base.baseline.is_observation_baseline_only);
    assert_eq!(
        no_base.baseline.resolution_status,
        obs::BaselineResolutionStatus::NotSpecified
    );
    assert_eq!(
        no_base.baseline.completeness,
        obs::HistoryCompleteness::Unavailable
    );
    assert!(
        no_base
            .epistemic_summary
            .unknowns
            .iter()
            .any(|u| u.code == "baseline_not_specified")
    );

    let bad_ref = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            baseline_ref: Some("deadbeef00000000000000000000000000000000".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        bad_ref.baseline.resolution_status,
        obs::BaselineResolutionStatus::Unavailable
    );
    assert_eq!(
        bad_ref.baseline.completeness,
        obs::HistoryCompleteness::Unavailable
    );
    assert!(
        bad_ref
            .baseline
            .completeness_reasons
            .contains(&"baseline_ref_not_found".to_string())
    );

    let partial_gov = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            baseline_ref: Some(no_gov_sha),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        partial_gov.baseline.resolution_status,
        obs::BaselineResolutionStatus::Partial
    );
    assert_eq!(
        partial_gov.baseline.completeness,
        obs::HistoryCompleteness::Partial
    );
    assert_eq!(partial_gov.intent_constraint_delta.intent_changed, None);
    assert!(
        partial_gov
            .epistemic_summary
            .unknowns
            .iter()
            .any(|u| u.code == "baseline_governance_unavailable")
    );

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute("DELETE FROM events", []).unwrap();
    conn.execute(
        "INSERT INTO events(seq, event_id, stream, event_type, subject_kind, subject_id, actor, ts, payload)
         VALUES(10, 'ev-10', 'workunit', 'workunit.checkpoint', 'task', 't-1', 'agent', '2026-12-08T00:00:00Z', '{}')",
        [],
    )
    .unwrap();
    let gapped = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            since_seq: Some(2),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        gapped.baseline.completeness,
        obs::HistoryCompleteness::Partial
    );
    assert!(
        gapped
            .baseline
            .completeness_reasons
            .contains(&"event_retention_gap_before_since_seq".to_string())
    );

    let ahead = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            since_seq: Some(99),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        ahead.baseline.completeness,
        obs::HistoryCompleteness::Unavailable
    );
    assert!(
        ahead
            .baseline
            .completeness_reasons
            .contains(&"since_seq_ahead_of_observed_event_stream".to_string())
    );
}

/// 4. P0 #1949/#2294 hygiene: zero routine admin, zero human CLI commands, zero manual receipt IDs
///    leaked into actionable_human_dependencies; deduplication & expiry enforced.
#[test]
fn zero_routine_admin_or_cli_instructions_leak_into_actionable_human_dependencies() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "change": {
                "id": "change_01P0HYGIENE",
                "base_commit": "0000000000000000000000000000000000000000",
                "target_base": "master"
            },
            "intents": {
                "intent:billing": {
                    "id": "intent:billing",
                    "raw_intent": "Handle failed invoice renewal.",
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Invoice renewal",
                    "intent": "Handle failed invoice renewal.",
                    "state": "APPROVED",
                    "human_questions": [
                        "Run `decapod session acquire` and export DECAPOD_AGENT_ID=operator to fix session.",
                        "Should failed annual invoices downgrade immediately or enter a 7-day grace period?",
                        "Should failed annual invoices downgrade immediately or enter a 7-day grace period?"
                    ],
                    "unresolved_contradictions": [
                        "Run decapod govern policy consume with manual receipt id --actor maintainer"
                    ],
                    "escalations": [
                        {
                            "human_escalation_permitted": true,
                            "resolved": false,
                            "question": "Approve breaking removal of legacy v1 webhook signing header?",
                            "why_agent_cannot_settle": "Breaking customer contract requires product-owner authorization.",
                            "required_authority": "product_owner",
                            "scope": "public_webhooks",
                            "expires_at": "9999999999Z"
                        },
                        {
                            "human_escalation_permitted": true,
                            "resolved": false,
                            "question": "Run decapod workspace gc and WAL checkpoint on local SQLite",
                            "required_authority": "repository_maintainer"
                        },
                        {
                            "human_escalation_permitted": true,
                            "resolved": true,
                            "question": "Already resolved question must never re-appear"
                        }
                    ]
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "p0 hygiene fixture"]);

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO tasks(id, hash, title, status, depends_on, created_at, updated_at, dir_path, scope)
         VALUES('t-auto', '01aut0', 'Autonomous refactor', 'in_progress', '', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'root')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tasks(id, hash, title, status, depends_on, created_at, updated_at, dir_path, scope)
         VALUES('t-blocked', '01blk0', 'Blocked on t-auto', 'blocked', 't-auto', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'root')",
        [],
    )
    .unwrap();
    events::append_on_conn(
        &conn,
        events::WORKUNIT,
        &json!({
            "event_id": "ev-expired-dep",
            "event_type": "escalation.admitted",
            "task_id": "t-auto",
            "ts": "2026-12-08T00:00:00Z",
            "actor": "agent-a",
            "payload": {
                "question": "Expired approval request from last month",
                "required_authority": "security_reviewer",
                "expires_at": "1Z"
            }
        }),
    )
    .unwrap();
    events::append_on_conn(
        &conn,
        events::WORKUNIT,
        &json!({
            "event_id": "ev-active-dep",
            "event_type": "escalation.admitted",
            "task_id": "t-auto",
            "ts": "2026-12-08T00:00:05Z",
            "actor": "agent-a",
            "payload": {
                "question": "Confirm whether EU customer billing events must remain in eu-central-1.",
                "why_agent_cannot_settle": "Regional data-residency commitment is a legal/business policy choice.",
                "required_authority": "security_reviewer",
                "scope": "billing_data_residency",
                "subject_revision": "rev-42",
                "expires_at": "9999999999Z",
                "options": [
                    {"option": "Keep EU-only", "consequence": "Requires regional bucket configuration"},
                    {"option": "Allow global failover", "consequence": "Requires DPA update before launch"}
                ]
            }
        }),
    )
    .unwrap();
    events::append_on_conn(
        &conn,
        events::WORKUNIT,
        &json!({
            "event_id": "ev-cli-noise",
            "event_type": "escalation.admitted",
            "task_id": "t-auto",
            "ts": "2026-12-08T00:00:06Z",
            "actor": "agent-a",
            "payload": {
                "question": "Please run decapod validate --refresh-specs with DECAPOD_REPO_TRANSITION_APPROVAL",
                "required_authority": "repository_maintainer"
            }
        }),
    )
    .unwrap();

    let proj = obs::project_supervisory_reentry(
        root,
        &obs::SupervisoryReentryQuery {
            since_seq: Some(0),
            ..Default::default()
        },
    )
    .unwrap();

    assert!(proj.no_human_cli_instructions);
    assert_eq!(proj.actionable_human_dependencies.len(), 3);
    assert!(proj.non_human_work_summary.suppressed_routine_admin_count >= 4);
    assert_eq!(proj.non_human_work_summary.deduplicated_count, 1);
    assert_eq!(proj.non_human_work_summary.autonomous_in_progress_count, 1);
    assert_eq!(
        proj.non_human_work_summary.blocked_on_admitted_work_count,
        1
    );

    for dep in &proj.actionable_human_dependencies {
        assert!(!obs::is_routine_kernel_admin_or_cli_noise(
            &dep.decision_question
        ));
        assert!(!obs::is_routine_kernel_admin_or_cli_noise(
            &dep.why_agent_cannot_settle
        ));
        assert!(!dep.subject_id.is_empty());
        assert!(!dep.subject_revision.is_empty());
        assert!(!dep.scope.is_empty());
        assert!(!dep.required_authority.is_empty());
        assert!(!dep.permitted_continuation.is_empty());
    }

    let eu_dep = proj
        .actionable_human_dependencies
        .iter()
        .find(|d| d.scope == "billing_data_residency")
        .expect("EU data residency dependency present");
    assert!(eu_dep.admissible_dependency);
    assert_eq!(eu_dep.options_and_consequences.len(), 2);
    assert_eq!(eu_dep.required_authority, "security_reviewer");
}

/// 5. Unknown vs causal vs structural distinction: NEVER fabricate causal links
///    from matching names, identical timestamps, or coincidental IDs (#2053, #2277).
#[test]
fn matching_names_and_timestamps_never_fabricate_causal_links() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let same_ts = "2026-12-08T12:00:00Z";
    conn.execute(
        "INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)
         VALUES('billing_default', 'intent:billing', 'high', '[]', 'open', ?1, ?1)",
        decapod::params![same_ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO nodes(id, node_type, status, priority, confidence, title, body, scope, tags, created_at, updated_at, dir_path, actor)
         VALUES('dec-billing_default', 'decision', 'active', 'notable', 'agent_inferred',
                'billing_default timeout tuned', 'Same name and exact timestamp as obligation but NO recorded edge',
                'public_interface', 'material', ?1, ?1, '', 'agent-x')",
        decapod::params![same_ts],
    )
    .unwrap();

    let proj =
        obs::project_supervisory_reentry(root, &obs::SupervisoryReentryQuery::default()).unwrap();
    assert!(proj.no_fabricated_causal_links);

    let dec = proj
        .material_decisions
        .iter()
        .find(|d| d.decision_id == "dec-billing_default")
        .expect("decision present");
    assert!(
        dec.affected_obligations.is_empty(),
        "must NEVER infer obligation link from matching name or timestamp"
    );
    assert!(
        dec.known_unknowns
            .contains(&"no_explicit_obligation_link_recorded".to_string())
    );
    assert_eq!(dec.relation_basis, obs::RelationBasis::AgentDeclared);
}

/// 6. Strictly read-only execution via RPC dispatcher (`observe.supervisory`) and
///    bounded deterministic pagination without mutating decapod.db or governance.json.
#[test]
fn observe_supervisory_rpc_dispatch_is_strictly_read_only_and_paginated() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let data = init_git_repo_with_db(root);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "intents": {
                "intent:page": {
                    "id": "intent:page",
                    "raw_intent": "Verify bounded pagination.",
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Pagination check",
                    "intent": "Verify bounded pagination.",
                    "state": "APPROVED",
                    "human_questions": [
                        "Approve retention window A?",
                        "Approve retention window B?",
                        "Approve retention window C?"
                    ],
                    "unresolved_contradictions": []
                }
            }
        }),
    );
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "pagination fixture"]);

    let db_path = data.join(schemas::LOCAL_DB_NAME);
    let gov_path = root.join(".decapod/governance.json");
    let db_before = sha256_file(&db_path);
    let gov_before = sha256_file(&gov_path);

    let (val, snap_id) = obs::dispatch_observe_rpc_op(
        root,
        "observe.supervisory",
        &json!({ "offset": 0, "limit": 2 }),
    )
    .expect("dispatch observe.supervisory");
    assert!(!snap_id.is_empty());
    assert_eq!(val["schema_version"], obs::OBSERVE_SCHEMA_VERSION);
    assert_eq!(
        val["projection_schema_version"],
        obs::SUPERVISORY_SCHEMA_VERSION
    );
    assert_eq!(val["read_only"], true);
    assert_eq!(val["authoritative"], false);
    assert_eq!(val["baseline"]["is_observation_baseline_only"], true);
    assert_eq!(
        val["actionable_human_dependencies"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(val["actionable_human_dependencies_pagination"]["total"], 3);
    assert_eq!(
        val["actionable_human_dependencies_pagination"]["has_more"],
        true
    );

    let (page2, _) = obs::dispatch_observe_rpc_op(
        root,
        "observe.supervisory",
        &json!({ "offset": 2, "limit": 2 }),
    )
    .expect("dispatch page 2");
    assert_eq!(
        page2["actionable_human_dependencies"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        page2["actionable_human_dependencies_pagination"]["has_more"],
        false
    );

    assert_eq!(sha256_file(&db_path), db_before);
    assert_eq!(sha256_file(&gov_path), gov_before);
}

/// 7. Unchanged HEAD with missing or drifted trajectory dependent-proof bindings MUST
///    withhold current credit in `observe.supervisory` and return the smallest actionable
///    discrepancy + canonical source_ref (#2492, #2494).
#[test]
fn unchanged_head_missing_trajectory_dependency_binding_surfaces_in_supervisory_and_discrepancy() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let _data = init_git_repo_with_db(root);
    fs::write(root.join("README.md"), "supervisory 2492 fixture\n").unwrap();
    git(root, &["add", "README.md"]);
    git(root, &["commit", "-m", "initial commit"]);
    let head = git(root, &["rev-parse", "HEAD"]);

    write_governance(
        root,
        json!({
            "schema_version": "1.1.0",
            "intents": {
                "intent:2492-sup": {
                    "id": "intent:2492-sup",
                    "raw_intent": "Ensure unchanged HEAD withholds credit when dependency bindings lack coverage.",
                    "constraints": []
                }
            },
            "sections": {
                "plan": {
                    "schema_version": "1.1.0",
                    "title": "Dependent proof supervisory check",
                    "intent": "Verify dependent proof invalidation surfaces in supervisory projection.",
                    "state": "APPROVED",
                    "human_questions": [],
                    "unresolved_contradictions": []
                },
                "trajectory": {
                    "schema_version": "1.1.0",
                    "run_id": "run-2492-sup",
                    "intent_id": "intent:2492-sup",
                    "task_id": "feat_01sup2492",
                    "original_intent": "Verify dependent proof invalidation",
                    "derived_intent": "Verify dependent proof invalidation",
                    "active_boundaries": [],
                    "repo_scope": [],
                    "inspected_files": [],
                    "modified_files": [],
                    "declared_commands": [],
                    "tool_calls": [],
                    "loops": [],
                    "checks": [],
                    "evidence": [],
                    "shortcut_risk_signals": [],
                    "unresolved_assumptions": [],
                    "proof_status": "passed",
                    "verdicts": {
                        "intent_alignment": "supported",
                        "boundary_discipline": "supported",
                        "shortcut_risk": "supported",
                        "completion_proof": "supported"
                    },
                    "artifact_hash": "",
                    "custody": {
                        "schema_version": "1.0.0",
                        "agent_id": "agent-sup",
                        "task_id": "feat_01sup2492",
                        "workspace_id": "wt-sup",
                        "lease_generation": 1,
                        "repo_id": "repo-sup",
                        "captured_at": "2026-12-17T00:00:00Z"
                    },
                    "dependent_proofs": [
                        {
                            "proof_id": "proof-eligibility-d1",
                            "obligation_id": "ob-eligibility",
                            "task_id": "feat_01sup2492",
                            "candidate_revision": head,
                            "passed": true,
                            "evidence_ref": "receipt://head/eligibility-d1",
                            "dependency_bindings": [
                                {
                                    "dependency_id": "decision:eligibility.paid_active_window@billing.eligibility",
                                    "bound_revision": "D1",
                                    "bound_digest": "sha256:d1-digest"
                                }
                            ],
                            "historical_preserved": true
                        }
                    ]
                }
            }
        }),
    );

    let proj =
        obs::project_supervisory_reentry(root, &obs::SupervisoryReentryQuery::default()).unwrap();
    let dep_delta = proj
        .assumption_proof_delta
        .proof_changes
        .iter()
        .find(|p| p.subject_kind == "dependent_proof" && p.subject_id == "proof-eligibility-d1")
        .expect("dependent_proof delta must be emitted at unchanged HEAD when coverage is missing");
    assert!(dep_delta.invalidated_or_stale);
    assert_eq!(
        dep_delta.current_applicability,
        obs::ProofApplicability::Unknown
    );
    assert!(proj.non_human_work_summary.stale_or_failed_evidence_count >= 1);

    let disc = obs::supervisory::smallest_actionable_discrepancy(&proj)
        .expect("smallest actionable discrepancy must be returned");
    assert_eq!(disc.code, "proof_discrepancy:dependent_proof");
    assert_eq!(disc.source_ref, "receipt://head/eligibility-d1");
    assert_eq!(
        proj.smallest_actionable_discrepancy.as_ref(),
        Some(&disc),
        "SupervisoryReentryProjection must populate smallest_actionable_discrepancy directly"
    );

    // Real-binary CLI check: `decapod observe supervisory --format json` exposes
    // smallest_actionable_discrepancy plus its canonical source_ref locator.
    let cli_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "observe",
            "supervisory",
            "--dir",
            root.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod observe supervisory");
    assert!(
        cli_out.status.success(),
        "decapod observe supervisory failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: serde_json::Value =
        serde_json::from_slice(&cli_out.stdout).expect("parse supervisory JSON");
    assert_eq!(
        cli_json["smallest_actionable_discrepancy"]["code"],
        json!("proof_discrepancy:dependent_proof")
    );
    assert_eq!(
        cli_json["smallest_actionable_discrepancy"]["source_ref"],
        json!("receipt://head/eligibility-d1")
    );
}

#[test]
fn supervisory_surfaces_failed_trajectory_check_when_baseline_equals_head_2530() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let _data = init_git_repo_with_db(root);
    fs::write(root.join("README.md"), "seed\n").unwrap();
    git(root, &["add", "README.md"]);
    git(root, &["commit", "-m", "seed repo"]);

    let run_id = "run-2530-failed-check";
    let task_id = "bugs_01m9supervisory2530";
    let head = git(root, &["rev-parse", "HEAD"]);

    // Seed clean governance.json with a trajectory and commit so baseline-ref == HEAD has zero commit drift.
    let seed_gov = json!({
        "schema_version": "1.0.0",
        "change": {
            "id": "change_2530",
            "base_commit": head,
            "target_base": "origin/master"
        },
        "sections": {
            "trajectory": {
                "schema_version": "1.1.0",
                "run_id": run_id,
                "task_id": task_id,
                "original_intent": "Verify failed trajectory checks surface when baseline equals HEAD",
                "derived_intent": "Surface unresolved failed check in smallest_actionable_discrepancy",
                "active_boundaries": ["isolated workspace"],
                "repo_scope": ["src/"],
                "inspected_files": ["src/app.txt"],
                "modified_files": [],
                "declared_commands": [],
                "tool_calls": [],
                "checks": [
                    { "name": "workspace_lint_gate", "status": "failed" }
                ],
                "evidence": [],
                "shortcut_risk_signals": [],
                "unresolved_assumptions": [],
                "proof_status": "failed",
                "verdicts": {
                    "intent_alignment": "supported",
                    "boundary_discipline": "supported",
                    "shortcut_risk": "supported",
                    "completion_proof": "unsupported"
                },
                "artifact_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
            }
        }
    });
    write_governance(root, seed_gov.clone());
    git(root, &["add", ".decapod/governance.json"]);
    git(root, &["commit", "-m", "record failed trajectory check"]);
    let current_head = git(root, &["rev-parse", "HEAD"]);

    // 1. Query with --baseline-ref <HEAD> and matching --task-id: must surface the failed check.
    let cli_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "observe",
            "supervisory",
            "--dir",
            root.to_str().unwrap(),
            "--baseline-ref",
            &current_head,
            "--task-id",
            task_id,
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod observe supervisory");
    assert!(
        cli_out.status.success(),
        "decapod observe supervisory failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: serde_json::Value =
        serde_json::from_slice(&cli_out.stdout).expect("parse supervisory JSON");
    assert!(
        !cli_json["smallest_actionable_discrepancy"].is_null(),
        "expected smallest_actionable_discrepancy to surface failed trajectory check when baseline-ref == HEAD: {cli_json}"
    );
    assert_eq!(
        cli_json["smallest_actionable_discrepancy"]["code"],
        json!("proof_discrepancy:trajectory_check")
    );
    assert_eq!(
        cli_json["smallest_actionable_discrepancy"]["source_ref"],
        json!(".decapod/governance.json#/sections/trajectory/checks/workspace_lint_gate")
    );
    let summary = cli_json["smallest_actionable_discrepancy"]["summary"]
        .as_str()
        .unwrap_or("");
    assert!(
        summary.contains("workspace_lint_gate") && summary.contains("trajectory_check_failed"),
        "expected summary to name failing check, got: {summary}"
    );

    // 2. Query with an unrelated --task-id: must not attribute this task's failed check to another task.
    let other_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "observe",
            "supervisory",
            "--dir",
            root.to_str().unwrap(),
            "--baseline-ref",
            &current_head,
            "--task-id",
            "bugs_01m9differenttask999",
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod observe supervisory for different task");
    assert!(other_out.status.success());
    let other_json: serde_json::Value =
        serde_json::from_slice(&other_out.stdout).expect("parse supervisory JSON");
    assert!(
        other_json["smallest_actionable_discrepancy"].is_null(),
        "unrelated task-id should not inherit another task's failed trajectory check: {other_json}"
    );

    // 3. Once the check is resolved to passed with no remaining blockers/discrepancies,
    //    smallest_actionable_discrepancy returns null.
    let mut resolved_gov = seed_gov;
    resolved_gov["sections"]["trajectory"]["checks"] = json!([
        { "name": "workspace_lint_gate", "status": "passed" }
    ]);
    resolved_gov["sections"]["trajectory"]["proof_status"] = json!("passed");
    resolved_gov["sections"]["trajectory"]["verdicts"]["completion_proof"] = json!("supported");
    write_governance(root, resolved_gov);
    git(root, &["add", ".decapod/governance.json"]);
    git(
        root,
        &["commit", "-m", "resolve trajectory check to passed"],
    );
    let resolved_head = git(root, &["rev-parse", "HEAD"]);

    let clean_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args([
            "observe",
            "supervisory",
            "--dir",
            root.to_str().unwrap(),
            "--baseline-ref",
            &resolved_head,
            "--task-id",
            task_id,
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod observe supervisory after resolution");
    assert!(clean_out.status.success());
    let clean_json: serde_json::Value =
        serde_json::from_slice(&clean_out.stdout).expect("parse resolved supervisory JSON");
    assert!(
        clean_json["smallest_actionable_discrepancy"].is_null(),
        "expected null smallest_actionable_discrepancy once all checks pass: {clean_json}"
    );
}
