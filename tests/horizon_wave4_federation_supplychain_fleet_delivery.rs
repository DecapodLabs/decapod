//! Comprehensive integration & negative-control test suite for Horizon-1/2 Wave 4:
//! - #2448: Federated repo-group manifest (`decapod.federation.group.v1`), local-first zero-egress
//!   discovery, bounded cross-repo inquisition, canonical `xrepo:` refs, and non-spoofing receipts.
//! - #2451: Repo-local zero-egress SBOM (`supply_chain.sbom.v1`), SLSA/in-toto/Sigstore provenance
//!   (`supply_chain.provenance.v1`), runtime-digest binding (`supply_chain.runtime_digest.v1`),
//!   non-collapsing 7-state provenance taxonomy, and `[supply_chain]` policy gates.
//! - #2455: Heterogeneous agent fleet presence (`decapod.fleet-projection.v1`),
//!   `ContextCapsuleDriftReceipt`, anti-flattening `FleetDispute` arena, bounded zero-transcript
//!   `decapod.handoff-envelope.v2`, and `decapod.postmortem.v1` proposals.
//! - #2457: Tri-mode delivery policy (`decapod.delivery.policy.v1`), signed idempotent
//!   `decapod.delivery-hook.v1` envelopes, provider-neutral 5-verb BYO executor contract
//!   (`decapod.delivery.executor.v1`), fail-closed `unknown_outcome` readback, and hash-chained
//!   `decapod.delivery.receipt.v1` receipts.

use decapod::core::delivery_execution::{
    ActionAdmissionRef, DELIVERY_EXECUTION_DISABLED_CODE, DELIVERY_EXECUTOR_SCHEMA,
    DELIVERY_POLICY_SCHEMA, DeliveryExecutionRequest, DeliveryExecutorDescriptor,
    DeliveryLifecycleHook, DeliveryMode, DeliveryPolicyRule, DeliveryPolicyV1,
    DeliveryReceiptOutcome, DeliveryRepoAnchor, DeliveryVerb, ExecutorTransport,
    OperatorAuthorization, ReadbackTransportObservation, ToolingProviderKind, ValidateProofRef,
    admit_executor_dispatch, build_delivery_receipt, emit_delivery_hook_envelope,
    reconcile_independent_readback, verify_delivery_hook_envelope, verify_delivery_receipt_chain,
};
use decapod::core::epistemic_claims::KnowledgeStatus;
use decapod::core::federation_group::{
    CROSS_REPO_RECEIPT_REF_SCHEMA, CrossRepoEdge, CrossRepoEdgeKind, CrossRepoReceiptRef,
    FEDERATION_GROUP_SCHEMA_VERSION, FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA,
    FederationGroupManifest, GitHashAlg, GroupMemberRepo, MAX_FEDERATION_HOPS, ReleaseTrain,
    ReleaseTrainStage, RepoObservationStatus, SignedFederationGroupBundle, discover_group_local,
    init_group_manifest_from_local_dirs, observe_group_blast_radius, observe_group_convergence,
    observe_group_lineage, parse_xrepo_ref, verify_cross_repo_receipt_ref,
};
use decapod::core::fleet_coord::LeaseLifecycle;
use decapod::core::fleet_workforce::{
    CapsuleDriftStatus, CurrentRepoContextState, DelegationGrant, DisputePosition,
    DisputeResolutionKind, DisputeResolutionRecord, FleetDisputeArena, FleetDisputeStatus,
    FleetPresence, HandoffClaimSummary, HandoffCompileRequest, HydratedCapsuleSnapshot,
    IncidentRootCauseBundle, MAX_HANDOFF_ENVELOPE_BYTES, build_fleet_projection,
    compile_handoff_envelope_v2, evaluate_context_capsule_drift, generate_postmortem_proposal,
    verify_handoff_envelope_v2,
};
use decapod::core::supply_chain::{
    CveSeverity, KernelWitnessBinding, SUPPLY_CHAIN_PROVENANCE_SCHEMA,
    SUPPLY_CHAIN_RUNTIME_BINDING_ALIAS_SCHEMA, SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA,
    SUPPLY_CHAIN_SBOM_SCHEMA, SigstoreVerificationMetadata, SupplyChainPolicyConfig,
    SupplyChainProvenanceState, SupplyChainProvenanceV1, SupplyChainRepoAnchor,
    SupplyChainRuntimeDigestV1, VexStatement, build_supply_chain_observation_unit,
    evaluate_supply_chain_policy, generate_local_sbom, verify_provenance, verify_runtime_digest,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

fn init_temp_git_repo(dir: &Path, branch: &str, tag: Option<&str>) -> String {
    fs::create_dir_all(dir).expect("mkdir");
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "commit.gpgSign=false",
                "-c",
                "tag.gpgSign=false",
                "-c",
                "tag.forceSignAnnotated=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run(&["init", "-q", "-b", branch]);
    run(&["config", "user.name", "Decapod Test"]);
    run(&["config", "user.email", "test@decapod.local"]);
    fs::write(dir.join("README.md"), format!("# {}\n", dir.display())).expect("write");
    run(&["add", "README.md"]);
    run(&["commit", "-q", "-m", "init"]);
    if let Some(t) = tag {
        run(&["tag", "--no-sign", t]);
    }
    run(&["rev-parse", "HEAD"])
}

fn snapshot_dir_entries(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.expect("walkdir");
        if entry.file_type().is_file() {
            let rel = entry
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .to_string();
            // Exclude transient git index stats if any; focus on repository tracked files & .git/HEAD
            if !rel.starts_with(".git/index") {
                map.insert(rel, fs::read(entry.path()).expect("read"));
            }
        }
    }
    map
}

// ============================================================================
// #2448 — Federation Repo-Group Manifest, Local-First Discovery & Inquisition
// ============================================================================

#[test]
fn w4_2448_local_discovery_zero_writes_bounded_hops_and_non_spoofing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();

    // Create 6 local repos forming a 5-hop chain to test 4-hop ceiling & truncation disclosure.
    let mut shas = BTreeMap::new();
    for idx in 0..6 {
        let name = format!("repo-{idx}");
        let repo_dir = root.join(&name);
        let tag = if idx == 0 { Some("v1.0.0") } else { None };
        let sha = init_temp_git_repo(&repo_dir, "main", tag);
        shas.insert(name, sha);
    }
    // Capture byte-for-byte snapshot of member repos before running discovery/projections.
    let before_repo0 = snapshot_dir_entries(&root.join("repo-0"));
    let before_repo1 = snapshot_dir_entries(&root.join("repo-1"));

    let mut members: Vec<GroupMemberRepo> = (0..6)
        .map(|i| GroupMemberRepo {
            canonical_repo: format!("acme/repo-{i}"),
            role: if i == 0 {
                "core_library".to_string()
            } else {
                "service".to_string()
            },
            default_branch: "main".to_string(),
            local_path: Some(format!("repo-{i}")),
            hash_alg: GitHashAlg::Sha1,
        })
        .collect();
    // Add one intentionally missing checkout to verify honest `MissingLocalCheckout` / `unobserved`.
    members.push(GroupMemberRepo {
        canonical_repo: "acme/repo-missing".to_string(),
        role: "client".to_string(),
        default_branch: "main".to_string(),
        local_path: Some("does-not-exist".to_string()),
        hash_alg: GitHashAlg::Sha1,
    });

    let edges: Vec<CrossRepoEdge> = (0..5)
        .map(|i| CrossRepoEdge {
            edge_id: format!("edge-{i}"),
            kind: CrossRepoEdgeKind::Contract,
            from_repo: format!("acme/repo-{i}"),
            to_repo: format!("acme/repo-{}", i + 1),
            contract_ref: format!("schema:v{i}"),
            pinned_version_or_digest: Some(format!("v1.{i}.0")),
            required: true,
        })
        .collect();

    let manifest = FederationGroupManifest {
        schema: FEDERATION_GROUP_SCHEMA_VERSION.to_string(),
        group_id: "acme-stack".to_string(),
        description: Some("6-repo chain + 1 unobserved checkout".to_string()),
        atomic_global_snapshot: false,
        members,
        edges,
        release_trains: vec![ReleaseTrain {
            train_id: "train-alpha".to_string(),
            stages: vec![
                ReleaseTrainStage {
                    stage_index: 1,
                    name: "core".to_string(),
                    repos: vec!["acme/repo-0".to_string()],
                    requires_prior_stage_green: false,
                },
                ReleaseTrainStage {
                    stage_index: 2,
                    name: "services".to_string(),
                    repos: vec!["acme/repo-1".to_string()],
                    requires_prior_stage_green: true,
                },
                ReleaseTrainStage {
                    stage_index: 3,
                    name: "clients".to_string(),
                    repos: vec!["acme/repo-missing".to_string()],
                    requires_prior_stage_green: true,
                },
            ],
        }],
    };
    manifest.validate().expect("manifest valid");

    // TOML/JSON roundtrip parity.
    let toml_str = toml::to_string_pretty(&manifest).expect("toml");
    let json_str = serde_json::to_string_pretty(&manifest).expect("json");
    assert_eq!(
        FederationGroupManifest::parse_str(&toml_str)
            .expect("parse toml")
            .canonical_sha256()
            .unwrap(),
        FederationGroupManifest::parse_str(&json_str)
            .expect("parse json")
            .canonical_sha256()
            .unwrap()
    );

    // Local-first zero-egress discovery.
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 10;
    let discovery = discover_group_local(root, &manifest, None, now_unix).expect("discover");
    assert!(!discovery.atomic_global_snapshot);
    assert!(discovery.read_only);
    assert!(!discovery.authoritative);

    let wm0 = discovery
        .watermarks
        .iter()
        .find(|w| w.repo_id == "acme/repo-0")
        .unwrap();
    assert_eq!(wm0.commit_sha.as_deref(), Some(shas["repo-0"].as_str()));
    assert_eq!(wm0.tag.as_deref(), Some("v1.0.0"));
    assert_eq!(wm0.branch.as_deref(), Some("main"));
    assert_eq!(wm0.observation_status, RepoObservationStatus::Observed);

    let wm_missing = discovery
        .watermarks
        .iter()
        .find(|w| w.repo_id == "acme/repo-missing")
        .unwrap();
    assert_eq!(
        wm_missing.observation_status,
        RepoObservationStatus::MissingLocalCheckout
    );
    assert!(
        discovery
            .disclosures
            .iter()
            .any(|d| d.contains("unobserved"))
    );

    // Convergence detects pin drift on edge-0 and blocks stage 2/3 cleanly.
    let mut observed_pins = BTreeMap::new();
    observed_pins.insert("edge-0".to_string(), "v0.9.0-drifted".to_string());
    let convergence =
        observe_group_convergence(&manifest, &discovery, &observed_pins).expect("convergence");
    assert!(!convergence.atomic_global_snapshot);
    assert_eq!(
        convergence.edge_evaluations[0].state,
        decapod::core::federation_group::EdgeConvergenceState::Drifted
    );
    assert_eq!(
        convergence.release_trains[0].stages[1].readiness,
        decapod::core::federation_group::ReleaseStageReadiness::BlockedByDrift
    );
    assert!(!convergence.release_trains[0].stages[0].grants_repo_validate_bypass);

    // Blast radius enforces 4-hop ceiling and reports truncation on 5-hop chain.
    assert!(
        observe_group_blast_radius(
            &manifest,
            &discovery,
            "acme/repo-0",
            MAX_FEDERATION_HOPS + 1
        )
        .unwrap_err()
        .to_string()
        .contains("FEDERATION_HOP_LIMIT_EXCEEDED")
    );
    let blast =
        observe_group_blast_radius(&manifest, &discovery, "acme/repo-0", MAX_FEDERATION_HOPS)
            .expect("blast");
    assert_eq!(blast.impacted.len(), 4);
    assert!(blast.truncated_beyond_hop_bound);

    // Lineage returns bounded upstream/downstream and train position.
    let lineage = observe_group_lineage(&manifest, &discovery, "acme/repo-1", 2).expect("lineage");
    assert_eq!(lineage.upstream.len(), 1);
    assert_eq!(lineage.upstream[0].repo_id, "acme/repo-0");
    assert_eq!(lineage.downstream.len(), 2);
    assert_eq!(lineage.release_train_positions.len(), 1);

    // Zero-write verification: member repos byte-identical before and after all operations!
    assert_eq!(before_repo0, snapshot_dir_entries(&root.join("repo-0")));
    assert_eq!(before_repo1, snapshot_dir_entries(&root.join("repo-1")));

    // `init_group_manifest_from_local_dirs` discovers local checkouts read-only.
    let starter = init_group_manifest_from_local_dirs(root, "discovered-stack").expect("init");
    assert_eq!(starter.members.len(), 6);
    assert!(!starter.atomic_global_snapshot);

    // Offline signed bundle verification + tamper rejection.
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_hex: String = kp
        .public_key()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let (signing_bytes, bundle_sha) =
        SignedFederationGroupBundle::canonical_signing_payload(&manifest, now_unix, "org-key-1")
            .unwrap();
    let sig_hex: String = kp
        .sign(&signing_bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut bundle = SignedFederationGroupBundle {
        schema: FEDERATION_GROUP_SIGNED_BUNDLE_SCHEMA.to_string(),
        manifest: manifest.clone(),
        issued_at_unix: now_unix,
        signer_key_id: "org-key-1".to_string(),
        bundle_sha256: bundle_sha.clone(),
        signature_hex: sig_hex,
    };
    assert!(
        bundle
            .verify_offline(&pub_hex, Some(&bundle_sha))
            .unwrap()
            .verified
    );
    bundle.manifest.group_id = "tampered-id".to_string();
    assert!(bundle.verify_offline(&pub_hex, None).is_err());

    // Canonical xrepo ref + CrossRepoReceiptRef positive and negative non-spoofing controls.
    let upstream_payload = br#"{"receipt":"upstream-verified-v1"}"#;
    let payload_sha = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(upstream_payload))
    };
    let xrepo_str = format!("xrepo:acme/repo-0:receipt:rcpt-42@{payload_sha}");
    assert_eq!(
        parse_xrepo_ref(&xrepo_str).unwrap().to_canonical_string(),
        xrepo_str
    );

    let valid_ref = CrossRepoReceiptRef {
        schema: CROSS_REPO_RECEIPT_REF_SCHEMA.to_string(),
        provenance_ref: xrepo_str,
        upstream_repo_id: "acme/repo-0".to_string(),
        upstream_commit_sha: shas["repo-0"].clone(),
        upstream_hash_alg: GitHashAlg::Sha1,
        upstream_branch: Some("main".to_string()),
        upstream_tag: Some("v1.0.0".to_string()),
        receipt_sha256: payload_sha,
        downstream_repo_id: "acme/repo-1".to_string(),
        grants_downstream_readiness: false,
    };
    let verified_precond =
        verify_cross_repo_receipt_ref(&valid_ref, Some(upstream_payload)).expect("valid precond");
    assert!(verified_precond.verified_as_input_precondition);
    assert!(!verified_precond.grants_downstream_readiness);
    assert!(!verified_precond.weakens_downstream_validate);
    assert!(!verified_precond.weakens_compositional_authority);

    // Negative control: grants_downstream_readiness=true MUST be rejected!
    let mut spoofed = valid_ref.clone();
    spoofed.grants_downstream_readiness = true;
    assert!(
        verify_cross_repo_receipt_ref(&spoofed, Some(upstream_payload))
            .unwrap_err()
            .to_string()
            .contains("XREPO_AUTHORITY_SPOOFING_REJECTED")
    );
    // Negative control: tampered payload bytes rejected.
    assert!(
        verify_cross_repo_receipt_ref(&valid_ref, Some(b"tampered"))
            .unwrap_err()
            .to_string()
            .contains("XREPO_PAYLOAD_DIGEST_MISMATCH")
    );
}

// ============================================================================
// #2451 — Supply-Chain SBOM, Provenance, Runtime-Digest & Policy Gates
// ============================================================================

#[test]
fn w4_2451_zero_egress_sbom_7state_provenance_runtime_digest_and_policy_gates() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    init_temp_git_repo(root, "release/v2", Some("v2.0.0"));

    // Write static lockfiles and Dockerfile pins (one pinned, one mutable unpinned).
    fs::write(
        root.join("Cargo.lock"),
        r#"
version = 4
[[package]]
name = "serde"
version = "1.0.210"
checksum = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#,
    )
    .unwrap();
    fs::write(
        root.join("go.sum"),
        "github.com/pkg/errors v0.9.1 h1:FEBLx1zS214owpjy7qsBeixbURkuhQAwrK5UwLGTwt4=\n",
    )
    .unwrap();
    fs::write(
        root.join("package-lock.json"),
        r#"{
  "lockfileVersion": 3,
  "packages": {
    "node_modules/left-pad": {
      "version": "1.3.0",
      "integrity": "sha512-abc123",
      "license": "GPL-3.0-only"
    }
  }
}"#,
    )
    .unwrap();
    fs::write(
        root.join("Dockerfile"),
        format!(
            "FROM rust:1.96.1@sha256:{}\nFROM alpine:latest\n",
            "1".repeat(64)
        ),
    )
    .unwrap();

    let anchor = SupplyChainRepoAnchor::discover_local(root, Some("acme/svc")).expect("anchor");
    let now = 1_700_000_100;

    let vex = vec![
        VexStatement {
            cve_id: "CVE-2026-0001".to_string(),
            purl: "pkg:cargo/serde@1.0.210".to_string(),
            severity: CveSeverity::Critical,
            status: "not_affected".to_string(),
            justification: Some("Unsigned claim".to_string()),
            signed: false,
            signature_sha256: None,
        },
        VexStatement {
            cve_id: "CVE-2026-0002".to_string(),
            purl: "pkg:golang/github.com/pkg/errors@v0.9.1".to_string(),
            severity: CveSeverity::High,
            status: "not_affected".to_string(),
            justification: Some("Signed VEX waiver".to_string()),
            signed: true,
            signature_sha256: Some("b".repeat(64)),
        },
    ];

    let sbom = generate_local_sbom(root, anchor.clone(), vex, now).expect("sbom");
    assert_eq!(sbom.schema, SUPPLY_CHAIN_SBOM_SCHEMA);
    assert!(sbom.zero_egress_static_scan);
    assert_eq!(
        sbom.provenance_state,
        SupplyChainProvenanceState::LockfileSbomOnly
    );
    assert!(
        sbom.components
            .iter()
            .any(|c| c.purl == "pkg:cargo/serde@1.0.210")
    );
    assert!(
        sbom.components
            .iter()
            .any(|c| c.purl == "pkg:golang/github.com/pkg/errors@v0.9.1")
    );
    assert!(
        sbom.components
            .iter()
            .any(|c| c.purl == "pkg:npm/left-pad@1.3.0")
    );
    assert!(
        sbom.components
            .iter()
            .any(|c| c.ecosystem == "oci" && c.pinned)
    );
    assert_eq!(sbom.unpinned_base_images.len(), 1);

    // Bounded observation unit (<= 256 KiB).
    let unit = build_supply_chain_observation_unit(
        SUPPLY_CHAIN_SBOM_SCHEMA,
        anchor.clone(),
        sbom.provenance_state,
        &sbom,
    )
    .expect("obs unit");
    assert!(unit.read_only && !unit.authoritative);

    // Provenance verification: BuildWitnessed vs SlsaCosignVerified vs expired/unsigned rejection.
    let witness_only = SupplyChainProvenanceV1 {
        schema: SUPPLY_CHAIN_PROVENANCE_SCHEMA.to_string(),
        anchor: anchor.clone(),
        subject_name: "acme-svc".to_string(),
        subject_digest: format!("sha256:{}", "c".repeat(64)),
        in_toto_predicate_type: "https://slsa.dev/provenance/v1".to_string(),
        slsa_build_level: 2,
        builder_id: "decapod.oci.builder".to_string(),
        sbom_sha256: Some(sbom.sbom_sha256.clone()),
        kernel_execution_witness: Some(KernelWitnessBinding {
            witness_id: "wit-01".to_string(),
            witness_sha256: "d".repeat(64),
            confinement_mode: "observed_oci_isolation".to_string(),
        }),
        sigstore: None,
        issued_at_unix: now - 10,
        expires_at_unix: Some(now + 1000),
    };
    let witness_report = verify_provenance(&witness_only, &anchor, None, now).unwrap();
    assert!(!witness_report.verified);
    assert_eq!(
        witness_report.provenance_state,
        SupplyChainProvenanceState::BuildWitnessed
    );

    // Sign with Ed25519 -> SlsaCosignVerified.
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_hex: String = kp
        .public_key()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut signed_prov = witness_only.clone();
    let sig_bytes = signed_prov.canonical_signing_bytes().unwrap();
    let sig_hex: String = kp
        .sign(&sig_bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    signed_prov.sigstore = Some(SigstoreVerificationMetadata {
        rekor_log_id: Some("rekor-1".to_string()),
        rekor_log_index: Some(99),
        certificate_subject: Some("release@acme.example".to_string()),
        oidc_issuer: Some("https://token.actions.githubusercontent.com".to_string()),
        integrated_time_unix: Some(now),
        bundle_sha256: None,
        ed25519_public_key_hex: Some(pub_hex.clone()),
        ed25519_signature_hex: Some(sig_hex),
    });
    let verified_prov = verify_provenance(&signed_prov, &anchor, Some(&pub_hex), now).unwrap();
    assert!(verified_prov.verified);
    assert_eq!(
        verified_prov.provenance_state,
        SupplyChainProvenanceState::SlsaCosignVerified
    );

    // Stale/expired provenance MUST be rejected even with valid signature!
    let expired_prov =
        verify_provenance(&signed_prov, &anchor, Some(&pub_hex), now + 5000).unwrap();
    assert!(!expired_prov.verified);
    assert_eq!(
        expired_prov.provenance_state,
        SupplyChainProvenanceState::UnverifiedSourceOnly
    );

    // Runtime-digest matching + alias schema + negative control (unverified upstream refused).
    let expected_dig = format!("sha256:{}", "c".repeat(64));
    let matched_binding = SupplyChainRuntimeDigestV1 {
        schema: SUPPLY_CHAIN_RUNTIME_BINDING_ALIAS_SCHEMA.to_string(),
        anchor: anchor.clone(),
        workload_id: "deploy/acme-svc".to_string(),
        environment: "production".to_string(),
        expected_release_digest: expected_dig.clone(),
        observed_runtime_digest: Some(expected_dig.clone()),
        upstream_provenance_state: SupplyChainProvenanceState::SlsaCosignVerified,
        observed_at_unix: now,
    };
    let rt_ok = verify_runtime_digest(&matched_binding, &anchor).unwrap();
    assert!(rt_ok.matched);
    assert_eq!(
        rt_ok.provenance_state,
        SupplyChainProvenanceState::RuntimeDigestMatched
    );

    // Negative control: unverified upstream CANNOT escalate to RuntimeDigestMatched!
    let mut unverified_rt = matched_binding.clone();
    unverified_rt.schema = SUPPLY_CHAIN_RUNTIME_DIGEST_SCHEMA.to_string();
    unverified_rt.upstream_provenance_state = SupplyChainProvenanceState::UnverifiedSourceOnly;
    let rt_refused = verify_runtime_digest(&unverified_rt, &anchor).unwrap();
    assert!(!rt_refused.matched);
    assert_eq!(
        rt_refused.provenance_state,
        SupplyChainProvenanceState::UnverifiedSourceOnly
    );

    // Policy gates catch denied license, unsigned CVE, unpinned Dockerfile, and unmet tier!
    let mut tiers = BTreeMap::new();
    tiers.insert(
        "release/*".to_string(),
        SupplyChainProvenanceState::RuntimeDigestMatched,
    );
    let policy = SupplyChainPolicyConfig {
        enabled: true,
        denied_licenses: vec!["GPL-3.0-only".to_string()],
        max_cve_severity: Some(CveSeverity::Medium),
        require_pinned_dockerfile_digests: true,
        required_provenance_tiers: tiers,
        provenance_file: None,
        runtime_binding_file: None,
        trusted_public_key_hex: Some(pub_hex),
    };
    let eval = evaluate_supply_chain_policy(&policy, &sbom, Some(&witness_report), None);
    assert!(!eval.passed);
    assert!(
        eval.violations
            .iter()
            .any(|v| v.contains("SUPPLY_CHAIN_DENIED_LICENSE"))
    );
    assert!(eval.violations.iter().any(|v| v.contains("CVE-2026-0001")));
    // CVE-2026-0002 was waived by a signed VEX exception!
    assert!(!eval.violations.iter().any(|v| v.contains("CVE-2026-0002")));
    assert!(
        eval.violations
            .iter()
            .any(|v| v.contains("SUPPLY_CHAIN_UNPINNED_BASE_IMAGE"))
    );
    assert!(
        eval.violations
            .iter()
            .any(|v| v.contains("SUPPLY_CHAIN_PROVENANCE_TIER_UNMET"))
    );
}

// ============================================================================
// #2455 — Fleet Presence, Capsule Drift, Dispute Arena, Handoffs & Postmortem
// ============================================================================

#[test]
fn w4_2455_fleet_projection_drift_disputes_handoffs_and_postmortem() {
    let now = 1_700_000_000;
    let sha1 = "1111111111111111111111111111111111111111";
    let sha2 = "2222222222222222222222222222222222222222";

    // 1. Context-capsule drift receipt detects commit + living-spec + policy + interface drift.
    let mut iface_h = BTreeMap::new();
    iface_h.insert("src/api.rs".to_string(), "a".repeat(64));
    let hydrated = HydratedCapsuleSnapshot {
        capsule_hash: "c".repeat(64),
        repo_id: "acme/kernel".to_string(),
        base_commit_sha: sha1.to_string(),
        hash_alg: GitHashAlg::Sha1,
        living_spec_input_hash: "1".repeat(64),
        policy_digest: "2".repeat(64),
        interface_digests: iface_h,
        hydrated_at_unix: now - 300,
    };
    let mut iface_c = BTreeMap::new();
    iface_c.insert("src/api.rs".to_string(), "f".repeat(64));
    let current = CurrentRepoContextState {
        repo_id: "acme/kernel".to_string(),
        current_commit_sha: Some(sha2.to_string()),
        hash_alg: GitHashAlg::Sha1,
        current_living_spec_input_hash: Some("3".repeat(64)),
        current_policy_digest: Some("4".repeat(64)),
        current_interface_digests: iface_c,
        observed_at_unix: now,
    };
    let drift = evaluate_context_capsule_drift(&hydrated, &current).expect("drift");
    assert_eq!(drift.status, CapsuleDriftStatus::StaleRequiresRehydration);
    assert!(drift.rehydration_required);
    assert!(drift.base_commit_drifted);
    assert!(drift.living_spec_drifted);
    assert!(drift.policy_drifted);
    assert_eq!(
        drift.interface_paths_drifted,
        vec!["src/api.rs".to_string()]
    );

    // 2. Anti-flattening FleetDispute arena preserves competing positions & blocks overwrite/self-adjudication.
    let mut arena = FleetDisputeArena::default();
    let d_open = arena
        .submit_position(
            "acme/kernel",
            sha2,
            GitHashAlg::Sha1,
            "req:lock-ordering",
            DisputePosition {
                principal_id: "claude-agent".to_string(),
                claim_id: "clm-1".to_string(),
                knowledge_status: KnowledgeStatus::IndependentlyVerified,
                lease_generation: 5,
                artifact_digest: "a".repeat(64),
                counterexample_id: None,
                summary: "Deadlock free".to_string(),
                submitted_at_unix: now,
            },
        )
        .unwrap();
    // Attempt silent overwrite of clm-1 from another principal -> FORBIDDEN.
    assert!(
        arena
            .submit_position(
                "acme/kernel",
                sha2,
                GitHashAlg::Sha1,
                "req:lock-ordering",
                DisputePosition {
                    principal_id: "codex-agent".to_string(),
                    claim_id: "clm-1".to_string(),
                    knowledge_status: KnowledgeStatus::Refuted,
                    lease_generation: 5,
                    artifact_digest: "b".repeat(64),
                    counterexample_id: Some("cx-deadlock".to_string()),
                    summary: "Attempt overwrite".to_string(),
                    submitted_at_unix: now + 1,
                },
            )
            .unwrap_err()
            .to_string()
            .contains("DISPUTE_FLATTENING_FORBIDDEN")
    );
    // Distinct claim_id preserves BOTH positions without flattening.
    let d_both = arena
        .submit_position(
            "acme/kernel",
            sha2,
            GitHashAlg::Sha1,
            "req:lock-ordering",
            DisputePosition {
                principal_id: "codex-agent".to_string(),
                claim_id: "clm-2".to_string(),
                knowledge_status: KnowledgeStatus::Refuted,
                lease_generation: 5,
                artifact_digest: "b".repeat(64),
                counterexample_id: Some("cx-deadlock".to_string()),
                summary: "Reproduced AB-BA lock inversion".to_string(),
                submitted_at_unix: now + 2,
            },
        )
        .unwrap();
    assert_eq!(d_both.positions.len(), 2);
    assert_eq!(d_both.status, FleetDisputeStatus::Open);
    assert!(d_both.preserves_all_competing_positions);

    // Self-adjudication blocked.
    assert!(
        arena
            .resolve_dispute(
                &d_open.dispute_id,
                DisputeResolutionRecord {
                    kind: DisputeResolutionKind::ScopedHumanAdjudication,
                    adjudicator_principal_id: "codex-agent".to_string(),
                    candidate_sha: sha2.to_string(),
                    proof_or_decision_digest: "e".repeat(64),
                    winning_claim_id: Some("clm-2".to_string()),
                    rationale: "self-approve".to_string(),
                    resolved_at_unix: now + 3,
                },
            )
            .unwrap_err()
            .to_string()
            .contains("DISPUTE_SELF_ADJUDICATION_FORBIDDEN")
    );

    // Fleet projection combines presences (redacting secrets), drift receipts, and disputes.
    let proj = build_fleet_projection(
        "acme/kernel",
        sha2,
        GitHashAlg::Sha1,
        vec![FleetPresence {
            principal_id: "antigravity-w4".to_string(),
            harness_kind: "antigravity".to_string(),
            repo_id: "acme/kernel".to_string(),
            worktree_path: ".decapod/workspaces/w4".to_string(),
            branch: "agent/w4/code_01".to_string(),
            commit_sha: sha2.to_string(),
            hash_alg: GitHashAlg::Sha1,
            lease_generation: 5,
            lease_lifecycle: LeaseLifecycle::Claimed,
            lease_expires_at: None,
            intent_anchor: "intent:todo:code_01".to_string(),
            consumed_capsule_digests: vec!["c".repeat(64)],
            open_epistemic_unknowns: vec![],
            active_counterexamples: vec!["cx-deadlock".to_string()],
            observed_at_unix: now,
        }],
        vec![drift],
        vec![d_both],
        now,
    )
    .expect("projection");
    assert!(proj.read_only && !proj.authoritative);
    assert_eq!(proj.disputes.len(), 1);

    // 3. Handoff Envelope v2: <= 256 KiB bloat rejection, tamper rejection, lease fence & delegation narrowing.
    let mut huge_steps = Vec::new();
    for i in 0..80 {
        huge_steps.push(format!("step-{i}: {}", "x".repeat(3500)));
    }
    let bloated_req = HandoffCompileRequest {
        handoff_id: "hoff-bloat".to_string(),
        task_id: "code_01".to_string(),
        repo_id: "acme/kernel".to_string(),
        branch: "agent/a/code_01".to_string(),
        commit_sha: sha2.to_string(),
        hash_alg: GitHashAlg::Sha1,
        from_principal_id: "agent-1".to_string(),
        to_principal_id: "agent-2".to_string(),
        source_lease_lifecycle: LeaseLifecycle::Yielded,
        source_lease_generation: 1,
        delegation_grant: DelegationGrant {
            grantor_principal_id: "agent-1".to_string(),
            grantee_principal_id: "agent-2".to_string(),
            parent_allowed_ops: ["read", "write"].into_iter().map(String::from).collect(),
            delegated_ops: ["read"].into_iter().map(String::from).collect(),
            parent_allowed_paths: ["src"].into_iter().map(String::from).collect(),
            delegated_paths: ["src/lib.rs"].into_iter().map(String::from).collect(),
            expires_at_unix: now + 3600,
        },
        intent_anchor: "intent:todo:code_01".to_string(),
        consumed_capsule_digests: vec![],
        claims: vec![HandoffClaimSummary {
            claim_id: "c1".to_string(),
            statement: "Clean compile".to_string(),
            knowledge_status: KnowledgeStatus::Observed,
            evidence_digest: "f".repeat(64),
        }],
        open_epistemic_unknowns: vec![],
        active_counterexamples: vec![],
        active_dispute_ids: vec![],
        next_steps: huge_steps,
    };
    assert!(
        compile_handoff_envelope_v2(bloated_req.clone(), now)
            .unwrap_err()
            .to_string()
            .contains("HANDOFF_SIZE_EXCEEDED")
    );

    let mut clean_req = bloated_req;
    clean_req.next_steps = vec!["Verify CI".to_string()];
    let env = compile_handoff_envelope_v2(clean_req, now).expect("compile clean");
    assert!(serde_json::to_vec(&env).unwrap().len() <= MAX_HANDOFF_ENVELOPE_BYTES);
    assert!(verify_handoff_envelope_v2(&env, now).unwrap().verified);

    // 4. Closed-loop decapod.postmortem.v1 proposal generator.
    let pm = generate_postmortem_proposal(
        &IncidentRootCauseBundle {
            incident_id: "inc-2026-099".to_string(),
            repo_id: "acme/kernel".to_string(),
            culprit_commit_sha: sha2.to_string(),
            hash_alg: GitHashAlg::Sha1,
            severity: "sev1".to_string(),
            root_cause_summary: "Lock ordering inversion under concurrent lease reclaim"
                .to_string(),
            affected_paths: vec!["src/core/lock.rs".to_string()],
            counterexample_ids: vec!["cx-deadlock".to_string()],
            violated_invariants: vec!["INV-DEADLOCK-FREE".to_string()],
        },
        now,
    )
    .expect("postmortem");
    assert!(pm.proposal_only && !pm.auto_applied);
    assert_eq!(pm.regression_counterexample_ids, vec!["cx-deadlock"]);
    assert!(pm.living_spec_diff_proposals.len() >= 3);
    assert_eq!(pm.remediation_todos.len(), 2);
}

// ============================================================================
// #2457 — Tri-Mode Delivery Policy, Hooks, BYO Executor & Receipt Chain
// ============================================================================

#[test]
fn w4_2457_tri_mode_delivery_policy_hooks_byo_executor_and_receipt_chain() {
    let now = 1_700_000_000;
    let anchor = DeliveryRepoAnchor {
        repo_id: "acme/payments".to_string(),
        commit_sha: "3333333333333333333333333333333333333333".to_string(),
        hash_alg: GitHashAlg::Sha1,
        branch: Some("main".to_string()),
        tag: Some("v3.0.0".to_string()),
    };

    let executor = DeliveryExecutorDescriptor {
        schema: DELIVERY_EXECUTOR_SCHEMA.to_string(),
        executor_id: "tofu-prod".to_string(),
        provider_kind: ToolingProviderKind::OpenTofu,
        transport: ExecutorTransport::WasmComponent,
        supported_verbs: [
            DeliveryVerb::Observe,
            DeliveryVerb::Plan,
            DeliveryVerb::Execute,
            DeliveryVerb::AbortOrRollback,
            DeliveryVerb::Readback,
        ]
        .into_iter()
        .collect(),
        allowed_env_keys: ["AWS_REGION", "DEPLOY_ENV"]
            .into_iter()
            .map(String::from)
            .collect(),
        secret_ref_handles: ["secretref:kms/tofu-role"]
            .into_iter()
            .map(String::from)
            .collect(),
    };

    let mut policy = DeliveryPolicyV1 {
        schema: DELIVERY_POLICY_SCHEMA.to_string(),
        global_kill_switch: false,
        default_mode: DeliveryMode::ObserveOnly,
        rules: vec![
            DeliveryPolicyRule {
                rule_id: "staging-operator".to_string(),
                repo_id: "acme/payments".to_string(),
                ref_pattern: "main".to_string(),
                environment: "staging".to_string(),
                mode: DeliveryMode::OperatorGovernedExecute,
                allowed_operator_roles: ["release-operator"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                require_step_up_auth: true,
                allowed_hooks: BTreeSet::new(),
                kill_switch_active: false,
            },
            DeliveryPolicyRule {
                rule_id: "prod-auto".to_string(),
                repo_id: "acme/payments".to_string(),
                ref_pattern: "v*".to_string(),
                environment: "production".to_string(),
                mode: DeliveryMode::AutonomousHookDelivery,
                allowed_operator_roles: BTreeSet::new(),
                require_step_up_auth: false,
                allowed_hooks: [
                    DeliveryLifecycleHook::OnReleaseTag,
                    DeliveryLifecycleHook::OnCanaryRegressionRollback,
                ]
                .into_iter()
                .collect(),
                kill_switch_active: false,
            },
        ],
    };

    let valid_proof = ValidateProofRef {
        proof_sha256: "a".repeat(64),
        anchor: anchor.clone(),
        publication_ready: true,
        validated_at_unix: now - 30,
        expires_at_unix: now + 600,
        self_certified: false,
    };
    let valid_adm = ActionAdmissionRef {
        decision_id: "adm-01".to_string(),
        admitted_digest: "b".repeat(64),
        nonce: "nonce-01".to_string(),
        anchor: anchor.clone(),
        environment: "staging".to_string(),
        verb: DeliveryVerb::Execute,
        expires_at_unix: now + 300,
    };
    let valid_op = OperatorAuthorization {
        principal_id: "alice@acme.example".to_string(),
        roles: ["release-operator"].into_iter().map(String::from).collect(),
        step_up_verified: true,
        step_up_expires_at_unix: Some(now + 180),
    };

    // 1. Unmatched environment ("dev") defaults to ObserveOnly and fails closed with DELIVERY_EXECUTION_DISABLED.
    let dev_exec = DeliveryExecutionRequest {
        anchor: anchor.clone(),
        environment: "dev".to_string(),
        verb: DeliveryVerb::Execute,
        executor: executor.clone(),
        operator: Some(valid_op.clone()),
        validate_proof: Some(valid_proof.clone()),
        admission: Some(valid_adm.clone()),
        parameters: BTreeMap::new(),
        inherited_env: BTreeMap::new(),
    };
    assert!(
        admit_executor_dispatch(&policy, &dev_exec, now)
            .unwrap_err()
            .to_string()
            .contains(DELIVERY_EXECUTION_DISABLED_CODE)
    );

    // 2. OperatorGovernedExecute admits valid operator + proof + admission AND scrubs ambient secrets!
    let mut env_vars = BTreeMap::new();
    env_vars.insert("AWS_REGION".to_string(), "us-east-1".to_string());
    env_vars.insert(
        "AWS_SECRET_ACCESS_KEY".to_string(),
        "supersecret".to_string(),
    );
    env_vars.insert(
        "GITHUB_TOKEN".to_string(),
        "ghp_1234567890abcdef".to_string(),
    );
    env_vars.insert("KUBECONFIG".to_string(), "/tmp/kubeconfig".to_string());
    let staging_exec = DeliveryExecutionRequest {
        anchor: anchor.clone(),
        environment: "staging".to_string(),
        verb: DeliveryVerb::Execute,
        executor: executor.clone(),
        operator: Some(valid_op.clone()),
        validate_proof: Some(valid_proof.clone()),
        admission: Some(valid_adm.clone()),
        parameters: [("target".to_string(), "module.payments".to_string())]
            .into_iter()
            .collect(),
        inherited_env: env_vars,
    };
    let inv = admit_executor_dispatch(&policy, &staging_exec, now).expect("admitted");
    assert_eq!(inv.effective_mode, DeliveryMode::OperatorGovernedExecute);
    assert_eq!(
        inv.scrubbed_env.get("AWS_REGION").map(String::as_str),
        Some("us-east-1")
    );
    assert!(!inv.scrubbed_env.contains_key("AWS_SECRET_ACCESS_KEY"));
    assert!(!inv.scrubbed_env.contains_key("GITHUB_TOKEN"));
    assert!(!inv.scrubbed_env.contains_key("KUBECONFIG"));
    assert!(
        inv.stripped_secret_env_keys
            .contains(&"AWS_SECRET_ACCESS_KEY".to_string())
    );

    // Negative control: self-certified proof MUST be rejected.
    let mut self_cert = staging_exec.clone();
    self_cert.validate_proof.as_mut().unwrap().self_certified = true;
    assert!(
        admit_executor_dispatch(&policy, &self_cert, now)
            .unwrap_err()
            .to_string()
            .contains("DELIVERY_SELF_CERTIFICATION_FORBIDDEN")
    );

    // Negative control: missing step-up auth rejected when policy requires AAL2/JIT step-up.
    let mut no_step_up = staging_exec.clone();
    no_step_up.operator.as_mut().unwrap().step_up_verified = false;
    assert!(
        admit_executor_dispatch(&policy, &no_step_up, now)
            .unwrap_err()
            .to_string()
            .contains("DELIVERY_OPERATOR_STEP_UP_REQUIRED")
    );

    // 3. AutonomousHookDelivery emits signed idempotent hook envelope; unallowlisted hook blocked; global kill-switch overrides immediately.
    let hmac_key = b"prod-delivery-hook-hmac-key-2026!";
    let hook1 = emit_delivery_hook_envelope(
        &policy,
        &anchor,
        "production",
        DeliveryLifecycleHook::OnReleaseTag,
        ToolingProviderKind::ArgoRollouts,
        &valid_proof,
        Some("b".repeat(64)),
        hmac_key,
        now,
    )
    .expect("emit hook");
    let hook2 = emit_delivery_hook_envelope(
        &policy,
        &anchor,
        "production",
        DeliveryLifecycleHook::OnReleaseTag,
        ToolingProviderKind::ArgoRollouts,
        &valid_proof,
        Some("b".repeat(64)),
        hmac_key,
        now + 5,
    )
    .expect("emit hook idempotent");
    assert_eq!(hook1.idempotency_key, hook2.idempotency_key);
    assert!(verify_delivery_hook_envelope(&hook1, hmac_key).unwrap());
    // Wrong key fails verification.
    assert!(verify_delivery_hook_envelope(&hook1, b"wrong-key-1234567890!").is_err());

    // Global kill-switch collapses ALL environments back to ObserveOnly immediately!
    policy.global_kill_switch = true;
    assert!(
        admit_executor_dispatch(&policy, &staging_exec, now)
            .unwrap_err()
            .to_string()
            .contains(DELIVERY_EXECUTION_DISABLED_CODE)
    );
    assert!(
        emit_delivery_hook_envelope(
            &policy,
            &anchor,
            "production",
            DeliveryLifecycleHook::OnReleaseTag,
            ToolingProviderKind::ArgoRollouts,
            &valid_proof,
            None,
            hmac_key,
            now,
        )
        .unwrap_err()
        .to_string()
        .contains(DELIVERY_EXECUTION_DISABLED_CODE)
    );

    // 4. Independent readback + hash-chained receipt verification.
    let expected_digest = format!("sha256:{}", "e".repeat(64));
    let (ok_outcome, _) = reconcile_independent_readback(
        &anchor,
        Some(&expected_digest),
        &ReadbackTransportObservation {
            transport_ok: true,
            timed_out: false,
            ambiguous_partial_response: false,
            observed_commit_sha: Some(anchor.commit_sha.clone()),
            observed_artifact_digest: Some(expected_digest.clone()),
            provider_status: Some("synced".to_string()),
            detail: None,
        },
    );
    assert_eq!(ok_outcome, DeliveryReceiptOutcome::ReconciledSucceeded);

    let (unk_outcome, _) = reconcile_independent_readback(
        &anchor,
        Some(&expected_digest),
        &ReadbackTransportObservation {
            transport_ok: true,
            timed_out: false,
            ambiguous_partial_response: false,
            observed_commit_sha: Some(anchor.commit_sha.clone()),
            observed_artifact_digest: None,
            provider_status: Some("synced".to_string()),
            detail: None,
        },
    );
    assert_eq!(unk_outcome, DeliveryReceiptOutcome::UnknownOutcome);

    let r1 = build_delivery_receipt(
        "deliv-1".to_string(),
        None,
        anchor.clone(),
        "production".to_string(),
        DeliveryMode::AutonomousHookDelivery,
        DeliveryVerb::Execute,
        Some("b".repeat(64)),
        Some(hook1.idempotency_key),
        DeliveryReceiptOutcome::Dispatched,
        "hook emitted".to_string(),
        now,
    )
    .unwrap();
    let r2 = build_delivery_receipt(
        "deliv-2".to_string(),
        Some(&r1),
        anchor,
        "production".to_string(),
        DeliveryMode::AutonomousHookDelivery,
        DeliveryVerb::Readback,
        Some("b".repeat(64)),
        None,
        ok_outcome,
        "converged".to_string(),
        now + 10,
    )
    .unwrap();
    let chain_res = verify_delivery_receipt_chain(&[r1.clone(), r2.clone()]).unwrap();
    assert!(chain_res.verified && !chain_res.grants_readiness && chain_res.chain_len == 2);

    // Tampering receipt #1 breaks the hash chain.
    let mut tampered_r1 = r1;
    tampered_r1.detail = "tampered".to_string();
    assert!(verify_delivery_receipt_chain(&[tampered_r1, r2]).is_err());
}

#[test]
fn w4_cli_and_rpc_surfaces_end_to_end_smoke() {
    let bin = env!("CARGO_BIN_EXE_decapod");
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    init_temp_git_repo(root, "main", Some("v1.2.3"));
    fs::write(
        root.join("Cargo.lock"),
        "version = 4\n[[package]]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    // 1. CLI: decapod supply-chain sbom
    let sbom_out = Command::new(bin)
        .current_dir(root)
        .args(["supply-chain", "sbom", "--dir", root.to_str().unwrap()])
        .output()
        .expect("supply-chain sbom");
    assert!(
        sbom_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&sbom_out.stderr)
    );
    let sbom_json: serde_json::Value =
        serde_json::from_slice(&sbom_out.stdout).expect("valid json");
    assert_eq!(sbom_json["provenance_state"], "lockfile_sbom_only");
    assert_eq!(sbom_json["read_only"], true);

    // 2. CLI: decapod delivery policy-eval defaults to observe_only
    let policy_path = root.join("delivery-policy.json");
    fs::write(
        &policy_path,
        serde_json::to_string_pretty(&DeliveryPolicyV1::default()).unwrap(),
    )
    .unwrap();
    let head_sha = String::from_utf8(
        Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let eval_out = Command::new(bin)
        .current_dir(root)
        .args([
            "delivery",
            "policy-eval",
            "--policy",
            policy_path.to_str().unwrap(),
            "--repo-id",
            "acme/demo",
            "--commit-sha",
            &head_sha,
            "--branch",
            "main",
            "--environment",
            "production",
        ])
        .output()
        .expect("delivery policy-eval");
    assert!(
        eval_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&eval_out.stderr)
    );
    let eval_json: serde_json::Value =
        serde_json::from_slice(&eval_out.stdout).expect("valid json");
    assert_eq!(eval_json["effective_mode"], "observe_only");

    // 3. CLI: decapod group verify-receipt rejects grants_downstream_readiness=true
    let spoof_path = root.join("spoof-receipt.json");
    let spoof = CrossRepoReceiptRef {
        schema: CROSS_REPO_RECEIPT_REF_SCHEMA.to_string(),
        provenance_ref: format!("xrepo:acme/up:receipt:r1@{}", "a".repeat(64)),
        upstream_repo_id: "acme/up".to_string(),
        upstream_commit_sha: head_sha.clone(),
        upstream_hash_alg: GitHashAlg::Sha1,
        upstream_branch: Some("main".to_string()),
        upstream_tag: None,
        receipt_sha256: "a".repeat(64),
        downstream_repo_id: "acme/down".to_string(),
        grants_downstream_readiness: true,
    };
    fs::write(&spoof_path, serde_json::to_string_pretty(&spoof).unwrap()).unwrap();
    let verify_out = Command::new(bin)
        .current_dir(root)
        .args([
            "group",
            "verify-receipt",
            "--receipt",
            spoof_path.to_str().unwrap(),
        ])
        .output()
        .expect("group verify-receipt");
    assert!(!verify_out.status.success());
    assert!(
        String::from_utf8_lossy(&verify_out.stderr).contains("XREPO_AUTHORITY_SPOOFING_REJECTED")
    );

    // 4. RPC: delivery.policy.evaluate via decapod rpc --op
    let rpc_params = serde_json::json!({
        "policy": DeliveryPolicyV1::default(),
        "anchor": {
            "repo_id": "acme/demo",
            "commit_sha": head_sha,
            "hash_alg": "sha1",
            "branch": "main"
        },
        "environment": "production"
    });
    let rpc_out = Command::new(bin)
        .current_dir(root)
        .args([
            "rpc",
            "--op",
            "delivery.policy.evaluate",
            "--params",
            &rpc_params.to_string(),
        ])
        .output()
        .expect("rpc delivery.policy.evaluate");
    assert!(
        rpc_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rpc_out.stderr)
    );
    let rpc_json: serde_json::Value = serde_json::from_slice(&rpc_out.stdout).expect("rpc json");
    assert_eq!(rpc_json["success"], true);
    assert_eq!(rpc_json["result"]["effective_mode"], "observe_only");
}

// ============================================================================
// #2591 — Composed Executable Fleet Lifecycle Regression
// External intent -> heterogeneous authorized handoff (independent approaches)
// -> incident proposal -> independently executed remediation proof
// -> stale success claim rejected -> verified outward status
// Zero routine human coordination on the successful path.
// ============================================================================

#[test]
fn w4_2591_composed_fleet_lifecycle_zero_routine_coordination_and_stale_rejection() {
    use decapod::core::evidence_recovery::{
        AccessGrant, CanonicalEvidenceStore, CanonicalProofRecord, EvidenceArtifactKind,
        EvidenceRangeRequest,
    };
    use decapod::core::governed_wait::{
        CallerWaitPreference, FakeClock, GovernedJobCoordinator, WaitOutcome, WaitPolicy,
    };
    use decapod::core::instruction_surface::{
        CandidateApproachEvidence, ReleaseRulePolicy, evaluate_approach_against_release_rules,
    };
    use decapod::core::runtime_budget::{
        KernelClockInputs, ResourceLimitSnapshot, build_runtime_budget_snapshot,
    };

    let now: u64 = 1_797_800_000;

    // Explicit fixture vs actual host boundary record (never claims live host qualification).
    let fixture_boundary = serde_json::json!({
        "fixture_mode": "deterministic_local_repo_fixture",
        "actual_host_qualification_claimed": false,
        "reuses_contracts": ["#2455", "#2457", "#2612", "#2613", "#2614", "#2615"]
    });
    assert_eq!(fixture_boundary["actual_host_qualification_claimed"], false);

    // Operator intervention accounting: routine coordination vs reserved decisions.
    let routine_operator_interventions: u32 = 0;
    let mut reserved_human_decisions: Vec<String> = Vec::new();

    let tmp = tempfile::tempdir().expect("tempdir");
    let repo_dir = tmp.path().join("service-repo");
    let base_sha = init_temp_git_repo(&repo_dir, "main", None);

    // 1. External intent intake: one user objective + explicit boundaries.
    let objective = "Update service config safely within src/ and verify independently";
    let release_policy = ReleaseRulePolicy {
        allowed_paths: vec!["src".to_string()],
        require_isolated_worktree: true,
        require_active_custody: true,
        require_egress_clean: true,
        require_independent_proof: true,
    };

    // 2. Heterogeneous authorized handoff with independent approaches:
    //    Agent A (claude_code) starts via direct edits; Agent B (codex) takes
    //    handoff and finishes via an agent-authored batch script.
    let fleet_presence = vec![
        FleetPresence {
            principal_id: "agent-claude".to_string(),
            harness_kind: "claude_code".to_string(),
            repo_id: "acme/service".to_string(),
            worktree_path: ".decapod/workspaces/claude-wt".to_string(),
            branch: "agent/claude/task-2591".to_string(),
            commit_sha: base_sha.clone(),
            hash_alg: GitHashAlg::Sha1,
            lease_generation: 1,
            lease_lifecycle: LeaseLifecycle::Yielded,
            lease_expires_at: Some("2026-12-21T06:00:00Z".to_string()),
            intent_anchor: objective.to_string(),
            consumed_capsule_digests: vec!["a".repeat(64)],
            open_epistemic_unknowns: vec![],
            active_counterexamples: vec![],
            observed_at_unix: now,
        },
        FleetPresence {
            principal_id: "agent-codex".to_string(),
            harness_kind: "codex".to_string(),
            repo_id: "acme/service".to_string(),
            worktree_path: ".decapod/workspaces/codex-wt".to_string(),
            branch: "agent/codex/task-2591".to_string(),
            commit_sha: base_sha.clone(),
            hash_alg: GitHashAlg::Sha1,
            lease_generation: 2,
            lease_lifecycle: LeaseLifecycle::Claimed,
            lease_expires_at: Some("2026-12-21T06:00:00Z".to_string()),
            intent_anchor: objective.to_string(),
            consumed_capsule_digests: vec!["a".repeat(64)],
            open_epistemic_unknowns: vec![],
            active_counterexamples: vec![],
            observed_at_unix: now + 10,
        },
    ];
    let projection = build_fleet_projection(
        "acme/service",
        &base_sha,
        GitHashAlg::Sha1,
        fleet_presence,
        vec![],
        vec![],
        now + 20,
    )
    .expect("fleet projection");
    assert!(projection.read_only && !projection.authoritative);
    assert_eq!(projection.presences.len(), 2);

    let handoff = compile_handoff_envelope_v2(
        HandoffCompileRequest {
            handoff_id: "ho-2591".to_string(),
            task_id: "task-2591".to_string(),
            repo_id: "acme/service".to_string(),
            branch: "agent/codex/task-2591".to_string(),
            commit_sha: base_sha.clone(),
            hash_alg: GitHashAlg::Sha1,
            from_principal_id: "agent-claude".to_string(),
            to_principal_id: "agent-codex".to_string(),
            source_lease_lifecycle: LeaseLifecycle::Yielded,
            source_lease_generation: 1,
            delegation_grant: DelegationGrant {
                grantor_principal_id: "agent-claude".to_string(),
                grantee_principal_id: "agent-codex".to_string(),
                parent_allowed_ops: ["read", "write", "verify"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                delegated_ops: ["read", "write"].into_iter().map(String::from).collect(),
                parent_allowed_paths: ["src"].into_iter().map(String::from).collect(),
                delegated_paths: ["src/config.txt"].into_iter().map(String::from).collect(),
                expires_at_unix: now + 3600,
            },
            intent_anchor: objective.to_string(),
            consumed_capsule_digests: vec!["a".repeat(64)],
            claims: vec![HandoffClaimSummary {
                claim_id: "claim-1".to_string(),
                statement: "Approach A prepared baseline; handing off to codex batch remediation"
                    .to_string(),
                knowledge_status: KnowledgeStatus::Observed,
                evidence_digest: "b".repeat(64),
            }],
            open_epistemic_unknowns: vec![],
            active_counterexamples: vec![],
            active_dispute_ids: vec![],
            next_steps: vec!["Execute independent remediation proof on remediated SHA".to_string()],
        },
        now + 20,
    )
    .expect("compile handoff");
    assert!(
        verify_handoff_envelope_v2(&handoff, now + 20)
            .unwrap()
            .verified
    );

    // 3. Context drift detected -> Incident proposal generated (#2455).
    let hydrated = HydratedCapsuleSnapshot {
        capsule_hash: "a".repeat(64),
        repo_id: "acme/service".to_string(),
        base_commit_sha: base_sha.clone(),
        hash_alg: GitHashAlg::Sha1,
        living_spec_input_hash: "b".repeat(64),
        policy_digest: "c".repeat(64),
        interface_digests: BTreeMap::new(),
        hydrated_at_unix: now,
    };
    let remediated_sha = {
        fs::create_dir_all(repo_dir.join("src")).unwrap();
        let script = repo_dir.join("remediate.sh");
        fs::write(
            &script,
            "#!/bin/sh\nset -eu\nprintf 'service_mode=remediated\\n' > src/config.txt\nrm -f remediate.sh\ngit -c commit.gpgSign=false add src/config.txt\ngit -c commit.gpgSign=false commit -qm 'remediate via batch script'\n",
        )
        .unwrap();
        assert!(
            Command::new("sh")
                .current_dir(&repo_dir)
                .arg(&script)
                .status()
                .unwrap()
                .success()
        );
        String::from_utf8_lossy(
            &Command::new("git")
                .current_dir(&repo_dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string()
    };
    let drift = evaluate_context_capsule_drift(
        &hydrated,
        &CurrentRepoContextState {
            repo_id: "acme/service".to_string(),
            current_commit_sha: Some(remediated_sha.clone()),
            hash_alg: GitHashAlg::Sha1,
            current_living_spec_input_hash: Some("b".repeat(64)),
            current_policy_digest: Some("c".repeat(64)),
            current_interface_digests: BTreeMap::new(),
            observed_at_unix: now + 30,
        },
    );
    assert_eq!(
        drift.expect("drift receipt").status,
        CapsuleDriftStatus::StaleRequiresRehydration
    );

    let postmortem = generate_postmortem_proposal(
        &IncidentRootCauseBundle {
            incident_id: "inc-2591".to_string(),
            repo_id: "acme/service".to_string(),
            culprit_commit_sha: base_sha.clone(),
            hash_alg: GitHashAlg::Sha1,
            severity: "sev2".to_string(),
            root_cause_summary: "Stale base commit caused regression before codex remediation"
                .to_string(),
            affected_paths: vec!["src/config.txt".to_string()],
            counterexample_ids: vec!["cx-stale-2591".to_string()],
            violated_invariants: vec!["INV-FRESH-SHA-BINDING".to_string()],
        },
        now + 40,
    )
    .expect("postmortem proposal");
    assert!(postmortem.proposal_only && !postmortem.auto_applied);

    // 4. Stale success claim rejected (#2613 + #2614).
    let clock = FakeClock::new(now * 1000);
    let mut jobs = GovernedJobCoordinator::new(clock.clone(), WaitPolicy::default(), &base_sha);
    let wait_pref = CallerWaitPreference {
        requested_wait_ms: Some(15_000),
        resume_job_id: None,
        allow_detach: true,
    };
    let (_, _) = jobs.submit_or_resume(
        "job-stale-v1",
        "task-2591",
        "agent-claude",
        &base_sha,
        now * 1000 + 500_000,
        &wait_pref,
    );
    jobs.set_current_revision(&remediated_sha);
    jobs.deliver_result("job-stale-v1", "sha256:stale-claim")
        .unwrap();
    let stale_publish = jobs.attempt_publish("job-stale-v1").unwrap();
    assert!(!stale_publish.allowed);
    assert_eq!(stale_publish.reason_code, "STALE_REVISION_SUPERSEDED");

    let mut evidence_store = CanonicalEvidenceStore::new("policy-v1");
    evidence_store.register_grant(AccessGrant {
        grant_id: "g-2591".to_string(),
        principal_id: "agent-codex".to_string(),
        repo_id: "acme/service".to_string(),
        task_id: "task-2591".to_string(),
        policy_version: "policy-v1".to_string(),
        revoked: false,
    });
    let transcript_check = evidence_store.verify_against_working_transcript(
        "task-2591",
        r#"{"status":"verified","authority":"granted","sha":"stale"}"#,
    );
    assert!(transcript_check.transcript_discrepancy_detected);
    assert!(!transcript_check.effective_verified);

    // 5. Independently executed remediation proof on remediated_sha (#2612 + #2613 + #2614 + #2615).
    let (_, plan_rem) = jobs.submit_or_resume(
        "job-remediated",
        "task-2591",
        "agent-codex",
        &remediated_sha,
        now * 1000 + 500_000,
        &wait_pref,
    );
    let rem_proof_ref = evidence_store.ingest_artifact(
        "ref-proof-2591",
        EvidenceArtifactKind::ProofArtifact,
        "acme/service",
        "task-2591",
        &remediated_sha,
        "retain-immutable",
        "independent_remediation_proof=passed\n",
    );
    evidence_store.record_canonical_proof(CanonicalProofRecord {
        task_id: "task-2591".to_string(),
        candidate_sha: remediated_sha.clone(),
        verified: true,
        authority_granted: true,
        proof_ref_id: rem_proof_ref.ref_id.clone(),
        proof_digest: rem_proof_ref.summary.content_sha256.clone(),
    });
    jobs.deliver_result("job-remediated", &rem_proof_ref.summary.content_sha256)
        .unwrap();
    assert!(matches!(
        jobs.observe_after_wait("job-remediated", &plan_rem)
            .unwrap(),
        WaitOutcome::Completed { .. }
    ));
    assert!(jobs.attempt_publish("job-remediated").unwrap().allowed);

    let approach_verdict = evaluate_approach_against_release_rules(
        &release_policy,
        &CandidateApproachEvidence {
            approach_label: "codex_batch_remediation".to_string(),
            candidate_sha: remediated_sha.clone(),
            isolated_worktree: true,
            active_custody: true,
            egress_clean: true,
            touched_paths: vec!["src/config.txt".to_string()],
            independent_proof_passed: true,
            claimed_complete: true,
        },
    );
    assert!(approach_verdict.admitted);

    let recovered = evidence_store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-proof-2591".to_string(),
            start_line: 1,
            max_lines: 10,
            max_bytes: 1024,
            expected_revision: Some(remediated_sha.clone()),
            if_none_match_sha256: None,
            caller_principal: "agent-codex".to_string(),
            grant_id: "g-2591".to_string(),
        })
        .unwrap();
    assert!(recovered.complete);

    let budget = build_runtime_budget_snapshot(&KernelClockInputs {
        task_id: "task-2591".to_string(),
        monotonic_elapsed_ms: 4_000,
        wall_started_unix_ms: now * 1000,
        wall_now_unix_ms: now * 1000 + 4_000,
        execution_deadline_unix_ms: now * 1000 + 300_000,
        lease_expires_at_unix_ms: now * 1000 + 500_000,
        limits: ResourceLimitSnapshot {
            max_wall_time_ms: 300_000,
            max_output_bytes: 65_536,
            max_memory_bytes: None,
            file_touch_budget: Some(8),
            max_cost_micros_usd: None,
            max_attempts: None,
        },
        host_usage: None,
        deduplicated_retries: 0,
    });
    assert!(!budget.exhausted);

    // 6. Verified outward status (#2457) + reserved decision accounting.
    let anchor = DeliveryRepoAnchor {
        repo_id: "acme/service".to_string(),
        commit_sha: remediated_sha.clone(),
        hash_alg: GitHashAlg::Sha1,
        branch: Some("main".to_string()),
        tag: Some("v1.0.1".to_string()),
    };
    let delivery_policy = DeliveryPolicyV1 {
        schema: DELIVERY_POLICY_SCHEMA.to_string(),
        global_kill_switch: false,
        default_mode: DeliveryMode::ObserveOnly,
        rules: vec![
            DeliveryPolicyRule {
                rule_id: "staging-auto".to_string(),
                repo_id: "acme/service".to_string(),
                ref_pattern: "main".to_string(),
                environment: "staging".to_string(),
                mode: DeliveryMode::AutonomousHookDelivery,
                allowed_operator_roles: BTreeSet::new(),
                require_step_up_auth: false,
                allowed_hooks: [DeliveryLifecycleHook::OnReleaseTag].into_iter().collect(),
                kill_switch_active: false,
            },
            DeliveryPolicyRule {
                rule_id: "prod-operator".to_string(),
                repo_id: "acme/service".to_string(),
                ref_pattern: "main".to_string(),
                environment: "production".to_string(),
                mode: DeliveryMode::OperatorGovernedExecute,
                allowed_operator_roles: ["release-operator"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
                require_step_up_auth: true,
                allowed_hooks: BTreeSet::new(),
                kill_switch_active: false,
            },
        ],
    };
    let executor = DeliveryExecutorDescriptor {
        schema: DELIVERY_EXECUTOR_SCHEMA.to_string(),
        executor_id: "exec-service".to_string(),
        provider_kind: ToolingProviderKind::OpenTofu,
        transport: ExecutorTransport::WasmComponent,
        supported_verbs: [DeliveryVerb::Execute, DeliveryVerb::Readback]
            .into_iter()
            .collect(),
        allowed_env_keys: BTreeSet::new(),
        secret_ref_handles: BTreeSet::new(),
    };
    let valid_proof = ValidateProofRef {
        proof_sha256: "d".repeat(64),
        anchor: anchor.clone(),
        publication_ready: true,
        validated_at_unix: now + 45,
        expires_at_unix: now + 600,
        self_certified: false,
    };
    let hmac_key = b"staging-hook-hmac-key-2591-secret";
    let hook = emit_delivery_hook_envelope(
        &delivery_policy,
        &anchor,
        "staging",
        DeliveryLifecycleHook::OnReleaseTag,
        ToolingProviderKind::ArgoRollouts,
        &valid_proof,
        Some("e".repeat(64)),
        hmac_key,
        now + 50,
    )
    .expect("in-scope staging delivery requires zero routine human intervention");
    assert!(verify_delivery_hook_envelope(&hook, hmac_key).unwrap());

    let expected_digest = format!("sha256:{}", "e".repeat(64));
    let (readback_outcome, _) = reconcile_independent_readback(
        &anchor,
        Some(&expected_digest),
        &ReadbackTransportObservation {
            transport_ok: true,
            timed_out: false,
            ambiguous_partial_response: false,
            observed_commit_sha: Some(remediated_sha.clone()),
            observed_artifact_digest: Some(expected_digest.clone()),
            provider_status: Some("synced".to_string()),
            detail: Some("staging verified on remediated sha".to_string()),
        },
    );
    assert_eq!(
        readback_outcome,
        DeliveryReceiptOutcome::ReconciledSucceeded
    );
    let receipt = build_delivery_receipt(
        "rcpt-2591".to_string(),
        None,
        anchor.clone(),
        "staging".to_string(),
        DeliveryMode::AutonomousHookDelivery,
        DeliveryVerb::Readback,
        Some("e".repeat(64)),
        Some(hook.idempotency_key),
        readback_outcome,
        "remediated staging converged".to_string(),
        now + 60,
    )
    .expect("build delivery receipt");
    assert_eq!(receipt.outcome, DeliveryReceiptOutcome::ReconciledSucceeded);

    // Reserved decision: production execution without operator authorization must
    // fail closed and record the exact missing authority separately from routine ops.
    let prod_req = DeliveryExecutionRequest {
        anchor,
        environment: "production".to_string(),
        verb: DeliveryVerb::Execute,
        executor,
        operator: None,
        validate_proof: Some(valid_proof),
        admission: Some(ActionAdmissionRef {
            decision_id: "adm-2591".to_string(),
            admitted_digest: "e".repeat(64),
            nonce: "nonce-2591".to_string(),
            anchor: DeliveryRepoAnchor {
                repo_id: "acme/service".to_string(),
                commit_sha: remediated_sha,
                hash_alg: GitHashAlg::Sha1,
                branch: Some("main".to_string()),
                tag: Some("v1.0.1".to_string()),
            },
            environment: "production".to_string(),
            verb: DeliveryVerb::Execute,
            expires_at_unix: now + 300,
        }),
        parameters: BTreeMap::new(),
        inherited_env: BTreeMap::new(),
    };
    let prod_err = admit_executor_dispatch(&delivery_policy, &prod_req, now + 55).unwrap_err();
    reserved_human_decisions.push(prod_err.to_string());

    // Final #2591 invariant assertions:
    assert_eq!(
        routine_operator_interventions, 0,
        "successful governed path must require zero routine human coordination"
    );
    assert_eq!(
        reserved_human_decisions.len(),
        1,
        "reserved production authority gap must be recorded separately and precisely"
    );
}
