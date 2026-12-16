//! Schema-evolution compatibility proofs, field-metadata PII/egress data
//! governance, and vendor-neutral exact-integer commit-correlated resource
//! metering (#2453).
//!
//! Architectural invariants:
//! - **Deterministic schema classification**: static extractors for SQL DDL,
//!   Protobuf, OpenAPI 3.x, JSON Schema, and GraphQL classify PR diffs into
//!   `AdditiveSafe | BreakingWireOrLock | UnknownRequiresReview` (with granular
//!   `additive_safe | expand_contract_required | breaking_wire_or_lock |
//!   destructive_data_loss | unknown_requires_review` severity) and fail closed
//!   absent approval + backup receipt + expand-contract obligation.
//! - **Metadata-only PII/egress governance (ZERO row sampling)**: inspects
//!   field-name metadata and declared sink/egress catalogs exclusively; row
//!   sampling is structurally impossible (`row_sampling_performed: false`) and
//!   explicitly refused if requested.
//! - **Lossless exact-integer resource metering (ZERO floats)**: uses `u64` /
//!   `u128` exclusively, preserves `Measured | EmptyDenominator | Incomplete |
//!   Unobserved` honestly (never silently reporting `0` for unobserved
//!   counters), correlates every report to `(commit_sha, branch, tag,
//!   iac_apply_ref)`, and remains 100% vendor-neutral with zero commercial
//!   pricing logic.

use crate::core::error::DecapodError;
use crate::core::model_assets;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Schema-graph diff proof receipt schema (#2453).
pub const SCHEMA_GRAPH_SCHEMA: &str = "data_lineage.schema_graph.v1";
/// Metadata-only privacy & egress map schema (#2453).
pub const PRIVACY_MAP_SCHEMA: &str = "data_lineage.privacy_map.v1";
/// Declarative data governance envelope schema.
pub const DATA_GOVERNANCE_SCHEMA: &str = "decapod.data-governance.v1";
/// Vendor-neutral exact-integer commit-correlated resource metering schema (#2453).
pub const RESOURCE_METERING_SCHEMA: &str = "decapod.resource-metering.v1";

const BPS_SCALE: u128 = 10_000;

/// Supported schema definition formats for static compatibility classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaFormat {
    Sql,
    Protobuf,
    OpenApi3,
    JsonSchema,
    GraphQl,
}

impl SchemaFormat {
    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sql" => Ok(Self::Sql),
            "protobuf" | "proto" => Ok(Self::Protobuf),
            "openapi3" | "openapi" => Ok(Self::OpenApi3),
            "json_schema" | "json-schema" | "jsonschema" => Ok(Self::JsonSchema),
            "graphql" | "gql" => Ok(Self::GraphQl),
            other => Err(DecapodError::ValidationError(format!(
                "SCHEMA_FORMAT_UNSUPPORTED: unknown format '{other}' (expected sql|protobuf|openapi3|json_schema|graphql)"
            ))),
        }
    }
}

/// Top-level 3-class schema compatibility summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaCompatClass {
    AdditiveSafe,
    UnknownRequiresReview,
    BreakingWireOrLock,
}

/// Granular schema evolution severity classification (#2453).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaEvolutionSeverity {
    AdditiveSafe,
    UnknownRequiresReview,
    ExpandContractRequired,
    BreakingWireOrLock,
    DestructiveDataLoss,
}

impl SchemaEvolutionSeverity {
    pub fn compat_class(self) -> SchemaCompatClass {
        match self {
            Self::AdditiveSafe => SchemaCompatClass::AdditiveSafe,
            Self::UnknownRequiresReview => SchemaCompatClass::UnknownRequiresReview,
            Self::ExpandContractRequired | Self::BreakingWireOrLock | Self::DestructiveDataLoss => {
                SchemaCompatClass::BreakingWireOrLock
            }
        }
    }
}

/// Individual finding produced by static schema diff analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDiffFinding {
    pub code: String,
    pub severity: SchemaEvolutionSeverity,
    pub symbol: String,
    pub detail: String,
}

/// Optional gate receipts required to admit breaking/destructive migrations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaGateEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_receipt_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_contract_obligation_id: Option<String>,
}

/// Deterministic schema compatibility proof receipt (`data_lineage.schema_graph.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaDiffReport {
    pub schema_version: String,
    pub format: SchemaFormat,
    pub compat_class: SchemaCompatClass,
    pub severity: SchemaEvolutionSeverity,
    pub before_digest: String,
    pub after_digest: String,
    pub findings: Vec<SchemaDiffFinding>,
    pub gate_admitted: bool,
    pub missing_obligations: Vec<String>,
    /// Standalone schema-diff evaluation never grants full publication readiness.
    pub grants_readiness: bool,
}

fn sha256_prefixed_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn is_valid_sha256_prefixed(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Classify a before/after schema pair across SQL, Protobuf, OpenAPI 3.x,
/// JSON Schema, or GraphQL with fail-closed gate enforcement.
pub fn classify_schema_diff(
    format: SchemaFormat,
    before: &str,
    after: &str,
    evidence: &SchemaGateEvidence,
) -> SchemaDiffReport {
    let before_digest = sha256_prefixed_bytes(before.as_bytes());
    let after_digest = sha256_prefixed_bytes(after.as_bytes());

    let findings = match format {
        SchemaFormat::Sql => diff_sql_ddl(before, after),
        SchemaFormat::Protobuf => diff_protobuf(before, after),
        SchemaFormat::JsonSchema => diff_json_schema(before, after),
        SchemaFormat::OpenApi3 => diff_openapi3(before, after),
        SchemaFormat::GraphQl => diff_graphql(before, after),
    };

    let severity = findings
        .iter()
        .map(|f| f.severity)
        .max()
        .unwrap_or(SchemaEvolutionSeverity::AdditiveSafe);
    let compat_class = severity.compat_class();

    let mut missing_obligations = Vec::new();
    match severity {
        SchemaEvolutionSeverity::AdditiveSafe => {}
        SchemaEvolutionSeverity::UnknownRequiresReview => {
            if !evidence
                .approval_digest
                .as_deref()
                .is_some_and(is_valid_sha256_prefixed)
            {
                missing_obligations.push("approval_digest_required_for_unknown_schema".to_string());
            }
        }
        SchemaEvolutionSeverity::ExpandContractRequired => {
            if !evidence
                .approval_digest
                .as_deref()
                .is_some_and(is_valid_sha256_prefixed)
            {
                missing_obligations.push("approval_digest_required".to_string());
            }
            if evidence
                .expand_contract_obligation_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            {
                missing_obligations.push("expand_contract_obligation_required".to_string());
            }
        }
        SchemaEvolutionSeverity::BreakingWireOrLock
        | SchemaEvolutionSeverity::DestructiveDataLoss => {
            if !evidence
                .approval_digest
                .as_deref()
                .is_some_and(is_valid_sha256_prefixed)
            {
                missing_obligations.push("approval_digest_required".to_string());
            }
            if !evidence
                .backup_receipt_digest
                .as_deref()
                .is_some_and(is_valid_sha256_prefixed)
            {
                missing_obligations.push("backup_receipt_digest_required".to_string());
            }
            if evidence
                .expand_contract_obligation_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            {
                missing_obligations.push("expand_contract_obligation_required".to_string());
            }
        }
    }

    let gate_admitted = missing_obligations.is_empty();

    SchemaDiffReport {
        schema_version: SCHEMA_GRAPH_SCHEMA.to_string(),
        format,
        compat_class,
        severity,
        before_digest,
        after_digest,
        findings,
        gate_admitted,
        missing_obligations,
        grants_readiness: false,
    }
}

fn normalize_sql_statements(raw: &str) -> Vec<String> {
    let mut cleaned = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("--") || trimmed.is_empty() {
            continue;
        }
        cleaned.push_str(trimmed);
        cleaned.push(' ');
    }
    cleaned
        .split(';')
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect()
}

fn diff_sql_ddl(before: &str, after: &str) -> Vec<SchemaDiffFinding> {
    let before_stmts: BTreeSet<String> = normalize_sql_statements(before)
        .into_iter()
        .map(|s| s.to_ascii_uppercase())
        .collect();
    let after_stmts = normalize_sql_statements(after);
    let mut findings = Vec::new();

    for stmt in after_stmts {
        let upper = stmt.to_ascii_uppercase();
        if before_stmts.contains(&upper) {
            continue;
        }
        if upper.contains("DROP TABLE")
            || upper.contains("DROP COLUMN")
            || upper.starts_with("TRUNCATE ")
        {
            findings.push(SchemaDiffFinding {
                code: "SQL_DESTRUCTIVE_DROP_OR_TRUNCATE".to_string(),
                severity: SchemaEvolutionSeverity::DestructiveDataLoss,
                symbol: stmt.clone(),
                detail: "DROP TABLE / DROP COLUMN / TRUNCATE causes irreversible data loss"
                    .to_string(),
            });
        } else if upper.contains("ALTER COLUMN") && upper.contains("TYPE")
            || upper.contains("MODIFY COLUMN")
        {
            findings.push(SchemaDiffFinding {
                code: "SQL_BREAKING_COLUMN_TYPE_REWRITE".to_string(),
                severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                symbol: stmt.clone(),
                detail: "In-place column type change may acquire table lock and break readers"
                    .to_string(),
            });
        } else if upper.contains("RENAME COLUMN") || upper.contains("RENAME TO") {
            findings.push(SchemaDiffFinding {
                code: "SQL_EXPAND_CONTRACT_RENAME".to_string(),
                severity: SchemaEvolutionSeverity::ExpandContractRequired,
                symbol: stmt.clone(),
                detail: "Renaming columns/tables breaks active readers without expand-contract"
                    .to_string(),
            });
        } else if upper.contains("ADD COLUMN")
            && upper.contains("NOT NULL")
            && !upper.contains("DEFAULT")
        {
            findings.push(SchemaDiffFinding {
                code: "SQL_BREAKING_NOT_NULL_WITHOUT_DEFAULT".to_string(),
                severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                symbol: stmt.clone(),
                detail: "ADD COLUMN NOT NULL without DEFAULT fails on populated tables or locks"
                    .to_string(),
            });
        } else if (upper.starts_with("CREATE INDEX") || upper.starts_with("CREATE UNIQUE INDEX"))
            && !upper.contains("CONCURRENTLY")
        {
            findings.push(SchemaDiffFinding {
                code: "SQL_NON_CONCURRENT_INDEX_LOCK".to_string(),
                severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                symbol: stmt.clone(),
                detail: "CREATE INDEX without CONCURRENTLY acquires blocking table write lock"
                    .to_string(),
            });
        } else if upper.starts_with("CREATE TABLE")
            || upper.starts_with("CREATE INDEX CONCURRENTLY")
            || upper.starts_with("CREATE UNIQUE INDEX CONCURRENTLY")
            || (upper.starts_with("ALTER TABLE") && upper.contains("ADD COLUMN"))
        {
            findings.push(SchemaDiffFinding {
                code: "SQL_ADDITIVE_DDL".to_string(),
                severity: SchemaEvolutionSeverity::AdditiveSafe,
                symbol: stmt.clone(),
                detail: "Additive SQL migration step classified safe".to_string(),
            });
        } else {
            findings.push(SchemaDiffFinding {
                code: "SQL_UNKNOWN_STATEMENT".to_string(),
                severity: SchemaEvolutionSeverity::UnknownRequiresReview,
                symbol: stmt.clone(),
                detail: "Unrecognized SQL statement requires explicit schema review".to_string(),
            });
        }
    }

    findings
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProtoField {
    field_type: String,
    name: String,
    number: u32,
}

fn parse_proto_messages(src: &str) -> Result<BTreeMap<String, BTreeMap<u32, ProtoField>>, String> {
    let mut messages: BTreeMap<String, BTreeMap<u32, ProtoField>> = BTreeMap::new();
    let mut current_msg: Option<String> = None;
    let mut brace_depth = 0usize;

    // Strip line comments and expand `{`, `}`, `;` onto separate lines so both
    // single-line and multi-line `.proto` definitions parse identically.
    let mut normalized = String::with_capacity(src.len() + 32);
    for raw_line in src.lines() {
        let no_comment = raw_line.split("//").next().unwrap_or("");
        for ch in no_comment.chars() {
            match ch {
                '{' => normalized.push_str(" {\n"),
                '}' => normalized.push_str("\n}\n"),
                ';' => normalized.push_str(";\n"),
                _ => normalized.push(ch),
            }
        }
        normalized.push('\n');
    }

    for raw_line in normalized.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("syntax")
            || line.starts_with("package")
            || line.starts_with("option")
            || line.starts_with("import")
            || line.starts_with("reserved")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("message ") {
            let name = rest
                .split(['{', ' ', '\t'])
                .find(|tok| !tok.is_empty())
                .ok_or_else(|| "malformed protobuf message header".to_string())?;
            current_msg = Some(name.to_string());
            messages.entry(name.to_string()).or_default();
            if line.contains('{') {
                brace_depth += 1;
            }
            continue;
        }
        if line == "{" {
            brace_depth += 1;
            continue;
        }
        if line == "}" || line == "};" {
            brace_depth = brace_depth.saturating_sub(1);
            if brace_depth == 0 {
                current_msg = None;
            }
            continue;
        }
        if let Some(ref msg_name) = current_msg
            && line.contains('=')
        {
            let stmt = line.trim_end_matches(';').trim();
            let parts: Vec<&str> = stmt.split('=').collect();
            if parts.len() != 2 {
                return Err(format!("unparseable protobuf field '{stmt}'"));
            }
            let num_str = parts[1].split('[').next().unwrap_or("").trim();
            let number: u32 = num_str
                .parse()
                .map_err(|_| format!("invalid protobuf field number '{num_str}'"))?;
            let lhs: Vec<&str> = parts[0].split_whitespace().collect();
            if lhs.len() < 2 {
                return Err(format!("malformed protobuf field declaration '{stmt}'"));
            }
            let name = lhs[lhs.len() - 1].to_string();
            let field_type = lhs[..lhs.len() - 1]
                .iter()
                .copied()
                .filter(|tok| !matches!(*tok, "optional" | "repeated" | "required"))
                .collect::<Vec<_>>()
                .join(" ");
            if field_type.is_empty() {
                return Err(format!("missing protobuf field type in '{stmt}'"));
            }
            messages.entry(msg_name.clone()).or_default().insert(
                number,
                ProtoField {
                    field_type,
                    name,
                    number,
                },
            );
        }
    }
    Ok(messages)
}

fn diff_protobuf(before: &str, after: &str) -> Vec<SchemaDiffFinding> {
    let (Ok(before_msgs), Ok(after_msgs)) =
        (parse_proto_messages(before), parse_proto_messages(after))
    else {
        return vec![SchemaDiffFinding {
            code: "PROTO_PARSE_UNKNOWN".to_string(),
            severity: SchemaEvolutionSeverity::UnknownRequiresReview,
            symbol: "protobuf".to_string(),
            detail: "Protobuf schema could not be statically parsed; human review required"
                .to_string(),
        }];
    };

    let mut findings = Vec::new();
    for (msg_name, before_fields) in &before_msgs {
        let Some(after_fields) = after_msgs.get(msg_name) else {
            findings.push(SchemaDiffFinding {
                code: "PROTO_MESSAGE_REMOVED".to_string(),
                severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                symbol: msg_name.clone(),
                detail: format!("Protobuf message '{msg_name}' was removed"),
            });
            continue;
        };
        for (num, old_f) in before_fields {
            match after_fields.get(num) {
                None => {
                    findings.push(SchemaDiffFinding {
                        code: "PROTO_FIELD_REMOVED".to_string(),
                        severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                        symbol: format!("{msg_name}.{}#{num}", old_f.name),
                        detail: format!(
                            "Protobuf field '{}' (tag #{num}) removed from '{msg_name}'",
                            old_f.name
                        ),
                    });
                }
                Some(new_f) => {
                    if old_f.field_type != new_f.field_type {
                        findings.push(SchemaDiffFinding {
                            code: "PROTO_WIRE_TYPE_CHANGED".to_string(),
                            severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                            symbol: format!("{msg_name}.{}#{num}", old_f.name),
                            detail: format!(
                                "Protobuf field tag #{num} changed type '{}' -> '{}'",
                                old_f.field_type, new_f.field_type
                            ),
                        });
                    } else if old_f.name != new_f.name {
                        findings.push(SchemaDiffFinding {
                            code: "PROTO_TAG_REUSED_OR_RENAMED".to_string(),
                            severity: SchemaEvolutionSeverity::ExpandContractRequired,
                            symbol: format!("{msg_name}#{}", num),
                            detail: format!(
                                "Protobuf tag #{num} renamed '{}' -> '{}'",
                                old_f.name, new_f.name
                            ),
                        });
                    }
                }
            }
        }
        for (num, new_f) in after_fields {
            if !before_fields.contains_key(num) {
                findings.push(SchemaDiffFinding {
                    code: "PROTO_FIELD_ADDED".to_string(),
                    severity: SchemaEvolutionSeverity::AdditiveSafe,
                    symbol: format!("{msg_name}.{}#{num}", new_f.name),
                    detail: format!("Additive protobuf field '{}' (#{num})", new_f.name),
                });
            }
        }
    }
    for msg_name in after_msgs.keys() {
        if !before_msgs.contains_key(msg_name) {
            findings.push(SchemaDiffFinding {
                code: "PROTO_MESSAGE_ADDED".to_string(),
                severity: SchemaEvolutionSeverity::AdditiveSafe,
                symbol: msg_name.clone(),
                detail: format!("Added new protobuf message '{msg_name}'"),
            });
        }
    }
    findings
}

fn diff_json_object_schema(
    prefix: &str,
    before: &Value,
    after: &Value,
    findings: &mut Vec<SchemaDiffFinding>,
) {
    if before.get("oneOf") != after.get("oneOf") || before.get("anyOf") != after.get("anyOf") {
        findings.push(SchemaDiffFinding {
            code: "JSON_SCHEMA_UNION_REWRITE_UNKNOWN".to_string(),
            severity: SchemaEvolutionSeverity::UnknownRequiresReview,
            symbol: prefix.to_string(),
            detail: "oneOf/anyOf composition changed; requires explicit schema review".to_string(),
        });
    }

    if let (Some(bt), Some(at)) = (before.get("type"), after.get("type"))
        && bt != at
    {
        findings.push(SchemaDiffFinding {
            code: "JSON_SCHEMA_TYPE_CHANGED".to_string(),
            severity: SchemaEvolutionSeverity::BreakingWireOrLock,
            symbol: prefix.to_string(),
            detail: format!("JSON Schema type changed from {bt} to {at}"),
        });
    }

    if let (Some(Value::Array(be)), Some(Value::Array(ae))) =
        (before.get("enum"), after.get("enum"))
    {
        for variant in be {
            if !ae.contains(variant) {
                findings.push(SchemaDiffFinding {
                    code: "JSON_SCHEMA_ENUM_VARIANT_REMOVED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: prefix.to_string(),
                    detail: format!("Enum variant {variant} removed"),
                });
            }
        }
    }

    let before_req: BTreeSet<String> = before
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let after_req: BTreeSet<String> = after
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for newly_req in after_req.difference(&before_req) {
        findings.push(SchemaDiffFinding {
            code: "JSON_SCHEMA_NEW_REQUIRED_FIELD".to_string(),
            severity: SchemaEvolutionSeverity::BreakingWireOrLock,
            symbol: format!("{prefix}.{newly_req}"),
            detail: format!("Field '{newly_req}' became required"),
        });
    }

    if let (Some(Value::Object(bp)), Some(Value::Object(ap))) =
        (before.get("properties"), after.get("properties"))
    {
        for (prop, b_schema) in bp {
            let child_prefix = format!("{prefix}.{prop}");
            match ap.get(prop) {
                None => findings.push(SchemaDiffFinding {
                    code: "JSON_SCHEMA_PROPERTY_REMOVED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: child_prefix,
                    detail: format!("Property '{prop}' removed"),
                }),
                Some(a_schema) => {
                    diff_json_object_schema(&child_prefix, b_schema, a_schema, findings);
                }
            }
        }
        for prop in ap.keys() {
            if !bp.contains_key(prop) {
                findings.push(SchemaDiffFinding {
                    code: "JSON_SCHEMA_PROPERTY_ADDED".to_string(),
                    severity: SchemaEvolutionSeverity::AdditiveSafe,
                    symbol: format!("{prefix}.{prop}"),
                    detail: format!("Added optional property '{prop}'"),
                });
            }
        }
    }
}

fn diff_json_schema(before: &str, after: &str) -> Vec<SchemaDiffFinding> {
    let (Ok(bv), Ok(av)) = (
        serde_json::from_str::<Value>(before),
        serde_json::from_str::<Value>(after),
    ) else {
        return vec![SchemaDiffFinding {
            code: "JSON_SCHEMA_PARSE_UNKNOWN".to_string(),
            severity: SchemaEvolutionSeverity::UnknownRequiresReview,
            symbol: "$".to_string(),
            detail: "Invalid JSON Schema document; requires explicit review".to_string(),
        }];
    };
    let mut findings = Vec::new();
    diff_json_object_schema("$", &bv, &av, &mut findings);
    findings
}

fn diff_openapi3(before: &str, after: &str) -> Vec<SchemaDiffFinding> {
    let (Ok(bv), Ok(av)) = (
        serde_json::from_str::<Value>(before),
        serde_json::from_str::<Value>(after),
    ) else {
        return vec![SchemaDiffFinding {
            code: "OPENAPI3_PARSE_UNKNOWN".to_string(),
            severity: SchemaEvolutionSeverity::UnknownRequiresReview,
            symbol: "openapi3".to_string(),
            detail: "OpenAPI 3.x document must be valid JSON for deterministic diff".to_string(),
        }];
    };

    let mut findings = Vec::new();
    if let (Some(Value::Object(bp)), Some(Value::Object(ap))) = (bv.get("paths"), av.get("paths")) {
        for (path, b_ops) in bp {
            match ap.get(path) {
                None => findings.push(SchemaDiffFinding {
                    code: "OPENAPI_PATH_REMOVED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: path.clone(),
                    detail: format!("OpenAPI path '{path}' removed"),
                }),
                Some(Value::Object(a_ops)) => {
                    if let Some(b_map) = b_ops.as_object() {
                        for method in b_map.keys() {
                            if !a_ops.contains_key(method) {
                                findings.push(SchemaDiffFinding {
                                    code: "OPENAPI_OPERATION_REMOVED".to_string(),
                                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                                    symbol: format!("{method} {path}"),
                                    detail: format!("Operation '{method} {path}' removed"),
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if let (Some(Value::Object(bs)), Some(Value::Object(as_))) = (
        bv.pointer("/components/schemas"),
        av.pointer("/components/schemas"),
    ) {
        for (name, b_schema) in bs {
            match as_.get(name) {
                None => findings.push(SchemaDiffFinding {
                    code: "OPENAPI_SCHEMA_REMOVED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: format!("components.schemas.{name}"),
                    detail: format!("OpenAPI component schema '{name}' removed"),
                }),
                Some(a_schema) => {
                    diff_json_object_schema(
                        &format!("components.schemas.{name}"),
                        b_schema,
                        a_schema,
                        &mut findings,
                    );
                }
            }
        }
        for name in as_.keys() {
            if !bs.contains_key(name) {
                findings.push(SchemaDiffFinding {
                    code: "OPENAPI_SCHEMA_ADDED".to_string(),
                    severity: SchemaEvolutionSeverity::AdditiveSafe,
                    symbol: format!("components.schemas.{name}"),
                    detail: format!("Added OpenAPI component schema '{name}'"),
                });
            }
        }
    }
    findings
}

fn parse_graphql_types(src: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let mut types: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for raw_line in src.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix("type ")
            .or_else(|| line.strip_prefix("input "))
        {
            let name = rest
                .split(['{', ' ', '\t'])
                .find(|s| !s.is_empty())
                .ok_or_else(|| "malformed GraphQL type header".to_string())?;
            current = Some(name.to_string());
            types.entry(name.to_string()).or_default();
            continue;
        }
        if line == "}" {
            current = None;
            continue;
        }
        if let Some(ref type_name) = current
            && let Some((lhs, rhs)) = line.split_once(':')
        {
            let field_name = lhs.split('(').next().unwrap_or("").trim();
            let field_type = rhs.trim();
            if field_name.is_empty() || field_type.is_empty() {
                return Err(format!("malformed GraphQL field '{line}'"));
            }
            types
                .entry(type_name.clone())
                .or_default()
                .insert(field_name.to_string(), field_type.to_string());
        }
    }
    Ok(types)
}

fn diff_graphql(before: &str, after: &str) -> Vec<SchemaDiffFinding> {
    let (Ok(bt), Ok(at)) = (parse_graphql_types(before), parse_graphql_types(after)) else {
        return vec![SchemaDiffFinding {
            code: "GRAPHQL_PARSE_UNKNOWN".to_string(),
            severity: SchemaEvolutionSeverity::UnknownRequiresReview,
            symbol: "graphql".to_string(),
            detail: "GraphQL SDL could not be parsed statically; requires review".to_string(),
        }];
    };

    let mut findings = Vec::new();
    for (tname, b_fields) in &bt {
        let Some(a_fields) = at.get(tname) else {
            findings.push(SchemaDiffFinding {
                code: "GRAPHQL_TYPE_REMOVED".to_string(),
                severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                symbol: tname.clone(),
                detail: format!("GraphQL type '{tname}' removed"),
            });
            continue;
        };
        for (fname, b_ty) in b_fields {
            match a_fields.get(fname) {
                None => findings.push(SchemaDiffFinding {
                    code: "GRAPHQL_FIELD_REMOVED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: format!("{tname}.{fname}"),
                    detail: format!("GraphQL field '{tname}.{fname}' removed"),
                }),
                Some(a_ty) if a_ty != b_ty => findings.push(SchemaDiffFinding {
                    code: "GRAPHQL_FIELD_TYPE_CHANGED".to_string(),
                    severity: SchemaEvolutionSeverity::BreakingWireOrLock,
                    symbol: format!("{tname}.{fname}"),
                    detail: format!(
                        "GraphQL field '{tname}.{fname}' changed type '{b_ty}' -> '{a_ty}'"
                    ),
                }),
                _ => {}
            }
        }
        for fname in a_fields.keys() {
            if !b_fields.contains_key(fname) {
                findings.push(SchemaDiffFinding {
                    code: "GRAPHQL_FIELD_ADDED".to_string(),
                    severity: SchemaEvolutionSeverity::AdditiveSafe,
                    symbol: format!("{tname}.{fname}"),
                    detail: format!("Added GraphQL field '{tname}.{fname}'"),
                });
            }
        }
    }
    findings
}

/// Ordered data sensitivity hierarchy (`public..pii/phi/pci/secret`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitivityClass {
    Public,
    Internal,
    Confidential,
    Pii,
    Phi,
    Pci,
    Secret,
}

impl SensitivityClass {
    pub fn is_restricted(self) -> bool {
        matches!(self, Self::Pii | Self::Phi | Self::Pci | Self::Secret)
    }
}

/// Declarative field metadata rule in `.decapod/data-catalog.toml` or `[data_governance]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFieldRule {
    pub field_name: String,
    pub sensitivity: SensitivityClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention_days: Option<u64>,
    #[serde(default)]
    pub erasure_required: bool,
    #[serde(default)]
    pub log_allowed: bool,
}

/// Declarative `[data_governance]` / `.decapod/data-catalog.toml` policy.
///
/// Operates exclusively on field-name metadata; row sampling is forbidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataGovernancePolicy {
    #[serde(default = "default_zero_row_sampling")]
    pub zero_row_sampling: bool,
    #[serde(default)]
    pub fields: Vec<CatalogFieldRule>,
    #[serde(default)]
    pub allowed_egress_hosts: Vec<String>,
}

fn default_zero_row_sampling() -> bool {
    true
}

impl Default for DataGovernancePolicy {
    fn default() -> Self {
        Self {
            zero_row_sampling: true,
            fields: Vec::new(),
            allowed_egress_hosts: Vec::new(),
        }
    }
}

/// Wrapper allowing `[data_governance]` TOML section parsing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DataGovernanceTomlEnvelope {
    #[serde(default)]
    data_governance: Option<DataGovernancePolicy>,
    #[serde(flatten)]
    direct: Option<DataGovernancePolicy>,
}

/// Parse a `.decapod/data-catalog.toml` or `[data_governance]` TOML string.
pub fn parse_data_governance_toml(raw: &str) -> Result<DataGovernancePolicy, DecapodError> {
    if let Ok(env) = toml::from_str::<DataGovernanceTomlEnvelope>(raw)
        && let Some(policy) = env.data_governance
    {
        return Ok(policy);
    }
    toml::from_str::<DataGovernancePolicy>(raw)
        .map_err(|e| DecapodError::ValidationError(format!("DATA_GOVERNANCE_TOML_INVALID: {e}")))
}

/// Sink category for static taint & egress auditing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SinkKind {
    Log,
    Metric,
    Trace,
    Webhook,
    HttpEgress,
    ObjectStore,
}

/// Declared static sink binding inspected strictly by field names (zero row values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SinkBinding {
    pub sink_id: String,
    pub kind: SinkKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_host: Option<String>,
    #[serde(default)]
    pub emitted_fields: Vec<String>,
}

/// Classification result for a single field name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldClassificationResult {
    pub field_name: String,
    pub sensitivity: SensitivityClass,
    pub declared_in_catalog: bool,
    pub heuristic_inferred: bool,
    pub retention_days: Option<u64>,
    pub erasure_required: bool,
    pub log_allowed: bool,
}

/// Policy violation emitted during PII metadata classification or egress audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataGovernanceViolation {
    pub code: String,
    pub target: String,
    pub message: String,
}

/// Privacy & egress governance audit report (`data_lineage.privacy_map.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyMapReport {
    pub schema_version: String,
    /// Structurally invariant `false`: Decapod NEVER samples live data rows.
    pub row_sampling_performed: bool,
    pub passed: bool,
    pub classifications: Vec<FieldClassificationResult>,
    pub violations: Vec<DataGovernanceViolation>,
    pub report_digest: String,
    pub grants_readiness: bool,
}

fn infer_field_name_sensitivity(field_name: &str) -> Option<SensitivityClass> {
    let lower = field_name.trim().to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "api_key",
        "apikey",
        "secret",
        "private_key",
        "access_token",
        "refresh_token",
        "bearer_token",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(SensitivityClass::Secret);
    }
    if [
        "credit_card",
        "card_number",
        "cvv",
        "cvc",
        "pan_number",
        "iban",
        "bank_account",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(SensitivityClass::Pci);
    }
    if [
        "patient_id",
        "diagnosis",
        "mrn",
        "medical_record",
        "prescription",
        "health_plan",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(SensitivityClass::Phi);
    }
    if [
        "email",
        "ssn",
        "social_security",
        "tax_id",
        "passport",
        "driver_license",
        "phone",
        "birth_date",
        "date_of_birth",
        "dob",
        "home_address",
        "ip_address",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return Some(SensitivityClass::Pii);
    }
    None
}

/// Classify field names and audit declared sinks + egress hosts strictly via
/// field-name metadata with zero row sampling.
pub fn audit_data_governance(
    policy: &DataGovernancePolicy,
    field_names: &[String],
    sinks: &[SinkBinding],
) -> PrivacyMapReport {
    let mut violations = Vec::new();
    if !policy.zero_row_sampling {
        violations.push(DataGovernanceViolation {
            code: "ROW_SAMPLING_FORBIDDEN".to_string(),
            target: "policy.zero_row_sampling".to_string(),
            message:
                "zero_row_sampling MUST remain true; metadata-only classification never samples live rows"
                    .to_string(),
        });
    }

    let mut normalized_allowlist = BTreeSet::new();
    for host in &policy.allowed_egress_hosts {
        let trimmed = host.trim().to_ascii_lowercase();
        if trimmed.is_empty() || trimmed.contains('*') {
            violations.push(DataGovernanceViolation {
                code: "WILDCARD_EGRESS_FORBIDDEN".to_string(),
                target: host.clone(),
                message: format!(
                    "egress allowlist entry '{}' is empty or wildcard; explicit hosts required",
                    host
                ),
            });
        } else {
            normalized_allowlist.insert(trimmed);
        }
    }

    let mut catalog_by_name: BTreeMap<String, &CatalogFieldRule> = BTreeMap::new();
    for rule in &policy.fields {
        catalog_by_name.insert(rule.field_name.trim().to_ascii_lowercase(), rule);
    }

    let mut all_fields: BTreeSet<String> = field_names
        .iter()
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .collect();
    for sink in sinks {
        for f in &sink.emitted_fields {
            if !f.trim().is_empty() {
                all_fields.insert(f.trim().to_string());
            }
        }
    }

    let mut classifications = Vec::new();
    let mut resolved_map: BTreeMap<String, FieldClassificationResult> = BTreeMap::new();

    for field in all_fields {
        let key = field.to_ascii_lowercase();
        let res = if let Some(rule) = catalog_by_name.get(&key) {
            if rule.sensitivity.is_restricted() && rule.retention_days.is_none() {
                violations.push(DataGovernanceViolation {
                    code: "RESTRICTED_FIELD_MISSING_RETENTION".to_string(),
                    target: field.clone(),
                    message: format!(
                        "restricted field '{}' ({:?}) must declare retention_days",
                        field, rule.sensitivity
                    ),
                });
            }
            if matches!(
                rule.sensitivity,
                SensitivityClass::Pii | SensitivityClass::Phi
            ) && !rule.erasure_required
            {
                violations.push(DataGovernanceViolation {
                    code: "PII_PHI_ERASURE_POLICY_REQUIRED".to_string(),
                    target: field.clone(),
                    message: format!(
                        "PII/PHI field '{}' must declare erasure_required = true",
                        field
                    ),
                });
            }
            FieldClassificationResult {
                field_name: field.clone(),
                sensitivity: rule.sensitivity,
                declared_in_catalog: true,
                heuristic_inferred: false,
                retention_days: rule.retention_days,
                erasure_required: rule.erasure_required,
                log_allowed: rule.log_allowed,
            }
        } else if let Some(inferred) = infer_field_name_sensitivity(&field) {
            violations.push(DataGovernanceViolation {
                code: "UNCLASSIFIED_SENSITIVE_FIELD".to_string(),
                target: field.clone(),
                message: format!(
                    "field '{}' matches sensitive class {:?} but is undeclared in data catalog",
                    field, inferred
                ),
            });
            FieldClassificationResult {
                field_name: field.clone(),
                sensitivity: inferred,
                declared_in_catalog: false,
                heuristic_inferred: true,
                retention_days: None,
                erasure_required: false,
                log_allowed: false,
            }
        } else {
            FieldClassificationResult {
                field_name: field.clone(),
                sensitivity: SensitivityClass::Internal,
                declared_in_catalog: false,
                heuristic_inferred: false,
                retention_days: None,
                erasure_required: false,
                log_allowed: true,
            }
        };
        resolved_map.insert(key, res.clone());
        classifications.push(res);
    }

    // Static sink taint and egress allowlist enforcement.
    for sink in sinks {
        if matches!(
            sink.kind,
            SinkKind::Webhook | SinkKind::HttpEgress | SinkKind::ObjectStore
        ) {
            match sink.target_host.as_deref().map(str::trim) {
                Some(host) if !host.is_empty() => {
                    let lower_host = host.to_ascii_lowercase();
                    if !normalized_allowlist.contains(&lower_host) {
                        violations.push(DataGovernanceViolation {
                            code: "UNDECLARED_EGRESS_HOST".to_string(),
                            target: format!("{}:{}", sink.sink_id, host),
                            message: format!(
                                "sink '{}' targets egress host '{}' absent from repo-local allowed_egress_hosts",
                                sink.sink_id, host
                            ),
                        });
                    }
                }
                _ => {
                    violations.push(DataGovernanceViolation {
                        code: "MISSING_EGRESS_HOST".to_string(),
                        target: sink.sink_id.clone(),
                        message: format!(
                            "egress sink '{}' must declare an explicit target_host",
                            sink.sink_id
                        ),
                    });
                }
            }
        }

        if matches!(
            sink.kind,
            SinkKind::Log | SinkKind::Metric | SinkKind::Trace
        ) {
            for field in &sink.emitted_fields {
                let key = field.trim().to_ascii_lowercase();
                if let Some(info) = resolved_map.get(&key)
                    && info.sensitivity.is_restricted()
                    && !info.log_allowed
                {
                    violations.push(DataGovernanceViolation {
                        code: "SENSITIVE_FIELD_LOG_TAINT".to_string(),
                        target: format!("{}:{}", sink.sink_id, field),
                        message: format!(
                            "restricted field '{}' ({:?}) flows into {:?} sink '{}' without log_allowed=true",
                            field, info.sensitivity, sink.kind, sink.sink_id
                        ),
                    });
                }
            }
        }
    }

    let passed = violations.is_empty();
    let digest_payload = serde_json::to_vec(&(&classifications, &violations)).unwrap_or_default();
    let report_digest = sha256_prefixed_bytes(&digest_payload);

    PrivacyMapReport {
        schema_version: PRIVACY_MAP_SCHEMA.to_string(),
        row_sampling_performed: false,
        passed,
        classifications,
        violations,
        report_digest,
        grants_readiness: false,
    }
}

/// 4-state counter honesty taxonomy for lossless exact-integer metering (#2453).
///
/// Unobserved counters are NEVER silently emitted as `0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeteringStatus {
    Measured,
    EmptyDenominator,
    Incomplete,
    Unobserved,
}

/// Vendor-neutral physical/compute resource unit (ZERO currency/pricing units).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceUnit {
    Tokens,
    CpuMillis,
    MemoryMibSeconds,
    WallMillis,
    StorageBytes,
    CiRunnerSeconds,
    FlakeWastedSeconds,
    FocusUsageMicros,
}

/// Commit/IaC correlation anchor for resource metering (#2453).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitCorrelationRef {
    pub commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iac_apply_ref: Option<String>,
}

/// Input counter before normalization. Strictly `u64`/`u128` — ZERO floats!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceCounterInput {
    pub metric_name: String,
    pub unit: ResourceUnit,
    pub status: MeteringStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denominator: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
}

/// Normalized exact-integer counter preserving 4-state honesty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceCounter {
    pub metric_name: String,
    pub unit: ResourceUnit,
    pub status: MeteringStatus,
    /// `None` when `Unobserved`; never fabricated as `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denominator: Option<u64>,
    /// Exact integer `(value * 1000) / denominator` computed ONLY when
    /// `status == Measured` and `denominator > 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_unit_milli: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
}

/// Commit-correlated resource metering report (`decapod.resource-metering.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceMeteringReport {
    pub schema_version: String,
    pub correlation: CommitCorrelationRef,
    pub vendor_neutral: bool,
    pub counters: Vec<ResourceCounter>,
    pub violations: Vec<DataGovernanceViolation>,
    pub report_digest: String,
    pub grants_readiness: bool,
}

/// Normalize and validate commit-correlated exact-integer resource counters.
pub fn build_resource_metering_report(
    correlation: CommitCorrelationRef,
    inputs: &[ResourceCounterInput],
) -> ResourceMeteringReport {
    let mut violations = Vec::new();
    if !model_assets::valid_revision(&correlation.commit_sha) {
        violations.push(DataGovernanceViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            target: correlation.commit_sha.clone(),
            message: "resource metering requires a 40-char lowercase hex commit_sha".to_string(),
        });
    }

    let mut counters = Vec::with_capacity(inputs.len());
    for item in inputs {
        if item.metric_name.trim().is_empty() {
            violations.push(DataGovernanceViolation {
                code: "EMPTY_METRIC_NAME".to_string(),
                target: "metric_name".to_string(),
                message: "resource counter metric_name must not be empty".to_string(),
            });
        }
        let (status, value, per_unit_milli) = match item.status {
            MeteringStatus::Unobserved => {
                if item.value.is_some() {
                    violations.push(DataGovernanceViolation {
                        code: "UNOBSERVED_COUNTER_HAS_VALUE".to_string(),
                        target: item.metric_name.clone(),
                        message: format!(
                            "counter '{}' marked Unobserved MUST NOT carry a numeric value (never silently report 0)",
                            item.metric_name
                        ),
                    });
                }
                (MeteringStatus::Unobserved, None, None)
            }
            MeteringStatus::EmptyDenominator => {
                (MeteringStatus::EmptyDenominator, item.value, None)
            }
            MeteringStatus::Incomplete => (MeteringStatus::Incomplete, item.value, None),
            MeteringStatus::Measured => match item.value {
                None => {
                    violations.push(DataGovernanceViolation {
                        code: "MEASURED_COUNTER_MISSING_VALUE".to_string(),
                        target: item.metric_name.clone(),
                        message: format!(
                            "counter '{}' marked Measured must supply an exact integer value",
                            item.metric_name
                        ),
                    });
                    (MeteringStatus::Unobserved, None, None)
                }
                Some(v) => match item.denominator {
                    Some(0) => (MeteringStatus::EmptyDenominator, Some(v), None),
                    Some(d) => {
                        let per_unit = v.saturating_mul(1_000) / (d as u128);
                        (MeteringStatus::Measured, Some(v), Some(per_unit))
                    }
                    None => (MeteringStatus::Measured, Some(v), None),
                },
            },
        };

        counters.push(ResourceCounter {
            metric_name: item.metric_name.clone(),
            unit: item.unit,
            status,
            value,
            denominator: item.denominator,
            per_unit_milli,
            source_label: item.source_label.clone(),
        });
    }

    let digest_payload = serde_json::to_vec(&(&correlation, &counters)).unwrap_or_default();
    let report_digest = sha256_prefixed_bytes(&digest_payload);

    ResourceMeteringReport {
        schema_version: RESOURCE_METERING_SCHEMA.to_string(),
        correlation,
        vendor_neutral: true,
        counters,
        violations,
        report_digest,
        grants_readiness: false,
    }
}

/// Pluggable vendor-neutral FinOps FOCUS 1.0 / OpenCost usage record.
///
/// Strictly tracks physical usage quantities (`consumed_quantity_micros: u128`);
/// commercial pricing/currency authority is intentionally excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusUsageRecord {
    pub resource_id: String,
    pub service_category: String,
    pub consumed_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_quantity_micros: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denominator: Option<u64>,
    #[serde(default)]
    pub incomplete: bool,
}

/// Ingest a slice of vendor-neutral FOCUS 1.0 / OpenCost usage records into a
/// commit-correlated [`ResourceMeteringReport`].
pub fn ingest_focus_usage_records(
    correlation: CommitCorrelationRef,
    records: &[FocusUsageRecord],
) -> ResourceMeteringReport {
    let inputs: Vec<ResourceCounterInput> = records
        .iter()
        .map(|rec| {
            let status = if rec.consumed_quantity_micros.is_none() {
                MeteringStatus::Unobserved
            } else if rec.incomplete {
                MeteringStatus::Incomplete
            } else if rec.denominator == Some(0) {
                MeteringStatus::EmptyDenominator
            } else {
                MeteringStatus::Measured
            };
            ResourceCounterInput {
                metric_name: format!("focus:{}:{}", rec.service_category, rec.resource_id),
                unit: ResourceUnit::FocusUsageMicros,
                status,
                value: rec.consumed_quantity_micros,
                denominator: rec.denominator,
                source_label: Some(format!("focus-1.0:{}", rec.consumed_unit)),
            }
        })
        .collect();
    build_resource_metering_report(correlation, &inputs)
}

/// Outcome of an exact-integer resource regression comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceRegressionState {
    WithinBudget,
    RegressionDetected,
    Unobserved,
    EmptyDenominator,
    Incomplete,
}

/// Per-metric regression delta in exact integer basis points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceMetricRegression {
    pub metric_name: String,
    pub state: ResourceRegressionState,
    pub base_value: Option<u128>,
    pub candidate_value: Option<u128>,
    pub delta_bps: Option<u64>,
    pub max_regression_bps: u32,
}

/// Commit/IaC-correlated resource regression report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRegressionReport {
    pub schema_version: String,
    pub base_commit_sha: String,
    pub candidate_commit_sha: String,
    pub overall_state: ResourceRegressionState,
    pub metrics: Vec<ResourceMetricRegression>,
    pub grants_readiness: bool,
}

/// Compare candidate vs base [`ResourceMeteringReport`] using exact-integer
/// basis points without collapsing unobserved/empty-denominator metrics to 0.
pub fn check_resource_regression(
    base: &ResourceMeteringReport,
    candidate: &ResourceMeteringReport,
    max_regression_bps: u32,
) -> ResourceRegressionReport {
    let base_map: BTreeMap<&str, &ResourceCounter> = base
        .counters
        .iter()
        .map(|c| (c.metric_name.as_str(), c))
        .collect();
    let cand_map: BTreeMap<&str, &ResourceCounter> = candidate
        .counters
        .iter()
        .map(|c| (c.metric_name.as_str(), c))
        .collect();

    let mut all_names: BTreeSet<&str> = BTreeSet::new();
    all_names.extend(base_map.keys().copied());
    all_names.extend(cand_map.keys().copied());

    let mut metrics = Vec::new();
    let mut has_regression = false;
    let mut has_incomplete = false;
    let mut has_empty_denom = false;
    let mut has_unobserved = false;

    for name in all_names {
        let b = base_map.get(name).copied();
        let c = cand_map.get(name).copied();
        let item = match (b, c) {
            (Some(bc), Some(cc)) => {
                if bc.status == MeteringStatus::Unobserved
                    || cc.status == MeteringStatus::Unobserved
                {
                    has_unobserved = true;
                    ResourceMetricRegression {
                        metric_name: name.to_string(),
                        state: ResourceRegressionState::Unobserved,
                        base_value: bc.value,
                        candidate_value: cc.value,
                        delta_bps: None,
                        max_regression_bps,
                    }
                } else if bc.status == MeteringStatus::EmptyDenominator
                    || cc.status == MeteringStatus::EmptyDenominator
                {
                    has_empty_denom = true;
                    ResourceMetricRegression {
                        metric_name: name.to_string(),
                        state: ResourceRegressionState::EmptyDenominator,
                        base_value: bc.value,
                        candidate_value: cc.value,
                        delta_bps: None,
                        max_regression_bps,
                    }
                } else if bc.status == MeteringStatus::Incomplete
                    || cc.status == MeteringStatus::Incomplete
                {
                    has_incomplete = true;
                    ResourceMetricRegression {
                        metric_name: name.to_string(),
                        state: ResourceRegressionState::Incomplete,
                        base_value: bc.value,
                        candidate_value: cc.value,
                        delta_bps: None,
                        max_regression_bps,
                    }
                } else {
                    let bv = bc.value.unwrap_or(0);
                    let cv = cc.value.unwrap_or(0);
                    let delta_bps = if cv <= bv {
                        Some(0u64)
                    } else {
                        (cv - bv)
                            .saturating_mul(BPS_SCALE)
                            .checked_div(bv)
                            .map(|bps| bps.min(u64::MAX as u128) as u64)
                    };
                    let state = match delta_bps {
                        Some(bps) if bps <= max_regression_bps as u64 => {
                            ResourceRegressionState::WithinBudget
                        }
                        _ => {
                            has_regression = true;
                            ResourceRegressionState::RegressionDetected
                        }
                    };
                    ResourceMetricRegression {
                        metric_name: name.to_string(),
                        state,
                        base_value: Some(bv),
                        candidate_value: Some(cv),
                        delta_bps,
                        max_regression_bps,
                    }
                }
            }
            (Some(bc), None) => {
                has_unobserved = true;
                ResourceMetricRegression {
                    metric_name: name.to_string(),
                    state: ResourceRegressionState::Unobserved,
                    base_value: bc.value,
                    candidate_value: None,
                    delta_bps: None,
                    max_regression_bps,
                }
            }
            (None, Some(cc)) => {
                has_unobserved = true;
                ResourceMetricRegression {
                    metric_name: name.to_string(),
                    state: ResourceRegressionState::Unobserved,
                    base_value: None,
                    candidate_value: cc.value,
                    delta_bps: None,
                    max_regression_bps,
                }
            }
            (None, None) => unreachable!(),
        };
        metrics.push(item);
    }

    let overall_state = if has_regression {
        ResourceRegressionState::RegressionDetected
    } else if has_incomplete {
        ResourceRegressionState::Incomplete
    } else if has_empty_denom {
        ResourceRegressionState::EmptyDenominator
    } else if has_unobserved || metrics.is_empty() {
        ResourceRegressionState::Unobserved
    } else {
        ResourceRegressionState::WithinBudget
    };

    ResourceRegressionReport {
        schema_version: RESOURCE_METERING_SCHEMA.to_string(),
        base_commit_sha: base.correlation.commit_sha.clone(),
        candidate_commit_sha: candidate.correlation.commit_sha.clone(),
        overall_state,
        metrics,
        grants_readiness: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SHA: &str = "7b806557b89a26ab274cddb01d6ccef0ca4f9630";

    #[test]
    fn sql_destructive_diff_fails_closed_without_receipts() {
        let before = "CREATE TABLE users (id BIGINT PRIMARY KEY, email TEXT);";
        let after = "CREATE TABLE users (id BIGINT PRIMARY KEY, email TEXT); ALTER TABLE users DROP COLUMN email;";
        let report = classify_schema_diff(
            SchemaFormat::Sql,
            before,
            after,
            &SchemaGateEvidence::default(),
        );
        assert_eq!(report.compat_class, SchemaCompatClass::BreakingWireOrLock);
        assert_eq!(
            report.severity,
            SchemaEvolutionSeverity::DestructiveDataLoss
        );
        assert!(!report.gate_admitted);
        assert_eq!(report.missing_obligations.len(), 3);
    }

    #[test]
    fn protobuf_wire_type_change_detected_as_breaking() {
        let before = "message Event { string id = 1; int64 count = 2; }";
        let after = "message Event { string id = 1; string count = 2; }";
        let report = classify_schema_diff(
            SchemaFormat::Protobuf,
            before,
            after,
            &SchemaGateEvidence::default(),
        );
        assert_eq!(report.compat_class, SchemaCompatClass::BreakingWireOrLock);
        assert!(!report.gate_admitted);
    }

    #[test]
    fn data_governance_enforces_zero_row_sampling_and_sink_taint() {
        let policy = DataGovernancePolicy {
            zero_row_sampling: true,
            fields: vec![CatalogFieldRule {
                field_name: "user_email".to_string(),
                sensitivity: SensitivityClass::Pii,
                retention_days: Some(90),
                erasure_required: true,
                log_allowed: false,
            }],
            allowed_egress_hosts: vec!["api.example.org".to_string()],
        };
        let sinks = vec![
            SinkBinding {
                sink_id: "app-stdout".to_string(),
                kind: SinkKind::Log,
                target_host: None,
                emitted_fields: vec!["user_email".to_string()],
            },
            SinkBinding {
                sink_id: "telemetry-webhook".to_string(),
                kind: SinkKind::Webhook,
                target_host: Some("evil.example.net".to_string()),
                emitted_fields: vec![],
            },
        ];
        let report = audit_data_governance(&policy, &["user_email".to_string()], &sinks);
        assert!(!report.row_sampling_performed);
        assert!(!report.passed);
        assert!(
            report
                .violations
                .iter()
                .any(|v| v.code == "SENSITIVE_FIELD_LOG_TAINT")
        );
        assert!(
            report
                .violations
                .iter()
                .any(|v| v.code == "UNDECLARED_EGRESS_HOST")
        );
    }

    #[test]
    fn metering_preserves_unobserved_and_empty_denominator_honestly() {
        let report = build_resource_metering_report(
            CommitCorrelationRef {
                commit_sha: SAMPLE_SHA.to_string(),
                branch: Some("agent/test/w5".to_string()),
                tag: None,
                iac_apply_ref: None,
            },
            &[
                ResourceCounterInput {
                    metric_name: "ci_runner_seconds".to_string(),
                    unit: ResourceUnit::CiRunnerSeconds,
                    status: MeteringStatus::Unobserved,
                    value: None,
                    denominator: None,
                    source_label: None,
                },
                ResourceCounterInput {
                    metric_name: "tokens_per_task".to_string(),
                    unit: ResourceUnit::Tokens,
                    status: MeteringStatus::Measured,
                    value: Some(12_000),
                    denominator: Some(0),
                    source_label: None,
                },
            ],
        );
        assert!(report.violations.is_empty());
        assert_eq!(report.counters[0].status, MeteringStatus::Unobserved);
        assert_eq!(report.counters[0].value, None);
        assert_eq!(report.counters[1].status, MeteringStatus::EmptyDenominator);
        assert_eq!(report.counters[1].per_unit_milli, None);
    }
}
