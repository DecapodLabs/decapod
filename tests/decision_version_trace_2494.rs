//! Offline executable acceptance test for DecapodLabs/decapod#2494:
//! Trace an adopted repository decision version (`D1`) to the exact bound checks
//! and dependent obligations requiring revalidation — with ZERO task IDs supplied.

use decapod::core::db::Connection;
use decapod::core::decide_compat as decide;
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
use decapod::plugins::federation;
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
            governance_meta: None,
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
            governance_meta: None,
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
            governance_meta: None,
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
            governance_meta: None,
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

/// Offline executable acceptance & adversarial control suite for the #2494 / #2725 / #2737
/// 30 -> 7 -> 30 (A -> B -> A) decision reversal on the EXISTING `decisions`/`events` store
/// (zero second decision store).
#[test]
fn offline_aba_decision_reversal_30_7_30_authority_and_adversarial_controls_2494() {
    use decapod::core::observability_projections::source_provenance::project_decision_version_trace_as_of;

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("repo-primary");
    std::fs::create_dir_all(&root).unwrap();

    // 1. Clean Git repository with paid-account eligibility implementation pinned to D1 (days <= 30).
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.name", "Fixture Engineer"]);
    git(&root, &["config", "user.email", "fixture@example.invalid"]);
    let eligibility_path = root.join("eligibility.py");
    std::fs::write(
        &eligibility_path,
        "def eligible(days, paid): return paid and days <= 30\n",
    )
    .unwrap();
    git(&root, &["add", "eligibility.py"]);
    git(&root, &["commit", "-qm", "Accepted 30-day eligibility"]);
    let head_sha = git(&root, &["rev-parse", "HEAD"]);
    let tree_sha = git(&root, &["rev-parse", "HEAD^{tree}"]);

    // Independent behavioral evaluation: paid at days 7, 8, 30, 31 + unpaid at day 7.
    assert_eq!(
        run_eligibility_fixture_check(&eligibility_path, 30),
        Vec::<i32>::new()
    );
    assert_eq!(
        run_eligibility_fixture_check(&eligibility_path, 7),
        vec![8, 30]
    );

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
        for actor in ["policy-owner", "agent-proposer", "stale-offline-writer"] {
            conn.execute(
                "INSERT OR REPLACE INTO agents(agent_id, trust_level, trust_granted_by, status, updated_at)
                 VALUES(?1, 'verified', 'operator', 'active', '2026-12-20T08:00:00Z')",
                [actor],
            )
            .unwrap();
        }
    }
    let store = Store {
        kind: StoreKind::Repo,
        root: data.clone(),
    };
    let repo_id = compute_repo_id(&root);
    let session = decide::start_session(
        &store,
        "microservice",
        "A-B-A 30->7->30 decision reversal fixture",
        "Governed reversal qualification",
        "policy-owner",
    )
    .unwrap();

    let decision_id = "eligibility.paid_active_window";
    let billing_scope = "billing.eligibility";
    let sibling_scope = "analytics.eligibility";
    let db_path = data.join(schemas::LOCAL_DB_NAME);

    // Hold a sibling scope constant throughout the entire A -> B -> A + retirement lifecycle!
    let sib_d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D1",
        sibling_scope,
        "paid_and_days_lte_30",
    );
    let sib_d1 = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D1".into(),
                decision_digest: sib_d1_digest,
                scope: sibling_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:00:00Z".into(),
                expiry: None,
                supersedes_decision_id: None,
                supersedes_version: None,
                issuer_principal: "policy-owner".into(),
                authority_domain: "analytics_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-sib-1".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Initial analytics 30-day cohort rule".into()),
                    proposer_principal: Some("policy-owner".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    owner_reserved_principal: Some("policy-owner".into()),
                    recorded_at: Some("2026-12-20T08:00:00Z".into()),
                    permitted_evidence_refs: vec!["proof_sib_d1".into()],
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: None,
            proposal: None,
            consent: None,
            idempotency_key: Some("idem-sib-d1".into()),
            requested_record_id: None,
        },
    )
    .unwrap();

    // Also create a second repository using the exact same rule name, pinned at D1 (#2737).
    let root_repo2 = tmp.path().join("repo-pinned");
    std::fs::create_dir_all(&root_repo2).unwrap();
    git(&root_repo2, &["init", "-q"]);
    git(&root_repo2, &["config", "user.name", "Fixture Engineer"]);
    git(
        &root_repo2,
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(
        root_repo2.join("eligibility.py"),
        "def eligible(days, paid): return paid and days <= 30\n",
    )
    .unwrap();
    git(&root_repo2, &["add", "eligibility.py"]);
    git(&root_repo2, &["commit", "-qm", "Pinned D1 repo"]);
    let data2 = root_repo2.join(".decapod/data");
    std::fs::create_dir_all(&data2).unwrap();
    todo::initialize_todo_db(&data2).unwrap();
    federation::initialize_federation_db(&data2).unwrap();
    decide::initialize_decide_db(&data2).unwrap();
    {
        let conn2 = Connection::open(data2.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn2, &data2).unwrap();
        events::ensure_tables(&conn2).unwrap();
        conn2
            .execute(
                "INSERT OR REPLACE INTO agents(agent_id, trust_level, trust_granted_by, status, updated_at)
                 VALUES('policy-owner', 'verified', 'operator', 'active', '2026-12-20T08:00:00Z')",
                [],
            )
            .unwrap();
    }
    let store2 = Store {
        kind: StoreKind::Repo,
        root: data2.clone(),
    };
    let repo2_id = compute_repo_id(&root_repo2);
    let sess2 = decide::start_session(
        &store2,
        "microservice",
        "Repo 2 pinned D1",
        "Pinned",
        "policy-owner",
    )
    .unwrap();
    let repo2_d1_digest = decide::compute_adopted_decision_digest(
        &repo2_id,
        decision_id,
        "D1",
        billing_scope,
        "paid_and_days_lte_30",
    );
    let _repo2_d1 = decide::accept_governed_decision_adoption(
        &store2,
        &sess2.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo2_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D1".into(),
                decision_digest: repo2_d1_digest,
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:00:00Z".into(),
                expiry: None,
                supersedes_decision_id: None,
                supersedes_version: None,
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-r2-1".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Repo 2 stays pinned to 30-day rule".into()),
                    proposer_principal: Some("policy-owner".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    owner_reserved_principal: Some("policy-owner".into()),
                    recorded_at: Some("2026-12-20T08:00:00Z".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: None,
            proposal: None,
            consent: None,
            idempotency_key: Some("idem-r2-d1".into()),
            requested_record_id: None,
        },
    )
    .unwrap();

    // 2. Step A (D1): Owner adopts 30 days (owner-reserved to "policy-owner") and binds D1 check!
    let d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D1",
        billing_scope,
        "paid_and_days_lte_30",
    );
    let d1 = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D1".into(),
                decision_digest: d1_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:05:00Z".into(),
                expiry: None,
                supersedes_decision_id: None,
                supersedes_version: None,
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-1".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Initial 30-day paid account grace window".into()),
                    proposer_principal: Some("policy-owner".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    owner_reserved_principal: Some("policy-owner".into()),
                    recorded_at: Some("2026-12-20T08:05:00Z".into()),
                    permitted_evidence_refs: vec!["proof_d1_30d".into()],
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: None,
            proposal: None,
            consent: None,
            idempotency_key: Some("idem-d1".into()),
            requested_record_id: None,
        },
    )
    .unwrap();

    let ob_elig =
        obligation::add_obligation(&store, "intent:aba-eligibility", "high", "", "[]").unwrap();
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "check-aba-eligibility".into(),
            proof_id: "proof-aba-d1".into(),
            obligation_id: ob_elig.clone(),
            decision_record_id: d1.record_id.clone(),
            decision_id: decision_id.into(),
            decision_version: "D1".into(),
            decision_digest: d1_digest.clone(),
            scope: billing_scope.into(),
            candidate_commit: head_sha.clone(),
            candidate_tree: tree_sha.clone(),
            governance_revision: Some("gov-1".into()),
            definition_digest: sha256_bytes(b"eligibility_aba"),
            invocation_digest: sha256_bytes(b"cases=[(7,T),(8,T),(30,T),(31,T),(7,F)]"),
            observation_digest: sha256_bytes(b"mismatches=[]"),
            verdict_hash: sha256_bytes(b"D1:pass"),
            input_scope: "eligibility.py".into(),
            historical_passed: true,
            evidence_ref: "receipt://aba/d1-pass".into(),
            recorded_at: "2026-12-20T08:06:00Z".into(),
        },
        "policy-owner",
    )
    .unwrap();

    // Capture a clean D1-era DB snapshot on disk for later snapshot-restore adversarial control!
    let d1_snapshot_bytes = {
        let conn = Connection::open(&db_path).unwrap();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        std::fs::read(&db_path).unwrap()
    };

    // Fresh reader at Step A (D1): (a) what governs now -> D1 ONLY; (b) why D1 was made.
    {
        let conn = Connection::open(&db_path).unwrap();
        let gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:10:00Z",
            None,
        );
        assert_eq!(gov.status, decide::GoverningDecisionStatus::Governing);
        assert!(!gov.former_rules_emitted_as_current);
        assert_eq!(gov.current_rule.as_ref().unwrap().record_id, d1.record_id);
        assert_eq!(
            gov.current_rule.as_ref().unwrap().account.criterion_summary,
            "paid_and_days_lte_30"
        );
    }

    // 3. Agent proposes 7 days: draft, rejection, and attempted self-acceptance CANNOT govern!
    let prop_d2_rejected = decide::DecisionProposalAccount {
        proposal_id: "prop-d2-rejected".into(),
        repo_id: repo_id.clone(),
        decision_id: decision_id.into(),
        proposed_version: "D2".into(),
        scope: billing_scope.into(),
        expected_predecessor_record_id: d1.record_id.clone(),
        criterion_summary: "paid_and_days_lte_7".into(),
        reason: "Agent draft tightening active window to 7 days".into(),
        proposer_principal: "agent-proposer".into(),
        effective_at: "2026-12-20T08:15:00Z".into(),
        recorded_at: "2026-12-20T08:11:00Z".into(),
        status: decide::AdoptedDecisionStatus::Active,
        permitted_evidence_refs: vec!["ev_draft_d2".into()],
        governance_revision: Some("gov-2-draft".into()),
    };
    let (_, rejected_prop_digest) =
        decide::submit_decision_proposal(&store, &session.id, "agent-proposer", &prop_d2_rejected)
            .unwrap();

    // Draft proposal alone MUST NOT change what governs now!
    {
        let conn = Connection::open(&db_path).unwrap();
        let gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:12:00Z",
            None,
        );
        assert_eq!(gov.current_rule.as_ref().unwrap().record_id, d1.record_id);
    }

    // Attempted self-acceptance by agent fails closed (`DECISION_OWNER_AUTHORITY_REQUIRED`)!
    let d2_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D2",
        billing_scope,
        "paid_and_days_lte_7",
    );
    let self_accept_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "agent-proposer",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D2".into(),
                decision_digest: d2_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:15:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d1.record_id.clone()),
                supersedes_version: Some("D1".into()),
                issuer_principal: "agent-proposer".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_7".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-2".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Agent draft tightening active window to 7 days".into()),
                    proposer_principal: Some("agent-proposer".into()),
                    authorizing_principal: Some("agent-proposer".into()),
                    authority_basis: Some("agent_self_accept".into()),
                    recorded_at: Some("2026-12-20T08:12:00Z".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d1.record_id.clone()),
            proposal: Some(prop_d2_rejected.clone()),
            consent: None,
            idempotency_key: Some("idem-self-accept".into()),
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        self_accept_err
            .to_string()
            .contains("DECISION_OWNER_AUTHORITY_REQUIRED"),
        "agent self-acceptance must fail closed: {self_accept_err}"
    );

    // Reject the first proposal -> rejected proposal CANNOT be accepted even with consent!
    decide::reject_decision_proposal(
        &store,
        "policy-owner",
        "prop-d2-rejected",
        "Needs billing impact review first",
    )
    .unwrap();
    let rejected_accept_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D2".into(),
                decision_digest: d2_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:15:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d1.record_id.clone()),
                supersedes_version: Some("D1".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_7".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-2".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Agent draft tightening active window to 7 days".into()),
                    proposer_principal: Some("agent-proposer".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    recorded_at: Some("2026-12-20T08:14:00Z".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d1.record_id.clone()),
            proposal: Some(prop_d2_rejected),
            consent: Some(decide::DecisionConsentAttestation {
                proposal_id: "prop-d2-rejected".into(),
                proposal_digest: rejected_prop_digest,
                expected_predecessor_record_id: d1.record_id.clone(),
                authorizing_principal: "policy-owner".into(),
                authority_basis: "owner_reserved_policy_approval".into(),
                granted_at: "2026-12-20T08:14:00Z".into(),
                decision_id: decision_id.into(),
                scope: billing_scope.into(),
            }),
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        rejected_accept_err
            .to_string()
            .contains("DECISION_PROPOSAL_REJECTED"),
        "rejected proposal must not be accepted: {rejected_accept_err}"
    );

    // 4. Step B (D2 = 7 days): Agent submits revised proposal; OWNER explicitly accepts D2!
    let prop_d2 = decide::DecisionProposalAccount {
        proposal_id: "prop-d2-approved".into(),
        repo_id: repo_id.clone(),
        decision_id: decision_id.into(),
        proposed_version: "D2".into(),
        scope: billing_scope.into(),
        expected_predecessor_record_id: d1.record_id.clone(),
        criterion_summary: "paid_and_days_lte_7".into(),
        reason: "Reduce unpaid exposure window to 7 days after Q4 review".into(),
        proposer_principal: "agent-proposer".into(),
        effective_at: "2026-12-20T08:20:00Z".into(),
        recorded_at: "2026-12-20T08:18:00Z".into(),
        status: decide::AdoptedDecisionStatus::Active,
        permitted_evidence_refs: vec!["proof_d2_risk_memo".into()],
        governance_revision: Some("gov-2".into()),
    };
    let (_, prop_d2_digest) =
        decide::submit_decision_proposal(&store, &session.id, "agent-proposer", &prop_d2).unwrap();
    let d2_advisory_payload = decide::AdvisorySourceRef {
        source_namespace: "local_doc".into(),
        stable_id: "docs/q4_billing_memo.md".into(),
        observation_granularity: "document_version".into(),
        observed_version_or_digest: Some("v2".into()),
        observed_digest: sha256_bytes(b"q4 risk memo payload bytes"),
        scope: billing_scope.into(),
        observed_at: "2026-12-20T08:17:00Z".into(),
        authority_class: "advisory".into(),
        partial_observation: false,
        version_missing: false,
        title: Some("Q4 Risk Memo".into()),
    };
    let d2 = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D2".into(),
                decision_digest: d2_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:20:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d1.record_id.clone()),
                supersedes_version: Some("D1".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_7".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: Some(d2_advisory_payload),
                governance_revision: Some("gov-2".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Reduce unpaid exposure window to 7 days after Q4 review".into()),
                    proposer_principal: Some("agent-proposer".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    recorded_at: Some("2026-12-20T08:19:00Z".into()),
                    permitted_evidence_refs: vec!["proof_d2_risk_memo".into()],
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d1.record_id.clone()),
            proposal: Some(prop_d2),
            consent: Some(decide::DecisionConsentAttestation {
                proposal_id: "prop-d2-approved".into(),
                proposal_digest: prop_d2_digest,
                expected_predecessor_record_id: d1.record_id.clone(),
                authorizing_principal: "policy-owner".into(),
                authority_basis: "owner_reserved_policy_approval".into(),
                granted_at: "2026-12-20T08:19:00Z".into(),
                decision_id: decision_id.into(),
                scope: billing_scope.into(),
            }),
            idempotency_key: Some("idem-d2".into()),
            requested_record_id: None,
        },
    )
    .unwrap();
    assert_eq!(
        d2.account.supersedes_decision_id.as_deref(),
        Some(d1.record_id.as_str())
    );

    // Racing stale proposal against D1 after D2 was accepted MUST be refused!
    let race_stale_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D2-RACE".into(),
                decision_digest: decide::compute_adopted_decision_digest(
                    &repo_id,
                    decision_id,
                    "D2-RACE",
                    billing_scope,
                    "paid_and_days_lte_14",
                ),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:21:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d1.record_id.clone()),
                supersedes_version: Some("D1".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_14".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-2-race".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Raced proposal against stale D1".into()),
                    proposer_principal: Some("agent-proposer".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d1.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        race_stale_err
            .to_string()
            .contains("DECISION_STALE_PREDECESSOR"),
        "raced proposal against superseded D1 must fail closed: {race_stale_err}"
    );

    // Fresh reader at Step B (D2): (a) governs now = D2 only; (b) rationale chain = [D2, D1].
    {
        let conn = Connection::open(&db_path).unwrap();
        let gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:25:00Z",
            None,
        );
        assert_eq!(gov.status, decide::GoverningDecisionStatus::Governing);
        assert_eq!(gov.current_rule.as_ref().unwrap().record_id, d2.record_id);
        assert!(!gov.former_rules_emitted_as_current);

        let exp = decide::explain_decision_lineage_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "D2",
            "2026-12-20T08:25:00Z",
            None,
        );
        let versions: Vec<&str> = exp
            .rationale_chain
            .iter()
            .map(|s| s.decision_version.as_str())
            .collect();
        assert_eq!(versions, vec!["D2", "D1"]);
    }

    // 5. Adversarial controls blocking invalid D3 attempts:
    //    (i) Reasonless change; (ii) Edited proposal carrying old consent; (iii) Replayed D1 identity!
    let d3_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D3",
        billing_scope,
        "paid_and_days_lte_30",
    );
    let reasonless_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D3".into(),
                decision_digest: d3_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:30:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d2.record_id.clone()),
                supersedes_version: Some("D2".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-3".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("   ".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d2.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        reasonless_err
            .to_string()
            .contains("DECISION_REASON_REQUIRED")
    );

    let prop_d3_orig = decide::DecisionProposalAccount {
        proposal_id: "prop-d3-reversal".into(),
        repo_id: repo_id.clone(),
        decision_id: decision_id.into(),
        proposed_version: "D3".into(),
        scope: billing_scope.into(),
        expected_predecessor_record_id: d2.record_id.clone(),
        criterion_summary: "paid_and_days_lte_30".into(),
        reason: "Restore 30-day window due to enterprise renewal friction".into(),
        proposer_principal: "agent-proposer".into(),
        effective_at: "2026-12-20T08:30:00Z".into(),
        recorded_at: "2026-12-20T08:28:00Z".into(),
        status: decide::AdoptedDecisionStatus::Active,
        permitted_evidence_refs: vec!["proof_d3_renewal_audit".into()],
        governance_revision: Some("gov-3".into()),
    };
    let (_, orig_d3_digest) =
        decide::submit_decision_proposal(&store, &session.id, "agent-proposer", &prop_d3_orig)
            .unwrap();
    let old_consent_for_d3 = decide::DecisionConsentAttestation {
        proposal_id: "prop-d3-reversal".into(),
        proposal_digest: orig_d3_digest.clone(),
        expected_predecessor_record_id: d2.record_id.clone(),
        authorizing_principal: "policy-owner".into(),
        authority_basis: "owner_reserved_policy_approval".into(),
        granted_at: "2026-12-20T08:29:00Z".into(),
        decision_id: decision_id.into(),
        scope: billing_scope.into(),
    };
    // Edited proposal carrying old consent MUST fail closed!
    let mut edited_prop = prop_d3_orig.clone();
    edited_prop.reason = "Silently edited rationale after consent".into();
    let edited_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D3".into(),
                decision_digest: d3_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:30:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d2.record_id.clone()),
                supersedes_version: Some("D2".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-3".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some(edited_prop.reason.clone()),
                    proposer_principal: Some("agent-proposer".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d2.record_id.clone()),
            proposal: Some(edited_prop),
            consent: Some(old_consent_for_d3.clone()),
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        edited_err
            .to_string()
            .contains("DECISION_CONSENT_PROPOSAL_MISMATCH"),
        "edited proposal carrying old consent must fail: {edited_err}"
    );

    // Replayed D1 identity (version "D1" OR record_id == d1.record_id) CANNOT become D3!
    let replay_ver_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D1".into(),
                decision_digest: d1_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:30:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d2.record_id.clone()),
                supersedes_version: Some("D2".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-3".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Attempted D1 replay".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d2.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        replay_ver_err
            .to_string()
            .contains("DECISION_IDENTITY_REPLAY_DENIED")
    );

    let replay_id_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D3".into(),
                decision_digest: d3_digest.clone(),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:30:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d2.record_id.clone()),
                supersedes_version: Some("D2".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_30".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-3".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Attempted D1 record_id replay".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d2.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: None,
            requested_record_id: Some(d1.record_id.clone()),
        },
    )
    .unwrap_err();
    assert!(
        replay_id_err
            .to_string()
            .contains("DECISION_IDENTITY_REPLAY_DENIED")
    );

    // 6. Step A' (D3 = 30 days): Owner accepts D3 returning to 30 days with DISTINCT identity!
    //    Duplicate delivery yields strictly ONE adoption!
    let d3_req = decide::GovernedDecisionAdoptionRequest {
        account: decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
            repo_id: repo_id.clone(),
            decision_id: decision_id.into(),
            decision_version: "D3".into(),
            decision_digest: d3_digest.clone(),
            scope: billing_scope.into(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-20T08:30:00Z".into(),
            expiry: None,
            supersedes_decision_id: Some(d2.record_id.clone()),
            supersedes_version: Some("D2".into()),
            issuer_principal: "policy-owner".into(),
            authority_domain: "repository_policy".into(),
            criterion_summary: "paid_and_days_lte_30".into(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: None,
            governance_revision: Some("gov-3".into()),
            governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                reason: Some("Restore 30-day window due to enterprise renewal friction".into()),
                proposer_principal: Some("agent-proposer".into()),
                authorizing_principal: Some("policy-owner".into()),
                authority_basis: Some("owner_reserved_policy_approval".into()),
                recorded_at: Some("2026-12-20T08:29:30Z".into()),
                permitted_evidence_refs: vec!["proof_d3_renewal_audit".into()],
                ..Default::default()
            }),
        },
        expected_predecessor_record_id: Some(d2.record_id.clone()),
        proposal: Some(prop_d3_orig),
        consent: Some(old_consent_for_d3),
        idempotency_key: Some("idem-d3-reversal".into()),
        requested_record_id: None,
    };
    let d3 =
        decide::accept_governed_decision_adoption(&store, &session.id, "policy-owner", &d3_req)
            .unwrap();
    let d3_dup =
        decide::accept_governed_decision_adoption(&store, &session.id, "policy-owner", &d3_req)
            .unwrap();
    assert_eq!(
        d3.record_id, d3_dup.record_id,
        "duplicate delivery must yield ONE adoption"
    );
    assert_ne!(d3.record_id, d1.record_id);
    assert_ne!(d3.account.decision_digest, d1.account.decision_digest);
    assert_eq!(
        d3.account.supersedes_decision_id.as_deref(),
        Some(d2.record_id.as_str())
    );
    assert_eq!(d3.account.criterion_summary, "paid_and_days_lte_30");

    // Reversal back to identical wording ("paid_and_days_lte_30") MUST NOT revive D1's historical
    // pass automatically by text match!
    let trace_from_d1_under_d3 = project_decision_version_trace(
        &root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.into(),
            decision_version: "D1".into(),
            scope: Some(billing_scope.into()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head_sha.clone()),
            evaluated_tree_sha: Some(tree_sha.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(
        trace_from_d1_under_d3
            .target
            .superseded_by_version
            .as_deref(),
        Some("D3")
    );
    assert_eq!(
        trace_from_d1_under_d3.dependents[0].current_disposition,
        DependentWorkDisposition::ReassessmentRequired,
        "reversing back to D1 wording in D3 must NOT automatically transfer D1 historical proof"
    );

    // 7. Archive D2 payload, verify fresh client reads preserved rationale chain WITHOUT recreating
    //    removed payload, restore D1-era snapshot, and refuse stale offline writer!
    decide::archive_decision_payload_preserving_lineage(&store, "policy-owner", &d2.record_id)
        .unwrap();
    let reconciled_watermark = {
        let conn = Connection::open(&db_path).unwrap();
        let gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:35:00Z",
            None,
        );
        assert_eq!(gov.status, decide::GoverningDecisionStatus::Governing);
        assert_eq!(gov.current_rule.as_ref().unwrap().record_id, d3.record_id);

        // Explain in BOTH directions:
        // (a) Starting from today's rule (D3) -> D3 -> D2 (ArchivedPayloadRemoved) -> D1
        let exp_from_d3 = decide::explain_decision_lineage_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "D3",
            "2026-12-20T08:35:00Z",
            None,
        );
        assert!(!exp_from_d3.payload_recreated_for_audit);
        let chain_vers: Vec<&str> = exp_from_d3
            .rationale_chain
            .iter()
            .map(|s| s.decision_version.as_str())
            .collect();
        assert_eq!(chain_vers, vec!["D3", "D2", "D1"]);
        let d2_step = &exp_from_d3.rationale_chain[1];
        assert_eq!(
            d2_step.payload_availability,
            decide::DecisionPayloadAvailability::ArchivedPayloadRemoved
        );
        assert!(
            d2_step.advisory_source.is_none(),
            "archived D2 payload must NEVER be recreated to satisfy audit"
        );
        assert_eq!(
            d2_step.reason.as_deref(),
            Some("Reduce unpaid exposure window to 7 days after Q4 review")
        );
        assert_eq!(
            d2_step.proposer_principal.as_deref(),
            Some("agent-proposer")
        );
        assert_eq!(
            d2_step.authorizing_principal.as_deref(),
            Some("policy-owner")
        );
        assert_eq!(
            d2_step.authority_basis.as_deref(),
            Some("owner_reserved_policy_approval")
        );
        assert_eq!(d2_step.permitted_evidence_refs, vec!["proof_d2_risk_memo"]);

        // (b) Starting from earlier work (D1) -> used_version = D1, currently_applicable_successor = D3!
        let exp_from_d1 = decide::explain_decision_lineage_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "D1",
            "2026-12-20T08:35:00Z",
            None,
        );
        assert_eq!(
            exp_from_d1.used_version.as_ref().unwrap().decision_version,
            "D1"
        );
        assert_eq!(
            exp_from_d1
                .currently_applicable_successor
                .as_ref()
                .unwrap()
                .decision_version,
            "D3"
        );

        // Sibling scope remains untouched at D1; Repo 2 remains pinned at D1!
        let sib_gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            sibling_scope,
            "2026-12-20T08:35:00Z",
            None,
        );
        assert_eq!(
            sib_gov.current_rule.as_ref().unwrap().record_id,
            sib_d1.record_id
        );

        let conn2 = Connection::open(data2.join(schemas::LOCAL_DB_NAME)).unwrap();
        let repo2_gov = decide::resolve_governing_decision_readonly(
            &conn2,
            &repo2_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:35:00Z",
            None,
        );
        assert_eq!(
            repo2_gov
                .current_rule
                .as_ref()
                .unwrap()
                .account
                .decision_version,
            "D1"
        );

        gov.observed_max_event_seq.unwrap()
    };

    // Restoring D1-era snapshot behind reconciled high-water mark MUST return Unavailable!
    let restored_dir = tmp.path().join("restored-d1-snapshot");
    std::fs::create_dir_all(&restored_dir).unwrap();
    let restored_db = restored_dir.join("decapod.db");
    std::fs::write(&restored_db, &d1_snapshot_bytes).unwrap();
    {
        let conn_restored = Connection::open(&restored_db).unwrap();
        let unrec = decide::resolve_governing_decision_readonly(
            &conn_restored,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-20T08:35:00Z",
            Some(reconciled_watermark),
        );
        assert_eq!(unrec.status, decide::GoverningDecisionStatus::Unavailable);
        assert!(unrec.current_rule.is_none());
        assert_eq!(
            unrec.reason_code,
            "DECISION_CURRENT_APPLICABILITY_UNAVAILABLE_STALE_SNAPSHOT"
        );
    }

    // Replaying a stale offline writer expecting predecessor D1 against the reconciled store fails closed!
    let stale_offline_err = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D2-OFFLINE-STALE".into(),
                decision_digest: decide::compute_adopted_decision_digest(
                    &repo_id,
                    decision_id,
                    "D2-OFFLINE-STALE",
                    billing_scope,
                    "paid_and_days_lte_10",
                ),
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2026-12-20T08:36:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d1.record_id.clone()),
                supersedes_version: Some("D1".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_10".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-offline".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Stale offline replay".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d1.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: None,
            requested_record_id: None,
        },
    )
    .unwrap_err();
    assert!(
        stale_offline_err
            .to_string()
            .contains("DECISION_STALE_PREDECESSOR")
    );

    // 8. Future effective date (D4) AND Retirement with no replacement (D5)!
    let d4_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D4",
        billing_scope,
        "paid_and_days_lte_15",
    );
    let d4 = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D4".into(),
                decision_digest: d4_digest,
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Active,
                effective_at: "2027-01-15T00:00:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d3.record_id.clone()),
                supersedes_version: Some("D3".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "paid_and_days_lte_15".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-4".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Scheduled Q1 2027 transition to 15 days".into()),
                    proposer_principal: Some("policy-owner".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    recorded_at: Some("2026-12-20T09:00:00Z".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d3.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: Some("idem-d4-future".into()),
            requested_record_id: None,
        },
    )
    .unwrap();

    // Before 2027-01-15: D3 STILL governs; D4 stays in pending_future_adoptions!
    {
        let conn = Connection::open(&db_path).unwrap();
        let before_eff = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2026-12-25T00:00:00Z",
            None,
        );
        assert_eq!(
            before_eff.status,
            decide::GoverningDecisionStatus::Governing
        );
        assert_eq!(
            before_eff.current_rule.as_ref().unwrap().record_id,
            d3.record_id
        );
        assert_eq!(before_eff.pending_future_adoptions.len(), 1);
        assert_eq!(
            before_eff.pending_future_adoptions[0].record_id,
            d4.record_id
        );

        // project_decision_version_trace_as_of also honors effective_at!
        let trace_before = project_decision_version_trace_as_of(
            &root,
            &DecisionVersionTraceQuery {
                decision_id: decision_id.into(),
                decision_version: "D1".into(),
                scope: Some(billing_scope.into()),
                expected_repo_id: Some(repo_id.clone()),
                evaluated_commit_sha: Some(head_sha.clone()),
                evaluated_tree_sha: Some(tree_sha.clone()),
                limit: 16,
                cursor: None,
                expected_min_event_seq: None,
                max_rows_scanned: 256,
            },
            Some("2026-12-25T00:00:00Z"),
        )
        .unwrap();
        assert_eq!(
            trace_before.target.superseded_by_version.as_deref(),
            Some("D3")
        );

        let after_eff = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2027-01-20T00:00:00Z",
            None,
        );
        assert_eq!(
            after_eff.current_rule.as_ref().unwrap().record_id,
            d4.record_id
        );
        assert!(after_eff.pending_future_adoptions.is_empty());
    }

    // Retirement with no replacement (D5):
    let d5_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D5-RETIRE",
        billing_scope,
        "retired_no_replacement",
    );
    let _d5 = decide::accept_governed_decision_adoption(
        &store,
        &session.id,
        "policy-owner",
        &decide::GovernedDecisionAdoptionRequest {
            account: decide::AdoptedDecisionAccount {
                schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
                repo_id: repo_id.clone(),
                decision_id: decision_id.into(),
                decision_version: "D5-RETIRE".into(),
                decision_digest: d5_digest,
                scope: billing_scope.into(),
                status: decide::AdoptedDecisionStatus::Retired,
                effective_at: "2027-02-01T00:00:00Z".into(),
                expiry: None,
                supersedes_decision_id: Some(d4.record_id.clone()),
                supersedes_version: Some("D4".into()),
                issuer_principal: "policy-owner".into(),
                authority_domain: "repository_policy".into(),
                criterion_summary: "retired_no_replacement".into(),
                visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
                advisory_source: None,
                governance_revision: Some("gov-5-retire".into()),
                governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                    reason: Some("Grace period program sunset with no replacement rule".into()),
                    proposer_principal: Some("policy-owner".into()),
                    authorizing_principal: Some("policy-owner".into()),
                    authority_basis: Some("owner_reserved_policy_approval".into()),
                    recorded_at: Some("2027-01-25T00:00:00Z".into()),
                    ..Default::default()
                }),
            },
            expected_predecessor_record_id: Some(d4.record_id.clone()),
            proposal: None,
            consent: None,
            idempotency_key: Some("idem-d5-retire".into()),
            requested_record_id: None,
        },
    )
    .unwrap();
    {
        let conn = Connection::open(&db_path).unwrap();
        let retired_gov = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2027-02-05T00:00:00Z",
            None,
        );
        assert_eq!(
            retired_gov.status,
            decide::GoverningDecisionStatus::RetiredNoActiveRule
        );
        assert!(
            retired_gov.current_rule.is_none(),
            "retired rule with no replacement must NEVER fall back to D1/D2/D3/D4"
        );
        // Sibling scope STILL untouched at D1!
        let sib_after = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            sibling_scope,
            "2027-02-05T00:00:00Z",
            None,
        );
        assert_eq!(
            sib_after.current_rule.as_ref().unwrap().record_id,
            sib_d1.record_id
        );
    }

    // 9. Preserve unresolved competing branches without choosing by clock, arrival, or text!
    let branch_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        decision_id,
        "D4-COMPETING-BRANCH",
        billing_scope,
        "paid_and_days_lte_21",
    );
    let _branch = decide::record_competing_decision_branch(
        &store,
        &session.id,
        "policy-owner",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.into(),
            repo_id: repo_id.clone(),
            decision_id: decision_id.into(),
            decision_version: "D4-COMPETING-BRANCH".into(),
            decision_digest: branch_digest,
            scope: billing_scope.into(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2027-01-16T00:00:00Z".into(),
            expiry: None,
            supersedes_decision_id: Some(d3.record_id.clone()),
            supersedes_version: Some("D3".into()),
            issuer_principal: "policy-owner".into(),
            authority_domain: "repository_policy".into(),
            criterion_summary: "paid_and_days_lte_21".into(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: None,
            governance_revision: Some("gov-4-branch".into()),
            governance_meta: Some(decide::AdoptedDecisionGovernanceMeta {
                reason: Some("Partitioned competing branch from D3".into()),
                authorizing_principal: Some("policy-owner".into()),
                ..Default::default()
            }),
        },
    )
    .unwrap();
    {
        let conn = Connection::open(&db_path).unwrap();
        let conflict = decide::resolve_governing_decision_readonly(
            &conn,
            &repo_id,
            decision_id,
            billing_scope,
            "2027-02-05T00:00:00Z",
            None,
        );
        assert_eq!(
            conflict.status,
            decide::GoverningDecisionStatus::ConflictUnresolved
        );
        assert!(
            conflict.current_rule.is_none(),
            "unresolved competing branches must NOT select a winner by clock/arrival/text"
        );
        assert_eq!(conflict.competing_heads.len(), 2);
    }
    let trace_conflict = project_decision_version_trace(
        &root,
        &DecisionVersionTraceQuery {
            decision_id: decision_id.into(),
            decision_version: "D1".into(),
            scope: Some(billing_scope.into()),
            expected_repo_id: Some(repo_id),
            evaluated_commit_sha: Some(head_sha),
            evaluated_tree_sha: Some(tree_sha),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 256,
        },
    )
    .unwrap();
    assert_eq!(trace_conflict.status, SourceProvenanceStatus::Unavailable);
    assert_eq!(
        trace_conflict.reason_code,
        "DECISION_TRACE_CONFLICT_UNRESOLVED"
    );
}
