//! Cryptographic Reference-Vector Conformance & Entrypoint Integrity Qualification (#2703).
//!
//! Independently verifies Decapod's shipped cryptographic and integrity primitives
//! against authoritative public standards and negative controls:
//! 1. NIST FIPS 202 SHA3-256 (pure-Rust Keccak-f[1600] implementation in `core::crypto_agility`),
//!    including empty, short, 448-bit, 896-bit, exact rate boundary (135/136/137 bytes),
//!    1,000,000-byte `'a'` input, domain-separation vs Keccak-256, and single-bit flips.
//! 2. RFC 8032 Section 7.1 Ed25519 test vectors (TEST 1, TEST 2, TEST 3) and
//!    `HybridCustodyEnvelope` signing/verification + tamper rejection.
//! 3. RFC 7638 / RFC 8037 Appendix A.3 OKP Ed25519 JWK canonical serialization and
//!    SHA-256 thumbprint (`jkt`), plus RFC 9449 DPoP (`htm`, `htu`, `ath`, `nonce`,
//!    `aud`, `iat` skew, replay guard, and `decapod_req` target/body/scope integrity).
//! 4. Constant-time `core::http_transport::verify_bearer_token` positive and negative controls.
//! 5. Stale-fingerprint self-hosting vs stable-downstream entrypoint qualification
//!    (`core::entrypoint_integrity::{validate_entrypoint, refresh_entrypoint_metadata}`).

use decapod::core::cloud_dpop::{
    DeviceKeyMaterial, DeviceKeyStorageBackend, DpopFullRequest, DpopReplayGuard,
    DpopRequestExpectation, MAX_DPOP_CLOCK_SKEW_SECONDS, PublicEd25519Jwk, base64url_decode,
    base64url_encode, canonical_dpop_htu, dpop_access_token_hash, dpop_body_sha256,
    dpop_target_sha256, verify_dpop_proof, verify_dpop_request_proof,
};
use decapod::core::crypto_agility::{
    CryptoAgilityDescriptor, HashAlgorithm, HybridCustodyEnvelope, HybridVerificationLevel,
    KemAlgorithm, SignatureAlgorithm, decode_hex, encode_hex_lower, hash_bytes_hex, sha3_256,
};
use decapod::core::entrypoint_integrity::{
    EntrypointAlignment, FindingKind, RELEASE_VERSION, USER_AUTHORED_END, USER_AUTHORED_START,
    canonical_template, classify_entrypoint_alignment, expected_fingerprint, fingerprint,
    refresh_entrypoint_metadata, render_entrypoint, render_entrypoint_for_release,
    validate_entrypoint,
};
use decapod::core::http_transport::verify_bearer_token;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::fs;

/// Build RFC 8410 PKCS#8 v2 DER encoding for an Ed25519 keypair from raw 32-byte
/// private seed and 32-byte public key so `ring::signature::Ed25519KeyPair::from_pkcs8`
/// and `DeviceKeyMaterial::from_pkcs8` accept exact RFC 8032 test vector keys.
fn ed25519_pkcs8_v2_der(seed: &[u8; 32], public_key: &[u8; 32]) -> Vec<u8> {
    // OneAsymmetricKey (PKCS#8 v2, RFC 5958 / RFC 8410):
    //   SEQUENCE (83 bytes)
    //     INTEGER 1 (v2)
    //     SEQUENCE { OID 1.3.101.112 (id-Ed25519) }
    //     OCTET STRING (34 bytes) { OCTET STRING (32 bytes) <seed> }
    //     [1] IMPLICIT BIT STRING (33 bytes) { 0x00 || <public_key> }
    let mut der = Vec::with_capacity(85);
    der.extend_from_slice(&[
        0x30, 0x53, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ]);
    der.extend_from_slice(seed);
    der.extend_from_slice(&[0xa1, 0x23, 0x03, 0x21, 0x00]);
    der.extend_from_slice(public_key);
    der
}

fn decode_hex_fixed<const N: usize>(hex: &str) -> [u8; N] {
    let bytes = decode_hex(hex).expect("valid hex vector");
    bytes
        .try_into()
        .unwrap_or_else(|v: Vec<u8>| panic!("expected {N} bytes, got {}", v.len()))
}

#[test]
fn nist_fips202_sha3_256_official_vectors_rate_boundaries_and_negative_controls() {
    // Official NIST FIPS 202 / CAVP SHA3-256 test vectors.
    let cases: &[(&str, &[u8], &str)] = &[
        (
            "empty",
            b"",
            "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a",
        ),
        (
            "abc",
            b"abc",
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532",
        ),
        (
            "448-bit",
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "41c0dba2a9d6240849100376a8235e2c82e1b9998a999e21db32dd97496d3376",
        ),
        (
            "896-bit",
            b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "916f6061fe879741ca6469b43971dfdb28b1a32dc36cb3254e812be27aad1d18",
        ),
    ];

    for (label, input, expected_hex) in cases {
        let observed = encode_hex_lower(&sha3_256(input));
        assert_eq!(
            observed, *expected_hex,
            "NIST FIPS 202 SHA3-256 mismatch for vector '{label}'"
        );
        let via_agility = hash_bytes_hex(HashAlgorithm::Sha3_256, input)
            .expect("Sha3_256 permitted by crypto_agility");
        assert_eq!(via_agility, *expected_hex);
    }

    // Exact Keccak-f[1600] SHA3-256 rate boundary (rate = 136 bytes): 135, 136, 137 bytes.
    let rate_cases: &[(&str, usize, &str)] = &[
        (
            "rate-1 (135 bytes)",
            135,
            "8094bb53c44cfb1e67b7c30447f9a1c33696d2463ecc1d9c92538913392843c9",
        ),
        (
            "exact rate (136 bytes)",
            136,
            "3fc5559f14db8e453a0a3091edbd2bc25e11528d81c66fa570a4efdcc2695ee1",
        ),
        (
            "rate+1 (137 bytes)",
            137,
            "f8d6846cedd2ccfadf15c5879ef95af724d799eed7391fb1c91f95344e738614",
        ),
    ];
    for (label, len, expected_hex) in rate_cases {
        let buf = vec![b'a'; *len];
        let observed = encode_hex_lower(&sha3_256(&buf));
        assert_eq!(
            observed, *expected_hex,
            "NIST FIPS 202 SHA3-256 rate-boundary mismatch for '{label}'"
        );
    }

    // 1,000,000 repetitions of 'a' (NIST FIPS 202 / CAVP LongMsg vector).
    let million_a = vec![b'a'; 1_000_000];
    assert_eq!(
        encode_hex_lower(&sha3_256(&million_a)),
        "5c8875ae474a3634ba4fd55ec85bffd661f32aca75c6d699d0cdcb6c115891c1",
        "NIST FIPS 202 SHA3-256 mismatch on 1,000,000 'a' bytes"
    );

    // Domain separation negative control: SHA3-256 (0x06) MUST NOT equal pre-FIPS Keccak-256 (0x01).
    assert_ne!(
        encode_hex_lower(&sha3_256(b"")),
        "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470",
        "SHA3-256 must use FIPS 202 domain separation byte 0x06, not Keccak-256 0x01"
    );

    // Single-bit flip negative controls across short, exact-rate, and multi-block inputs.
    for (label, base) in [
        ("abc", b"abc".to_vec()),
        ("rate_135", vec![b'a'; 135]),
        ("rate_136", vec![b'a'; 136]),
        ("rate_137", vec![b'a'; 137]),
    ] {
        let base_digest = sha3_256(&base);
        for &byte_idx in &[0usize, base.len() / 2, base.len() - 1] {
            let mut flipped = base.clone();
            flipped[byte_idx] ^= 0x01;
            let flipped_digest = sha3_256(&flipped);
            assert_ne!(
                base_digest, flipped_digest,
                "single-bit flip at byte {byte_idx} of '{label}' must alter SHA3-256 digest"
            );
        }
    }

    // Custody weak-hash refusal control: SHA-1 legacy git hash cannot hash custody payloads.
    let err = hash_bytes_hex(HashAlgorithm::Sha1LegacyGitOnly, b"abc").unwrap_err();
    assert!(
        err.contains("CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN"),
        "expected CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN, got: {err}"
    );
}

#[test]
fn rfc8032_ed25519_reference_vectors_and_hybrid_custody_envelope() {
    // Official RFC 8032 Section 7.1 Ed25519 test vectors (TEST 1, TEST 2, TEST 3).
    struct Rfc8032Vector {
        name: &'static str,
        seed_hex: &'static str,
        public_key_hex: &'static str,
        message_hex: &'static str,
        signature_hex: &'static str,
    }

    let vectors = [
        Rfc8032Vector {
            name: "RFC8032-TEST1-empty",
            seed_hex: "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            public_key_hex: "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            message_hex: "",
            signature_hex: "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
                            5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
        },
        Rfc8032Vector {
            name: "RFC8032-TEST2-1byte",
            seed_hex: "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
            public_key_hex: "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
            message_hex: "72",
            signature_hex: "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
                            085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        },
        Rfc8032Vector {
            name: "RFC8032-TEST3-2bytes",
            seed_hex: "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
            public_key_hex: "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
            message_hex: "af82",
            signature_hex: "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac\
                            18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        },
    ];

    for v in &vectors {
        let seed: [u8; 32] = decode_hex_fixed(v.seed_hex);
        let expected_pk: [u8; 32] = decode_hex_fixed(v.public_key_hex);
        let msg = decode_hex(v.message_hex).expect("message hex");
        let expected_sig: [u8; 64] = decode_hex_fixed(&v.signature_hex.replace(' ', ""));

        let pkcs8 = ed25519_pkcs8_v2_der(&seed, &expected_pk);
        let kp = Ed25519KeyPair::from_pkcs8(&pkcs8)
            .unwrap_or_else(|e| panic!("{} failed pkcs8 load: {e:?}", v.name));
        assert_eq!(
            kp.public_key().as_ref(),
            &expected_pk,
            "{}: derived public key mismatch",
            v.name
        );

        let sig = kp.sign(&msg);
        assert_eq!(
            sig.as_ref(),
            &expected_sig,
            "{}: deterministic Ed25519 signature mismatch",
            v.name
        );

        let verifier = UnparsedPublicKey::new(&ED25519, &expected_pk);
        verifier
            .verify(&msg, sig.as_ref())
            .unwrap_or_else(|_| panic!("{}: valid signature failed verification", v.name));

        // Negative control 1: single-bit flip in signature must fail verification.
        let mut tampered_sig = expected_sig;
        tampered_sig[0] ^= 0x01;
        assert!(
            verifier.verify(&msg, &tampered_sig).is_err(),
            "{}: single-bit flipped signature must fail closed",
            v.name
        );

        // Negative control 2: modified message must fail verification.
        let mut tampered_msg = msg.clone();
        tampered_msg.push(0x00);
        assert!(
            verifier.verify(&tampered_msg, &expected_sig).is_err(),
            "{}: modified message must fail closed",
            v.name
        );
    }

    // Bind RFC 8032 TEST 1 keypair through Decapod's HybridCustodyEnvelope (classical Ed25519 + SHA3-256).
    let seed1: [u8; 32] = decode_hex_fixed(vectors[0].seed_hex);
    let pk1: [u8; 32] = decode_hex_fixed(vectors[0].public_key_hex);
    let pkcs8_1 = ed25519_pkcs8_v2_der(&seed1, &pk1);
    let descriptor = CryptoAgilityDescriptor::new(
        SignatureAlgorithm::Ed25519,
        HashAlgorithm::Sha3_256,
        KemAlgorithm::None,
    )
    .expect("valid Ed25519 + SHA3-256 descriptor");

    let payload = b"decapod.crypto-agility.v1.rfc8032-conformance";
    let envelope = HybridCustodyEnvelope::sign(
        "conformance_receipt",
        descriptor,
        None,
        payload,
        "rfc8032-test1",
        Some(&pkcs8_1),
        None,
        None,
        None,
    )
    .expect("sign classical custody envelope");

    assert_eq!(
        envelope
            .verify(payload, Some(&pk1), None)
            .expect("verify classical custody envelope"),
        HybridVerificationLevel::ClassicalEd25519Verified
    );

    // Negative control: tampered payload or wrong public key must fail closed.
    assert!(
        envelope
            .verify(b"decapod.crypto-agility.v1.tampered", Some(&pk1), None)
            .is_err()
    );
    let pk2: [u8; 32] = decode_hex_fixed(vectors[1].public_key_hex);
    assert!(envelope.verify(payload, Some(&pk2), None).is_err());
}

#[test]
fn rfc7638_jwk_thumbprint_and_rfc9449_dpop_reference_vectors() {
    // RFC 8037 Appendix A.2 / A.3 Ed25519 public key (identical to RFC 8032 TEST 1 pubkey).
    let seed1: [u8; 32] =
        decode_hex_fixed("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
    let pk1: [u8; 32] =
        decode_hex_fixed("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");

    let jwk = PublicEd25519Jwk::from_public_bytes(&pk1).expect("valid 32-byte Ed25519 pubkey");
    assert_eq!(jwk.kty, "OKP");
    assert_eq!(jwk.crv, "Ed25519");
    assert_eq!(jwk.x, "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo");
    assert_eq!(
        jwk.canonical_rfc7638_json(),
        r#"{"crv":"Ed25519","kty":"OKP","x":"11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"}"#
    );
    // Exact RFC 8037 Appendix A.3 / RFC 7638 SHA-256 base64url JWK thumbprint.
    assert_eq!(
        jwk.thumbprint_jkt(),
        "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k"
    );

    // Negative controls on JWK construction & RFC 7638 canonicalization.
    assert!(PublicEd25519Jwk::from_public_bytes(&pk1[..31]).is_err());
    let mut pk_flipped = pk1;
    pk_flipped[31] ^= 0x01;
    assert_ne!(
        PublicEd25519Jwk::from_public_bytes(&pk_flipped)
            .expect("flipped pk")
            .thumbprint_jkt(),
        jwk.thumbprint_jkt()
    );
    let non_canonical_json =
        r#"{"kty":"OKP","crv":"Ed25519","x":"11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"}"#;
    assert_ne!(
        base64url_encode(&Sha256::digest(non_canonical_json.as_bytes())),
        jwk.thumbprint_jkt(),
        "RFC 7638 thumbprint requires lexicographical key ordering"
    );

    // RFC 9449 access token hash (`ath`), canonical `htu`, `target_sha256`, and `body_sha256`.
    let token = "Kz~8mIX1E2e5A0s3-t7w1";
    assert_eq!(
        dpop_access_token_hash(token).expect("ath"),
        "pp4_HsCCTNrJ-Mm0H2nSH_4A5SwwbijpxaybjO4nqs4"
    );
    assert!(dpop_access_token_hash("").is_err());
    assert!(dpop_access_token_hash("   ").is_err());

    assert_eq!(
        dpop_body_sha256(b""),
        "47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU"
    );
    assert_eq!(
        canonical_dpop_htu("https://API.DECAPODLABS.AI:443/v1/tasks?limit=10#frag")
            .expect("canonical htu"),
        "https://api.decapodlabs.ai/v1/tasks"
    );
    assert_eq!(
        dpop_target_sha256("https://api.decapodlabs.ai/v1/tasks?limit=10#a").expect("target a"),
        dpop_target_sha256("https://API.DECAPODLABS.AI:443/v1/tasks?limit=10#b").expect("target b"),
        "target_sha256 must normalize origin/default port and strip #fragment"
    );
    assert_ne!(
        dpop_target_sha256("https://api.decapodlabs.ai/v1/tasks?limit=10").expect("limit 10"),
        dpop_target_sha256("https://api.decapodlabs.ai/v1/tasks?limit=11").expect("limit 11"),
        "target_sha256 must bind exact query string"
    );

    // Full RFC 9449 + decapod_req roundtrip & negative controls using RFC 8032 TEST 1 device key.
    let pkcs8 = ed25519_pkcs8_v2_der(&seed1, &pk1);
    let now = 1_760_000_000i64;
    let key = DeviceKeyMaterial::from_pkcs8(pkcs8, DeviceKeyStorageBackend::PrivateFile0600, now)
        .expect("load RFC 8032 key into DeviceKeyMaterial");
    assert_eq!(key.jkt, "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k");

    let url = "https://api.decapodlabs.ai/v1/tasks?limit=10";
    let body = br#"{"action":"claim","task_id":"docs_01test"}"#;
    let nonce = "srv_nonce_rfc9449";
    let aud = "https://api.decapodlabs.ai";
    let scope = "repo:DecapodLabs/decapod";

    let full_req = DpopFullRequest::new("post", url, body)
        .with_access_token(token)
        .with_nonce(nonce)
        .with_audience(aud)
        .with_scope(scope)
        .with_now_secs(now);
    let proof = key
        .sign_dpop_request_proof(&full_req)
        .expect("sign RFC 9449 full-request DPoP proof");

    let mut replay_guard = DpopReplayGuard::new();
    let expected = DpopRequestExpectation::new("POST", url, now + 10)
        .with_access_token(token)
        .with_nonce(nonce)
        .with_audience(aud)
        .with_body(body)
        .with_scope(scope);

    let verified = verify_dpop_request_proof(&proof, &expected, Some(&mut replay_guard))
        .expect("valid RFC 9449 DPoP proof must verify");
    assert_eq!(verified.jkt, "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k");
    assert_eq!(verified.htm, "POST");
    assert_eq!(verified.htu, "https://api.decapodlabs.ai/v1/tasks");

    // Negative control: jti replay must fail closed.
    assert!(
        verify_dpop_request_proof(&proof, &expected, Some(&mut replay_guard)).is_err(),
        "replayed DPoP jti must fail closed"
    );

    // Negative controls without replay cache pollution: wrong method, htu, ath, nonce, aud, body, query, scope, clock skew.
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("GET", url, now + 10)
                .with_access_token(token)
                .with_nonce(nonce)
                .with_audience(aud)
                .with_body(body)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", "https://api.decapodlabs.ai/v1/other", now + 10)
                .with_access_token(token)
                .with_nonce(nonce)
                .with_audience(aud)
                .with_body(body)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + 10)
                .with_access_token("wrong_access_token")
                .with_nonce(nonce)
                .with_audience(aud)
                .with_body(body)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + 10)
                .with_access_token(token)
                .with_nonce("wrong_nonce")
                .with_audience(aud)
                .with_body(body)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + 10)
                .with_access_token(token)
                .with_nonce(nonce)
                .with_audience("https://evil.example")
                .with_body(body)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + 10)
                .with_access_token(token)
                .with_nonce(nonce)
                .with_audience(aud)
                .with_body(br#"{"action":"claim","task_id":"tampered"}"#)
                .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new(
                "POST",
                "https://api.decapodlabs.ai/v1/tasks?limit=99",
                now + 10
            )
            .with_access_token(token)
            .with_nonce(nonce)
            .with_audience(aud)
            .with_body(body)
            .with_scope(scope),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_request_proof(
            &proof,
            &DpopRequestExpectation::new("POST", url, now + 10)
                .with_access_token(token)
                .with_nonce(nonce)
                .with_audience(aud)
                .with_body(body)
                .with_scope("repo:other/repo"),
            None
        )
        .is_err()
    );
    assert!(
        verify_dpop_proof(
            &proof,
            "POST",
            "https://api.decapodlabs.ai/v1/tasks",
            Some(token),
            Some(nonce),
            Some(aud),
            now + MAX_DPOP_CLOCK_SKEW_SECONDS + 1,
        )
        .is_err(),
        "stale DPoP proof past MAX_DPOP_CLOCK_SKEW_SECONDS must fail closed"
    );

    // Negative control: single-bit flip in JWT signature segment must fail cryptographic verification.
    let parts: Vec<&str> = proof.split('.').collect();
    assert_eq!(parts.len(), 3);
    let mut sig_bytes = base64url_decode(parts[2]).expect("decode jws sig");
    sig_bytes[0] ^= 0x01;
    let forged_proof = format!("{}.{}.{}", parts[0], parts[1], base64url_encode(&sig_bytes));
    assert!(
        verify_dpop_request_proof(&forged_proof, &expected, None).is_err(),
        "single-bit tampered JWS signature must fail closed"
    );
}

#[test]
fn constant_time_verify_bearer_token_positive_and_negative_controls() {
    let secret = "dp_tok_4f8a9c1e2b3d7a6f0e5c8b9a1d2e3f4a5b6c7d8e";

    // Positive controls (exact match, RFC 6750 case-insensitive scheme).
    assert!(verify_bearer_token(
        Some(&format!("Bearer {secret}")),
        secret
    ));
    assert!(verify_bearer_token(
        Some(&format!("bearer {secret}")),
        secret
    ));
    assert!(verify_bearer_token(
        Some(&format!("BEARER {secret}")),
        secret
    ));

    // Negative controls: missing/empty header or expected secret, wrong scheme, length/byte/bit mismatches.
    assert!(!verify_bearer_token(None, secret));
    assert!(!verify_bearer_token(Some(""), secret));
    assert!(!verify_bearer_token(Some("Bearer "), secret));
    assert!(!verify_bearer_token(Some("Bearer"), secret));
    assert!(!verify_bearer_token(Some("Bearer x"), ""));
    assert!(!verify_bearer_token(Some("Bearer x"), "   "));
    assert!(!verify_bearer_token(
        Some(&format!("Basic {secret}")),
        secret
    ));
    assert!(!verify_bearer_token(Some(secret), secret));
    assert!(!verify_bearer_token(
        Some(&format!("Bearer  {secret}")),
        secret
    ));
    assert!(!verify_bearer_token(
        Some(&format!("Bearer {secret} ")),
        secret
    ));
    assert!(!verify_bearer_token(
        Some(&format!("Bearer {}", &secret[..secret.len() - 1])),
        secret
    ));
    assert!(!verify_bearer_token(
        Some(&format!("Bearer {secret}x")),
        secret
    ));

    // Single-bit flip at first, middle, and final byte of the bearer token.
    for idx in [0, secret.len() / 2, secret.len() - 1] {
        let mut bytes = secret.as_bytes().to_vec();
        bytes[idx] ^= 0x01;
        let mutated = String::from_utf8(bytes).expect("utf8 mutated token");
        assert!(
            !verify_bearer_token(Some(&format!("Bearer {mutated}")), secret),
            "single-bit flipped bearer token at byte {idx} must be rejected"
        );
    }
}

#[test]
fn entrypoint_stale_fingerprint_self_hosting_vs_stable_downstream_qualification() {
    let surfaces = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];
    let stale_release = if RELEASE_VERSION == "0.180.0" {
        "0.179.0"
    } else {
        "0.180.0"
    };

    // (a) Stale release pin rejects fail-closed with FindingKind::ReleaseMismatch.
    let stale_dir = tempfile::tempdir().expect("stale tempdir");
    let stale_agents =
        render_entrypoint_for_release("AGENTS.md", stale_release).expect("render stale");
    fs::write(stale_dir.path().join("AGENTS.md"), &stale_agents).expect("write stale");
    let err = validate_entrypoint(stale_dir.path(), "AGENTS.md")
        .expect_err("stale release pin must fail closed");
    assert_eq!(err.kind, FindingKind::ReleaseMismatch);
    assert_eq!(err.declared_release.as_deref(), Some(stale_release));
    assert_eq!(
        classify_entrypoint_alignment(stale_dir.path(), "AGENTS.md").expect("classify stale"),
        EntrypointAlignment::StalePin
    );

    // (a2) Current release with mismatched fingerprint rejects fail-closed with FingerprintMismatch
    //      and is NOT auto-healed by refresh_entrypoint_metadata.
    let fp_dir = tempfile::tempdir().expect("fp mismatch tempdir");
    let canonical_agents = canonical_template("AGENTS.md").expect("canonical AGENTS.md");
    let bad_fp = "0".repeat(64);
    assert_ne!(
        Some(bad_fp.as_str()),
        expected_fingerprint("AGENTS.md"),
        "bad fingerprint must differ from expected"
    );
    let mismatched = format!(
        "<!-- decapod-release: {RELEASE_VERSION} -->\n<!-- decapod-fingerprint: {bad_fp} -->\n{canonical_agents}"
    );
    fs::write(fp_dir.path().join("AGENTS.md"), &mismatched).expect("write bad fp");
    assert_eq!(
        refresh_entrypoint_metadata(fp_dir.path()).expect("refresh must not auto-heal"),
        0,
        "mismatched fingerprint for current release must NOT be silently auto-healed"
    );
    let err = validate_entrypoint(fp_dir.path(), "AGENTS.md")
        .expect_err("mismatched fingerprint must fail closed");
    assert_eq!(err.kind, FindingKind::FingerprintMismatch);

    // (b) Deliberate upgrade + refresh_entrypoint_metadata heals stale canonical pins while
    //     preserving user-authored sections below the managed boundary, and subsequent validation passes.
    let upgrade_dir = tempfile::tempdir().expect("upgrade tempdir");
    let user_block = format!(
        "{USER_AUTHORED_START}\n## Local Team Notes\nPreserved across upgrades.\n{USER_AUTHORED_END}"
    );
    let stale_with_user = format!("{stale_agents}{user_block}\n");
    fs::write(upgrade_dir.path().join("AGENTS.md"), &stale_with_user)
        .expect("write stale with user block");
    assert!(validate_entrypoint(upgrade_dir.path(), "AGENTS.md").is_err());
    let updated = refresh_entrypoint_metadata(upgrade_dir.path()).expect("refresh upgrade");
    assert_eq!(updated, 1);
    validate_entrypoint(upgrade_dir.path(), "AGENTS.md")
        .expect("upgraded and refreshed entrypoint must pass");
    let after = fs::read_to_string(upgrade_dir.path().join("AGENTS.md")).expect("read refreshed");
    assert!(
        after.contains("## Local Team Notes"),
        "user-authored section must survive refresh_entrypoint_metadata"
    );
    assert_eq!(
        refresh_entrypoint_metadata(upgrade_dir.path()).expect("idempotent refresh"),
        0,
        "second refresh on aligned entrypoint must be a no-op"
    );

    // (c) Tampered payload for current release (both with original fingerprint and with
    //     attacker-recomputed forged fingerprint) is NOT auto-healed and fails closed.
    let tamper_dir = tempfile::tempdir().expect("tamper tempdir");
    let tampered_body = format!("{canonical_agents}\n<!-- unauthorized override -->\n");
    let current_fp = expected_fingerprint("AGENTS.md").expect("expected fp");
    let tampered_same_fp = format!(
        "<!-- decapod-release: {RELEASE_VERSION} -->\n<!-- decapod-fingerprint: {current_fp} -->\n{tampered_body}"
    );
    fs::write(tamper_dir.path().join("AGENTS.md"), &tampered_same_fp)
        .expect("write tampered payload");
    assert_eq!(
        refresh_entrypoint_metadata(tamper_dir.path()).expect("refresh on tampered payload"),
        0,
        "tampered payload for current release must NOT be auto-healed"
    );
    let err = validate_entrypoint(tamper_dir.path(), "AGENTS.md")
        .expect_err("tampered payload must fail closed");
    assert_eq!(err.kind, FindingKind::PayloadModified);

    let forged_fp = fingerprint(&format!(
        "decapod-entrypoint:AGENTS.md\n<!-- decapod-release: {RELEASE_VERSION} -->\n<!-- decapod-fingerprint: __DECAPOD_ENTRYPOINT_FINGERPRINT__ -->\n{tampered_body}"
    ));
    let tampered_forged_fp = format!(
        "<!-- decapod-release: {RELEASE_VERSION} -->\n<!-- decapod-fingerprint: {forged_fp} -->\n{tampered_body}"
    );
    fs::write(tamper_dir.path().join("AGENTS.md"), &tampered_forged_fp)
        .expect("write forged tampered payload");
    assert_eq!(
        refresh_entrypoint_metadata(tamper_dir.path()).expect("refresh on forged payload"),
        0,
        "attacker-forged fingerprint on tampered payload must NOT be auto-healed"
    );
    let err = validate_entrypoint(tamper_dir.path(), "AGENTS.md")
        .expect_err("attacker-forged tampered payload must fail closed");
    assert!(
        matches!(
            err.kind,
            FindingKind::FingerprintMismatch | FindingKind::PayloadModified
        ),
        "expected FingerprintMismatch or PayloadModified, got {:?}",
        err.kind
    );

    // (d) Stable pinned downstream repository passes all 4 surfaces cleanly with zero write churn
    //     and no forced requalification.
    let downstream_dir = tempfile::tempdir().expect("downstream tempdir");
    for surface in surfaces {
        let rendered = render_entrypoint(surface).expect("render current surface");
        fs::write(downstream_dir.path().join(surface), &rendered)
            .expect("write downstream surface");
    }
    assert_eq!(
        refresh_entrypoint_metadata(downstream_dir.path()).expect("stable downstream verify-only"),
        0,
        "stable pinned downstream repo must experience zero entrypoint churn"
    );
    for surface in surfaces {
        assert_eq!(
            classify_entrypoint_alignment(downstream_dir.path(), surface)
                .expect("classify downstream"),
            EntrypointAlignment::MatchesEvaluatingRelease
        );
        validate_entrypoint(downstream_dir.path(), surface)
            .unwrap_or_else(|e| panic!("stable downstream {surface} failed validation: {e}"));
    }
}
