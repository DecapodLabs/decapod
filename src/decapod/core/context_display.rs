//! Reversible, opt-in display projections for `context.resolve` replies (#2822).
//!
//! Default CLI/JSON/RPC/MCP replies remain unchanged. Callers may explicitly
//! opt into:
//! - `compact_json`: strips RFC 8259 insignificant whitespace outside strings
//!   while preserving exact field order, number spellings, and every byte
//!   inside strings.
//! - `one_copy_display`: wraps eligible successful `standard`/`full`
//!   `context.resolve` replies in a strictly non-authoritative `display_only`
//!   envelope that deduplicates only genuinely identical, non-null, allowlisted
//!   fields (`>= 160` bytes) within the same reply while leaving mandates,
//!   blockers, interlocks, security orientation, receipts, governed plans,
//!   knowledge, and `allowed_next_ops` directly readable.
//!
//! Display projections NEVER confer authority, satisfy a check, or replace the
//! original reply/receipt bytes in write, replay, or proof operations. Any
//! unsupported schema, error, minimal tier, ambiguous/malformed input, failed
//! round-trip, or payload expansion automatically falls back safely.

use crate::core::rpc::AllowedOp;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;

/// Minimum compact serialized byte length required before an allowlisted
/// duplicate value may be shared within a single reply.
pub const CONTEXT_DISPLAY_MIN_SHARED_BYTES: usize = 160;

/// Bounded maximum input/output JSON byte size accepted by display helpers.
pub const CONTEXT_DISPLAY_MAX_INPUT_BYTES: usize = 512 * 1024;

/// Bounded maximum JSON nesting depth accepted by strict parsing.
pub const CONTEXT_DISPLAY_MAX_JSON_DEPTH: usize = 64;

const DEPTH_EXCEEDED_MARKER: &str = "__DECAPOD_STRICT_JSON_DEPTH_EXCEEDED__";
const DUPLICATE_KEY_MARKER: &str = "__DECAPOD_STRICT_JSON_DUPLICATE_KEY__:";

/// Fixed, code-owned allowlist of `(destination_pointer, source_pointer)` pairs
/// where `context.resolve` populates identical cloned fields across `result`
/// and `context_capsule` (or `result/scoped_fragments`).
///
/// There is no general-purpose reference interpreter and user/caller text is
/// never scanned for `$ref` or directives. Every destination is disjoint from
/// every source, and required stops/actions/receipts/mandates are never
/// included in this allowlist.
pub const CONTEXT_RESOLVE_SAME_REPLY_COPIES: &[(&str, &str)] = &[
    ("/context_capsule/fragments", "/result/fragments"),
    ("/result/scoped_fragments", "/result/fragments"),
    (
        "/context_capsule/authority_chain",
        "/result/authority_chain",
    ),
    (
        "/context_capsule/resolved_authority",
        "/result/resolved_authority",
    ),
    (
        "/context_capsule/spec",
        "/result/local_project_specs/intent",
    ),
    (
        "/context_capsule/architecture",
        "/result/local_project_specs/architecture",
    ),
    (
        "/context_capsule/standards/local_project_specs/interfaces",
        "/result/local_project_specs/interfaces",
    ),
    (
        "/context_capsule/standards/local_project_specs/validation",
        "/result/local_project_specs/validation",
    ),
    (
        "/context_capsule/standards/local_project_specs/update_guidance",
        "/result/local_project_specs/update_guidance",
    ),
    (
        "/context_capsule/standards/local_project_specs/canonical_paths",
        "/result/local_project_specs/canonical_paths",
    ),
    (
        "/context_capsule/standards/local_project_specs/constitution_refs",
        "/result/local_project_specs/constitution_refs",
    ),
];

/// Explicit opt-in wire display mode for `context.resolve` (#2822).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextDisplayMode {
    /// Unchanged default pretty JSON reply.
    #[default]
    Default,
    /// Removes RFC 8259 insignificant JSON whitespace outside strings while
    /// preserving field order, exact number spellings, and all string bytes.
    CompactJson,
    /// Reversible same-reply allowlisted deduplication wrapped with
    /// `display_only: true`, falling back safely whenever ineligible or larger.
    OneCopyDisplay,
}

/// Fail-closed error taxonomy for display projection, expansion, and receipt
/// verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextDisplayError {
    InputTooLarge { bytes: usize, max_bytes: usize },
    JsonDepthExceeded { max_depth: usize },
    DuplicateObjectKey { key: String },
    TrailingTokens,
    InvalidJson(String),
    UnsupportedSchema(String),
    InvalidDisplayEnvelope(String),
    DisallowedCopyReference { destination: String, source: String },
    DuplicateCopyDestination { destination: String },
    MissingOrNullCopySource { source: String },
    InvalidCopyParent { destination: String },
    DestinationAlreadyPresent { destination: String },
    RoundTripMismatch,
    DisplayOnlyNotAuthoritative,
    ReceiptMissingField { field: String },
    ReceiptOutputsHashMismatch { expected: String, actual: String },
    ReceiptInputsHashMismatch { expected: String, actual: String },
}

impl fmt::Display for ContextDisplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { bytes, max_bytes } => {
                write!(
                    f,
                    "JSON input ({bytes} bytes) exceeds {max_bytes}-byte limit"
                )
            }
            Self::JsonDepthExceeded { max_depth } => {
                write!(f, "JSON nesting depth exceeds {max_depth}")
            }
            Self::DuplicateObjectKey { key } => {
                write!(f, "ambiguous duplicate JSON object key: {key}")
            }
            Self::TrailingTokens => write!(f, "trailing tokens after JSON value"),
            Self::InvalidJson(msg) => write!(f, "invalid JSON: {msg}"),
            Self::UnsupportedSchema(msg) => write!(f, "unsupported schema: {msg}"),
            Self::InvalidDisplayEnvelope(msg) => write!(f, "invalid display envelope: {msg}"),
            Self::DisallowedCopyReference {
                destination,
                source,
            } => write!(
                f,
                "disallowed same-reply copy reference: [{destination}, {source}]"
            ),
            Self::DuplicateCopyDestination { destination } => {
                write!(f, "duplicate same-reply copy destination: {destination}")
            }
            Self::MissingOrNullCopySource { source } => {
                write!(f, "missing or null same-reply copy source: {source}")
            }
            Self::InvalidCopyParent { destination } => {
                write!(
                    f,
                    "invalid parent object for copy destination: {destination}"
                )
            }
            Self::DestinationAlreadyPresent { destination } => {
                write!(
                    f,
                    "copy destination already present in display reply: {destination}"
                )
            }
            Self::RoundTripMismatch => write!(f, "display round-trip verification mismatch"),
            Self::DisplayOnlyNotAuthoritative => write!(
                f,
                "display_only projections are non-authoritative and cannot verify receipts, authorize actions, or replace originals"
            ),
            Self::ReceiptMissingField { field } => {
                write!(f, "missing required receipt field: {field}")
            }
            Self::ReceiptOutputsHashMismatch { expected, actual } => {
                write!(
                    f,
                    "receipt outputs_hash mismatch: expected {expected}, actual {actual}"
                )
            }
            Self::ReceiptInputsHashMismatch { expected, actual } => {
                write!(
                    f,
                    "receipt inputs_hash mismatch: expected {expected}, actual {actual}"
                )
            }
        }
    }
}

impl std::error::Error for ContextDisplayError {}

/// Reason a requested display projection fell back to a safe baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextDisplayFallbackReason {
    UnsupportedOrIneligibleReply,
    InvalidOrAmbiguousInput,
    NoEligibleDuplicates,
    WouldExpandPayload,
    RoundTripVerificationFailed,
    OutputBudgetExceeded,
}

/// Disposition returned by [`render_context_resolve_display_json`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextDisplayOutcome {
    Default,
    CompactJson,
    OneCopyDisplay {
        alias_count: usize,
    },
    FallbackCompact {
        reason: ContextDisplayFallbackReason,
    },
    FallbackOriginal {
        reason: ContextDisplayFallbackReason,
    },
}

/// Rendered payload together with its deterministic disposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedContextDisplay {
    pub payload: String,
    pub outcome: ContextDisplayOutcome,
}

/// Independent verification outcome for an original (non-display) `context.resolve`
/// reply receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextResolveReceiptVerification {
    pub op: String,
    pub outputs_hash: String,
    pub inputs_hash: String,
    pub outputs_hash_verified: bool,
    pub inputs_hash_verified: Option<bool>,
}

/// Cold independent reader result for either an ordinary `context.resolve` reply
/// or a reversible `one_copy_display` projection.
#[derive(Debug, Clone)]
pub struct DecodedContextResolveReply {
    pub value: Value,
    pub was_display_projection: bool,
    pub alias_count: usize,
    pub receipt_verification: ContextResolveReceiptVerification,
    pub allowed_next_ops: Vec<AllowedOp>,
}

struct StrictJsonSeed {
    depth: usize,
    max_depth: usize,
}

impl<'de> DeserializeSeed<'de> for StrictJsonSeed {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        struct StrictVisitor {
            depth: usize,
            max_depth: usize,
        }

        impl<'de> Visitor<'de> for StrictVisitor {
            type Value = Value;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("bounded JSON with unique object keys")
            }

            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(Value::Bool(v))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Value::from(v))
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(Value::from(v))
            }

            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Value::String(v.to_owned()))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(Value::String(v))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(Value::Null)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                if self.depth >= self.max_depth {
                    return Err(serde::de::Error::custom(DEPTH_EXCEEDED_MARKER));
                }
                let mut items = Vec::new();
                while let Some(elem) = seq.next_element_seed(StrictJsonSeed {
                    depth: self.depth + 1,
                    max_depth: self.max_depth,
                })? {
                    items.push(elem);
                }
                Ok(Value::Array(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                if self.depth >= self.max_depth {
                    return Err(serde::de::Error::custom(DEPTH_EXCEEDED_MARKER));
                }
                let mut obj = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    let val = map.next_value_seed(StrictJsonSeed {
                        depth: self.depth + 1,
                        max_depth: self.max_depth,
                    })?;
                    if obj.insert(key.clone(), val).is_some() {
                        return Err(serde::de::Error::custom(format!(
                            "{DUPLICATE_KEY_MARKER}{key}"
                        )));
                    }
                }
                Ok(Value::Object(obj))
            }
        }

        deserializer.deserialize_any(StrictVisitor {
            depth: self.depth,
            max_depth: self.max_depth,
        })
    }
}

/// Strictly parse JSON enforcing byte ceiling, nesting depth ceiling, no
/// duplicate object keys at any nesting depth, and no trailing tokens.
pub fn parse_json_value_strict(raw: &str) -> Result<Value, ContextDisplayError> {
    if raw.len() > CONTEXT_DISPLAY_MAX_INPUT_BYTES {
        return Err(ContextDisplayError::InputTooLarge {
            bytes: raw.len(),
            max_bytes: CONTEXT_DISPLAY_MAX_INPUT_BYTES,
        });
    }
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let value = StrictJsonSeed {
        depth: 0,
        max_depth: CONTEXT_DISPLAY_MAX_JSON_DEPTH,
    }
    .deserialize(&mut deserializer)
    .map_err(map_strict_json_error)?;
    deserializer
        .end()
        .map_err(|_| ContextDisplayError::TrailingTokens)?;
    Ok(value)
}

fn map_strict_json_error(err: serde_json::Error) -> ContextDisplayError {
    let msg = err.to_string();
    if msg.contains(DEPTH_EXCEEDED_MARKER) {
        return ContextDisplayError::JsonDepthExceeded {
            max_depth: CONTEXT_DISPLAY_MAX_JSON_DEPTH,
        };
    }
    if let Some((_, rest)) = msg.split_once(DUPLICATE_KEY_MARKER) {
        let key = rest.split(" at line ").next().unwrap_or(rest).to_string();
        return ContextDisplayError::DuplicateObjectKey { key };
    }
    ContextDisplayError::InvalidJson(msg)
}

/// Remove RFC 8259 insignificant whitespace outside JSON strings while
/// preserving exact object field order, number spellings, and every byte
/// inside strings. Rejects invalid or ambiguous (duplicate-key) JSON.
pub fn compact_json_preserving_strings(raw: &str) -> Result<String, ContextDisplayError> {
    let expected = parse_json_value_strict(raw)?;
    let mut out = String::with_capacity(raw.len());
    let (mut quoted, mut escape) = (false, false);
    for c in raw.chars() {
        if quoted {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
        } else if matches!(c, ' ' | '\t' | '\r' | '\n') {
            continue;
        }
        out.push(c);
    }
    let reparsed = parse_json_value_strict(&out)?;
    if reparsed != expected {
        return Err(ContextDisplayError::RoundTripMismatch);
    }
    Ok(out)
}

/// Returns `true` when `value` carries a top-level `display_only` marker.
pub fn is_display_only_projection(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.contains_key("display_only"))
}

/// Fail-closed authority guard proving `display_only` projections can never
/// authorize, satisfy a check, verify as an original receipt, or substitute
/// for an original reply in write, replay, or proof operations.
pub fn reject_display_only_for_authority(value: &Value) -> Result<(), ContextDisplayError> {
    if is_display_only_projection(value) {
        return Err(ContextDisplayError::DisplayOnlyNotAuthoritative);
    }
    Ok(())
}

fn is_successful_context_resolve_envelope(reply: &Value) -> bool {
    let Some(obj) = reply.as_object() else {
        return false;
    };
    if obj.contains_key("display_only") || obj.contains_key("error") {
        return false;
    }
    if obj.get("success") != Some(&Value::Bool(true)) {
        return false;
    }
    if !matches!(
        reply.pointer("/receipt/op").and_then(Value::as_str),
        Some("context.resolve" | "context.scope")
    ) {
        return false;
    }
    obj.get("result").is_some_and(Value::is_object)
        && obj.get("receipt").is_some_and(Value::is_object)
        && obj.get("allowed_next_ops").is_some_and(Value::is_array)
}

/// Check whether `reply` is eligible for `one_copy_display` projection.
///
/// Only successful, error-free `context.resolve` / `context.scope` replies at
/// `tier: "standard"` or `tier: "full"` are eligible. `tier: "minimal"`,
/// errors, unsupported schemas, and already-projected envelopes are ineligible.
pub fn eligible_context_resolve_reply(reply: &Value) -> bool {
    is_successful_context_resolve_envelope(reply)
        && matches!(
            reply.pointer("/result/tier").and_then(Value::as_str),
            Some("standard" | "full")
        )
}

/// Project an eligible `context.resolve` reply into a strictly allowlisted
/// `display_only: true` same-reply deduplicated envelope.
///
/// Returns `None` if `original` is ineligible, has no identical non-null
/// allowlisted duplicates `>= 160` bytes, or fails immediate self-round-trip
/// verification.
pub fn project_context_resolve_display(original: &Value) -> Option<Value> {
    if !eligible_context_resolve_reply(original) {
        return None;
    }
    let mut view = original.clone();
    let mut copies = Vec::new();
    for &(dst, src) in CONTEXT_RESOLVE_SAME_REPLY_COPIES {
        let (Some(src_val), Some(dst_val)) = (original.pointer(src), original.pointer(dst)) else {
            continue;
        };
        if src_val.is_null() || dst_val.is_null() || dst_val != src_val {
            continue;
        }
        let Ok(src_bytes) = serde_json::to_vec(src_val) else {
            continue;
        };
        let Ok(dst_bytes) = serde_json::to_vec(dst_val) else {
            continue;
        };
        if src_bytes != dst_bytes || src_bytes.len() < CONTEXT_DISPLAY_MIN_SHARED_BYTES {
            continue;
        }
        let (parent, key) = dst.rsplit_once('/')?;
        view.pointer_mut(parent)?.as_object_mut()?.remove(key)?;
        copies.push(json!([dst, src]));
    }
    if copies.is_empty() {
        return None;
    }
    let envelope = json!({
        "display_only": true,
        "same_reply_copies_destination_source": copies,
        "reply": view,
    });
    if expand_context_resolve_display(&envelope).as_ref() != Ok(original) {
        return None;
    }
    Some(envelope)
}

/// Strictly expand a `display_only: true` same-reply projection back to the
/// exact original decoded `context.resolve` JSON value.
///
/// Fails closed on non-display objects, extra/missing top-level keys,
/// ineligible inner replies, unlisted or duplicate references, missing/null
/// sources, invalid parents, or pre-existing destination keys.
pub fn expand_context_resolve_display(view: &Value) -> Result<Value, ContextDisplayError> {
    let Some(obj) = view.as_object() else {
        return Err(ContextDisplayError::InvalidDisplayEnvelope(
            "expected JSON object".into(),
        ));
    };
    if obj.len() != 3
        || !obj.contains_key("display_only")
        || !obj.contains_key("same_reply_copies_destination_source")
        || !obj.contains_key("reply")
    {
        return Err(ContextDisplayError::InvalidDisplayEnvelope(
            "display envelope must contain exact keys display_only, same_reply_copies_destination_source, and reply"
                .into(),
        ));
    }
    if obj.get("display_only") != Some(&Value::Bool(true)) {
        return Err(ContextDisplayError::InvalidDisplayEnvelope(
            "display_only must be boolean true".into(),
        ));
    }
    let mut out = obj
        .get("reply")
        .filter(|v| v.is_object())
        .cloned()
        .ok_or_else(|| {
            ContextDisplayError::InvalidDisplayEnvelope("reply must be a JSON object".into())
        })?;
    if !eligible_context_resolve_reply(&out) {
        return Err(ContextDisplayError::UnsupportedSchema(
            "inner reply is not an eligible standard/full context.resolve success response".into(),
        ));
    }
    let copies = obj
        .get("same_reply_copies_destination_source")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ContextDisplayError::InvalidDisplayEnvelope(
                "same_reply_copies_destination_source must be an array".into(),
            )
        })?;
    if copies.is_empty() || copies.len() > CONTEXT_RESOLVE_SAME_REPLY_COPIES.len() {
        return Err(ContextDisplayError::InvalidDisplayEnvelope(
            "same_reply_copies_destination_source length out of bounds".into(),
        ));
    }

    let mut seen_destinations = BTreeSet::new();
    for entry in copies {
        let Some(pair) = entry.as_array() else {
            return Err(ContextDisplayError::InvalidDisplayEnvelope(
                "copy entry must be a [destination, source] pair".into(),
            ));
        };
        if pair.len() != 2 {
            return Err(ContextDisplayError::InvalidDisplayEnvelope(
                "copy entry must have length 2".into(),
            ));
        }
        let (Some(dst), Some(src)) = (pair[0].as_str(), pair[1].as_str()) else {
            return Err(ContextDisplayError::InvalidDisplayEnvelope(
                "copy entry elements must be strings".into(),
            ));
        };
        let Some(&(allowed_dst, allowed_src)) = CONTEXT_RESOLVE_SAME_REPLY_COPIES
            .iter()
            .find(|&&(candidate_dst, candidate_src)| candidate_dst == dst && candidate_src == src)
        else {
            return Err(ContextDisplayError::DisallowedCopyReference {
                destination: dst.to_owned(),
                source: src.to_owned(),
            });
        };
        if !seen_destinations.insert(allowed_dst) {
            return Err(ContextDisplayError::DuplicateCopyDestination {
                destination: allowed_dst.to_owned(),
            });
        }
        let value = out
            .pointer(allowed_src)
            .filter(|v| !v.is_null())
            .cloned()
            .ok_or_else(|| ContextDisplayError::MissingOrNullCopySource {
                source: allowed_src.to_owned(),
            })?;
        let Some((parent, key)) = allowed_dst.rsplit_once('/') else {
            return Err(ContextDisplayError::InvalidCopyParent {
                destination: allowed_dst.to_owned(),
            });
        };
        let parent_obj = out
            .pointer_mut(parent)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| ContextDisplayError::InvalidCopyParent {
                destination: allowed_dst.to_owned(),
            })?;
        if parent_obj.insert(key.to_owned(), value).is_some() {
            return Err(ContextDisplayError::DestinationAlreadyPresent {
                destination: allowed_dst.to_owned(),
            });
        }
    }
    Ok(out)
}

/// Strictly parse raw JSON (rejecting duplicate keys and depth/size violations)
/// and expand a `display_only: true` projection back to the exact original
/// decoded value.
pub fn expand_context_resolve_display_str(raw: &str) -> Result<Value, ContextDisplayError> {
    let parsed = parse_json_value_strict(raw)?;
    expand_context_resolve_display(&parsed)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Independently verify a `context.resolve` reply receipt against its decoded
/// `result` (and optionally its exact request `params`).
///
/// Rejects `display_only` projections fail-closed: only the complete original
/// (or independently expanded) reply can satisfy receipt hash verification.
pub fn verify_context_resolve_receipt(
    reply: &Value,
    expected_params: Option<&Value>,
) -> Result<ContextResolveReceiptVerification, ContextDisplayError> {
    reject_display_only_for_authority(reply)?;
    let op = reply
        .pointer("/receipt/op")
        .and_then(Value::as_str)
        .ok_or_else(|| ContextDisplayError::ReceiptMissingField {
            field: "receipt.op".into(),
        })?;
    if !matches!(op, "context.resolve" | "context.scope") {
        return Err(ContextDisplayError::UnsupportedSchema(format!(
            "unexpected receipt.op: {op}"
        )));
    }
    let expected_outputs_hash = reply
        .pointer("/receipt/outputs_hash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ContextDisplayError::ReceiptMissingField {
            field: "receipt.outputs_hash".into(),
        })?;
    let expected_inputs_hash = reply
        .pointer("/receipt/inputs_hash")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ContextDisplayError::ReceiptMissingField {
            field: "receipt.inputs_hash".into(),
        })?;

    let result_serialized = serde_json::to_string(&reply.get("result"))
        .map_err(|e| ContextDisplayError::InvalidJson(e.to_string()))?;
    let actual_outputs_hash = sha256_hex(result_serialized.as_bytes());
    if actual_outputs_hash != expected_outputs_hash {
        return Err(ContextDisplayError::ReceiptOutputsHashMismatch {
            expected: expected_outputs_hash.to_owned(),
            actual: actual_outputs_hash,
        });
    }

    let inputs_hash_verified = if let Some(params) = expected_params {
        let params_serialized = serde_json::to_string(params)
            .map_err(|e| ContextDisplayError::InvalidJson(e.to_string()))?;
        let actual_inputs_hash = sha256_hex(params_serialized.as_bytes());
        if actual_inputs_hash != expected_inputs_hash {
            return Err(ContextDisplayError::ReceiptInputsHashMismatch {
                expected: expected_inputs_hash.to_owned(),
                actual: actual_inputs_hash,
            });
        }
        Some(true)
    } else {
        None
    };

    Ok(ContextResolveReceiptVerification {
        op: op.to_owned(),
        outputs_hash: expected_outputs_hash.to_owned(),
        inputs_hash: expected_inputs_hash.to_owned(),
        outputs_hash_verified: true,
        inputs_hash_verified,
    })
}

/// Cold independent reader with zero prior state.
///
/// Accepts either an ordinary `context.resolve` reply (default, `compact_json`,
/// or fallback) or a `display_only: true` `one_copy_display` projection,
/// rejects duplicate JSON keys and malformed display envelopes fail-closed,
/// recovers the exact original decoded JSON value, verifies the original
/// receipt hashes, and extracts typed `allowed_next_ops`.
pub fn decode_context_resolve_reply_str(
    raw: &str,
    expected_params: Option<&Value>,
) -> Result<DecodedContextResolveReply, ContextDisplayError> {
    let parsed = parse_json_value_strict(raw)?;
    let (value, was_display_projection, alias_count) = if is_display_only_projection(&parsed) {
        let alias_count = parsed
            .get("same_reply_copies_destination_source")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let expanded = expand_context_resolve_display(&parsed)?;
        (expanded, true, alias_count)
    } else {
        (parsed, false, 0)
    };
    let receipt_verification = verify_context_resolve_receipt(&value, expected_params)?;
    let allowed_ops_val = value.get("allowed_next_ops").cloned().ok_or_else(|| {
        ContextDisplayError::UnsupportedSchema("missing allowed_next_ops array".into())
    })?;
    let allowed_next_ops: Vec<AllowedOp> =
        serde_json::from_value(allowed_ops_val).map_err(|e| {
            ContextDisplayError::UnsupportedSchema(format!("invalid allowed_next_ops: {e}"))
        })?;
    Ok(DecodedContextResolveReply {
        value,
        was_display_projection,
        alias_count,
        receipt_verification,
        allowed_next_ops,
    })
}

/// Render a serialized `context.resolve` reply according to `mode`, falling
/// back safely on unsupported schemas, errors, minimal tier, invalid/ambiguous
/// input, failed round-trip verification, or payload growth.
pub fn render_context_resolve_display_json(
    original_pretty_json: &str,
    mode: ContextDisplayMode,
) -> RenderedContextDisplay {
    if mode == ContextDisplayMode::Default {
        return RenderedContextDisplay {
            payload: original_pretty_json.to_owned(),
            outcome: ContextDisplayOutcome::Default,
        };
    }

    let Ok(original_val) = parse_json_value_strict(original_pretty_json) else {
        return RenderedContextDisplay {
            payload: original_pretty_json.to_owned(),
            outcome: ContextDisplayOutcome::FallbackOriginal {
                reason: ContextDisplayFallbackReason::InvalidOrAmbiguousInput,
            },
        };
    };

    if !is_successful_context_resolve_envelope(&original_val) {
        return RenderedContextDisplay {
            payload: original_pretty_json.to_owned(),
            outcome: ContextDisplayOutcome::FallbackOriginal {
                reason: ContextDisplayFallbackReason::UnsupportedOrIneligibleReply,
            },
        };
    }

    let Ok(compact) = compact_json_preserving_strings(original_pretty_json) else {
        return RenderedContextDisplay {
            payload: original_pretty_json.to_owned(),
            outcome: ContextDisplayOutcome::FallbackOriginal {
                reason: ContextDisplayFallbackReason::InvalidOrAmbiguousInput,
            },
        };
    };

    if compact.len() > original_pretty_json.len() {
        return RenderedContextDisplay {
            payload: original_pretty_json.to_owned(),
            outcome: ContextDisplayOutcome::FallbackOriginal {
                reason: ContextDisplayFallbackReason::WouldExpandPayload,
            },
        };
    }

    if mode == ContextDisplayMode::CompactJson {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::CompactJson,
        };
    }

    // `OneCopyDisplay`
    if !eligible_context_resolve_reply(&original_val) {
        let is_minimal =
            original_val.pointer("/result/tier").and_then(Value::as_str) == Some("minimal");
        return if is_minimal {
            RenderedContextDisplay {
                payload: compact,
                outcome: ContextDisplayOutcome::FallbackCompact {
                    reason: ContextDisplayFallbackReason::UnsupportedOrIneligibleReply,
                },
            }
        } else {
            RenderedContextDisplay {
                payload: original_pretty_json.to_owned(),
                outcome: ContextDisplayOutcome::FallbackOriginal {
                    reason: ContextDisplayFallbackReason::UnsupportedOrIneligibleReply,
                },
            }
        };
    }

    let Some(envelope) = project_context_resolve_display(&original_val) else {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::FallbackCompact {
                reason: ContextDisplayFallbackReason::NoEligibleDuplicates,
            },
        };
    };

    let Ok(projected) = serde_json::to_string(&envelope) else {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::FallbackCompact {
                reason: ContextDisplayFallbackReason::RoundTripVerificationFailed,
            },
        };
    };

    if projected.len() > CONTEXT_DISPLAY_MAX_INPUT_BYTES {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::FallbackCompact {
                reason: ContextDisplayFallbackReason::OutputBudgetExceeded,
            },
        };
    }

    // Strictly refuse expansion or tie against the compact baseline.
    if projected.len() >= compact.len() {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::FallbackCompact {
                reason: ContextDisplayFallbackReason::WouldExpandPayload,
            },
        };
    }

    // Independently re-parse and verify exact round-trip before emitting.
    let round_trip_ok = parse_json_value_strict(&projected)
        .and_then(|reparsed| expand_context_resolve_display(&reparsed))
        .is_ok_and(|expanded| {
            expanded == original_val
                && serde_json::to_vec(&expanded).ok() == serde_json::to_vec(&original_val).ok()
        });
    if !round_trip_ok {
        return RenderedContextDisplay {
            payload: compact,
            outcome: ContextDisplayOutcome::FallbackCompact {
                reason: ContextDisplayFallbackReason::RoundTripVerificationFailed,
            },
        };
    }

    let alias_count = envelope
        .get("same_reply_copies_destination_source")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    RenderedContextDisplay {
        payload: projected,
        outcome: ContextDisplayOutcome::OneCopyDisplay { alias_count },
    }
}
