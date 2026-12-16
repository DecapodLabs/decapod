//! Human-in-a-pipeline intent intake & external ticket-system binding contract
//! (`decapod.intent.intake.v1`, #2464).
//!
//! Decapod acts as the vendor-neutral governance kernel beneath any external
//! ticket manager or direct human prompt surface. Every external intent URI is
//! strictly validated and evaluated fail-closed through `decapod::core::agent_eval`
//! before admission into Local SQLite or remote Dactyl todo storage (`ref`).
//!
//! Verified proof receipts project outward as strictly read-only status envelopes
//! (`decapod.intent.proof-projection.v1`) without requiring humans to manually
//! drag tickets across boards.

use crate::core::agent_eval::{self, EvalStatus};
use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};

/// Canonical schema version for admitted intent intake envelopes.
pub const INTENT_INTAKE_SCHEMA_VERSION: &str = "decapod.intent.intake.v1";

/// Canonical schema version for read-only outward verified status projections.
pub const PROOF_PROJECTION_SCHEMA_VERSION: &str = "decapod.intent.proof-projection.v1";

const MAX_INTAKE_PROMPT_BYTES: usize = 256 * 1024;
const MAX_PRINCIPAL_BYTES: usize = 256;
const MAX_URI_BYTES: usize = 512;

/// Vendor-neutral classification of where a human intent prompt originated.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum IntentOriginKind {
    Github,
    Jira,
    Linear,
    Gitlab,
    Shortcut,
    Servicenow,
    Prompt,
}

impl IntentOriginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Jira => "jira",
            Self::Linear => "linear",
            Self::Gitlab => "gitlab",
            Self::Shortcut => "shortcut",
            Self::Servicenow => "servicenow",
            Self::Prompt => "prompt",
        }
    }
}

/// Outward status synchronization policy for an admitted external intent.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncPolicy {
    /// Admit intent into Decapod without requesting outward status mirroring.
    #[default]
    IntakeOnly,
    /// Permit strictly read-only outward projection of verified proof receipts
    /// (`commit_sha`, `branch`, `tag`, `validation_epoch`, `pr_url`).
    MirrorVerifiedStatus,
}

impl SyncPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IntakeOnly => "intake_only",
            Self::MirrorVerifiedStatus => "mirror_verified_status",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DecapodError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "intake_only" => Ok(Self::IntakeOnly),
            "mirror_verified_status" => Ok(Self::MirrorVerifiedStatus),
            other => Err(DecapodError::ValidationError(format!(
                "INTENT_INTAKE_SYNC_POLICY_INVALID: unsupported sync_policy '{other}'; expected 'intake_only' or 'mirror_verified_status'"
            ))),
        }
    }
}

/// Parsed and canonicalized external intent URI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsedExternalIntentUri {
    pub canonical_uri: String,
    pub origin_kind: IntentOriginKind,
    pub resource_id: String,
}

/// Fail-closed prompt-safety verdict captured directly from `agent_eval`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptSafetyVerdict {
    pub schema_version: String,
    pub status: String,
    pub prompt_sha256: String,
    pub prompt_bytes: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finding_codes: Vec<String>,
    pub evaluated_by: String,
}

/// Caller input for admitting an external human intent into Decapod.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentIntakeRequest {
    pub external_intent_uri: String,
    pub prompt_text: String,
    pub submitted_by_principal: String,
    #[serde(default)]
    pub sync_policy: SyncPolicy,
}

/// Admitted `decapod.intent.intake.v1` envelope.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IntentIntakeRecord {
    pub schema_version: String,
    pub external_intent_uri: String,
    pub origin_kind: IntentOriginKind,
    pub intent_prompt_sha256: String,
    pub submitted_by_principal: String,
    pub prompt_safety_verdict: PromptSafetyVerdict,
    pub sync_policy: SyncPolicy,
    pub pipeline_mode: String,
    pub admitted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_intent_anchor: Option<String>,
}

/// Verified proof receipt inputs used to project outward read-only status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedProofReceiptInput {
    pub task_id: String,
    pub status: String,
    pub commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub validation_epoch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
}

/// Strictly read-only outward projection of verified proof status for an external ticket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedStatusProjection {
    pub schema_version: String,
    pub external_intent_uri: String,
    pub origin_kind: IntentOriginKind,
    pub sync_policy: SyncPolicy,
    pub task_id: String,
    pub status: String,
    pub commit_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub validation_epoch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    pub read_only_projection: bool,
    pub outbound_mirror_permitted: bool,
}

fn is_positive_digits(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 18
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.bytes().any(|b| b != b'0')
}

fn is_valid_git_slug_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_valid_issue_key_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_valid_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_commit_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && !s.bytes().all(|b| b == b'0')
}

/// Strictly parse and canonicalize a supported external intent URI.
///
/// Supported schemes:
/// - `github:<owner>/<repo>#<number>`
/// - `jira:<PROJECT>-<number>`
/// - `linear:<TEAM>-<number>`
/// - `gitlab:<group[/subgroup...]>/<project>#<number>` (or `!<number>`)
/// - `shortcut:sc-<number>` or `shortcut:<number>`
/// - `servicenow:<PREFIX><digits>` (e.g. `servicenow:INC0012345`)
/// - `prompt:<64-hex-sha256>`
pub fn parse_external_intent_uri(raw: &str) -> Result<ParsedExternalIntentUri, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URI_BYTES {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_URI_INVALID: external_intent_uri must be non-empty and <= 512 bytes"
                .to_string(),
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
    {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_URI_INVALID: external_intent_uri must not contain whitespace or control characters".to_string(),
        ));
    }
    if trimmed.contains("://") || trimmed.contains('@') {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_URI_INVALID: use canonical scheme syntax (e.g. github:owner/repo#123), never raw URLs or embedded credentials".to_string(),
        ));
    }

    let Some((scheme_raw, body)) = trimmed.split_once(':') else {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_URI_INVALID: external_intent_uri must include '<scheme>:<identifier>'"
                .to_string(),
        ));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if body.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "INTENT_INTAKE_URI_INVALID: missing identifier after '{scheme}:'"
        )));
    }

    match scheme.as_str() {
        "github" => {
            let Some((repo_part, num_part)) = body.split_once('#') else {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: github URI must match github:<owner>/<repo>#<number>".to_string(),
                ));
            };
            let mut segs = repo_part.split('/');
            let (Some(owner), Some(repo), None) = (segs.next(), segs.next(), segs.next()) else {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: github URI must match github:<owner>/<repo>#<number>".to_string(),
                ));
            };
            if !is_valid_git_slug_segment(owner)
                || !is_valid_git_slug_segment(repo)
                || !is_positive_digits(num_part)
            {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: invalid github owner, repo, or issue number"
                        .to_string(),
                ));
            }
            let resource_id = format!("{owner}/{repo}#{num_part}");
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("github:{resource_id}"),
                origin_kind: IntentOriginKind::Github,
                resource_id,
            })
        }
        "jira" => {
            let Some((project, num_part)) = body.split_once('-') else {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: jira URI must match jira:<PROJECT>-<number>"
                        .to_string(),
                ));
            };
            if !is_valid_issue_key_prefix(project) || !is_positive_digits(num_part) {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: invalid jira project key or issue number"
                        .to_string(),
                ));
            }
            let canonical_key = format!("{}-{num_part}", project.to_ascii_uppercase());
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("jira:{canonical_key}"),
                origin_kind: IntentOriginKind::Jira,
                resource_id: canonical_key,
            })
        }
        "linear" => {
            let Some((team, num_part)) = body.split_once('-') else {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: linear URI must match linear:<TEAM>-<number>"
                        .to_string(),
                ));
            };
            if !is_valid_issue_key_prefix(team) || !is_positive_digits(num_part) {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: invalid linear team key or issue number"
                        .to_string(),
                ));
            }
            let canonical_key = format!("{}-{num_part}", team.to_ascii_uppercase());
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("linear:{canonical_key}"),
                origin_kind: IntentOriginKind::Linear,
                resource_id: canonical_key,
            })
        }
        "gitlab" => {
            let (project_part, sep, num_part) = if let Some((p, n)) = body.split_once('#') {
                (p, '#', n)
            } else if let Some((p, n)) = body.split_once('!') {
                (p, '!', n)
            } else {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: gitlab URI must match gitlab:<group>/<project>#<number> or !<number>".to_string(),
                ));
            };
            let segments: Vec<&str> = project_part.split('/').collect();
            if segments.len() < 2
                || segments.len() > 8
                || !segments.iter().all(|s| is_valid_git_slug_segment(s))
                || !is_positive_digits(num_part)
            {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: invalid gitlab project path or issue/MR number"
                        .to_string(),
                ));
            }
            let resource_id = format!("{project_part}{sep}{num_part}");
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("gitlab:{resource_id}"),
                origin_kind: IntentOriginKind::Gitlab,
                resource_id,
            })
        }
        "shortcut" => {
            let num_part = body
                .strip_prefix("sc-")
                .or_else(|| body.strip_prefix("SC-"))
                .unwrap_or(body);
            if !is_positive_digits(num_part) {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: shortcut URI must match shortcut:sc-<number> or shortcut:<number>".to_string(),
                ));
            }
            let resource_id = format!("sc-{num_part}");
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("shortcut:{resource_id}"),
                origin_kind: IntentOriginKind::Shortcut,
                resource_id,
            })
        }
        "servicenow" => {
            let upper = body.to_ascii_uppercase();
            let prefix_len = upper.bytes().take_while(|b| b.is_ascii_uppercase()).count();
            let prefix = &upper[..prefix_len];
            let digits = &upper[prefix_len..];
            if !(2..=8).contains(&prefix.len())
                || !(4..=12).contains(&digits.len())
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: servicenow URI must match servicenow:<PREFIX><digits> (e.g. servicenow:INC0012345)".to_string(),
                ));
            }
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("servicenow:{upper}"),
                origin_kind: IntentOriginKind::Servicenow,
                resource_id: upper,
            })
        }
        "prompt" => {
            if !is_valid_hex_sha256(body) {
                return Err(DecapodError::ValidationError(
                    "INTENT_INTAKE_URI_INVALID: prompt URI must match prompt:<64-hex-sha256>"
                        .to_string(),
                ));
            }
            let lower = body.to_ascii_lowercase();
            Ok(ParsedExternalIntentUri {
                canonical_uri: format!("prompt:{lower}"),
                origin_kind: IntentOriginKind::Prompt,
                resource_id: lower,
            })
        }
        _ => Err(DecapodError::ValidationError(format!(
            "INTENT_INTAKE_URI_UNSUPPORTED_SCHEME: unsupported scheme '{scheme}'; supported schemes: github, jira, linear, gitlab, shortcut, servicenow, prompt"
        ))),
    }
}

/// Non-failing helper used by read-only projections (`todo show/list`,
/// `observe.timeline`) to recognize whether a task's `ref` field carries a
/// canonical external intent URI.
pub fn try_extract_external_intent_uri(raw_ref: &str) -> Option<ParsedExternalIntentUri> {
    parse_external_intent_uri(raw_ref).ok()
}

/// Combine task title and optional description into canonical prompt text for
/// prompt-safety evaluation during `todo add --external-intent-uri`.
pub fn combine_task_prompt_text(title: &str, description: &str) -> String {
    let t = title.trim();
    let d = description.trim();
    if d.is_empty() {
        t.to_string()
    } else if t.is_empty() {
        d.to_string()
    } else {
        format!("{t}\n\n{d}")
    }
}

/// Fail-closed intent intake admission enforcing URI syntax, principal validity,
/// and deterministic `agent_eval` prompt-safety gating before any storage write.
pub fn admit_intent_intake(
    request: &IntentIntakeRequest,
) -> Result<IntentIntakeRecord, DecapodError> {
    let parsed = parse_external_intent_uri(&request.external_intent_uri)?;

    if request.prompt_text.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_PROMPT_EMPTY: prompt_text must be non-empty before admission"
                .to_string(),
        ));
    }
    if request.prompt_text.len() > MAX_INTAKE_PROMPT_BYTES {
        return Err(DecapodError::ValidationError(format!(
            "INTENT_INTAKE_PROMPT_TOO_LARGE: prompt_text exceeds {MAX_INTAKE_PROMPT_BYTES} bytes"
        )));
    }

    let principal = request.submitted_by_principal.trim();
    if principal.is_empty()
        || principal.len() > MAX_PRINCIPAL_BYTES
        || principal.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(DecapodError::ValidationError(
            "INTENT_INTAKE_PRINCIPAL_INVALID: submitted_by_principal must be non-empty and free of control characters".to_string(),
        ));
    }

    // Fail-closed prompt-safety gate executed directly by the kernel.
    let eval = agent_eval::evaluate_prompt(&request.prompt_text);
    let finding_codes: Vec<String> = eval.findings.iter().map(|f| f.code.clone()).collect();

    if parsed.origin_kind == IntentOriginKind::Prompt && parsed.resource_id != eval.prompt_sha256 {
        return Err(DecapodError::ValidationError(format!(
            "INTENT_INTAKE_PROMPT_DIGEST_MISMATCH: prompt URI digest '{}' does not match evaluated prompt_sha256 '{}'",
            parsed.resource_id, eval.prompt_sha256
        )));
    }

    if eval.status != EvalStatus::Allow {
        return Err(DecapodError::ValidationError(format!(
            "INTENT_INTAKE_PROMPT_SAFETY_BLOCKED: prompt failed safety gate ({}); human review required before admission",
            finding_codes.join(", ")
        )));
    }

    let verdict = PromptSafetyVerdict {
        schema_version: eval.schema_version,
        status: "allow".to_string(),
        prompt_sha256: eval.prompt_sha256.clone(),
        prompt_bytes: eval.prompt_bytes,
        finding_codes,
        evaluated_by: "decapod::core::agent_eval".to_string(),
    };

    Ok(IntentIntakeRecord {
        schema_version: INTENT_INTAKE_SCHEMA_VERSION.to_string(),
        external_intent_uri: parsed.canonical_uri,
        origin_kind: parsed.origin_kind,
        intent_prompt_sha256: eval.prompt_sha256,
        submitted_by_principal: principal.to_string(),
        prompt_safety_verdict: verdict,
        sync_policy: request.sync_policy,
        pipeline_mode: "zero_interactability".to_string(),
        admitted: true,
        bound_task_id: None,
        bound_intent_anchor: None,
    })
}

/// Build a strictly read-only outward status projection from an admitted intent
/// and a verified proof receipt (#2464).
///
/// Outward mirroring is permitted ONLY when `sync_policy == MirrorVerifiedStatus`
/// AND the receipt carries a valid immutable `commit_sha` plus non-empty `validation_epoch`.
pub fn build_verified_status_projection(
    intake: &IntentIntakeRecord,
    receipt: &VerifiedProofReceiptInput,
) -> Result<VerifiedStatusProjection, DecapodError> {
    if !intake.admitted || intake.prompt_safety_verdict.status != "allow" {
        return Err(DecapodError::ValidationError(
            "INTENT_PROJECTION_UNADMITTED: cannot project status for an unadmitted intent"
                .to_string(),
        ));
    }
    if receipt.task_id.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "INTENT_PROJECTION_TASK_MISSING: task_id is required".to_string(),
        ));
    }
    if !is_valid_commit_sha(receipt.commit_sha.trim()) {
        return Err(DecapodError::ValidationError(
            "INTENT_PROJECTION_COMMIT_INVALID: commit_sha must be a full lowercase hex Git OID"
                .to_string(),
        ));
    }
    if receipt.validation_epoch.trim().is_empty() {
        return Err(DecapodError::ValidationError(
            "INTENT_PROJECTION_EPOCH_MISSING: validation_epoch is required for verified status projection".to_string(),
        ));
    }
    if let Some(ref url) = receipt.pr_url
        && !url.starts_with("https://")
    {
        return Err(DecapodError::ValidationError(
            "INTENT_PROJECTION_PR_URL_INVALID: pr_url must use https://".to_string(),
        ));
    }

    let outbound_mirror_permitted = intake.sync_policy == SyncPolicy::MirrorVerifiedStatus;

    Ok(VerifiedStatusProjection {
        schema_version: PROOF_PROJECTION_SCHEMA_VERSION.to_string(),
        external_intent_uri: intake.external_intent_uri.clone(),
        origin_kind: intake.origin_kind,
        sync_policy: intake.sync_policy,
        task_id: receipt.task_id.trim().to_string(),
        status: receipt.status.trim().to_string(),
        commit_sha: receipt.commit_sha.trim().to_string(),
        branch: receipt
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        tag: receipt
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        validation_epoch: receipt.validation_epoch.trim().to_string(),
        pr_url: receipt
            .pr_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        read_only_projection: true,
        outbound_mirror_permitted,
    })
}
