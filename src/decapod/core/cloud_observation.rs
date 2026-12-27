//! Generic admitted revision-bound observation publication seam and durable
//! post-merge lifecycle obligations (`DecapodLabs/decapod#2405`).
//!
//! Responsibilities:
//! - Define opt-in repository configuration (`[repo.observation_publication]`)
//!   with strict Local zero-egress isolation and Cloud fail-closed semantics.
//! - Parse and locally validate opaque, bounded, schema-versioned observation
//!   bundles (`<= 256 KiB` per unit, 40-hex commit/tree/predecessor identity,
//!   canonical SHA-256 digest integrity, streaming base-overview ordering).
//! - Persist a durable, revision-bound obligation and receipt ledger
//!   (`required -> pending -> attempted -> verified | failed | unknown | recovered`)
//!   under `.decapod/data/maintenance/observation-obligations.json`.
//! - Execute publication and strictly read-only independent readback through
//!   an authenticated control transport (`DactylObservationTransport` over
//!   Dactyl `CloudConnector` with DPoP + `OperationAttempt`, or injected test
//!   transport), never fabricating readback or falling back to local SQLite.
//! - Enforce workspace-retirement evidence preservation (`#2168`) and bounded
//!   chronological foreground recovery across context resets and fresh processes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use sha2::{Digest, Sha256};

use crate::core::bounded_process::BoundedCommand;
use crate::core::error::DecapodError;
use crate::core::repo_identity::RepositoryIdentity;

pub const OBSERVATION_OBLIGATION_SCHEMA_VERSION: &str = "decapod.observation.obligations.v1";
pub const OBSERVATION_PUBLISH_REPORT_SCHEMA_VERSION: &str = "decapod.cloud.projection.publish.v1";
pub const OBSERVATION_STATUS_REPORT_SCHEMA_VERSION: &str = "decapod.cloud.projection.status.v1";
pub const OBSERVATION_RECOVER_REPORT_SCHEMA_VERSION: &str = "decapod.cloud.projection.recover.v1";
pub const OBSERVATION_READBACK_REPORT_SCHEMA_VERSION: &str = "decapod.cloud.projection.readback.v1";

pub const DEFAULT_OBSERVATION_BUNDLE_SCHEMA: &str = "darkmatter.structural_projection.bundle.v1";
pub const DEFAULT_OBSERVATION_UNIT_SCHEMA: &str = "darkmatter.structural_projection.v1";
pub const DEFAULT_OBSERVATION_COVERAGE_SCOPE: &str = "first_parent";
pub const DEFAULT_OBSERVATION_PUBLISH_RPC: &str = "propodus_structural_projection_publish_v1";
pub const DEFAULT_OBSERVATION_READ_RPC: &str = "propodus_structural_projection_read_v1";

pub const MAX_OBSERVATION_UNIT_PAYLOAD_BYTES: usize = 262_144;
pub const MAX_OBSERVATION_COMPLETENESS_BYTES: usize = 4_096;
pub const MAX_OBSERVATION_UNITS_PER_BUNDLE: usize = 512;
pub const MAX_RECOVERY_REVISIONS_CEILING: usize = 200;
const PRODUCER_TIMEOUT: Duration = Duration::from_secs(120);
const GIT_TIMEOUT: Duration = Duration::from_secs(15);

fn default_observation_rev_flag() -> Option<String> {
    Some("-rev".to_string())
}

fn default_observation_bundle_schema() -> String {
    DEFAULT_OBSERVATION_BUNDLE_SCHEMA.to_string()
}

fn default_observation_coverage_scope() -> String {
    DEFAULT_OBSERVATION_COVERAGE_SCOPE.to_string()
}

fn default_observation_publish_rpc() -> String {
    DEFAULT_OBSERVATION_PUBLISH_RPC.to_string()
}

fn default_observation_read_rpc() -> String {
    DEFAULT_OBSERVATION_READ_RPC.to_string()
}

fn default_max_recovery_revisions() -> usize {
    16
}

/// Opt-in repository configuration (`[repo.observation_publication]`) enabling
/// durable, recoverable revision-bound observation publication for Cloud repos.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservationPublicationConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Optional bounded foreground producer command invoked during automatic
    /// recovery or `--rev` publication (e.g., `["darkmatter", "-repo", ".", "-export-projection"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub producer_command: Vec<String>,
    /// Flag appended with `<commit_sha>` when invoking `producer_command` for
    /// a specific accepted revision (defaults to `Some("-rev")`).
    #[serde(
        default = "default_observation_rev_flag",
        skip_serializing_if = "Option::is_none"
    )]
    pub producer_rev_flag: Option<String>,
    /// Expected observation bundle schema version.
    #[serde(default = "default_observation_bundle_schema")]
    pub schema_version: String,
    /// Declared Git traversal scope (`first_parent` or `reachable_dag`).
    #[serde(default = "default_observation_coverage_scope")]
    pub coverage_scope: String,
    /// Authorized control RPC function name for unit publication.
    #[serde(default = "default_observation_publish_rpc")]
    pub publish_rpc: String,
    /// Authorized control RPC function name for independent readback.
    #[serde(default = "default_observation_read_rpc")]
    pub read_rpc: String,
    /// Bounded maximum number of revisions recovered in a single foreground pass.
    #[serde(default = "default_max_recovery_revisions")]
    pub max_recovery_revisions: usize,
}

impl Default for ObservationPublicationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            producer_command: Vec::new(),
            producer_rev_flag: default_observation_rev_flag(),
            schema_version: default_observation_bundle_schema(),
            coverage_scope: default_observation_coverage_scope(),
            publish_rpc: default_observation_publish_rpc(),
            read_rpc: default_observation_read_rpc(),
            max_recovery_revisions: default_max_recovery_revisions(),
        }
    }
}

impl ObservationPublicationConfig {
    pub fn bounded_recovery_limit(&self) -> usize {
        self.max_recovery_revisions
            .clamp(1, MAX_RECOVERY_REVISIONS_CEILING)
    }
}

/// Lifecycle state of a durable revision-bound observation obligation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationObligationState {
    Required,
    Pending,
    Attempted,
    Verified,
    Failed,
    Unknown,
    Recovered,
}

impl ObservationObligationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Pending => "pending",
            Self::Attempted => "attempted",
            Self::Verified => "verified",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Recovered => "recovered",
        }
    }

    pub fn is_satisfied(self) -> bool {
        matches!(self, Self::Verified | Self::Recovered)
    }
}

/// Independent server readback disposition for a published observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ObservationReadbackStatus {
    #[default]
    NotChecked,
    Verified,
    UnsupportedByService,
    Mismatch,
    NotFound,
}

impl ObservationReadbackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotChecked => "not_checked",
            Self::Verified => "verified",
            Self::UnsupportedByService => "unsupported_by_service",
            Self::Mismatch => "mismatch",
            Self::NotFound => "not_found",
        }
    }
}

/// Input wire shape for a single bounded observation unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationUnitInput {
    pub schema_version: String,
    pub unit_kind: String,
    pub commit_sha: String,
    pub tree_sha: String,
    #[serde(default)]
    pub predecessor_sha: Option<String>,
    pub unit_key: String,
    pub producer_version: String,
    pub layout_revision: String,
    pub content_digest: String,
    pub payload: JsonValue,
    #[serde(default)]
    pub completeness: Option<JsonValue>,
}

/// Input wire shape for an ordered revision observation bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationBundleInput {
    pub schema_version: String,
    pub commit_sha: String,
    pub tree_sha: String,
    #[serde(default)]
    pub predecessor_sha: Option<String>,
    pub producer_version: String,
    pub layout_revision: String,
    #[serde(default)]
    pub coverage_scope: Option<String>,
    pub units: Vec<ObservationUnitInput>,
}

/// Durable per-unit receipt recorded in the obligation ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationUnitReceiptRecord {
    pub unit_kind: String,
    pub unit_key: String,
    pub content_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_digest: Option<String>,
    pub outcome: String,
    pub payload_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub readback_verified: bool,
}

/// Durable revision-bound publication obligation record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationObligation {
    pub obligation_id: String,
    pub repository_id: String,
    pub accepted_ref: String,
    pub commit_sha: String,
    pub tree_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predecessor_sha: Option<String>,
    pub coverage_scope: String,
    pub schema_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_digest: Option<String>,
    pub state: ObservationObligationState,
    pub attempt_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_disposition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_detail: Option<String>,
    #[serde(default)]
    pub readback_status: ObservationReadbackStatus,
    #[serde(default)]
    pub unit_receipts: Vec<ObservationUnitReceiptRecord>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
}

/// Durable repository-scoped ledger separating observed accepted source head
/// from last independently verified structural observation publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationObligationLedger {
    pub schema_version: String,
    pub repository_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_source_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified_commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified_tree_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified_at: Option<String>,
    #[serde(default)]
    pub obligations: BTreeMap<String, ObservationObligation>,
}

impl ObservationObligationLedger {
    pub fn new(repository_id: impl Into<String>) -> Self {
        Self {
            schema_version: OBSERVATION_OBLIGATION_SCHEMA_VERSION.to_string(),
            repository_id: repository_id.into(),
            observed_source_ref: None,
            observed_source_head: None,
            observed_source_at: None,
            last_verified_commit_sha: None,
            last_verified_tree_sha: None,
            last_verified_at: None,
            obligations: BTreeMap::new(),
        }
    }

    pub fn ledger_path(decapod_root: &Path) -> PathBuf {
        decapod_root
            .join("data")
            .join("maintenance")
            .join("observation-obligations.json")
    }

    pub fn load_or_default(decapod_root: &Path, repository_id: &str) -> Result<Self, DecapodError> {
        let path = Self::ledger_path(decapod_root);
        if !path.exists() {
            return Ok(Self::new(repository_id));
        }
        let raw = std::fs::read_to_string(&path).map_err(DecapodError::IoError)?;
        let mut ledger: Self = serde_json::from_str(&raw).map_err(|err| {
            DecapodError::ValidationError(format!(
                "OBSERVATION_LEDGER_CORRUPT: failed to parse {}: {err}",
                path.display()
            ))
        })?;
        if ledger.repository_id.trim().is_empty() {
            ledger.repository_id = repository_id.to_string();
        }
        Ok(ledger)
    }

    pub fn save_atomic(&self, decapod_root: &Path) -> Result<PathBuf, DecapodError> {
        let path = Self::ledger_path(decapod_root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let encoded = serde_json::to_string_pretty(self).map_err(|err| {
            DecapodError::ValidationError(format!("failed to serialize observation ledger: {err}"))
        })?;
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        std::fs::write(&tmp, encoded.as_bytes()).map_err(DecapodError::IoError)?;
        std::fs::rename(&tmp, &path).map_err(DecapodError::IoError)?;
        Ok(path)
    }

    /// Record an observed accepted source revision as a durable obligation if
    /// not already satisfied. Never overwrites a previously `Verified` or
    /// `Recovered` obligation for the same commit/tree.
    #[allow(clippy::too_many_arguments)]
    pub fn record_required_revision(
        &mut self,
        accepted_ref: &str,
        commit_sha: &str,
        tree_sha: &str,
        predecessor_sha: Option<&str>,
        coverage_scope: &str,
        schema_version: &str,
        now_utc: &str,
    ) -> ObservationObligation {
        let commit_l = commit_sha.trim().to_ascii_lowercase();
        let tree_l = tree_sha.trim().to_ascii_lowercase();
        let pred_l = predecessor_sha.map(|p| p.trim().to_ascii_lowercase());

        self.observed_source_ref = Some(accepted_ref.to_string());
        self.observed_source_head = Some(commit_l.clone());
        self.observed_source_at = Some(now_utc.to_string());

        if let Some(existing) = self.obligations.get_mut(&commit_l) {
            if existing.state.is_satisfied() && existing.tree_sha == tree_l {
                return existing.clone();
            }
            existing.accepted_ref = accepted_ref.to_string();
            existing.tree_sha = tree_l;
            existing.predecessor_sha = pred_l;
            existing.updated_at = now_utc.to_string();
            return existing.clone();
        }

        let obligation = ObservationObligation {
            obligation_id: format!("obs:{commit_l}"),
            repository_id: self.repository_id.clone(),
            accepted_ref: accepted_ref.to_string(),
            commit_sha: commit_l.clone(),
            tree_sha: tree_l,
            predecessor_sha: pred_l,
            coverage_scope: coverage_scope.to_string(),
            schema_version: schema_version.to_string(),
            producer_version: None,
            bundle_digest: None,
            state: ObservationObligationState::Required,
            attempt_count: 0,
            last_attempt_id: None,
            last_disposition: None,
            last_error_code: None,
            last_error_detail: None,
            readback_status: ObservationReadbackStatus::NotChecked,
            unit_receipts: Vec::new(),
            created_at: now_utc.to_string(),
            updated_at: now_utc.to_string(),
            verified_at: None,
        };
        self.obligations.insert(commit_l, obligation.clone());
        obligation
    }

    pub fn pending_obligations_chronological(&self) -> Vec<ObservationObligation> {
        let mut pending: Vec<ObservationObligation> = self
            .obligations
            .values()
            .filter(|o| !o.state.is_satisfied())
            .cloned()
            .collect();
        pending.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.commit_sha.cmp(&b.commit_sha))
        });
        pending
    }
}

/// Outcome of publishing one unit through an [`ObservationControlTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportPublishOutcome {
    Published(ObservationUnitReceiptRecord),
    AcceptedReplay(ObservationUnitReceiptRecord),
    Conflict {
        code: String,
        detail: String,
    },
    Denied {
        code: String,
        detail: String,
    },
    Retryable {
        code: String,
        detail: String,
    },
    Unavailable {
        code: String,
        detail: String,
    },
    Unknown {
        code: String,
        attempt_id: String,
        detail: String,
    },
}

/// Outcome of an independent read-only unit readback check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportReadbackOutcome {
    Verified {
        commit_sha: String,
        tree_sha: String,
        unit_kind: String,
        unit_key: String,
        content_digest: String,
    },
    NotFound,
    UnsupportedByService {
        code: String,
        detail: String,
    },
    Mismatch {
        detail: String,
    },
    Denied {
        code: String,
        detail: String,
    },
    Unavailable {
        code: String,
        detail: String,
    },
}

/// Abstract authenticated observation transport seam so Decapod lifecycle logic
/// is testable deterministically with fault injection and zero external servers.
pub trait ObservationControlTransport {
    fn publish_unit(
        &self,
        publish_rpc: &str,
        project_id: &str,
        unit: &ObservationUnitInput,
        attempt_id: &str,
    ) -> TransportPublishOutcome;

    #[allow(clippy::too_many_arguments)]
    fn readback_unit(
        &self,
        read_rpc: &str,
        project_id: &str,
        unit_kind: &str,
        commit_sha: &str,
        tree_sha: &str,
        unit_key: &str,
        expected_digest: &str,
    ) -> TransportReadbackOutcome;

    fn read_latest(
        &self,
        read_rpc: &str,
        project_id: &str,
        revisions_cursor: Option<&str>,
        revisions_limit: Option<u32>,
    ) -> Result<JsonValue, DecapodError>;
}

/// Live Dactyl-backed observation transport reusing Decapod's existing
/// `CloudConnector` + DPoP + `OperationAttempt` session boundary.
#[cfg(feature = "supabase-cloud")]
pub struct DactylObservationTransport {
    connector: memoria_core::data_handler::CloudConnector,
    bearer: String,
}

#[cfg(feature = "supabase-cloud")]
impl DactylObservationTransport {
    pub fn from_context(
        project_root: &Path,
        identity: &RepositoryIdentity,
    ) -> Result<(Self, RepositoryIdentity), DecapodError> {
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(project_root, identity)?;
        Ok((Self { connector, bearer }, routed))
    }

    fn control_budget() -> memoria_core::data_handler::ResourceBudget {
        crate::core::cloud_client::cloud_read_retry_budget()
    }
}

#[cfg(feature = "supabase-cloud")]
impl ObservationControlTransport for DactylObservationTransport {
    fn publish_unit(
        &self,
        publish_rpc: &str,
        project_id: &str,
        unit: &ObservationUnitInput,
        attempt_id: &str,
    ) -> TransportPublishOutcome {
        let body = build_unit_publish_body(project_id, unit);
        let req_digest = match canonical_json_sha256(&body) {
            Ok(d) => d,
            Err(err) => {
                return TransportPublishOutcome::Denied {
                    code: "invalid_request".to_string(),
                    detail: err.to_string(),
                };
            }
        };
        let attempt = match memoria_core::data_handler::OperationAttempt::new(attempt_id)
            .and_then(|a| a.with_request_digest(&req_digest))
        {
            Ok(a) => a,
            Err(err) => {
                return TransportPublishOutcome::Denied {
                    code: "invalid_request".to_string(),
                    detail: err.to_string(),
                };
            }
        };
        let mut metadata = memoria_core::data_handler::CloudResponseMetadata::default();
        match self.connector.control_request_with_attempt(
            publish_rpc,
            &body,
            Some(&self.bearer),
            None,
            memoria_core::data_handler::OperationKind::Write,
            Self::control_budget(),
            &attempt,
            &mut metadata,
        ) {
            Ok(raw) => parse_and_verify_publish_receipt(project_id, unit, &raw, attempt_id),
            Err(err) => classify_dactyl_publish_error(&err, attempt_id, &metadata),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn readback_unit(
        &self,
        read_rpc: &str,
        project_id: &str,
        unit_kind: &str,
        commit_sha: &str,
        tree_sha: &str,
        unit_key: &str,
        expected_digest: &str,
    ) -> TransportReadbackOutcome {
        let body = json!({
            "version": 1,
            "project_id": project_id,
            "action": "unit",
            "unit_kind": unit_kind,
            "commit_sha": commit_sha.to_ascii_lowercase(),
            "unit_key": unit_key,
            "expected_tree_sha": tree_sha.to_ascii_lowercase(),
        });
        let mut metadata = memoria_core::data_handler::CloudResponseMetadata::default();
        match self.connector.control_request_with_metadata(
            read_rpc,
            &body,
            Some(&self.bearer),
            None,
            memoria_core::data_handler::OperationKind::Read,
            Self::control_budget(),
            &mut metadata,
        ) {
            Ok(raw) => verify_unit_readback_response(
                &raw,
                unit_kind,
                commit_sha,
                tree_sha,
                unit_key,
                expected_digest,
            ),
            Err(err) => classify_dactyl_readback_error(&err, &metadata),
        }
    }

    fn read_latest(
        &self,
        read_rpc: &str,
        project_id: &str,
        revisions_cursor: Option<&str>,
        revisions_limit: Option<u32>,
    ) -> Result<JsonValue, DecapodError> {
        let mut body = serde_json::Map::new();
        body.insert("version".to_string(), json!(1));
        body.insert("project_id".to_string(), json!(project_id));
        body.insert("action".to_string(), json!("latest"));
        if let Some(cursor) = revisions_cursor {
            body.insert("revisions_cursor".to_string(), json!(cursor));
        }
        if let Some(limit) = revisions_limit {
            body.insert("revisions_limit".to_string(), json!(limit));
        }
        let mut metadata = memoria_core::data_handler::CloudResponseMetadata::default();
        self.connector
            .control_request_with_metadata(
                read_rpc,
                &JsonValue::Object(body),
                Some(&self.bearer),
                None,
                memoria_core::data_handler::OperationKind::Read,
                Self::control_budget(),
                &mut metadata,
            )
            .map_err(|err| {
                crate::core::cloud_client::transport_error_for_read(err, Some(project_id))
            })
    }
}

pub fn build_unit_publish_body(project_id: &str, unit: &ObservationUnitInput) -> JsonValue {
    let mut map = serde_json::Map::new();
    map.insert("version".to_string(), json!(1));
    map.insert("action".to_string(), json!("publish"));
    map.insert("project_id".to_string(), json!(project_id.trim()));
    map.insert(
        "schema_version".to_string(),
        json!(unit.schema_version.trim()),
    );
    map.insert("unit_kind".to_string(), json!(unit.unit_kind.trim()));
    map.insert(
        "commit_sha".to_string(),
        json!(unit.commit_sha.trim().to_ascii_lowercase()),
    );
    map.insert(
        "tree_sha".to_string(),
        json!(unit.tree_sha.trim().to_ascii_lowercase()),
    );
    if let Some(pred) = &unit.predecessor_sha {
        map.insert(
            "predecessor_sha".to_string(),
            json!(pred.trim().to_ascii_lowercase()),
        );
    } else {
        map.insert("predecessor_sha".to_string(), JsonValue::Null);
    }
    map.insert("unit_key".to_string(), json!(unit.unit_key.trim()));
    map.insert(
        "producer_version".to_string(),
        json!(unit.producer_version.trim()),
    );
    map.insert(
        "layout_revision".to_string(),
        json!(unit.layout_revision.trim()),
    );
    map.insert(
        "content_digest".to_string(),
        json!(unit.content_digest.trim().to_ascii_lowercase()),
    );
    map.insert("payload".to_string(), unit.payload.clone());
    if let Some(comp) = &unit.completeness {
        map.insert("completeness".to_string(), comp.clone());
    }
    JsonValue::Object(map)
}

pub fn parse_and_verify_publish_receipt(
    project_id: &str,
    unit: &ObservationUnitInput,
    raw: &JsonValue,
    attempt_id: &str,
) -> TransportPublishOutcome {
    let Some(obj) = raw.as_object() else {
        return TransportPublishOutcome::Unknown {
            code: "invalid_observation_receipt".to_string(),
            attempt_id: attempt_id.to_string(),
            detail: "observation publish response was not a JSON object".to_string(),
        };
    };
    let status = obj.get("status").and_then(JsonValue::as_str).unwrap_or("");
    let outcome = obj.get("outcome").and_then(JsonValue::as_str).unwrap_or("");
    if status != "ok" {
        return TransportPublishOutcome::Unknown {
            code: "invalid_observation_receipt".to_string(),
            attempt_id: attempt_id.to_string(),
            detail: format!("unexpected publish receipt status '{status}'"),
        };
    }
    let resp_project = obj
        .get("project_id")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let resp_commit = obj
        .get("commit_sha")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let resp_tree = obj
        .get("tree_sha")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let resp_kind = obj
        .get("unit_kind")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let resp_key = obj
        .get("unit_key")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let resp_digest = obj
        .get("content_digest")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    if resp_commit != unit.commit_sha.trim().to_ascii_lowercase()
        || resp_tree != unit.tree_sha.trim().to_ascii_lowercase()
        || resp_kind != unit.unit_kind.trim()
        || resp_key != unit.unit_key.trim()
        || resp_digest != unit.content_digest.trim().to_ascii_lowercase()
        || resp_project.is_empty()
    {
        return TransportPublishOutcome::Unknown {
            code: "outcome_integrity_failed".to_string(),
            attempt_id: attempt_id.to_string(),
            detail: format!(
                "publish receipt subject/digest mismatch for project={} unit={}:{}",
                project_id, unit.unit_kind, unit.unit_key
            ),
        };
    }

    let rec = ObservationUnitReceiptRecord {
        unit_kind: resp_kind.to_string(),
        unit_key: resp_key.to_string(),
        content_digest: resp_digest,
        canonical_digest: obj
            .get("canonical_digest")
            .and_then(JsonValue::as_str)
            .map(|s| s.to_ascii_lowercase()),
        outcome: outcome.to_string(),
        payload_bytes: obj
            .get("payload_bytes")
            .and_then(JsonValue::as_u64)
            .unwrap_or(0),
        published_at: obj
            .get("published_at")
            .and_then(JsonValue::as_str)
            .map(str::to_string),
        readback_verified: false,
    };

    match outcome {
        "published" => TransportPublishOutcome::Published(rec),
        "duplicate_idempotent" | "accepted_replay" | "replayed" => {
            TransportPublishOutcome::AcceptedReplay(rec)
        }
        _ => TransportPublishOutcome::Unknown {
            code: "invalid_observation_receipt".to_string(),
            attempt_id: attempt_id.to_string(),
            detail: format!("unrecognized publish receipt outcome '{outcome}'"),
        },
    }
}

pub fn verify_unit_readback_response(
    raw: &JsonValue,
    unit_kind: &str,
    commit_sha: &str,
    tree_sha: &str,
    unit_key: &str,
    expected_digest: &str,
) -> TransportReadbackOutcome {
    let Some(obj) = raw.as_object() else {
        return TransportReadbackOutcome::Mismatch {
            detail: "readback response was not a JSON object".to_string(),
        };
    };
    let status = obj.get("status").and_then(JsonValue::as_str).unwrap_or("");
    if status != "ok" {
        return TransportReadbackOutcome::Mismatch {
            detail: format!("unexpected readback status '{status}'"),
        };
    }
    let got_kind = obj
        .get("unit_kind")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let got_commit = obj
        .get("commit_sha")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let got_tree = obj
        .get("tree_sha")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let got_key = obj
        .get("unit_key")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let got_digest = obj
        .get("content_digest")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    if got_kind != unit_kind
        || got_commit != commit_sha.to_ascii_lowercase()
        || got_tree != tree_sha.to_ascii_lowercase()
        || got_key != unit_key
        || got_digest != expected_digest.to_ascii_lowercase()
    {
        return TransportReadbackOutcome::Mismatch {
            detail: format!(
                "readback mismatch for {unit_kind}:{unit_key}@{commit_sha} (expected digest {expected_digest}, got {got_digest})"
            ),
        };
    }
    TransportReadbackOutcome::Verified {
        commit_sha: got_commit,
        tree_sha: got_tree,
        unit_kind: got_kind.to_string(),
        unit_key: got_key.to_string(),
        content_digest: got_digest,
    }
}

#[cfg(feature = "supabase-cloud")]
fn classify_dactyl_publish_error(
    err: &memoria_core::data_handler::DactylError,
    attempt_id: &str,
    metadata: &memoria_core::data_handler::CloudResponseMetadata,
) -> TransportPublishOutcome {
    use memoria_core::data_handler::{
        AdapterErrorKind, MutationOutcome, OperationKind, ServiceOutcomeClass,
    };
    let disp = err.operational_disposition_with_context(OperationKind::Write, None, Some(metadata));
    let code = disp
        .code()
        .or_else(|| err.adapter_code())
        .unwrap_or("observation_publish_error")
        .to_string();
    let detail = err.to_string();

    if code == "outcome_unknown"
        || disp.outcome_class() == ServiceOutcomeClass::UncertainOutcome
        || disp.mutation_outcome() == Some(MutationOutcome::Uncertain)
    {
        return TransportPublishOutcome::Unknown {
            code,
            attempt_id: attempt_id.to_string(),
            detail,
        };
    }
    if matches!(
        code.as_str(),
        "projection_conflict"
            | "projection_base_missing"
            | "projection_generation_mismatch"
            | "revision_conflict"
            | "version_conflict"
    ) || matches!(
        disp.error_kind(),
        Some(AdapterErrorKind::Conflict | AdapterErrorKind::VersionConflict)
    ) {
        return TransportPublishOutcome::Conflict { code, detail };
    }
    if matches!(
        disp.error_kind(),
        Some(
            AdapterErrorKind::Authentication
                | AdapterErrorKind::Authorization
                | AdapterErrorKind::Quota
                | AdapterErrorKind::Capability
                | AdapterErrorKind::InvalidOperation
                | AdapterErrorKind::Value
        )
    ) || disp.outcome_class() == ServiceOutcomeClass::DeniedOrCapacityLimited
    {
        return TransportPublishOutcome::Denied { code, detail };
    }
    if disp.outcome_class() == ServiceOutcomeClass::TransientUnavailable
        && disp.mutation_outcome() == Some(MutationOutcome::NotAttempted)
    {
        return TransportPublishOutcome::Unavailable { code, detail };
    }
    TransportPublishOutcome::Unknown {
        code,
        attempt_id: attempt_id.to_string(),
        detail,
    }
}

#[cfg(feature = "supabase-cloud")]
fn classify_dactyl_readback_error(
    err: &memoria_core::data_handler::DactylError,
    metadata: &memoria_core::data_handler::CloudResponseMetadata,
) -> TransportReadbackOutcome {
    use memoria_core::data_handler::{AdapterErrorKind, OperationKind};
    let disp = err.operational_disposition_with_context(OperationKind::Read, None, Some(metadata));
    let code = disp
        .code()
        .or_else(|| err.adapter_code())
        .unwrap_or("readback_error")
        .to_string();
    let detail = err.to_string();
    if code == "projection_unit_not_found"
        || code == "not_found"
        || disp.error_kind() == Some(AdapterErrorKind::NotFound)
    {
        return TransportReadbackOutcome::NotFound;
    }
    if matches!(
        code.as_str(),
        "unsupported_rpc" | "capability_unsupported" | "invalid_request"
    ) || disp.error_kind() == Some(AdapterErrorKind::Capability)
    {
        return TransportReadbackOutcome::UnsupportedByService { code, detail };
    }
    if matches!(
        disp.error_kind(),
        Some(AdapterErrorKind::Authentication | AdapterErrorKind::Authorization)
    ) {
        return TransportReadbackOutcome::Denied { code, detail };
    }
    TransportReadbackOutcome::Unavailable { code, detail }
}

/// Parse an observation bundle (or single unit) from raw UTF-8 JSON bytes and
/// validate every structural, ordering, digest, and size invariant locally.
pub fn parse_and_validate_bundle(
    raw_json: &str,
    declared_scope: Option<&str>,
) -> Result<(ObservationBundleInput, String), DecapodError> {
    let value: JsonValue = serde_json::from_str(raw_json).map_err(|err| {
        DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: invalid JSON input: {err}"
        ))
    })?;
    let schema = value
        .get("schema_version")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let mut bundle = if schema == DEFAULT_OBSERVATION_BUNDLE_SCHEMA {
        serde_json::from_value::<ObservationBundleInput>(value).map_err(|err| {
            DecapodError::ValidationError(format!(
                "OBSERVATION_BUNDLE_INVALID: failed to decode observation bundle: {err}"
            ))
        })?
    } else if schema == DEFAULT_OBSERVATION_UNIT_SCHEMA {
        let unit: ObservationUnitInput = serde_json::from_value(value).map_err(|err| {
            DecapodError::ValidationError(format!(
                "OBSERVATION_BUNDLE_INVALID: failed to decode single observation unit: {err}"
            ))
        })?;
        ObservationBundleInput {
            schema_version: DEFAULT_OBSERVATION_BUNDLE_SCHEMA.to_string(),
            commit_sha: unit.commit_sha.clone(),
            tree_sha: unit.tree_sha.clone(),
            predecessor_sha: unit.predecessor_sha.clone(),
            producer_version: unit.producer_version.clone(),
            layout_revision: unit.layout_revision.clone(),
            coverage_scope: declared_scope.map(str::to_string),
            units: vec![unit],
        }
    } else {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_SCHEMA_UNSUPPORTED: unsupported observation schema_version '{schema}'"
        )));
    };

    if let Some(scope) = declared_scope {
        bundle.coverage_scope = Some(scope.to_string());
    } else if bundle.coverage_scope.is_none() {
        bundle.coverage_scope = Some(DEFAULT_OBSERVATION_COVERAGE_SCOPE.to_string());
    }

    validate_bundle(&bundle)?;
    let bundle_digest = compute_bundle_digest(&bundle)?;
    Ok((bundle, bundle_digest))
}

pub fn validate_bundle(bundle: &ObservationBundleInput) -> Result<(), DecapodError> {
    if !is_sha40(&bundle.commit_sha) {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_BUNDLE_INVALID: bundle commit_sha must be 40-char hex".to_string(),
        ));
    }
    if !is_sha40(&bundle.tree_sha) {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_BUNDLE_INVALID: bundle tree_sha must be 40-char hex".to_string(),
        ));
    }
    if let Some(pred) = bundle.predecessor_sha.as_deref()
        && (!is_sha40(pred) || pred.eq_ignore_ascii_case(&bundle.commit_sha))
    {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_BUNDLE_INVALID: invalid bundle predecessor_sha".to_string(),
        ));
    }
    if bundle.units.is_empty() {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_BUNDLE_INVALID: bundle must contain at least one unit".to_string(),
        ));
    }
    if bundle.units.len() > MAX_OBSERVATION_UNITS_PER_BUNDLE {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_TOO_LARGE: {} units exceeds maximum {}",
            bundle.units.len(),
            MAX_OBSERVATION_UNITS_PER_BUNDLE
        )));
    }
    if bundle.units[0].unit_kind != "overview" {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_BUNDLE_INVALID: first unit must be unit_kind='overview' to preserve streaming base invariant".to_string(),
        ));
    }

    let bundle_commit = bundle.commit_sha.trim().to_ascii_lowercase();
    let bundle_tree = bundle.tree_sha.trim().to_ascii_lowercase();
    for (idx, unit) in bundle.units.iter().enumerate() {
        validate_unit(unit, idx, &bundle_commit, &bundle_tree)?;
    }
    Ok(())
}

fn validate_unit(
    unit: &ObservationUnitInput,
    idx: usize,
    bundle_commit: &str,
    bundle_tree: &str,
) -> Result<(), DecapodError> {
    if !matches!(unit.unit_kind.as_str(), "overview" | "delta" | "component") {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] unsupported unit_kind '{}'",
            unit.unit_kind
        )));
    }
    if unit.unit_kind == "overview" && unit.unit_key != "overview" {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] overview unit must have unit_key='overview'"
        )));
    }
    if unit.unit_key.is_empty()
        || unit.unit_key.len() > 256
        || unit
            .unit_key
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b.is_ascii_whitespace())
    {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] invalid unit_key '{}'",
            unit.unit_key
        )));
    }
    if !unit.commit_sha.trim().eq_ignore_ascii_case(bundle_commit)
        || !unit.tree_sha.trim().eq_ignore_ascii_case(bundle_tree)
    {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] commit/tree does not match bundle identity"
        )));
    }
    if !is_sha256_prefixed(&unit.content_digest) {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] content_digest must be sha256:<64-hex>"
        )));
    }
    if !unit.payload.is_object() {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] payload must be a JSON object"
        )));
    }
    let payload_bytes = serde_json::to_vec(&unit.payload).map_err(|err| {
        DecapodError::ValidationError(format!(
            "OBSERVATION_BUNDLE_INVALID: unit[{idx}] payload serialization failed: {err}"
        ))
    })?;
    if payload_bytes.len() > MAX_OBSERVATION_UNIT_PAYLOAD_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_PAYLOAD_TOO_LARGE: unit[{idx}] ({}:{}) is {} bytes (max {})",
            unit.unit_kind,
            unit.unit_key,
            payload_bytes.len(),
            MAX_OBSERVATION_UNIT_PAYLOAD_BYTES
        )));
    }
    // Verify canonical compact payload digest matches declared content_digest.
    let computed_digest = canonical_json_sha256(&unit.payload)?;
    if !computed_digest.eq_ignore_ascii_case(unit.content_digest.trim()) {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_DIGEST_MISMATCH: unit[{idx}] ({}:{}) declared {} but canonical payload hashed to {}",
            unit.unit_kind, unit.unit_key, unit.content_digest, computed_digest
        )));
    }
    if let Some(comp) = &unit.completeness {
        if !comp.is_object() {
            return Err(DecapodError::ValidationError(format!(
                "OBSERVATION_BUNDLE_INVALID: unit[{idx}] completeness must be a JSON object"
            )));
        }
        let comp_bytes = serde_json::to_vec(comp).map_err(|_| {
            DecapodError::ValidationError(format!(
                "OBSERVATION_BUNDLE_INVALID: unit[{idx}] completeness serialization failed"
            ))
        })?;
        if comp_bytes.len() > MAX_OBSERVATION_COMPLETENESS_BYTES {
            return Err(DecapodError::ValidationError(format!(
                "OBSERVATION_PAYLOAD_TOO_LARGE: unit[{idx}] completeness exceeds {MAX_OBSERVATION_COMPLETENESS_BYTES} bytes"
            )));
        }
    }
    Ok(())
}

/// Publish a validated observation bundle through the admitted transport seam,
/// persisting durable obligation and receipt state before/after dispatch and
/// verifying independent readback when requested and supported.
#[allow(clippy::too_many_arguments)]
pub fn publish_observation_bundle<T: ObservationControlTransport>(
    decapod_root: &Path,
    repository_id: &str,
    accepted_ref: &str,
    config: &ObservationPublicationConfig,
    bundle: &ObservationBundleInput,
    bundle_digest: &str,
    operation_id: Option<&str>,
    verify_readback: bool,
    dry_run: bool,
    transport: &T,
) -> Result<JsonValue, DecapodError> {
    validate_bundle(bundle)?;
    if !dry_run && !config.enabled {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_PUBLICATION_DISABLED: [repo.observation_publication].enabled is false; observation publication is refused with zero network egress."
                .to_string(),
        ));
    }
    let now = utc_now_iso();
    let commit_sha = bundle.commit_sha.trim().to_ascii_lowercase();
    let tree_sha = bundle.tree_sha.trim().to_ascii_lowercase();
    let coverage_scope = bundle
        .coverage_scope
        .as_deref()
        .unwrap_or(&config.coverage_scope);

    if dry_run {
        return Ok(json!({
            "schema_version": OBSERVATION_PUBLISH_REPORT_SCHEMA_VERSION,
            "status": "dry_run",
            "dry_run": true,
            "repository_id": repository_id,
            "accepted_ref": accepted_ref,
            "commit_sha": commit_sha,
            "tree_sha": tree_sha,
            "predecessor_sha": bundle.predecessor_sha,
            "coverage_scope": coverage_scope,
            "producer_version": bundle.producer_version,
            "bundle_digest": bundle_digest,
            "units_total": bundle.units.len(),
            "published_count": 0,
            "replayed_count": 0,
            "independent_readback_verified": false,
            "readback_status": ObservationReadbackStatus::NotChecked.as_str(),
        }));
    }

    let mut ledger = ObservationObligationLedger::load_or_default(decapod_root, repository_id)?;
    let prior_state = ledger
        .obligations
        .get(&commit_sha)
        .map(|o| o.state)
        .unwrap_or(ObservationObligationState::Required);
    let was_recovery = matches!(
        prior_state,
        ObservationObligationState::Pending
            | ObservationObligationState::Failed
            | ObservationObligationState::Unknown
            | ObservationObligationState::Attempted
    );

    let mut obligation = ledger.record_required_revision(
        accepted_ref,
        &commit_sha,
        &tree_sha,
        bundle.predecessor_sha.as_deref(),
        coverage_scope,
        &bundle.schema_version,
        &now,
    );
    let base_op_id = operation_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            format!(
                "obs-{}-a{}",
                &commit_sha[..12],
                obligation.attempt_count + 1
            )
        });

    // Persist durable `Attempted` state BEFORE any network mutation so crash or
    // context reset after send leaves an explicit recoverable trail.
    obligation.state = ObservationObligationState::Attempted;
    obligation.attempt_count = obligation.attempt_count.saturating_add(1);
    obligation.producer_version = Some(bundle.producer_version.clone());
    obligation.bundle_digest = Some(bundle_digest.to_string());
    obligation.last_attempt_id = Some(base_op_id.clone());
    obligation.last_disposition = Some("attempted".to_string());
    obligation.last_error_code = None;
    obligation.last_error_detail = None;
    obligation.updated_at = now.clone();
    ledger
        .obligations
        .insert(commit_sha.clone(), obligation.clone());
    ledger.save_atomic(decapod_root)?;

    let mut receipts = Vec::with_capacity(bundle.units.len());
    let mut published_count: usize = 0;
    let mut replayed_count: usize = 0;

    for (idx, unit) in bundle.units.iter().enumerate() {
        let unit_attempt_id = format!("{base_op_id}-u{idx}");
        let outcome =
            transport.publish_unit(&config.publish_rpc, repository_id, unit, &unit_attempt_id);
        match outcome {
            TransportPublishOutcome::Published(rec) => {
                published_count += 1;
                receipts.push(rec);
            }
            TransportPublishOutcome::AcceptedReplay(rec) => {
                replayed_count += 1;
                receipts.push(rec);
            }
            TransportPublishOutcome::Unknown {
                code,
                attempt_id,
                detail,
            } => {
                // Attempt strictly read-only independent reconciliation for this unit!
                match transport.readback_unit(
                    &config.read_rpc,
                    repository_id,
                    &unit.unit_kind,
                    &commit_sha,
                    &tree_sha,
                    &unit.unit_key,
                    &unit.content_digest,
                ) {
                    TransportReadbackOutcome::Verified { content_digest, .. } => {
                        replayed_count += 1;
                        receipts.push(ObservationUnitReceiptRecord {
                            unit_kind: unit.unit_kind.clone(),
                            unit_key: unit.unit_key.clone(),
                            content_digest,
                            canonical_digest: None,
                            outcome: "recovered_via_readback".to_string(),
                            payload_bytes: serde_json::to_vec(&unit.payload)
                                .map(|b| b.len() as u64)
                                .unwrap_or(0),
                            published_at: None,
                            readback_verified: true,
                        });
                        continue;
                    }
                    _ => {
                        obligation.state = ObservationObligationState::Unknown;
                        obligation.last_attempt_id = Some(attempt_id);
                        obligation.last_disposition = Some("unknown".to_string());
                        obligation.last_error_code = Some(code.clone());
                        obligation.last_error_detail = Some(detail.clone());
                        obligation.unit_receipts = receipts;
                        obligation.updated_at = utc_now_iso();
                        ledger
                            .obligations
                            .insert(commit_sha.clone(), obligation.clone());
                        ledger.save_atomic(decapod_root)?;
                        return Err(DecapodError::ValidationError(format!(
                            "OBSERVATION_PUBLISH_UNKNOWN ({code}): unit {}:{}@{} commit status uncertain; run `decapod cloud projection recover` to reconcile via readback. Detail: {detail}",
                            unit.unit_kind, unit.unit_key, commit_sha
                        )));
                    }
                }
            }
            TransportPublishOutcome::Conflict { code, detail } => {
                obligation.state = ObservationObligationState::Failed;
                obligation.last_disposition = Some("conflict".to_string());
                obligation.last_error_code = Some(code.clone());
                obligation.last_error_detail = Some(detail.clone());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_PUBLISH_CONFLICT ({code}): unit {}:{}@{} rejected: {detail}",
                    unit.unit_kind, unit.unit_key, commit_sha
                )));
            }
            TransportPublishOutcome::Denied { code, detail } => {
                obligation.state = ObservationObligationState::Failed;
                obligation.last_disposition = Some("denied".to_string());
                obligation.last_error_code = Some(code.clone());
                obligation.last_error_detail = Some(detail.clone());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_PUBLISH_DENIED ({code}): unit {}:{}@{} refused without local fallback: {detail}",
                    unit.unit_kind, unit.unit_key, commit_sha
                )));
            }
            TransportPublishOutcome::Retryable { code, detail }
            | TransportPublishOutcome::Unavailable { code, detail } => {
                obligation.state = ObservationObligationState::Pending;
                obligation.last_disposition = Some("unavailable".to_string());
                obligation.last_error_code = Some(code.clone());
                obligation.last_error_detail = Some(detail.clone());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_PUBLISH_UNAVAILABLE ({code}): unit {}:{}@{} left pending for recovery (no local fallback): {detail}",
                    unit.unit_kind, unit.unit_key, commit_sha
                )));
            }
        }
    }

    // Independent persisted readback check on the base overview unit.
    let mut readback_status = ObservationReadbackStatus::NotChecked;
    if verify_readback {
        let ov = &bundle.units[0];
        match transport.readback_unit(
            &config.read_rpc,
            repository_id,
            &ov.unit_kind,
            &commit_sha,
            &tree_sha,
            &ov.unit_key,
            &ov.content_digest,
        ) {
            TransportReadbackOutcome::Verified { .. } => {
                readback_status = ObservationReadbackStatus::Verified;
                if let Some(first) = receipts.first_mut() {
                    first.readback_verified = true;
                }
            }
            TransportReadbackOutcome::UnsupportedByService { .. } => {
                readback_status = ObservationReadbackStatus::UnsupportedByService;
            }
            TransportReadbackOutcome::NotFound => {
                readback_status = ObservationReadbackStatus::NotFound;
                obligation.state = ObservationObligationState::Unknown;
                obligation.readback_status = readback_status;
                obligation.last_disposition = Some("readback_not_found".to_string());
                obligation.last_error_code = Some("projection_unit_not_found".to_string());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_READBACK_MISSING: server returned publish receipts for {commit_sha}, but independent readback reported unit absent"
                )));
            }
            TransportReadbackOutcome::Mismatch { detail } => {
                readback_status = ObservationReadbackStatus::Mismatch;
                obligation.state = ObservationObligationState::Failed;
                obligation.readback_status = readback_status;
                obligation.last_disposition = Some("readback_mismatch".to_string());
                obligation.last_error_code = Some("outcome_integrity_failed".to_string());
                obligation.last_error_detail = Some(detail.clone());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_READBACK_MISMATCH: independent readback integrity check failed for {commit_sha}: {detail}"
                )));
            }
            TransportReadbackOutcome::Denied { code, detail }
            | TransportReadbackOutcome::Unavailable { code, detail } => {
                obligation.state = ObservationObligationState::Unknown;
                obligation.readback_status = ObservationReadbackStatus::NotChecked;
                obligation.last_disposition = Some("readback_unavailable".to_string());
                obligation.last_error_code = Some(code.clone());
                obligation.last_error_detail = Some(detail.clone());
                obligation.unit_receipts = receipts;
                obligation.updated_at = utc_now_iso();
                ledger
                    .obligations
                    .insert(commit_sha.clone(), obligation.clone());
                ledger.save_atomic(decapod_root)?;
                return Err(DecapodError::ValidationError(format!(
                    "OBSERVATION_READBACK_UNAVAILABLE ({code}): publish receipts received for {commit_sha}, but independent readback could not confirm persistence: {detail}"
                )));
            }
        }
    }

    let finished_at = utc_now_iso();
    let final_state = if was_recovery {
        ObservationObligationState::Recovered
    } else {
        ObservationObligationState::Verified
    };
    obligation.state = final_state;
    obligation.readback_status = readback_status;
    obligation.last_disposition = Some(final_state.as_str().to_string());
    obligation.unit_receipts = receipts.clone();
    obligation.updated_at = finished_at.clone();
    obligation.verified_at = Some(finished_at.clone());
    ledger
        .obligations
        .insert(commit_sha.clone(), obligation.clone());
    ledger.last_verified_commit_sha = Some(commit_sha.clone());
    ledger.last_verified_tree_sha = Some(tree_sha.clone());
    ledger.last_verified_at = Some(finished_at.clone());
    ledger.save_atomic(decapod_root)?;

    Ok(json!({
        "schema_version": OBSERVATION_PUBLISH_REPORT_SCHEMA_VERSION,
        "status": "ok",
        "state": final_state.as_str(),
        "repository_id": repository_id,
        "accepted_ref": accepted_ref,
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "predecessor_sha": bundle.predecessor_sha,
        "coverage_scope": coverage_scope,
        "producer_version": bundle.producer_version,
        "bundle_digest": bundle_digest,
        "units_total": bundle.units.len(),
        "published_count": published_count,
        "replayed_count": replayed_count,
        "receipt_confirmed": true,
        "independent_readback_verified": readback_status == ObservationReadbackStatus::Verified,
        "readback_status": readback_status.as_str(),
        "operation_id": base_op_id,
        "verified_at": finished_at,
        "receipts": receipts,
    }))
}

/// Invoke the repository-configured bounded foreground producer command for a
/// specific accepted revision and return its raw JSON bundle stdout.
pub fn run_configured_producer(
    repo_root: &Path,
    config: &ObservationPublicationConfig,
    rev: Option<&str>,
) -> Result<String, DecapodError> {
    if config.producer_command.is_empty() {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_PRODUCER_NOT_CONFIGURED: set [repo.observation_publication].producer_command in .decapod/config.toml or pipe bundle JSON via --stdin".to_string(),
        ));
    }
    let program = &config.producer_command[0];
    let mut args: Vec<String> = config.producer_command[1..].to_vec();
    if let Some(target_rev) = rev.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(flag) = config.producer_rev_flag.as_deref() {
            args.push(flag.to_string());
        }
        args.push(target_rev.to_string());
    }
    let output = Command::new(program)
        .current_dir(repo_root)
        .args(&args)
        .bounded_output(PRODUCER_TIMEOUT)
        .map_err(|err| {
            DecapodError::ValidationError(format!(
                "OBSERVATION_PRODUCER_FAILED: could not execute configured producer '{program}': {err}"
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_PRODUCER_FAILED: configured producer '{program}' exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }
    String::from_utf8(output.stdout).map_err(|_| {
        DecapodError::ValidationError(
            "OBSERVATION_PRODUCER_INVALID_UTF8: producer stdout was not valid UTF-8".to_string(),
        )
    })
}

/// Resolve exact `(commit_sha, tree_sha, predecessor_sha)` for a Git revision
/// without mutating Git state.
pub fn resolve_git_revision_identity(
    repo_root: &Path,
    rev: &str,
) -> Result<(String, String, Option<String>), DecapodError> {
    let commit = git_rev_parse(repo_root, &format!("{rev}^{{commit}}"))?;
    let tree = git_rev_parse(repo_root, &format!("{commit}^{{tree}}"))?;
    let pred = git_rev_parse(repo_root, &format!("{commit}^1"))
        .ok()
        .filter(|p| p != &commit);
    Ok((commit, tree, pred))
}

/// Record a durable revision-bound obligation when an accepted merge or base
/// head advancement is observed on a Cloud repository opted into observation
/// publication. Strictly a no-op when `enabled == false` or `is_cloud == false`.
pub fn record_accepted_revision_obligation(
    main_repo: &Path,
    decapod_root: &Path,
    repository_id: &str,
    is_cloud: bool,
    config: Option<&ObservationPublicationConfig>,
    accepted_ref: &str,
    commit_sha: &str,
) -> Result<Option<ObservationObligation>, DecapodError> {
    let Some(cfg) = config else {
        return Ok(None);
    };
    if !cfg.enabled || !is_cloud {
        return Ok(None);
    }
    let (commit, tree, pred) = resolve_git_revision_identity(main_repo, commit_sha)?;
    let mut ledger = ObservationObligationLedger::load_or_default(decapod_root, repository_id)?;
    let now = utc_now_iso();
    let ob = ledger.record_required_revision(
        accepted_ref,
        &commit,
        &tree,
        pred.as_deref(),
        &cfg.coverage_scope,
        &cfg.schema_version,
        &now,
    );
    ledger.save_atomic(decapod_root)?;
    Ok(Some(ob))
}

/// Workspace retirement guard (`#2168` / `#2405`): before reclaiming a merged
/// workspace on an observation-enabled Cloud repository, verify that any
/// required observation for the merged commit is either already satisfied OR
/// provably recoverable from accepted Git history in `main_repo` (recording a
/// durable pending obligation so a fresh process recovers it). Refuses
/// reclamation only when unique evidence would otherwise be lost.
pub fn verify_workspace_retirement_observation_recoverable(
    main_repo: &Path,
    decapod_root: &Path,
    repository_id: &str,
    is_cloud: bool,
    config: Option<&ObservationPublicationConfig>,
    accepted_ref: &str,
    merged_commit_sha: &str,
) -> Result<(), String> {
    let Some(cfg) = config else {
        return Ok(());
    };
    if !cfg.enabled || !is_cloud {
        return Ok(());
    }
    let commit_l = merged_commit_sha.trim().to_ascii_lowercase();
    if !is_sha40(&commit_l) {
        return Err(format!(
            "observation_evidence_unrecoverable: invalid merged commit SHA '{merged_commit_sha}'"
        ));
    }
    let ledger = ObservationObligationLedger::load_or_default(decapod_root, repository_id)
        .map_err(|e| format!("observation_ledger_unavailable: {e}"))?;
    if let Some(ob) = ledger.obligations.get(&commit_l)
        && ob.state.is_satisfied()
    {
        return Ok(());
    }
    // Check whether the exact merged commit and its tree are durably present in
    // the main repository's accepted Git object store so any fresh process can
    // deterministically regenerate and publish the observation after workspace retirement.
    match resolve_git_revision_identity(main_repo, &commit_l) {
        Ok((commit, tree, pred)) => {
            let mut ledger = ledger;
            let now = utc_now_iso();
            let mut ob = ledger.record_required_revision(
                accepted_ref,
                &commit,
                &tree,
                pred.as_deref(),
                &cfg.coverage_scope,
                &cfg.schema_version,
                &now,
            );
            if ob.state == ObservationObligationState::Required {
                ob.state = ObservationObligationState::Pending;
                ledger.obligations.insert(commit, ob);
            }
            ledger
                .save_atomic(decapod_root)
                .map_err(|e| format!("observation_ledger_write_failed: {e}"))?;
            Ok(())
        }
        Err(_) => Err(format!(
            "observation_evidence_unrecoverable: merged commit {commit_l} is neither published nor present in accepted main repository Git history; preserve workspace until fetched or published"
        )),
    }
}

/// Bounded chronological foreground recovery of pending/failed/unknown
/// observation obligations (`decapod cloud projection recover`).
pub fn recover_pending_obligations<T: ObservationControlTransport>(
    repo_root: &Path,
    decapod_root: &Path,
    repository_id: &str,
    config: &ObservationPublicationConfig,
    verify_readback: bool,
    transport: &T,
) -> Result<JsonValue, DecapodError> {
    if !config.enabled {
        return Err(DecapodError::ValidationError(
            "OBSERVATION_PUBLICATION_DISABLED: [repo.observation_publication].enabled is false; queued observation obligation recovery is refused with zero network egress."
                .to_string(),
        ));
    }
    let ledger = ObservationObligationLedger::load_or_default(decapod_root, repository_id)?;
    let pending = ledger.pending_obligations_chronological();
    let max_batch = config.bounded_recovery_limit();
    let mut recovered = Vec::new();
    let mut failed = Vec::new();

    for ob in pending.iter().take(max_batch) {
        match run_configured_producer(repo_root, config, Some(&ob.commit_sha)).and_then(|raw| {
            let (bundle, digest) = parse_and_validate_bundle(&raw, Some(&ob.coverage_scope))?;
            publish_observation_bundle(
                decapod_root,
                repository_id,
                &ob.accepted_ref,
                config,
                &bundle,
                &digest,
                None,
                verify_readback,
                false,
                transport,
            )
        }) {
            Ok(report) => recovered.push(report),
            Err(err) => failed.push(json!({
                "commit_sha": ob.commit_sha,
                "error": err.to_string(),
            })),
        }
    }

    let remaining = pending.len().saturating_sub(recovered.len());
    Ok(json!({
        "schema_version": OBSERVATION_RECOVER_REPORT_SCHEMA_VERSION,
        "status": if failed.is_empty() { "ok" } else { "partial" },
        "repository_id": repository_id,
        "attempted_count": pending.len().min(max_batch),
        "recovered_count": recovered.len(),
        "failed_count": failed.len(),
        "remaining_pending_count": remaining,
        "recovered": recovered,
        "failed": failed,
    }))
}

/// Build the read-only status report (`decapod cloud projection status`)
/// clearly distinguishing observed source head, last verified published
/// revision, and pending/failed/unknown obligations.
pub fn build_status_report(
    decapod_root: &Path,
    repository_id: &str,
    is_cloud: bool,
    config: Option<&ObservationPublicationConfig>,
    current_base_ref: Option<&str>,
    current_base_head: Option<&str>,
) -> Result<JsonValue, DecapodError> {
    let ledger = ObservationObligationLedger::load_or_default(decapod_root, repository_id)?;
    let pending = ledger.pending_obligations_chronological();
    let enabled = config.is_some_and(|c| c.enabled);
    let head = current_base_head
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| ledger.observed_source_head.clone());
    let head_published = head
        .as_deref()
        .and_then(|h| ledger.obligations.get(h))
        .is_some_and(|o| o.state.is_satisfied());
    let freshness = if !is_cloud {
        "local_only_zero_egress"
    } else if !enabled {
        "not_configured"
    } else if head.is_none() {
        "source_head_unknown"
    } else if head_published {
        "current"
    } else if ledger.last_verified_commit_sha.is_some() {
        "stale"
    } else {
        "not_published"
    };

    Ok(json!({
        "schema_version": OBSERVATION_STATUS_REPORT_SCHEMA_VERSION,
        "status": "ok",
        "repository_id": repository_id,
        "backend": if is_cloud { "cloud" } else { "local" },
        "observation_publication_enabled": enabled,
        "freshness": freshness,
        "observed_source_ref": current_base_ref.or(ledger.observed_source_ref.as_deref()),
        "observed_source_head": head,
        "observed_source_at": ledger.observed_source_at,
        "last_verified_commit_sha": ledger.last_verified_commit_sha,
        "last_verified_tree_sha": ledger.last_verified_tree_sha,
        "last_verified_at": ledger.last_verified_at,
        "obligations_total": ledger.obligations.len(),
        "pending_count": pending.len(),
        "pending_obligations": pending,
    }))
}

fn git_rev_parse(repo_root: &Path, spec: &str) -> Result<String, DecapodError> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["rev-parse", "--verify", "--quiet", spec])
        .bounded_output(GIT_TIMEOUT)
        .map_err(|err| {
            DecapodError::ValidationError(format!("git rev-parse {spec} failed: {err}"))
        })?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "git revision '{spec}' not found in {}",
            repo_root.display()
        )));
    }
    let sha = String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase();
    if !is_sha40(&sha) {
        return Err(DecapodError::ValidationError(format!(
            "git rev-parse '{spec}' returned non-40-hex '{sha}'"
        )));
    }
    Ok(sha)
}

fn is_sha40(s: &str) -> bool {
    let t = s.trim();
    t.len() == 40 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_sha256_prefixed(s: &str) -> bool {
    let Some(hex) = s.trim().strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn canonical_json_sha256(value: &JsonValue) -> Result<String, DecapodError> {
    let mut out = String::new();
    write_canonical_json(value, &mut out)?;
    let mut hasher = Sha256::new();
    hasher.update(out.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(7 + 64);
    hex.push_str("sha256:");
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn compute_bundle_digest(bundle: &ObservationBundleInput) -> Result<String, DecapodError> {
    let summary: Vec<JsonValue> = bundle
        .units
        .iter()
        .map(|u| {
            json!({
                "unit_kind": u.unit_kind,
                "unit_key": u.unit_key,
                "content_digest": u.content_digest.to_ascii_lowercase(),
            })
        })
        .collect();
    canonical_json_sha256(&json!({
        "schema_version": bundle.schema_version,
        "commit_sha": bundle.commit_sha.to_ascii_lowercase(),
        "tree_sha": bundle.tree_sha.to_ascii_lowercase(),
        "predecessor_sha": bundle.predecessor_sha.as_deref().map(str::to_ascii_lowercase),
        "units": summary,
    }))
}

fn write_canonical_json(value: &JsonValue, out: &mut String) -> Result<(), DecapodError> {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => out.push_str(&n.to_string()),
        JsonValue::String(s) => {
            let encoded = serde_json::to_string(s).map_err(|err| {
                DecapodError::ValidationError(format!("canonical JSON string encode failed: {err}"))
            })?;
            out.push_str(&encoded);
        }
        JsonValue::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out)?;
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (idx, key) in keys.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                let encoded_key = serde_json::to_string(key).map_err(|err| {
                    DecapodError::ValidationError(format!(
                        "canonical JSON key encode failed: {err}"
                    ))
                })?;
                out.push_str(&encoded_key);
                out.push(':');
                write_canonical_json(&map[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn utc_now_iso() -> String {
    let now = time::OffsetDateTime::now_utc();
    now.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

/// Summary of pending on-disk cloud/observation queues purged during logout or
/// consent revocation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudDiskQueuePurgeReport {
    pub observation_obligations_purged: bool,
    pub observation_obligations_removed_count: usize,
    pub init_registration_purged: bool,
}

/// Purge pending on-disk cloud outbound queues for `project_root`:
/// - `.decapod/data/maintenance/observation-obligations.json`
/// - `.decapod/managed/cloud/init-registration.json`
///
/// Missing files are treated as already clean. Existing files are removed so
/// queued offline obligations or pending init registrations cannot dispatch
/// after logout or consent revocation.
pub fn purge_pending_cloud_disk_queues(
    project_root: &Path,
) -> Result<CloudDiskQueuePurgeReport, DecapodError> {
    let decapod_root = project_root.join(".decapod");
    let mut report = CloudDiskQueuePurgeReport::default();

    let obligations_path = ObservationObligationLedger::ledger_path(&decapod_root);
    if obligations_path.exists() {
        if let Ok(raw) = std::fs::read_to_string(&obligations_path)
            && let Ok(ledger) = serde_json::from_str::<ObservationObligationLedger>(&raw)
        {
            report.observation_obligations_removed_count =
                ledger.pending_obligations_chronological().len();
        }
        std::fs::remove_file(&obligations_path).map_err(DecapodError::IoError)?;
        report.observation_obligations_purged = true;
    }

    let init_reg_path = crate::core::cloud_backend::init_registration_outbox_path(project_root);
    if init_reg_path.exists() {
        std::fs::remove_file(&init_reg_path).map_err(DecapodError::IoError)?;
        report.init_registration_purged = true;
    }

    Ok(report)
}

// ---------------------------------------------------------------------------
// Generalized Local-First, Zero-Egress Observation Ingestion Seam (#2446)
// ---------------------------------------------------------------------------

pub use crate::core::causal_graph::{
    ExternalObservationIngestInput, ExternalObservationIngestReceipt,
    OBSERVATION_INGEST_SCHEMA_VERSION, ingest_external_observation as ingest_local_observation,
};

/// Parse a bounded JSON observation document (from `--file` or `--stdin`) and
/// ingest it locally with zero network egress, mandatory secret-redaction
/// enforcement, `grants_readiness = false`, and composite `(extension_id, subject_key)`
/// identity. Remote backend repositories fail closed without silent SQLite fallback,
/// delegating remote transport to the v2 observation transport contract.
pub fn ingest_local_observation_json(
    repo_root: &Path,
    data_root: &Path,
    raw_json: &str,
    actor: &str,
) -> Result<ExternalObservationIngestReceipt, DecapodError> {
    if raw_json.len() > MAX_OBSERVATION_UNIT_PAYLOAD_BYTES * 2 {
        return Err(DecapodError::ValidationError(format!(
            "OBSERVATION_INPUT_OVERSIZE: input document exceeds maximum bounded size ({} bytes)",
            MAX_OBSERVATION_UNIT_PAYLOAD_BYTES * 2
        )));
    }
    let input: ExternalObservationIngestInput = serde_json::from_str(raw_json).map_err(|err| {
        DecapodError::ValidationError(format!(
            "OBSERVATION_INPUT_INVALID_JSON: failed to parse observation ingest payload: {err}"
        ))
    })?;
    ingest_local_observation(repo_root, data_root, &input, actor)
}
