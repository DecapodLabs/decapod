//! Comprehensive positive and negative-control tests for Decapod's public
//! detached cryptographic admission receipt verification contract, runtime
//! assurance identity, darkmatter validation admission check, and offline
//! `decapod verify-admission` CLI.

use decapod::core::admission_receipt::{
    ADMISSION_RECEIPT_ENVELOPE_SCHEMA, ADMISSION_RECEIPT_SCHEMA, AdmissionReceiptEnvelope,
    AdmissionReceiptPayload, DEFAULT_ADMISSION_CLOCK_SKEW_SECS, ExpectedAdmissionCandidate,
    PinnedTrustRoot, base64_std_encode, build_signing_input, compute_checkpoints_digest,
    compute_manifest_digest, compute_policy_digest, compute_public_key_fingerprint,
    compute_release_fingerprints_digest, detached_receipt_path, read_detached_receipt,
    sha256_prefixed, verify_admission_receipt, wrap_ed25519_spki_der, wrap_p256_spki_der,
    write_detached_receipt,
};
use decapod::core::bounded_process::Cancellation;
use decapod::core::cloud_proof::{
    ADMISSION_RECEIPT_GET_OP, ADMISSION_RECEIPT_ISSUE_OP, AdmissionReceiptGetRequest,
    AdmissionReceiptIssueRequest, CloudControlError, ProofControlTransport, get_admission_receipt,
    issue_admission_receipt,
};
use decapod::core::crypto_agility::{
    PqSignatureBackend, SignatureAlgorithm, encode_hex_lower, sha3_256,
};
use decapod::core::enterprise_auth::{
    EffectiveAssuranceConfig, EffectiveConfigQuery, EffectiveConfigV1, resolve_effective_config,
};
use decapod::core::project_specs::{ProjectSpecsManifest, refresh_specs_manifest};
use decapod::core::readiness_evidence::ExpectedPlan;
use decapod::core::readiness_profile::ProjectPrerequisites;
use decapod::core::validation_runtime::{
    Blocker, CurrentProject, ExecutedSuite, ExecutionSelection, Host, Options, RuntimeBudget,
    verify_darkmatter_admission_for_candidate,
};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, Ed25519KeyPair,
    KeyPair,
};
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

const SAMPLE_CANDIDATE_COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SAMPLE_CANDIDATE_TREE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SAMPLE_BASE_COMMIT: &str = "1111111111111111111111111111111111111111";
const SAMPLE_BASE_TREE: &str = "2222222222222222222222222222222222222222";
const SAMPLE_EVIDENCE_DIGEST: &str =
    "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SAMPLE_POLICY_DIGEST: &str =
    "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SAMPLE_MANIFEST_DIGEST: &str =
    "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SAMPLE_RELEASE_DIGEST: &str =
    "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const SAMPLE_CHECKPOINTS_DIGEST: &str =
    "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const SAMPLE_INTENT_DIGEST: &str =
    "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const SAMPLE_REMOTE_DIGEST: &str =
    "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
const SAMPLE_NOW: u64 = 1_800_000_500;

struct TestPqBackend {
    alg: SignatureAlgorithm,
}

impl PqSignatureBackend for TestPqBackend {
    fn algorithm(&self) -> SignatureAlgorithm {
        self.alg
    }

    fn sign_transcript(&self, transcript: &[u8]) -> Result<Vec<u8>, String> {
        let digest = sha3_256(transcript);
        let mut sig = vec![0u8; 64];
        for (i, b) in sig.iter_mut().enumerate() {
            *b = digest[i % 32] ^ ((i as u8).wrapping_mul(17));
        }
        Ok(sig)
    }

    fn verify_transcript(
        &self,
        public_key: &[u8],
        transcript: &[u8],
        signature: &[u8],
    ) -> Result<(), String> {
        if public_key.is_empty() {
            return Err("empty PQ public key".to_string());
        }
        let expected = self.sign_transcript(transcript)?;
        if signature == expected.as_slice() {
            Ok(())
        } else {
            Err("pq signature mismatch".to_string())
        }
    }
}

fn sample_expected() -> ExpectedAdmissionCandidate {
    ExpectedAdmissionCandidate {
        candidate_commit: SAMPLE_CANDIDATE_COMMIT.to_string(),
        candidate_tree: SAMPLE_CANDIDATE_TREE.to_string(),
        accepted_base_commit: SAMPLE_BASE_COMMIT.to_string(),
        accepted_base_tree: SAMPLE_BASE_TREE.to_string(),
        target_ref: "refs/heads/main".to_string(),
        project_id: "acme/service".to_string(),
        tenant_id: "tenant_acme".to_string(),
        policy_digest: SAMPLE_POLICY_DIGEST.to_string(),
        manifest_digest: SAMPLE_MANIFEST_DIGEST.to_string(),
        release_fingerprints_digest: SAMPLE_RELEASE_DIGEST.to_string(),
        checkpoints_digest: SAMPLE_CHECKPOINTS_DIGEST.to_string(),
    }
}

fn sample_payload(
    expected: &ExpectedAdmissionCandidate,
    sig_alg: &str,
    key_id: &str,
    key_epoch: u64,
) -> AdmissionReceiptPayload {
    AdmissionReceiptPayload {
        accepted_base_commit: expected.accepted_base_commit.clone(),
        accepted_base_tree: expected.accepted_base_tree.clone(),
        assurance_class: "cryptographic_admission_v1".to_string(),
        candidate_commit: expected.candidate_commit.clone(),
        candidate_tree: expected.candidate_tree.clone(),
        checkpoints_digest: expected.checkpoints_digest.clone(),
        evidence_digests: vec![SAMPLE_EVIDENCE_DIGEST.to_string()],
        expires_at_epoch: SAMPLE_NOW + 3600,
        fencing_generation: 7,
        intent_digest: SAMPLE_INTENT_DIGEST.to_string(),
        issued_at_epoch: SAMPLE_NOW - 60,
        key_epoch,
        key_id: key_id.to_string(),
        manifest_digest: expected.manifest_digest.clone(),
        operation_id: "op_01testadmission000001".to_string(),
        policy_digest: expected.policy_digest.clone(),
        project_id: expected.project_id.clone(),
        release_fingerprints_digest: expected.release_fingerprints_digest.clone(),
        remote_identity_digest: SAMPLE_REMOTE_DIGEST.to_string(),
        request_nonce: "nonce_01test".to_string(),
        schema: ADMISSION_RECEIPT_SCHEMA.to_string(),
        scope_id: "scope_acme_prod".to_string(),
        sig_alg: sig_alg.to_string(),
        target_ref: expected.target_ref.clone(),
        task_id: "feat_01testtask".to_string(),
        task_revision: 3,
        tenant_id: expected.tenant_id.clone(),
        validator_identity: "validator://hosted/v1".to_string(),
        verdict: "allow".to_string(),
    }
}

fn sign_ed25519_fixture(
    expected: &ExpectedAdmissionCandidate,
    key_epoch: u64,
    use_spki: bool,
    pq_backend: Option<&dyn PqSignatureBackend>,
) -> (AdmissionReceiptEnvelope, PinnedTrustRoot) {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let sig_alg = if pq_backend.is_some() {
        "ed25519+ml-dsa-65"
    } else {
        "ed25519"
    };
    let key_id = "key-ed25519-1";
    let payload = sample_payload(expected, sig_alg, key_id, key_epoch);
    let canonical = payload.canonical_payload_bytes().unwrap();
    let signing_input = build_signing_input(&canonical);
    let sig = kp.sign(&signing_input);

    let (encoding, pub_bytes) = if use_spki {
        (
            "spki_der_base64",
            wrap_ed25519_spki_der(kp.public_key().as_ref()).unwrap(),
        )
    } else {
        ("raw_base64", kp.public_key().as_ref().to_vec())
    };
    let fingerprint = compute_public_key_fingerprint(&pub_bytes);

    let (pq_sig_alg, pq_signature_hex, pq_public_key_b64) = if let Some(backend) = pq_backend {
        let pq_sig = backend.sign_transcript(&signing_input).unwrap();
        (
            Some("ml-dsa-65".to_string()),
            Some(encode_hex_lower(&pq_sig)),
            Some(base64_std_encode(&[0x5au8; 32])),
        )
    } else {
        (None, None, None)
    };

    let envelope = AdmissionReceiptEnvelope {
        schema: ADMISSION_RECEIPT_ENVELOPE_SCHEMA.to_string(),
        payload_sha256: sha256_prefixed(&canonical),
        payload,
        sig_alg: sig_alg.to_string(),
        key_id: key_id.to_string(),
        key_epoch,
        public_key_fingerprint: fingerprint.clone(),
        signature_hex: encode_hex_lower(sig.as_ref()),
        pq_sig_alg,
        pq_signature_hex,
    };
    let trust_root = PinnedTrustRoot {
        tenant_id: expected.tenant_id.clone(),
        project_id: expected.project_id.clone(),
        scope_id: "scope_acme_prod".to_string(),
        key_id: key_id.to_string(),
        active_epoch: key_epoch,
        min_accepted_epoch: key_epoch,
        lifecycle_state: "active".to_string(),
        sig_alg: sig_alg.to_string(),
        public_key_encoding: encoding.to_string(),
        public_key_b64: base64_std_encode(&pub_bytes),
        public_key_fingerprint: fingerprint,
        policy_digest: Some(expected.policy_digest.clone()),
        pq_public_key_b64,
    };
    (envelope, trust_root)
}

fn sign_p256_fixture(
    expected: &ExpectedAdmissionCandidate,
    key_epoch: u64,
    use_spki: bool,
    use_fixed_sig: bool,
    pq_backend: Option<&dyn PqSignatureBackend>,
) -> (AdmissionReceiptEnvelope, PinnedTrustRoot) {
    let rng = SystemRandom::new();
    let alg = if use_fixed_sig {
        &ECDSA_P256_SHA256_FIXED_SIGNING
    } else {
        &ECDSA_P256_SHA256_ASN1_SIGNING
    };
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
    let kp = EcdsaKeyPair::from_pkcs8(alg, pkcs8.as_ref(), &rng).unwrap();
    let sig_alg = if pq_backend.is_some() {
        "ecdsa_p256_sha256+ml-dsa-65"
    } else {
        "ecdsa_p256_sha256"
    };
    let key_id = "key-p256-1";
    let payload = sample_payload(expected, sig_alg, key_id, key_epoch);
    let canonical = payload.canonical_payload_bytes().unwrap();
    let signing_input = build_signing_input(&canonical);
    let sig = kp.sign(&rng, &signing_input).unwrap();

    let (encoding, pub_bytes) = if use_spki {
        (
            "spki_der_base64",
            wrap_p256_spki_der(kp.public_key().as_ref()).unwrap(),
        )
    } else {
        ("raw_base64", kp.public_key().as_ref().to_vec())
    };
    let fingerprint = compute_public_key_fingerprint(&pub_bytes);

    let (pq_sig_alg, pq_signature_hex, pq_public_key_b64) = if let Some(backend) = pq_backend {
        let pq_sig = backend.sign_transcript(&signing_input).unwrap();
        (
            Some("ml-dsa-65".to_string()),
            Some(encode_hex_lower(&pq_sig)),
            Some(base64_std_encode(&[0x33u8; 32])),
        )
    } else {
        (None, None, None)
    };

    let envelope = AdmissionReceiptEnvelope {
        schema: ADMISSION_RECEIPT_ENVELOPE_SCHEMA.to_string(),
        payload_sha256: sha256_prefixed(&canonical),
        payload,
        sig_alg: sig_alg.to_string(),
        key_id: key_id.to_string(),
        key_epoch,
        public_key_fingerprint: fingerprint.clone(),
        signature_hex: encode_hex_lower(sig.as_ref()),
        pq_sig_alg,
        pq_signature_hex,
    };
    let trust_root = PinnedTrustRoot {
        tenant_id: expected.tenant_id.clone(),
        project_id: expected.project_id.clone(),
        scope_id: "scope_acme_prod".to_string(),
        key_id: key_id.to_string(),
        active_epoch: key_epoch,
        min_accepted_epoch: key_epoch,
        lifecycle_state: "active".to_string(),
        sig_alg: sig_alg.to_string(),
        public_key_encoding: encoding.to_string(),
        public_key_b64: base64_std_encode(&pub_bytes),
        public_key_fingerprint: fingerprint,
        policy_digest: Some(expected.policy_digest.clone()),
        pq_public_key_b64,
    };
    (envelope, trust_root)
}

#[test]
fn positive_ed25519_raw_and_spki_receipts_verify_offline() {
    let expected = sample_expected();
    for use_spki in [false, true] {
        let (envelope, trust_root) = sign_ed25519_fixture(&expected, 1, use_spki, None);
        let verified = verify_admission_receipt(
            &envelope,
            &trust_root,
            &expected,
            SAMPLE_NOW,
            DEFAULT_ADMISSION_CLOCK_SKEW_SECS,
            None,
        )
        .expect("valid Ed25519 receipt must verify");
        assert!(verified.verified);
        assert_eq!(verified.verdict, "allow");
        assert_eq!(verified.sig_alg, "ed25519");
        assert_eq!(verified.key_epoch, 1);
        assert!(!verified.pq_verified);
        assert_eq!(verified.crypto_agility.sig_alg, SignatureAlgorithm::Ed25519);
    }
}

#[test]
fn positive_ecdsa_p256_asn1_fixed_raw_and_spki_verify_offline() {
    let expected = sample_expected();
    for (use_spki, use_fixed) in [(false, false), (true, false), (false, true), (true, true)] {
        let (envelope, trust_root) = sign_p256_fixture(&expected, 2, use_spki, use_fixed, None);
        let verified = verify_admission_receipt(
            &envelope,
            &trust_root,
            &expected,
            SAMPLE_NOW,
            DEFAULT_ADMISSION_CLOCK_SKEW_SECS,
            None,
        )
        .expect("valid ECDSA P-256 SHA-256 receipt must verify");
        assert!(verified.verified);
        assert_eq!(verified.sig_alg, "ecdsa_p256_sha256");
        assert_eq!(verified.key_epoch, 2);
        assert_eq!(
            verified.crypto_agility.sig_alg,
            SignatureAlgorithm::EcdsaP256Sha256
        );
    }
}

#[test]
fn canonical_payload_bytes_are_deterministic_sorted_compact_json() {
    let expected = sample_expected();
    let payload = sample_payload(&expected, "ed25519", "key-1", 1);
    let bytes1 = payload.canonical_payload_bytes().unwrap();
    let bytes2 = payload.canonical_payload_bytes().unwrap();
    assert_eq!(bytes1, bytes2);
    let text = String::from_utf8(bytes1).unwrap();
    assert!(!text.contains('\n'));
    assert!(text.starts_with("{\"accepted_base_commit\":"));
    assert!(text.ends_with("\"verdict\":\"allow\"}"));
}

#[test]
fn positive_key_rotation_epoch1_to_epoch2_and_stale_epoch_fails_closed() {
    let expected = sample_expected();
    let (env_epoch1, _tr_epoch1) = sign_ed25519_fixture(&expected, 1, true, None);
    let (env_epoch2, tr_epoch2) = sign_ed25519_fixture(&expected, 2, true, None);

    // Epoch 2 receipt verifies under epoch 2 trust root.
    let ok = verify_admission_receipt(
        &env_epoch2,
        &tr_epoch2,
        &expected,
        SAMPLE_NOW,
        DEFAULT_ADMISSION_CLOCK_SKEW_SECS,
        None,
    )
    .expect("epoch 2 receipt must pass under active_epoch=2");
    assert_eq!(ok.key_epoch, 2);

    // Stale epoch 1 receipt fails closed against active_epoch=2.
    let err = verify_admission_receipt(
        &env_epoch1,
        &tr_epoch2,
        &expected,
        SAMPLE_NOW,
        DEFAULT_ADMISSION_CLOCK_SKEW_SECS,
        None,
    )
    .unwrap_err();
    assert_eq!(err.code(), "ADMISSION_STALE_KEY_EPOCH");
}

#[test]
fn negative_tampered_copied_forged_substituted_revoked_expired_and_malformed_fail_closed() {
    let expected = sample_expected();
    let (valid_env, valid_tr) = sign_ed25519_fixture(&expected, 1, false, None);

    // 1. Forged signature (bit flip).
    let mut forged = valid_env.clone();
    let mut sig_bytes = decapod::core::crypto_agility::decode_hex(&forged.signature_hex).unwrap();
    sig_bytes[0] ^= 0xff;
    forged.signature_hex = encode_hex_lower(&sig_bytes);
    assert_eq!(
        verify_admission_receipt(&forged, &valid_tr, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_SIGNATURE_INVALID"
    );

    // 2. Substituted public key (attacker substitutes their own pubkey without matching pinned fingerprint).
    let rng = SystemRandom::new();
    let other_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let other_kp = Ed25519KeyPair::from_pkcs8(other_pkcs8.as_ref()).unwrap();
    let mut sub_tr = valid_tr.clone();
    sub_tr.public_key_b64 = base64_std_encode(other_kp.public_key().as_ref());
    assert_eq!(
        verify_admission_receipt(&valid_env, &sub_tr, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_PUBLIC_KEY_FINGERPRINT_MISMATCH"
    );

    // 3. Envelope public key fingerprint mismatch.
    let mut env_bad_fp = valid_env.clone();
    env_bad_fp.public_key_fingerprint =
        "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_string();
    assert_eq!(
        verify_admission_receipt(&env_bad_fp, &valid_tr, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_PUBLIC_KEY_FINGERPRINT_MISMATCH"
    );

    // 4. Revoked, suspended, and superseded trust roots fail closed.
    for (state, code) in [
        ("revoked", "ADMISSION_KEY_REVOKED"),
        ("suspended", "ADMISSION_KEY_SUSPENDED"),
        ("superseded", "ADMISSION_KEY_SUPERSEDED"),
    ] {
        let mut tr = valid_tr.clone();
        tr.lifecycle_state = state.to_string();
        assert_eq!(
            verify_admission_receipt(&valid_env, &tr, &expected, SAMPLE_NOW, 300, None)
                .unwrap_err()
                .code(),
            code
        );
    }

    // 5. Expired and not-yet-valid receipts fail closed.
    assert_eq!(
        verify_admission_receipt(
            &valid_env,
            &valid_tr,
            &expected,
            valid_env.payload.expires_at_epoch + 301,
            300,
            None,
        )
        .unwrap_err()
        .code(),
        "ADMISSION_RECEIPT_EXPIRED"
    );
    assert_eq!(
        verify_admission_receipt(
            &valid_env,
            &valid_tr,
            &expected,
            valid_env.payload.issued_at_epoch - 301,
            300,
            None,
        )
        .unwrap_err()
        .code(),
        "ADMISSION_RECEIPT_NOT_YET_VALID"
    );

    // 6. Copied receipt from another commit, tree, predecessor, branch, repo, tenant, policy, manifest, release fp, checkpoints.
    type ExpectedMutator = fn(&mut ExpectedAdmissionCandidate);
    let mismatch_cases: &[(&str, ExpectedMutator)] = &[
        ("ADMISSION_CANDIDATE_COMMIT_MISMATCH", |e| {
            e.candidate_commit = "9".repeat(40);
        }),
        ("ADMISSION_CANDIDATE_TREE_MISMATCH", |e| {
            e.candidate_tree = "8".repeat(40);
        }),
        ("ADMISSION_ACCEPTED_BASE_COMMIT_MISMATCH", |e| {
            e.accepted_base_commit = "7".repeat(40);
        }),
        ("ADMISSION_ACCEPTED_BASE_TREE_MISMATCH", |e| {
            e.accepted_base_tree = "6".repeat(40);
        }),
        ("ADMISSION_TARGET_REF_MISMATCH", |e| {
            e.target_ref = "refs/heads/release".to_string();
        }),
        ("ADMISSION_PROJECT_ID_MISMATCH", |e| {
            e.project_id = "other/repo".to_string();
        }),
        ("ADMISSION_TENANT_ID_MISMATCH", |e| {
            e.tenant_id = "tenant_other".to_string();
        }),
        ("ADMISSION_POLICY_DIGEST_MISMATCH", |e| {
            e.policy_digest = sha256_prefixed(b"other-policy");
        }),
        ("ADMISSION_MANIFEST_DIGEST_MISMATCH", |e| {
            e.manifest_digest = sha256_prefixed(b"other-manifest");
        }),
        ("ADMISSION_RELEASE_FINGERPRINTS_MISMATCH", |e| {
            e.release_fingerprints_digest = sha256_prefixed(b"tampered-entrypoint");
        }),
        ("ADMISSION_CHECKPOINTS_DIGEST_MISMATCH", |e| {
            e.checkpoints_digest = sha256_prefixed(b"other-checkpoints");
        }),
    ];
    for (expected_code, mutate) in mismatch_cases {
        let mut altered = expected.clone();
        mutate(&mut altered);
        assert_eq!(
            verify_admission_receipt(&valid_env, &valid_tr, &altered, SAMPLE_NOW, 300, None)
                .unwrap_err()
                .code(),
            *expected_code
        );
    }

    // 7. Tampered payload with stale payload_sha256 fails closed.
    let mut tampered_payload = valid_env.clone();
    tampered_payload.payload.task_id = "feat_tampered".to_string();
    assert_eq!(
        verify_admission_receipt(
            &tampered_payload,
            &valid_tr,
            &expected,
            SAMPLE_NOW,
            300,
            None
        )
        .unwrap_err()
        .code(),
        "ADMISSION_PAYLOAD_DIGEST_MISMATCH"
    );

    // 8. Re-signed with verdict != "allow", empty evidence_digests, or malformed evidence_digests all fail closed.
    let resign =
        |mut payload: AdmissionReceiptPayload| -> (AdmissionReceiptEnvelope, PinnedTrustRoot) {
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
            let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
            let pk = kp.public_key().as_ref().to_vec();
            let fp = compute_public_key_fingerprint(&pk);
            payload.key_id = "k-resign".to_string();
            let canonical = payload.canonical_payload_bytes().unwrap();
            let sig = kp.sign(&build_signing_input(&canonical));
            let env = AdmissionReceiptEnvelope {
                schema: ADMISSION_RECEIPT_ENVELOPE_SCHEMA.to_string(),
                payload_sha256: sha256_prefixed(&canonical),
                payload,
                sig_alg: "ed25519".to_string(),
                key_id: "k-resign".to_string(),
                key_epoch: 1,
                public_key_fingerprint: fp.clone(),
                signature_hex: encode_hex_lower(sig.as_ref()),
                pq_sig_alg: None,
                pq_signature_hex: None,
            };
            let tr = PinnedTrustRoot {
                tenant_id: expected.tenant_id.clone(),
                project_id: expected.project_id.clone(),
                scope_id: "scope_acme_prod".to_string(),
                key_id: "k-resign".to_string(),
                active_epoch: 1,
                min_accepted_epoch: 1,
                lifecycle_state: "active".to_string(),
                sig_alg: "ed25519".to_string(),
                public_key_encoding: "raw_base64".to_string(),
                public_key_b64: base64_std_encode(&pk),
                public_key_fingerprint: fp,
                policy_digest: Some(expected.policy_digest.clone()),
                pq_public_key_b64: None,
            };
            (env, tr)
        };

    let mut deny_payload = sample_payload(&expected, "ed25519", "k-resign", 1);
    deny_payload.verdict = "deny".to_string();
    let (env, tr) = resign(deny_payload);
    assert_eq!(
        verify_admission_receipt(&env, &tr, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_VERDICT_DENIED"
    );

    let mut empty_ev = sample_payload(&expected, "ed25519", "k-resign", 1);
    empty_ev.evidence_digests.clear();
    let (env, tr) = resign(empty_ev);
    assert_eq!(
        verify_admission_receipt(&env, &tr, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_EVIDENCE_DIGESTS_EMPTY"
    );

    for bad_digest in [
        "not-a-digest",
        "sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
        "sha256:1234",
    ] {
        let mut malformed_ev = sample_payload(&expected, "ed25519", "k-resign", 1);
        malformed_ev.evidence_digests = vec![bad_digest.to_string()];
        let (env, tr) = resign(malformed_ev);
        assert_eq!(
            verify_admission_receipt(&env, &tr, &expected, SAMPLE_NOW, 300, None)
                .unwrap_err()
                .code(),
            "ADMISSION_EVIDENCE_DIGEST_MALFORMED"
        );
    }
}

#[test]
fn hybrid_pq_verifies_with_backend_and_fails_closed_without_pq_sig_or_backend() {
    let expected = sample_expected();
    let ed_pq = TestPqBackend {
        alg: SignatureAlgorithm::HybridEd25519MlDsa65,
    };
    let (env_ed, tr_ed) = sign_ed25519_fixture(&expected, 1, true, Some(&ed_pq));

    // Positive: hybrid Ed25519+ML-DSA-65 passes with backend.
    let verified =
        verify_admission_receipt(&env_ed, &tr_ed, &expected, SAMPLE_NOW, 300, Some(&ed_pq))
            .expect("hybrid Ed25519+ML-DSA-65 must verify");
    assert!(verified.pq_verified);
    assert_eq!(
        verified.crypto_agility.sig_alg,
        SignatureAlgorithm::HybridEd25519MlDsa65
    );

    // Positive: hybrid ECDSA P-256+ML-DSA-65 passes with backend.
    let p256_pq = TestPqBackend {
        alg: SignatureAlgorithm::HybridEcdsaP256MlDsa65,
    };
    let (env_p256, tr_p256) = sign_p256_fixture(&expected, 1, true, false, Some(&p256_pq));
    let verified_p256 = verify_admission_receipt(
        &env_p256,
        &tr_p256,
        &expected,
        SAMPLE_NOW,
        300,
        Some(&p256_pq),
    )
    .expect("hybrid ECDSA P-256+ML-DSA-65 must verify");
    assert!(verified_p256.pq_verified);
    assert_eq!(
        verified_p256.crypto_agility.sig_alg,
        SignatureAlgorithm::HybridEcdsaP256MlDsa65
    );

    // Negative: missing PQ backend fails closed!
    assert_eq!(
        verify_admission_receipt(&env_ed, &tr_ed, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_PQ_BACKEND_UNAVAILABLE"
    );

    // Negative: missing PQ signature fails closed!
    let mut missing_sig = env_ed.clone();
    missing_sig.pq_signature_hex = None;
    assert_eq!(
        verify_admission_receipt(
            &missing_sig,
            &tr_ed,
            &expected,
            SAMPLE_NOW,
            300,
            Some(&ed_pq)
        )
        .unwrap_err()
        .code(),
        "ADMISSION_PQ_SIGNATURE_MISSING"
    );

    // Negative: tampered PQ signature fails closed!
    let mut bad_pq = env_ed.clone();
    bad_pq.pq_signature_hex = Some("00".repeat(64));
    assert_eq!(
        verify_admission_receipt(&bad_pq, &tr_ed, &expected, SAMPLE_NOW, 300, Some(&ed_pq))
            .unwrap_err()
            .code(),
        "ADMISSION_PQ_SIGNATURE_INVALID"
    );
}

fn git_cmd(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .expect("git execution");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn detached_receipt_outside_checkout_preserves_commit_hash_and_detects_entrypoint_tamper() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("checkout");
    let data_root = tmp.path().join("external-data");
    fs::create_dir_all(repo.join(".decapod/managed/specs")).unwrap();
    fs::write(
        repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"local\"\nproduct_name = \"demo\"\n",
    )
    .unwrap();
    fs::write(repo.join("AGENTS.md"), "# AGENTS\n").unwrap();
    fs::write(repo.join("CLAUDE.md"), "# CLAUDE\n").unwrap();
    fs::write(repo.join("GEMINI.md"), "# GEMINI\n").unwrap();
    fs::write(repo.join("CODEX.md"), "# CODEX\n").unwrap();

    git_cmd(&repo, &["init", "-b", "main"]);
    git_cmd(&repo, &["config", "user.name", "Test"]);
    git_cmd(&repo, &["config", "user.email", "test@example.invalid"]);
    git_cmd(&repo, &["add", "."]);
    git_cmd(&repo, &["commit", "-m", "init"]);

    let commit_before = git_cmd(&repo, &["rev-parse", "HEAD"]);
    let tree_before = git_cmd(&repo, &["rev-parse", "HEAD^{tree}"]);
    let fp_before = compute_release_fingerprints_digest(&repo).unwrap();

    let mut expected = sample_expected();
    expected.candidate_commit = commit_before.clone();
    expected.candidate_tree = tree_before.clone();
    expected.release_fingerprints_digest = fp_before.clone();

    let (envelope, trust_root) = sign_ed25519_fixture(&expected, 1, false, None);
    let written = write_detached_receipt(&data_root, &commit_before, &envelope).unwrap();
    assert_eq!(written, detached_receipt_path(&data_root, &commit_before));
    assert!(!written.starts_with(&repo));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&written).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Checkout remains completely clean and commit hash is unchanged.
    assert!(git_cmd(&repo, &["status", "--porcelain"]).is_empty());
    assert_eq!(git_cmd(&repo, &["rev-parse", "HEAD"]), commit_before);

    let loaded = read_detached_receipt(&written).unwrap();
    assert_eq!(loaded, envelope);

    // Tampering an entrypoint file alters release_fingerprints_digest and fails verification.
    fs::write(repo.join("AGENTS.md"), "# AGENTS TAMPERED\n").unwrap();
    let fp_after = compute_release_fingerprints_digest(&repo).unwrap();
    assert_ne!(fp_before, fp_after);
    expected.release_fingerprints_digest = fp_after;
    assert_eq!(
        verify_admission_receipt(&loaded, &trust_root, &expected, SAMPLE_NOW, 300, None)
            .unwrap_err()
            .code(),
        "ADMISSION_RELEASE_FINGERPRINTS_MISMATCH"
    );
}

#[test]
fn local_backend_remains_offline_with_zero_manifest_or_effective_config_drift() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("local-repo");
    fs::create_dir_all(repo.join(".decapod/managed/specs")).unwrap();
    fs::write(
        repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"local\"\nproduct_name = \"local-app\"\nbase_branch = \"main\"\n",
    )
    .unwrap();
    fs::write(repo.join(".decapod/managed/specs/INTENT.md"), "# Intent\n").unwrap();

    // Manifest omits assurance_* fields completely in local mode.
    let manifest = refresh_specs_manifest(&repo, &[]).unwrap();
    assert_eq!(manifest.schema_version, "1.1.0");
    assert!(manifest.assurance_key_id.is_none());
    assert!(manifest.assurance_key_epoch.is_none());
    assert!(manifest.assurance_public_key_fingerprint.is_none());
    let manifest_raw = fs::read_to_string(repo.join(".decapod/managed/.manifest.json")).unwrap();
    assert!(!manifest_raw.contains("assurance_key_id"));
    assert!(!manifest_raw.contains("assurance_key_epoch"));
    assert!(!manifest_raw.contains("assurance_public_key_fingerprint"));

    // Legacy ProjectSpecsManifest JSON without assurance_* fields still deserializes cleanly.
    let reparsed: ProjectSpecsManifest = serde_json::from_str(&manifest_raw).unwrap();
    assert!(reparsed.assurance_key_id.is_none());

    // EffectiveConfigV1 omits assurance in local mode and performs zero network egress.
    let effective = resolve_effective_config(&repo, &EffectiveConfigQuery::default()).unwrap();
    assert!(effective.assurance.is_none());
    assert!(effective.backend.offline_local_first);
    assert!(!effective.backend.network_egress_performed);
    let eff_json = serde_json::to_string(&effective).unwrap();
    assert!(!eff_json.contains("\"assurance\""));

    // Backward compatibility: legacy EffectiveConfigV1 payload omitting `assurance` deserializes cleanly.
    let reparsed_eff: EffectiveConfigV1 = serde_json::from_str(&eff_json).unwrap();
    assert!(reparsed_eff.assurance.is_none());
}

struct FakeAdmissionTransport {
    expected_op: String,
    response: Value,
    recorded_ops: Mutex<Vec<String>>,
}

impl ProofControlTransport for FakeAdmissionTransport {
    fn write_control(&self, op_name: &str, _payload: &Value) -> Result<Value, CloudControlError> {
        self.recorded_ops.lock().unwrap().push(op_name.to_string());
        assert_eq!(op_name, self.expected_op);
        Ok(self.response.clone())
    }

    fn read_control(&self, op_name: &str, _payload: &Value) -> Result<Value, CloudControlError> {
        self.recorded_ops.lock().unwrap().push(op_name.to_string());
        assert_eq!(op_name, self.expected_op);
        Ok(self.response.clone())
    }
}

#[test]
fn cloud_proof_admission_receipt_issue_and_get_rpc_helpers() {
    let expected = sample_expected();
    let (envelope, _tr) = sign_ed25519_fixture(&expected, 1, false, None);

    let issue_transport = FakeAdmissionTransport {
        expected_op: ADMISSION_RECEIPT_ISSUE_OP.to_string(),
        response: json!({ "found": true, "receipt": envelope }),
        recorded_ops: Mutex::new(Vec::new()),
    };
    let issued = issue_admission_receipt(
        &issue_transport,
        &AdmissionReceiptIssueRequest {
            project_id: expected.project_id.clone(),
            operation_id: "op_1".to_string(),
            task_id: "feat_1".to_string(),
            task_revision: 3,
            fencing_generation: 7,
            candidate_commit: expected.candidate_commit.clone(),
            candidate_tree: expected.candidate_tree.clone(),
            accepted_base_commit: expected.accepted_base_commit.clone(),
            accepted_base_tree: expected.accepted_base_tree.clone(),
            target_ref: expected.target_ref.clone(),
            policy_digest: expected.policy_digest.clone(),
            manifest_digest: expected.manifest_digest.clone(),
            release_fingerprints_digest: expected.release_fingerprints_digest.clone(),
            checkpoints_digest: expected.checkpoints_digest.clone(),
            intent_digest: SAMPLE_INTENT_DIGEST.to_string(),
            remote_identity_digest: SAMPLE_REMOTE_DIGEST.to_string(),
            evidence_digests: vec![SAMPLE_EVIDENCE_DIGEST.to_string()],
            request_nonce: "nonce_1".to_string(),
        },
    )
    .expect("issue_admission_receipt");
    assert_eq!(issued, envelope);
    assert_eq!(
        issue_transport.recorded_ops.lock().unwrap().as_slice(),
        &[ADMISSION_RECEIPT_ISSUE_OP.to_string()]
    );

    let get_transport = FakeAdmissionTransport {
        expected_op: ADMISSION_RECEIPT_GET_OP.to_string(),
        response: json!({ "found": true, "receipt": envelope }),
        recorded_ops: Mutex::new(Vec::new()),
    };
    let fetched = get_admission_receipt(
        &get_transport,
        &AdmissionReceiptGetRequest {
            project_id: expected.project_id.clone(),
            candidate_commit: expected.candidate_commit.clone(),
            candidate_tree: Some(expected.candidate_tree.clone()),
            accepted_base_commit: Some(expected.accepted_base_commit.clone()),
            target_ref: Some(expected.target_ref.clone()),
        },
    )
    .expect("get_admission_receipt")
    .expect("receipt present");
    assert_eq!(fetched, envelope);
}

struct MockDarkmatterHost {
    assurance: Option<EffectiveAssuranceConfig>,
    fetched_receipt: Option<AdmissionReceiptEnvelope>,
    fetch_calls: usize,
    now_epoch: u64,
}

impl Host for MockDarkmatterHost {
    fn project_check(&mut self, _: &RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> {
        Ok(ProjectPrerequisites::Passed)
    }

    fn accepted_target(&mut self, _: &str, _: &str, _: &RuntimeBudget<'_>) -> io::Result<String> {
        unreachable!()
    }

    fn select(
        &mut self,
        _: &CurrentProject,
        _: &RuntimeBudget<'_>,
    ) -> Result<ExecutionSelection, Vec<Blocker>> {
        unreachable!()
    }

    fn execute(
        &mut self,
        _: &CurrentProject,
        _: &ExecutionSelection,
        _: &ExpectedPlan,
        _: &decapod::core::readiness_evidence::MaterialIdentity,
        _: &Path,
        _: &RuntimeBudget<'_>,
    ) -> io::Result<ExecutedSuite> {
        unreachable!()
    }

    fn effective_assurance_config(
        &self,
        _repo_root: &Path,
    ) -> io::Result<Option<EffectiveAssuranceConfig>> {
        Ok(self.assurance.clone())
    }

    fn fetch_admission_receipt(
        &mut self,
        _repo_root: &Path,
        _request: &AdmissionReceiptGetRequest,
    ) -> io::Result<Option<AdmissionReceiptEnvelope>> {
        self.fetch_calls += 1;
        Ok(self.fetched_receipt.clone())
    }

    fn admission_now_epoch(&self) -> u64 {
        self.now_epoch
    }
}

fn setup_git_repo_for_validation(backend: &str) -> (tempfile::TempDir, Options, PathBuf, String) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let evidence = tmp.path().join("evidence");
    let data_root = tmp.path().join("gov-data");
    fs::create_dir_all(repo.join(".decapod/managed/specs")).unwrap();
    fs::create_dir_all(&evidence).unwrap();
    fs::create_dir_all(&data_root).unwrap();

    fs::write(
        repo.join(".decapod/config.toml"),
        format!(
            "schema_version = \"1.0.0\"\n[repo]\nbackend = \"{backend}\"\nproduct_name = \"demo\"\nbase_branch = \"main\"\n"
        ),
    )
    .unwrap();
    fs::write(
        repo.join(".decapod/governance.json"),
        b"{\"sections\":{\"artifacts\":{\"checkpoints\":[]}}}\n",
    )
    .unwrap();
    fs::write(
        repo.join(".decapod/managed/.manifest.json"),
        b"{\"schema_version\":\"1.1.0\"}\n",
    )
    .unwrap();
    fs::write(repo.join("AGENTS.md"), "# AGENTS\n").unwrap();

    git_cmd(&repo, &["init", "-b", "main"]);
    git_cmd(&repo, &["config", "user.name", "Test"]);
    git_cmd(&repo, &["config", "user.email", "test@example.invalid"]);
    git_cmd(&repo, &["add", "."]);
    git_cmd(&repo, &["commit", "-m", "base"]);
    let base_sha = git_cmd(&repo, &["rev-parse", "HEAD"]);
    git_cmd(
        &repo,
        &["update-ref", "refs/remotes/origin/main", &base_sha],
    );

    let options = Options {
        root: repo.canonicalize().unwrap(),
        git: PathBuf::from("/usr/bin/git").canonicalize().unwrap(),
        repository: "acme/service".to_string(),
        base_branch: "main".to_string(),
        accepted_base_ref: "refs/remotes/origin/main".to_string(),
        evidence_parent: evidence,
        timeout: Duration::from_secs(60),
        max_input_bytes: 64 * 1024 * 1024,
        max_files: 1000,
        max_output_bytes: 1024 * 1024,
        target: None,
    };
    (tmp, options, data_root, base_sha)
}

#[test]
fn validation_runtime_darkmatter_assurance_enforcement_and_local_invariance() {
    let cancel = Cancellation::default();

    // 1. Local repo: zero calls to fetch, returns Ok(None) even if host would report revoked.
    let (_tmp_local, opts_local, data_local, sha_local) = setup_git_repo_for_validation("local");
    let mut local_host = MockDarkmatterHost {
        assurance: Some(EffectiveAssuranceConfig {
            mode: "required".to_string(),
            protection_state: "revoked".to_string(),
            scope_id: "scope_acme_prod".to_string(),
            key_id: "k1".to_string(),
            key_epoch: 1,
            sig_alg: "ed25519".to_string(),
            public_key_encoding: "raw_base64".to_string(),
            public_key_b64: String::new(),
            public_key_fingerprint: String::new(),
            policy_digest: None,
            revocation_epoch: 1,
            tenant_id: Some("tenant_acme".to_string()),
            pq_public_key_b64: None,
        }),
        fetched_receipt: None,
        fetch_calls: 0,
        now_epoch: SAMPLE_NOW,
    };
    let budget = decapod::core::validation_runtime::RuntimeBudget::bounded(
        Duration::from_secs(30),
        &cancel,
        1024 * 1024,
        64 * 1024 * 1024,
    );
    let res = verify_darkmatter_admission_for_candidate(
        &opts_local,
        &mut local_host,
        &data_local,
        &sha_local,
        &sha_local,
        &budget,
    )
    .unwrap();
    assert!(res.is_none());
    assert_eq!(local_host.fetch_calls, 0);

    // 2. Darkmatter repo with protection_state = "not_configured": preserved unchanged.
    let (_tmp_dm, opts_dm, data_dm, sha_dm) = setup_git_repo_for_validation("darkmatter");
    let mut unconfigured_host = MockDarkmatterHost {
        assurance: Some(EffectiveAssuranceConfig {
            mode: "optional".to_string(),
            protection_state: "not_configured".to_string(),
            scope_id: "scope_acme_prod".to_string(),
            key_id: String::new(),
            key_epoch: 0,
            sig_alg: "ed25519".to_string(),
            public_key_encoding: "raw_base64".to_string(),
            public_key_b64: String::new(),
            public_key_fingerprint: String::new(),
            policy_digest: None,
            revocation_epoch: 0,
            tenant_id: Some("tenant_acme".to_string()),
            pq_public_key_b64: None,
        }),
        fetched_receipt: None,
        fetch_calls: 0,
        now_epoch: SAMPLE_NOW,
    };
    assert!(
        verify_darkmatter_admission_for_candidate(
            &opts_dm,
            &mut unconfigured_host,
            &data_dm,
            &sha_dm,
            &sha_dm,
            &budget,
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(unconfigured_host.fetch_calls, 0);

    // 3. Darkmatter repo with revoked / suspended assurance fails closed with exact blocker.
    for (state, expected_code) in [
        ("revoked", "ADMISSION_KEY_REVOKED"),
        ("suspended", "ADMISSION_KEY_SUSPENDED"),
    ] {
        let mut h = MockDarkmatterHost {
            assurance: Some(EffectiveAssuranceConfig {
                mode: "required".to_string(),
                protection_state: state.to_string(),
                scope_id: "scope_acme_prod".to_string(),
                key_id: "k1".to_string(),
                key_epoch: 1,
                sig_alg: "ed25519".to_string(),
                public_key_encoding: "raw_base64".to_string(),
                public_key_b64: String::new(),
                public_key_fingerprint: String::new(),
                policy_digest: None,
                revocation_epoch: 1,
                tenant_id: Some("tenant_acme".to_string()),
                pq_public_key_b64: None,
            }),
            fetched_receipt: None,
            fetch_calls: 0,
            now_epoch: SAMPLE_NOW,
        };
        let err = verify_darkmatter_admission_for_candidate(
            &opts_dm, &mut h, &data_dm, &sha_dm, &sha_dm, &budget,
        )
        .unwrap_err();
        assert!(
            err.to_string().starts_with(expected_code),
            "expected {expected_code}, got {err}"
        );
    }

    // 4. Darkmatter repo with protection_state = "protected": auto-fetches, persists 0600 outside worktree, verifies!
    let tree_dm = git_cmd(&opts_dm.root, &["rev-parse", "HEAD^{tree}"]);
    let config_bytes = fs::read(opts_dm.root.join(".decapod/config.toml")).unwrap();
    let expected = ExpectedAdmissionCandidate {
        candidate_commit: sha_dm.clone(),
        candidate_tree: tree_dm.clone(),
        accepted_base_commit: sha_dm.clone(),
        accepted_base_tree: tree_dm,
        target_ref: "refs/heads/main".to_string(),
        project_id: "acme/service".to_string(),
        tenant_id: "tenant_acme".to_string(),
        policy_digest: compute_policy_digest(&config_bytes),
        manifest_digest: compute_manifest_digest(&opts_dm.root).unwrap(),
        release_fingerprints_digest: compute_release_fingerprints_digest(&opts_dm.root).unwrap(),
        checkpoints_digest: compute_checkpoints_digest(&opts_dm.root).unwrap(),
    };
    let (env, tr) = sign_ed25519_fixture(&expected, 1, true, None);
    let assurance = EffectiveAssuranceConfig {
        mode: "required".to_string(),
        protection_state: "protected".to_string(),
        scope_id: tr.scope_id.clone(),
        key_id: tr.key_id.clone(),
        key_epoch: tr.active_epoch,
        sig_alg: tr.sig_alg.clone(),
        public_key_encoding: tr.public_key_encoding.clone(),
        public_key_b64: tr.public_key_b64.clone(),
        public_key_fingerprint: tr.public_key_fingerprint.clone(),
        policy_digest: tr.policy_digest.clone(),
        revocation_epoch: 1,
        tenant_id: Some("tenant_acme".to_string()),
        pq_public_key_b64: None,
    };

    // Missing receipt on remote fails closed with ADMISSION_RECEIPT_MISSING.
    let mut missing_host = MockDarkmatterHost {
        assurance: Some(assurance.clone()),
        fetched_receipt: None,
        fetch_calls: 0,
        now_epoch: SAMPLE_NOW,
    };
    let err = verify_darkmatter_admission_for_candidate(
        &opts_dm,
        &mut missing_host,
        &data_dm,
        &sha_dm,
        &sha_dm,
        &budget,
    )
    .unwrap_err();
    assert!(err.to_string().starts_with("ADMISSION_RECEIPT_MISSING"));
    assert_eq!(missing_host.fetch_calls, 1);

    // Present receipt on remote: fetches once, persists 0600 outside checkout, verifies, and reuses cached detached receipt on second call.
    let mut protected_host = MockDarkmatterHost {
        assurance: Some(assurance),
        fetched_receipt: Some(env),
        fetch_calls: 0,
        now_epoch: SAMPLE_NOW,
    };
    let verified = verify_darkmatter_admission_for_candidate(
        &opts_dm,
        &mut protected_host,
        &data_dm,
        &sha_dm,
        &sha_dm,
        &budget,
    )
    .unwrap()
    .expect("verified receipt");
    assert!(verified.verified);
    assert_eq!(protected_host.fetch_calls, 1);
    assert!(detached_receipt_path(&data_dm, &sha_dm).is_file());
    assert!(git_cmd(&opts_dm.root, &["status", "--porcelain"]).is_empty());

    let verified_again = verify_darkmatter_admission_for_candidate(
        &opts_dm,
        &mut protected_host,
        &data_dm,
        &sha_dm,
        &sha_dm,
        &budget,
    )
    .unwrap()
    .expect("verified receipt from detached cache");
    assert!(verified_again.verified);
    assert_eq!(protected_host.fetch_calls, 1);
}

#[test]
fn offline_verify_admission_cli_passes_valid_and_fails_closed_on_tamper() {
    let bin = env!("CARGO_BIN_EXE_decapod");
    let tmp = tempfile::tempdir().unwrap();
    let expected = sample_expected();
    let (env, tr) = sign_ed25519_fixture(&expected, 1, true, None);

    let receipt_path = tmp.path().join("receipt.json");
    let trust_root_path = tmp.path().join("trust-root.json");
    fs::write(&receipt_path, serde_json::to_vec_pretty(&env).unwrap()).unwrap();
    fs::write(&trust_root_path, serde_json::to_vec_pretty(&tr).unwrap()).unwrap();

    // Positive: pure offline CLI exits 0 with JSON verdict.
    let ok_out = Command::new(bin)
        .current_dir(tmp.path())
        .args([
            "verify-admission",
            "--receipt",
            receipt_path.to_str().unwrap(),
            "--trust-root",
            trust_root_path.to_str().unwrap(),
            "--candidate-commit",
            &expected.candidate_commit,
            "--candidate-tree",
            &expected.candidate_tree,
            "--accepted-base-commit",
            &expected.accepted_base_commit,
            "--accepted-base-tree",
            &expected.accepted_base_tree,
            "--target-ref",
            &expected.target_ref,
            "--policy-digest",
            &expected.policy_digest,
            "--manifest-digest",
            &expected.manifest_digest,
            "--release-fingerprints-digest",
            &expected.release_fingerprints_digest,
            "--checkpoints-digest",
            &expected.checkpoints_digest,
            "--now-epoch",
            &SAMPLE_NOW.to_string(),
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod verify-admission");
    assert!(
        ok_out.status.success(),
        "verify-admission failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ok_out.stdout),
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&ok_out.stdout).unwrap();
    assert_eq!(parsed["verified"], json!(true));
    assert_eq!(parsed["status"], json!("verified"));
    assert_eq!(parsed["offline"], json!(true));

    // Negative: wrong release-fingerprints-digest exits non-zero with typed error code.
    let bad_out = Command::new(bin)
        .current_dir(tmp.path())
        .args([
            "verify-admission",
            "--receipt",
            receipt_path.to_str().unwrap(),
            "--trust-root",
            trust_root_path.to_str().unwrap(),
            "--candidate-commit",
            &expected.candidate_commit,
            "--candidate-tree",
            &expected.candidate_tree,
            "--accepted-base-commit",
            &expected.accepted_base_commit,
            "--accepted-base-tree",
            &expected.accepted_base_tree,
            "--target-ref",
            &expected.target_ref,
            "--policy-digest",
            &expected.policy_digest,
            "--manifest-digest",
            &expected.manifest_digest,
            "--release-fingerprints-digest",
            &sha256_prefixed(b"tampered"),
            "--checkpoints-digest",
            &expected.checkpoints_digest,
            "--now-epoch",
            &SAMPLE_NOW.to_string(),
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod verify-admission negative");
    assert!(!bad_out.status.success());
    let bad_parsed: Value = serde_json::from_slice(&bad_out.stdout).unwrap();
    assert_eq!(bad_parsed["verified"], json!(false));
    assert_eq!(bad_parsed["status"], json!("rejected"));
    assert_eq!(
        bad_parsed["error_code"],
        json!("ADMISSION_RELEASE_FINGERPRINTS_MISMATCH")
    );

    // Negative: revoked trust root exits non-zero with ADMISSION_KEY_REVOKED.
    let mut revoked_tr = tr.clone();
    revoked_tr.lifecycle_state = "revoked".to_string();
    let revoked_tr_path = tmp.path().join("revoked-trust-root.json");
    fs::write(
        &revoked_tr_path,
        serde_json::to_vec_pretty(&revoked_tr).unwrap(),
    )
    .unwrap();
    let revoked_out = Command::new(bin)
        .current_dir(tmp.path())
        .args([
            "verify-admission",
            "--receipt",
            receipt_path.to_str().unwrap(),
            "--trust-root",
            revoked_tr_path.to_str().unwrap(),
            "--candidate-commit",
            &expected.candidate_commit,
            "--candidate-tree",
            &expected.candidate_tree,
            "--accepted-base-commit",
            &expected.accepted_base_commit,
            "--accepted-base-tree",
            &expected.accepted_base_tree,
            "--target-ref",
            &expected.target_ref,
            "--policy-digest",
            &expected.policy_digest,
            "--manifest-digest",
            &expected.manifest_digest,
            "--release-fingerprints-digest",
            &expected.release_fingerprints_digest,
            "--checkpoints-digest",
            &expected.checkpoints_digest,
            "--now-epoch",
            &SAMPLE_NOW.to_string(),
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod verify-admission revoked");
    assert!(!revoked_out.status.success());
    let revoked_parsed: Value = serde_json::from_slice(&revoked_out.stdout).unwrap();
    assert_eq!(revoked_parsed["error_code"], json!("ADMISSION_KEY_REVOKED"));
}
