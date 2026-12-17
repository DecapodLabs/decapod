//! Issue #1895 acceptance and negative-control suite:
//! Proves organization-isolated Cloud tenancy parity across two distinct orgs,
//! two independent clients/workspaces performing bounded multi-page readback
//! (`pages_fetched >= 2`) with exact revision/sequence/relationship/effect
//! convergence, service-transition outage & recovery continuity, zero local
//! SQLite fallback, and fail-closed rejection of cross-org leaks, single-page
//! truncation, lost/duplicate effects, SQLite fallback, and unreconciled
//! unknown outcomes.

use decapod::core::cloud_tenancy_parity::{
    CLOUD_TENANCY_PARITY_SCHEMA_VERSION, CloudTenancyParityRequest, PaginatedClientReadback,
    ServiceTransitionObservation, TenancyParityBlockerCode, TenantDatabaseBinding,
    evaluate_cloud_tenancy_parity,
};
use std::collections::{BTreeMap, BTreeSet};

fn base_valid_request() -> CloudTenancyParityRequest {
    let mut primary_revs = BTreeMap::new();
    let mut primary_seqs = Vec::new();
    let mut primary_rels = BTreeSet::new();
    let mut ack_ops = BTreeSet::new();
    for i in 1..=15u64 {
        let task_id = format!("org_a_task_{i:03}");
        primary_revs.insert(task_id.clone(), 2);
        primary_seqs.push(("todo".to_owned(), i));
        ack_ops.insert(format!("op_a_{i:03}"));
        if i > 1 {
            primary_rels.insert((
                task_id,
                "depends_on".to_owned(),
                format!("org_a_task_{:03}", i - 1),
            ));
        }
    }

    let mut secondary_revs = BTreeMap::new();
    secondary_revs.insert("org_b_task_001".to_owned(), 1);

    CloudTenancyParityRequest {
        primary_tenant: TenantDatabaseBinding {
            org_id: "org_alpha".to_owned(),
            project_id: "proj_alpha_01".to_owned(),
            repo_slug: "alpha-corp/service".to_owned(),
            database_namespace: "pg_tenant_org_alpha".to_owned(),
            configured_backend: "cloud".to_owned(),
            effective_backend: "cloud".to_owned(),
            explicit_local_history_present: true,
            local_sqlite_fallback_detected: false,
        },
        secondary_tenant: TenantDatabaseBinding {
            org_id: "org_beta".to_owned(),
            project_id: "proj_beta_01".to_owned(),
            repo_slug: "beta-corp/service".to_owned(),
            database_namespace: "pg_tenant_org_beta".to_owned(),
            configured_backend: "cloud".to_owned(),
            effective_backend: "cloud".to_owned(),
            explicit_local_history_present: false,
            local_sqlite_fallback_detected: false,
        },
        primary_client_a: PaginatedClientReadback {
            client_id: "engineer-alice".to_owned(),
            workspace_id: "ws-alice-01".to_owned(),
            org_id: "org_alpha".to_owned(),
            project_id: "proj_alpha_01".to_owned(),
            pages_fetched: 3,
            page_size: 5,
            truncated_or_partial_history: false,
            entity_revisions: primary_revs.clone(),
            event_sequences: primary_seqs.clone(),
            relationships: primary_rels.clone(),
            acknowledged_operation_ids: ack_ops.clone(),
            duplicate_operation_ids: BTreeSet::new(),
        },
        primary_client_b: PaginatedClientReadback {
            client_id: "engineer-bob".to_owned(),
            workspace_id: "ws-bob-02".to_owned(),
            org_id: "org_alpha".to_owned(),
            project_id: "proj_alpha_01".to_owned(),
            pages_fetched: 3,
            page_size: 5,
            truncated_or_partial_history: false,
            entity_revisions: primary_revs,
            event_sequences: primary_seqs,
            relationships: primary_rels,
            acknowledged_operation_ids: ack_ops.clone(),
            duplicate_operation_ids: BTreeSet::new(),
        },
        secondary_client: PaginatedClientReadback {
            client_id: "engineer-carol".to_owned(),
            workspace_id: "ws-carol-01".to_owned(),
            org_id: "org_beta".to_owned(),
            project_id: "proj_beta_01".to_owned(),
            pages_fetched: 2,
            page_size: 5,
            truncated_or_partial_history: false,
            entity_revisions: secondary_revs,
            event_sequences: vec![("todo".to_owned(), 1)],
            relationships: BTreeSet::new(),
            acknowledged_operation_ids: BTreeSet::from(["op_b_001".to_owned()]),
            duplicate_operation_ids: BTreeSet::new(),
        },
        expected_acknowledged_operations: ack_ops,
        service_transition: ServiceTransitionObservation {
            outage_injected: true,
            unknown_outcome_operation_ids: BTreeSet::from(["op_a_015".to_owned()]),
            reconciled_operation_ids: BTreeSet::from(["op_a_015".to_owned()]),
            pre_outage_repo_id: "repo_alpha_stable_id".to_owned(),
            post_recovery_repo_id: "repo_alpha_stable_id".to_owned(),
            pre_outage_claim_ids: BTreeSet::from(["claim_1".to_owned(), "claim_2".to_owned()]),
            post_recovery_claim_ids: BTreeSet::from([
                "claim_1".to_owned(),
                "claim_2".to_owned(),
                "claim_3".to_owned(),
            ]),
            resource_accounting_consistent: true,
            local_sqlite_created_during_outage: false,
        },
        live_hosted_execution_verified: false,
    }
}

#[test]
fn multi_org_isolation_two_client_multipage_readback_and_outage_recovery_pass() {
    let verdict = evaluate_cloud_tenancy_parity(&base_valid_request());
    assert_eq!(verdict.schema_version, CLOUD_TENANCY_PARITY_SCHEMA_VERSION);
    assert!(verdict.parity_verified);
    assert!(verdict.tenant_isolation_verified);
    assert!(verdict.two_client_readback_converged);
    assert!(verdict.multi_page_readback_verified);
    assert!(verdict.service_transition_verified);
    assert!(verdict.zero_local_sqlite_fallback);
    assert!(verdict.cross_org_leaked_entity_ids.is_empty());
    assert!(verdict.blockers.is_empty());
    assert_eq!(
        verdict.hosted_execution_scope,
        "disposable_offline_parity_fixture"
    );
    assert_eq!(verdict.verdict_digest.len(), 64);
}

#[test]
fn cross_org_leak_sqlite_fallback_single_page_and_outage_regressions_fail_closed() {
    // 1. Cross-org entity leak fails closed.
    let mut leaked = base_valid_request();
    leaked
        .secondary_client
        .entity_revisions
        .insert("org_a_task_001".to_owned(), 2);
    let v = evaluate_cloud_tenancy_parity(&leaked);
    assert!(!v.parity_verified);
    assert!(!v.tenant_isolation_verified);
    assert_eq!(v.cross_org_leaked_entity_ids, vec!["org_a_task_001"]);
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::CrossOrganizationLeakDetected)
    );

    // 2. Shared DB namespace across orgs fails closed.
    let mut shared_ns = base_valid_request();
    shared_ns.secondary_tenant.database_namespace =
        shared_ns.primary_tenant.database_namespace.clone();
    let v = evaluate_cloud_tenancy_parity(&shared_ns);
    assert!(!v.parity_verified);
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::SharedDatabaseNamespaceAcrossOrgs)
    );

    // 3. Silent Local SQLite fallback during outage fails closed.
    let mut sqlite_fallback = base_valid_request();
    sqlite_fallback
        .service_transition
        .local_sqlite_created_during_outage = true;
    let v = evaluate_cloud_tenancy_parity(&sqlite_fallback);
    assert!(!v.parity_verified);
    assert!(!v.zero_local_sqlite_fallback);
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::SilentLocalSqliteFallbackDetected)
    );

    // 4. Single-page readback or truncated history fails closed.
    let mut one_page = base_valid_request();
    one_page.primary_client_b.pages_fetched = 1;
    one_page.primary_client_b.truncated_or_partial_history = true;
    let v = evaluate_cloud_tenancy_parity(&one_page);
    assert!(!v.parity_verified);
    assert!(!v.multi_page_readback_verified);
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::MultiPageReadbackNotExercised)
    );
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::PartialOrUnsupportedHistoryIncomplete)
    );

    // 5. Lost acknowledged effect, duplicate effect, and unreconciled unknown outcome fail closed.
    let mut effect_bug = base_valid_request();
    effect_bug
        .primary_client_b
        .acknowledged_operation_ids
        .remove("op_a_015");
    effect_bug
        .primary_client_a
        .duplicate_operation_ids
        .insert("op_a_004".to_owned());
    effect_bug
        .service_transition
        .reconciled_operation_ids
        .clear();
    let v = evaluate_cloud_tenancy_parity(&effect_bug);
    assert!(!v.parity_verified);
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::LostAcknowledgedEffect)
    );
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::DuplicateAcknowledgedEffect)
    );
    assert!(
        v.blockers
            .contains(&TenancyParityBlockerCode::UnreconciledUnknownOutcome)
    );
}
