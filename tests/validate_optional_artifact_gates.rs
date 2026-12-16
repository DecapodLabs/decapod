use decapod::core::context_capsule::{
    ContextCapsuleSnippet, ContextCapsuleSource, DeterministicContextCapsule,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn run_decapod(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    cmd.current_dir(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn combined_output(output: &std::process::Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn setup_repo() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(init.status.success(), "git init failed");

    let decapod_init = run_decapod(
        &dir,
        &[
            "init",
            "--force",
            "--product-summary",
            "Evidence Ledger records reviewable claims and their supporting artifacts.",
        ],
        &[],
    );
    assert!(
        decapod_init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&decapod_init.stderr)
    );

    let acquire = run_decapod(
        &dir,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", "unknown")],
    );
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );
    let stdout = String::from_utf8_lossy(&acquire.stdout);
    let password = stdout
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output");

    (tmp, dir, password)
}

fn valid_recursive_pass() -> serde_json::Value {
    serde_json::json!({
        "schema_version": "recursive-improvement-pass.v1",
        "id": "rip_01_valid",
        "observed_deficiency": "Generated acceptance evidence is documented but lacks a first-class proof adapter.",
        "parent_task_ref": "todo:cicd_01parent",
        "parent_spec_ref": "constitution.json#docs/ARCHITECTURE_OVERVIEW/Acceptance Proof Inputs",
        "constitutional_authority": "claim.proof.acceptance_evidence_input",
        "allowed_changes": ["constitution.json#plugins/VERIFY", "constitution.json#docs/ARCHITECTURE_OVERVIEW"],
        "forbidden_changes": ["core/", "src/core/validate.rs"],
        "touched_paths": ["plugins/VERIFY.md"],
        "proof_required": ["decapod validate", "cargo test --test validate_optional_artifact_gates"],
        "stop_condition": "Stop after one validation-backed patch or on the first failed proof gate.",
        "risk_level": "medium",
        "requires_user_approval": false,
        "user_approval_ref": null,
        "mutates_parent_intent": false,
        "expands_scope": false,
        "weakens_governance": false
    })
}

fn write_recursive_pass(dir: &Path, pass: serde_json::Value) {
    // Fixtures deliberately inject both valid and invalid recursive records;
    // production writers must use the governed control plane.
    let document = decapod::core::governance_document::load(dir)
        .expect("load governance")
        .expect("initialized governance");
    let mut value = serde_json::to_value(document).expect("serialize governance");
    value["recursive_passes"] = serde_json::json!({"rip_01_valid": pass});
    fs::write(
        dir.join(decapod::core::governance_document::GOVERNANCE_PATH),
        serde_json::to_vec_pretty(&value).expect("serialize fixture"),
    )
    .expect("write recursive-pass fixture");
}

fn validate_with_session(dir: &Path, password: &str) -> std::process::Output {
    run_decapod(
        dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    )
}

// Valid optional artifacts establish methodology prerequisites only.
fn project_check_with_session(dir: &Path, password: &str) -> std::process::Output {
    run_decapod(
        dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    )
}

#[test]
fn validate_stubs_are_non_blocking_when_artifacts_absent() {
    // An absent optional methodology artifact must not block the prerequisite stage.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();
    let validate = run_decapod(
        &dir,
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        validate.status.success(),
        "validate should pass with no optional phase-0 artifacts; stderr:\n{}",
        String::from_utf8_lossy(&validate.stderr)
    );
}

#[test]
fn validate_accepts_valid_recursive_improvement_pass() {
    // A valid recursive-improvement record satisfies its project prerequisite.
    // This prerequisite result is not full publication-readiness proof.

    let (_tmp, dir, password) = setup_repo();
    write_recursive_pass(&dir, valid_recursive_pass());

    let validate = project_check_with_session(&dir, &password);
    assert!(
        validate.status.success(),
        "validate should accept valid recursive pass; output:\n{}",
        combined_output(&validate)
    );
}

#[test]
fn validate_rejects_recursive_pass_without_authority() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["constitutional_authority"] = serde_json::json!("");
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass without authority"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("constitutional authority is required"),
        "expected authority failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_without_parent_task_or_spec() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["parent_task_ref"] = serde_json::json!(null);
    pass["parent_spec_ref"] = serde_json::json!("");
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass without parent lineage"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("parent task/spec reference is required"),
        "expected parent lineage failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_without_stop_condition() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["stop_condition"] = serde_json::json!("");
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass without stop condition"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("stop_condition is required"),
        "expected stop condition failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_with_vague_proof() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["proof_required"] = serde_json::json!(["looks clean"]);
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass with vague proof"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("proof_required must contain concrete proof gates"),
        "expected proof failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_that_expands_scope() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["expands_scope"] = serde_json::json!(true);
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass that expands scope"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("must not expand scope"),
        "expected scope failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_that_rewrites_parent_intent() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["mutates_parent_intent"] = serde_json::json!(true);
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass that mutates parent intent"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("must not mutate parent intent"),
        "expected parent intent failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_that_weakens_governance() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["weakens_governance"] = serde_json::json!(true);
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass weakening governance"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("must not weaken constitution"),
        "expected governance weakening failure, got:\n{output}"
    );
}

#[test]
fn validate_rejects_recursive_pass_touching_forbidden_paths() {
    let (_tmp, dir, password) = setup_repo();
    let mut pass = valid_recursive_pass();
    pass["touched_paths"] = serde_json::json!(["core/DECAPOD"]);
    write_recursive_pass(&dir, pass);

    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "validate should reject recursive pass touching forbidden paths"
    );
    let output = combined_output(&validate);
    assert!(
        output.contains("touched forbidden path"),
        "expected forbidden path failure, got:\n{output}"
    );
}

#[test]
fn validate_fails_on_invalid_workunit_manifest_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let workunits = dir.join(".decapod").join("data").join("workunits");
    fs::create_dir_all(&workunits).expect("create workunits dir");
    fs::write(workunits.join("test_BAD.json"), "{not-json").expect("write malformed workunit");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for malformed workunit"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("invalid workunit manifest"),
        "expected workunit parse failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_invalid_trajectory_artifact_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let path = dir.join(decapod::core::governance_document::GOVERNANCE_PATH);
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["sections"]["trajectory"] = serde_json::json!({"schema_version": "unsupported"});
    fs::write(&path, serde_json::to_vec_pretty(&value).unwrap())
        .expect("write malformed logical trajectory");

    let validate = run_decapod(
        &dir,
        &["validate", "--format", "json"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for malformed trajectory artifact"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("Unsupported trajectory schema"),
        "expected trajectory artifact parse failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_malformed_shared_governance_json() {
    let (_tmp, dir, password) = setup_repo();
    let path = dir.join(decapod::core::governance_document::GOVERNANCE_PATH);
    fs::write(&path, "{not-json").expect("write malformed governance fixture");
    let before = fs::read(&path).unwrap();
    let validate = validate_with_session(&dir, &password);
    assert!(
        !validate.status.success(),
        "malformed governance must fail closed"
    );
    let output = combined_output(&validate);
    assert!(output.contains("Invalid governance document"), "{output}");
    assert_eq!(
        fs::read(path).unwrap(),
        before,
        "validation must not overwrite corrupted evidence"
    );
}

#[test]
fn validate_fails_on_verified_workunit_missing_passing_proofs() {
    let (_tmp, dir, password) = setup_repo();
    let workunits = dir.join(".decapod").join("data").join("workunits");
    fs::create_dir_all(&workunits).expect("create workunits dir");
    fs::write(
        workunits.join("test_BAD_VERIFIED.json"),
        r#"{
  "task_id": "test_BAD_VERIFIED",
  "intent_ref": "intent://bad",
  "spec_refs": [],
  "state_refs": [],
  "proof_plan": ["validate_passes"],
  "proof_results": [],
  "status": "VERIFIED"
}"#,
    )
    .expect("write malformed verified workunit");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for VERIFIED workunit without passing proof gates"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("invalid VERIFIED workunit manifest"),
        "expected VERIFIED workunit gate failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_verified_workunit_missing_capsule_policy_lineage() {
    let (_tmp, dir, password) = setup_repo();
    let workunits = dir.join(".decapod").join("data").join("workunits");
    fs::create_dir_all(&workunits).expect("create workunits dir");
    fs::write(
        workunits.join("test_BAD_NO_CAPSULE.json"),
        r#"{
  "task_id": "test_BAD_NO_CAPSULE",
  "intent_ref": "intent://missing-capsule",
  "spec_refs": [],
  "state_refs": [],
  "proof_plan": ["validate_passes"],
  "proof_results": [
    {"gate":"validate_passes","status":"pass","artifact_ref":null}
  ],
  "status": "VERIFIED"
}"#,
    )
    .expect("write verified workunit missing capsule");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for VERIFIED workunit without capsule lineage"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("WORKUNIT_CAPSULE_POLICY_LI"),
        "expected missing capsule lineage marker in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_verified_workunit_capsule_without_state_ref_binding() {
    let (_tmp, dir, password) = setup_repo();
    let workunits = dir.join(".decapod").join("data").join("workunits");
    let capsules = dir.join(".decapod").join("managed").join("context");
    fs::create_dir_all(&workunits).expect("create workunits dir");
    fs::create_dir_all(&capsules).expect("create context dir");

    let mut capsule = DeterministicContextCapsule {
        knowledge: None,
        governed_plan: None,
        authority_chain: None,
        inquisition_results: None,
        schema_version: "1.1.0".to_string(),
        topic: "lineage".to_string(),
        scope: "interfaces".to_string(),
        task_id: Some("test_BAD_STATE_REF".to_string()),
        workunit_id: None,
        sources: vec![ContextCapsuleSource {
            path: "interfaces/PLAN_GOVERNED_EXECUTION.md".to_string(),
            section: "Contract".to_string(),
        }],
        snippets: vec![ContextCapsuleSnippet {
            source_path: "interfaces/PLAN_GOVERNED_EXECUTION.md".to_string(),
            text: "promotion path is proof-gated".to_string(),
        }],
        resolved_authority: vec![],
        capabilities: vec![],
        policy: Default::default(),
        capsule_hash: String::new(),
        repo_signal_fingerprint: "test_fingerprint".to_string(),
        config_input_hash: String::new(),
        spec_input_hash: String::new(),
        selection: None,
    };
    capsule = capsule
        .with_recomputed_hash()
        .expect("recompute capsule hash");
    fs::write(
        capsules.join("test_BAD_STATE_REF.json"),
        serde_json::to_vec_pretty(&capsule).expect("serialize capsule"),
    )
    .expect("write capsule");

    fs::write(
        workunits.join("test_BAD_STATE_REF.json"),
        r#"{
  "task_id": "test_BAD_STATE_REF",
  "intent_ref": "intent://missing-state-ref",
  "spec_refs": [],
  "state_refs": [],
  "proof_plan": ["validate_passes"],
  "proof_results": [
    {"gate":"validate_passes","status":"pass","artifact_ref":null}
  ],
  "status": "VERIFIED"
}"#,
    )
    .expect("write verified workunit missing state_ref binding");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for VERIFIED workunit without capsule state_ref binding"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("WORKUNIT_CAPSULE_POLICY_LI"),
        "expected missing capsule state_ref marker in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_context_capsule_hash_mismatch_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let capsules = dir.join(".decapod").join("managed").join("context");
    fs::create_dir_all(&capsules).expect("create capsules dir");

    let mut capsule = DeterministicContextCapsule {
        knowledge: None,
        governed_plan: None,
        authority_chain: None,
        inquisition_results: None,
        schema_version: "1.1.0".to_string(),
        topic: "phase0".to_string(),
        scope: "interfaces".to_string(),
        task_id: Some("test_1".to_string()),
        workunit_id: Some("test_1".to_string()),
        sources: vec![ContextCapsuleSource {
            path: "interfaces/CLAIMS.md".to_string(),
            section: "2. Claims".to_string(),
        }],
        snippets: vec![ContextCapsuleSnippet {
            source_path: "interfaces/CLAIMS.md".to_string(),
            text: "claim.context.capsule.deterministic".to_string(),
        }],
        resolved_authority: vec![],
        capabilities: vec![],
        policy: Default::default(),
        capsule_hash: String::new(),
        repo_signal_fingerprint: "test_fingerprint".to_string(),
        config_input_hash: String::new(),
        spec_input_hash: String::new(),
        selection: None,
    };
    capsule.capsule_hash = "wrong_hash".to_string();
    fs::write(
        capsules.join("test_1.json"),
        serde_json::to_vec_pretty(&capsule).expect("serialize capsule"),
    )
    .expect("write capsule");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for capsule hash mismatch"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("Context capsule hash mismatch"),
        "expected context capsule hash mismatch failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_invalid_knowledge_promotion_ledger_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let data_dir = dir.join(".decapod").join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::write(
        data_dir.join("knowledge.promotions.jsonl"),
        "{\"event_id\":\"evt_1\"}\n",
    )
    .expect("write promotions ledger");

    let validate = run_decapod(
        &dir,
        &["validate", "--verbose"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for incomplete promotion ledger entries"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("Knowledge promotion")
            && (stderr.contains("actor") || stderr.contains("missing required field")),
        "expected promotion ledger schema failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_non_procedural_target_class_in_promotion_ledger() {
    let (_tmp, dir, password) = setup_repo();
    let data_dir = dir.join(".decapod").join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::write(
        data_dir.join("knowledge.promotions.jsonl"),
        r#"{"event_id":"evt_2","ts":"1Z","source_entry_id":"K_1","target_class":"semantic","evidence_refs":["commit:abc123"],"approved_by":"human/reviewer","actor":"agent/test","reason":"bad class"}
"#,
    )
    .expect("write promotions ledger with invalid target class");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for non-procedural target_class in promotion ledger"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("target_class='procedural'"),
        "expected target_class guard failure in stderr, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_when_gitignore_missing_generated_whitelist_rules() {
    let (_tmp, dir, password) = setup_repo();
    let gitignore_path = dir.join(".gitignore");
    let content = fs::read_to_string(&gitignore_path).expect("read .gitignore");
    let content = content
        .lines()
        .filter(|line| line.trim() != ".decapod/data/*")
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&gitignore_path, format!("{content}\n")).expect("rewrite .gitignore");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail when generated whitelist .gitignore rules are missing"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("Missing .gitignore rule '.decapod/data/*'"),
        "expected generated whitelist .gitignore failure, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_when_validation_epoch_receipt_is_tracked() {
    let (_tmp, dir, password) = setup_repo();
    let receipt = dir.join(".decapod/managed/validation-epoch.json");
    fs::create_dir_all(receipt.parent().expect("receipt parent")).expect("mkdir generated");
    fs::write(&receipt, "{}\n").expect("write validation epoch receipt");

    let add = Command::new("git")
        .current_dir(&dir)
        .args(["add", "-f", ".decapod/managed/validation-epoch.json"])
        .output()
        .expect("git add validation epoch receipt");
    assert!(
        add.status.success(),
        "forced git add should succeed: {}",
        String::from_utf8_lossy(&add.stderr)
    );

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail when validation epoch receipt is tracked"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("Tracked non-whitelisted generated artifacts found"),
        "expected generated whitelist tracked-file failure, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_invalid_context_capsule_policy_contract_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let policy_path = dir
        .join(".decapod")
        .join("managed")
        .join("policy")
        .join("context_capsule_policy.json");
    let invalid = serde_json::json!({
        "schema_version": "1.0.0",
        "policy_version": "jit-capsule-policy-v1",
        "repo_revision_binding": "HEAD",
        "default_risk_tier": "medium",
        "tiers": {
            "medium": {
                "allowed_scopes": [],
                "max_limit": 6,
                "allow_write": true
            }
        }
    });
    fs::write(
        &policy_path,
        serde_json::to_vec_pretty(&invalid).expect("serialize invalid policy"),
    )
    .expect("write invalid policy");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(
        !validate.status.success(),
        "validate should fail for invalid capsule policy contract"
    );
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("has no allowed_scopes"),
        "expected context capsule policy gate failure, got:\n{stderr}"
    );
}

#[test]
fn validate_fails_on_internalization_source_hash_drift_if_present() {
    let (_tmp, dir, password) = setup_repo();
    let doc_path = dir.join("doc.txt");
    fs::write(&doc_path, "version 1").expect("write source doc");

    let create = run_decapod(
        &dir,
        &[
            "context",
            "internalize",
            "create",
            "--source",
            "doc.txt",
            "--model",
            "test-model",
            "--profile",
            "noop",
            "--format",
            "json",
        ],
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
    );
    assert!(
        create.status.success(),
        "create failed: {}",
        combined_output(&create)
    );

    fs::write(&doc_path, "version 2").expect("mutate source doc");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(!validate.status.success());
    let stderr = combined_output(&validate);
    assert!(stderr.contains("Internalization source hash mismatch"));
}

#[test]
fn validate_fails_on_best_effort_internalization_claiming_replayable() {
    let (_tmp, dir, password) = setup_repo();
    let doc_path = dir.join("doc.txt");
    fs::write(&doc_path, "version 1").expect("write source doc");

    let create = run_decapod(
        &dir,
        &[
            "context",
            "internalize",
            "create",
            "--source",
            "doc.txt",
            "--model",
            "test-model",
            "--profile",
            "noop",
            "--format",
            "json",
        ],
        &[("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")],
    );
    assert!(
        create.status.success(),
        "create failed: {}",
        combined_output(&create)
    );
    let created: serde_json::Value = serde_json::from_slice(&create.stdout).expect("create json");
    let artifact_id = created["artifact_id"].as_str().expect("artifact id");
    let manifest_path = dir
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("internalizations")
        .join(artifact_id)
        .join("manifest.json");
    let raw = fs::read_to_string(&manifest_path).expect("read manifest");
    let mut manifest: serde_json::Value = serde_json::from_str(&raw).expect("parse manifest");
    manifest["determinism_class"] = serde_json::Value::String("best_effort".to_string());
    manifest["replay_recipe"]["mode"] = serde_json::Value::String("replayable".to_string());
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest");

    let validate = run_decapod(
        &dir,
        &["validate"],
        &[
            ("DECAPOD_AGENT_ID", "unknown"),
            ("DECAPOD_SESSION_PASSWORD", &password),
            ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1"),
        ],
    );
    assert!(!validate.status.success());
    let stderr = combined_output(&validate);
    assert!(
        stderr.contains("claims replayable despite non-deterministic profile")
            || stderr.contains("replay metadata is inconsistent")
    );
}
