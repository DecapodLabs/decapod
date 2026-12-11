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
    },
    /// List a bounded, sorted page of current claim health as JSON.
    List {
        #[clap(long)]
        after: Option<String>,
        #[clap(long)]
        kind: Option<String>,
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
            let read = get_health_with_projection_status(store, &id)?;
            println!(
                "Claim: {}\nHealth: {:?}\nReason: {}",
                read.claim_id, read.state, read.reason
            );
            if let Some(degradation) = read.projection_degradation {
                eprintln!(
                    "Warning: ancillary projection '{}' degraded (authoritative evidence complete): {}",
                    degradation.projection, degradation.error
                );
            }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimSyncOutcome {
    Created,
    AlreadyExistsIdempotent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofObservationWriteOutcome {
    Recorded,
    AlreadyRecordedIdempotent,
}

#[derive(Debug, Clone)]
pub struct ObservedProofRecordInput<'a> {
    pub operation_id: &'a str,
    pub actor_id: &'a str,
    pub claim_id: &'a str,
    pub ts: &'a str,
    pub surface: &'a str,
    pub result: &'a str,
    pub sla_seconds: i64,
    pub provenance: &'a str,
    pub scope: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub commit_sha: Option<&'a str>,
    pub proof_definition_digest: Option<&'a str>,
    pub authority: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthProjectionDegradation {
    pub projection: String,
    pub authoritative_complete: bool,
    pub degraded: bool,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReadResult {
    pub claim_id: String,
    pub state: HealthState,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_degradation: Option<HealthProjectionDegradation>,
}

fn reject_cloud_health_store(store: &Store) -> Result<(), error::DecapodError> {
    if DbBroker::new(&store.root).is_cloud() {
        return Err(error::DecapodError::NotImplemented(
            "CLOUD_BACKEND_UNAVAILABLE: health claims and proof_events remain local-only without SQLite fallback in Cloud mode"
                .into(),
        ));
    }
    Ok(())
}

/// Look up the newest executed proof observation in the canonical `verification`
/// event journal for `claim_id` that has not yet been durably recorded in
/// `proof_events`. When present, stale passing rows in `proof_events` must not
/// satisfy `VERIFIED` health or obligation readiness (#2196).
pub(crate) fn find_unreconciled_proof_execution(
    conn: &db::Connection,
    claim_id: &str,
) -> Result<Option<(String, String)>, error::DecapodError> {
    if !conn.has_table("events")? || !conn.has_table("proof_events")? {
        return Ok(None);
    }
    conn.query_row(
        "SELECT e.event_id, e.ts
         FROM events e
         LEFT JOIN proof_events pe ON pe.event_id = e.event_id
         WHERE e.stream = 'verification'
           AND e.event_type = 'proof.executed'
           AND e.subject_kind = 'claim'
           AND e.subject_id = ?1
           AND pe.event_id IS NULL
         ORDER BY e.seq DESC, e.event_id DESC
         LIMIT 1",
        params![claim_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )
    .optional()
    .map_err(error::DecapodError::StorageError)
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
    if let Some((unreconciled_event_id, unreconciled_ts)) =
        find_unreconciled_proof_execution(conn, &claim.id)?
    {
        return Ok((
            HealthState::ASSERTED,
            format!(
                "PROOF_OBSERVATION_UNRECORDED: executed proof observation '{unreconciled_event_id}' (at {unreconciled_ts}) is recorded in the verification journal but missing from authoritative health proof_events; stale prior passes cannot satisfy readiness until reconciled via `decapod govern proof reconcile`"
            ),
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

const INSPECTION_MAX_CLAIMS: usize = 64;
const INSPECTION_MAX_PROOFS: i64 = 4096;
const INSPECTION_MAX_REFERENCES: usize = 8;

#[derive(Serialize)]
struct ClaimInspection {
    claim_id: String,
    #[serde(flatten)]
    health: HealthEvaluation,
    applicable_proof_count: usize,
    proof_event_ids: Vec<String>,
}

fn snapshot_text(row: &Row, index: usize) -> Result<String, DactylError> {
    row.values
        .get(index)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| DactylError::Conversion("Invalid canonical health evidence text".into()))
}

fn inspect_claim(
    reader: &mut dyn SnapshotReader,
    claim_id: String,
    now: i64,
    has_events: bool,
) -> Result<ClaimInspection, DactylError> {
    if has_events {
        let unreconciled = reader.read(
            "SELECT e.event_id, e.ts
             FROM events e
             LEFT JOIN proof_events pe ON pe.event_id = e.event_id
             WHERE e.stream = 'verification'
               AND e.event_type = 'proof.executed'
               AND e.subject_kind = 'claim'
               AND e.subject_id = ?1
               AND pe.event_id IS NULL
             ORDER BY e.seq DESC, e.event_id DESC
             LIMIT 1",
            &[Parameter::Text(claim_id.clone())],
        )?;
        if let Some(row) = unreconciled.as_slice().first() {
            let unrec_id = snapshot_text(row, 0)?;
            let unrec_ts = snapshot_text(row, 1)?;
            return Ok(ClaimInspection {
                claim_id,
                health: HealthEvaluation {
                    state: HealthState::ASSERTED,
                    reason_code: "PROOF_OBSERVATION_UNRECORDED",
                    reason: format!(
                        "Executed proof observation '{unrec_id}' (at {unrec_ts}) is recorded in the verification journal but missing from authoritative health proof_events; reconcile via `decapod govern proof reconcile`"
                    ),
                    applicable_proof_at: None,
                    freshness_until: None,
                },
                applicable_proof_count: 0,
                proof_event_ids: vec![unrec_id],
            });
        }
    }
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
                sla_seconds: row.values[5].as_i64().ok_or_else(|| {
                    DactylError::Conversion("Invalid canonical health evidence SLA".into())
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
    let proof_event_ids = applicable
        .take(INSPECTION_MAX_REFERENCES)
        .map(|event| event.event_id.clone())
        .collect();
    Ok(ClaimInspection {
        claim_id,
        health,
        applicable_proof_count,
        proof_event_ids,
    })
}

pub(crate) fn run_health_inspection(
    command: HealthCommand,
    project_root: &Path,
    store_root: &Path,
) -> Result<(), error::DecapodError> {
    use crate::core::dactyl::DactylBridge;
    use serde_json::json;

    if crate::core::cloud_workspace::is_cloud_project(project_root)
        || DbBroker::new(store_root).is_cloud()
    {
        let msg = if matches!(command, HealthCommand::Autonomy { .. }) {
            "HEALTH_AUTONOMY_CLOUD_UNSUPPORTED: authoritative Cloud actor autonomy evaluation is unavailable"
        } else {
            "HEALTH_INSPECTION_CLOUD_UNSUPPORTED: authoritative Cloud claim inspection is unavailable"
        };
        return Err(error::DecapodError::ValidationError(msg.into()));
    }
    if let HealthCommand::Autonomy { id } = &command {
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
    if let HealthCommand::List { limit, .. } = &command
        && !(1..=INSPECTION_MAX_CLAIMS).contains(limit)
    {
        return Err(error::DecapodError::ValidationError(format!(
            "HEALTH_INSPECTION_INVALID_LIMIT: limit must be 1 through {INSPECTION_MAX_CLAIMS}"
        )));
    }
    if !health_db_path(store_root).is_file() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_STORE_UNAVAILABLE: the Local evidence store does not exist".into(),
        ));
    }
    let bridge = DactylBridge::open_canonical(store_root, AccessMode::ReadOnly)?;
    let limits = SnapshotLimits {
        queries: (INSPECTION_MAX_CLAIMS * 2 + 4) as u64,
        rows: (INSPECTION_MAX_PROOFS as u64 + 2) * INSPECTION_MAX_CLAIMS as u64 + 4,
        result_bytes: 16 * 1024 * 1024,
        ..SnapshotLimits::default()
    };
    let now = crate::now_epoch_secs() as i64;
    let mut report = serde_json::Value::Null;
    bridge.inspect_snapshot(limits, &mut |reader| {
        let catalog = reader.read(
            "SELECT name FROM sqlite_schema WHERE type = 'table'
             AND name IN ('claims','proof_events','events')",
            &[],
        )?;
        let mut has_claims = false;
        let mut has_proof_events = false;
        let mut has_events = false;
        for row in catalog.as_slice() {
            match snapshot_text(row, 0)?.as_str() {
                "claims" => has_claims = true,
                "proof_events" => has_proof_events = true,
                "events" => has_events = true,
                _ => {}
            }
        }
        if !has_claims || !has_proof_events {
            return Err(DactylError::Conversion(
                "HEALTH_STORE_UNINITIALIZED: canonical health tables are unavailable".into(),
            ));
        }
        report = match &command {
            HealthCommand::Inspect { id } => {
                let candidates = reader.read(
                    "SELECT id FROM claims WHERE id = ?1 OR subject = ?1
                     ORDER BY CASE WHEN id = ?1 THEN 0 ELSE 1 END, id LIMIT 2",
                    &[Parameter::Text(id.clone())],
                )?;
                let Some(first) = candidates.as_slice().first() else {
                    return Err(DactylError::Conversion(format!("HEALTH_CLAIM_NOT_FOUND: no claim matches '{id}'")));
                };
                let resolved = snapshot_text(first, 0)?;
                if &resolved != id && candidates.as_slice().len() > 1 {
                    return Err(DactylError::Conversion(format!(
                        "HEALTH_CLAIM_AMBIGUOUS: subject '{id}' identifies multiple claims; use an exact claim ID"
                    )));
                }
                json!({
                    "schema":"decapod.health.inspection.v1",
                    "evaluated_at_epoch_s":now,
                    "claim":inspect_claim(reader, resolved, now, has_events)?,
                })
            }
            HealthCommand::List { after, kind, limit } => {
                let claims = reader.read(
                    "SELECT id FROM claims WHERE (?1 IS NULL OR id > ?1)
                     AND (?2 IS NULL OR kind = ?2) ORDER BY id LIMIT ?3",
                    &[
                        after.as_ref().map_or(Parameter::Null, |value| Parameter::Text(value.clone())),
                        kind.as_ref().map_or(Parameter::Null, |value| Parameter::Text(value.clone())),
                        Parameter::Integer((*limit + 1) as i64),
                    ],
                )?;
                let truncated = claims.as_slice().len() > *limit;
                let observations = claims.as_slice().iter().take(*limit)
                    .map(|row| inspect_claim(reader, snapshot_text(row, 0)?, now, has_events))
                    .collect::<Result<Vec<_>, _>>()?;
                let next_after = if truncated {
                    observations.last().map(|value| &value.claim_id)
                } else {
                    None
                };
                json!({
                    "schema":"decapod.health.inspection.v1",
                    "evaluated_at_epoch_s":now,
                    "claims":observations,
                    "truncated":truncated,
                    "next_after":next_after,
                })
            }
            _ => return Err(DactylError::Conversion("HEALTH_INSPECTION_DISPATCH_REQUIRED".into())),
        };
        Ok(())
    })?;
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
    reject_cloud_health_store(store)?;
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

/// Synchronize a proof claim durably, distinguishing expected idempotent
/// duplicates from mismatched claim identity/provenance (`PROOF_CLAIM_CONFLICT`),
/// invalid claim inputs (`PROOF_CLAIM_INVALID`), policy/scope denials, and
/// storage failures (#2196).
pub fn ensure_claim(
    store: &Store,
    actor: &str,
    id: &str,
    subject: &str,
    kind: &str,
    provenance: &str,
) -> Result<ClaimSyncOutcome, error::DecapodError> {
    reject_cloud_health_store(store)?;
    if id.trim().is_empty() || subject.trim().is_empty() || kind.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "PROOF_CLAIM_INVALID: claim id, subject, and kind must be non-empty".into(),
        ));
    }
    crate::core::storage_contracts::validate_health_claim_write(id, subject, kind, provenance)?;
    let actor = actor.trim();
    let effective_actor = if actor.is_empty() { "decapod" } else { actor };
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let now = now_iso();

    broker.with_transaction(&db_path, effective_actor, None, "health.claim_sync", |conn| {
        conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, [])?;
        let existing = conn
            .query_row(
                "SELECT id, subject, kind, provenance, created_at FROM claims WHERE id = ?1",
                params![id],
                claim_from_row,
            )
            .optional()?;
        if let Some(existing) = existing {
            if existing.subject == subject
                && existing.kind == kind
                && existing.provenance == provenance
            {
                return Ok(ClaimSyncOutcome::AlreadyExistsIdempotent);
            }
            return Err(error::DecapodError::ValidationError(format!(
                "PROOF_CLAIM_CONFLICT: existing claim '{id}' (subject='{}', kind='{}', provenance='{}') disagrees with requested definition (subject='{subject}', kind='{kind}', provenance='{provenance}')",
                existing.subject, existing.kind, existing.provenance
            )));
        }
        conn.execute(
            "INSERT INTO claims(id, subject, kind, provenance, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![id, subject, kind, provenance, now],
        )?;
        Ok(ClaimSyncOutcome::Created)
    })
}

pub fn record_proof(
    store: &Store,
    claim_id: &str,
    surface: &str,
    result: &str,
    sla: i64,
) -> Result<(), error::DecapodError> {
    reject_cloud_health_store(store)?;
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

/// Durably record or idempotently reconcile an observed proof execution using a
/// caller-supplied stable `operation_id` inside one SQLite transaction, followed
/// by independent readback verification (#2196).
///
/// - Same `operation_id` with identical payload -> `AlreadyRecordedIdempotent`.
/// - Same `operation_id` with conflicting payload -> `PROOF_OBSERVATION_CONFLICT`.
/// - Missing/storage/policy errors -> propagated truthfully; never swallowed.
pub fn record_observed_proof_with_operation_id(
    store: &Store,
    input: &ObservedProofRecordInput<'_>,
) -> Result<ProofObservationWriteOutcome, error::DecapodError> {
    reject_cloud_health_store(store)?;
    let op_id = input.operation_id.trim();
    if op_id.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "PROOF_OBSERVATION_INVALID: operation_id must be non-empty".into(),
        ));
    }
    crate::core::storage_contracts::validate_health_proof_write(
        input.claim_id,
        input.surface,
        input.result,
    )?;
    if !matches!(input.result, "pass" | "fail") {
        return Err(error::DecapodError::ValidationError(format!(
            "PROOF_OBSERVATION_INVALID: proof result must be 'pass' or 'fail', got '{}'",
            input.result
        )));
    }
    if proof_timestamp(input.ts).is_none() {
        return Err(error::DecapodError::ValidationError(format!(
            "PROOF_OBSERVATION_INVALID: invalid proof timestamp '{}'",
            input.ts
        )));
    }
    if input.sla_seconds < 0 {
        return Err(error::DecapodError::ValidationError(format!(
            "PROOF_OBSERVATION_INVALID: sla_seconds must be non-negative, got {}",
            input.sla_seconds
        )));
    }
    let actor = input.actor_id.trim();
    if actor.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "HEALTH_ACTOR_REQUIRED: actor_id must be non-empty".into(),
        ));
    }
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);
    let effective_scope = input
        .scope
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| canonical_store_scope(&store.root));
    let mut attr_event = serde_json::json!({
        "event_id": format!("ev_obs_{op_id}"),
        "ts": input.ts,
        "event_type": "health.proof.observed",
        "actor": actor,
        "subject_kind": "claim",
        "subject_id": input.claim_id,
        "operation_id": op_id,
        "proof_event_id": op_id,
        "claim_id": input.claim_id,
        "surface": input.surface,
        "result": input.result,
        "sla_seconds": input.sla_seconds,
        "provenance": input.provenance,
        "scope": effective_scope,
        "task_id": input.task_id,
        "commit_sha": input.commit_sha,
    });
    if let Some(digest) = input.proof_definition_digest
        && let Some(obj) = attr_event.as_object_mut()
    {
        obj.insert(
            "proof_definition_digest".to_string(),
            serde_json::json!(digest),
        );
    }
    if let Some(authority) = input.authority
        && let Some(obj) = attr_event.as_object_mut()
    {
        obj.insert("authority".to_string(), serde_json::json!(authority));
    }

    let outcome = broker.with_transaction(
        &db_path,
        actor,
        None,
        "health.proof_observed",
        |conn| {
            conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, [])?;
            conn.execute(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS, [])?;
            events::ensure_tables(conn)?;

            let existing = conn
                .query_row(
                    "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events WHERE event_id = ?1",
                    params![op_id],
                    |row| {
                        Ok(ProofEvent {
                            event_id: row.get(0)?,
                            claim_id: row.get(1)?,
                            ts: row.get(2)?,
                            surface: row.get(3)?,
                            result: row.get(4)?,
                            sla_seconds: row.get(5)?,
                        })
                    },
                )
                .optional()?;

            let write_outcome = if let Some(existing) = existing {
                if existing.claim_id != input.claim_id
                    || existing.ts != input.ts
                    || existing.surface != input.surface
                    || existing.result != input.result
                    || existing.sla_seconds != input.sla_seconds
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "PROOF_OBSERVATION_CONFLICT: observation '{op_id}' already exists in proof_events with conflicting payload (existing: claim='{}', ts='{}', surface='{}', result='{}', sla={}; incoming: claim='{}', ts='{}', surface='{}', result='{}', sla={})",
                        existing.claim_id,
                        existing.ts,
                        existing.surface,
                        existing.result,
                        existing.sla_seconds,
                        input.claim_id,
                        input.ts,
                        input.surface,
                        input.result,
                        input.sla_seconds
                    )));
                }
                ProofObservationWriteOutcome::AlreadyRecordedIdempotent
            } else {
                conn.execute(
                    "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        op_id,
                        input.claim_id,
                        input.ts,
                        input.surface,
                        input.result,
                        input.sla_seconds
                    ],
                )?;
                ProofObservationWriteOutcome::Recorded
            };

            events::append_on_conn(conn, events::ASSURANCE, &attr_event).map_err(|err| {
                if err.to_string().contains("EVENT_ID_CONFLICT") {
                    error::DecapodError::ValidationError(format!(
                        "PROOF_OBSERVATION_CONFLICT: assurance attribution for observation '{op_id}' conflicts with existing canonical record ({err})"
                    ))
                } else {
                    err
                }
            })?;
            Ok(write_outcome)
        },
    )?;

    // Independent readback on a fresh read connection to verify durable commit.
    let readback = crate::core::pool::global_pool().with_read(&db_path, |conn| {
        conn.query_row(
            "SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events WHERE event_id = ?1",
            params![op_id],
            |row| {
                Ok(ProofEvent {
                    event_id: row.get(0)?,
                    claim_id: row.get(1)?,
                    ts: row.get(2)?,
                    surface: row.get(3)?,
                    result: row.get(4)?,
                    sla_seconds: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(error::DecapodError::StorageError)
    })?;
    match readback {
        Some(row)
            if row.claim_id == input.claim_id
                && row.ts == input.ts
                && row.surface == input.surface
                && row.result == input.result
                && row.sla_seconds == input.sla_seconds =>
        {
            Ok(outcome)
        }
        Some(row) => Err(error::DecapodError::ValidationError(format!(
            "PROOF_OBSERVATION_CONFLICT: independent readback for '{op_id}' disagreed with recorded payload (claim='{}', result='{}')",
            row.claim_id, row.result
        ))),
        None => Err(error::DecapodError::ValidationError(format!(
            "PROOF_OBSERVATION_UNRECORDED: independent readback could not verify committed proof_events row for '{op_id}'"
        ))),
    }
}

/// Record a proof event alongside canonical actor-attributed evidence in the
/// `events` table (`stream = "assurance"`, `event_type = "health.proof.observed"`)
/// within the same transaction (#2193, #2196).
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
    let event_id = crate::core::ulid::new_ulid();
    let now = now_iso();
    let input = ObservedProofRecordInput {
        operation_id: &event_id,
        actor_id,
        claim_id,
        ts: &now,
        surface,
        result,
        sla_seconds: sla,
        provenance,
        scope,
        task_id,
        commit_sha,
        proof_definition_digest: None,
        authority: None,
    };
    let _ = record_observed_proof_with_operation_id(store, &input)?;
    Ok(event_id)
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

/// Derive current authoritative health and attempt a best-effort update of the
/// ancillary `health_cache` projection. If the non-authoritative `health_cache`
/// write fails while authoritative evidence is complete, report the projection
/// degradation truthfully without failing or falsely blocking verified reads (#2196).
pub fn get_health_with_projection_status(
    store: &Store,
    claim_id: &str,
) -> Result<HealthReadResult, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let db_path = health_db_path(&store.root);

    // This read also attempts to refresh the non-authoritative health cache, so
    // it uses a write connection. Do not classify it as a pure `.get` operation.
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

        // Update ancillary cache (non-authoritative projection). Failure here
        // degrades only the cache projection and must not fail authoritative reads.
        let projection_degradation = match conn.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at) VALUES(?1, ?2, ?3, ?4)",
            params![resolved_id, format!("{:?}", state), reason, format!("{now}Z")],
        ) {
            Ok(_) => None,
            Err(err) => Some(HealthProjectionDegradation {
                projection: "health_cache".to_string(),
                authoritative_complete: true,
                degraded: true,
                error: format!("HEALTH_CACHE_PROJECTION_DEGRADED: {err}"),
            }),
        };

        Ok(HealthReadResult {
            claim_id: resolved_id,
            state,
            reason,
            projection_degradation,
        })
    })
}

pub fn get_health(
    store: &Store,
    claim_id: &str,
) -> Result<(HealthState, String), error::DecapodError> {
    let read = get_health_with_projection_status(store, claim_id)?;
    Ok((read.state, read.reason))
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
    let mut unreconciled_claims: HashSet<String> = HashSet::new();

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
            if has_events {
                let unrec_rows = reader.read(
                    "SELECT DISTINCT e.subject_id
                     FROM events e
                     LEFT JOIN proof_events pe ON pe.event_id = e.event_id
                     WHERE e.stream = 'verification'
                       AND e.event_type = 'proof.executed'
                       AND e.subject_kind = 'claim'
                       AND e.subject_id IS NOT NULL
                       AND pe.event_id IS NULL",
                    &[],
                )?;
                for row in unrec_rows.as_slice() {
                    unreconciled_claims.insert(snapshot_text(row, 0)?);
                }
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
        if unreconciled_claims.contains(&claim_id) {
            unqualified.expired_or_stale += 1;
            continue;
        }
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

pub fn health_schema() -> serde_json::Value {
    serde_json::json!({
        "name": "health",
        "version": "0.2.0",
        "description": "Health Engine: claims, proofs, system summary, and agent autonomy",
        "commands": [
            { "name": "claim", "parameters": ["id", "subject", "kind", "provenance"] },
            { "name": "proof", "parameters": ["claim_id", "surface", "result", "sla"] },
            { "name": "get", "parameters": ["id"] },
            { "name": "summary", "description": "System health overview (formerly heartbeat)" },
            { "name": "autonomy", "parameters": ["id"], "description": "Agent autonomy tier (formerly trust)" }
        ],
        "storage": ["decapod.db"],
        "notes": "Summary consolidates heartbeat; Autonomy consolidates trust"
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/plugins/health_tests.rs"]
mod tests;
