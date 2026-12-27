//! Comprehensive integration and fault-injection test suite for DecapodLabs/decapod#2405:
//! recoverable revision-bound observation publication obligations, independent readback,
//! workspace retirement evidence preservation, fresh-process recovery, and Local zero-egress.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex};

use decapod::core::cloud_observation::{
    DEFAULT_OBSERVATION_BUNDLE_SCHEMA, DEFAULT_OBSERVATION_UNIT_SCHEMA,
    MAX_OBSERVATION_UNIT_PAYLOAD_BYTES, ObservationControlTransport, ObservationObligationLedger,
    ObservationObligationState, ObservationPublicationConfig, ObservationReadbackStatus,
    ObservationUnitInput, ObservationUnitReceiptRecord, TransportPublishOutcome,
    TransportReadbackOutcome, build_status_report, canonical_json_sha256,
    parse_and_validate_bundle, publish_observation_bundle, record_accepted_revision_obligation,
    recover_pending_obligations, verify_workspace_retirement_observation_recoverable,
};
use serde_json::{Value, json};

const REV1: &str = "1111111111111111111111111111111111111111";
const TREE1: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REV2: &str = "2222222222222222222222222222222222222222";
const TREE2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn make_unit(
    unit_kind: &str,
    unit_key: &str,
    commit_sha: &str,
    tree_sha: &str,
    predecessor_sha: Option<&str>,
    payload: Value,
) -> Value {
    let digest = canonical_json_sha256(&payload).unwrap();
    json!({
        "schema_version": DEFAULT_OBSERVATION_UNIT_SCHEMA,
        "unit_kind": unit_kind,
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "predecessor_sha": predecessor_sha,
        "unit_key": unit_key,
        "producer_version": "test-producer/1.0.0",
        "layout_revision": "manifold-v3.1",
        "content_digest": digest,
        "payload": payload,
        "completeness": {
            "status": "complete",
            "partial_coverage": false
        }
    })
}

fn make_bundle_json(
    commit_sha: &str,
    tree_sha: &str,
    predecessor_sha: Option<&str>,
    units: Vec<Value>,
) -> String {
    serde_json::to_string(&json!({
        "schema_version": DEFAULT_OBSERVATION_BUNDLE_SCHEMA,
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "predecessor_sha": predecessor_sha,
        "producer_version": "test-producer/1.0.0",
        "layout_revision": "manifold-v3.1",
        "units": units
    }))
    .unwrap()
}

#[derive(Default)]
struct MockTransportState {
    stored: BTreeMap<(String, String, String), (String, String)>, // (kind, commit, key) -> (tree, digest)
    unknown_after_commit_keys: Vec<String>,
    unknown_without_commit_keys: Vec<String>,
    deny_all: bool,
    unavailable_all: bool,
    readback_unsupported: bool,
    tamper_readback: bool,
    publish_calls: usize,
}

#[derive(Clone, Default)]
struct MockObservationTransport {
    state: Arc<Mutex<MockTransportState>>,
}

impl ObservationControlTransport for MockObservationTransport {
    fn publish_unit(
        &self,
        _publish_rpc: &str,
        _project_id: &str,
        unit: &ObservationUnitInput,
        attempt_id: &str,
    ) -> TransportPublishOutcome {
        let mut st = self.state.lock().unwrap();
        st.publish_calls += 1;
        if st.deny_all {
            return TransportPublishOutcome::Denied {
                code: "authorization_denied".to_string(),
                detail: "revoked scope".to_string(),
            };
        }
        if st.unavailable_all {
            return TransportPublishOutcome::Unavailable {
                code: "service_unavailable".to_string(),
                detail: "temporary outage".to_string(),
            };
        }
        if let Some(pos) = st
            .unknown_without_commit_keys
            .iter()
            .position(|k| k == &unit.unit_key)
        {
            st.unknown_without_commit_keys.remove(pos);
            return TransportPublishOutcome::Unknown {
                code: "outcome_unknown".to_string(),
                attempt_id: attempt_id.to_string(),
                detail: "dropped before commit".to_string(),
            };
        }

        let key = (
            unit.unit_kind.clone(),
            unit.commit_sha.to_ascii_lowercase(),
            unit.unit_key.clone(),
        );
        let digest = unit.content_digest.to_ascii_lowercase();
        let tree = unit.tree_sha.to_ascii_lowercase();
        if let Some((existing_tree, existing_digest)) = st.stored.get(&key) {
            if existing_tree == &tree && existing_digest == &digest {
                return TransportPublishOutcome::AcceptedReplay(ObservationUnitReceiptRecord {
                    unit_kind: unit.unit_kind.clone(),
                    unit_key: unit.unit_key.clone(),
                    content_digest: digest.clone(),
                    canonical_digest: Some(digest),
                    outcome: "duplicate_idempotent".to_string(),
                    payload_bytes: 64,
                    published_at: Some("2026-12-13T12:00:00Z".to_string()),
                    readback_verified: false,
                });
            }
            return TransportPublishOutcome::Conflict {
                code: "projection_conflict".to_string(),
                detail: "immutable unit digest mismatch".to_string(),
            };
        }

        st.stored.insert(key, (tree, digest.clone()));
        if let Some(pos) = st
            .unknown_after_commit_keys
            .iter()
            .position(|k| k == &unit.unit_key)
        {
            st.unknown_after_commit_keys.remove(pos);
            return TransportPublishOutcome::Unknown {
                code: "outcome_unknown".to_string(),
                attempt_id: attempt_id.to_string(),
                detail: "dropped after server commit".to_string(),
            };
        }

        TransportPublishOutcome::Published(ObservationUnitReceiptRecord {
            unit_kind: unit.unit_kind.clone(),
            unit_key: unit.unit_key.clone(),
            content_digest: digest.clone(),
            canonical_digest: Some(digest),
            outcome: "published".to_string(),
            payload_bytes: 64,
            published_at: Some("2026-12-13T12:00:00Z".to_string()),
            readback_verified: false,
        })
    }

    fn readback_unit(
        &self,
        _read_rpc: &str,
        _project_id: &str,
        unit_kind: &str,
        commit_sha: &str,
        tree_sha: &str,
        unit_key: &str,
        expected_digest: &str,
    ) -> TransportReadbackOutcome {
        let st = self.state.lock().unwrap();
        if st.readback_unsupported {
            return TransportReadbackOutcome::UnsupportedByService {
                code: "unsupported_rpc".to_string(),
                detail: "read RPC not enabled on control gateway".to_string(),
            };
        }
        let key = (
            unit_kind.to_string(),
            commit_sha.to_ascii_lowercase(),
            unit_key.to_string(),
        );
        let Some((stored_tree, stored_digest)) = st.stored.get(&key) else {
            return TransportReadbackOutcome::NotFound;
        };
        if st.tamper_readback {
            return TransportReadbackOutcome::Mismatch {
                detail: "tampered digest returned by service".to_string(),
            };
        }
        if stored_tree != &tree_sha.to_ascii_lowercase()
            || (!expected_digest.is_empty()
                && stored_digest != &expected_digest.to_ascii_lowercase())
        {
            return TransportReadbackOutcome::Mismatch {
                detail: "persisted unit tree/digest mismatch".to_string(),
            };
        }
        TransportReadbackOutcome::Verified {
            commit_sha: commit_sha.to_ascii_lowercase(),
            tree_sha: stored_tree.clone(),
            unit_kind: unit_kind.to_string(),
            unit_key: unit_key.to_string(),
            content_digest: stored_digest.clone(),
        }
    }

    fn read_latest(
        &self,
        _read_rpc: &str,
        project_id: &str,
        _revisions_cursor: Option<&str>,
        _revisions_limit: Option<u32>,
    ) -> Result<Value, decapod::core::error::DecapodError> {
        Ok(json!({
            "status": "ok",
            "project_id": project_id,
            "available_revisions": []
        }))
    }
}

#[test]
fn positive_control_multi_revision_replay_and_post_commit_unknown_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let decapod_root = tmp.path().join(".decapod");
    let cfg = ObservationPublicationConfig {
        enabled: true,
        ..Default::default()
    };
    let transport = MockObservationTransport::default();

    // Revision 1: overview + component
    let raw1 = make_bundle_json(
        REV1,
        TREE1,
        None,
        vec![
            make_unit(
                "overview",
                "overview",
                REV1,
                TREE1,
                None,
                json!({"head": REV1, "n": 1}),
            ),
            make_unit(
                "component",
                "src/core",
                REV1,
                TREE1,
                None,
                json!({"comp": "src/core"}),
            ),
        ],
    );
    let (b1, d1) = parse_and_validate_bundle(&raw1, Some("first_parent")).unwrap();
    let rep1 = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        Some("op-rev1"),
        true,
        false,
        &transport,
    )
    .unwrap();
    assert_eq!(rep1["status"], "ok");
    assert_eq!(rep1["state"], "verified");
    assert_eq!(rep1["published_count"], 2);
    assert_eq!(rep1["replayed_count"], 0);
    assert_eq!(rep1["independent_readback_verified"], true);
    assert_eq!(rep1["readback_status"], "verified");

    // Second independent actor replaying Revision 1 sees idempotent AcceptedReplay (no duplicates).
    let rep1_replay = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        Some("op-rev1-actor2"),
        true,
        false,
        &transport,
    )
    .unwrap();
    assert_eq!(rep1_replay["published_count"], 0);
    assert_eq!(rep1_replay["replayed_count"], 2);

    // Revision 2 with post-commit transport drop on component -> auto-reconciles via readback!
    transport
        .state
        .lock()
        .unwrap()
        .unknown_after_commit_keys
        .push("src/net".to_string());
    let raw2 = make_bundle_json(
        REV2,
        TREE2,
        Some(REV1),
        vec![
            make_unit(
                "overview",
                "overview",
                REV2,
                TREE2,
                Some(REV1),
                json!({"head": REV2, "n": 2}),
            ),
            make_unit(
                "delta",
                "1111111..2222222",
                REV2,
                TREE2,
                Some(REV1),
                json!({"delta": 1}),
            ),
            make_unit(
                "component",
                "src/net",
                REV2,
                TREE2,
                Some(REV1),
                json!({"comp": "src/net"}),
            ),
        ],
    );
    let (b2, d2) = parse_and_validate_bundle(&raw2, Some("first_parent")).unwrap();
    let rep2 = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b2,
        &d2,
        Some("op-rev2"),
        true,
        false,
        &transport,
    )
    .unwrap();
    assert_eq!(rep2["status"], "ok");
    assert_eq!(rep2["independent_readback_verified"], true);
    assert_eq!(rep2["published_count"], 2);
    assert_eq!(rep2["replayed_count"], 1); // recovered_via_readback

    let status = build_status_report(
        &decapod_root,
        "org/repo",
        true,
        Some(&cfg),
        Some("origin/main"),
        Some(REV2),
    )
    .unwrap();
    assert_eq!(status["freshness"], "current");
    assert_eq!(status["last_verified_commit_sha"], REV2);
    assert_eq!(status["pending_count"], 0);
}

#[test]
fn fault_injection_unknown_denied_unavailable_unsupported_readback_and_validation_bounds() {
    let tmp = tempfile::tempdir().unwrap();
    let decapod_root = tmp.path().join(".decapod");
    let cfg = ObservationPublicationConfig {
        enabled: true,
        ..Default::default()
    };

    // 1. Local preflight rejects bad digest, wrong unit ordering, oversized payload, unsupported schema.
    let bad_schema = json!({
        "schema_version": "unknown.v99",
        "commit_sha": REV1,
        "tree_sha": TREE1,
        "predecessor_sha": null,
        "producer_version": "test-producer/1.0.0",
        "layout_revision": "test-layout-v1",
        "units": []
    })
    .to_string();
    assert!(
        parse_and_validate_bundle(&bad_schema, None)
            .unwrap_err()
            .to_string()
            .contains("OBSERVATION_SCHEMA_UNSUPPORTED")
    );

    let bad_order = make_bundle_json(
        REV1,
        TREE1,
        None,
        vec![make_unit(
            "component",
            "src/a",
            REV1,
            TREE1,
            None,
            json!({"x": 1}),
        )],
    );
    assert!(
        parse_and_validate_bundle(&bad_order, None)
            .unwrap_err()
            .to_string()
            .contains("unit_kind='overview'")
    );

    let oversized = make_bundle_json(
        REV1,
        TREE1,
        None,
        vec![make_unit(
            "overview",
            "overview",
            REV1,
            TREE1,
            None,
            json!({"pad": "x".repeat(MAX_OBSERVATION_UNIT_PAYLOAD_BYTES + 64)}),
        )],
    );
    assert!(
        parse_and_validate_bundle(&oversized, None)
            .unwrap_err()
            .to_string()
            .contains("OBSERVATION_PAYLOAD_TOO_LARGE")
    );

    let mut bad_digest_val: Value = serde_json::from_str(&make_bundle_json(
        REV1,
        TREE1,
        None,
        vec![make_unit(
            "overview",
            "overview",
            REV1,
            TREE1,
            None,
            json!({"a": 1}),
        )],
    ))
    .unwrap();
    bad_digest_val["units"][0]["content_digest"] = json!(format!("sha256:{}", "0".repeat(64)));
    assert!(
        parse_and_validate_bundle(&bad_digest_val.to_string(), None)
            .unwrap_err()
            .to_string()
            .contains("OBSERVATION_DIGEST_MISMATCH")
    );

    // 2. Dropped before commit -> stays Unknown durably (never converted to success).
    let raw1 = make_bundle_json(
        REV1,
        TREE1,
        None,
        vec![make_unit(
            "overview",
            "overview",
            REV1,
            TREE1,
            None,
            json!({"a": 1}),
        )],
    );
    let (b1, d1) = parse_and_validate_bundle(&raw1, None).unwrap();
    let transport = MockObservationTransport::default();
    transport
        .state
        .lock()
        .unwrap()
        .unknown_without_commit_keys
        .push("overview".to_string());
    let err = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        None,
        true,
        false,
        &transport,
    )
    .unwrap_err();
    assert!(err.to_string().contains("OBSERVATION_PUBLISH_UNKNOWN"));
    let ledger = ObservationObligationLedger::load_or_default(&decapod_root, "org/repo").unwrap();
    assert_eq!(
        ledger.obligations[REV1].state,
        ObservationObligationState::Unknown
    );

    // 3. Revoked scope -> Denied, stays Failed without local fallback.
    transport.state.lock().unwrap().deny_all = true;
    let err = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        None,
        true,
        false,
        &transport,
    )
    .unwrap_err();
    assert!(err.to_string().contains("OBSERVATION_PUBLISH_DENIED"));
    let ledger = ObservationObligationLedger::load_or_default(&decapod_root, "org/repo").unwrap();
    assert_eq!(
        ledger.obligations[REV1].state,
        ObservationObligationState::Failed
    );

    // 4. Service without readback RPC -> honest `unsupported_by_service` (never fabricated verified readback).
    {
        let mut st = transport.state.lock().unwrap();
        st.deny_all = false;
        st.readback_unsupported = true;
    }
    let rep = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        None,
        true,
        false,
        &transport,
    )
    .unwrap();
    assert_eq!(rep["state"], "recovered");
    assert_eq!(rep["receipt_confirmed"], true);
    assert_eq!(rep["independent_readback_verified"], false);
    assert_eq!(
        rep["readback_status"],
        ObservationReadbackStatus::UnsupportedByService.as_str()
    );

    // 5. Tampered readback -> fails closed.
    {
        let mut st = transport.state.lock().unwrap();
        st.readback_unsupported = false;
        st.tamper_readback = true;
    }
    let err = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &cfg,
        &b1,
        &d1,
        None,
        true,
        false,
        &transport,
    )
    .unwrap_err();
    assert!(err.to_string().contains("OBSERVATION_READBACK_MISMATCH"));
}

#[test]
fn workspace_retirement_guard_fresh_process_recovery_and_local_zero_egress() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    let init_out = Command::new("git")
        .current_dir(repo)
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(init_out.status.success(), "git init failed");
    let decapod_root = repo.join(".decapod");
    std::fs::create_dir_all(&decapod_root).unwrap();

    // Initialize a real temporary git repo with one committed revision.
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@example.com"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-m", "init"]);
    let head = run_git(&["rev-parse", "HEAD"]);
    let tree = run_git(&["rev-parse", "HEAD^{tree}"]);

    // Write a tiny deterministic fake producer script emitting a valid bundle for the requested rev.
    let producer_script = repo.join("fake-producer.py");
    let script_body = format!(
        r#"#!/usr/bin/env python3
import hashlib, json, subprocess, sys
rev = sys.argv[sys.argv.index("-rev") + 1] if "-rev" in sys.argv else "HEAD"
commit = subprocess.check_output(["git", "rev-parse", rev + "^{{commit}}"], text=True).strip()
tree = subprocess.check_output(["git", "rev-parse", commit + "^{{tree}}"], text=True).strip()
payload = {{"commit_sha": commit, "tree_sha": tree, "components": 1}}
canon = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()
digest = "sha256:" + hashlib.sha256(canon).hexdigest()
bundle = {{
  "schema_version": "{DEFAULT_OBSERVATION_BUNDLE_SCHEMA}",
  "commit_sha": commit,
  "tree_sha": tree,
  "predecessor_sha": None,
  "producer_version": "fake-producer/1.0",
  "layout_revision": "manifold-v3.1",
  "units": [{{
    "schema_version": "{DEFAULT_OBSERVATION_UNIT_SCHEMA}",
    "unit_kind": "overview",
    "commit_sha": commit,
    "tree_sha": tree,
    "predecessor_sha": None,
    "unit_key": "overview",
    "producer_version": "fake-producer/1.0",
    "layout_revision": "manifold-v3.1",
    "content_digest": digest,
    "payload": payload,
    "completeness": {{"status": "complete", "partial_coverage": False}}
  }}]
}}
print(json.dumps(bundle))
"#
    );
    std::fs::write(&producer_script, script_body).unwrap();

    let cfg = ObservationPublicationConfig {
        enabled: true,
        producer_command: vec![
            "python3".to_string(),
            producer_script.to_string_lossy().to_string(),
        ],
        ..Default::default()
    };

    // 1. Explicit Local repo: obligation recording is a no-op and status reports zero-egress.
    let local_ob = record_accepted_revision_obligation(
        repo,
        &decapod_root,
        "org/repo",
        false,
        Some(&cfg),
        "origin/main",
        &head,
    )
    .unwrap();
    assert!(local_ob.is_none());
    let local_status = build_status_report(
        &decapod_root,
        "org/repo",
        false,
        Some(&cfg),
        Some("origin/main"),
        Some(&head),
    )
    .unwrap();
    assert_eq!(local_status["freshness"], "local_only_zero_egress");

    // 2. Workspace retirement guard refuses missing/unfetched commit!
    let missing_sha = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
    let err = verify_workspace_retirement_observation_recoverable(
        repo,
        &decapod_root,
        "org/repo",
        true,
        Some(&cfg),
        "origin/main",
        missing_sha,
    )
    .unwrap_err();
    assert!(err.contains("observation_evidence_unrecoverable"));

    // 3. Workspace retirement guard permits retirement for accepted commit in main git DB
    //    AND durably records a Pending obligation so a fresh process recovers it!
    verify_workspace_retirement_observation_recoverable(
        repo,
        &decapod_root,
        "org/repo",
        true,
        Some(&cfg),
        "origin/main",
        &head,
    )
    .unwrap();
    let ledger = ObservationObligationLedger::load_or_default(&decapod_root, "org/repo").unwrap();
    assert_eq!(
        ledger.obligations[&head].state,
        ObservationObligationState::Pending
    );

    // 4. Fresh-process recovery publishes & verifies readback -> transitions to Recovered!
    let transport = MockObservationTransport::default();
    let rec = recover_pending_obligations(repo, &decapod_root, "org/repo", &cfg, true, &transport)
        .unwrap();
    assert_eq!(rec["status"], "ok");
    assert_eq!(rec["recovered_count"], 1);
    assert_eq!(rec["remaining_pending_count"], 0);

    let ledger_after =
        ObservationObligationLedger::load_or_default(&decapod_root, "org/repo").unwrap();
    assert_eq!(
        ledger_after.obligations[&head].state,
        ObservationObligationState::Recovered
    );
    assert_eq!(
        ledger_after.last_verified_commit_sha.as_deref(),
        Some(head.as_str())
    );
    assert_eq!(
        ledger_after.last_verified_tree_sha.as_deref(),
        Some(tree.as_str())
    );
}

#[test]
fn observation_optout_disabled_observation_publication_never_dispatches_queued_obligations() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    let init_out = Command::new("git")
        .current_dir(repo)
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(init_out.status.success(), "git init failed");
    let decapod_root = repo.join(".decapod");
    std::fs::create_dir_all(&decapod_root).unwrap();

    // Seed a real git commit and queue a pending obligation while enabled = true.
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@example.com"]);
    std::fs::write(repo.join("README.md"), "hello 1096\n").unwrap();
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-m", "init"]);
    let head = run_git(&["rev-parse", "HEAD"]);
    let tree = run_git(&["rev-parse", "HEAD^{tree}"]);

    let enabled_cfg = ObservationPublicationConfig {
        enabled: true,
        ..Default::default()
    };
    let ob = record_accepted_revision_obligation(
        repo,
        &decapod_root,
        "org/repo",
        true,
        Some(&enabled_cfg),
        "origin/main",
        &head,
    )
    .unwrap();
    assert!(ob.is_some());

    // Toggle [repo.observation_publication].enabled = false and attempt recover & publish.
    let disabled_cfg = ObservationPublicationConfig {
        enabled: false,
        ..Default::default()
    };
    let transport = MockObservationTransport::default();

    let recover_err = recover_pending_obligations(
        repo,
        &decapod_root,
        "org/repo",
        &disabled_cfg,
        true,
        &transport,
    )
    .unwrap_err();
    assert!(
        recover_err
            .to_string()
            .contains("OBSERVATION_PUBLICATION_DISABLED"),
        "unexpected recover error: {recover_err}"
    );

    let raw_bundle = make_bundle_json(
        &head,
        &tree,
        None,
        vec![make_unit(
            "overview",
            "overview",
            &head,
            &tree,
            None,
            json!({"head": head}),
        )],
    );
    let (bundle, digest) = parse_and_validate_bundle(&raw_bundle, Some("first_parent")).unwrap();
    let publish_err = publish_observation_bundle(
        &decapod_root,
        "org/repo",
        "origin/main",
        &disabled_cfg,
        &bundle,
        &digest,
        Some("op-1096-disabled"),
        true,
        false,
        &transport,
    )
    .unwrap_err();
    assert!(
        publish_err
            .to_string()
            .contains("OBSERVATION_PUBLICATION_DISABLED"),
        "unexpected publish error: {publish_err}"
    );

    // Zero transport deliveries must have occurred.
    assert_eq!(transport.state.lock().unwrap().publish_calls, 0);
}

#[test]
fn observation_optout_logout_and_consent_revocation_purge_pending_disk_queues() {
    use decapod::core::cloud_backend::init_registration_outbox_path;
    use decapod::core::cloud_client;
    use decapod::core::repo_identity::RepositoryIdentity;
    use decapod::core::trust_egress::ConsentRevocationState;

    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    let init_out = Command::new("git")
        .current_dir(repo)
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(init_out.status.success(), "git init failed");
    let decapod_root = repo.join(".decapod");
    let obligations_path = ObservationObligationLedger::ledger_path(&decapod_root);
    let init_reg_path = init_registration_outbox_path(repo);

    let seed_queues = || {
        let mut ledger = ObservationObligationLedger::new("org/repo-1096");
        ledger.record_required_revision(
            "origin/main",
            REV1,
            TREE1,
            None,
            "first_parent",
            DEFAULT_OBSERVATION_BUNDLE_SCHEMA,
            "2026-12-27T00:00:00Z",
        );
        ledger.save_atomic(&decapod_root).unwrap();
        std::fs::create_dir_all(init_reg_path.parent().unwrap()).unwrap();
        std::fs::write(&init_reg_path, r#"{"pending":"registration"}"#).unwrap();
        assert!(obligations_path.exists());
        assert!(init_reg_path.exists());
    };

    // 1. cloud_client::logout() purges both pending disk queues.
    seed_queues();
    let identity = RepositoryIdentity {
        canonical_name: "org/repo-1096".to_string(),
        owner: "org".to_string(),
        repository: "repo-1096".to_string(),
        remote_url: "https://github.com/org/repo-1096.git".to_string(),
    };
    let logout_out = cloud_client::logout(repo, &identity).unwrap();
    assert_eq!(logout_out["status"], "logged_out");
    assert_eq!(
        logout_out["queues_purged"]["observation_obligations_purged"],
        true
    );
    assert_eq!(
        logout_out["queues_purged"]["observation_obligations_removed_count"],
        1
    );
    assert_eq!(
        logout_out["queues_purged"]["init_registration_purged"],
        true
    );
    assert!(
        !obligations_path.exists(),
        "logout must purge observation-obligations.json"
    );
    assert!(
        !init_reg_path.exists(),
        "logout must purge init-registration.json"
    );

    // 2. ConsentRevocationState::revoke_all_and_purge_disk_queues() revokes state and purges both queues.
    seed_queues();
    let mut consent = ConsentRevocationState {
        schema_version: "1.0.0".to_string(),
        cloud_enabled: true,
        session_auto_update_enabled: true,
        queued_outbound_events: 2,
    };
    let purge_report = consent.revoke_all_and_purge_disk_queues(repo).unwrap();
    assert!(!consent.allows_cloud_egress());
    assert!(!consent.allows_update_egress());
    assert_eq!(consent.queued_outbound_events, 0);
    assert!(purge_report.observation_obligations_purged);
    assert_eq!(purge_report.observation_obligations_removed_count, 1);
    assert!(purge_report.init_registration_purged);
    assert!(!obligations_path.exists());
    assert!(!init_reg_path.exists());
}
