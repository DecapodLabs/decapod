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
        matches!(self, Self::Inspect { .. } | Self::List { .. })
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

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AutonomyStatus {
    pub actor_id: String,
    pub tier: AutonomyTier,
    pub success_count: usize,
    pub failure_count: usize,
    pub reasons: Vec<String>,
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
        return Err(error::DecapodError::ValidationError(
            "HEALTH_INSPECTION_CLOUD_UNSUPPORTED: authoritative Cloud claim inspection is unavailable".into(),
        ));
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
        queries: (INSPECTION_MAX_CLAIMS + 3) as u64,
        rows: (INSPECTION_MAX_PROOFS as u64 + 2) * INSPECTION_MAX_CLAIMS as u64 + 4,
        result_bytes: 16 * 1024 * 1024,
        ..SnapshotLimits::default()
    };
    let now = crate::now_epoch_secs() as i64;
    let mut report = serde_json::Value::Null;
    bridge.inspect_snapshot(limits, &mut |reader| {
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
                    "claim":inspect_claim(reader, resolved, now)?,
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
                    .map(|row| inspect_claim(reader, snapshot_text(row, 0)?, now))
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

pub fn get_autonomy(store: &Store, actor_id: &str) -> Result<AutonomyStatus, error::DecapodError> {
    initialize_health_db(&store.root)?;

    // Validate actor_id exists in audit history to prevent spoofing
    let mut known_actors = std::collections::HashSet::new();
    known_actors.insert("decapod".to_string());
    for actor in events::actors(&store.root, events::BROKER)? {
        known_actors.insert(actor);
    }

    if !known_actors.contains(actor_id) {
        return Err(error::DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=HEALTH_ACTOR_NO_AUDIT severity=transient auto_remediable=true audience=agent agent_action=\"ensure the actor has recorded audit history or initialize it\" user_note=\"Actor audit history missing; the agent should verify the actor's presence or create audit entries.\"\nActor '{actor_id}' has no recorded audit history; autonomy cannot be computed."
        )));
    }

    // Compute autonomy from proof history
    let all_health = get_all_health(store)?;
    let mut success_count = 0;
    let mut failure_count = 0;

    for (_, state, _) in all_health {
        match state {
            HealthState::VERIFIED => success_count += 1,
            HealthState::CONTRADICTED => failure_count += 1,
            _ => {}
        }
    }

    let mut reasons = Vec::new();
    let tier = if failure_count > 0 {
        reasons.push("Contradicted claims detected; restricted to Basic".to_string());
        AutonomyTier::Basic
    } else if success_count >= 5 {
        reasons.push(format!(
            "Verified success count ({success_count}) exceeds threshold"
        ));
        AutonomyTier::Verified
    } else {
        reasons.push("Insufficient verified history for Verified tier".to_string());
        AutonomyTier::Basic
    };

    Ok(AutonomyStatus {
        actor_id: actor_id.to_string(),
        tier,
        success_count,
        failure_count,
        reasons,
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
