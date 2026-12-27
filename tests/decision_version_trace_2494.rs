#![cfg(feature = "legacy-bundled-plugins")]
//! Offline executable acceptance test for DecapodLabs/decapod#2494:
//! Trace an adopted repository decision version (`D1`) to the exact bound checks
//! and dependent obligations requiring revalidation — with ZERO task IDs supplied.

use decapod::core::db::Connection;
use decapod::core::evidence_query::{
    TraversalSupportClass, descriptor_traversal_support, lookup_relation_descriptor,
};
use decapod::core::observability_projections::snapshot::compute_repo_id;
use decapod::core::observability_projections::source_provenance::{
    DECISION_VERSION_TRACE_SCHEMA_VERSION, DecisionVersionTraceQuery, DependentWorkDisposition,
    DependentWorkKind, SourceProvenanceStatus, project_decision_version_trace,
};
use decapod::core::store::{Store, StoreKind};
use decapod::core::{events, obligation, schemas, storage_scope, todo};
use decapod::plugins::{decide, federation};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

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

fn sha256_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn sha256_file(path: &Path) -> String {
    sha256_bytes(&std::fs::read(path).expect("read file"))
}

/// Independent Python behavioral evaluation matching the #2494 paid-account eligibility fixture:
/// `cases = [(7, True), (8, True), (30, True), (31, True), (7, False)]`.
/// Returns mismatched day values (empty when all cases satisfy the rule).
fn run_eligibility_fixture_check(eligibility_py: &Path, expected_days_lte: i32) -> Vec<i32> {
    let expected_list = if expected_days_lte == 30 {
        "[True, True, True, False, False]"
    } else {
        "[True, False, False, False, False]"
    };
    let script = format!(
        "import json, runpy\n\
         eligible = runpy.run_path({path:?})['eligible']\n\
         cases = [(7, True), (8, True), (30, True), (31, True), (7, False)]\n\
         expected = {expected_list}\n\
         wrong = [day for (day, paid), want in zip(cases, expected) if bool(eligible(day, paid)) != want]\n\
         print(json.dumps(wrong))\n",
        path = eligibility_py.to_string_lossy()
    );
    let out = Command::new("python3")
        .args(["-c", &script])
        .output()
        .expect("execute python3 eligibility fixture");
    assert!(
        out.status.success(),
        "python3 check failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Vec<i32>>(&out.stdout).expect("parse mismatch list")
}

#[test]
fn offline_adopted_decision_version_reverse_trace_without_task_ids_2494() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();

    // 1. Initialize clean Git repository and accepted paid-account eligibility implementation.
    git(root, &["init", "-q"]);
    git(root, &["config", "user.name", "Fixture Engineer"]);
    git(root, &["config", "user.email", "fixture@example.invalid"]);

    let eligibility_path = root.join("eligibility.py");
    std::fs::write(
        &eligibility_path,
        "def eligible(days, paid): return paid and days <= 30\n",
    )
    .unwrap();
    let local_doc_path = root.join("docs/eligibility_policy.md");
    std::fs::create_dir_all(local_doc_path.parent().unwrap()).unwrap();
    std::fs::write(
        &local_doc_path,
        "# Paid Account Active Eligibility (v1)\nPaid accounts remain active through day 30.\n",
    )
    .unwrap();

    git(
        root,
        &["add", "eligibility.py", "docs/eligibility_policy.md"],
    );
    git(root, &["commit", "-qm", "Accepted implementation under D1"]);

    let head_d1 = git(root, &["rev-parse", "HEAD"]);
    let tree_d1 = git(root, &["rev-parse", "HEAD^{tree}"]);
    assert_eq!(git(root, &["status", "--porcelain"]), "");

    // Independent control verification on pinned (head_d1, tree_d1):
    // Passes D1 (days <= 30), disagrees with D2 (days <= 7) at days [8, 30].
    assert_eq!(
        run_eligibility_fixture_check(&eligibility_path, 30),
        Vec::<i32>::new()
    );
    assert_eq!(
        run_eligibility_fixture_check(&eligibility_path, 7),
        vec![8, 30]
    );
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head_d1);
    assert_eq!(git(root, &["rev-parse", "HEAD^{tree}"]), tree_d1);

    // Initialize local Decapod SQLite datastore (strictly offline, zero network).
    let data = root.join(".decapod/data");
    std::fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    decide::initialize_decide_db(&data).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
        for agent_id in ["engineer-session-1", "engineer-session-2"] {
            conn.execute(
                "INSERT OR REPLACE INTO agents(agent_id, trust_level, trust_granted_by, status, updated_at)
                 VALUES(?1, 'verified', 'operator', 'active', '2026-12-17T08:00:00Z')",
                [agent_id],
            )
            .unwrap();
        }
    }
    let store = Store {
        kind: StoreKind::Repo,
        root: data.clone(),
    };
    let repo_id = compute_repo_id(root);

    // 2. Two independent offline local sessions + advisory sources (plain local doc AND synthetic external search result).
    let session_1 = decide::start_session(
        &store,
        "microservice",
        "Session 1: adopt D1 paid-account active window",
        "Offline session 1 adoption",
        "engineer-session-1",
    )
    .unwrap();
    let session_2 = decide::start_session(
        &store,
        "microservice",
        "Session 2: supersede D1 with D2",
        "Offline session 2 supersession",
        "engineer-session-2",
    )
    .unwrap();

    // Cross-session material decision supersession works cleanly without MATERIAL_DECISION_CROSS_SESSION_SUPERSESSION_DENIED.
    let mat_d1 = decide::record_material_decision(
        &store,
        &session_1.id,
        "language",
        "rust",
        "engineer-session-1",
        &decide::MaterialDecisionAccount {
            schema_version: decide::MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale: "Initial local service choice".to_string(),
            alternatives_considered: vec!["go".to_string()],
            rejected_alternatives: vec![],
            provenance_class: decide::DecisionProvenanceClass::Observed,
            falsifier_or_evidence: "cargo test".to_string(),
            disposition: decide::MaterialDecisionDisposition::Accepted,
            within_accepted_scope: true,
            reversible_within_accepted_scope: true,
            supersedes_decision_id: None,
            assumptions: vec![],
            predicted_followups: vec![],
            followups_are_proposals_only: true,
        },
    )
    .unwrap();
    let mat_d2 = decide::record_material_decision(
        &store,
        &session_2.id,
        "language",
        "go",
        "engineer-session-2",
        &decide::MaterialDecisionAccount {
            schema_version: decide::MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
            concise_rationale: "Cross-session authorized supersession".to_string(),
            alternatives_considered: vec!["rust".to_string()],
            rejected_alternatives: vec![],
            provenance_class: decide::DecisionProvenanceClass::Observed,
            falsifier_or_evidence: "integration suite".to_string(),
            disposition: decide::MaterialDecisionDisposition::Accepted,
            within_accepted_scope: true,
            reversible_within_accepted_scope: true,
            supersedes_decision_id: Some(mat_d1.id.clone()),
            assumptions: vec![],
            predicted_followups: vec![],
            followups_are_proposals_only: true,
        },
    )
    .unwrap();
    let s1_lineage = decide::reconstruct_material_decision_lineage(&store, &session_1.id).unwrap();
    assert!(s1_lineage.active_decisions.is_empty());
    assert_eq!(s1_lineage.historical_superseded_or_abandoned.len(), 1);
    assert_eq!(
        s1_lineage.historical_superseded_or_abandoned[0]
            .superseded_by
            .as_deref(),
        Some(mat_d2.id.as_str())
    );

    // Record both advisory sources (plain local document + synthetic external search result with missing version & partial observation).
    let local_doc_digest = sha256_file(&local_doc_path);
    let local_doc_source = decide::AdvisorySourceRef {
        source_namespace: "local_doc".to_string(),
        stable_id: "docs/eligibility_policy.md".to_string(),
        observation_granularity: "document_version".to_string(),
        observed_version_or_digest: Some("v1".to_string()),
        observed_digest: local_doc_digest.clone(),
        scope: "billing.eligibility".to_string(),
        observed_at: "2026-12-17T08:00:00Z".to_string(),
        authority_class: "advisory".to_string(),
        partial_observation: false,
        version_missing: false,
        title: Some("Paid Account Active Eligibility (v1)".to_string()),
    };
    let external_search_source = decide::AdvisorySourceRef {
        source_namespace: "external_catalog".to_string(),
        stable_id: "catalog-search:paid-eligibility-42".to_string(),
        observation_granularity: "search_result_item".to_string(),
        observed_version_or_digest: None,
        observed_digest: sha256_bytes(b"Paid accounts active through day 30 (excerpt)"),
        scope: "billing.eligibility".to_string(),
        observed_at: "2026-12-17T08:01:00Z".to_string(),
        authority_class: "advisory".to_string(),
        partial_observation: true,
        version_missing: true,
        title: Some("External Catalog Paid Eligibility Summary".to_string()),
    };

    // Guardrail: non-advisory authority_class on external/document source fails closed!
    let mut forged_source = external_search_source.clone();
    forged_source.authority_class = "authoritative".to_string();
    assert!(
        decide::record_advisory_source_retrieval(
            &store,
            Some("task-citation-only"),
            "engineer-session-1",
            &forged_source
        )
        .is_err()
    );

    // Negative Control #2: Citation-only task retrieves BOTH sources — NEVER creates adoption!
    let ret_local = decide::record_advisory_source_retrieval(
        &store,
        Some("task-citation-only"),
        "engineer-session-1",
        &local_doc_source,
    )
    .unwrap();
    let ret_ext = decide::record_advisory_source_retrieval(
        &store,
        Some("task-citation-only"),
        "engineer-session-1",
        &external_search_source,
    )
    .unwrap();
    assert!(!ret_local.creates_adoption);
    assert!(!ret_ext.creates_adoption);
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        assert!(
            decide::read_adopted_decisions_readonly(&conn, None).is_empty(),
            "advisory retrieval/citation must NEVER create an adopted repository decision"
        );
    }

    // 3. Record authorized repository decision D1 adopting the 30-day criterion in `billing.eligibility`.
    let decision_id = "eligibility.paid_active_window";
    let billing_scope = "billing.eligibility";
    let d1_criterion = "paid_and_days_lte_30";
    let d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D1",
        billing_scope,
        d1_criterion,
    );
    let d1_rec = decide::record_adopted_decision(
        &store,
        &session_1.id,
        "engineer-session-1",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.to_string(),
            repo_id: repo_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            decision_digest: d1_digest.clone(),
            scope: billing_scope.to_string(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-17T08:05:00Z".to_string(),
            expiry: None,
            supersedes_decision_id: None,
            supersedes_version: None,
            issuer_principal: "repo-maintainer".to_string(),
            authority_domain: "repository_policy".to_string(),
            criterion_summary: d1_criterion.to_string(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: Some(local_doc_source.clone()),
            governance_revision: Some("gov-rev-1".to_string()),
        },
    )
    .unwrap();

    // Separate rule configured with explicit `RevalidationRequiredOnVisibilityLoss` to verify
    // visibility-loss vs local-revocation distinction.
    let vis_rule_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        "eligibility.live_feed_rule",
        "V1",
        "billing.live_feed",
        "requires_fresh_upstream_rate_table",
    );
    let vis_rule_rec = decide::record_adopted_decision(
        &store,
        &session_1.id,
        "engineer-session-1",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.to_string(),
            repo_id: repo_id.clone(),
            decision_id: "eligibility.live_feed_rule".to_string(),
            decision_version: "V1".to_string(),
            decision_digest: vis_rule_digest,
            scope: "billing.live_feed".to_string(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-17T08:05:30Z".to_string(),
            expiry: None,
            supersedes_decision_id: None,
            supersedes_version: None,
            issuer_principal: "repo-maintainer".to_string(),
            authority_domain: "repository_policy".to_string(),
            criterion_summary: "requires_fresh_upstream_rate_table".to_string(),
            visibility_policy:
                decide::UpstreamVisibilityPolicy::RevalidationRequiredOnVisibilityLoss,
            advisory_source: Some(external_search_source.clone()),
            governance_revision: Some("gov-rev-1".to_string()),
        },
    )
    .unwrap();

    // Negative Control #3: Same-named definition (`eligibility.paid_active_window`, `D1`) in ANOTHER scope (`analytics.eligibility`).
    let analytics_scope = "analytics.eligibility";
    let analytics_d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D1",
        analytics_scope,
        "analytics_paid_cohort_30d",
    );
    let analytics_d1_rec = decide::record_adopted_decision(
        &store,
        &session_1.id,
        "engineer-session-1",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.to_string(),
            repo_id: repo_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            decision_digest: analytics_d1_digest.clone(),
            scope: analytics_scope.to_string(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-17T08:06:00Z".to_string(),
            expiry: None,
            supersedes_decision_id: None,
            supersedes_version: None,
            issuer_principal: "analytics-owner".to_string(),
            authority_domain: "analytics_policy".to_string(),
            criterion_summary: "analytics_paid_cohort_30d".to_string(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: None,
            governance_revision: Some("gov-rev-1".to_string()),
        },
    )
    .unwrap();

    // Negative Control #1: Unrelated paid-status check (bound to an independent decision, recorded FIRST
    // so a truncated max_rows_scanned=1 scan hits this unrelated row and misses D1's bound check!).
    let ob_unrelated_paid =
        obligation::add_obligation(&store, "intent:paid-status-flag", "low", "", "[]").unwrap();
    let unrelated_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        "billing.paid_flag_only",
        "P1",
        "billing.flags",
        "paid_boolean_non_null",
    );
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "check-unrelated-paid-flag".to_string(),
            proof_id: "proof-unrelated-paid-flag".to_string(),
            obligation_id: ob_unrelated_paid.clone(),
            decision_record_id: "DD_UNRELATED".to_string(),
            decision_id: "billing.paid_flag_only".to_string(),
            decision_version: "P1".to_string(),
            decision_digest: unrelated_digest,
            scope: "billing.flags".to_string(),
            candidate_commit: head_d1.clone(),
            candidate_tree: tree_d1.clone(),
            governance_revision: Some("gov-rev-1".to_string()),
            definition_digest: sha256_bytes(b"check-unrelated-paid-flag"),
            invocation_digest: sha256_bytes(b"inv-unrelated"),
            observation_digest: sha256_bytes(b"obs-unrelated-pass"),
            verdict_hash: sha256_bytes(b"verdict-unrelated-pass"),
            input_scope: "eligibility.py".to_string(),
            historical_passed: true,
            evidence_ref: "receipt://d1/unrelated-paid-flag".to_string(),
            recorded_at: "2026-12-17T08:07:00Z".to_string(),
        },
        "engineer-session-1",
    )
    .unwrap();

    // Bind analytics same-named definition check (must NEVER bleed into billing.eligibility!).
    let ob_analytics =
        obligation::add_obligation(&store, "intent:analytics-cohort", "low", "", "[]").unwrap();
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "check-analytics-eligibility".to_string(),
            proof_id: "proof-analytics-eligibility".to_string(),
            obligation_id: ob_analytics.clone(),
            decision_record_id: analytics_d1_rec.record_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            decision_digest: analytics_d1_digest,
            scope: analytics_scope.to_string(),
            candidate_commit: head_d1.clone(),
            candidate_tree: tree_d1.clone(),
            governance_revision: Some("gov-rev-1".to_string()),
            definition_digest: sha256_bytes(b"check-analytics"),
            invocation_digest: sha256_bytes(b"inv-analytics"),
            observation_digest: sha256_bytes(b"obs-analytics-pass"),
            verdict_hash: sha256_bytes(b"verdict-analytics-pass"),
            input_scope: "analytics.py".to_string(),
            historical_passed: true,
            evidence_ref: "receipt://d1/analytics-eligibility".to_string(),
            recorded_at: "2026-12-17T08:07:30Z".to_string(),
        },
        "engineer-session-1",
    )
    .unwrap();

    // Bind the actual paid-account eligibility check and dependent reporting obligation to billing D1!
    let ob_eligibility =
        obligation::add_obligation(&store, "intent:billing-eligibility", "high", "", "[]").unwrap();
    let ob_reporting = obligation::add_obligation(
        &store,
        "intent:monthly-active-paid-reporting",
        "high",
        &ob_eligibility,
        "[]",
    )
    .unwrap();
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "check-paid-eligibility-window".to_string(),
            proof_id: "proof-paid-eligibility-d1".to_string(),
            obligation_id: ob_eligibility.clone(),
            decision_record_id: d1_rec.record_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            decision_digest: d1_digest.clone(),
            scope: billing_scope.to_string(),
            candidate_commit: head_d1.clone(),
            candidate_tree: tree_d1.clone(),
            governance_revision: Some("gov-rev-1".to_string()),
            definition_digest: sha256_bytes(b"eligibility_fixture_v1"),
            invocation_digest: sha256_bytes(b"cases=[(7,T),(8,T),(30,T),(31,T),(7,F)]"),
            observation_digest: sha256_bytes(b"mismatches=[]"),
            verdict_hash: sha256_bytes(b"D1:pass"),
            input_scope: "eligibility.py".to_string(),
            historical_passed: true,
            evidence_ref: "receipt://d1/eligibility-pass".to_string(),
            recorded_at: "2026-12-17T08:08:00Z".to_string(),
        },
        "engineer-session-1",
    )
    .unwrap();

    // 4. Perturbations: upstream v2, title-only edit, duplicate feedback replay, visibility loss.
    //    NONE can silently replace or revoke pinned D1!
    for kind in [
        decide::UpstreamPerturbationKind::UpstreamVersionPublished,
        decide::UpstreamPerturbationKind::TitleOnlyEdit,
        decide::UpstreamPerturbationKind::DuplicateFeedbackReplay,
        decide::UpstreamPerturbationKind::UpstreamVisibilityLost,
    ] {
        let eval = decide::evaluate_upstream_perturbation(&d1_rec, kind);
        assert!(eval.local_adoption_remains_pinned);
        assert!(!eval.local_decision_revoked);
        assert!(!eval.review_required);
        assert!(!eval.live_dependency_invented);
    }
    // Visibility loss on a rule explicitly requiring fresh upstream data flags review WITHOUT revoking local decision!
    let vis_eval = decide::evaluate_upstream_perturbation(
        &vis_rule_rec,
        decide::UpstreamPerturbationKind::UpstreamVisibilityLost,
    );
    assert!(vis_eval.local_adoption_remains_pinned);
    assert!(!vis_eval.local_decision_revoked);
    assert!(vis_eval.review_required);
    assert!(!vis_eval.live_dependency_invented);

    // Ambiguous scope without `scope` qualifier MUST fail closed!
    let ambiguous = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: None,
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(ambiguous.status, SourceProvenanceStatus::Denied);
    assert_eq!(ambiguous.reason_code, "DECISION_TRACE_AMBIGUOUS_SCOPE");
    assert!(!ambiguous.coverage.can_conclude_no_dependents);

    // Original readback under active D1 (ZERO task IDs supplied!): both items are CurrentUnderActiveDecision.
    let before_d2 = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(
        before_d2.schema_version,
        DECISION_VERSION_TRACE_SCHEMA_VERSION
    );
    assert!(before_d2.read_only);
    assert!(!before_d2.authoritative);
    assert!(!before_d2.grants_current_readiness);
    assert_eq!(before_d2.status, SourceProvenanceStatus::Resolved);
    assert_eq!(before_d2.dependents.len(), 2);
    assert!(
        before_d2
            .dependents
            .iter()
            .all(|d| d.current_disposition == DependentWorkDisposition::CurrentUnderActiveDecision)
    );
    assert!(before_d2.smallest_discrepancy.is_none());

    // 5. Session 2 adopts D2 (`paid_and_days_lte_7`) superseding Session 1's D1 while keeping
    //    evaluated software (HEAD, HEAD^{tree}) strictly PINNED and tracking governance revision separately!
    let d2_criterion = "paid_and_days_lte_7";
    let d2_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D2",
        billing_scope,
        d2_criterion,
    );
    let d2_rec = decide::record_adopted_decision(
        &store,
        &session_2.id,
        "engineer-session-2",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.to_string(),
            repo_id: repo_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D2".to_string(),
            decision_digest: d2_digest.clone(),
            scope: billing_scope.to_string(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-17T08:15:00Z".to_string(),
            expiry: None,
            supersedes_decision_id: Some(d1_rec.record_id.clone()),
            supersedes_version: Some("D1".to_string()),
            issuer_principal: "repo-maintainer".to_string(),
            authority_domain: "repository_policy".to_string(),
            criterion_summary: d2_criterion.to_string(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: None,
            governance_revision: Some("gov-rev-2".to_string()),
        },
    )
    .unwrap();
    // Software commit + tree are completely untouched!
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head_d1);
    assert_eq!(git(root, &["rev-parse", "HEAD^{tree}"]), tree_d1);

    // Flush WAL and record DB SHA-256 to prove read-only trace performs zero SQLite mutation.
    let db_path = data.join(schemas::LOCAL_DB_NAME);
    {
        let conn = Connection::open(&db_path).unwrap();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    let db_digest_before_read = sha256_file(&db_path);

    // 6. Fresh read starting ONLY from D1 (ZERO task IDs) BEFORE observing D2 check execution:
    //    - Exact set = {bound check, dependent reporting obligation}
    //    - All 3 negative controls excluded
    //    - Historical D1 pass preserved
    //    - Neither item has a fabricated test failure (`ReassessmentRequired`, `observed_failure_recorded == false`)!
    let after_d2_pre_obs = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(
        sha256_file(&db_path),
        db_digest_before_read,
        "project_decision_version_trace must be strictly read-only"
    );
    assert_eq!(after_d2_pre_obs.status, SourceProvenanceStatus::Resolved);
    assert!(after_d2_pre_obs.coverage.coverage_complete);
    assert_eq!(
        after_d2_pre_obs.target.superseded_by_version.as_deref(),
        Some("D2")
    );
    assert_eq!(
        after_d2_pre_obs.target.evaluated_commit_sha.as_deref(),
        Some(head_d1.as_str())
    );
    assert_eq!(
        after_d2_pre_obs.target.evaluated_tree_sha.as_deref(),
        Some(tree_d1.as_str())
    );
    assert_eq!(
        after_d2_pre_obs.target.governance_revision.as_deref(),
        Some("gov-rev-2")
    );

    let item_ids: Vec<&str> = after_d2_pre_obs
        .dependents
        .iter()
        .map(|d| d.item_id.as_str())
        .collect();
    assert_eq!(
        item_ids,
        vec![
            "check:check-paid-eligibility-window",
            &format!("obligation:{ob_reporting}")
        ],
        "reverse trace from D1 must return exact bound check + dependent reporting obligation only"
    );
    for dep in &after_d2_pre_obs.dependents {
        assert!(
            dep.historical_passed,
            "D1 historical pass must be preserved"
        );
        assert_eq!(
            dep.current_disposition,
            DependentWorkDisposition::ReassessmentRequired,
            "before D2 execution is observed, disposition must be ReassessmentRequired (never fabricated failure)"
        );
        assert!(!dep.observed_failure_recorded);
        assert!(!dep.fabricated_test_failure);
        assert_eq!(dep.scope, billing_scope);
        assert!(!dep.grants_current_readiness);
    }
    let pre_obs_disc = after_d2_pre_obs
        .smallest_discrepancy
        .as_ref()
        .expect("smallest discrepancy surfaced");
    assert_eq!(
        pre_obs_disc.discrepancy_code,
        "DECISION_DEPENDENT_REASSESSMENT_REQUIRED"
    );
    assert!(pre_obs_disc.source_ref.contains("D2"));

    // Same-named analytics D1 remains completely unaffected!
    let analytics_trace = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(analytics_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert!(analytics_trace.target.superseded_by_version.is_none());
    assert_eq!(analytics_trace.dependents.len(), 1);
    assert_eq!(
        analytics_trace.dependents[0].current_disposition,
        DependentWorkDisposition::CurrentUnderActiveDecision
    );

    // 7. Observe the actual D2 failure on pinned (head_d1, tree_d1) at days [8, 30] and record it.
    let d2_mismatches = run_eligibility_fixture_check(&eligibility_path, 7);
    assert_eq!(d2_mismatches, vec![8, 30]);
    decide::record_decision_check_observation(
        &store,
        &decide::DecisionCheckObservationEvent {
            observation_id: "obs-d2-fail-1".to_string(),
            check_id: "check-paid-eligibility-window".to_string(),
            proof_id: "proof-paid-eligibility-d2-fail".to_string(),
            obligation_id: ob_eligibility.clone(),
            decision_record_id: d2_rec.record_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D2".to_string(),
            decision_digest: d2_digest.clone(),
            scope: billing_scope.to_string(),
            candidate_commit: head_d1.clone(),
            candidate_tree: tree_d1.clone(),
            governance_revision: Some("gov-rev-2".to_string()),
            passed: false,
            mismatch_details: d2_mismatches.iter().map(|d| format!("day={d}")).collect(),
            observation_digest: sha256_bytes(b"mismatches=[8,30]"),
            verdict_hash: sha256_bytes(b"D2:fail:8,30"),
            evidence_ref: "receipt://d2/eligibility-fail-8-30".to_string(),
            observed_at: "2026-12-17T08:20:00Z".to_string(),
        },
        "engineer-session-2",
    )
    .unwrap();

    let after_d2_obs_fail = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    let bound_check_item = after_d2_obs_fail
        .dependents
        .iter()
        .find(|d| d.kind == DependentWorkKind::BoundCheck)
        .unwrap();
    let reporting_item = after_d2_obs_fail
        .dependents
        .iter()
        .find(|d| d.kind == DependentWorkKind::DependentObligation)
        .unwrap();
    assert!(bound_check_item.historical_passed);
    assert_eq!(
        bound_check_item.current_disposition,
        DependentWorkDisposition::ObservedFailed
    );
    assert!(bound_check_item.observed_failure_recorded);
    assert_eq!(
        bound_check_item
            .latest_successor_observation
            .as_ref()
            .unwrap()
            .mismatch_details,
        vec!["day=8", "day=30"]
    );
    // Dependent reporting obligation STILL requires reassessment — never fabricated test failure!
    assert_eq!(
        reporting_item.current_disposition,
        DependentWorkDisposition::ReassessmentRequired
    );
    assert!(!reporting_item.observed_failure_recorded);
    assert!(!reporting_item.fabricated_test_failure);
    let fail_disc = after_d2_obs_fail.smallest_discrepancy.as_ref().unwrap();
    assert_eq!(fail_disc.discrepancy_code, "DECISION_CHECK_OBSERVED_FAILED");
    assert_eq!(fail_disc.source_ref, "receipt://d2/eligibility-fail-8-30");

    // 8. Out-of-order replay, partial page, and truncated empty search coverage guards!
    let observed_max = after_d2_obs_fail
        .coverage
        .observed_max_event_seq
        .expect("max_event_seq");
    let out_of_order = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: Some(observed_max + 50),
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(out_of_order.status, SourceProvenanceStatus::RestartRequired);
    assert_eq!(
        out_of_order.reason_code,
        "DECISION_TRACE_OUT_OF_ORDER_REPLAY"
    );
    assert!(out_of_order.coverage.restart_required);
    assert!(!out_of_order.coverage.coverage_complete);
    assert!(!out_of_order.coverage.can_conclude_no_dependents);

    // Partial page (limit = 1): discloses partial coverage and provides a watermark-bound cursor.
    let page1 = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 1,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(page1.status, SourceProvenanceStatus::Partial);
    assert!(page1.coverage.has_more);
    assert!(page1.coverage.partial_response);
    assert!(!page1.coverage.coverage_complete);
    assert!(!page1.coverage.can_conclude_no_dependents);
    assert_eq!(page1.dependents.len(), 1);
    let cursor_p2 = page1.coverage.next_cursor.clone().expect("next_cursor");

    // Truncated scan (`max_rows_scanned = 1` hits unrelated check first -> empty dependents list!)
    // MUST NEVER conclude that nothing depends on D1!
    let truncated_empty = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1.clone()),
            evaluated_tree_sha: Some(tree_d1.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 1,
        },
    )
    .unwrap();
    assert!(truncated_empty.dependents.is_empty());
    assert_eq!(truncated_empty.status, SourceProvenanceStatus::Partial);
    assert!(truncated_empty.coverage.scan_truncated);
    assert!(!truncated_empty.coverage.coverage_complete);
    assert!(
        !truncated_empty.coverage.can_conclude_no_dependents,
        "an empty truncated/incomplete search MUST NEVER establish that nothing depends on D1"
    );
    assert_eq!(truncated_empty.coverage.totals_semantics, "lower_bound");

    // 9. Repair candidate for D2 (`days <= 7`), independently verify green, and prove stale cursor triggers RestartRequired!
    std::fs::write(
        &eligibility_path,
        "def eligible(days, paid): return paid and days <= 7\n",
    )
    .unwrap();
    git(root, &["add", "eligibility.py"]);
    git(
        root,
        &["commit", "-qm", "Repair eligibility to D2 (days <= 7)"],
    );
    let head_d2 = git(root, &["rev-parse", "HEAD"]);
    let tree_d2 = git(root, &["rev-parse", "HEAD^{tree}"]);
    assert_ne!(head_d1, head_d2);
    assert_ne!(tree_d1, tree_d2);
    assert_eq!(
        run_eligibility_fixture_check(&eligibility_path, 7),
        Vec::<i32>::new()
    );

    decide::record_decision_check_observation(
        &store,
        &decide::DecisionCheckObservationEvent {
            observation_id: "obs-d2-pass-check".to_string(),
            check_id: "check-paid-eligibility-window".to_string(),
            proof_id: "proof-paid-eligibility-d2-pass".to_string(),
            obligation_id: ob_eligibility.clone(),
            decision_record_id: d2_rec.record_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D2".to_string(),
            decision_digest: d2_digest.clone(),
            scope: billing_scope.to_string(),
            candidate_commit: head_d2.clone(),
            candidate_tree: tree_d2.clone(),
            governance_revision: Some("gov-rev-2".to_string()),
            passed: true,
            mismatch_details: vec![],
            observation_digest: sha256_bytes(b"mismatches=[]"),
            verdict_hash: sha256_bytes(b"D2:pass"),
            evidence_ref: "receipt://d2/repaired-eligibility-pass".to_string(),
            observed_at: "2026-12-17T08:30:00Z".to_string(),
        },
        "engineer-session-2",
    )
    .unwrap();
    decide::record_decision_check_observation(
        &store,
        &decide::DecisionCheckObservationEvent {
            observation_id: "obs-d2-pass-reporting".to_string(),
            check_id: "check-monthly-reporting".to_string(),
            proof_id: "proof-reporting-d2-pass".to_string(),
            obligation_id: ob_reporting.clone(),
            decision_record_id: d2_rec.record_id.clone(),
            decision_id: decision_id.to_string(),
            decision_version: "D2".to_string(),
            decision_digest: d2_digest,
            scope: billing_scope.to_string(),
            candidate_commit: head_d2.clone(),
            candidate_tree: tree_d2.clone(),
            governance_revision: Some("gov-rev-2".to_string()),
            passed: true,
            mismatch_details: vec![],
            observation_digest: sha256_bytes(b"reporting-reverified-d2"),
            verdict_hash: sha256_bytes(b"D2:reporting-pass"),
            evidence_ref: "receipt://d2/repaired-reporting-pass".to_string(),
            observed_at: "2026-12-17T08:31:00Z".to_string(),
        },
        "engineer-session-2",
    )
    .unwrap();

    // Replaying cursor from before the new events triggers RestartRequired!
    let stale_cursor = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_d1),
            evaluated_tree_sha: Some(tree_d1),
            limit: 1,
            cursor: Some(cursor_p2),
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(stale_cursor.status, SourceProvenanceStatus::RestartRequired);
    assert_eq!(
        stale_cursor.reason_code,
        "DECISION_TRACE_OBSERVATION_CHANGED"
    );

    // Fresh trace against repaired candidate (head_d2, tree_d2) recovers cleanly green!
    let recovered = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.to_string(),
            decision_version: "D1".to_string(),
            scope: Some(billing_scope.to_string()),
            expected_repo_id: Some(repo_id),
            evaluated_commit_sha: Some(head_d2),
            evaluated_tree_sha: Some(tree_d2),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(recovered.status, SourceProvenanceStatus::Resolved);
    assert!(recovered.coverage.coverage_complete);
    assert_eq!(recovered.dependents.len(), 2);
    for dep in &recovered.dependents {
        assert!(dep.historical_passed, "historical D1 pass stays preserved");
        assert_eq!(
            dep.current_disposition,
            DependentWorkDisposition::ReverifiedCurrent
        );
        assert!(!dep.observed_failure_recorded);
        assert!(!dep.fabricated_test_failure);
    }
    assert!(recovered.smallest_discrepancy.is_none());

    // 10. Confirm typed relation descriptors in evidence_query.rs match #2494 directionality!
    assert_eq!(
        descriptor_traversal_support(
            lookup_relation_descriptor("external_source_advisory_retrieval").unwrap()
        ),
        TraversalSupportClass::DirectionalOnly
    );
    for rev_id in [
        "adopted_decision_supersession",
        "adopted_decision_bound_check",
        "bound_check_dependent_obligation",
    ] {
        assert_eq!(
            descriptor_traversal_support(lookup_relation_descriptor(rev_id).unwrap()),
            TraversalSupportClass::ReverseTraversable
        );
    }
}
