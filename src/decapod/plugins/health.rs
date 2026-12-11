use crate::core::broker::DbBroker;
use crate::core::db::{self, OptionalExtension, params};
use crate::core::schemas;
use crate::core::store::Store;
use crate::core::{error, events};
use crate::plugins::policy;
use clap::{Parser, Subcommand};
use dactyl_db::{AccessMode, DactylError, Parameter, Row, SnapshotLimits, SnapshotReader};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

pub fn health_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

pub fn initialize_health_db(root: &Path) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = health_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "health.init", |conn| {
        conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, [])?;
        conn.execute(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS, [])?;
        conn.execute(schemas::HEALTH_DB_SCHEMA_HEALTH_CACHE, [])?;
        Ok(())
    })
}

#[derive(Parser, Debug)]
#[clap(name = "health", about = "Manage the Health Engine")]
pub struct HealthCli {
    #[clap(subcommand)]
    pub command: HealthCommand,
}

#[derive(Subcommand, Debug)]
pub enum HealthCommand {
    /// Add a new claim to the Health Engine.
    Claim {
        #[clap(long)]
        id: String,
        #[clap(long)]
        subject: String,
        #[clap(long)]
        kind: String,
        #[clap(long, default_value = "")]
        provenance: String,
    },
    /// Record a proof event for a claim.
    Proof {
        #[clap(long)]
        claim_id: String,
        #[clap(long)]
        surface: String,
        #[clap(long)]
        result: String,
        #[clap(long, default_value = "3600")]
        sla: i64,
    },
    /// Get computed health status for a claim.
    Get {
        #[clap(long)]
        id: String,
    },
    /// Inspect current proof-derived health as JSON without updating the cache.
    Inspect {
        #[clap(long)]
        id: String,
        /// Optional repository scope label (`repository`, `repo_<id>`, or `scope:<stable_id>`).
        #[clap(long)]
        scope: Option<String>,
    },
    /// List a bounded, sorted page of current claim health as JSON.
    List {
        #[clap(long)]
        after: Option<String>,
        #[clap(long)]
        kind: Option<String>,
        /// Optional derived health state filter (ASSERTED, STALE, CONTRADICTED, VERIFIED).
        #[clap(long)]
        state: Option<String>,
        /// Optional exact claim subject filter.
        #[clap(long)]
        subject: Option<String>,
        /// Optional repository scope label (`repository`, `repo_<id>`, or `scope:<stable_id>`).
        #[clap(long)]
        scope: Option<String>,
        #[clap(long, default_value_t = 16)]
        limit: usize,
    },
    /// Show system health summary (aggregates health, policy, watcher status).
    Summary,
    /// Show agent autonomy status based on proof history.
    Autonomy {
        #[clap(long, default_value = "decapod")]
        id: String,
    },
}

impl HealthCommand {
    pub(crate) fn is_read_only_inspection(&self) -> bool {
        matches!(
            self,
            Self::Inspect { .. } | Self::List { .. } | Self::Autonomy { .. }
        )
    }
}

pub fn run_health_cli(store: &Store, cli: HealthCli) -> Result<(), error::DecapodError> {
    if cli.command.is_read_only_inspection() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_DISPATCH_REQUIRED".into(),
        ));
    }
    initialize_health_db(&store.root)?;
    match cli.command {
        HealthCommand::Claim {
            id,
            subject,
            kind,
            provenance,
        } => {
            add_claim(store, &id, &subject, &kind, &provenance)?;
            println!("Claim added: {id}");
        }
        HealthCommand::Proof {
            claim_id,
            surface,
            result,
            sla,
        } => {
            record_proof(store, &claim_id, &surface, &result, sla)?;
            println!("Proof recorded for: {claim_id}");
        }
        HealthCommand::Get { id } => {
            let (state, reason) = get_health(store, &id)?;
            println!("Claim: {id}\nHealth: {state:?}\nReason: {reason}");
        }
        HealthCommand::Inspect { .. } | HealthCommand::List { .. } => {
            return Err(error::DecapodError::ValidationError(
                "HEALTH_INSPECTION_DISPATCH_REQUIRED".into(),
            ));
        }
        HealthCommand::Summary => {
            let summary = get_summary(store)?;
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
        }
        HealthCommand::Autonomy { id } => {
            let status = get_autonomy(store, &id)?;
            println!("{}", serde_json::to_string_pretty(&status).unwrap());
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub enum HealthState {
    ASSERTED,
    STALE,
    CONTRADICTED,
    VERIFIED,
}

// ===== Summary (formerly heartbeat) =====

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SummaryStatus {
    pub ts: String,
    pub health_summary: std::collections::HashMap<String, usize>, // state -> count
    pub pending_approvals: usize,
    pub watcher_last_run: Option<String>,
    pub watcher_stale: bool,
    pub alerts: Vec<String>,
}

// ===== Autonomy (formerly trust) =====

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq, Default)]
pub enum AutonomyTier {
    #[default]
    Untrusted, // Human-only, no agent autonomy
    Basic,    // Confirm all operations
    Verified, // Auto-reversible operations
    Core,     // Full autonomy with trusted operations
}

impl fmt::Display for AutonomyTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            AutonomyTier::Untrusted => "untrusted",
            AutonomyTier::Basic => "basic",
            AutonomyTier::Verified => "verified",
            AutonomyTier::Core => "core",
        };
        write!(f, "{s}")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct ActorEvidenceUnqualifiedCounts {
    pub missing_attribution: usize,
    pub self_asserted: usize,
    pub revoked: usize,
    pub expired_or_stale: usize,
    pub cross_scope: usize,
    pub duplicate_ignored: usize,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AutonomyStatus {
    pub actor_id: String,
    pub tier: AutonomyTier,
    pub success_count: usize,
    pub failure_count: usize,
    pub reasons: Vec<String>,
    #[serde(default = "default_true")]
    pub advisory_only: bool,
    #[serde(default)]
    pub authoritative_grant: bool,
    #[serde(default)]
    pub evidence_code: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub evaluated_at_epoch_s: i64,
    #[serde(default)]
    pub attributed_claims: Vec<String>,
    #[serde(default)]
    pub unqualified_counts: ActorEvidenceUnqualifiedCounts,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Claim {
    pub id: String,
    pub subject: String,
    pub kind: String, // FACT | DECISION | TODO
    pub provenance: String,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProofEvent {
    pub event_id: String,
    pub claim_id: String,
    pub ts: String,
    pub surface: String, // e.g. "cargo test"
    pub result: String,  // "pass" | "fail"
    pub sla_seconds: i64,
}

pub fn compute_health(
    claim: &Claim,
    events: &[ProofEvent],
    now_secs: i64,
) -> (HealthState, String) {
    let result = evaluate_health(&claim.id, events, now_secs);
    (result.state, result.reason)
}

#[derive(Serialize)]
struct HealthEvaluation {
    state: HealthState,
    reason_code: &'static str,
    reason: String,
    applicable_proof_at: Option<i64>,
    freshness_until: Option<i64>,
}

impl HealthEvaluation {
    fn asserted(reason_code: &'static str, reason: &'static str) -> Self {
        Self {
            state: HealthState::ASSERTED,
            reason_code,
            reason: reason.into(),
            applicable_proof_at: None,
            freshness_until: None,
        }
    }
}

fn proof_timestamp(ts: &str) -> Option<i64> {
    let value = ts.strip_suffix('Z').unwrap_or(ts);
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn evaluate_health(claim_id: &str, events: &[ProofEvent], now_secs: i64) -> HealthEvaluation {
    if events.is_empty() {
        return HealthEvaluation::asserted("NO_PROOF_EVENTS", "No proof events recorded");
    }
    // Refuse malformed evidence rather than discarding it and reviving an older pass.
    if events.iter().any(|event| event.claim_id != claim_id) {
        return HealthEvaluation::asserted(
            "PROOF_CLAIM_MISMATCH",
            "Proof event belongs to a different claim",
        );
    }
    let mut timed_events = Vec::with_capacity(events.len());
    for event in events {
        let Some(timestamp) = proof_timestamp(&event.ts) else {
            return HealthEvaluation::asserted(
                "INVALID_PROOF_TIMESTAMP",
                "Invalid proof timestamp",
            );
        };
        timed_events.push((timestamp, event));
    }
    let latest_ts = timed_events.iter().map(|(ts, _)| *ts).max().unwrap();
    if latest_ts > now_secs {
        return HealthEvaluation::asserted(
            "PROOF_IN_FUTURE",
            "Latest proof timestamp is in the future",
        );
    }
    let latest: Vec<&ProofEvent> = timed_events
        .iter()
        .filter(|(ts, _)| *ts == latest_ts)
        .map(|(_, event)| *event)
        .collect();

    // Epoch timestamps have second resolution, and a tied failure dominates.
    if latest.iter().any(|event| event.result == "fail") {
        return HealthEvaluation {
            state: HealthState::CONTRADICTED,
            reason_code: "LATEST_PROOF_FAILED",
            reason: format!("Latest proof failed at {latest_ts}Z"),
            applicable_proof_at: Some(latest_ts),
            freshness_until: None,
        };
    }
    if latest.iter().any(|event| event.result != "pass") {
        return HealthEvaluation::asserted(
            "UNKNOWN_PROOF_RESULT",
            "Latest proof has an unknown result",
        );
    }

    let mut earliest_expiry = i64::MAX;
    for pass in latest {
        let Some(expiry) = latest_ts
            .checked_add(pass.sla_seconds)
            .filter(|_| pass.sla_seconds >= 0)
        else {
            return HealthEvaluation::asserted(
                "INVALID_PROOF_SLA",
                "Latest proof has an invalid SLA",
            );
        };
        earliest_expiry = earliest_expiry.min(expiry);
    }
    let (state, reason_code, reason) = if now_secs > earliest_expiry {
        (
            HealthState::STALE,
            "PROOF_EXPIRED",
            format!("Last passing proof ({latest_ts}Z) expired SLA"),
        )
    } else {
        (
            HealthState::VERIFIED,
            "PROOF_VERIFIED",
            format!("Valid proof recorded at {latest_ts}Z"),
        )
    };
    HealthEvaluation {
        state,
        reason_code,
        reason,
        applicable_proof_at: Some(latest_ts),
        freshness_until: Some(earliest_expiry),
    }
}

fn claim_from_row(row: &db::Row<'_>) -> db::Result<Claim> {
    Ok(Claim {
        id: row.get(0)?,
        subject: row.get(1)?,
        kind: row.get(2)?,
        provenance: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        created_at: row.get(4)?,
    })
}

fn derive_claim_health_from_connection(
    conn: &db::Connection,
    claim: &Claim,
    now_secs: i64,
) -> Result<(HealthState, String), error::DecapodError> {
    if !conn.has_table("proof_events")? {
        return Ok((
            HealthState::ASSERTED,
            "Proof events table is missing".to_string(),
        ));
    }
    let mut stmt = conn.prepare(
        "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events WHERE claim_id = ?1",
    )?;
    let events = stmt
        .query_map(params![claim.id], |row| {
            Ok(ProofEvent {
                event_id: row.get(0)?,
                claim_id: row.get(1)?,
                ts: row.get(2)?,
                surface: row.get(3)?,
                result: row.get(4)?,
                sla_seconds: row.get(5)?,
            })
        })?
        .collect::<db::Result<Vec<_>>>()?;
    Ok(compute_health(claim, &events, now_secs))
}

pub const HEALTH_INSPECTION_SCHEMA_VERSION: &str = "decapod.health.inspection.v1";
pub const INSPECTION_DEFAULT_LIMIT: usize = 16;
pub const INSPECTION_MAX_CLAIMS: usize = 64;
const INSPECTION_MAX_SCAN_CLAIMS: usize = 128;
const INSPECTION_MAX_PROOFS: i64 = 4096;
const INSPECTION_MAX_REFERENCES: usize = 8;

#[derive(Debug, Clone)]
pub struct HealthInspectQuery {
    pub id: String,
    pub scope: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HealthListQuery {
    pub after: Option<String>,
    pub kind: Option<String>,
    pub state: Option<String>,
    pub subject: Option<String>,
    pub scope: Option<String>,
    pub limit: usize,
}

enum InspectionScopeCheck {
    Repository,
    RepoId(String),
    StableId(String),
}

impl InspectionScopeCheck {
    fn label(&self) -> String {
        match self {
            Self::Repository => "repository".to_string(),
            Self::RepoId(id) => id.clone(),
            Self::StableId(id) => format!("scope:{id}"),
        }
    }
}

#[derive(Serialize)]
struct ClaimInspection {
    claim_id: String,
    subject: String,
    kind: String,
    matched_by: &'static str,
    #[serde(flatten)]
    health: HealthEvaluation,
    verified: bool,
    evidence_present: bool,
    applicable_proof_count: usize,
    proof_event_ids: Vec<String>,
    proof_event_ids_truncated: bool,
}

fn parse_health_state_filter(raw: &str) -> Result<HealthState, error::DecapodError> {
    match raw.trim() {
        "ASSERTED" => Ok(HealthState::ASSERTED),
        "STALE" => Ok(HealthState::STALE),
        "CONTRADICTED" => Ok(HealthState::CONTRADICTED),
        "VERIFIED" => Ok(HealthState::VERIFIED),
        other => Err(error::DecapodError::ValidationError(format!(
            "HEALTH_INSPECTION_INVALID_STATE: unsupported state filter '{other}'; use ASSERTED, STALE, CONTRADICTED, or VERIFIED"
        ))),
    }
}

fn validate_inspection_scope(
    project_root: &Path,
    scope: Option<&str>,
) -> Result<InspectionScopeCheck, error::DecapodError> {
    let Some(raw) = scope else {
        return Ok(InspectionScopeCheck::Repository);
    };
    if raw.is_empty()
        || raw.len() > 128
        || raw.contains("..")
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c))
    {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_SCOPE_DENIED: scope must be 'repository', this repository's repo_<id>, or 'scope:<stable_id>'".into(),
        ));
    }
    if raw == "repository" {
        return Ok(InspectionScopeCheck::Repository);
    }
    let expected_repo_id = crate::core::observability_projections::compute_repo_id(project_root);
    if raw == expected_repo_id {
        return Ok(InspectionScopeCheck::RepoId(expected_repo_id));
    }
    if let Some(stable) = raw.strip_prefix("scope:") {
        if stable.len() == 26 && stable.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Ok(InspectionScopeCheck::StableId(stable.to_string()));
        }
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_SCOPE_DENIED: invalid repository scope stable identifier".into(),
        ));
    }
    Err(error::DecapodError::ValidationError(format!(
        "HEALTH_INSPECTION_SCOPE_DENIED: scope '{raw}' is not authorized for this repository"
    )))
}

fn snapshot_text(row: &Row, index: usize) -> Result<String, DactylError> {
    row.values
        .get(index)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            DactylError::Conversion(
                "HEALTH_STORE_INVALID: invalid canonical health evidence text".into(),
            )
        })
}

fn map_health_snapshot_error(err: error::DecapodError) -> error::DecapodError {
    let msg = err.to_string();
    for known in [
        "HEALTH_INSPECTION_CLOUD_UNSUPPORTED",
        "HEALTH_INSPECTION_SCOPE_DENIED",
        "HEALTH_INSPECTION_INVALID_LIMIT",
        "HEALTH_INSPECTION_INVALID_STATE",
        "HEALTH_INSPECTION_DISPATCH_REQUIRED",
        "HEALTH_STORE_UNAVAILABLE",
        "HEALTH_STORE_UNINITIALIZED",
        "HEALTH_STORE_INVALID",
        "HEALTH_CLAIM_AMBIGUOUS",
        "HEALTH_CLAIM_NOT_FOUND",
        "STORAGE_OWNER_MAINTENANCE_BLOCKED",
    ] {
        if msg.contains(known) {
            return error::DecapodError::ValidationError(
                msg.split_once(known)
                    .map(|(_, tail)| format!("{known}{tail}"))
                    .unwrap_or(msg),
            );
        }
    }
    error::DecapodError::ValidationError(format!(
        "HEALTH_STORE_INVALID: canonical health datastore could not be read safely ({msg})"
    ))
}

fn verify_snapshot_scope(
    reader: &mut dyn SnapshotReader,
    scope: &InspectionScopeCheck,
) -> Result<(), DactylError> {
    let InspectionScopeCheck::StableId(expected_stable_id) = scope else {
        return Ok(());
    };
    let table_check = reader.read(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name = 'repository_scope'",
        &[],
    )?;
    if table_check.as_slice().is_empty() {
        return Err(DactylError::Conversion(
            "HEALTH_INSPECTION_SCOPE_DENIED: repository scope table is not initialized".into(),
        ));
    }
    let rows = reader.read(
        "SELECT stable_id FROM repository_scope WHERE repository_key = 1 LIMIT 1",
        &[],
    )?;
    let observed = rows
        .as_slice()
        .first()
        .and_then(|row| row.values.first())
        .and_then(serde_json::Value::as_str);
    if observed != Some(expected_stable_id.as_str()) {
        return Err(DactylError::Conversion(format!(
            "HEALTH_INSPECTION_SCOPE_DENIED: scope 'scope:{expected_stable_id}' does not match this repository"
        )));
    }
    Ok(())
}

fn inspect_claim(
    reader: &mut dyn SnapshotReader,
    claim_id: String,
    subject: String,
    kind: String,
    matched_by: &'static str,
    now: i64,
) -> Result<ClaimInspection, DactylError> {
    let rows = reader.read(
        "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events
         WHERE claim_id = ?1 ORDER BY event_id LIMIT ?2",
        &[
            Parameter::Text(claim_id.clone()),
            Parameter::Integer(INSPECTION_MAX_PROOFS + 1),
        ],
    )?;
    let events = rows
        .as_slice()
        .iter()
        .map(|row| {
            Ok(ProofEvent {
                event_id: snapshot_text(row, 0)?,
                claim_id: snapshot_text(row, 1)?,
                ts: snapshot_text(row, 2)?,
                surface: snapshot_text(row, 3)?,
                result: snapshot_text(row, 4)?,
                sla_seconds: row
                    .values
                    .get(5)
                    .and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| {
                        DactylError::Conversion(
                            "HEALTH_STORE_INVALID: invalid canonical health evidence SLA".into(),
                        )
                    })?,
            })
        })
        .collect::<Result<Vec<_>, DactylError>>()?;
    let health = if events.len() > INSPECTION_MAX_PROOFS as usize {
        HealthEvaluation::asserted(
            "PROOF_HISTORY_LIMIT",
            "Proof history exceeds the bounded inspection limit",
        )
    } else {
        evaluate_health(&claim_id, &events, now)
    };
    let applicable = events.iter().filter(|event| {
        health.applicable_proof_at.is_some()
            && proof_timestamp(&event.ts) == health.applicable_proof_at
    });
    let applicable_proof_count = applicable.clone().count();
    let proof_event_ids: Vec<String> = applicable
        .take(INSPECTION_MAX_REFERENCES)
        .map(|event| event.event_id.clone())
        .collect();
    let proof_event_ids_truncated = applicable_proof_count > proof_event_ids.len();
    let verified = health.state == HealthState::VERIFIED;
    let evidence_present = applicable_proof_count > 0;
    Ok(ClaimInspection {
        claim_id,
        subject,
        kind,
        matched_by,
        health,
        verified,
        evidence_present,
        applicable_proof_count,
        proof_event_ids,
        proof_event_ids_truncated,
    })
}

pub fn inspect_claim_json(
    query: &HealthInspectQuery,
    project_root: &Path,
    store_root: &Path,
) -> Result<serde_json::Value, error::DecapodError> {
    let now = crate::now_epoch_secs() as i64;
    inspect_claim_json_at(query, project_root, store_root, now)
}

pub(crate) fn inspect_claim_json_at(
    query: &HealthInspectQuery,
    project_root: &Path,
    store_root: &Path,
    now: i64,
) -> Result<serde_json::Value, error::DecapodError> {
    use crate::core::dactyl::DactylBridge;
    use serde_json::json;

    if crate::core::cloud_workspace::is_cloud_project(project_root)
        || DbBroker::new(store_root).is_cloud()
    {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_CLOUD_UNSUPPORTED: authoritative Cloud claim inspection is unavailable".into(),
        ));
    }
    let scope_check = validate_inspection_scope(project_root, query.scope.as_deref())?;
    if !health_db_path(store_root).is_file() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_STORE_UNAVAILABLE: the Local evidence store does not exist".into(),
        ));
    }
    let bridge = DactylBridge::open_canonical(store_root, AccessMode::ReadOnly)
        .map_err(map_health_snapshot_error)?;
    let limits = SnapshotLimits {
        queries: 8,
        rows: INSPECTION_MAX_PROOFS as u64 + 16,
        result_bytes: 16 * 1024 * 1024,
        ..SnapshotLimits::default()
    };
    let mut report = serde_json::Value::Null;
    let scope_label = scope_check.label();
    bridge
        .inspect_snapshot(limits, &mut |reader| {
            verify_snapshot_scope(reader, &scope_check)?;
            let catalog = reader.read(
                "SELECT name FROM sqlite_schema WHERE type = 'table'
                 AND name IN ('claims','proof_events')",
                &[],
            )?;
            if catalog.as_slice().len() != 2 {
                return Err(DactylError::Conversion(
                    "HEALTH_STORE_UNINITIALIZED: canonical health tables are unavailable".into(),
                ));
            }
            let candidates = reader.read(
                "SELECT id, subject, kind FROM claims WHERE id = ?1 OR subject = ?1
                 ORDER BY CASE WHEN id = ?1 THEN 0 ELSE 1 END, id LIMIT 2",
                &[Parameter::Text(query.id.clone())],
            )?;
            let Some(first) = candidates.as_slice().first() else {
                return Err(DactylError::Conversion(format!(
                    "HEALTH_CLAIM_NOT_FOUND: no claim matches '{}'",
                    query.id
                )));
            };
            let resolved = snapshot_text(first, 0)?;
            let subject = snapshot_text(first, 1)?;
            let kind = snapshot_text(first, 2)?;
            let matched_by = if resolved == query.id {
                "exact_id"
            } else {
                if candidates.as_slice().len() > 1 {
                    return Err(DactylError::Conversion(format!(
                        "HEALTH_CLAIM_AMBIGUOUS: subject '{}' identifies multiple claims; use an exact claim ID",
                        query.id
                    )));
                }
                "subject_alias"
            };
            report = json!({
                "schema": HEALTH_INSPECTION_SCHEMA_VERSION,
                "inspection_status": "ok",
                "read_only": true,
                "cache_refreshed": false,
                "authoritative_readiness": false,
                "snapshot_consistency": "single_read_transaction",
                "scope": scope_label,
                "evaluated_at_epoch_s": now,
                "claim": inspect_claim(reader, resolved, subject, kind, matched_by, now)?,
            });
            Ok(())
        })
        .map_err(map_health_snapshot_error)?;
    Ok(report)
}

pub fn list_claims_json(
    query: &HealthListQuery,
    project_root: &Path,
    store_root: &Path,
) -> Result<serde_json::Value, error::DecapodError> {
    let now = crate::now_epoch_secs() as i64;
    list_claims_json_at(query, project_root, store_root, now)
}

pub(crate) fn list_claims_json_at(
    query: &HealthListQuery,
    project_root: &Path,
    store_root: &Path,
    now: i64,
) -> Result<serde_json::Value, error::DecapodError> {
    use crate::core::dactyl::DactylBridge;
    use serde_json::json;

    if crate::core::cloud_workspace::is_cloud_project(project_root)
        || DbBroker::new(store_root).is_cloud()
    {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_CLOUD_UNSUPPORTED: authoritative Cloud claim inspection is unavailable".into(),
        ));
    }
    let scope_check = validate_inspection_scope(project_root, query.scope.as_deref())?;
    if !(1..=INSPECTION_MAX_CLAIMS).contains(&query.limit) {
        return Err(error::DecapodError::ValidationError(format!(
            "HEALTH_INSPECTION_INVALID_LIMIT: limit must be 1 through {INSPECTION_MAX_CLAIMS}"
        )));
    }
    let state_filter = query
        .state
        .as_deref()
        .map(parse_health_state_filter)
        .transpose()?;
    if !health_db_path(store_root).is_file() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_STORE_UNAVAILABLE: the Local evidence store does not exist".into(),
        ));
    }
    let bridge = DactylBridge::open_canonical(store_root, AccessMode::ReadOnly)
        .map_err(map_health_snapshot_error)?;
    let max_evals = if state_filter.is_some() {
        INSPECTION_MAX_SCAN_CLAIMS
    } else {
        query.limit
    };
    let limits = SnapshotLimits {
        queries: (max_evals + 8) as u64,
        rows: (INSPECTION_MAX_PROOFS as u64 + 2) * (max_evals as u64)
            + INSPECTION_MAX_SCAN_CLAIMS as u64
            + 16,
        result_bytes: 16 * 1024 * 1024,
        ..SnapshotLimits::default()
    };
    let mut report = serde_json::Value::Null;
    let scope_label = scope_check.label();
    bridge
        .inspect_snapshot(limits, &mut |reader| {
            verify_snapshot_scope(reader, &scope_check)?;
            let catalog = reader.read(
                "SELECT name FROM sqlite_schema WHERE type = 'table'
                 AND name IN ('claims','proof_events')",
                &[],
            )?;
            if catalog.as_slice().len() != 2 {
                return Err(DactylError::Conversion(
                    "HEALTH_STORE_UNINITIALIZED: canonical health tables are unavailable".into(),
                ));
            }
            let fetch_limit = if state_filter.is_some() {
                INSPECTION_MAX_SCAN_CLAIMS + 1
            } else {
                query.limit + 1
            };
            let claims = reader.read(
                "SELECT id, subject, kind FROM claims
                 WHERE (?1 IS NULL OR id > ?1)
                   AND (?2 IS NULL OR kind = ?2)
                   AND (?3 IS NULL OR subject = ?3)
                 ORDER BY id LIMIT ?4",
                &[
                    query
                        .after
                        .as_ref()
                        .map_or(Parameter::Null, |value| Parameter::Text(value.clone())),
                    query
                        .kind
                        .as_ref()
                        .map_or(Parameter::Null, |value| Parameter::Text(value.clone())),
                    query
                        .subject
                        .as_ref()
                        .map_or(Parameter::Null, |value| Parameter::Text(value.clone())),
                    Parameter::Integer(fetch_limit as i64),
                ],
            )?;

            let (observations, truncated, scan_limited, next_after) =
                if let Some(ref target_state) = state_filter {
                    let has_more_candidates = claims.as_slice().len() > INSPECTION_MAX_SCAN_CLAIMS;
                    let mut matched = Vec::with_capacity(query.limit);
                    let mut more_matching_found = false;
                    let mut last_scanned_id: Option<String> = None;

                    for row in claims.as_slice().iter().take(INSPECTION_MAX_SCAN_CLAIMS) {
                        let id = snapshot_text(row, 0)?;
                        let subject = snapshot_text(row, 1)?;
                        let kind = snapshot_text(row, 2)?;
                        let obs =
                            inspect_claim(reader, id.clone(), subject, kind, "exact_id", now)?;
                        last_scanned_id = Some(id);
                        if &obs.health.state == target_state {
                            if matched.len() < query.limit {
                                matched.push(obs);
                            } else {
                                more_matching_found = true;
                                break;
                            }
                        }
                    }

                    if more_matching_found {
                        let cursor = matched.last().map(|value| value.claim_id.clone());
                        (matched, true, false, cursor)
                    } else if has_more_candidates {
                        (matched, true, true, last_scanned_id)
                    } else {
                        (matched, false, false, None)
                    }
                } else {
                    let truncated = claims.as_slice().len() > query.limit;
                    let observations = claims
                        .as_slice()
                        .iter()
                        .take(query.limit)
                        .map(|row| {
                            let id = snapshot_text(row, 0)?;
                            let subject = snapshot_text(row, 1)?;
                            let kind = snapshot_text(row, 2)?;
                            inspect_claim(reader, id, subject, kind, "exact_id", now)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let next_after = if truncated {
                        observations.last().map(|value| value.claim_id.clone())
                    } else {
                        None
                    };
                    (observations, truncated, false, next_after)
                };

            let returned = observations.len();
            report = json!({
                "schema": HEALTH_INSPECTION_SCHEMA_VERSION,
                "inspection_status": "ok",
                "read_only": true,
                "cache_refreshed": false,
                "authoritative_readiness": false,
                "snapshot_consistency": "single_read_transaction",
                "scope": scope_label,
                "evaluated_at_epoch_s": now,
                "limit": query.limit,
                "returned": returned,
                "claims": observations,
                "truncated": truncated,
                "scan_limited": scan_limited,
                "next_after": next_after,
            });
            Ok(())
        })
        .map_err(map_health_snapshot_error)?;
    Ok(report)
}

pub(crate) fn run_health_inspection(
    command: HealthCommand,
    project_root: &Path,
    store_root: &Path,
) -> Result<(), error::DecapodError> {
    if let HealthCommand::Autonomy { id } = &command {
        if crate::core::cloud_workspace::is_cloud_project(project_root)
            || DbBroker::new(store_root).is_cloud()
        {
            return Err(error::DecapodError::ValidationError(
                "HEALTH_AUTONOMY_CLOUD_UNSUPPORTED: authoritative Cloud actor autonomy evaluation is unavailable".into(),
            ));
        }
        let store = Store {
            kind: crate::core::store::StoreKind::Repo,
            root: store_root.to_path_buf(),
        };
        let status = get_autonomy(&store, id)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&status).map_err(|e| {
                error::DecapodError::ValidationError(format!("autonomy serialization failed: {e}"))
            })?
        );
        return Ok(());
    }

    let report = match command {
        HealthCommand::Inspect { id, scope } => {
            inspect_claim_json(&HealthInspectQuery { id, scope }, project_root, store_root)?
        }
        HealthCommand::List {
            after,
            kind,
            state,
            subject,
            scope,
            limit,
        } => list_claims_json(
            &HealthListQuery {
                after,
                kind,
                state,
                subject,
                scope,
                limit,
            },
            project_root,
            store_root,
        )?,
        _ => {
            return Err(error::DecapodError::ValidationError(
                "HEALTH_INSPECTION_DISPATCH_REQUIRED".into(),
            ));
        }
    };
    println!("{report}");
    Ok(())
}

/// Derive current proof authority on the caller's connection and clock.
/// Never reads or writes the advisory cache, opens another connection, or
/// initializes missing tables. Storage errors remain errors, not missing proof.
/// Exact IDs take precedence over subjects; aliases must identify one claim.
pub(crate) fn derive_health_from_connection(
    conn: &db::Connection,
    claim_ref: &str,
    now_secs: i64,
) -> Result<Option<(String, HealthState, String)>, error::DecapodError> {
    let Some(claim) = resolve_health_claim(conn, claim_ref)? else {
        return Ok(None);
    };
    let (state, reason) = derive_claim_health_from_connection(conn, &claim, now_secs)?;
    Ok(Some((claim.id, state, reason)))
}

fn resolve_health_claim(
    conn: &db::Connection,
    claim_ref: &str,
) -> Result<Option<Claim>, error::DecapodError> {
    if !conn.has_table("claims")? {
        return Ok(None);
    }
    let exact = conn
        .query_row(
            "SELECT id, subject, kind, provenance, created_at FROM claims WHERE id = ?1",
            params![claim_ref],
            claim_from_row,
        )
        .optional()?;
    let claim = if let Some(claim) = exact {
        claim
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, subject, kind, provenance, created_at FROM claims WHERE subject = ?1 ORDER BY id LIMIT 2",
        )?;
        let aliases = stmt
            .query_map(params![claim_ref], claim_from_row)?
            .collect::<db::Result<Vec<_>>>()?;
        if aliases.len() > 1 {
            return Err(error::DecapodError::ValidationError(format!(
                "HEALTH_CLAIM_AMBIGUOUS: subject '{claim_ref}' identifies multiple claims; use an exact claim ID"
            )));
        }
        let Some(claim) = aliases.into_iter().next() else {
            return Ok(None);
        };
        claim
    };
    Ok(Some(claim))
}

pub fn add_claim(
    store: &Store,
    id: &str,
    subject: &str,
    kind: &str,
    provenance: &str,
) -> Result<(), error::DecapodError> {
    crate::core::storage_contracts::validate_health_claim_write(id, subject, kind, provenance)?;
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let now = now_iso();

    broker.with_conn(&db_path, "decapod", None, "health.claim_add", |conn| {
        conn.execute(
            "INSERT INTO claims(id, subject, kind, provenance, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![id, subject, kind, provenance, now],
        )?;
        Ok(())
    })
}

pub fn record_proof(
    store: &Store,
    claim_id: &str,
    surface: &str,
    result: &str,
    sla: i64,
) -> Result<(), error::DecapodError> {
    crate::core::storage_contracts::validate_health_proof_write(claim_id, surface, result)?;
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let now = now_iso();

    broker.with_conn(&db_path, "decapod", None, "health.proof_record", |conn| {
        conn.execute(
            "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![crate::core::ulid::new_ulid(), claim_id, now, surface, result, sla],
        )?;
        Ok(())
    })
}

/// Record a proof event alongside canonical actor-attributed evidence in the
/// `events` table (`stream = "assurance"`, `event_type = "health.proof.observed"`)
/// within the same transaction (#2193).
///
/// Only `provenance == "observed_execution"` qualifies for actor autonomy
/// assessments; self-asserted or unattributed proofs remain excluded from
/// individual actor credit while still participating in repository claim health.
#[allow(clippy::too_many_arguments)]
pub fn record_observed_proof_for_actor(
    store: &Store,
    actor_id: &str,
    claim_id: &str,
    surface: &str,
    result: &str,
    sla: i64,
    provenance: &str,
    scope: Option<&str>,
    task_id: Option<&str>,
    commit_sha: Option<&str>,
) -> Result<String, error::DecapodError> {
    crate::core::storage_contracts::validate_health_proof_write(claim_id, surface, result)?;
    let actor = actor_id.trim();
    if actor.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_ACTOR_REQUIRED: actor_id must be non-empty".into(),
        ));
    }
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let now = now_iso();
    let event_id = crate::core::ulid::new_ulid();
    let effective_scope = scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| canonical_store_scope(&store.root));
    let event_id_ret = event_id.clone();

    broker.with_conn(&db_path, actor, None, "health.proof_observed", move |conn| {
        conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, [])?;
        conn.execute(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS, [])?;
        events::ensure_tables(conn)?;
        conn.execute(
            "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![event_id, claim_id, now, surface, result, sla],
        )?;
        let attr_event = serde_json::json!({
            "event_id": format!("ev_obs_{event_id}"),
            "ts": now,
            "event_type": "health.proof.observed",
            "actor": actor,
            "subject_kind": "claim",
            "subject_id": claim_id,
            "proof_event_id": event_id,
            "claim_id": claim_id,
            "surface": surface,
            "result": result,
            "sla_seconds": sla,
            "provenance": provenance,
            "scope": effective_scope,
            "task_id": task_id,
            "commit_sha": commit_sha,
        });
        events::append_on_conn(conn, events::ASSURANCE, &attr_event)?;
        Ok(())
    })?;
    Ok(event_id_ret)
}

/// Record an immutable revocation for a previously attributed actor proof event (#2193).
pub fn revoke_actor_proof_evidence(
    store: &Store,
    actor_id: &str,
    proof_event_id: &str,
    reason: &str,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let now = now_iso();
    let rev_id = crate::core::ulid::new_ulid();

    broker.with_conn(
        &db_path,
        actor_id,
        None,
        "health.proof_revoked",
        move |conn| {
            events::ensure_tables(conn)?;
            let rev_event = serde_json::json!({
                "event_id": format!("ev_rev_{rev_id}"),
                "ts": now,
                "event_type": "health.proof.revoked",
                "actor": actor_id,
                "subject_kind": "proof_event",
                "subject_id": proof_event_id,
                "proof_event_id": proof_event_id,
                "reason": reason,
            });
            events::append_on_conn(conn, events::ASSURANCE, &rev_event)?;
            Ok(())
        },
    )
}

pub fn get_health(
    store: &Store,
    claim_id: &str,
) -> Result<(HealthState, String), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);

    // This read also refreshes the non-authoritative health cache, so it must
    // use a write connection. Do not classify it as a pure `.get` operation.
    broker.with_conn(&db_path, "decapod", None, "health.inspect", |conn| {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let (resolved_id, state, reason) =
            derive_health_from_connection(conn, claim_id, now)?.ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "AUTOREMEDIABLE_VALIDATION_ERROR code=HEALTH_CLAIM_NOT_FOUND severity=transient auto_remediable=true audience=agent agent_action=\"verify the claim ID exists, or create a new claim\" user_note=\"Health claim not found; the agent should locate or create the claim.\"\nClaim not found: {claim_id}"
                ))
            })?;

        // Update cache (non-authoritative)
        conn.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at) VALUES(?1, ?2, ?3, ?4)",
            params![resolved_id, format!("{:?}", state), reason, format!("{now}Z")],
        )?;

        Ok((state, reason))
    })
}

pub fn get_all_health(
    store: &Store,
) -> Result<Vec<(String, HealthState, String)>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);

    broker.with_conn(&db_path, "decapod", None, "health.list_all", |conn| {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        if !conn.has_table("claims")? {
            return Ok(Vec::new());
        }
        let mut stmt = conn
            .prepare("SELECT id, subject, kind, provenance, created_at FROM claims ORDER BY id")?;
        let claims = stmt
            .query_map([], claim_from_row)?
            .collect::<db::Result<Vec<_>>>()?;
        let mut results = Vec::with_capacity(claims.len());
        for claim in claims {
            let (state, reason) = derive_claim_health_from_connection(conn, &claim, now)?;
            results.push((claim.id, state, reason));
        }
        Ok(results)
    })
}

pub fn get_summary(store: &Store) -> Result<SummaryStatus, error::DecapodError> {
    use std::time::{SystemTime, UNIX_EPOCH};

    initialize_health_db(&store.root)?;
    policy::initialize_policy_db(&store.root)?;

    let mut health_summary = std::collections::HashMap::new();
    let all_health = get_all_health(store)?;
    for (_, state, _) in all_health {
        let count = health_summary.entry(format!("{state:?}")).or_insert(0);
        *count += 1;
    }

    let approvals = policy::list_approvals(store).unwrap_or_default();
    let pending_approvals = approvals.len();

    let last_run = events::latest(&store.root, events::WATCHER)?.map(|event| event.ts);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let watcher_stale = last_run
        .as_deref()
        .and_then(|ts| ts.trim_end_matches('Z').parse::<u64>().ok())
        .map(|last_run_secs| now.saturating_sub(last_run_secs) > 600)
        .unwrap_or(true);

    // Build alerts
    let mut alerts = Vec::new();
    if watcher_stale {
        alerts.push(
            "Watcher has not run recently (> 10 minutes). Run: decapod govern watcher run"
                .to_string(),
        );
    }
    if health_summary.get("CONTRADICTED").unwrap_or(&0) > &0 {
        alerts.push(
            "Some health claims are contradicted. Check: decapod govern health get".to_string(),
        );
    }
    if health_summary.get("STALE").unwrap_or(&0) > &0 {
        alerts.push("Some health claims are stale. Run: decapod govern proof run".to_string());
    }
    if pending_approvals > 0 {
        alerts.push(format!(
            "{pending_approvals} pending approvals require review"
        ));
    }

    Ok(SummaryStatus {
        ts: now_iso(),
        health_summary,
        pending_approvals,
        watcher_last_run: last_run,
        watcher_stale,
        alerts,
    })
}

fn canonical_store_scope(store_root: &Path) -> String {
    std::fs::canonicalize(store_root)
        .unwrap_or_else(|_| store_root.to_path_buf())
        .to_string_lossy()
        .to_string()
}

#[derive(Debug, Clone)]
struct ObservedProofAttribution {
    actor: String,
    provenance: String,
    scope: Option<String>,
}

pub fn get_autonomy(store: &Store, actor_id: &str) -> Result<AutonomyStatus, error::DecapodError> {
    let now = crate::now_epoch_secs() as i64;
    get_autonomy_at(store, actor_id, now)
}

/// Evaluate advisory actor-specific autonomy strictly read-only at `now_secs`
/// without initializing or mutating the datastore (#2193).
pub fn get_autonomy_at(
    store: &Store,
    actor_id: &str,
    now_secs: i64,
) -> Result<AutonomyStatus, error::DecapodError> {
    use crate::core::dactyl::DactylBridge;
    use std::collections::{BTreeMap, HashMap, HashSet};

    if DbBroker::new(&store.root).is_cloud() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_AUTONOMY_CLOUD_UNSUPPORTED: authoritative Cloud actor autonomy evaluation is unavailable".into(),
        ));
    }

    let expected_scope = canonical_store_scope(&store.root);
    let db_path = health_db_path(&store.root);
    if !db_path.is_file() {
        if actor_id != "decapod" {
            return Err(error::DecapodError::ValidationError(format!(
                "AUTOREMEDIABLE_VALIDATION_ERROR code=HEALTH_ACTOR_NO_AUDIT severity=transient auto_remediable=true audience=agent agent_action=\"ensure the actor has recorded audit history or initialize it\" user_note=\"Actor audit history missing; the agent should verify the actor's presence or create audit entries.\"\nActor '{actor_id}' has no recorded audit history; autonomy cannot be computed."
            )));
        }
        return Ok(AutonomyStatus {
            actor_id: actor_id.to_string(),
            tier: AutonomyTier::Basic,
            success_count: 0,
            failure_count: 0,
            reasons: vec![
                "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED: no qualified actor-attributed observed proof history; repository health does not transfer to individual actors (advisory only, grants no authority)".to_string(),
            ],
            advisory_only: true,
            authoritative_grant: false,
            evidence_code: "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED".to_string(),
            scope: expected_scope,
            evaluated_at_epoch_s: now_secs,
            attributed_claims: Vec::new(),
            unqualified_counts: ActorEvidenceUnqualifiedCounts::default(),
        });
    }

    let bridge = DactylBridge::open_canonical(&store.root, AccessMode::ReadOnly)?;
    let limits = SnapshotLimits {
        queries: 8,
        rows: 50_000,
        result_bytes: 16 * 1024 * 1024,
        ..SnapshotLimits::default()
    };

    let mut known_actors: HashSet<String> = HashSet::new();
    known_actors.insert("decapod".to_string());
    let mut proof_rows: Vec<ProofEvent> = Vec::new();
    let mut attributions: HashMap<String, ObservedProofAttribution> = HashMap::new();
    let mut revoked_ids: HashSet<String> = HashSet::new();

    bridge.inspect_snapshot(limits, &mut |reader| {
        let tables = reader.read(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name IN ('events','proof_events')",
            &[],
        )?;
        let mut has_events = false;
        let mut has_proof_events = false;
        for row in tables.as_slice() {
            match snapshot_text(row, 0)?.as_str() {
                "events" => has_events = true,
                "proof_events" => has_proof_events = true,
                _ => {}
            }
        }

        if has_events {
            let actor_rows = reader.read(
                "SELECT DISTINCT actor FROM events WHERE stream IN ('broker','assurance','todo') AND actor IS NOT NULL AND actor != ''",
                &[],
            )?;
            for row in actor_rows.as_slice() {
                known_actors.insert(snapshot_text(row, 0)?);
            }

            let attr_rows = reader.read(
                "SELECT event_type, actor, COALESCE(subject_id, ''), payload FROM events WHERE stream = 'assurance' AND event_type IN ('health.proof.observed','health.proof.revoked') ORDER BY seq ASC",
                &[],
            )?;
            for row in attr_rows.as_slice() {
                let ev_type = snapshot_text(row, 0)?;
                let actor = snapshot_text(row, 1)?;
                let subject_id = snapshot_text(row, 2)?;
                let payload_str = snapshot_text(row, 3)?;
                let payload: serde_json::Value =
                    serde_json::from_str(&payload_str).unwrap_or(serde_json::Value::Null);
                let proof_event_id = payload
                    .get("proof_event_id")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .unwrap_or(subject_id);
                if ev_type == "health.proof.revoked" {
                    if !proof_event_id.is_empty() {
                        revoked_ids.insert(proof_event_id);
                    }
                } else if ev_type == "health.proof.observed" && !proof_event_id.is_empty() {
                    let provenance = payload
                        .get("provenance")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let scope = payload
                        .get("scope")
                        .and_then(|v| v.as_str())
                        .map(ToOwned::to_owned);
                    attributions.entry(proof_event_id).or_insert(ObservedProofAttribution {
                        actor,
                        provenance,
                        scope,
                    });
                }
            }
        }

        if has_proof_events {
            let rows = reader.read(
                "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events ORDER BY event_id ASC",
                &[],
            )?;
            for row in rows.as_slice() {
                proof_rows.push(ProofEvent {
                    event_id: snapshot_text(row, 0)?,
                    claim_id: snapshot_text(row, 1)?,
                    ts: snapshot_text(row, 2)?,
                    surface: snapshot_text(row, 3)?,
                    result: snapshot_text(row, 4)?,
                    sla_seconds: row.values[5].as_i64().ok_or_else(|| {
                        DactylError::Conversion("Invalid canonical health evidence SLA".into())
                    })?,
                });
            }
        }
        Ok(())
    })?;

    if !known_actors.contains(actor_id) {
        return Err(error::DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=HEALTH_ACTOR_NO_AUDIT severity=transient auto_remediable=true audience=agent agent_action=\"ensure the actor has recorded audit history or initialize it\" user_note=\"Actor audit history missing; the agent should verify the actor's presence or create audit entries.\"\nActor '{actor_id}' has no recorded audit history; autonomy cannot be computed."
        )));
    }

    let mut unqualified = ActorEvidenceUnqualifiedCounts::default();
    let mut actor_claims: BTreeMap<String, Vec<ProofEvent>> = BTreeMap::new();
    let mut seen_event_ids: HashSet<String> = HashSet::new();

    for pe in proof_rows {
        let Some(attr) = attributions.get(&pe.event_id) else {
            // Unattributed proof events stay in repository claim health only;
            // they never credit individual actors.
            unqualified.missing_attribution += 1;
            continue;
        };
        if attr.actor != actor_id {
            continue;
        }
        if revoked_ids.contains(&pe.event_id) {
            unqualified.revoked += 1;
            continue;
        }
        if attr.provenance != "observed_execution" {
            unqualified.self_asserted += 1;
            continue;
        }
        if let Some(ref ev_scope) = attr.scope
            && !ev_scope.is_empty()
            && ev_scope != &expected_scope
        {
            unqualified.cross_scope += 1;
            continue;
        }
        if !seen_event_ids.insert(pe.event_id.clone()) {
            unqualified.duplicate_ignored += 1;
            continue;
        }
        actor_claims
            .entry(pe.claim_id.clone())
            .or_default()
            .push(pe);
    }

    let mut success_count = 0usize;
    let mut failure_count = 0usize;
    let mut attributed_claims = Vec::new();

    for (claim_id, claim_events) in actor_claims {
        let eval = evaluate_health(&claim_id, &claim_events, now_secs);
        match eval.state {
            HealthState::VERIFIED => {
                success_count += 1;
                attributed_claims.push(claim_id);
            }
            HealthState::CONTRADICTED => {
                failure_count += 1;
                attributed_claims.push(claim_id);
            }
            HealthState::STALE => {
                unqualified.expired_or_stale += 1;
            }
            HealthState::ASSERTED => {}
        }
    }

    let mut reasons = Vec::new();
    let (tier, evidence_code) = if success_count == 0 && failure_count == 0 {
        reasons.push(
            "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED: no qualified actor-attributed observed proof history for this actor; repository claim health does not transfer to individual actors (advisory only, grants no authority)".to_string(),
        );
        (AutonomyTier::Basic, "HEALTH_ACTOR_EVIDENCE_UNQUALIFIED")
    } else if failure_count > 0 {
        reasons.push(format!(
            "Actor-attributed contradicted claims detected ({failure_count}); restricted to Basic (advisory only, grants no authority)"
        ));
        (AutonomyTier::Basic, "HEALTH_ACTOR_EVIDENCE_QUALIFIED")
    } else if success_count >= 5 {
        reasons.push(format!(
            "Actor-attributed verified claim count ({success_count}) meets Verified threshold (advisory only, grants no authority)"
        ));
        (AutonomyTier::Verified, "HEALTH_ACTOR_EVIDENCE_QUALIFIED")
    } else {
        reasons.push(format!(
            "Actor-attributed verified claim count ({success_count}) below Verified threshold (advisory only, grants no authority)"
        ));
        (AutonomyTier::Basic, "HEALTH_ACTOR_EVIDENCE_QUALIFIED")
    };

    Ok(AutonomyStatus {
        actor_id: actor_id.to_string(),
        tier,
        success_count,
        failure_count,
        reasons,
        advisory_only: true,
        authoritative_grant: false,
        evidence_code: evidence_code.to_string(),
        scope: expected_scope,
        evaluated_at_epoch_s: now_secs,
        attributed_claims,
        unqualified_counts: unqualified,
    })
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

pub fn claim_schema() -> serde_json::Value {
    serde_json::json!({
        "name": "claim",
        "version": "0.1.0",
        "description": "Manage claims in the Health Engine",
        "commands": [
            { "name": "add", "parameters": ["id", "subject", "kind", "provenance"] }
        ],
        "storage": ["decapod.db"]
    })
}

pub fn proof_schema() -> serde_json::Value {
    serde_json::json!({
        "name": "proof",
        "version": "0.1.0",
        "description": "Record proof events in the Health Engine",
        "commands": [
            { "name": "record", "parameters": ["claim_id", "surface", "result", "sla"] }
        ],
        "storage": ["decapod.db"]
    })
}

pub fn health_inspection_json_schema() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": HEALTH_INSPECTION_SCHEMA_VERSION,
        "type": "object",
        "required": [
            "schema",
            "inspection_status",
            "read_only",
            "cache_refreshed",
            "authoritative_readiness",
            "snapshot_consistency",
            "scope",
            "evaluated_at_epoch_s"
        ],
        "properties": {
            "schema": { "const": HEALTH_INSPECTION_SCHEMA_VERSION },
            "inspection_status": { "const": "ok" },
            "read_only": { "const": true },
            "cache_refreshed": { "const": false },
            "authoritative_readiness": { "const": false },
            "snapshot_consistency": { "const": "single_read_transaction" },
            "scope": { "type": "string" },
            "evaluated_at_epoch_s": { "type": "integer" },
            "claim": { "$ref": "#/$defs/claim_inspection" },
            "limit": { "type": "integer", "minimum": 1, "maximum": INSPECTION_MAX_CLAIMS },
            "returned": { "type": "integer", "minimum": 0 },
            "claims": {
                "type": "array",
                "items": { "$ref": "#/$defs/claim_inspection" }
            },
            "truncated": { "type": "boolean" },
            "scan_limited": { "type": "boolean" },
            "next_after": { "type": ["string", "null"] }
        },
        "$defs": {
            "claim_inspection": {
                "type": "object",
                "required": [
                    "claim_id",
                    "subject",
                    "kind",
                    "matched_by",
                    "state",
                    "reason_code",
                    "reason",
                    "applicable_proof_at",
                    "freshness_until",
                    "verified",
                    "evidence_present",
                    "applicable_proof_count",
                    "proof_event_ids",
                    "proof_event_ids_truncated"
                ],
                "properties": {
                    "claim_id": { "type": "string" },
                    "subject": { "type": "string" },
                    "kind": { "type": "string" },
                    "matched_by": { "type": "string", "enum": ["exact_id", "subject_alias"] },
                    "state": { "type": "string", "enum": ["ASSERTED", "STALE", "CONTRADICTED", "VERIFIED"] },
                    "reason_code": { "type": "string" },
                    "reason": { "type": "string" },
                    "applicable_proof_at": { "type": ["integer", "null"] },
                    "freshness_until": { "type": ["integer", "null"] },
                    "verified": { "type": "boolean" },
                    "evidence_present": { "type": "boolean" },
                    "applicable_proof_count": { "type": "integer", "minimum": 0 },
                    "proof_event_ids": {
                        "type": "array",
                        "maxItems": INSPECTION_MAX_REFERENCES,
                        "items": { "type": "string" }
                    },
                    "proof_event_ids_truncated": { "type": "boolean" }
                }
            }
        }
    })
}

pub fn health_schema() -> serde_json::Value {
    serde_json::json!({
        "name": "health",
        "version": "0.3.0",
        "description": "Health Engine: claims, proofs, read-only claim inspection, system summary, and agent autonomy",
        "inspection_schema": HEALTH_INSPECTION_SCHEMA_VERSION,
        "commands": [
            { "name": "claim", "parameters": ["id", "subject", "kind", "provenance"] },
            { "name": "proof", "parameters": ["claim_id", "surface", "result", "sla"] },
            { "name": "get", "parameters": ["id"], "description": "Human-readable health status (refreshes advisory cache)" },
            {
                "name": "inspect",
                "rpc_op": "health.inspect",
                "read_only": true,
                "parameters": ["id", "scope"],
                "schema": HEALTH_INSPECTION_SCHEMA_VERSION,
                "description": "Machine-native read-only current-evidence inspection for one claim without refreshing advisory cache"
            },
            {
                "name": "list",
                "rpc_op": "health.list",
                "read_only": true,
                "parameters": ["after", "kind", "state", "subject", "scope", "limit"],
                "schema": HEALTH_INSPECTION_SCHEMA_VERSION,
                "limits": {
                    "default_limit": INSPECTION_DEFAULT_LIMIT,
                    "max_limit": INSPECTION_MAX_CLAIMS,
                    "max_scan_claims": INSPECTION_MAX_SCAN_CLAIMS,
                    "max_proofs_per_claim": INSPECTION_MAX_PROOFS,
                    "max_proof_event_ids": INSPECTION_MAX_REFERENCES
                },
                "description": "Bounded deterministic read-only claim health pagination and filtering without refreshing advisory cache"
            },
            { "name": "summary", "description": "System health overview (formerly heartbeat)" },
            { "name": "autonomy", "parameters": ["id"], "read_only": true, "description": "Advisory actor-attributed autonomy tier (formerly trust)" }
        ],
        "storage": ["decapod.db"],
        "notes": "Summary consolidates heartbeat; Autonomy consolidates trust; inspect/list derive current evidence read-only without mutating health_cache"
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/plugins/health_tests.rs"]
mod tests;
