// Moved from src/decapod/core/proof.rs
use super::*;
use std::fs;
use tempfile::tempdir;

const SAMPLE_CONFIG: &str = r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
[[proof.commands]]
name = "lint"
command = "cargo"
args = ["test", "--lib"]
required = true
description = "unit tests"
"#;

fn write_project_with_config(tmp: &tempfile::TempDir, config_body: &str) {
    let decapod_dir = tmp.path().join(".decapod");
    fs::create_dir_all(decapod_dir.join("data")).expect("create decapod data dir");
    fs::write(decapod_dir.join("config.toml"), config_body).expect("write config");
}

#[test]
fn project_config_proof_commands_load_from_project_root() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    let config = load_proof_config(tmp.path()).expect("load proof config");
    assert_eq!(config.proof.len(), 1);
    assert_eq!(config.proof[0].name, "lint");
    assert_eq!(config.proof[0].args, vec!["test", "--lib"]);
}

#[test]
fn store_root_resolves_config_toml_proof_commands() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    let store_root = tmp.path().join(".decapod").join("data");

    let resolved = resolve_proof_config(&store_root).expect("resolve from store root");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "lint");
    assert_eq!(resolved.config.proof[0].command, "cargo");
}

#[test]
fn project_root_and_store_root_agree_on_command_set() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    let store_root = tmp.path().join(".decapod").join("data");

    let from_project = resolve_proof_config(tmp.path()).expect("project root");
    let from_store = resolve_proof_config(&store_root).expect("store root");
    assert_eq!(from_project.authority, from_store.authority);
    assert_eq!(
        from_project.config.proof.len(),
        from_store.config.proof.len()
    );
    assert_eq!(
        from_project.config.proof[0].name,
        from_store.config.proof[0].name
    );
}

#[test]
fn dual_live_registries_fail_closed() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    fs::write(
        tmp.path().join(".decapod").join("proofs.toml"),
        r#"
[[proof]]
name = "other"
command = "true"
required = true
"#,
    )
    .expect("write legacy registry");

    let err = resolve_proof_config(tmp.path()).expect_err("dual authority must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("PROOF_DUAL_AUTHORITY"),
        "expected dual authority error, got: {msg}"
    );
    assert!(msg.contains(PROOF_CONFIG_AUTHORITY));
    assert!(msg.contains(LEGACY_PROOF_REGISTRY));

    // Same failure via store-root path used by CLI.
    let store_root = tmp.path().join(".decapod").join("data");
    let err = resolve_proof_config(&store_root).expect_err("dual via store root");
    assert!(err.to_string().contains("PROOF_DUAL_AUTHORITY"));
}

#[test]
fn config_sourced_authority_is_config_toml() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    let resolved = resolve_proof_config(tmp.path()).expect("resolve");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
}

#[test]
fn legacy_only_registry_is_transitional_with_correct_provenance() {
    let tmp = tempdir().expect("tempdir");
    let decapod_dir = tmp.path().join(".decapod");
    fs::create_dir_all(decapod_dir.join("data")).expect("create dirs");
    fs::write(
        decapod_dir.join("config.toml"),
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
commands = []
"#,
    )
    .expect("write empty proof config");
    fs::write(
        decapod_dir.join("proofs.toml"),
        r#"
[[proof]]
name = "legacy-check"
command = "true"
required = true
description = "legacy only"
"#,
    )
    .expect("write legacy");

    let resolved = resolve_proof_config(tmp.path()).expect("legacy only");
    assert_eq!(resolved.authority, LEGACY_PROOF_REGISTRY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "legacy-check");
}

#[test]
fn empty_config_yields_empty_command_set_with_config_authority() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(
        &tmp,
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
commands = []
"#,
    );

    let resolved = resolve_proof_config(tmp.path()).expect("empty");
    assert!(resolved.config.proof.is_empty());
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
}

#[test]
fn schema_advertises_config_toml_as_live_authority() {
    let schema = schema();
    assert_eq!(
        schema.get("config_file").and_then(|v| v.as_str()),
        Some(PROOF_CONFIG_AUTHORITY)
    );
    assert_eq!(
        schema.get("authority_policy").and_then(|v| v.as_str()),
        Some("single_source_fail_closed")
    );
}

#[test]
fn malformed_config_proof_entry_fails() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(
        &tmp,
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
[[proof.commands]]
name = ""
command = "cargo"
required = true
"#,
    );

    let err = resolve_proof_config(tmp.path()).expect_err("malformed");
    let msg = err.to_string();
    assert!(msg.contains("non-empty"), "got: {msg}");
}

#[test]
fn resolve_project_root_rejects_unrelated_path() {
    let tmp = tempdir().expect("tempdir");
    // No .decapod under this path.
    let err = resolve_project_root(tmp.path()).expect_err("unrelated");
    let msg = err.to_string();
    assert!(msg.contains("PROOF_PROJECT_ROOT_UNRESOLVED"), "got: {msg}");
}

#[test]
fn buildkite_preflights_defaults_to_native_required_proof() {
    let proof: ProjectProofConfig = toml::from_str("").expect("legacy proof section");
    assert!(!proof.validation_buildkite_preflights);
    assert!(!ProjectProofConfig::default().validation_buildkite_preflights);

    let project: crate::cli::DecapodProjectConfig =
        toml::from_str(SAMPLE_CONFIG).expect("legacy project config");
    assert!(!project.proof.validation_buildkite_preflights);
    assert!(project.proof.commands[0].required);
    let without_proof = SAMPLE_CONFIG.split("[proof]").next().unwrap();
    let project: crate::cli::DecapodProjectConfig =
        toml::from_str(without_proof).expect("project without proof section");
    assert!(!project.proof.validation_buildkite_preflights);
}

#[test]
fn buildkite_preflights_runtime_loading_preserves_required_commands() {
    for enabled in [false, true] {
        let tmp = tempdir().expect("tempdir");
        let body = SAMPLE_CONFIG.replace(
            "[proof]",
            &format!("[proof]\nvalidation_buildkite_preflights = {enabled}"),
        );
        write_project_with_config(&tmp, &body);
        let project = crate::cli::DecapodProjectConfig::load(tmp.path()).expect("runtime config");
        assert_eq!(project.proof.validation_buildkite_preflights, enabled);
        let resolved = resolve_proof_config(tmp.path()).expect("proof commands");
        assert_eq!(resolved.config.proof.len(), 1);
        assert!(resolved.config.proof[0].required);
        assert_eq!(resolved.config.proof[0].args, ["test", "--lib"]);
        let serialized = toml::to_string(&project).expect("serialize config");
        let roundtrip: crate::cli::DecapodProjectConfig =
            toml::from_str(&serialized).expect("reload config");
        assert_eq!(roundtrip.proof.validation_buildkite_preflights, enabled);
    }
}

#[test]
fn buildkite_preflights_is_valid_without_project_commands() {
    let proof: ProjectProofConfig =
        toml::from_str("validation_buildkite_preflights = true").expect("provider config");
    assert!(proof.validation_buildkite_preflights);
    assert!(proof.commands.is_empty());
}

#[test]
fn buildkite_preflights_rejects_non_boolean_config_values() {
    for value in ["\"false\"", "1", "[]"] {
        let config = format!("validation_buildkite_preflights = {value}");
        assert!(toml::from_str::<ProjectProofConfig>(&config).is_err());
    }
}

#[test]
fn proof_agent_schema_describes_both_required_proof_providers() {
    let schema = schema();
    let field = schema["config_schema"]["proof"]["validation_buildkite_preflights"]
        .as_str()
        .expect("agent schema provider field");
    assert!(field.contains("default: false"));
    assert!(field.contains("native Decapod full required proof"));
    assert!(field.contains("Buildkite temporary-snapshot full required proof"));
    assert!(field.contains("neither disables proof"));

    let gha_field = schema["config_schema"]["proof"]["validation_github_actions_preflights"]
        .as_str()
        .expect("agent schema github actions provider field");
    assert!(gha_field.contains("default: false"));
    assert!(gha_field.contains("GitHub Actions"));
    assert!(gha_field.contains("independently accepted"));
    assert!(gha_field.contains("mutually exclusive with Buildkite"));
}

#[test]
fn executing_empty_proof_plan_fails_before_storage_or_success_events() {
    let tmp = tempdir().unwrap();
    let config = format!(
        "{}[proof]\ncommands = []\n",
        SAMPLE_CONFIG.split("[proof]").next().unwrap()
    );
    write_project_with_config(&tmp, &config);
    let root = tmp.path().join(".decapod/data");
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: root.clone(),
    };
    let error = run_proofs(&store, tmp.path(), "empty-proof-regression").unwrap_err();
    assert!(error.to_string().contains("PROOF_PLAN_EMPTY"), "{error}");
    assert_eq!(
        fs::read_dir(root).unwrap().count(),
        0,
        "no proof or health event may be manufactured"
    );
}

fn write_shell_proof_config(tmp: &tempfile::TempDir, name: &str, script: &str, required: bool) {
    let body = format!(
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]
backend = "local"

[proof]
[[proof.commands]]
name = "{name}"
command = "sh"
args = ["-c", "{script}"]
required = {required}
description = "regression check"
"#
    );
    write_project_with_config(tmp, &body);
}

#[test]
fn issue_2196_claim_sync_distinguishes_duplicate_conflict_invalid_and_storage_failure() {
    let tmp = tempdir().unwrap();
    write_shell_proof_config(&tmp, "unit-check", "exit 0", true);
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: tmp.path().join(".decapod/data"),
    };
    health::initialize_health_db(&store.root).unwrap();
    crate::plugins::policy::initialize_policy_db(&store.root).unwrap();

    // First run creates claim; second identical run is an idempotent duplicate.
    let first = run_proofs(&store, tmp.path(), "agent-2196").unwrap();
    assert!(first.all_passed);
    assert!(first.evidence_complete);
    let second = run_proofs(&store, tmp.path(), "agent-2196").unwrap();
    assert!(second.all_passed);
    assert!(second.evidence_complete);

    // Mismatched provenance/kind on the same claim ID must fail closed with PROOF_CLAIM_CONFLICT.
    write_shell_proof_config(&tmp, "unit-check", "exit 0", false);
    let conflict = run_proofs(&store, tmp.path(), "agent-2196").unwrap_err();
    assert!(
        conflict.to_string().contains("PROOF_CLAIM_CONFLICT"),
        "expected PROOF_CLAIM_CONFLICT, got: {conflict}"
    );
    assert_eq!(
        classify_persistence_error(&conflict),
        ProofPersistenceFailureKind::ClaimConflict
    );

    // Restoring required=true matches existing claim; injecting a trigger on claims surfaces storage failure.
    write_shell_proof_config(&tmp, "new-check", "exit 0", true);
    let db_path = health::health_db_path(&store.root);
    let conn = crate::core::db::Connection::open(&db_path).unwrap();
    conn.execute(
        "CREATE TRIGGER reject_claims BEFORE INSERT ON claims BEGIN SELECT RAISE(ABORT, 'injected_claim_insert_failure'); END",
        [],
    )
    .unwrap();
    drop(conn);
    let storage_err = run_proofs(&store, tmp.path(), "agent-2196").unwrap_err();
    assert!(
        storage_err
            .to_string()
            .contains("injected_claim_insert_failure"),
        "expected storage trigger error, got: {storage_err}"
    );
    assert_eq!(
        classify_persistence_error(&storage_err),
        ProofPersistenceFailureKind::StorageConstraintOrTrigger
    );
}

#[test]
fn issue_2196_unrecorded_pass_and_fail_block_stale_pass_and_reconcile_without_rerunning() {
    use crate::core::obligation;

    let tmp = tempdir().unwrap();
    let counter_path = tmp.path().join("exec.count");
    let exit_code_path = tmp.path().join("exit.code");
    fs::write(&counter_path, "").unwrap();
    fs::write(&exit_code_path, "0").unwrap();
    let script = format!(
        "echo x >> '{}' && exit $(cat '{}')",
        counter_path.display(),
        exit_code_path.display()
    );
    write_shell_proof_config(&tmp, "gate-check", &script, true);
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: tmp.path().join(".decapod/data"),
    };
    health::initialize_health_db(&store.root).unwrap();
    obligation::initialize_obligation_db(&store.root).unwrap();
    crate::plugins::policy::initialize_policy_db(&store.root).unwrap();

    // 1. Baseline healthy pass recorded durably -> VERIFIED & obligation proofs_satisfied=true.
    let baseline = run_proofs(&store, tmp.path(), "agent-2196").unwrap();
    assert!(baseline.all_passed);
    assert!(baseline.evidence_complete);
    assert_eq!(baseline.unrecorded, 0);
    assert_eq!(
        baseline.results[0].evidence_status,
        ProofEvidenceStatus::Recorded
    );
    let baseline_op = baseline.results[0].operation_id.clone();
    assert_eq!(
        baseline.results[0].journal_event_id.as_deref(),
        Some(baseline_op.as_str())
    );
    assert_eq!(
        baseline.results[0].health_event_id.as_deref(),
        Some(baseline_op.as_str())
    );

    let obl_id =
        obligation::add_obligation(&store, "intent:2196", "high", "", "proof.gate-check").unwrap();
    obligation::complete_obligation(&store, &obl_id, "abc123").unwrap();
    let obl_ok = obligation::derive_obligation_status(&store, &obl_id).unwrap();
    assert!(obl_ok.proofs_satisfied);
    assert_eq!(obl_ok.derived_status, obligation::ObligationStatus::Met);
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        1
    );

    // 2. Inject failure on proof_events ONLY (verification journal remains writable).
    let db_path = health::health_db_path(&store.root);
    let conn = crate::core::db::Connection::open(&db_path).unwrap();
    conn.execute(
        "CREATE TRIGGER reject_proof_events BEFORE INSERT ON proof_events BEGIN SELECT RAISE(ABORT, 'injected_proof_events_failure'); END",
        [],
    )
    .unwrap();
    drop(conn);

    // 2a. Passing check with failed health persistence: preserves passed=true AND marks Unrecorded.
    let unrec_pass = run_proofs(&store, tmp.path(), "agent-2196").unwrap();
    assert_eq!(unrec_pass.passed, 1);
    assert_eq!(unrec_pass.failed, 0);
    assert_eq!(unrec_pass.unrecorded, 1);
    assert!(!unrec_pass.evidence_complete);
    assert!(!unrec_pass.all_passed);
    assert!(unrec_pass.results[0].passed);
    assert_eq!(
        unrec_pass.results[0].evidence_status,
        ProofEvidenceStatus::Unrecorded
    );
    assert!(unrec_pass.results[0].journal_event_id.is_some());
    assert!(unrec_pass.results[0].health_event_id.is_none());
    assert_eq!(
        unrec_pass.results[0].persistence_failure_kind,
        Some(ProofPersistenceFailureKind::StorageConstraintOrTrigger)
    );
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        2
    );

    // Stale prior pass MUST NOT satisfy health or obligation readiness!
    let (h_state, h_reason) = health::get_health(&store, "proof.gate-check").unwrap();
    assert_eq!(h_state, health::HealthState::ASSERTED);
    assert!(
        h_reason.contains("PROOF_OBSERVATION_UNRECORDED"),
        "{h_reason}"
    );
    let obl_blocked = obligation::derive_obligation_status(&store, &obl_id).unwrap();
    assert!(!obl_blocked.proofs_satisfied);
    assert_eq!(
        obl_blocked.derived_status,
        obligation::ObligationStatus::Open
    );

    // 2b. Failing check with failed health persistence: preserves passed=false AND marks Unrecorded.
    fs::write(&exit_code_path, "1").unwrap();
    let unrec_fail = run_proofs(&store, tmp.path(), "agent-2196").unwrap();
    assert_eq!(unrec_fail.passed, 0);
    assert_eq!(unrec_fail.failed, 1);
    assert_eq!(unrec_fail.unrecorded, 1);
    assert!(!unrec_fail.evidence_complete);
    assert!(!unrec_fail.all_passed);
    assert!(!unrec_fail.results[0].passed);
    assert_eq!(unrec_fail.results[0].exit_code, 1);
    assert_eq!(
        unrec_fail.results[0].evidence_status,
        ProofEvidenceStatus::Unrecorded
    );
    assert!(unrec_fail.results[0].journal_event_id.is_some());
    assert!(unrec_fail.results[0].health_event_id.is_none());
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3
    );

    // Stale prior pass STILL blocked.
    let obl_still_blocked = obligation::derive_obligation_status(&store, &obl_id).unwrap();
    assert!(!obl_still_blocked.proofs_satisfied);

    // 3. Remove injected fault and simulate restart recovery with a fresh Store instance.
    let conn = crate::core::db::Connection::open(&db_path).unwrap();
    conn.execute("DROP TRIGGER reject_proof_events", [])
        .unwrap();
    drop(conn);
    let restarted_store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: tmp.path().join(".decapod/data"),
    };

    let rec1 =
        reconcile_proof_observations(&restarted_store, tmp.path(), "agent-2196", None).unwrap();
    assert_eq!(rec1.total, 3);
    assert_eq!(rec1.reconciled, 2);
    assert_eq!(rec1.already_recorded, 1);
    assert_eq!(rec1.conflicts, 0);
    assert_eq!(rec1.failed, 0);
    // Reconcile MUST NOT rerun the proof command!
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3
    );

    // Now the newest reconciled observation (the fail) is authoritative -> CONTRADICTED!
    let (h_after, _) = health::get_health(&restarted_store, "proof.gate-check").unwrap();
    assert_eq!(h_after, health::HealthState::CONTRADICTED);
    let obl_after = obligation::derive_obligation_status(&restarted_store, &obl_id).unwrap();
    assert!(!obl_after.proofs_satisfied);

    // 4. Same-operation replay is idempotent (0 new records, 0 reruns).
    let rec2 =
        reconcile_proof_observations(&restarted_store, tmp.path(), "agent-2196", None).unwrap();
    assert_eq!(rec2.reconciled, 0);
    assert_eq!(rec2.already_recorded, 3);
    assert_eq!(rec2.conflicts, 0);
    assert_eq!(rec2.failed, 0);
    assert_eq!(
        fs::read_to_string(&counter_path).unwrap().lines().count(),
        3
    );

    // 5. Conflicting payload on the same operation_id fails closed with PROOF_OBSERVATION_CONFLICT.
    let conflict_input = health::ObservedProofRecordInput {
        operation_id: &baseline_op,
        actor_id: "agent-2196",
        claim_id: "proof.gate-check",
        ts: &baseline.ts,
        surface: &format!("sh -c {script}"),
        result: "fail", // conflicts with recorded "pass"
        sla_seconds: 86400,
        provenance: "observed_execution",
        scope: None,
        task_id: None,
        commit_sha: baseline.results[0].candidate_sha.as_deref(),
        proof_definition_digest: Some(&baseline.results[0].proof_definition_digest),
        authority: Some(PROOF_CONFIG_AUTHORITY),
    };
    let conflict_err =
        health::record_observed_proof_with_operation_id(&restarted_store, &conflict_input)
            .unwrap_err();
    assert!(
        conflict_err
            .to_string()
            .contains("PROOF_OBSERVATION_CONFLICT"),
        "{conflict_err}"
    );
}

#[test]
fn issue_2196_cloud_backend_fails_closed_without_local_sqlite_fallback() {
    let tmp = tempdir().unwrap();
    let body = r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]
backend = "cloud"

[proof]
[[proof.commands]]
name = "cloud-check"
command = "true"
required = true
"#;
    write_project_with_config(&tmp, body);
    let data_root = tmp.path().join(".decapod/data");
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: data_root.clone(),
    };
    let run_err = run_proofs(&store, tmp.path(), "agent-2196").unwrap_err();
    assert!(
        run_err.to_string().contains("CLOUD_BACKEND_UNAVAILABLE"),
        "{run_err}"
    );
    let rec_err = reconcile_proof_observations(&store, tmp.path(), "agent-2196", None).unwrap_err();
    assert!(
        rec_err.to_string().contains("CLOUD_BACKEND_UNAVAILABLE"),
        "{rec_err}"
    );
    assert!(
        !data_root.join(crate::core::schemas::LOCAL_DB_NAME).exists(),
        "Cloud fail-closed must never create local SQLite"
    );
}

#[test]
fn issue_2196_scope_policy_denial_and_rpc_unknown_outcome_classification() {
    let tmp = tempdir().unwrap();
    write_shell_proof_config(&tmp, "policy-check", "exit 0", true);
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: tmp.path().join(".decapod/data"),
    };
    health::initialize_health_db(&store.root).unwrap();
    crate::plugins::policy::initialize_policy_db(&store.root).unwrap();

    // Configure zone 'control.mutate' to require trust 'core' so a basic actor receives
    // PolicyDenied on broker-mediated claim sync and health observation writes.
    let db_path = health::health_db_path(&store.root);
    let conn = crate::core::db::Connection::open(&db_path).unwrap();
    conn.execute(crate::core::schemas::TODO_DB_SCHEMA_RISK_ZONES, [])
        .unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO risk_zones(id, zone_name, description, required_trust_level, requires_approval, created_at)
         VALUES('rz-control-deny', 'control.mutate', 'deny basic health writes', 'core', 0, '1000Z')",
        [],
    )
    .unwrap();
    drop(conn);

    // 1. Claim sync fails closed with PolicyDenied -> ScopeOrPolicyDenied.
    let err = run_proofs(&store, tmp.path(), "agent-2196").unwrap_err();
    assert!(matches!(err, DecapodError::PolicyDenied(_)), "{err}");
    assert_eq!(
        classify_persistence_error(&err),
        ProofPersistenceFailureKind::ScopeOrPolicyDenied
    );

    // 2. Direct health observation write also fails closed with PolicyDenied -> ScopeOrPolicyDenied.
    let now = crate::core::time::now_epoch_z();
    let obs_err = health::record_observed_proof_with_operation_id(
        &store,
        &health::ObservedProofRecordInput {
            operation_id: "op-policy-denied-1",
            actor_id: "agent-2196",
            claim_id: "proof.policy-check",
            ts: &now,
            surface: "sh -c exit 0",
            result: "pass",
            sla_seconds: 3600,
            provenance: "observed_execution",
            scope: None,
            task_id: None,
            commit_sha: None,
            proof_definition_digest: None,
            authority: Some(PROOF_CONFIG_AUTHORITY),
        },
    )
    .unwrap_err();
    assert!(
        matches!(obs_err, DecapodError::PolicyDenied(_)),
        "{obs_err}"
    );
    assert_eq!(
        classify_persistence_error(&obs_err),
        ProofPersistenceFailureKind::ScopeOrPolicyDenied
    );

    // RPC error taxonomy classifies PROOF_OBSERVATION_UNRECORDED and CLOUD_OUTCOME_UNKNOWN as UnknownOutcome.
    let recovery = crate::core::rpc::derive_failure_recovery(
        "validate.run",
        "PROOF_OBSERVATION_UNRECORDED",
        "PROOF_OBSERVATION_UNRECORDED: executed proof observation was not recorded",
        None,
        &[],
    );
    assert_eq!(recovery.failure_class, "unknown_outcome_readback_required");
    assert_eq!(recovery.recovery_mode, "readback_before_retry");

    let cloud_recovery = crate::core::rpc::derive_failure_recovery(
        "cloud.orgs",
        "CLOUD_OUTCOME_UNKNOWN",
        "CLOUD_OUTCOME_UNKNOWN: ambiguous post-send outcome",
        None,
        &[],
    );
    assert_eq!(
        cloud_recovery.failure_class,
        "unknown_outcome_readback_required"
    );

    // Verify lock/contention and IO error classification.
    assert_eq!(
        classify_persistence_error(&DecapodError::ValidationError(
            "storage_lock_timeout: database is locked".into()
        )),
        ProofPersistenceFailureKind::StorageLockOrContention
    );
    assert_eq!(
        classify_persistence_error(&DecapodError::IoError(std::io::Error::other(
            "disk i/o error"
        ))),
        ProofPersistenceFailureKind::StorageIo
    );
}
