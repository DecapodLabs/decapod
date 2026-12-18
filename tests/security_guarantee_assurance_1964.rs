//! Security guarantee-to-enforcement boundary, negative-first assurance, and
//! mutation-detection suite (`DecapodLabs/decapod#1964`, parent ledger `#1933`).
//!
//! Complements (without duplicating or reopening) `#1795`, `#1763`, `#1944`,
//! `#1878`, `#1886`, `#1895`, and `#1896`:
//! 1. Verifies `docs/security-assurance-matrix.md` covers all published security
//!    surfaces with explicit scope, component, observation path, classification,
//!    and residual assumptions, without unqualified absolute guarantees.
//! 2. Exercises negative-first + positive controls on `cloud_proof` subject
//!    binding, CLI `--pre-build` / stale-receipt / self-declared proof refusal,
//!    and `governed_transition::admit` state-identity staleness.
//! 3. Extends `#1795` single-fault mutation checks to uncovered high-consequence
//!    boundaries (`RULE-APPROVAL-006`, `RULE-CLOUD-PROOF-008`, `RULE-HTTP-READONLY-009`).

use decapod::core::bounded_process::{BUILD_TIMEOUT, BoundedCommand};
use decapod::core::cloud_proof::{
    AdmitOrPublishProofRequest, CloudControlDenialKind, CloudControlError, ProofCaptureRequest,
    ProofControlTransport, ProofEvidenceReference, ProofGitIdentity, ProofSubject,
    VerifyProofTransitionRequest, classify_control_status, new_uuid_v4, proof_capture_fingerprint,
    reconcile_operation_after_unknown, submit_admit_or_publish, submit_capture,
    submit_retire_historical, submit_verify,
};
use decapod::core::governed_transition::{
    AdmissionCause, AdmissionRequest, StateIdentity, TransitionPhase, admit,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const MATRIX_DOC: &str = include_str!("../docs/security-assurance-matrix.md");
const README_DOC: &str = include_str!("../README.md");
const SECURITY_DOC: &str = include_str!("../SECURITY.md");
const TRUST_INVENTORY_DOC: &str = include_str!("../docs/trust-and-egress-inventory.md");
const PUB_ADMISSION_DOC: &str = include_str!("../docs/publication-admission-acceptance.md");
const TS_README_DOC: &str = include_str!("../bindings/typescript/README.md");

#[derive(Default)]
struct StubProofTransport {
    writes: RefCell<Vec<Result<Value, CloudControlError>>>,
    reads: RefCell<Vec<Result<Value, CloudControlError>>>,
}

impl StubProofTransport {
    fn with_write(resp: Result<Value, CloudControlError>) -> Self {
        let s = Self::default();
        s.writes.borrow_mut().push(resp);
        s
    }
}

impl ProofControlTransport for StubProofTransport {
    fn write_control(&self, _op_name: &str, _payload: &Value) -> Result<Value, CloudControlError> {
        self.writes.borrow_mut().remove(0)
    }

    fn read_control(&self, _op_name: &str, _payload: &Value) -> Result<Value, CloudControlError> {
        self.reads.borrow_mut().remove(0)
    }
}

fn decapod_bin() -> PathBuf {
    let raw = env!("CARGO_BIN_EXE_decapod");
    Path::new(raw)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(raw))
}

#[test]
fn security_assurance_matrix_covers_published_claims_without_unqualified_absolutes() {
    for required_surface in [
        "README.md",
        "SECURITY.md",
        "docs/trust-and-egress-inventory.md",
        "docs/publication-admission-acceptance.md",
        "docs/book/src/reference/cloud-projects.md",
        "bindings/typescript/README.md",
    ] {
        assert!(
            MATRIX_DOC.contains(required_surface),
            "security-assurance-matrix.md must map published surface {required_surface}"
        );
    }

    let valid_classes = [
        "proven_for_exact_subject",
        "trusted_assertion",
        "conditional",
        "not_proven",
        "stale",
        "failed",
        "unsupported",
    ];
    let inventory_rows: Vec<&str> = MATRIX_DOC
        .lines()
        .filter(|line| line.starts_with("| **"))
        .collect();
    assert!(
        inventory_rows.len() >= 10,
        "expected full cross-layer claim matrix (>= 10 rows), found {}",
        inventory_rows.len()
    );
    for row in inventory_rows {
        assert!(
            valid_classes.iter().any(|cls| row.contains(cls)),
            "matrix row missing explicit assurance class: {row}"
        );
    }

    // Drift check: forbid unqualified absolute security claims across public/normative docs.
    for (name, content) in [
        ("README.md", README_DOC),
        ("SECURITY.md", SECURITY_DOC),
        ("docs/security-assurance-matrix.md", MATRIX_DOC),
        (
            "docs/publication-admission-acceptance.md",
            PUB_ADMISSION_DOC,
        ),
        ("bindings/typescript/README.md", TS_README_DOC),
    ] {
        let lower = content.to_ascii_lowercase();
        for forbidden in [
            "unspoofable",
            "100% guaranteed",
            "guaranteed secure",
            "absolute enforcement",
            "no supervision",
        ] {
            assert!(
                !lower.contains(forbidden),
                "{name} contains unqualified security claim '{forbidden}'"
            );
        }
    }
    assert!(
        TRUST_INVENTORY_DOC.contains("never claim unqualified \"zero telemetry\"")
            && !README_DOC.to_ascii_lowercase().contains("zero telemetry"),
        "docs must not make unqualified zero-telemetry claims"
    );
    for required_2031_1964_anchor in [
        "action_admission.rs",
        "GHSA-w5fx-fh39-j5rw",
        "action.matrix",
        "ProvenanceSource",
        "observed_oci_isolation",
        "observed_host_mediated",
        "simulated_fixture_profile",
        "decapod.db::request_dedupe",
        "#2032",
        "#2130",
        "evaluate_four_question_audit",
        "semantic_alignment = not_proven",
        "RULE-ADMISSION-CWD-012",
        "RULE-ADMISSION-TOCTOU-013",
        "RULE-ADMISSION-ENFORCEMENT-014",
        "RULE-FOUR-QUESTION-EPOCH-015",
        "RULE-ADMISSION-PROVENANCE-016",
        "RULE-ADMISSION-WITNESS-017",
        "action.execute_confined",
        "KernelExecutionWitness",
        "DurableFlowTaintRecord",
    ] {
        assert!(
            MATRIX_DOC.contains(required_2031_1964_anchor),
            "docs/security-assurance-matrix.md missing #2031/#1964 anchor '{required_2031_1964_anchor}'"
        );
    }
}

#[test]
fn negative_first_controls_refuse_wrong_subject_stale_state_and_prebuild_promotion() {
    // 1. Governed transition admission rejects stale StateIdentity and forbids missing prerequisites.
    let s0 = StateIdentity {
        head: "a".repeat(40),
        rules_fingerprint: "sha256:rules-v1".into(),
        verifier: "ci-v1".into(),
    };
    let s1 = StateIdentity {
        head: "b".repeat(40),
        rules_fingerprint: "sha256:rules-v1".into(),
        verifier: "ci-v1".into(),
    };
    let stale_req = AdmissionRequest {
        actor: "agent-1964".into(),
        paths: BTreeSet::from(["src/decapod/lib.rs".into()]),
        forbidden: BTreeSet::new(),
        file_touch_budget: Some(4),
        authorized: s0.clone(),
        other_claims: Vec::new(),
        prerequisites_proven: true,
        own_lease_expired: false,
    };
    let stale_adm = admit(&s1, &stale_req);
    assert_eq!(stale_adm.phase, TransitionPhase::Stale);
    assert_eq!(stale_adm.cause, Some(AdmissionCause::AuthorizationStale));

    let valid_adm = admit(&s0, &stale_req);
    assert_eq!(valid_adm.phase, TransitionPhase::Admissible);
    assert_eq!(valid_adm.cause, Some(AdmissionCause::InScope));

    // 2. Darkmatter proof transitions reject wrong subject/repo, wrong commit, wrong state, and
    //    self-escalating flags even on authenticated HTTP 200 responses.
    let op_cap = new_uuid_v4().expect("cap uuid");
    let capture_req = ProofCaptureRequest {
        contract: "propodus.proof-capture.v1".into(),
        contract_digest: format!("sha256:{}", "1".repeat(64)),
        operation_id: op_cap.clone(),
        subject: ProofSubject {
            repository_id: "DecapodLabs/decapod".into(),
            task_id: "secu_01test".into(),
            workspace_id: "ws_01test".into(),
            custody_id: "cust_01test".into(),
            task_revision: 3,
            fencing_generation: 2,
            candidate: ProofGitIdentity {
                commit: "a".repeat(40),
                tree: "b".repeat(40),
            },
            accepted_target: ProofGitIdentity {
                commit: "c".repeat(40),
                tree: "d".repeat(40),
            },
            integration: None,
            policy_digest: format!("sha256:{}", "2".repeat(64)),
            requirements_digest: format!("sha256:{}", "3".repeat(64)),
            material_digest: format!("sha256:{}", "4".repeat(64)),
            prerequisites_digest: format!("sha256:{}", "5".repeat(64)),
        },
        evidence: vec![ProofEvidenceReference {
            kind: "suite".into(),
            digest: format!("sha256:{}", "6".repeat(64)),
            bytes: 64,
            provenance_digest: format!("sha256:{}", "7".repeat(64)),
        }],
    };
    let fp = proof_capture_fingerprint(&capture_req).expect("fingerprint");

    // Wrong project_id on capture response fails closed.
    let wrong_repo_cap = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "status": "captured",
        "operation_id": op_cap,
        "project_id": "DecapodLabs/other-repo",
        "task_id": "secu_01test",
    })));
    assert!(
        submit_capture(&wrong_repo_cap, "DecapodLabs/decapod", 3, &capture_req)
            .unwrap_err()
            .to_string()
            .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );

    // Capture falsely claiming acceptance_supported=true fails closed.
    let escalated_cap = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "status": "captured",
        "operation_id": op_cap,
        "project_id": "DecapodLabs/decapod",
        "acceptance_supported": true,
    })));
    assert!(
        submit_capture(&escalated_cap, "DecapodLabs/decapod", 3, &capture_req)
            .unwrap_err()
            .to_string()
            .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );

    // Legitimate capture positive control passes.
    let ok_cap = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "status": "captured",
        "operation_id": op_cap,
        "project_id": "DecapodLabs/decapod",
        "task_id": "secu_01test",
        "fingerprint": fp,
        "acceptance_supported": false,
        "publication_eligible": false,
        "forge_merge_authority": false,
    })));
    assert_eq!(
        submit_capture(&ok_cap, "DecapodLabs/decapod", 3, &capture_req).unwrap()["status"],
        "captured"
    );

    // retire_historical refuses non-retired state or publication_eligible=true, and accepts valid retirement.
    let retire_op = new_uuid_v4().expect("retire op");
    let bad_retire = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "profile": "candidate-acceptance-v1",
        "state": "historically_accepted",
        "operation_id": retire_op,
        "attestation_id": op_cap,
        "fingerprint": fp,
        "publication_eligible": true,
        "forge_merge_authority": false,
    })));
    assert!(
        submit_retire_historical(
            &bad_retire,
            "DecapodLabs/decapod",
            &retire_op,
            &op_cap,
            &fp,
            "superseded"
        )
        .unwrap_err()
        .to_string()
        .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );

    let ok_retire = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "profile": "candidate-acceptance-v1",
        "state": "historically_accepted",
        "operation_id": retire_op,
        "attestation_id": op_cap,
        "fingerprint": fp,
        "publication_eligible": false,
        "forge_merge_authority": false,
    })));
    assert_eq!(
        submit_retire_historical(
            &ok_retire,
            "DecapodLabs/decapod",
            &retire_op,
            &op_cap,
            &fp,
            "superseded"
        )
        .unwrap()["state"],
        "historically_accepted"
    );

    // reconcile_operation_after_unknown refuses failed state even when found=true.
    let failed_reconcile = StubProofTransport::default();
    failed_reconcile.reads.borrow_mut().push(Ok(json!({
        "found": true,
        "receipt": {
            "state": "failed",
            "operation_id": op_cap,
            "fingerprint": fp,
        }
    })));
    assert!(
        reconcile_operation_after_unknown(
            &failed_reconcile,
            "DecapodLabs/decapod",
            &op_cap,
            Some(&fp)
        )
        .unwrap_err()
        .to_string()
        .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );

    // Unused imports check when verify/admit helpers are exercised via unit tests too:
    let verify_req = VerifyProofTransitionRequest {
        project_id: "DecapodLabs/decapod".into(),
        operation_id: new_uuid_v4().expect("v op"),
        attestation_id: op_cap.clone(),
        expected_fingerprint: fp.clone(),
        expected_candidate_commit: "a".repeat(40),
        expected_candidate_tree: "b".repeat(40),
        verified_evidence_digest: format!("sha256:{}", "8".repeat(64)),
        verifier_scope: "independent-ci-v1".into(),
    };
    let mismatched_verify = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "profile": "candidate-acceptance-v1",
        "state": "independently_verified",
        "operation_id": verify_req.operation_id,
        "attestation_id": op_cap,
        "fingerprint": fp,
        "candidate": { "commit": "a".repeat(40), "tree": "b".repeat(40) },
        "verified_evidence_digest": format!("sha256:{}", "9".repeat(64)),
        "references_verified": true,
    })));
    assert!(
        submit_verify(&mismatched_verify, &verify_req)
            .unwrap_err()
            .to_string()
            .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );
    let admit_req = AdmitOrPublishProofRequest {
        project_id: "DecapodLabs/decapod".into(),
        operation_id: new_uuid_v4().expect("a op"),
        attestation_id: op_cap,
        expected_fingerprint: fp,
        expected_task_revision: 3,
        expected_fencing_generation: 2,
        expected_candidate_commit: "a".repeat(40),
        expected_accepted_target_commit: "c".repeat(40),
        expected_policy_digest: format!("sha256:{}", "2".repeat(64)),
    };
    let bad_admit = StubProofTransport::with_write(Ok(json!({
        "version": 1,
        "profile": "candidate-acceptance-v1",
        "state": "currently_admissible",
        "operation_id": admit_req.operation_id,
        "attestation_id": admit_req.attestation_id,
        "fingerprint": admit_req.expected_fingerprint,
        "task_revision": 3,
        "fencing_generation": 2,
        "candidate": { "commit": "a".repeat(40), "tree": "b".repeat(40) },
        "accepted_target": { "commit": "c".repeat(40), "tree": "d".repeat(40) },
        "policy_digest": format!("sha256:{}", "f".repeat(64)),
        "references_verified": true,
        "logical_custody_verified": true,
        "acceptance_supported": true,
        "publication_eligible": false,
        "forge_merge_authority": false,
    })));
    assert!(
        submit_admit_or_publish(&bad_admit, "admit", &admit_req)
            .unwrap_err()
            .to_string()
            .contains("CLOUD_PROOF_RECEIPT_INVALID")
    );
    let _ = (
        CloudControlDenialKind::OutcomeUnknown,
        classify_control_status(Some(409), "conflict", "detail", false),
    );

    // 3. Container signer rejects origin suffix/port/userinfo/fragment smuggling while accepting exact origin.
    {
        use decapod::core::cloud_dpop::DeviceKeyStore;
        use decapod::core::container_signer::{
            ContainerSignRequest, ContainerSignerPolicy, SignerCapabilityKind,
            WorkspaceCredentialsConfig,
        };
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let signer_tmp = TempDir::new().expect("signer tmp");
        let signer_repo = signer_tmp.path().join("repo");
        fs::create_dir_all(&signer_repo).expect("mkdir signer repo");
        let ks = DeviceKeyStore::with_root_dir(
            "https://cloud.example.invalid",
            "DecapodLabs/decapod",
            &signer_repo,
            &signer_tmp.path().join("keys"),
        )
        .expect("keystore");
        let key = ks.load_or_create().expect("key");
        let now = 1_780_000_000;
        let policy = ContainerSignerPolicy {
            allowed_repository: "DecapodLabs/decapod".into(),
            allowed_origin: "https://cloud.example.invalid".into(),
            allowed_agent_id: "agent-1964".into(),
            credentials: WorkspaceCredentialsConfig {
                propodus_cloud: Some("signer-broker".into()),
                ..Default::default()
            },
            session_expires_at: now + 300,
            revoked: Arc::new(AtomicBool::new(false)),
            device_key_store: Some(ks),
            access_token_digest: None,
        };
        let smuggled = policy.sign_request(
            &ContainerSignRequest {
                capability: SignerCapabilityKind::PropodusCloud,
                repository: "DecapodLabs/decapod".into(),
                agent_id: "agent-1964".into(),
                method: "POST".into(),
                url: "https://cloud.example.invalid.evil.com/functions/v1/decapod-onboarding/cloud-query".into(),
                nonce: None,
                aud: Some("https://cloud.example.invalid".into()),
                access_token_sha256: Some("ath_1964".into()),
                request_integrity: None,
            },
            now,
            Some(&key),
        );
        assert!(!smuggled.ok, "origin suffix smuggling must fail closed");
        assert_eq!(
            smuggled.code.as_deref(),
            Some("CONTAINER_SIGNER_ORIGIN_DENIED")
        );

        let valid_sig = policy.sign_request(
            &ContainerSignRequest {
                capability: SignerCapabilityKind::PropodusCloud,
                repository: "DecapodLabs/decapod".into(),
                agent_id: "agent-1964".into(),
                method: "POST".into(),
                url: "https://cloud.example.invalid/functions/v1/decapod-onboarding/cloud-query"
                    .into(),
                nonce: None,
                aud: Some("https://cloud.example.invalid".into()),
                access_token_sha256: Some("ath_1964".into()),
                request_integrity: None,
            },
            now,
            Some(&key),
        );
        assert!(
            valid_sig.ok,
            "legitimate signer control failed: {:?}",
            valid_sig
        );
    }

    // 4. Compiled CLI binary: authenticated session + `validate --pre-build` MUST NOT grant
    //    `publication_ready` or `proof_ready`.
    let tmp = TempDir::new().expect("cli tmpdir");
    let repo = tmp.path();
    assert!(
        Command::new("git")
            .current_dir(repo)
            .args(["init", "-q", "-b", "master"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("git init")
            .status
            .success()
    );
    let bin = decapod_bin();
    let init_out = Command::new(&bin)
        .current_dir(repo)
        .args(["init", "--force", "--no-specs", "--no-container-workspaces"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(init_out.status.success());
    let pre = Command::new(&bin)
        .current_dir(repo)
        .args(["validate", "--pre-build", "--format", "json"])
        .env("DECAPOD_AGENT_ID", "agent-1964")
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod validate --pre-build");
    let pre_json: Value = serde_json::from_slice(&pre.stdout).expect("pre-build json");
    assert_eq!(pre_json["publication_ready"], json!(false));
    assert_eq!(pre_json["proof_ready"], json!(false));
}

struct AssuranceFaultSpec {
    rule_id: &'static str,
    source_file: &'static str,
    target_snippet: &'static str,
    fault_replacement: &'static str,
    cargo_args: &'static [&'static str],
}

fn copy_repo_for_isolation(src: &Path, dst: &Path, is_root: bool) {
    fs::create_dir_all(dst).expect("mkdir isolated");
    for entry in fs::read_dir(src).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if is_root
            && (matches!(name_str.as_ref(), "target" | ".git" | ".decapod")
                || name_str.starts_with("bazel-"))
        {
            continue;
        }
        if name_str.ends_with(".bak") {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let meta = fs::symlink_metadata(&src_path).expect("metadata");
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&src_path).expect("read symlink");
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, &dst_path).expect("symlink");
        } else if meta.is_dir() {
            copy_repo_for_isolation(&src_path, &dst_path, false);
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path).expect("copy file");
        }
    }
}

fn run_isolated_cargo(repo: &Path, target_dir: &Path, args: &[&str]) -> Output {
    let cargo_bin = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo_bin);
    cmd.current_dir(repo).args(args);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if ["DECAPOD_", "GIT_", "BUILDKITE", "GITHUB"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            cmd.env_remove(key);
        }
    }
    for key in [
        "CARGO_MANIFEST_DIR",
        "CARGO_PKG_NAME",
        "CARGO_PKG_VERSION",
        "OUT_DIR",
        "CARGO_BIN_EXE_decapod",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("CARGO_TARGET_DIR", target_dir);
    // Keep isolated fault-injection builds unoptimized so single-fault checks stay well within bounded CI budgets.
    cmd.env("CARGO_PROFILE_DEV_OPT_LEVEL", "0");
    cmd.env("CARGO_PROFILE_TEST_OPT_LEVEL", "0");
    if std::env::var_os("CARGO_BUILD_JOBS").is_none() {
        cmd.env("CARGO_BUILD_JOBS", "2");
    }
    cmd.bounded_output(std::time::Duration::from_secs(1200))
        .expect("isolated cargo execution")
}

fn parsed_counts(stdout: &str) -> (u64, u64) {
    let mut passed = 0u64;
    let mut failed = 0u64;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("test result:") {
            continue;
        }
        for seg in trimmed.split(';') {
            let toks: Vec<&str> = seg.split_whitespace().collect();
            for pair in toks.windows(2) {
                if let Ok(n) = pair[0].parse::<u64>() {
                    match pair[1].trim_end_matches('.') {
                        "passed" => passed += n,
                        "failed" => failed += n,
                        _ => {}
                    }
                }
            }
        }
    }
    (passed, failed)
}

#[test]
fn mutation_checks_detect_weakened_uncovered_security_boundaries() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let sandbox = TempDir::new().expect("sandbox tmpdir");
    let iso_repo = sandbox.path().join("repo");
    let iso_target = sandbox.path().join("target");
    copy_repo_for_isolation(&manifest_dir, &iso_repo, true);
    let src_config = manifest_dir.join(".decapod").join("config.toml");
    if src_config.exists() {
        let dst_config = iso_repo.join(".decapod").join("config.toml");
        fs::create_dir_all(dst_config.parent().expect("config parent")).expect("create .decapod");
        fs::copy(&src_config, &dst_config).expect("copy .decapod/config.toml");
    }

    let specs = [
        AssuranceFaultSpec {
            rule_id: "RULE-APPROVAL-006",
            source_file: "src/decapod/core/governed_transition.rs",
            target_snippet: r#"    if request.authorized != *current {
        return Admission {
            phase: TransitionPhase::Stale,
            reason: "authorization was not issued for the current state".to_string(),
            cause: Some(AdmissionCause::AuthorizationStale),
        };
    }"#,
            fault_replacement: "    let _ = (&request.authorized, current);",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::governed_transition::tests::authorization_against_s0_is_stale_at_s1",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-CLOUD-PROOF-008",
            source_file: "src/decapod/core/cloud_proof.rs",
            target_snippet: r#"    assert_optional_str_match(receipt, "project_id", project_id)?;
    assert_required_str_match(receipt, "operation_id", operation_id)?;
    assert_required_str_match(receipt, "attestation_id", attestation_id)?;
    assert_required_str_match(receipt, "fingerprint", expected_fingerprint)?;
    assert_not_escalated_true(receipt, "forge_merge_authority")?;"#,
            fault_replacement: "    let _ = (project_id, operation_id, attestation_id, expected_fingerprint);",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::cloud_proof::tests::proof_transitions_reject_mismatched_subject_stale_fingerprint_and_self_escalation",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-HTTP-READONLY-009",
            source_file: "src/decapod/core/http_transport.rs",
            target_snippet: r#"    if config.read_only_only {
        match request.method.as_str() {"#,
            fault_replacement: r#"    if false && config.read_only_only {
        match request.method.as_str() {"#,
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::http_transport::tests::read_only_credential_refuses_mutating_rpc_op_and_admits_allowlisted_op",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-SIGNER-ORIGIN-010",
            source_file: "src/decapod/core/container_signer.rs",
            target_snippet: r#"        let Some(path_part) = extract_origin_relative_path(&req.url, allowed_origin) else {
            return deny(
                "CONTAINER_SIGNER_ORIGIN_DENIED",
                "request URL does not match the bound Cloud origin",
            );
        };"#,
            fault_replacement: r#"        let Some(path_part) = req.url.strip_prefix(allowed_origin) else {
            return deny(
                "CONTAINER_SIGNER_ORIGIN_DENIED",
                "request URL does not match the bound Cloud origin",
            );
        };"#,
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::container_signer::tests::container_signer_rejects_origin_suffix_port_userinfo_fragment_and_path_smuggling",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-HTTP-AUTH-011",
            source_file: "src/decapod/core/http_transport.rs",
            target_snippet: r#"    if !verify_bearer_token(
        request.headers.get("authorization").map(String::as_str),
        &config.auth_token,
    ) {"#,
            fault_replacement: r#"    if false
        && !verify_bearer_token(
            request.headers.get("authorization").map(String::as_str),
            &config.auth_token,
        )
    {"#,
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::http_transport::tests::slow_and_unauthorized_peers_fail_closed_within_timeout",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-ADMISSION-CWD-012",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: "    if !canonical_cwd.starts_with(&canonical_root) {",
            fault_replacement: "    if false && !canonical_cwd.starts_with(&canonical_root) {",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::invariant1_cwd_and_path_confinement_blocks_ghsa_w5fx_escape_and_allows_in_workspace",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-ADMISSION-TOCTOU-013",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: r#"    if admitted_digest != &executed_digest
        || obs.host_observation.status == ObservedEffectStatus::MutatedAfterAdmission
    {"#,
            fault_replacement: r#"    if false
        && (admitted_digest != &executed_digest
            || obs.host_observation.status == ObservedEffectStatus::MutatedAfterAdmission)
    {"#,
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::invariant2_reconciliation_rejects_toctou_arg_mutation_and_custody_rotation",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-ADMISSION-ENFORCEMENT-014",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: "    if exec_mode != EnforcementMode::Enforced {",
            fault_replacement: "    if false && exec_mode != EnforcementMode::Enforced {",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::invariant3_cooperative_or_bypassed_execution_cannot_promote_to_governed_ready",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-FOUR-QUESTION-EPOCH-015",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: r#"    let epochs_coherent = input.intent_epoch == input.custody_epoch
        && input.custody_epoch == input.trajectory_epoch
        && input.trajectory_epoch == input.proof_epoch;"#,
            fault_replacement: "    let epochs_coherent = true;",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::four_question_audit_rejects_cross_epoch_and_self_observation",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-ADMISSION-PROVENANCE-016",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: "    if receipt.governed_ready {",
            fault_replacement: "    if false && receipt.governed_ready {",
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::provenance_qualification_rejects_caller_forged_policy_and_unverified_oci",
            ],
        },
        AssuranceFaultSpec {
            rule_id: "RULE-ADMISSION-WITNESS-017",
            source_file: "src/decapod/core/action_admission.rs",
            target_snippet: r#"    let Some(witness) = witness_opt else {
        return Err((
            ReconciliationStatus::UnverifiedProvenance,
            "missing kernel-persisted execution witness in decapod.db::request_dedupe; caller-supplied isolation metadata and filesystem changes alone cannot prove causal execution through the claimed boundary".to_string(),
        ));
    };"#,
            fault_replacement: r#"    let Some(witness) = witness_opt else {
        return Ok(persisted.boundary_qualification);
    };"#,
            cargo_args: &[
                "test",
                "--offline",
                "--lib",
                "core::action_admission::tests::causal_execution_witness_rejects_missing_or_mismatched_witness_and_forged_oci",
            ],
        },
    ];

    // 1. Baseline positive + negative controls must pass in the unfaulted isolated copy.
    for spec in &specs {
        let base_out = run_isolated_cargo(&iso_repo, &iso_target, spec.cargo_args);
        let stdout = String::from_utf8_lossy(&base_out.stdout);
        let (passed, failed) = parsed_counts(&stdout);
        assert!(
            base_out.status.success() && passed > 0 && failed == 0,
            "baseline check failed for {}:\nstdout:\n{}\nstderr:\n{}",
            spec.rule_id,
            stdout,
            String::from_utf8_lossy(&base_out.stderr)
        );
    }

    // 2. Single-fault mutation must compile cleanly and be detected (failed > 0, never unexercised).
    for spec in &specs {
        let file = iso_repo.join(spec.source_file);
        let original = fs::read_to_string(&file).expect("read isolated source");
        assert!(
            original.contains(spec.target_snippet),
            "target snippet missing in {} for {}",
            spec.source_file,
            spec.rule_id
        );
        let faulted = original.replacen(spec.target_snippet, spec.fault_replacement, 1);
        assert_ne!(faulted, original, "no-op fault for {}", spec.rule_id);
        fs::write(&file, &faulted).expect("write faulted source");

        let fault_out = run_isolated_cargo(&iso_repo, &iso_target, spec.cargo_args);
        fs::write(&file, &original).expect("restore isolated source");

        let stdout = String::from_utf8_lossy(&fault_out.stdout);
        let stderr = String::from_utf8_lossy(&fault_out.stderr);
        let (passed, failed) = parsed_counts(&stdout);
        assert!(
            !stderr.contains("could not compile") && !stderr.contains("error[E"),
            "faulted {} failed to compile:\n{stderr}",
            spec.rule_id
        );
        assert!(
            passed + failed > 0 && failed > 0 && !fault_out.status.success(),
            "fault {} was NOT detected (passed={passed}, failed={failed}):\nstdout:\n{stdout}",
            spec.rule_id
        );
    }
}

#[test]
fn confinement_assurance_rejects_toctou_swap_symlink_mutation_rlimit_degradation_and_secret_env() {
    use decapod::core::confinement_assurance::{
        ActualLaunchRecord, ConfinementAssuranceClass, ConfinementDenialCode, ConfinementEvidence,
        EffectiveRuntimeSandbox, IndependentlyValidatedResult, ObservedSandboxLevel,
        RequiredSandboxLevel, SeparatelyObservedAction, capture_validated_descriptor,
        evaluate_confinement_assurance, inspect_executable_at_launch, scrub_inherited_environment,
    };
    use std::collections::BTreeMap;

    let tmp = tempfile::tempdir().expect("confinement temp dir");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("create bin dir");
    let helper_path = bin_dir.join("governed_helper.sh");
    fs::write(&helper_path, "#!/bin/sh\necho verified-v1\n").expect("write helper v1");

    let descriptor = capture_validated_descriptor(&helper_path).expect("capture descriptor");
    let valid_bytes =
        inspect_executable_at_launch(&descriptor, &helper_path).expect("unmodified launch matches");

    let mut inherited_env = BTreeMap::new();
    inherited_env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    inherited_env.insert("OPENAI_API_KEY".to_string(), "sk-secret-openai".to_string());
    inherited_env.insert("GITHUB_TOKEN".to_string(), "ghp_secret_token".to_string());
    inherited_env.insert("CUSTOM_DB_PASSWORD".to_string(), "pw-secret".to_string());

    let scrubbed = scrub_inherited_environment(&inherited_env, &[]);
    assert!(scrubbed.env.contains_key("PATH"));
    assert!(!scrubbed.env.contains_key("OPENAI_API_KEY"));
    assert!(!scrubbed.env.contains_key("GITHUB_TOKEN"));
    assert!(!scrubbed.env.contains_key("CUSTOM_DB_PASSWORD"));
    assert_eq!(scrubbed.removed_keys.len(), 3);

    let subject_sha = "b".repeat(40);
    let base_evidence = ConfinementEvidence {
        validated_descriptor: descriptor.clone(),
        executable_bytes: valid_bytes.clone(),
        actual_launch: ActualLaunchRecord {
            launched_canonical_path: descriptor.canonical_path.clone(),
            launched_sha256: descriptor.expected_sha256.clone(),
            launch_env: scrubbed.env.clone(),
            allowlisted_env_keys: vec![],
            pid: 4242,
        },
        effective_runtime_sandbox: EffectiveRuntimeSandbox {
            required: RequiredSandboxLevel::OsContainer,
            observed: ObservedSandboxLevel::OsContainer,
            enforcement_mechanism: "oci-rootless-container".to_string(),
        },
        separately_observed_action: Some(SeparatelyObservedAction {
            observer_id: "host-sidecar-observer".to_string(),
            subject_sha: subject_sha.clone(),
            observed_exit_code: 0,
            observed_side_effect_digest: "sha256:effect-01".to_string(),
            observed_independently: true,
        }),
        independently_validated_result: Some(IndependentlyValidatedResult {
            validator_id: "independent-verifier-v1".to_string(),
            subject_sha: subject_sha.clone(),
            passed: true,
            derived_from_separate_observation: true,
        }),
    };

    // 1. Positive control: all six assurance layers match and validate cleanly.
    let ok_verdict = evaluate_confinement_assurance(&base_evidence);
    assert_eq!(
        ok_verdict.assurance_class,
        ConfinementAssuranceClass::ProvenForExactSubject
    );
    assert!(ok_verdict.denials.is_empty());
    assert!(ok_verdict.layers.validated_descriptor);
    assert!(ok_verdict.layers.executable_bytes);
    assert!(ok_verdict.layers.actual_launch);
    assert!(ok_verdict.layers.effective_runtime_sandbox);
    assert!(ok_verdict.layers.separately_observed_action);
    assert!(ok_verdict.layers.independently_validated_result);

    // 2. TOCTOU executable byte swap between descriptor capture and launch.
    fs::write(&helper_path, "#!/bin/sh\necho tampered-v2\n").expect("overwrite helper bytes");
    let toctou_err = inspect_executable_at_launch(&descriptor, &helper_path)
        .expect_err("TOCTOU byte swap must fail");
    assert_eq!(toctou_err.code, ConfinementDenialCode::ToctouExecutableSwap);

    let mut toctou_evidence = base_evidence.clone();
    toctou_evidence.executable_bytes.observed_sha256 = "0".repeat(64);
    let toctou_verdict = evaluate_confinement_assurance(&toctou_evidence);
    assert_eq!(
        toctou_verdict.assurance_class,
        ConfinementAssuranceClass::Failed
    );
    assert!(
        toctou_verdict
            .denials
            .iter()
            .any(|d| d.code == ConfinementDenialCode::ToctouExecutableSwap)
    );

    // 3. Symlink or parent-directory mutation between check and launch.
    #[cfg(unix)]
    {
        let rogue_dir = tmp.path().join("rogue");
        fs::create_dir_all(&rogue_dir).expect("create rogue dir");
        let rogue_bin = rogue_dir.join("governed_helper.sh");
        fs::write(&rogue_bin, "#!/bin/sh\necho verified-v1\n").expect("write rogue copy");
        fs::remove_file(&helper_path).expect("remove original helper");
        std::os::unix::fs::symlink(&rogue_bin, &helper_path).expect("plant symlink swap");
        let sym_err = inspect_executable_at_launch(&descriptor, &helper_path)
            .expect_err("symlink swap must fail");
        assert_eq!(sym_err.code, ConfinementDenialCode::SymlinkOrParentMutation);
    }

    let mut symlink_evidence = base_evidence.clone();
    symlink_evidence.executable_bytes.symlink_detected = true;
    let symlink_verdict = evaluate_confinement_assurance(&symlink_evidence);
    assert_eq!(
        symlink_verdict.assurance_class,
        ConfinementAssuranceClass::Failed
    );
    assert!(
        symlink_verdict
            .denials
            .iter()
            .any(|d| d.code == ConfinementDenialCode::SymlinkOrParentMutation)
    );

    // 4. Inherited secret env leakage fails launch assurance.
    let mut secret_env_evidence = base_evidence.clone();
    secret_env_evidence.actual_launch.launch_env = inherited_env;
    let secret_verdict = evaluate_confinement_assurance(&secret_env_evidence);
    assert_eq!(
        secret_verdict.assurance_class,
        ConfinementAssuranceClass::Failed
    );
    assert!(
        secret_verdict
            .denials
            .iter()
            .any(|d| d.code == ConfinementDenialCode::SecretEnvNotScrubbed)
    );

    // 5. Refuse silent degradation to POSIX rlimits when OS/container sandbox is required.
    let mut rlimit_evidence = base_evidence.clone();
    rlimit_evidence.effective_runtime_sandbox.observed = ObservedSandboxLevel::PosixRlimitsOnly;
    rlimit_evidence
        .effective_runtime_sandbox
        .enforcement_mechanism = "setrlimit-only".to_string();
    let rlimit_verdict = evaluate_confinement_assurance(&rlimit_evidence);
    assert_eq!(
        rlimit_verdict.assurance_class,
        ConfinementAssuranceClass::Unsupported
    );
    assert!(
        rlimit_verdict
            .denials
            .iter()
            .any(|d| d.code == ConfinementDenialCode::SandboxDegradedToRlimits)
    );

    // 6. Launch record alone without separate observation or independent validation cannot promote.
    let mut unobserved = base_evidence;
    unobserved.separately_observed_action = None;
    unobserved.independently_validated_result = None;
    let unobserved_verdict = evaluate_confinement_assurance(&unobserved);
    assert_eq!(
        unobserved_verdict.assurance_class,
        ConfinementAssuranceClass::Failed
    );
    assert!(
        unobserved_verdict
            .denials
            .iter()
            .any(|d| d.code == ConfinementDenialCode::UnobservedExecutionPromotion)
    );

    // Verify matrix doc contains the confinement row and zero em-dashes.
    assert!(MATRIX_DOC.contains("confinement_assurance.rs"));
    assert!(MATRIX_DOC.contains("validated_descriptor"));
    assert!(MATRIX_DOC.contains("effective_runtime_sandbox"));
    assert!(
        !MATRIX_DOC.contains('\u{2014}'),
        "docs/security-assurance-matrix.md must contain zero em-dashes"
    );
}

#[test]
fn four_question_composite_audit_rejects_cross_dimensional_and_cross_epoch_mismatches() {
    use decapod::core::action_admission::{
        EnforcementMode, FourQuestionAuditInput, SemanticAlignmentStatus,
        evaluate_four_question_audit,
    };

    let coherent = FourQuestionAuditInput {
        intent_revision: "intent-rev-10".to_string(),
        intent_epoch: 10,
        intent_independently_authorized: true,
        custody_principal_id: "agent-antigravity".to_string(),
        custody_epoch: 10,
        custody_generation: 4,
        custody_enforcement_mode: EnforcementMode::Enforced,
        custody_host_isolated: true,
        trajectory_epoch: 10,
        trajectory_observer_id: "host-sidecar-observer".to_string(),
        trajectory_observer_independent: true,
        trajectory_subject_sha: "a".repeat(40),
        trajectory_effect_observed: true,
        proof_epoch: 10,
        proof_candidate_sha: "a".repeat(40),
        proof_criteria_revision: "intent-rev-10".to_string(),
        proof_verifier_independent: true,
        proof_passed: true,
        proof_endpoint_admissible: true,
    };

    // Positive control: all four dimensions hold and bind to the exact same epoch/candidate.
    let ok = evaluate_four_question_audit(&coherent);
    assert!(ok.aggregate_admissible);
    assert!(ok.epochs_coherent);
    assert_eq!(
        ok.semantic_alignment,
        SemanticAlignmentStatus::BoundedCriteriaMatched
    );
    assert!(ok.mismatches.is_empty());

    // Negative 1: all four plausible claims refer to four different epochs -> no aggregate green badge!
    let mut split_epochs = coherent.clone();
    split_epochs.intent_epoch = 7;
    split_epochs.custody_epoch = 8;
    split_epochs.trajectory_epoch = 9;
    split_epochs.proof_epoch = 10;
    let split_verdict = evaluate_four_question_audit(&split_epochs);
    assert!(!split_verdict.aggregate_admissible);
    assert!(!split_verdict.epochs_coherent);
    assert_eq!(
        split_verdict.semantic_alignment,
        SemanticAlignmentStatus::NotProven
    );
    assert!(
        split_verdict
            .mismatches
            .iter()
            .any(|m| m.starts_with("epoch_mismatch:"))
    );

    // Negative 2: authenticated actor without host isolation (cooperative-only) fails custody.
    let mut unisolated = coherent.clone();
    unisolated.custody_enforcement_mode = EnforcementMode::Cooperative;
    unisolated.custody_host_isolated = false;
    let uniso_verdict = evaluate_four_question_audit(&unisolated);
    assert!(!uniso_verdict.custody_ok);
    assert!(!uniso_verdict.aggregate_admissible);

    // Negative 3: trajectory observed by the same untrusted acting principal fails trajectory.
    let mut self_observed = coherent.clone();
    self_observed.trajectory_observer_id = coherent.custody_principal_id.clone();
    let self_verdict = evaluate_four_question_audit(&self_observed);
    assert!(!self_verdict.trajectory_ok);
    assert!(!self_verdict.aggregate_admissible);

    // Negative 4: proof candidate SHA diverges from trajectory subject SHA.
    let mut wrong_proof = coherent;
    wrong_proof.proof_candidate_sha = "f".repeat(40);
    let wrong_verdict = evaluate_four_question_audit(&wrong_proof);
    assert!(!wrong_verdict.proof_ok);
    assert!(!wrong_verdict.aggregate_admissible);
}

#[test]
fn detector_qualification_controls_coverage_invalidation_and_readiness_gate_2147() {
    use decapod::core::detector_qualification::{
        CandidateBinding, ChallengeAdjudication, ChallengeInput, ControlRunResult,
        DetectorEvaluationInput, DetectorEvidenceRecord, DetectorExecutionOutcome, EvidenceClass,
        QualificationControlReceipt, QualificationKey, ReviewFindingLedger, ScopeAccounting,
        ScopeBucket,
    };
    use decapod::core::gatekeeper::{
        GATEKEEPER_DETECTOR_ID, GATEKEEPER_DETECTOR_VERSION, GatekeeperConfig,
        gatekeeper_coverage_mode_digest, gatekeeper_ruleset_digest, run_gatekeeper_qualified,
    };
    use decapod::core::observability_projections::{
        OverallReadinessVerdict, ValidationPlanQuery, project_validation_plan_with_detectors,
    };

    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    let cache_path = repo.join(".decapod/data/detector-qualification-cache.json");

    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Assurance Test")
            .env("GIT_COMMITTER_NAME", "Assurance Test")
            .env("GIT_AUTHOR_EMAIL", "assurance@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "assurance@example.invalid")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    run_git(&["init", "-b", "feature/detector-2147"]);
    fs::create_dir_all(repo.join("src")).expect("src dir");
    fs::write(
        repo.join("src/lib.rs"),
        "pub fn safe(x: u32) -> u32 { x + 1 }\n",
    )
    .expect("write");
    fs::write(repo.join("src/obsolete.rs"), "pub fn old() {}\n").expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial clean fixture"]);
    let head1 = run_git(&["rev-parse", "HEAD"]);
    let tree1 = run_git(&["rev-parse", "HEAD^{tree}"]);

    let binding = CandidateBinding {
        repository: repo.to_string_lossy().into_owned(),
        base_revision: String::new(),
        head_revision: head1.clone(),
        tree_digest: tree1.clone(),
        configuration_digest: String::new(),
    };
    let config = GatekeeperConfig::default();

    // 1. Fresh positive + clean control qualification & explicit observed coverage.
    let first = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/lib.rs")],
        0,
        &config,
        binding.clone(),
        Some(&cache_path),
        false,
    )
    .expect("qualified clean run");
    assert!(first.result.passed);
    assert!(first.evidence.permits_clean_readiness);
    assert_eq!(
        first.evidence.evidence_class,
        EvidenceClass::DeterministicDetector
    );
    assert_eq!(first.evidence.scope.observed_unit_count, 1);
    assert!(first.evidence.scope.observed_bytes > 0);
    let q1 = first
        .evidence
        .qualification
        .as_ref()
        .expect("qualification receipt");
    assert!(q1.positive_control_detected);
    assert!(q1.clean_control_clean);
    assert!(!q1.reused_from_cache);

    // 2. Scoped qualification reuse on unchanged detector/ruleset/coverage key.
    let second = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/lib.rs")],
        0,
        &config,
        binding.clone(),
        Some(&cache_path),
        false,
    )
    .expect("reused qualification run");
    assert!(second.result.passed);
    assert!(
        second
            .evidence
            .qualification
            .as_ref()
            .unwrap()
            .reused_from_cache
    );

    // 3. Authorized exclusion (staged deletion) + genuinely empty subject are cleanly distinguished.
    run_git(&["rm", "-q", "src/obsolete.rs"]);
    let deletion_run = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/obsolete.rs")],
        0,
        &config,
        binding.clone(),
        Some(&cache_path),
        false,
    )
    .expect("staged deletion run");
    assert!(deletion_run.result.passed);
    assert!(deletion_run.evidence.permits_clean_readiness);
    assert!(deletion_run.evidence.scope.genuinely_empty_subject);
    assert_eq!(deletion_run.evidence.scope.excluded_units.len(), 1);
    assert_eq!(
        deletion_run.evidence.scope.excluded_units[0].bucket,
        ScopeBucket::Excluded
    );
    assert_eq!(
        deletion_run.evidence.scope.excluded_units[0].reason_code,
        "deleted_staged_file"
    );
    run_git(&["reset", "--hard", "HEAD"]);

    // 4. False-clean refusal through validation plan projection & blocker enforcement:
    //    (a) misconfigured root, (b) unexpectedly empty coverage,
    //    (c) failed positive control, (d) interrupted execution.
    let misconfigured = run_gatekeeper_qualified(
        &repo.join("nonexistent-subdir"),
        &[PathBuf::from("src/lib.rs")],
        0,
        &config,
        binding.clone(),
        Some(&cache_path),
        false,
    )
    .expect("misconfigured root run");
    assert!(!misconfigured.result.passed);
    assert!(!misconfigured.evidence.permits_clean_readiness);
    assert!(
        misconfigured
            .evidence
            .to_blockers()
            .iter()
            .any(|b| b.code == "DETECTOR_INCOMPLETE_SCOPE")
    );
    let proj_misconf = project_validation_plan_with_detectors(
        repo,
        &ValidationPlanQuery::default(),
        std::slice::from_ref(&misconfigured.evidence),
    )
    .expect("project misconfigured");
    assert_ne!(
        proj_misconf.overall_readiness,
        OverallReadinessVerdict::Ready
    );
    assert!(
        proj_misconf
            .blockers
            .iter()
            .any(|b| b.contains("DETECTOR_INCOMPLETE_SCOPE"))
    );

    let key = QualificationKey::new(
        GATEKEEPER_DETECTOR_ID,
        GATEKEEPER_DETECTOR_VERSION,
        gatekeeper_ruleset_digest(&config),
        gatekeeper_coverage_mode_digest(&config),
    );
    let unexpectedly_empty = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
        detector_id: key.detector_id.clone(),
        detector_version: key.detector_version.clone(),
        ruleset_digest: key.ruleset_digest.clone(),
        coverage_mode_digest: key.coverage_mode_digest.clone(),
        required: true,
        safety_critical: true,
        candidate_binding: binding.clone(),
        qualification: first.evidence.qualification.clone(),
        scope: ScopeAccounting::new("gatekeeper_paths:5", 5),
        raw_outcome: DetectorExecutionOutcome::Clean,
    });
    assert!(!unexpectedly_empty.permits_clean_readiness);
    assert!(
        unexpectedly_empty
            .to_blockers()
            .iter()
            .any(|b| b.code == "DETECTOR_UNEXPECTEDLY_EMPTY")
    );
    let proj_empty = project_validation_plan_with_detectors(
        repo,
        &ValidationPlanQuery::default(),
        &[unexpectedly_empty],
    )
    .expect("project unexpectedly empty");
    assert_ne!(proj_empty.overall_readiness, OverallReadinessVerdict::Ready);
    assert!(
        proj_empty
            .blockers
            .iter()
            .any(|b| b.contains("DETECTOR_UNEXPECTEDLY_EMPTY"))
    );

    let failed_control = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
        detector_id: key.detector_id.clone(),
        detector_version: key.detector_version.clone(),
        ruleset_digest: key.ruleset_digest.clone(),
        coverage_mode_digest: key.coverage_mode_digest.clone(),
        required: true,
        safety_critical: true,
        candidate_binding: binding.clone(),
        qualification: Some(QualificationControlReceipt::from_run(
            key.clone(),
            ControlRunResult {
                positive_control_detected: false,
                clean_control_clean: true,
                positive_control_observed_units: 1,
                clean_control_observed_units: 1,
                control_summary: "positive control missed".to_string(),
            },
        )),
        scope: first.evidence.scope.clone(),
        raw_outcome: DetectorExecutionOutcome::Clean,
    });
    assert!(!failed_control.permits_clean_readiness);
    assert!(
        failed_control
            .to_blockers()
            .iter()
            .any(|b| b.code == "DETECTOR_QUALIFICATION_FAILED")
    );
    let proj_ctrl = project_validation_plan_with_detectors(
        repo,
        &ValidationPlanQuery::default(),
        &[failed_control],
    )
    .expect("project failed control");
    assert_ne!(proj_ctrl.overall_readiness, OverallReadinessVerdict::Ready);
    assert!(
        proj_ctrl
            .blockers
            .iter()
            .any(|b| b.contains("DETECTOR_QUALIFICATION_FAILED"))
    );

    let interrupted = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/lib.rs")],
        0,
        &config,
        binding.clone(),
        Some(&cache_path),
        true,
    )
    .expect("interrupted run");
    assert!(!interrupted.evidence.permits_clean_readiness);
    assert!(
        interrupted
            .evidence
            .to_blockers()
            .iter()
            .any(|b| b.code == "DETECTOR_INTERRUPTED")
    );
    let proj_int = project_validation_plan_with_detectors(
        repo,
        &ValidationPlanQuery::default(),
        &[interrupted.evidence],
    )
    .expect("project interrupted");
    assert_ne!(proj_int.overall_readiness, OverallReadinessVerdict::Ready);
    assert!(
        proj_int
            .blockers
            .iter()
            .any(|b| b.contains("DETECTOR_INTERRUPTED"))
    );

    // 5. Changed candidate withdraws stale acceptance while unchanged remains usable.
    assert!(
        first
            .evidence
            .verify_applicability(
                &binding,
                GATEKEEPER_DETECTOR_VERSION,
                &gatekeeper_ruleset_digest(&config)
            )
            .is_ok()
    );

    // Advance HEAD and verify stale evidence is withdrawn on both verify_applicability and observe.validation_plan.
    fs::write(
        repo.join("src/lib.rs"),
        "pub fn safe(x: u32) -> u32 { x + 2 }\n",
    )
    .expect("write");
    run_git(&["add", "src/lib.rs"]);
    run_git(&["commit", "-m", "advance candidate head"]);
    let head2 = run_git(&["rev-parse", "HEAD"]);
    let tree2 = run_git(&["rev-parse", "HEAD^{tree}"]);
    let moved_binding = CandidateBinding {
        head_revision: head2,
        tree_digest: tree2,
        ..binding.clone()
    };
    assert!(
        first
            .evidence
            .verify_applicability(
                &moved_binding,
                GATEKEEPER_DETECTOR_VERSION,
                &gatekeeper_ruleset_digest(&config)
            )
            .is_err()
    );

    let proj = project_validation_plan_with_detectors(
        repo,
        &ValidationPlanQuery::default(),
        std::slice::from_ref(&first.evidence),
    )
    .expect("project validation plan with stale detector");
    assert_ne!(proj.overall_readiness, OverallReadinessVerdict::Ready);
    assert!(
        proj.blockers
            .iter()
            .any(|b| b.contains("DETECTOR_STALE_CANDIDATE"))
    );

    // 6. Concrete missed failure -> detect -> fix -> retest passes cleanly without leaking secret.
    let synth_secret = format!("{}{}", "AKIA", "9".repeat(16));
    fs::write(
        repo.join("src/leak.rs"),
        format!("pub const KEY: &str = \"{synth_secret}\";\n"),
    )
    .expect("write leak");
    let caught = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/leak.rs")],
        0,
        &config,
        moved_binding.clone(),
        Some(&cache_path),
        false,
    )
    .expect("catch leak");
    assert!(!caught.result.passed);
    assert!(!caught.evidence.permits_clean_readiness);
    let caught_json = serde_json::to_string(&caught.evidence).unwrap();
    assert!(
        !caught_json.contains(&synth_secret),
        "raw secret material must never appear in detector evidence"
    );

    fs::write(
        repo.join("src/leak.rs"),
        "pub fn fixed() -> &'static str { \"ok\" }\n",
    )
    .expect("fix leak");
    let fixed = run_gatekeeper_qualified(
        repo,
        &[PathBuf::from("src/leak.rs")],
        0,
        &config,
        moved_binding,
        Some(&cache_path),
        false,
    )
    .expect("retest fixed");
    assert!(fixed.result.passed);
    assert!(fixed.evidence.permits_clean_readiness);
    assert_eq!(fixed.evidence.scope.observed_unit_count, 1);

    // 7. Review finding ledger: retain rejected hypotheses, reject fresh-model-context-only,
    //    admit independent evidence challenge, keep separate from deterministic detector proof.
    let mut ledger = ReviewFindingLedger::default();
    assert!(!ledger.substitutes_for_deterministic_detector_proof());
    let refuted = ledger.evaluate_challenge(
        ChallengeInput {
            finding_id: "RF-1".to_string(),
            source_criterion: "docs/security-assurance-matrix.md#gatekeeper".to_string(),
            candidate_digest: first.evidence.candidate_binding.digest(),
            criterion_digest: "sha256:crit-2147".to_string(),
            cited_independent_evidence: vec!["receipt:gatekeeper-qualified-clean".to_string()],
            is_fresh_model_context_only: false,
            affected_proof: Some(GATEKEEPER_DETECTOR_ID.to_string()),
            remaining_missing_fact: None,
        },
        Some("AST provenance confirms runtime env var source".to_string()),
    );
    assert!(matches!(
        refuted,
        ChallengeAdjudication::RefutedAndRetained { .. }
    ));
    let suppressed = ledger.evaluate_challenge(
        ChallengeInput {
            finding_id: "RF-2".to_string(),
            source_criterion: "docs/security-assurance-matrix.md#gatekeeper".to_string(),
            candidate_digest: first.evidence.candidate_binding.digest(),
            criterion_digest: "sha256:crit-2147".to_string(),
            cited_independent_evidence: vec![],
            is_fresh_model_context_only: true,
            affected_proof: Some(GATEKEEPER_DETECTOR_ID.to_string()),
            remaining_missing_fact: None,
        },
        None,
    );
    assert!(matches!(
        suppressed,
        ChallengeAdjudication::SuppressedUnchangedHypothesis { .. }
    ));
}

#[test]
fn ordinary_agent_cli_discovers_detectors_catches_failure_and_recovers_2147() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path();
    let bin = decapod_bin();

    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "CLI Test")
            .env("GIT_COMMITTER_NAME", "CLI Test")
            .env("GIT_AUTHOR_EMAIL", "cli@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "cli@example.invalid")
            .output()
            .expect("git");
        assert!(out.status.success(), "git {:?} failed", args);
    };

    run_git(&["init", "-b", "master"]);
    fs::create_dir_all(repo.join(".decapod/data")).expect("decapod data");
    fs::write(
        repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"fixture\"\nbackend = \"local\"\n[governance]\npublication_deny_identifiers = [\"fixture.private.token\"]\n",
    )
    .expect("config");
    fs::write(repo.join("app.rs"), "pub fn init() {}\n").expect("app");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "base"]);

    // Ordinary agent task lifecycle: session -> todo add -> todo claim -> workspace ensure
    let session_pw = "fixture-2147-session-secret-0123456789";
    let sess_out = Command::new(&bin)
        .args(["session", "acquire"])
        .current_dir(repo)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("session acquire");
    assert!(
        sess_out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&sess_out.stderr)
    );
    let add_out = Command::new(&bin)
        .args([
            "todo",
            "add",
            "--format",
            "json",
            "Fix detector check #2147",
        ])
        .current_dir(repo)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add");
    assert!(
        add_out.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json: Value = serde_json::from_slice(&add_out.stdout).expect("parse todo add");
    let task_id = add_json["id"].as_str().expect("todo id").to_string();
    let claim_out = Command::new(&bin)
        .args(["todo", "claim", "--id", &task_id])
        .current_dir(repo)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim");
    assert!(
        claim_out.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );
    let branch = format!("agent/agent-2147-test/{task_id}-detector-2147");
    let ws_out = Command::new(&bin)
        .args(["workspace", "ensure", "--branch", &branch])
        .current_dir(repo)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("workspace ensure");
    assert!(
        ws_out.status.success(),
        "workspace ensure failed: {}",
        String::from_utf8_lossy(&ws_out.stderr)
    );
    let ws_json: Value = serde_json::from_slice(&ws_out.stdout).expect("parse workspace ensure");
    let wt = PathBuf::from(ws_json["worktree_path"].as_str().expect("worktree_path"));

    let run_git_wt = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&wt)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "CLI Test")
            .env("GIT_COMMITTER_NAME", "CLI Test")
            .env("GIT_AUTHOR_EMAIL", "cli@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "cli@example.invalid")
            .output()
            .expect("git wt");
        assert!(out.status.success(), "git wt {:?} failed", args);
    };

    // 1. Ordinary agent discovers applicable detectors automatically via observe.validation_plan
    let plan_out = Command::new(&bin)
        .args(["rpc", "--op", "observe.validation_plan"])
        .current_dir(&wt)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .bounded_output(BUILD_TIMEOUT)
        .expect("observe.validation_plan");
    assert!(
        plan_out.status.success(),
        "observe.validation_plan failed: {}",
        String::from_utf8_lossy(&plan_out.stderr)
    );
    let plan_json: Value = serde_json::from_slice(&plan_out.stdout).expect("parse plan json");
    let detectors = plan_json["result"]["detector_coverage"]
        .as_array()
        .expect("detector_coverage array");
    assert!(
        detectors
            .iter()
            .any(|d| d["detector_id"] == "gatekeeper.safety" && d["required"] == true),
        "gatekeeper.safety must be auto-discovered: {detectors:?}"
    );
    assert!(
        detectors.iter().any(|d| {
            d["detector_id"] == "validation.publication_privacy"
                && d["status"] == "discovered_pending_execution"
        }),
        "validation.publication_privacy must be auto-discovered when deny rules configured: {detectors:?}"
    );

    // 2. Stage a concrete failure and run `decapod govern gatekeeper check --format json`
    let synth_secret = format!("{}{}", "ghp_", "Z".repeat(36));
    fs::write(
        wt.join("app.rs"),
        format!("pub const TOKEN: &str = \"{synth_secret}\";\n"),
    )
    .expect("write bad app");
    run_git_wt(&["add", "app.rs"]);

    let bad_out = Command::new(&bin)
        .args(["govern", "gatekeeper", "check", "--format", "json"])
        .current_dir(&wt)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("gatekeeper bad run");
    assert!(!bad_out.status.success(), "violation must fail closed");
    let bad_stdout = String::from_utf8_lossy(&bad_out.stdout);
    let bad_stderr = String::from_utf8_lossy(&bad_out.stderr);
    assert!(
        !bad_stdout.contains(&synth_secret) && !bad_stderr.contains(&synth_secret),
        "raw secret must not leak in CLI output"
    );
    let bad_json: Value = serde_json::from_str(&bad_stdout)
        .unwrap_or_else(|e| panic!("parse bad gatekeeper json ({e}); stderr={bad_stderr}"));
    assert_eq!(bad_json["passed"], false);
    assert_eq!(bad_json["evidence"]["permits_clean_readiness"], false);
    assert_eq!(bad_json["evidence"]["scope"]["observed_unit_count"], 1);
    assert_eq!(
        bad_json["evidence"]["qualification"]["positive_control_detected"],
        true
    );
    assert_eq!(
        bad_json["evidence"]["qualification"]["clean_control_clean"],
        true
    );

    // 3. Fix the failure, stage, and re-run: succeeds and reuses cached qualification!
    fs::write(wt.join("app.rs"), "pub fn fixed_clean() -> bool { true }\n").expect("fix app");
    run_git_wt(&["add", "app.rs"]);
    let good_out = Command::new(&bin)
        .args(["govern", "gatekeeper", "check", "--format", "json"])
        .current_dir(&wt)
        .env("DECAPOD_AGENT_ID", "agent-2147-test")
        .env("DECAPOD_SESSION_PASSWORD", session_pw)
        .bounded_output(BUILD_TIMEOUT)
        .expect("gatekeeper good run");
    assert!(
        good_out.status.success(),
        "fixed file must pass: {}",
        String::from_utf8_lossy(&good_out.stderr)
    );
    let good_json: Value = serde_json::from_slice(&good_out.stdout).expect("parse good json");
    assert_eq!(good_json["passed"], true);
    assert_eq!(good_json["evidence"]["permits_clean_readiness"], true);
    assert_eq!(good_json["evidence"]["scope"]["observed_unit_count"], 1);
    assert_eq!(
        good_json["evidence"]["qualification"]["reused_from_cache"],
        true
    );
}
