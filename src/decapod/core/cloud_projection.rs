//! Governed Cloud structural projection publication client.
//!
//! Validates caller-supplied structural projection units against local Git
//! commit/tree identity, SHA-256 content digests, and strict per-unit/envelope
//! byte ceilings before transporting them over the repository's default
//! Cloud control channel (`propodus_structural_projection_publish_v1`).

use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::cloud_proof::ProofControlTransport;
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;
use std::process::Command;

/// Control-plane RPC operation name for publishing structural projection units.
pub const STRUCTURAL_PROJECTION_PUBLISH_OP: &str = "propodus_structural_projection_publish_v1";

/// Maximum serialized UTF-8 JSON size of a single unit's `payload` object (256 KiB).
pub const MAX_PROJECTION_PAYLOAD_BYTES: usize = 262_144;

/// Maximum serialized UTF-8 JSON size of a single control wire envelope (384 KiB).
pub const MAX_PROJECTION_WIRE_ENVELOPE_BYTES: usize = 393_216;

/// Maximum serialized UTF-8 JSON size of an optional `completeness` object (4 KiB).
pub const MAX_PROJECTION_COMPLETENESS_BYTES: usize = 4_096;

/// Maximum raw input document size accepted from `--file` or `--stdin` (32 MiB).
pub const MAX_PROJECTION_INPUT_BYTES: usize = 32 * 1024 * 1024;

/// Active Cloud repository binding resolved from the repository's governed Cloud config/session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudProjectionBinding {
    pub project_id: String,
    pub organization_id: Option<String>,
}

/// Caller-supplied structural projection unit parsed from JSON input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectionPublishUnitInput {
    #[serde(default)]
    pub organization_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    pub schema_version: String,
    pub unit_kind: String,
    pub commit_sha: String,
    pub tree_sha: String,
    #[serde(default)]
    pub predecessor_sha: Option<String>,
    pub unit_key: String,
    pub producer_version: String,
    pub layout_revision: String,
    #[serde(default)]
    pub content_digest: Option<String>,
    pub payload: JsonValue,
    #[serde(default)]
    pub completeness: Option<JsonValue>,
}

/// Per-unit receipt entry returned by [`publish_projection_units`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionUnitReceipt {
    pub schema_version: String,
    pub unit_kind: String,
    pub unit_key: String,
    pub commit_sha: String,
    pub tree_sha: String,
    pub content_digest: String,
    pub outcome: String,
    pub payload_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
}

/// Structured receipt returned by `decapod cloud projection publish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionPublishReceipt {
    pub status: String,
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    pub total_units: usize,
    pub published: usize,
    pub duplicate_idempotent: usize,
    pub units: Vec<ProjectionUnitReceipt>,
}

struct PreparedUnit {
    schema_version: String,
    unit_kind: String,
    unit_key: String,
    commit_sha: String,
    tree_sha: String,
    content_digest: String,
    payload_bytes: usize,
    envelope: JsonValue,
}

/// Parse raw JSON input into one or more structural projection units.
///
/// Accepts:
/// - a single unit JSON object `{ ... }`,
/// - a bundle JSON object `{ "units": [ ... ] }`, or
/// - a JSON array `[ ... ]`.
pub fn parse_projection_input(raw: &[u8]) -> Result<Vec<ProjectionPublishUnitInput>, DecapodError> {
    if raw.is_empty() {
        return Err(DecapodError::ValidationError(
            "CLOUD_PROJECTION_INVALID: input is empty; provide a unit object, array, or {\"units\": [...]} bundle"
                .into(),
        ));
    }
    if raw.len() > MAX_PROJECTION_INPUT_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_BOUND_EXCEEDED: input size {} exceeds maximum {} bytes",
            raw.len(),
            MAX_PROJECTION_INPUT_BYTES
        )));
    }
    let parsed: JsonValue = serde_json::from_slice(raw).map_err(|err| {
        DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: failed to parse JSON input: {err}"
        ))
    })?;

    let units: Vec<ProjectionPublishUnitInput> = match parsed {
        JsonValue::Array(_) => serde_json::from_value(parsed).map_err(|err| {
            DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_INVALID: invalid projection unit array: {err}"
            ))
        })?,
        JsonValue::Object(ref map) if map.contains_key("units") => {
            let units_val = map.get("units").cloned().unwrap_or(JsonValue::Null);
            if !units_val.is_array() {
                return Err(DecapodError::ValidationError(
                    "CLOUD_PROJECTION_INVALID: bundle field 'units' must be a JSON array".into(),
                ));
            }
            serde_json::from_value(units_val).map_err(|err| {
                DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_INVALID: invalid projection bundle 'units': {err}"
                ))
            })?
        }
        JsonValue::Object(_) => {
            let single: ProjectionPublishUnitInput =
                serde_json::from_value(parsed).map_err(|err| {
                    DecapodError::ValidationError(format!(
                        "CLOUD_PROJECTION_INVALID: invalid projection unit object: {err}"
                    ))
                })?;
            vec![single]
        }
        _ => {
            return Err(DecapodError::ValidationError(
                "CLOUD_PROJECTION_INVALID: input must be a JSON object, bundle {\"units\": [...]}, or JSON array"
                    .into(),
            ));
        }
    };

    if units.is_empty() {
        return Err(DecapodError::ValidationError(
            "CLOUD_PROJECTION_INVALID: projection input contains zero units".into(),
        ));
    }
    Ok(units)
}

/// Read bounded bytes from a reader up to `MAX_PROJECTION_INPUT_BYTES`.
pub fn read_bounded_input<R: Read>(reader: R) -> Result<Vec<u8>, DecapodError> {
    let mut buf = Vec::new();
    let limit = (MAX_PROJECTION_INPUT_BYTES as u64) + 1;
    reader
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(DecapodError::IoError)?;
    if buf.len() > MAX_PROJECTION_INPUT_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_BOUND_EXCEEDED: input exceeds maximum {} bytes",
            MAX_PROJECTION_INPUT_BYTES
        )));
    }
    Ok(buf)
}

/// Compute `sha256:<64-lowercase-hex>` over compact JSON serialization of `payload`.
pub fn compute_payload_digest(payload: &JsonValue) -> Result<(String, usize), DecapodError> {
    let bytes = serde_json::to_vec(payload).map_err(|err| {
        DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: failed to serialize payload JSON: {err}"
        ))
    })?;
    let sum = Sha256::digest(&bytes);
    let mut hex = String::with_capacity(7 + 64);
    hex.push_str("sha256:");
    for b in sum {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok((hex, bytes.len()))
}

fn is_valid_schema_version(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !(3..=128).contains(&bytes.len()) {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_hex40_lower(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_sha256_digest(value: &str) -> bool {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_valid_unit_key(value: &str) -> bool {
    let len = value.len();
    (1..=256).contains(&len) && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn is_valid_bounded_metadata(value: &str) -> bool {
    let len = value.len();
    (1..=128).contains(&len) && !value.chars().any(char::is_control)
}

fn verify_git_commit_and_tree(
    repo_root: &Path,
    commit_sha: &str,
    tree_sha: &str,
) -> Result<(), DecapodError> {
    let rev_out = Command::new("git")
        .args(["rev-parse", "--verify", &format!("{commit_sha}^{{commit}}")])
        .current_dir(repo_root)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    let resolved_commit = String::from_utf8_lossy(&rev_out.stdout)
        .trim()
        .to_ascii_lowercase();
    if !rev_out.status.success() || resolved_commit != commit_sha {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_GIT_INVALID: commit_sha '{commit_sha}' does not exist in local Git repository"
        )));
    }

    let tree_type_out = Command::new("git")
        .args(["cat-file", "-t", tree_sha])
        .current_dir(repo_root)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    let object_type = String::from_utf8_lossy(&tree_type_out.stdout)
        .trim()
        .to_string();
    if !tree_type_out.status.success() || object_type != "tree" {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_GIT_INVALID: tree_sha '{tree_sha}' is not a valid tree object in local Git repository"
        )));
    }

    let commit_tree_out = Command::new("git")
        .args(["rev-parse", "--verify", &format!("{commit_sha}^{{tree}}")])
        .current_dir(repo_root)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    let expected_tree = String::from_utf8_lossy(&commit_tree_out.stdout)
        .trim()
        .to_ascii_lowercase();
    if !commit_tree_out.status.success() || expected_tree != tree_sha {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_GIT_INVALID: tree_sha '{tree_sha}' does not match commit '{commit_sha}' tree '{expected_tree}'"
        )));
    }

    Ok(())
}

fn prepare_unit(
    repo_root: &Path,
    binding: &CloudProjectionBinding,
    unit: &ProjectionPublishUnitInput,
    index: usize,
) -> Result<PreparedUnit, DecapodError> {
    if binding.project_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "CLOUD_PROJECTION_BINDING_REQUIRED: active Cloud project_id binding is required".into(),
        ));
    }

    if let Some(ref input_proj) = unit.project_id {
        let trimmed = input_proj.trim();
        if !trimmed.is_empty() && trimmed != binding.project_id {
            return Err(DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_BINDING_MISMATCH: unit[{index}] project_id '{trimmed}' does not match active repository binding '{}'",
                binding.project_id
            )));
        }
    }
    if let (Some(bound_org), Some(input_org)) = (
        binding.organization_id.as_deref(),
        unit.organization_id.as_deref(),
    ) {
        let trimmed = input_org.trim();
        if !trimmed.is_empty() && trimmed != bound_org {
            return Err(DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_BINDING_MISMATCH: unit[{index}] organization_id '{trimmed}' does not match active repository binding '{bound_org}'"
            )));
        }
    }

    let schema_version = unit.schema_version.trim().to_string();
    if !is_valid_schema_version(&schema_version) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] schema_version '{schema_version}' must match ^[a-z0-9][a-z0-9._-]{{2,127}}$"
        )));
    }

    let unit_kind = unit.unit_kind.trim().to_string();
    if !matches!(unit_kind.as_str(), "overview" | "delta" | "component") {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] unit_kind '{unit_kind}' must be one of overview, delta, component"
        )));
    }

    let commit_sha = unit.commit_sha.trim().to_ascii_lowercase();
    if !is_hex40_lower(&commit_sha) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] commit_sha must be a 40-character hex SHA"
        )));
    }

    let tree_sha = unit.tree_sha.trim().to_ascii_lowercase();
    if !is_hex40_lower(&tree_sha) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] tree_sha must be a 40-character hex SHA"
        )));
    }

    let predecessor_sha = match unit.predecessor_sha.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => {
            let norm = raw.to_ascii_lowercase();
            if !is_hex40_lower(&norm) {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_INVALID: unit[{index}] predecessor_sha must be a 40-character hex SHA"
                )));
            }
            if norm == commit_sha {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_INVALID: unit[{index}] predecessor_sha must not equal commit_sha"
                )));
            }
            Some(norm)
        }
        _ => None,
    };

    let unit_key = unit.unit_key.trim().to_string();
    if !is_valid_unit_key(&unit_key) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] unit_key must be 1..=256 non-whitespace characters"
        )));
    }
    if unit_kind == "overview" && unit_key != "overview" {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] overview unit must use unit_key 'overview'"
        )));
    }

    let producer_version = unit.producer_version.trim().to_string();
    if !is_valid_bounded_metadata(&producer_version) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] producer_version must be 1..=128 printable characters"
        )));
    }

    let layout_revision = unit.layout_revision.trim().to_string();
    if !is_valid_bounded_metadata(&layout_revision) {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] layout_revision must be 1..=128 printable characters"
        )));
    }

    let Some(payload_obj) = unit.payload.as_object() else {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] payload must be a JSON object"
        )));
    };

    // Enforce embedded commit/tree SHA consistency when present inside payload.
    for key in ["commit_sha", "head_sha", "selected_rev"] {
        if let Some(embedded) = payload_obj.get(key).and_then(JsonValue::as_str) {
            let norm = embedded.trim().to_ascii_lowercase();
            if is_hex40_lower(&norm) && norm != commit_sha {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_INVALID: unit[{index}] payload.{key} '{norm}' does not match commit_sha '{commit_sha}'"
                )));
            }
        }
    }
    if let Some(embedded_tree) = payload_obj.get("tree_sha").and_then(JsonValue::as_str) {
        let norm = embedded_tree.trim().to_ascii_lowercase();
        if is_hex40_lower(&norm) && norm != tree_sha {
            return Err(DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_INVALID: unit[{index}] payload.tree_sha '{norm}' does not match tree_sha '{tree_sha}'"
            )));
        }
    }

    let (computed_digest, payload_bytes) = compute_payload_digest(&unit.payload)?;
    if payload_bytes > MAX_PROJECTION_PAYLOAD_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_PAYLOAD_TOO_LARGE: unit[{index}] payload is {payload_bytes} bytes, exceeding per-unit ceiling of {MAX_PROJECTION_PAYLOAD_BYTES} bytes"
        )));
    }
    if payload_bytes < 2 {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_INVALID: unit[{index}] payload serialization is unexpectedly empty"
        )));
    }

    let content_digest = match unit.content_digest.as_deref().map(str::trim) {
        Some(provided) if !provided.is_empty() => {
            let norm = provided.to_ascii_lowercase();
            if !is_sha256_digest(&norm) {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_DIGEST_INVALID: unit[{index}] content_digest must match sha256:<64-hex>"
                )));
            }
            if norm != computed_digest {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_DIGEST_MISMATCH: unit[{index}] content_digest '{norm}' does not match computed payload digest '{computed_digest}'"
                )));
            }
            norm
        }
        _ => computed_digest,
    };

    if let Some(ref completeness) = unit.completeness
        && !completeness.is_null()
    {
        if !completeness.is_object() {
            return Err(DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_INVALID: unit[{index}] completeness must be a JSON object"
            )));
        }
        let comp_bytes = serde_json::to_vec(completeness)
            .map_err(|err| {
                DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_INVALID: failed to serialize completeness JSON: {err}"
                ))
            })?
            .len();
        if comp_bytes > MAX_PROJECTION_COMPLETENESS_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_PAYLOAD_TOO_LARGE: unit[{index}] completeness is {comp_bytes} bytes, exceeding ceiling of {MAX_PROJECTION_COMPLETENESS_BYTES} bytes"
            )));
        }
    }

    // Verify commit_sha and tree_sha exist and match in local Git before sending anything.
    verify_git_commit_and_tree(repo_root, &commit_sha, &tree_sha)?;

    let mut envelope = JsonMap::new();
    envelope.insert("version".into(), json!(1));
    envelope.insert("project_id".into(), json!(binding.project_id));
    if let Some(org_id) = binding
        .organization_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            unit.organization_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
    {
        envelope.insert("organization_id".into(), json!(org_id));
    }
    envelope.insert("schema_version".into(), json!(schema_version));
    envelope.insert("unit_kind".into(), json!(unit_kind));
    envelope.insert("commit_sha".into(), json!(commit_sha));
    envelope.insert("tree_sha".into(), json!(tree_sha));
    if let Some(pred) = predecessor_sha {
        envelope.insert("predecessor_sha".into(), json!(pred));
    }
    envelope.insert("unit_key".into(), json!(unit_key));
    envelope.insert("producer_version".into(), json!(producer_version));
    envelope.insert("layout_revision".into(), json!(layout_revision));
    envelope.insert("content_digest".into(), json!(content_digest));
    envelope.insert("payload".into(), unit.payload.clone());
    if let Some(ref completeness) = unit.completeness
        && !completeness.is_null()
    {
        envelope.insert("completeness".into(), completeness.clone());
    }

    let envelope_value = JsonValue::Object(envelope);
    let envelope_bytes = serde_json::to_vec(&envelope_value)
        .map_err(|err| {
            DecapodError::ValidationError(format!(
                "CLOUD_PROJECTION_INVALID: failed to serialize wire envelope: {err}"
            ))
        })?
        .len();
    if envelope_bytes > MAX_PROJECTION_WIRE_ENVELOPE_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "CLOUD_PROJECTION_ENVELOPE_TOO_LARGE: unit[{index}] wire envelope is {envelope_bytes} bytes, exceeding ceiling of {MAX_PROJECTION_WIRE_ENVELOPE_BYTES} bytes"
        )));
    }

    Ok(PreparedUnit {
        schema_version,
        unit_kind,
        unit_key,
        commit_sha,
        tree_sha,
        content_digest,
        payload_bytes,
        envelope: envelope_value,
    })
}

/// Validate all projection units locally (all-or-nothing preflight) and publish each
/// unit through the supplied `ProofControlTransport` under the 384 KiB wire budget.
pub fn publish_projection_units<T: ProofControlTransport>(
    repo_root: &Path,
    binding: &CloudProjectionBinding,
    transport: &T,
    units: &[ProjectionPublishUnitInput],
) -> Result<ProjectionPublishReceipt, DecapodError> {
    if units.is_empty() {
        return Err(DecapodError::ValidationError(
            "CLOUD_PROJECTION_INVALID: no structural projection units to publish".into(),
        ));
    }

    // Fail closed across the whole batch before sending any unit over the network.
    let mut prepared = Vec::with_capacity(units.len());
    for (idx, unit) in units.iter().enumerate() {
        prepared.push(prepare_unit(repo_root, binding, unit, idx)?);
    }

    let mut published = 0usize;
    let mut duplicate_idempotent = 0usize;
    let mut resolved_org_id = binding.organization_id.clone();
    let mut receipts = Vec::with_capacity(prepared.len());

    for item in prepared {
        let response = transport
            .write_control_with_max_wire_bytes(
                STRUCTURAL_PROJECTION_PUBLISH_OP,
                &item.envelope,
                MAX_PROJECTION_WIRE_ENVELOPE_BYTES,
            )
            .map_err(|err| err.to_decapod_error(None))?;

        let outcome = response
            .get("outcome")
            .and_then(JsonValue::as_str)
            .unwrap_or("published")
            .to_string();
        match outcome.as_str() {
            "duplicate_idempotent" => duplicate_idempotent += 1,
            "published" => published += 1,
            other => {
                return Err(DecapodError::ValidationError(format!(
                    "CLOUD_PROJECTION_RECEIPT_INVALID: unexpected publish outcome '{other}' for unit '{}'",
                    item.unit_key
                )));
            }
        }

        if resolved_org_id.is_none()
            && let Some(org) = response
                .get("organization_id")
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            resolved_org_id = Some(org.to_string());
        }

        let payload_bytes = response
            .get("payload_bytes")
            .and_then(JsonValue::as_u64)
            .map(|n| n as usize)
            .unwrap_or(item.payload_bytes);
        let published_at = response
            .get("published_at")
            .and_then(JsonValue::as_str)
            .map(ToOwned::to_owned);

        receipts.push(ProjectionUnitReceipt {
            schema_version: item.schema_version,
            unit_kind: item.unit_kind,
            unit_key: item.unit_key,
            commit_sha: item.commit_sha,
            tree_sha: item.tree_sha,
            content_digest: item.content_digest,
            outcome,
            payload_bytes,
            published_at,
        });
    }

    Ok(ProjectionPublishReceipt {
        status: "ok".to_string(),
        project_id: binding.project_id.clone(),
        organization_id: resolved_org_id,
        total_units: receipts.len(),
        published,
        duplicate_idempotent,
        units: receipts,
    })
}
