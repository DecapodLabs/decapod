use decapod::core::cloud_projection::{
    CloudProjectionBinding, MAX_PROJECTION_PAYLOAD_BYTES, MAX_PROJECTION_WIRE_ENVELOPE_BYTES,
    STRUCTURAL_PROJECTION_PUBLISH_OP, compute_payload_digest, parse_projection_input,
    publish_projection_units,
};
use decapod::core::cloud_proof::{CloudControlError, ProofControlTransport};
use serde_json::{Value as JsonValue, json};
use std::cell::RefCell;
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

#[derive(Default)]
struct MockProjectionTransport {
    calls: RefCell<Vec<(String, JsonValue, usize)>>,
    responses: RefCell<Vec<Result<JsonValue, CloudControlError>>>,
}

impl MockProjectionTransport {
    fn push_response(&self, res: Result<JsonValue, CloudControlError>) {
        self.responses.borrow_mut().push(res);
    }
}

impl ProofControlTransport for MockProjectionTransport {
    fn write_control(
        &self,
        op_name: &str,
        payload: &JsonValue,
    ) -> Result<JsonValue, CloudControlError> {
        self.write_control_with_max_wire_bytes(op_name, payload, 0)
    }

    fn read_control(
        &self,
        _op_name: &str,
        _payload: &JsonValue,
    ) -> Result<JsonValue, CloudControlError> {
        unreachable!("projection publish uses write control only")
    }

    fn write_control_with_max_wire_bytes(
        &self,
        op_name: &str,
        payload: &JsonValue,
        max_wire_bytes: usize,
    ) -> Result<JsonValue, CloudControlError> {
        self.calls
            .borrow_mut()
            .push((op_name.to_string(), payload.clone(), max_wire_bytes));
        self.responses.borrow_mut().remove(0)
    }
}

fn init_test_git_repo(dir: &Path) -> (String, String, String, String) {
    let git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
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

    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Test Author"]);
    git(&["config", "user.email", "test@example.com"]);

    std::fs::write(dir.join("README.md"), "initial\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "initial commit"]);
    let commit1 = git(&["rev-parse", "HEAD"]);
    let tree1 = git(&["rev-parse", "HEAD^{tree}"]);

    std::fs::write(dir.join("README.md"), "second\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "second commit"]);
    let commit2 = git(&["rev-parse", "HEAD"]);
    let tree2 = git(&["rev-parse", "HEAD^{tree}"]);

    (commit1, tree1, commit2, tree2)
}

#[test]
fn single_unit_publish_populates_binding_computes_digest_and_sets_wire_budget() {
    let tmp = tempdir().unwrap();
    let (_c1, _t1, commit_sha, tree_sha) = init_test_git_repo(tmp.path());

    let raw = serde_json::to_vec(&json!({
        "schema_version": "example.structural_projection.v1",
        "unit_kind": "overview",
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "payload": {
            "schema_version": "example.overview.v1",
            "commit_sha": commit_sha,
            "tree_sha": tree_sha,
            "components": ["core", "cli"]
        },
        "completeness": { "truncated": false }
    }))
    .unwrap();
    let units = parse_projection_input(&raw).expect("parse single unit");
    assert_eq!(units.len(), 1);

    let (expected_digest, expected_bytes) = compute_payload_digest(&units[0].payload).unwrap();
    let binding = CloudProjectionBinding {
        project_id: "example-org/sample-repo".into(),
        organization_id: Some("org_example_01".into()),
    };
    let transport = MockProjectionTransport::default();
    transport.push_response(Ok(json!({
        "version": 1,
        "status": "ok",
        "outcome": "published",
        "organization_id": "org_example_01",
        "project_id": "example-org/sample-repo",
        "payload_bytes": expected_bytes,
        "published_at": "2026-12-04T20:00:00Z"
    })));

    let receipt = publish_projection_units(tmp.path(), &binding, &transport, &units)
        .expect("single unit publish succeeds");
    assert_eq!(receipt.status, "ok");
    assert_eq!(receipt.project_id, "example-org/sample-repo");
    assert_eq!(receipt.organization_id.as_deref(), Some("org_example_01"));
    assert_eq!(receipt.total_units, 1);
    assert_eq!(receipt.published, 1);
    assert_eq!(receipt.duplicate_idempotent, 0);
    assert_eq!(receipt.units.len(), 1);
    assert_eq!(receipt.units[0].outcome, "published");
    assert_eq!(receipt.units[0].content_digest, expected_digest);
    assert_eq!(receipt.units[0].payload_bytes, expected_bytes);

    let calls = transport.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, STRUCTURAL_PROJECTION_PUBLISH_OP);
    assert_eq!(calls[0].2, MAX_PROJECTION_WIRE_ENVELOPE_BYTES);
    assert_eq!(calls[0].1["version"], 1);
    assert_eq!(calls[0].1["project_id"], "example-org/sample-repo");
    assert_eq!(calls[0].1["organization_id"], "org_example_01");
    assert_eq!(calls[0].1["content_digest"], expected_digest);
}

#[test]
fn multi_unit_bundle_and_idempotent_replay_receipt_counts() {
    let tmp = tempdir().unwrap();
    let (commit1, _t1, commit2, tree2) = init_test_git_repo(tmp.path());

    let overview_payload = json!({
        "schema_version": "example.overview.v1",
        "components": ["core"]
    });
    let (overview_digest, overview_bytes) = compute_payload_digest(&overview_payload).unwrap();

    let delta_payload = json!({
        "schema_version": "example.delta.v1",
        "changed_nodes": 3
    });
    let (_delta_digest, delta_bytes) = compute_payload_digest(&delta_payload).unwrap();

    let component_payload = json!({
        "schema_version": "example.component.v1",
        "component_id": "core"
    });
    let (_comp_digest, comp_bytes) = compute_payload_digest(&component_payload).unwrap();

    let bundle_raw = serde_json::to_vec(&json!({
        "units": [
            {
                "schema_version": "example.structural_projection.v1",
                "unit_kind": "overview",
                "commit_sha": commit2,
                "tree_sha": tree2,
                "predecessor_sha": commit1,
                "unit_key": "overview",
                "producer_version": "example-producer/1.0.0",
                "layout_revision": "layout-v1",
                "content_digest": overview_digest,
                "payload": overview_payload
            },
            {
                "schema_version": "example.structural_projection.v1",
                "unit_kind": "delta",
                "commit_sha": commit2,
                "tree_sha": tree2,
                "predecessor_sha": commit1,
                "unit_key": "delta:head",
                "producer_version": "example-producer/1.0.0",
                "layout_revision": "layout-v1",
                "payload": delta_payload
            },
            {
                "schema_version": "example.structural_projection.v1",
                "unit_kind": "component",
                "commit_sha": commit2,
                "tree_sha": tree2,
                "unit_key": "component:core",
                "producer_version": "example-producer/1.0.0",
                "layout_revision": "layout-v1",
                "payload": component_payload
            }
        ]
    }))
    .unwrap();

    let units = parse_projection_input(&bundle_raw).expect("parse bundle");
    assert_eq!(units.len(), 3);

    // Also confirm raw JSON array format parses identically.
    let array_raw = serde_json::to_vec(&units).unwrap();
    let parsed_array = parse_projection_input(&array_raw).expect("parse array");
    assert_eq!(parsed_array.len(), 3);

    let binding = CloudProjectionBinding {
        project_id: "example-org/sample-repo".into(),
        organization_id: None,
    };
    let transport = MockProjectionTransport::default();
    transport.push_response(Ok(json!({
        "version": 1,
        "status": "ok",
        "outcome": "duplicate_idempotent",
        "organization_id": "org_resolved_from_server",
        "payload_bytes": overview_bytes
    })));
    transport.push_response(Ok(json!({
        "version": 1,
        "status": "ok",
        "outcome": "published",
        "organization_id": "org_resolved_from_server",
        "payload_bytes": delta_bytes
    })));
    transport.push_response(Ok(json!({
        "version": 1,
        "status": "ok",
        "outcome": "published",
        "organization_id": "org_resolved_from_server",
        "payload_bytes": comp_bytes
    })));

    let receipt = publish_projection_units(tmp.path(), &binding, &transport, &units)
        .expect("bundle publish succeeds");
    assert_eq!(receipt.total_units, 3);
    assert_eq!(receipt.published, 2);
    assert_eq!(receipt.duplicate_idempotent, 1);
    assert_eq!(
        receipt.organization_id.as_deref(),
        Some("org_resolved_from_server")
    );
    assert_eq!(receipt.units[0].outcome, "duplicate_idempotent");
    assert_eq!(receipt.units[1].outcome, "published");
    assert_eq!(receipt.units[2].outcome, "published");
    assert_eq!(transport.calls.borrow().len(), 3);
}

#[test]
fn oversized_payload_is_rejected_before_transport() {
    let tmp = tempdir().unwrap();
    let (_c1, _t1, commit_sha, tree_sha) = init_test_git_repo(tmp.path());

    let oversized = "x".repeat(MAX_PROJECTION_PAYLOAD_BYTES + 64);
    let raw = serde_json::to_vec(&json!({
        "schema_version": "example.structural_projection.v1",
        "unit_kind": "overview",
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "payload": { "blob": oversized }
    }))
    .unwrap();
    let units = parse_projection_input(&raw).unwrap();

    let binding = CloudProjectionBinding {
        project_id: "example-org/sample-repo".into(),
        organization_id: None,
    };
    let transport = MockProjectionTransport::default();

    let err = publish_projection_units(tmp.path(), &binding, &transport, &units)
        .expect_err("oversized payload must be rejected before transport");
    assert!(
        err.to_string()
            .contains("CLOUD_PROJECTION_PAYLOAD_TOO_LARGE"),
        "unexpected error: {err}"
    );
    assert!(
        transport.calls.borrow().is_empty(),
        "oversized preflight failure must never invoke network transport"
    );
}

#[test]
fn fabricated_commit_mismatched_tree_and_bad_digest_fail_closed_before_transport() {
    let tmp = tempdir().unwrap();
    let (_c1, tree1, commit2, tree2) = init_test_git_repo(tmp.path());

    let binding = CloudProjectionBinding {
        project_id: "example-org/sample-repo".into(),
        organization_id: None,
    };
    let transport = MockProjectionTransport::default();

    // 1. Fabricated commit SHA not in local Git.
    let fabricated_commit = "a".repeat(40);
    let raw_bad_commit = serde_json::to_vec(&json!({
        "schema_version": "example.structural_projection.v1",
        "unit_kind": "overview",
        "commit_sha": fabricated_commit,
        "tree_sha": tree2,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "payload": { "ok": true }
    }))
    .unwrap();
    let err = publish_projection_units(
        tmp.path(),
        &binding,
        &transport,
        &parse_projection_input(&raw_bad_commit).unwrap(),
    )
    .expect_err("fabricated commit must fail closed");
    assert!(
        err.to_string().contains("CLOUD_PROJECTION_GIT_INVALID"),
        "unexpected error: {err}"
    );

    // 2. Valid commit2 paired with wrong tree1 (from commit1).
    let raw_wrong_tree = serde_json::to_vec(&json!({
        "schema_version": "example.structural_projection.v1",
        "unit_kind": "overview",
        "commit_sha": commit2,
        "tree_sha": tree1,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "payload": { "ok": true }
    }))
    .unwrap();
    let err = publish_projection_units(
        tmp.path(),
        &binding,
        &transport,
        &parse_projection_input(&raw_wrong_tree).unwrap(),
    )
    .expect_err("mismatched tree_sha must fail closed");
    assert!(
        err.to_string().contains("CLOUD_PROJECTION_GIT_INVALID"),
        "unexpected error: {err}"
    );

    // 3. Mismatched content_digest fails closed.
    let wrong_digest = format!("sha256:{}", "0".repeat(64));
    let raw_bad_digest = serde_json::to_vec(&json!({
        "schema_version": "example.structural_projection.v1",
        "unit_kind": "overview",
        "commit_sha": commit2,
        "tree_sha": tree2,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "content_digest": wrong_digest,
        "payload": { "ok": true }
    }))
    .unwrap();
    let err = publish_projection_units(
        tmp.path(),
        &binding,
        &transport,
        &parse_projection_input(&raw_bad_digest).unwrap(),
    )
    .expect_err("mismatched content_digest must fail closed");
    assert!(
        err.to_string().contains("CLOUD_PROJECTION_DIGEST_MISMATCH"),
        "unexpected error: {err}"
    );

    // 4. Invalid schema_version fails closed.
    let raw_bad_schema = serde_json::to_vec(&json!({
        "schema_version": "INVALID SPACE!",
        "unit_kind": "overview",
        "commit_sha": commit2,
        "tree_sha": tree2,
        "unit_key": "overview",
        "producer_version": "example-producer/1.0.0",
        "layout_revision": "layout-v1",
        "payload": { "ok": true }
    }))
    .unwrap();
    let err = publish_projection_units(
        tmp.path(),
        &binding,
        &transport,
        &parse_projection_input(&raw_bad_schema).unwrap(),
    )
    .expect_err("invalid schema_version must fail closed");
    assert!(
        err.to_string().contains("CLOUD_PROJECTION_INVALID"),
        "unexpected error: {err}"
    );

    assert!(
        transport.calls.borrow().is_empty(),
        "none of the failed preflight checks may invoke network transport"
    );
}
