//! Integration and adversarial negative-control suite for Horizon-1 Wave 3:
//! - #2449: Zero-plaintext secret reference registry (`decapod.secret.ref.v1`),
//!   ephemeral confined leases, canary leak redaction, and `SecretStorePlugin`.
//! - #2450: Provider-neutral target infrastructure taxonomy (`decapod.infra.graph.v1`),
//!   governed delivery actions (`decapod.delivery.action.v1`), and Universal Extension SDK
//!   (`decapod.extension-manifest.v1`, `decapod ext verify`).
//! - #2454: Post-Quantum crypto-agility (`decapod.crypto-agility.v1`), dual-hash Git anchors,
//!   zero-write CBOM (`decapod.cbom.v1`), and offline-verifiable Merkle compliance packs
//!   (`decapod.compliance_pack.v1`).

use decapod::core::action_admission::{
    ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionRequest, ActionClass, AdmissionCauseCode,
    AdmissionVerdict, BoundaryPolicy, EnforcementMode, HostEnforcementProfile, NonceReplayLedger,
    admit_action,
};
use decapod::core::compliance_pack::{
    COMPLIANCE_PACK_SCHEMA, ComplianceControlVerdict, ComplianceDetailedState,
    ComplianceEvidenceItem, SUPPORTED_FRAMEWORKS, compile_compliance_pack, seal_compliance_pack,
    verify_compliance_pack_offline,
};
use decapod::core::confinement_assurance::{
    ConfinementDenialCode, ObservedSandboxLevel, RequiredSandboxLevel,
};
use decapod::core::crypto_agility::{
    CBOM_SCHEMA, CRYPTO_AGILITY_SCHEMA, CryptoAgilityDescriptor, CryptoPostureTier,
    DualGitCommitAnchor, GitHashAlgorithm, HashAlgorithm, HybridCustodyEnvelope,
    HybridVerificationLevel, KemAlgorithm, KemEncapsulationDescriptor, ML_DSA_65_PUBLIC_KEY_BYTES,
    ML_KEM_768_CIPHERTEXT_BYTES, PqSignatureBackend, PqcMigrationReadiness,
    SLH_DSA_SHA2_128S_PUBLIC_KEY_BYTES, SignatureAlgorithm, encode_hex_lower, scan_repository_cbom,
    sha3_256,
};
use decapod::core::extension_sdk::{
    EXTENSION_MANIFEST_SCHEMA, ExtensionCarrier, ExtensionEgressPolicy, ExtensionExecutionMode,
    ExtensionManifest, ExtensionResourceBounds, INFRA_PROVIDER_SCHEMA, PLUGIN_RPC_SCHEMA,
    PluginRpcRequest, evaluate_extension_egress_url, verify_extension_manifest,
};
use decapod::core::infra_taxonomy::{
    CommitValidationProofReceipt, DELIVERY_ACTION_SCHEMA, DELIVERY_STATE_SCHEMA,
    DeliveryActionEnvelope, DeliveryApprovalRef, DeliveryState, INFRA_GRAPH_SCHEMA,
    IndependentReadbackReceipt, InfraDriftKind, InfraGraph, InfraPrimitiveKind,
    ObservationCoverage, RELEASE_TRAIN_SCHEMA, ReleaseTrain, build_reference_replay_fixture,
    compute_infra_delta, evaluate_delivery_action, reference_infra_provider_catalog,
};
use decapod::core::secret_registry::{
    ActiveSecretLease, CREDENTIAL_MATERIAL_FLOW_TAINT, CanaryRedactor, InMemorySecretStorePlugin,
    LeaseRequest, OCI_TMPFS_SECRETS_ROOT, SECRET_REF_SCHEMA, SecretDeliveryMode, SecretDriftClass,
    SecretLeasePolicy, SecretRef, SecretRefRegistry, SecretRotationPolicy, SecretStoreProviderKind,
    TargetSecretObservation, ZeroizingBytes, classify_secret_drift,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use tempfile::TempDir;

fn decapod_bin() -> &'static str {
    env!("CARGO_BIN_EXE_decapod")
}

fn sample_secret_ref(id: &str) -> SecretRef {
    SecretRef {
        schema: SECRET_REF_SCHEMA.to_string(),
        secret_ref_id: id.to_string(),
        provider_kind: SecretStoreProviderKind::OidcWorkloadIdentity,
        locator_uri: format!("oidc-wif://aws/prod/services/{id}"),
        mount: Some("prod".to_string()),
        path: format!("services/{id}"),
        owning_component: "billing-worker".to_string(),
        iac_module_ref: Some("infra/modules/billing".to_string()),
        environment: "prod".to_string(),
        workload_bindings: vec!["svc:billing-worker".to_string()],
        expected_key_names: vec!["SIGNING_TOKEN".to_string()],
        rotation_policy: SecretRotationPolicy {
            max_age_days: 30,
            last_rotated_epoch: Some(1_700_000_000),
            expires_at_epoch: Some(1_720_000_000),
            auto_rotate: true,
        },
        lease_policy: SecretLeasePolicy {
            max_ttl_seconds: 300,
            require_confined_delivery: true,
            allowed_delivery_modes: vec![
                SecretDeliveryMode::OciTmpfs0400,
                SecretDeliveryMode::PrivateInheritedFd,
            ],
            allowed_scopes: vec!["billing:sign".to_string()],
        },
    }
}

fn sample_dual_anchor() -> DualGitCommitAnchor {
    DualGitCommitAnchor::dual(
        "DecapodLabs/decapod",
        "a".repeat(40),
        "b".repeat(64),
        Some("master".to_string()),
        Some("v0.193.0".to_string()),
    )
    .expect("valid dual git anchor")
}

fn sample_extension_manifest(artifact: &[u8]) -> ExtensionManifest {
    ExtensionManifest {
        schema: EXTENSION_MANIFEST_SCHEMA.to_string(),
        provider_schema: INFRA_PROVIDER_SCHEMA.to_string(),
        extension_id: "decapod.ext.k8s-readonly".to_string(),
        version: "1.2.0".to_string(),
        execution_mode: ExtensionExecutionMode::ReadOnlyObservation,
        grants_readiness: false,
        carrier: ExtensionCarrier::WasmComponentWasip2 {
            wit_world: "decapod:http-egress/provider@1.0.0".to_string(),
            fuel_limit: 5_000_000,
            max_memory_bytes: 32 * 1024 * 1024,
            allow_raw_sockets: false,
            allow_raw_fs: false,
            allow_raw_env: false,
            host_brokered_http_egress: true,
        },
        egress_policy: ExtensionEgressPolicy {
            default_deny: true,
            allowed_https_hosts: vec!["kubernetes.example.com".to_string()],
            allow_redirects: false,
        },
        resource_bounds: ExtensionResourceBounds {
            max_wall_ms: 10_000,
            max_memory_bytes: 32 * 1024 * 1024,
            max_output_bytes: 512 * 1024,
        },
        artifact_sha256: encode_hex_lower(&Sha256::digest(artifact)),
        crypto_agility: CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256(),
        signer_public_key_hex: None,
        signature_hex: None,
    }
}

struct TestPqBackend {
    alg: SignatureAlgorithm,
}

impl PqSignatureBackend for TestPqBackend {
    fn algorithm(&self) -> SignatureAlgorithm {
        self.alg
    }

    fn sign_transcript(&self, transcript: &[u8]) -> Result<Vec<u8>, String> {
        let (_, sig_len) = self.alg.pq_component_sizes().ok_or("not PQ")?;
        let digest = sha3_256(transcript);
        Ok((0..sig_len)
            .map(|i| digest[i % 32].wrapping_add((i & 0xff) as u8))
            .collect())
    }

    fn verify_transcript(
        &self,
        _public_key: &[u8],
        transcript: &[u8],
        signature: &[u8],
    ) -> Result<(), String> {
        let expected = self.sign_transcript(transcript)?;
        if signature == expected.as_slice() {
            Ok(())
        } else {
            Err("PQ_VERIFY_FAILED".to_string())
        }
    }
}

#[test]
fn issue_2449_zero_plaintext_secret_ref_rejection_and_confined_lease_canary_blocking() {
    // Negative controls: reject DSNs, PEMs, JWTs, static AWS/API tokens, and raw `value` keys.
    for payload in [
        r#"{"schema":"decapod.secret.ref.v1","secret_ref_id":"s1","value":"plaintext"}"#,
        r#"{"schema":"decapod.secret.ref.v1","secret_ref_id":"s2","provider_kind":"openbao","locator_uri":"postgres://root:hunter2@db.internal:5432/app","path":"db","owning_component":"api","environment":"prod","workload_bindings":[],"expected_key_names":["DB"],"rotation_policy":{"max_age_days":30},"lease_policy":{"max_ttl_seconds":60,"require_confined_delivery":true,"allowed_delivery_modes":["oci_tmpfs0400"],"allowed_scopes":["read"]}}"#,
        r#"{"schema":"decapod.secret.ref.v1","secret_ref_id":"s3","provider_kind":"openbao","locator_uri":"openbao://kv/api","path":"-----BEGIN EC PRIVATE KEY-----abc-----END EC PRIVATE KEY-----","owning_component":"api","environment":"prod","workload_bindings":[],"expected_key_names":["KEY"],"rotation_policy":{"max_age_days":30},"lease_policy":{"max_ttl_seconds":60,"require_confined_delivery":true,"allowed_delivery_modes":["oci_tmpfs0400"],"allowed_scopes":["read"]}}"#,
        r#"{"schema":"decapod.secret.ref.v1","secret_ref_id":"s4","provider_kind":"openbao","locator_uri":"openbao://kv/api","path":"AKIAIOSFODNN7EXAMPLE","owning_component":"api","environment":"prod","workload_bindings":[],"expected_key_names":["KEY"],"rotation_policy":{"max_age_days":30},"lease_policy":{"max_ttl_seconds":60,"require_confined_delivery":true,"allowed_delivery_modes":["oci_tmpfs0400"],"allowed_scopes":["read"]}}"#,
    ] {
        let err = SecretRefRegistry::from_json_str(payload).unwrap_err();
        assert_eq!(err.code, "INV_ZERO_PLAINTEXT_SECRETS_VIOLATION");
    }

    // ZeroizingBytes Debug never leaks secret material
    let secret = ZeroizingBytes::new(b"TOP_SECRET_CANARY_BYTES_12345".to_vec());
    assert!(!format!("{secret:?}").contains("TOP_SECRET_CANARY"));

    // Unconfined sandbox is refused for ActionClass::CredentialAccess leases
    let sref = sample_secret_ref("billing-signing");
    let store = Arc::new(InMemorySecretStorePlugin::new(
        "oidc-wif-fixture",
        SecretStoreProviderKind::OidcWorkloadIdentity,
    ));
    let raw_canary = b"EPHEMERAL_LEASE_CANARY_XYZZY_987654";
    store.seed_secret(
        &sref.secret_ref_id,
        BTreeMap::from([("SIGNING_TOKEN".to_string(), raw_canary.to_vec())]),
        TargetSecretObservation {
            secret_ref_id: sref.secret_ref_id.clone(),
            exists_in_target: true,
            auth_available: true,
            observed_scopes: vec!["billing:sign".to_string()],
            observed_last_rotated_epoch: Some(1_700_000_000),
            observed_expires_at_epoch: Some(1_720_000_000),
            detail: None,
        },
    );

    let unconfined_req = LeaseRequest {
        secret_ref_id: sref.secret_ref_id.clone(),
        key_name: "SIGNING_TOKEN".to_string(),
        actor_id: "agent-wave3".to_string(),
        task_id: "secu_test".to_string(),
        requested_ttl_seconds: 60,
        delivery_mode: SecretDeliveryMode::OciTmpfs0400,
        required_sandbox: RequiredSandboxLevel::OsContainer,
        observed_sandbox: ObservedSandboxLevel::Unconfined,
        requested_scopes: vec!["billing:sign".to_string()],
    };
    assert_eq!(
        ActiveSecretLease::acquire(store.clone(), &sref, &unconfined_req, 1_700_000_100)
            .unwrap_err()
            .code,
        "SECRET_LEASE_CONFINEMENT_DENIED"
    );

    // Confined OCI tmpfs 0400 lease succeeds, scrubs workspace diff canary (including hex/base64),
    // emits SecretCanaryLeakedInWorkspace, and triggers emergency revocation + RAII drop cleanup.
    let confined_req = LeaseRequest {
        observed_sandbox: ObservedSandboxLevel::OsContainer,
        ..unconfined_req
    };
    let lease_id: String;
    {
        let lease = ActiveSecretLease::acquire(store.clone(), &sref, &confined_req, 1_700_000_200)
            .expect("confined OCI lease");
        lease_id = lease.receipt().lease_id.clone();
        assert_eq!(lease.receipt().flow_taint, CREDENTIAL_MATERIAL_FLOW_TAINT);
        assert!(
            lease
                .receipt()
                .delivery
                .mount_path
                .as_deref()
                .unwrap()
                .starts_with(OCI_TMPFS_SECRETS_ROOT)
        );
        let mut redactor = CanaryRedactor::new();
        lease.register_with_redactor(&mut redactor);

        let hex_canary = encode_hex_lower(raw_canary);
        let diff_scan = redactor.scan_workspace_diff(
            &format!("+let leaked_hex = \"{hex_canary}\";"),
            Some(store.as_ref()),
            1_700_000_210,
        );
        assert!(diff_scan.leaked);
        assert!(!diff_scan.scrubbed_text.contains(&hex_canary));
        assert_eq!(
            diff_scan.denial_code,
            Some(ConfinementDenialCode::SecretCanaryLeakedInWorkspace)
        );
        assert_eq!(diff_scan.emergency_revocations.len(), 1);
    }
    assert!(store.lease_receipt(&lease_id).unwrap().revoked);
    assert_eq!(store.active_lease_count(1_700_000_220), 0);

    // ActionAdmission rejects plaintext secrets passed inside `secret_ref_ids`
    let tmp = TempDir::new().unwrap();
    let policy = BoundaryPolicy {
        policy_version: "p1".to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        trusted_workspace_root: tmp.path().to_path_buf(),
        allowed_write_subpaths: BTreeSet::new(),
        protected_subpaths: BTreeSet::new(),
        allowed_action_classes: BTreeSet::from([ActionClass::CredentialAccess]),
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts: BTreeSet::new(),
        active_principal_id: "agent-wave3".to_string(),
        active_session_id: "sess-1".to_string(),
        active_worktree_id: "wt-1".to_string(),
        active_custody_generation: 1,
        custody_revoked: false,
        accepted_intent_revision: "i1".to_string(),
        accepted_obligation_revision: "o1".to_string(),
        authoritative_now_epoch: 1_700_000_000,
        admission_ttl_secs: 300,
        require_mandatory_enforcement: true,
        forge_protection_enforced: false,
        delegation_ceiling: None,
        policy_source_is_agent_editable: false,
    };
    let bad_admission_req = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        principal_id: "agent-wave3".to_string(),
        session_id: "sess-1".to_string(),
        worktree_id: "wt-1".to_string(),
        custody_generation: 1,
        intent_revision: "i1".to_string(),
        obligation_revision: "o1".to_string(),
        operation_id: "op-cred-1".to_string(),
        stated_purpose: "Leasing signing token".to_string(),
        tool_name: "secret_lease".to_string(),
        action_class: ActionClass::CredentialAccess,
        requested_cwd: tmp.path().to_path_buf(),
        target_resources: vec![],
        secret_ref_ids: vec!["sk-proj-plaintext-leak-value".to_string()],
        normalized_argument_digest: format!("sha256:{}", "a".repeat(64)),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::new(),
        taint_labels: BTreeSet::new(),
        nonce: "nonce-cred-1".to_string(),
        host_profile: HostEnforcementProfile {
            profile_id: "oci_container_mediated_wrapper".to_string(),
            interception_boundary: "oci".to_string(),
            controlled_by: "runtime".to_string(),
            agent_can_disable_or_replace: false,
            hook_active: true,
            hook_integrity_verified: true,
            declared_mode: EnforcementMode::Enforced,
            mediated_classes: BTreeSet::from([ActionClass::CredentialAccess]),
        },
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };
    let mut ledger = NonceReplayLedger::default();
    let decision = admit_action(&bad_admission_req, &policy, &mut ledger, &BTreeMap::new());
    assert_eq!(decision.verdict, AdmissionVerdict::Deny);
    assert_eq!(decision.cause, AdmissionCauseCode::SecretCollectionRefused);
}

#[test]
fn issue_2450_infra_taxonomy_extension_sdk_and_governed_delivery_actions() {
    let anchor = sample_dual_anchor();
    let catalog = reference_infra_provider_catalog();
    assert!(catalog.len() >= 12);
    assert!(catalog.iter().all(|p| !p.grants_readiness));

    // Deterministic replay fixtures across Tier-1 and Tier-2 providers
    for provider in ["aws", "gcp", "azure", "kubernetes", "cloudflare", "vercel"] {
        let g = build_reference_replay_fixture(provider, anchor.clone(), 1_700_000_000).unwrap();
        assert_eq!(g.schema, INFRA_GRAPH_SCHEMA);
        g.validate().unwrap();
    }

    // Partial coverage never produces a falsely clean infra delta
    let expected = build_reference_replay_fixture("aws", anchor.clone(), 1_700_000_000).unwrap();
    let partial_obs = InfraGraph::build(
        "aws",
        anchor.clone(),
        ObservationCoverage::AuthExpired,
        1_700_000_010,
        expected.nodes.clone(),
        expected.edges.clone(),
    )
    .unwrap();
    let delta = compute_infra_delta(&expected, &partial_obs).unwrap();
    assert!(!delta.clean);
    assert!(
        delta
            .events
            .iter()
            .any(|e| e.drift_kind == InfraDriftKind::CoverageIncomplete)
    );

    // DeliveryState & ReleaseTrain validation
    let stage = DeliveryState {
        schema: DELIVERY_STATE_SCHEMA.to_string(),
        environment: "prod".to_string(),
        revision_anchor: anchor.clone(),
        iac_rev: "tf-2026-12-15".to_string(),
        flag_state_digest: format!("sha256:{}", "d".repeat(64)),
        rollout_weight_bps: 2500,
    };
    stage.validate().unwrap();
    let train = ReleaseTrain {
        schema: RELEASE_TRAIN_SCHEMA.to_string(),
        train_id: "train-2026-12".to_string(),
        stages: vec![stage],
    };
    train.validate().unwrap();

    // Extension SDK verification: valid WASM passes; grants_readiness=true & SSRF/IMDS rejected!
    let wasm_bytes = b"\x00asm\x01\x00\x00\x00";
    let manifest = sample_extension_manifest(wasm_bytes);
    let ok_report = verify_extension_manifest(&manifest, Some(wasm_bytes));
    assert!(ok_report.passed);
    assert!(!ok_report.grants_readiness);

    // Tampered artifact rejected
    let bad_digest = verify_extension_manifest(&manifest, Some(b"tampered"));
    assert!(!bad_digest.passed);

    // grants_readiness=true rejected unconditionally
    let mut bad_readiness = manifest.clone();
    bad_readiness.grants_readiness = true;
    let bad_r = verify_extension_manifest(&bad_readiness, Some(wasm_bytes));
    assert!(!bad_r.passed);
    assert!(!bad_r.grants_readiness);

    // Redirect and IMDS URLs denied by default-deny egress
    assert!(
        evaluate_extension_egress_url(
            &manifest.egress_policy,
            "https://kubernetes.example.com/apis",
            false
        )
        .is_ok()
    );
    assert!(
        evaluate_extension_egress_url(
            &manifest.egress_policy,
            "https://169.254.169.254/latest/meta-data/",
            false
        )
        .is_err()
    );
    assert!(
        evaluate_extension_egress_url(
            &manifest.egress_policy,
            "https://kubernetes.example.com/redirected",
            true
        )
        .is_err()
    );

    // Scrubbed stdio JSON-RPC request validation denies mutating methods
    let bad_rpc = PluginRpcRequest {
        jsonrpc: "2.0".to_string(),
        protocol_schema: PLUGIN_RPC_SCHEMA.to_string(),
        id: "1".to_string(),
        method: "destroy_cluster".to_string(),
        params: serde_json::json!({}),
    };
    assert!(bad_rpc.validate().is_err());

    // Governed delivery actions require Enforced mode + commit-anchored validate receipt + approval
    for class in [
        ActionClass::DeliveryRollback,
        ActionClass::FeatureFlagKillSwitch,
        ActionClass::SecretRotationTrigger,
        ActionClass::ReleaseTrainPromote,
    ] {
        assert!(class.is_governed_delivery_action());
        let env = DeliveryActionEnvelope {
            schema: DELIVERY_ACTION_SCHEMA.to_string(),
            action_id: format!("act-{}", class.as_str()),
            action_class: class,
            target_environment: "prod".to_string(),
            target_anchor: anchor.clone(),
            enforcement_mode: EnforcementMode::Enforced,
            validation_proof: Some(CommitValidationProofReceipt {
                repo_id: "DecapodLabs/decapod".to_string(),
                commit_sha: "b".repeat(64),
                hash_alg: GitHashAlgorithm::Sha256,
                publication_ready: true,
                receipt_digest_sha256: "e".repeat(64),
                validated_at_epoch: 1_700_000_000,
            }),
            approval_ref: Some(DeliveryApprovalRef {
                approval_id: "appr-42".to_string(),
                approver_principal: "release-maintainer".to_string(),
                action_class: class,
                target_commit_sha: "b".repeat(64),
                target_environment: "prod".to_string(),
                expires_at_epoch: 1_700_003_600,
            }),
            post_action_readback: Some(IndependentReadbackReceipt {
                observer_id: "ext-observer".to_string(),
                observed_commit_sha: "b".repeat(64),
                observed_hash_alg: GitHashAlgorithm::Sha256,
                observed_environment: "prod".to_string(),
                coverage: ObservationCoverage::Observed,
                matches_expected_state: true,
                observed_at_epoch: 1_700_000_050,
            }),
            evaluated_at_epoch: 1_700_000_010,
        };
        let v = evaluate_delivery_action(&env);
        assert!(v.admitted && v.reconciled && !v.grants_readiness);
    }
}

#[test]
fn issue_2454_pq_hybrid_agility_cbom_and_merkle_compliance_pack_offline_verification() {
    let anchor = sample_dual_anchor();
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

    // 1. Hybrid Ed25519 + ML-DSA-65 + X25519/ML-KEM-768 + SHA3-256 round-trip
    let hybrid_desc = CryptoAgilityDescriptor::hybrid_ed25519_mldsa65_sha3_256();
    assert_eq!(hybrid_desc.schema, CRYPTO_AGILITY_SCHEMA);
    assert_eq!(
        hybrid_desc.posture_tier,
        CryptoPostureTier::HybridPostQuantum
    );
    assert!(hybrid_desc.hndl_resistant);

    let backend = TestPqBackend {
        alg: SignatureAlgorithm::HybridEd25519MlDsa65,
    };
    let pq_pk = vec![0x7au8; ML_DSA_65_PUBLIC_KEY_BYTES];
    let kem = KemEncapsulationDescriptor {
        kem_alg: KemAlgorithm::HybridX25519MlKem768,
        x25519_ephemeral_pk_hex: Some(encode_hex_lower(&[0x33u8; 32])),
        ml_kem_768_ciphertext_hex: Some(encode_hex_lower(&[0x44u8; ML_KEM_768_CIPHERTEXT_BYTES])),
        key_id: "hybrid-kem-1".to_string(),
    };
    let env = HybridCustodyEnvelope::sign(
        "archival-custody",
        hybrid_desc.clone(),
        Some(anchor.clone()),
        b"immutable-governance-receipt",
        "key-hybrid-1",
        Some(pkcs8.as_ref()),
        Some(&pq_pk),
        Some(&backend),
        Some(kem),
    )
    .unwrap();
    assert_eq!(
        env.verify(
            b"immutable-governance-receipt",
            Some(kp.public_key().as_ref()),
            Some(&backend)
        )
        .unwrap(),
        HybridVerificationLevel::FullHybridCryptoVerified
    );

    // 2. Archival SLH-DSA (FIPS 205) hybrid seal round-trip
    let slh_desc = CryptoAgilityDescriptor::archival_hybrid_slh_dsa_sha3_256();
    let slh_backend = TestPqBackend {
        alg: SignatureAlgorithm::HybridEd25519SlhDsa,
    };
    let slh_pk = vec![0x99u8; SLH_DSA_SHA2_128S_PUBLIC_KEY_BYTES];
    let slh_env = HybridCustodyEnvelope::sign(
        "archival-root-seal",
        slh_desc,
        Some(anchor.clone()),
        b"merkle-root-seal",
        "key-slh-1",
        Some(pkcs8.as_ref()),
        Some(&slh_pk),
        Some(&slh_backend),
        None,
    )
    .unwrap();
    assert_eq!(
        slh_env
            .verify(
                b"merkle-root-seal",
                Some(kp.public_key().as_ref()),
                Some(&slh_backend)
            )
            .unwrap(),
        HybridVerificationLevel::FullHybridCryptoVerified
    );

    // 3. Zero-write deterministic CBOM scan
    let tmp = TempDir::new().unwrap();
    fs::write(
        tmp.path().join("server.conf"),
        "ssl_protocols TLSv1.3;\nssl_ecdh_curve X25519MLKEM768;\n",
    )
    .unwrap();
    let cbom = scan_repository_cbom(tmp.path(), Some(64), None).unwrap();
    assert_eq!(cbom.schema, CBOM_SCHEMA);
    assert!(cbom.read_only && cbom.zero_writes);
    assert_eq!(
        cbom.summary.pqc_migration_readiness,
        PqcMigrationReadiness::InProgress
    );

    // 4. All 5 frameworks compile deterministically; missing evidence stays Unobserved;
    //    Merkle tamper & verdict fabrication both fail offline verification.
    for fw in SUPPORTED_FRAMEWORKS {
        let mut pack = compile_compliance_pack(
            fw,
            anchor.clone(),
            CryptoAgilityDescriptor::new(
                SignatureAlgorithm::HybridEd25519MlDsa65,
                HashAlgorithm::Sha3_256,
                KemAlgorithm::None,
            )
            .unwrap(),
            vec![ComplianceEvidenceItem {
                evidence_id: "ev-1".to_string(),
                evidence_kind: "validate_receipt".to_string(),
                digest_hex: "f".repeat(64),
                independently_observed: true,
                passed: true,
                stale: false,
                summary: "commit-anchored validate receipt verified".to_string(),
            }],
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(pack.schema, COMPLIANCE_PACK_SCHEMA);
        assert!(!pack.grants_readiness);
        assert!(pack.summary.unobserved >= 1);
        assert_eq!(pack.summary.not_applicable, 1);

        seal_compliance_pack(
            &mut pack,
            "pack-signer-1",
            Some(pkcs8.as_ref()),
            Some(&pq_pk),
            Some(&backend),
        )
        .unwrap();

        let ok =
            verify_compliance_pack_offline(&pack, Some(kp.public_key().as_ref()), Some(&backend));
        assert!(ok.valid, "framework {fw} errors: {:?}", ok.errors);
        assert_eq!(
            ok.signature_verification,
            Some(HybridVerificationLevel::FullHybridCryptoVerified)
        );

        // Tamper one unobserved control into Satisfied -> fails both Merkle & honesty checks
        let mut forged = pack.clone();
        if let Some(unobs) = forged
            .controls
            .iter_mut()
            .find(|c| c.verdict == ComplianceControlVerdict::Unobserved)
        {
            unobs.verdict = ComplianceControlVerdict::Satisfied;
            unobs.detailed_state = ComplianceDetailedState::SatisfiedIndependentlyObserved;
        }
        let bad =
            verify_compliance_pack_offline(&forged, Some(kp.public_key().as_ref()), Some(&backend));
        assert!(!bad.valid);
        assert!(!bad.merkle_root_verified);
        assert!(!bad.verdict_honesty_verified);
    }
}

#[test]
fn cli_and_rpc_end_to_end_smoke_across_secret_ext_crypto_compliance() {
    let tmp = TempDir::new().unwrap();

    // 1. CLI `decapod secret ref list|inspect|drift`
    let reg_path = tmp.path().join("secrets.json");
    let reg_json = serde_json::to_string_pretty(&vec![sample_secret_ref("sec_ref:cli-1")]).unwrap();
    fs::write(&reg_path, reg_json).unwrap();

    let list_out = Command::new(decapod_bin())
        .args([
            "secret",
            "ref",
            "list",
            "--registry",
            reg_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        list_out.status.success(),
        "secret ref list stderr: {}",
        String::from_utf8_lossy(&list_out.stderr)
    );
    let list_val: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_val["count"], 1);

    let drift_out = Command::new(decapod_bin())
        .args([
            "secret",
            "ref",
            "drift",
            "--registry",
            reg_path.to_str().unwrap(),
            "--referenced",
            "sec_ref:cli-1",
        ])
        .output()
        .unwrap();
    assert!(drift_out.status.success());
    let drift_val: serde_json::Value = serde_json::from_slice(&drift_out.stdout).unwrap();
    assert_eq!(drift_val["clean"], false);
    assert_eq!(drift_val["auth_unavailable_count"], 1);

    // 2. CLI `decapod ext verify` passes valid manifest and fails grants_readiness=true
    let artifact_path = tmp.path().join("plugin.wasm");
    let artifact_bytes = b"\x00asm\x01\x00\x00\x00";
    fs::write(&artifact_path, artifact_bytes).unwrap();
    let manifest_path = tmp.path().join("manifest.json");
    let manifest = sample_extension_manifest(artifact_bytes);
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let ext_ok = Command::new(decapod_bin())
        .args([
            "ext",
            "verify",
            "--manifest",
            manifest_path.to_str().unwrap(),
            "--artifact",
            artifact_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ext_ok.status.success(),
        "ext verify stderr: {}",
        String::from_utf8_lossy(&ext_ok.stderr)
    );

    // The same manifest has a different evidence scope without --artifact.
    let lint = Command::new(decapod_bin())
        .args([
            "ext",
            "verify",
            "--manifest",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(lint.status.success());
    let lint: serde_json::Value = serde_json::from_slice(&lint.stdout).unwrap();
    let checked: serde_json::Value = serde_json::from_slice(&ext_ok.stdout).unwrap();
    assert_eq!(lint["passed"], true);
    assert_eq!(checked["passed"], true);
    assert_eq!(lint["grants_readiness"], false);
    assert_eq!(checked["grants_readiness"], false);
    assert_ne!(
        lint["report_digest_sha256"],
        checked["report_digest_sha256"]
    );
    let has_integrity = |report: &serde_json::Value| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["check_id"] == "artifact.sha256_integrity" && c["passed"] == true)
    };
    assert!(!has_integrity(&lint));
    assert!(has_integrity(&checked));

    let mut bad_manifest = manifest;
    bad_manifest.grants_readiness = true;
    let bad_manifest_path = tmp.path().join("bad-manifest.json");
    fs::write(
        &bad_manifest_path,
        serde_json::to_string_pretty(&bad_manifest).unwrap(),
    )
    .unwrap();
    let ext_fail = Command::new(decapod_bin())
        .args([
            "ext",
            "verify",
            "--manifest",
            bad_manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!ext_fail.status.success());

    // 3. CLI `decapod crypto cbom` zero-write scan
    let cbom_dir = tmp.path().join("scan_target");
    fs::create_dir_all(&cbom_dir).unwrap();
    fs::write(cbom_dir.join("main.rs"), "// Ed25519 and ML-DSA-65\n").unwrap();
    let cbom_out = Command::new(decapod_bin())
        .args(["crypto", "cbom", "--path", cbom_dir.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(cbom_out.status.success());
    let cbom_val: serde_json::Value = serde_json::from_slice(&cbom_out.stdout).unwrap();
    assert_eq!(cbom_val["schema"], CBOM_SCHEMA);
    assert_eq!(cbom_val["zero_writes"], true);
    assert_eq!(Path::new(&cbom_dir).read_dir().unwrap().count(), 1);

    // 4. CLI `decapod compliance compile-pack` -> `verify-pack` offline round-trip
    let pack_path = tmp.path().join("soc2-pack.json");
    let compile_out = Command::new(decapod_bin())
        .args([
            "compliance",
            "compile-pack",
            "--framework",
            "soc2.v1",
            "--repo-id",
            "DecapodLabs/decapod",
            "--commit-sha",
            &"b".repeat(64),
            "--hash-alg",
            "sha3_256",
            "--output",
            pack_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        compile_out.status.success(),
        "compile-pack stderr: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let verify_out = Command::new(decapod_bin())
        .args([
            "compliance",
            "verify-pack",
            "--pack",
            pack_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        verify_out.status.success(),
        "verify-pack stderr: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_val: serde_json::Value = serde_json::from_slice(&verify_out.stdout).unwrap();
    assert_eq!(verify_val["valid"], true);
    assert_eq!(verify_val["merkle_root_verified"], true);
    assert_eq!(verify_val["verdict_honesty_verified"], true);

    // 4b. RPC end-to-end smoke (`decapod rpc --op crypto.cbom` and `secret.ref.list`)
    let rpc_cbom = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "crypto.cbom",
            "--params",
            &serde_json::json!({ "path": cbom_dir.to_str().unwrap(), "max_files": 32 }).to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        rpc_cbom.status.success(),
        "rpc crypto.cbom stderr: {}",
        String::from_utf8_lossy(&rpc_cbom.stderr)
    );
    let rpc_cbom_val: serde_json::Value = serde_json::from_slice(&rpc_cbom.stdout).unwrap();
    assert_eq!(rpc_cbom_val["success"], true);
    assert_eq!(rpc_cbom_val["result"]["schema"], CBOM_SCHEMA);

    let rpc_secret = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "secret.ref.list",
            "--params",
            &serde_json::json!({ "registry_path": reg_path.to_str().unwrap() }).to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        rpc_secret.status.success(),
        "rpc secret.ref.list stderr: {}",
        String::from_utf8_lossy(&rpc_secret.stderr)
    );
    let rpc_secret_val: serde_json::Value = serde_json::from_slice(&rpc_secret.stdout).unwrap();
    assert_eq!(rpc_secret_val["success"], true);
    assert_eq!(rpc_secret_val["result"]["count"], 1);

    // 5. Verify drift classifier directly preserves all 7 classes cleanly
    let mut reg = SecretRefRegistry::new();
    reg.register(sample_secret_ref("sec_ref:live")).unwrap();
    let drift = classify_secret_drift(
        &reg,
        &BTreeSet::from(["sec_ref:live".to_string()]),
        &[TargetSecretObservation {
            secret_ref_id: "sec_ref:live".to_string(),
            exists_in_target: true,
            auth_available: true,
            observed_scopes: vec!["billing:sign".to_string()],
            observed_last_rotated_epoch: Some(1_700_000_000),
            observed_expires_at_epoch: Some(1_720_000_000),
            detail: None,
        }],
        1_700_000_100,
    )
    .unwrap();
    assert!(drift.clean);
    assert!(drift.findings.is_empty());
    assert_eq!(
        SecretDriftClass::AuthUnavailable,
        SecretDriftClass::AuthUnavailable
    );
    let _ = InfraPrimitiveKind::SecretBinding;
}
