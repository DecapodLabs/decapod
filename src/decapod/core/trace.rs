use crate::core::error::DecapodError;
use crate::core::events;
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;
use std::sync::LazyLock;

#[derive(Debug, Serialize, Deserialize)]
pub struct TraceEvent {
    pub trace_id: String,
    pub ts: String,
    pub actor: String,
    pub op: String,
    pub request: Value,
    pub response: Value,
}

/// Patterns that detect secrets in string content.
static SECRET_PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        // AWS Access Key ID
        (
            Regex::new(r"(A3T[A-Z0-9]|AKIA|AGPA|AIDA|AROA|AIPA|ANPA|ANVA|ASIA)[0-9A-Z]{16}")
                .unwrap(),
            "[AWS_KEY_REDACTED]",
        ),
        // AWS Secret Access Key (40-char base64 near "aws")
        (
            Regex::new(r#"(?i)aws[^=]*=\s*['"]?[0-9a-zA-Z/+=]{40}['"]?"#).unwrap(),
            "[AWS_SECRET_REDACTED]",
        ),
        // GitHub tokens (ghp_, gho_, ghu_, ghs_, ghr_)
        (
            Regex::new(r"(ghp|gho|ghu|ghs|ghr)_[a-zA-Z0-9_]{36,255}").unwrap(),
            "[GITHUB_TOKEN_REDACTED]",
        ),
        // Bearer tokens
        (
            Regex::new(r"(?i)bearer\s+[a-zA-Z0-9_\-\.]{20,}").unwrap(),
            "[BEARER_REDACTED]",
        ),
        // PEM private keys (full block)
        (
            Regex::new(r"-----BEGIN (?:RSA |DSA |EC |OPENSSH )?PRIVATE KEY-----[\s\S]*?-----END (?:RSA |DSA |EC |OPENSSH )?PRIVATE KEY-----").unwrap(),
            "[PEM_KEY_REDACTED]",
        ),
        // PEM header alone (in case value is truncated)
        (
            Regex::new(r"-----BEGIN (?:RSA |DSA |EC |OPENSSH )?PRIVATE KEY-----").unwrap(),
            "[PEM_KEY_REDACTED]",
        ),
        // Connection strings (postgres://, mysql://, mongodb://, redis://)
        (
            Regex::new(r#"(?i)(postgres|mysql|mongodb|redis)://[^\s'"]+:[^\s'"]+@[^\s'"]+"#)
                .unwrap(),
            "[CONNECTION_STRING_REDACTED]",
        ),
        // Generic API key assignments
        (
            Regex::new(
                r#"(?i)(api[_-]?key|apikey|api_secret|secret[_-]?key)['"]?\s*[:=]\s*['"]?[a-zA-Z0-9_\-]{20,}['"]?"#,
            )
            .unwrap(),
            "[API_KEY_REDACTED]",
        ),
        // Generic password assignments
        (
            Regex::new(r#"(?i)(password|passwd|pwd)['"]?\s*[:=]\s*['"]?[^\s'"]{8,}['"]?"#)
                .unwrap(),
            "[PASSWORD_REDACTED]",
        ),
    ]
});

/// Redact secrets from a plain string value.
pub fn redact_string(input: &str) -> String {
    let mut result = input.to_string();
    for (pattern, replacement) in SECRET_PATTERNS.iter() {
        result = pattern.replace_all(&result, *replacement).to_string();
    }
    result
}

/// Recursively redact a JSON value.
///
/// - Keys that look sensitive (token, secret, password, api_key, authorization)
///   are replaced wholesale with `[REDACTED]`.
/// - String values are scanned for secret patterns (AWS keys, GitHub tokens,
///   bearer tokens, PEM keys, connection strings, API keys, passwords).
pub fn redact(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut redacted_map = Map::new();
            for (key, val) in map {
                let lower_key = key.to_lowercase();
                if lower_key.contains("token")
                    || lower_key.contains("secret")
                    || lower_key.contains("password")
                    || lower_key.contains("api_key")
                    || lower_key.contains("authorization")
                {
                    redacted_map.insert(key, Value::String("[REDACTED]".to_string()));
                } else {
                    redacted_map.insert(key, redact(val));
                }
            }
            Value::Object(redacted_map)
        }
        Value::Array(vec) => Value::Array(vec.into_iter().map(redact).collect()),
        Value::String(s) => Value::String(redact_string(&s)),
        other => other,
    }
}

const STATE_TRACES_FILE: &str = "state-traces.jsonl";

pub fn append_trace(project_root: &Path, event: TraceEvent) -> Result<(), DecapodError> {
    if crate::core::cloud_workspace::is_cloud_project(project_root) {
        return Ok(());
    }
    let redacted_event = TraceEvent {
        trace_id: event.trace_id,
        ts: event.ts,
        actor: event.actor,
        op: event.op,
        request: redact(event.request),
        response: redact(event.response),
    };

    if crate::core::state_runtime::is_state_project(project_root) {
        use fs2::FileExt;
        use std::io::Write;
        let data_dir = project_root.join(".decapod/data");
        crate::core::fs_permissions::ensure_storage_dir(&data_dir)?;
        let trace_path = data_dir.join(STATE_TRACES_FILE);
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true).read(true);
        let mut file = crate::core::fs_permissions::open_storage_file(&trace_path, &mut opts)?;
        file.lock_exclusive()?;
        let line = serde_json::to_string(&redacted_event)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        let write_res = writeln!(file, "{line}").and_then(|()| file.flush());
        let _ = file.unlock();
        write_res?;
        return Ok(());
    }

    let value = serde_json::to_value(&redacted_event)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    events::append(&project_root.join(".decapod/data"), events::TRACES, &value)?;

    Ok(())
}

pub fn get_last_traces(project_root: &Path, n: usize) -> Result<Vec<String>, DecapodError> {
    if crate::core::cloud_workspace::is_cloud_project(project_root) {
        return Ok(vec![]);
    }
    if crate::core::state_runtime::is_state_project(project_root) {
        let trace_path = project_root.join(".decapod/data").join(STATE_TRACES_FILE);
        if !trace_path.is_file() {
            return Ok(vec![]);
        }
        let raw = std::fs::read_to_string(&trace_path)?;
        let mut lines: Vec<String> = raw
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(ToString::to_string)
            .collect();
        if lines.len() > n {
            lines = lines.split_off(lines.len() - n);
        }
        return Ok(lines);
    }
    let path = events::canonical_db_path(&project_root.join(".decapod/data"));
    if !path.exists() {
        return Ok(vec![]);
    }
    let conn = crate::core::db::db_connect_for_validate(&path.to_string_lossy())?;
    if !conn.has_table("events")? {
        return Ok(vec![]);
    }
    let mut stmt = conn
        .prepare(
            "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload \
             FROM events WHERE stream = 'traces' ORDER BY seq DESC LIMIT ?1",
        )
        .map_err(DecapodError::StorageError)?;
    let rows = stmt
        .query_map([n as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(DecapodError::StorageError)?;
    let mut lines = Vec::new();
    for row in rows {
        let (event_id, ts, event_type, actor, subject_kind, subject_id, raw_payload) =
            row.map_err(DecapodError::StorageError)?;
        let reconstructed = events::reconstruct_stored_payload(
            events::TRACES,
            &event_id,
            &ts,
            &event_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw_payload,
        )?;
        let serialized = serde_json::to_string(&reconstructed)
            .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
        lines.push(serialized);
    }
    lines.reverse();
    Ok(lines)
}
#[cfg(test)]
#[path = "../../../tests/unit/core/trace_tests.rs"]
mod tests;
