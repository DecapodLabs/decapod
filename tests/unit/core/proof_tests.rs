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

<<<<<<< HEAD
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
||||||| 8fd6a0de1
=======
#[test]
fn verification_lane_capability_discovery_is_offline_and_preserves_unconfigured_repos() {
    use crate::core::deterministic_verification::{
        ANNEAL_PINNED_REVISION, TEAR_PINNED_REVISION, VerificationAssuranceClass,
        VerificationProviderId, discover_verification_providers,
    };

    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    // Offline discovery on an unconfigured repo performs zero network/install and
    // leaves ordinary proof resolution untouched.
    let report = discover_verification_providers(None, Some("macos-aarch64"));
    assert!(!report.lane_enabled);
    assert_eq!(report.ordinary_validate_impact, "none");
    assert!(!report.network_install_performed);
    assert!(!report.requires_new_database);
    assert!(!report.requires_background_daemon);
    assert!(!report.grants_validation_or_release_readiness);
    assert_eq!(report.providers.len(), 2);

    let anneal = report
        .providers
        .iter()
        .find(|p| p.provider_id == VerificationProviderId::Anneal)
        .expect("anneal descriptor");
    assert_eq!(anneal.pinned_revision, ANNEAL_PINNED_REVISION);
    assert_eq!(
        anneal.primary_positive_assurance_class,
        VerificationAssuranceClass::MachineCheckedTheorem
    );
    assert!(!anneal.available_for_execution);
    assert!(!anneal.platform_supported);

    let tear = report
        .providers
        .iter()
        .find(|p| p.provider_id == VerificationProviderId::Tear)
        .expect("tear descriptor");
    assert_eq!(tear.pinned_revision, TEAR_PINNED_REVISION);
    assert_eq!(
        tear.primary_positive_assurance_class,
        VerificationAssuranceClass::BoundedDeterministicExploration
    );
    assert!(!tear.available_for_execution);

    // Ordinary proof config resolution remains 100% unchanged.
    let resolved = resolve_proof_config(tmp.path()).expect("ordinary proof config unaffected");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "lint");
}

#[test]
fn verification_lane_enforces_strict_orthogonality_and_dependency_invalidation() {
    use crate::core::deterministic_verification::{
        AcceptedProofObligationRequirement, CurrentVerificationContext, DeterminismBoundary,
        ExplorationBudget, PinnedProviderBinary, ResourceCeiling, ReviewAuditStatus,
        VERIFICATION_LANE_SCHEMA, VerificationAssuranceClass, VerificationExecutionEnvironment,
        VerificationInputDigests, VerificationLaneConfig, VerificationObligation,
        VerificationProviderId, VerificationRunnerObservation, VerificationScopeKind,
        VerificationSubjectBinding, compute_verification_runner_attestation,
        consume_verification_evidence_for_obligation, evaluate_verification_applicability,
        evaluate_verification_run,
    };
    use std::collections::BTreeMap;

    let exe_sha = "sha256_pinned_tear_bin";
    let cfg = VerificationLaneConfig {
        enabled: true,
        providers: vec![PinnedProviderBinary {
            provider: VerificationProviderId::Tear,
            pinned_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
            checker_version: "tear-0.1.0".to_string(),
            executable_path: "/opt/verified/tear".to_string(),
            executable_sha256: exe_sha.to_string(),
            lockfile_sha256: Some("lock_sha256".to_string()),
            allowed_flags: vec!["--deterministic".to_string()],
            supported_platforms: vec!["linux-x86_64".to_string()],
            license_reviewed: true,
            supply_chain_reviewed: true,
            tcb_audit_status: ReviewAuditStatus::PendingIndependentReview,
            spec_review_status: ReviewAuditStatus::PendingIndependentReview,
        }],
        resource_ceiling: ResourceCeiling::default(),
        allow_network_install: false,
        allow_production_credentials: false,
    };

    let budget = ExplorationBudget {
        max_steps: 512,
        max_schedules: 64,
        max_depth: 16,
        seed_count: 16,
        observed_states_explored: 300,
        observed_transitions_covered: 40,
        observed_branches_covered: Some(22),
        minimum_required_steps: Some(512),
        minimum_required_schedules: Some(64),
    };
    let inputs = VerificationInputDigests {
        model_digest: "model_v1".to_string(),
        fixture_digest: Some("fixture_v1".to_string()),
        config_digest: "cfg_v1".to_string(),
        schedule_digest: Some("sched_v1".to_string()),
        additional_digests: BTreeMap::new(),
    };
    let obligation = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "ob_orthogonality_2380".to_string(),
        property_name: "lease_fencing_bounded_safety".to_string(),
        provider: VerificationProviderId::Tear,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
            tree_sha: "tree_v1".to_string(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "issue:2380".to_string(),
            specification_revision: "spec_v1".to_string(),
            property_digest: "prop_v1".to_string(),
            declared_scope: "src/decapod/core/todo.rs::claim_task_with_lease".to_string(),
            scope_kind: VerificationScopeKind::BoundedStateMachineExploration,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
        expected_checker_version: "tear-0.1.0".to_string(),
        expected_toolchain_digest: "tc_v1".to_string(),
        input_digests: inputs.clone(),
        determinism_boundary: DeterminismBoundary::default(),
        exploration_budget: Some(budget.clone()),
        assumptions: vec!["discrete_logical_clock".to_string()],
        limitations: vec![],
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    let att = compute_verification_runner_attestation(
        &obligation.obligation_id,
        VerificationProviderId::Tear,
        &obligation.expected_provider_revision,
        exe_sha,
        &obligation.expected_toolchain_digest,
        &obligation.subject.property_digest,
        &inputs,
        0,
        false,
        &[],
        "tear: 300 states explored, 0 counterexamples",
        "",
    );
    let obs = VerificationRunnerObservation {
        provider: VerificationProviderId::Tear,
        provider_revision: obligation.expected_provider_revision.clone(),
        checker_version: "tear-0.1.0".to_string(),
        observed_executable_sha256: exe_sha.to_string(),
        observed_toolchain_digest: "tc_v1".to_string(),
        observed_property_digest: "prop_v1".to_string(),
        observed_input_digests: inputs,
        execution_environment: VerificationExecutionEnvironment {
            platform: "linux-x86_64".to_string(),
            isolation_boundary: "rootless_oci_container".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest: "tc_v1".to_string(),
        },
        exit_code: 0,
        timed_out: false,
        resource_ceiling_exceeded: false,
        sandbox_unavailable: false,
        unsupported_reason: None,
        counterexample_found: false,
        counterexample_trace: vec![],
        counterexample_seed: None,
        stdout: "tear: 300 states explored, 0 counterexamples".to_string(),
        stderr: String::new(),
        runtime_ms: 85,
        memory_mib: 128,
        output_bytes: 512,
        observed_budget: Some(budget),
        produced_by_trusted_runner: true,
        runner_attestation_sha256: att,
        evidence_refs: vec!["artifact://tear/run-1".to_string()],
        vacuous_or_admitted_hole_detected: false,
    };

    let record = evaluate_verification_run(Some(&cfg), &obligation, Some(&obs), "200Z");
    assert_eq!(
        record.assurance_class,
        VerificationAssuranceClass::BoundedDeterministicExploration
    );
    assert!(!record.grants_validation_or_release_readiness);

    let current = CurrentVerificationContext {
        repository_id: "DecapodLabs/decapod".to_string(),
        commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
        tree_sha: "tree_v1".to_string(),
        property_digest: "prop_v1".to_string(),
        model_digest: "model_v1".to_string(),
        config_digest: "cfg_v1".to_string(),
        toolchain_digest: "tc_v1".to_string(),
        provider_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
        custody_revoked: false,
    };

    // 1. Explicitly accepted obligation requiring BoundedDeterministicExploration succeeds
    //    WITHOUT granting validation or release readiness.
    let accepted_bounded = AcceptedProofObligationRequirement {
        obligation_id: "ob_orthogonality_2380".to_string(),
        explicitly_accepted: true,
        required_assurance_classes: vec![
            VerificationAssuranceClass::BoundedDeterministicExploration,
        ],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let ok = consume_verification_evidence_for_obligation(&record, &current, &accepted_bounded);
    assert!(ok.satisfied);
    assert!(!ok.grants_validation_or_release_readiness);
    assert!(!ok.validate_pass_implies_verification);
    assert!(ok.ordinary_validate_unchanged);

    // 2. Bounded exploration NEVER satisfies an obligation requiring MachineCheckedTheorem.
    let accepted_theorem = AcceptedProofObligationRequirement {
        obligation_id: "ob_orthogonality_2380".to_string(),
        explicitly_accepted: true,
        required_assurance_classes: vec![VerificationAssuranceClass::MachineCheckedTheorem],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let mismatch =
        consume_verification_evidence_for_obligation(&record, &current, &accepted_theorem);
    assert!(!mismatch.satisfied);
    assert!(
        mismatch
            .rejection_reasons
            .iter()
            .any(|r| r.contains("ASSURANCE_CLASS_MISMATCH"))
    );

    // 3. Unaccepted obligation never auto-consumes verifier output.
    let mut unaccepted = accepted_bounded.clone();
    unaccepted.explicitly_accepted = false;
    let denied = consume_verification_evidence_for_obligation(&record, &current, &unaccepted);
    assert!(!denied.satisfied);

    // 4. Changing any dependency (tree, property, model, toolchain, provider, or custody)
    //    invalidates applicability to StaleOrInapplicable and preserves historical record.
    for (label, mutate) in [
        (
            "TREE_SHA_CHANGED",
            (|c: &mut CurrentVerificationContext| c.tree_sha = "tree_v2".to_string())
                as fn(&mut CurrentVerificationContext),
        ),
        (
            "PROPERTY_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.property_digest = "prop_v2".to_string(),
        ),
        (
            "MODEL_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.model_digest = "model_v2".to_string(),
        ),
        (
            "TOOLCHAIN_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.toolchain_digest = "tc_v2".to_string(),
        ),
        (
            "PROVIDER_REVISION_CHANGED",
            |c: &mut CurrentVerificationContext| c.provider_revision = "deadbeef".to_string(),
        ),
        ("CUSTODY_REVOKED", |c: &mut CurrentVerificationContext| {
            c.custody_revoked = true
        }),
    ] {
        let mut drifted = current.clone();
        mutate(&mut drifted);
        let app = evaluate_verification_applicability(&record, &drifted);
        assert!(!app.applicable, "expected drift for {label}");
        assert_eq!(
            app.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        assert!(app.historical_record_preserved);
        assert!(app.invalidation_reasons.contains(&label.to_string()));

        let consumed =
            consume_verification_evidence_for_obligation(&record, &drifted, &accepted_bounded);
        assert!(!consumed.satisfied);
        assert!(consumed.retained_finding.is_some());
    }
}

#[test]
fn formal_obligation_1907_bridge_preserves_taxonomy_boundaries() {
    use crate::core::deterministic_verification::{
        VerificationAssuranceClass, bridge_formal_obligation_verdict,
    };
    use crate::core::formal_obligations::{
        FORMAL_OBLIGATION_SCHEMA, FORMAL_VERDICT_SCHEMA, FormalCheckerKind, FormalClaimScope,
        FormalObligationRecord, FormalVerificationResult, FormalVerificationStatus,
    };

    let rec = FormalObligationRecord {
        schema: FORMAL_OBLIGATION_SCHEMA.to_string(),
        obligation_id: "ob_1907".to_string(),
        property_name: "conservation".to_string(),
        scope: FormalClaimScope::ModelOnly,
        checker_kind: FormalCheckerKind::Lean,
        checker_version: "4.16".to_string(),
        checker_executable_sha256: "sha".to_string(),
        checker_flags: vec![],
        model_source_path: "model.lean".to_string(),
        model_source_sha256: "msha".to_string(),
        proof_source_path: "proof.lean".to_string(),
        proof_source_sha256: "psha".to_string(),
        declared_assumptions: vec![],
        declared_imports: vec![],
        repository_id: "DecapodLabs/decapod".to_string(),
        task_id: "t1".to_string(),
        source_commit: "8fd6a0de1".to_string(),
        policy_digest: "p".to_string(),
        linking_argument: None,
    };

    let verified = FormalVerificationResult {
        schema: FORMAL_VERDICT_SCHEMA.to_string(),
        obligation_id: "ob_1907".to_string(),
        status: FormalVerificationStatus::VerifiedModelOnly,
        accepted_for_declared_assumptions_only: true,
        blanket_production_correctness_claimed: false,
        rejection_codes: vec![],
        details: vec![],
        runtime_ms: 10,
        storage_bytes: 100,
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &verified),
        VerificationAssuranceClass::MachineCheckedTheorem
    );

    let stale = FormalVerificationResult {
        status: FormalVerificationStatus::Stale,
        ..verified.clone()
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &stale),
        VerificationAssuranceClass::StaleOrInapplicable
    );

    let fabricated = FormalVerificationResult {
        status: FormalVerificationStatus::Rejected,
        rejection_codes: vec!["FABRICATED_TRANSCRIPT".to_string()],
        ..verified
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &fabricated),
        VerificationAssuranceClass::InfrastructureOrCheckerFailure
    );
}

#[test]
fn anneal_pilot_2381_controlled_seven_case_qualification_and_orthogonality() {
    use crate::core::anneal_pilot::{
        ANNEAL_PINNED_COMMIT, ANNEAL_PINNED_VERSION, ANNEAL_SUPPORTED_TARGET,
        AnnealAssuranceDisposition, AnnealExecutionOrigin, AnnealRunnerAttestation,
        build_qualification_assessment, build_synthetic_valid_receipt_and_context,
        discover_anneal_capability, evaluate_anneal_receipt_evidence,
        inventory_pure_scalar_predicates, pilot_capacity_conservation_spec,
        run_synthetic_qualification_corpus, sha256_hex,
    };

    // 1. Verify pinned upstream metadata and #1907 code-connected pilot spec.
    let spec = pilot_capacity_conservation_spec();
    spec.verify_accepted_digest()
        .expect("pinned accepted spec digest must verify");
    assert!(!spec.spec_review_established);
    assert_eq!(
        spec.rust_symbol_path,
        "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
    );
    assert!(
        inventory_pure_scalar_predicates()
            .iter()
            .any(|e| e.selected_for_pilot && e.symbol_path == spec.rust_symbol_path)
    );

    // 2. Run the full 7-case synthetic qualification corpus and verify honesty flags.
    let report = run_synthetic_qualification_corpus();
    assert_eq!(report.upstream_metadata.pinned_commit, ANNEAL_PINNED_COMMIT);
    assert_eq!(
        report.upstream_metadata.pinned_version,
        ANNEAL_PINNED_VERSION
    );
    assert!(report.synthetic_fixtures_only);
    assert!(!report.live_lean_executed);
    assert!(report.pilot_conformance.all_passed);
    assert_eq!(report.cases.len(), 7);
    assert!(report.all_cases_passed, "{report:#?}");

    // 3. Verify orthogonality: even a CheckedTheoremConditional result NEVER grants
    //    decapod validate readiness or unconditional soundness, and ordinary proof
    //    config remains completely unaffected without Anneal configured.
    let (valid_json, valid_ctx) = build_synthetic_valid_receipt_and_context();
    let valid_bytes = serde_json::to_vec(&valid_json).expect("serialize");
    let valid_env = evaluate_anneal_receipt_evidence(&valid_bytes, &valid_ctx);
    assert_eq!(
        valid_env.disposition,
        AnnealAssuranceDisposition::CheckedTheoremConditional
    );
    assert_eq!(
        valid_env.execution_origin,
        AnnealExecutionOrigin::SyntheticQualificationFixture
    );
    assert!(!valid_env.tcb_audit_completed);
    assert!(!valid_env.review_surface_complete);
    assert!(!valid_env.grants_validation_readiness);
    assert!(!valid_env.unconditional_soundness_claimed);
    assert!(valid_env.advisory_only);

    // 4. Verify scope elevation (`require_crate_scope`) distinguishes UnitTheorem vs CrateTheorem.
    let mut crate_req_ctx = valid_ctx.clone();
    crate_req_ctx.require_crate_scope = true;
    let scoped_env = evaluate_anneal_receipt_evidence(&valid_bytes, &crate_req_ctx);
    assert_eq!(
        scoped_env.disposition,
        AnnealAssuranceDisposition::ScopedOrIncomplete
    );
    assert!(
        scoped_env
            .rejection_codes
            .iter()
            .any(|c| c == "SELECTED_UNIT_SCOPE_ONLY")
    );

    // 5. Verify tampered accepted_spec_digest fails closed as WeakenedOrVacuousSpec.
    let mut tampered_spec_ctx = valid_ctx.clone();
    tampered_spec_ctx
        .expected_property
        .postconditions
        .push("ensures(true)".to_string());
    let tampered_env = evaluate_anneal_receipt_evidence(&valid_bytes, &tampered_spec_ctx);
    assert_eq!(
        tampered_env.disposition,
        AnnealAssuranceDisposition::WeakenedOrVacuousSpec
    );

    // 6. Verify specification_manifest_sha256 drift invalidates as StaleOrInapplicable.
    let mut spec_drift_json = valid_json.clone();
    let drifted_sha = sha256_hex(b"drifted-spec-manifest");
    spec_drift_json["specification_manifest_sha256"] = serde_json::json!(drifted_sha);
    spec_drift_json["audit"]["bindings"]["specificationManifestSha256"] =
        serde_json::json!(drifted_sha);
    let drifted_bytes = serde_json::to_vec(&spec_drift_json).expect("serialize");
    let mut drifted_ctx = valid_ctx.clone();
    drifted_ctx.runner_attestation = Some(AnnealRunnerAttestation::signed_by_runner(
        &drifted_ctx.candidate_commit_sha,
        &drifted_ctx.expected_executable_sha256,
        &sha256_hex(&drifted_bytes),
        0,
    ));
    let drifted_env = evaluate_anneal_receipt_evidence(&drifted_bytes, &drifted_ctx);
    assert_eq!(
        drifted_env.disposition,
        AnnealAssuranceDisposition::StaleOrInapplicable
    );
    assert!(
        drifted_env
            .rejection_codes
            .iter()
            .any(|c| c == "SPECIFICATION_MANIFEST_DRIFT")
    );

    // 7. Verify macOS arm64 host fails closed honestly without fabricating receipts,
    //    and assessment keeps the pilot advisory/experimental.
    let macos_cap = discover_anneal_capability(None, "aarch64-apple-darwin");
    assert!(!macos_cap.available);
    assert!(!macos_cap.host_supported);
    let linux_unconfigured = discover_anneal_capability(None, ANNEAL_SUPPORTED_TARGET);
    assert!(!linux_unconfigured.available);
    assert!(linux_unconfigured.host_supported);

    let assessment = build_qualification_assessment();
    assert_eq!(assessment.recommendation, "advisory_experimental_only");
    assert!(!assessment.promote_beyond_experimental);
    assert!(!assessment.live_linux_x86_64_execution_completed);
}

#[test]
fn unified_2380_common_typed_evidence_non_conflation_drift_and_orthogonality() {
    use crate::core::anneal_pilot::build_synthetic_valid_receipt_and_context;
    use crate::core::deterministic_verification::{
        ANNEAL_PINNED_REVISION, AcceptedProofObligationRequirement, CurrentVerificationContext,
        DeterminismBoundary, ProviderRunInput, ResourceCeiling, ReviewAuditStatus,
        TEAR_PINNED_REVISION, VERIFICATION_LANE_SCHEMA, VerificationAssuranceClass,
        VerificationInputDigests, VerificationInspectFilter, VerificationObligation,
        VerificationProviderId, VerificationScopeKind, VerificationSubjectBinding,
        consume_verification_evidence_for_obligation, discover_verification_providers,
        evaluate_verification_applicability, inspect_verification_evidence,
        run_verification_obligation_with_provider,
    };
    use crate::core::tear_pilot::{TearExplorationConfig, compute_custody_model_digest};
    use std::collections::BTreeMap;

    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    let store_root = tmp.path().join(".decapod/data");
    std::fs::create_dir_all(&store_root).expect("store dir");

    // 1. Live provider discovery probes both real adapters without touching ordinary proof config.
    let caps = discover_verification_providers(None, Some("macos-aarch64"));
    assert!(!caps.lane_enabled);
    assert_eq!(caps.ordinary_validate_impact, "none");
    assert!(!caps.grants_validation_or_release_readiness);
    for desc in &caps.providers {
        let probe = desc.provider_probe.as_ref().expect("live adapter probe");
        assert!(!probe.pinned_commit.is_empty());
        assert!(!probe.reason.is_empty());
    }

    // 2. Run live Anneal Receipt v3 adjudication and live Tear bounded exploration side-by-side
    //    and persist both into canonical `.decapod/data/decapod.db` (`events::VERIFICATION`).
    let (anneal_receipt_val, anneal_ctx) = build_synthetic_valid_receipt_and_context();
    let anneal_receipt_json = serde_json::to_string(&anneal_receipt_val).expect("receipt json");
    let commit_sha = anneal_ctx.candidate_commit_sha.clone();
    let tree_sha = anneal_ctx
        .expected_capture_sha256
        .clone()
        .expect("capture sha");

    let anneal_ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "obl-unified-anneal-conservation".to_string(),
        property_name: "capacity_conservation_holds".to_string(),
        provider: VerificationProviderId::Anneal,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: Some(tree_sha.clone()),
            accepted_intent_ref: "intent:2380-unified".to_string(),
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
            config_digest: "cfg_unified_anneal_v1".to_string(),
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
    let anneal_rec = run_verification_obligation_with_provider(
        &store_root,
        None,
        &anneal_ob,
        None,
        Some(&ProviderRunInput::AnnealReceiptV3 {
            receipt_json: anneal_receipt_json,
            context: Box::new(anneal_ctx),
        }),
        true,
    )
    .expect("persist live anneal evidence");

    let mut tear_cfg = TearExplorationConfig::canonical_custody_pilot(&commit_sha, 19);
    tear_cfg.bounds.max_schedules = 2;
    tear_cfg.bounds.max_steps_per_schedule = 6;
    let tear_model_digest = compute_custody_model_digest();
    let tear_ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "obl-unified-tear-custody".to_string(),
        property_name: "repository_local_custody_invariants".to_string(),
        provider: VerificationProviderId::Tear,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: commit_sha.clone(),
            tree_sha: tree_sha.clone(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "intent:2380-unified".to_string(),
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
            model_digest: tear_model_digest,
            fixture_digest: None,
            config_digest: "cfg_unified_tear_v1".to_string(),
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
    let tear_rec = run_verification_obligation_with_provider(
        &store_root,
        None,
        &tear_ob,
        None,
        Some(&ProviderRunInput::TearCustody {
            config: Box::new(tear_cfg),
        }),
        true,
    )
    .expect("persist live tear evidence");

    // 3. Strict assurance non-conflation side-by-side in `.decapod/data/decapod.db`.
    let inspected =
        inspect_verification_evidence(&store_root, &VerificationInspectFilter::default(), None)
            .expect("inspect both records");
    assert_eq!(inspected.total_matched, 2);
    assert!(!inspected.grants_validation_or_release_readiness);

    let stored_anneal = &inspected
        .records
        .iter()
        .find(|e| e.record.evidence_id == anneal_rec.evidence_id)
        .expect("stored anneal")
        .record;
    let stored_tear = &inspected
        .records
        .iter()
        .find(|e| e.record.evidence_id == tear_rec.evidence_id)
        .expect("stored tear")
        .record;

    assert_eq!(
        stored_anneal.assurance_class,
        VerificationAssuranceClass::MachineCheckedTheorem
    );
    assert_eq!(
        stored_tear.assurance_class,
        VerificationAssuranceClass::BoundedDeterministicExploration
    );
    assert_ne!(stored_anneal.assurance_class, stored_tear.assurance_class);
    assert!(!stored_anneal.grants_validation_or_release_readiness);
    assert!(!stored_tear.grants_validation_or_release_readiness);
    assert_eq!(
        stored_anneal.tcb_audit_status,
        ReviewAuditStatus::Unreviewed
    );
    assert_eq!(
        stored_anneal.spec_review_status,
        ReviewAuditStatus::Unreviewed
    );
    assert!(stored_tear.exploration_budget.is_some());

    // 4. Unified applicability & drift invalidation across commit, tree, spec, model, toolchain.
    let anneal_current = CurrentVerificationContext {
        repository_id: stored_anneal.subject.repository_id.clone(),
        commit_sha: stored_anneal.subject.commit_sha.clone(),
        tree_sha: stored_anneal.subject.tree_sha.clone(),
        property_digest: stored_anneal.subject.property_digest.clone(),
        model_digest: stored_anneal.input_digests.model_digest.clone(),
        config_digest: stored_anneal.input_digests.config_digest.clone(),
        toolchain_digest: stored_anneal.toolchain_digest.clone(),
        provider_revision: stored_anneal.provider_revision.clone(),
        custody_revoked: false,
    };
    let tear_current = CurrentVerificationContext {
        repository_id: stored_tear.subject.repository_id.clone(),
        commit_sha: stored_tear.subject.commit_sha.clone(),
        tree_sha: stored_tear.subject.tree_sha.clone(),
        property_digest: stored_tear.subject.property_digest.clone(),
        model_digest: stored_tear.input_digests.model_digest.clone(),
        config_digest: stored_tear.input_digests.config_digest.clone(),
        toolchain_digest: stored_tear.toolchain_digest.clone(),
        provider_revision: stored_tear.provider_revision.clone(),
        custody_revoked: false,
    };

    assert!(evaluate_verification_applicability(stored_anneal, &anneal_current).applicable);
    assert!(evaluate_verification_applicability(stored_tear, &tear_current).applicable);

    let anneal_req = AcceptedProofObligationRequirement {
        obligation_id: stored_anneal.obligation_id.clone(),
        explicitly_accepted: true,
        required_assurance_classes: vec![VerificationAssuranceClass::MachineCheckedTheorem],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let tear_req = AcceptedProofObligationRequirement {
        obligation_id: stored_tear.obligation_id.clone(),
        explicitly_accepted: true,
        required_assurance_classes: vec![
            VerificationAssuranceClass::BoundedDeterministicExploration,
        ],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };

    // Matching contexts satisfy their own accepted obligation without granting validate/release readiness.
    let anneal_ok =
        consume_verification_evidence_for_obligation(stored_anneal, &anneal_current, &anneal_req);
    assert!(anneal_ok.satisfied);
    assert!(!anneal_ok.grants_validation_or_release_readiness);
    assert!(anneal_ok.ordinary_validate_unchanged);

    let tear_ok =
        consume_verification_evidence_for_obligation(stored_tear, &tear_current, &tear_req);
    assert!(tear_ok.satisfied);
    assert!(!tear_ok.grants_validation_or_release_readiness);

    // Tear bounded exploration NEVER satisfies a theorem-requiring obligation.
    let tear_as_theorem = AcceptedProofObligationRequirement {
        obligation_id: stored_tear.obligation_id.clone(),
        explicitly_accepted: true,
        required_assurance_classes: vec![VerificationAssuranceClass::MachineCheckedTheorem],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let tear_rejected =
        consume_verification_evidence_for_obligation(stored_tear, &tear_current, &tear_as_theorem);
    assert!(!tear_rejected.satisfied);

    // Every drift dimension (commit, tree, spec/property, model, toolchain) invalidates BOTH
    // Anneal and Tear identically to StaleOrInapplicable and is refused by obligation consumption.
    for (label, mutate) in [
        (
            "commit",
            (|c: &mut CurrentVerificationContext| c.commit_sha = "drifted_commit".to_string())
                as fn(&mut CurrentVerificationContext),
        ),
        ("tree", |c| c.tree_sha = "drifted_tree".to_string()),
        ("spec", |c| c.property_digest = "drifted_spec".to_string()),
        ("model", |c| c.model_digest = "drifted_model".to_string()),
        ("toolchain", |c| {
            c.toolchain_digest = "drifted_toolchain".to_string()
        }),
    ] {
        let mut drifted_a = anneal_current.clone();
        mutate(&mut drifted_a);
        let app_a = evaluate_verification_applicability(stored_anneal, &drifted_a);
        assert!(!app_a.applicable, "anneal must invalidate on {label} drift");
        assert_eq!(
            app_a.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        let cons_a =
            consume_verification_evidence_for_obligation(stored_anneal, &drifted_a, &anneal_req);
        assert!(
            !cons_a.satisfied,
            "anneal consumption must refuse on {label} drift"
        );
        assert_eq!(
            cons_a.effective_assurance_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );

        let mut drifted_t = tear_current.clone();
        mutate(&mut drifted_t);
        let app_t = evaluate_verification_applicability(stored_tear, &drifted_t);
        assert!(!app_t.applicable, "tear must invalidate on {label} drift");
        assert_eq!(
            app_t.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        let cons_t =
            consume_verification_evidence_for_obligation(stored_tear, &drifted_t, &tear_req);
        assert!(
            !cons_t.satisfied,
            "tear consumption must refuse on {label} drift"
        );
        assert_eq!(
            cons_t.effective_assurance_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
    }

    // 5. Ordinary proof config resolution remains 100% unchanged on unconfigured repo.
    let resolved = resolve_proof_config(tmp.path()).expect("ordinary proof config unaffected");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "lint");
>>>>>>> origin/master
}
