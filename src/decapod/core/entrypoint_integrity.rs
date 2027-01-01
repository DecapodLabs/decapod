//! Release-bound integrity for the generated agent entrypoints.
//!
//! `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, and `CODEX.md` are Decapod-owned
//! templates. Agents and humans must not hand-edit them. The only permitted
//! on-disk form is the exact template body plus release/fingerprint headers
//! for the evaluating Decapod binary under the normal release policy. Source
//! development policy can permit version drift while retaining exact committed
//! source templates and version-bound fingerprints. Payload edits and mode-only
//! changes fail validation via the entrypoint commit-discipline gate.
//!
//! The expected fingerprints in this module are release artifact data. They
//! are deliberately not derived from the entrypoint files being validated.
//! Source templates use the bounded immutable reader in `history`.

#[path = "entrypoint_integrity/history.rs"]
mod history;
#[cfg(test)]
pub(crate) use history::development_source_fixture;
pub(crate) use history::{
    ensure_ungrafted, format_git_timeout_under_load, git as history_git,
    resolve_git_cat_file_timeout, validate_committed_history, validate_committed_history_with,
};

use crate::core::{assets, error};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

pub const ENTRYPOINT_FILES: [&str; 4] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"];
pub const RELEASE_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASE_MARKER: &str = "<!-- decapod-release:";
const FINGERPRINT_MARKER: &str = "<!-- decapod-fingerprint:";
const LEGACY_BINARY_MARKER: &str = "<!-- decapod-binary-sha256:";
const FINGERPRINT_PLACEHOLDER: &str = "<fingerprint>";
pub const USER_AUTHORED_START: &str = "<!-- decapod-user-authored-start -->";
pub const USER_AUTHORED_END: &str = "<!-- decapod-user-authored-end -->";

/// Split an entrypoint file into `(managed_prefix, optional_user_authored_block)`.
///
/// The managed prefix is validated byte-for-byte against the Decapod release pin and
/// fingerprint. An optional trailing `<!-- decapod-user-authored-start --> ... <!-- decapod-user-authored-end -->`
/// block is preserved verbatim across repeated `decapod init` and upgrade runs (#2622).
pub fn split_managed_and_user_authored(content: &str) -> Result<(&str, Option<&str>), FindingKind> {
    let Some(start_idx) = content.find(USER_AUTHORED_START) else {
        if content.contains(USER_AUTHORED_END) {
            return Err(FindingKind::PayloadModified);
        }
        return Ok((content, None));
    };
    let rest = &content[start_idx..];
    let Some(end_rel) = rest.find(USER_AUTHORED_END) else {
        return Err(FindingKind::PayloadModified);
    };
    let end_idx = start_idx + end_rel + USER_AUTHORED_END.len();
    let trailing = &content[end_idx..];
    if !trailing.trim().is_empty() {
        return Err(FindingKind::PayloadModified);
    }
    let managed = &content[..start_idx];
    let user_block = content[start_idx..end_idx].trim_end_matches('\n');
    Ok((managed, Some(user_block)))
}

/// Merge a newly rendered Decapod-managed entrypoint with any user-authored block from `existing`.
pub fn merge_managed_with_user_authored(managed: &str, existing: &str) -> String {
    if let Ok((_, Some(user_block))) = split_managed_and_user_authored(existing) {
        let mut out = managed.to_string();
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(user_block);
        out.push('\n');
        out
    } else {
        managed.to_string()
    }
}

// Private development policy: no CLI flag, generated default, schema or agent
// guidance advertises it. Configuration is still part of exact proof material.
fn development_alignment(
    root: &Path,
    surface: &str,
    content: &str,
) -> Result<Option<bool>, String> {
    history::development_template(root, surface)
        .map(|body| body.map(|body| valid_versioned_source_entrypoint(surface, content, &body)))
}

/// Internal currency decision; this grants no exception to body or fingerprint
/// integrity. Every surface must satisfy the same scoped source policy.
#[doc(hidden)]
pub fn preserves_source_entrypoint_versions(root: &Path) -> bool {
    use std::io::Read;
    ENTRYPOINT_FILES.iter().all(|surface| {
        let path = root.join(surface);
        if !fs::symlink_metadata(&path)
            .is_ok_and(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
        {
            return false;
        }
        let Ok(file) = fs::File::open(path) else {
            return false;
        };
        let mut content = String::new();
        file.take(1024 * 1024 + 1)
            .read_to_string(&mut content)
            .is_ok()
            && content.len() <= 1024 * 1024
            && matches!(
                development_alignment(root, surface, &content),
                Ok(Some(true))
            )
    })
}

fn valid_versioned_source_entrypoint(surface: &str, content: &str, body: &str) -> bool {
    let Some(first) = content.lines().next() else {
        return false;
    };
    let Some(Ok(release)) = marker_value(first, RELEASE_MARKER) else {
        return false;
    };
    let parts: Vec<_> = release.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|part| {
            part.is_empty()
                || (part.len() > 1 && part.starts_with('0'))
                || !part.bytes().all(|byte| byte.is_ascii_digit())
                || part.parse::<u64>().is_err()
        })
    {
        return false;
    }
    let hash = fingerprint_for_payload(surface, &release, body);
    content
        == format!(
            "<!-- decapod-release: {release} -->\n<!-- decapod-fingerprint: {hash} -->\n{body}"
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrypointExpectation {
    pub surface: &'static str,
    pub fingerprint: String,
}

// Release fingerprints are computed from the installed binary's templates and
// CARGO_PKG_VERSION. A hand-maintained SHA table was a release footgun: every
// version bump required four manual updates or unit tests failed while root
// .md markers lagged. Runtime validate still hard-fails when on-disk markers
// do not match the evaluating release (#1154).
static COMPUTED_ENTRYPOINTS: OnceLock<[String; 4]> = OnceLock::new();

/// Deterministic release manifest for the evaluating Decapod binary.
pub fn expected_entrypoints() -> [EntrypointExpectation; 4] {
    let fps = computed_entrypoints();
    [
        EntrypointExpectation {
            surface: "AGENTS.md",
            fingerprint: fps[0].clone(),
        },
        EntrypointExpectation {
            surface: "CLAUDE.md",
            fingerprint: fps[1].clone(),
        },
        EntrypointExpectation {
            surface: "GEMINI.md",
            fingerprint: fps[2].clone(),
        },
        EntrypointExpectation {
            surface: "CODEX.md",
            fingerprint: fps[3].clone(),
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingKind {
    Missing,
    MetadataMissing,
    MetadataMalformed,
    ReleaseMismatch,
    FingerprintMismatch,
    PayloadModified,
    UnsupportedFileType,
}

impl FindingKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Missing => "entrypoint_missing",
            Self::MetadataMissing => "entrypoint_metadata_missing",
            Self::MetadataMalformed => "entrypoint_metadata_malformed",
            Self::ReleaseMismatch => "entrypoint_release_mismatch",
            Self::FingerprintMismatch => "entrypoint_fingerprint_mismatch",
            Self::PayloadModified => "entrypoint_payload_modified",
            Self::UnsupportedFileType => "entrypoint_unsupported_file_type",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub surface: String,
    pub running_release: String,
    pub declared_release: Option<String>,
    pub expected_fingerprint: String,
    pub observed_fingerprint: Option<String>,
    pub kind: FindingKind,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Governed agent entrypoint integrity failure")?;
        writeln!(f, "Surface: {}", self.surface)?;
        writeln!(f, "Running Decapod release: {}", self.running_release)?;
        writeln!(
            f,
            "Declared Decapod release: {}",
            self.declared_release.as_deref().unwrap_or("<missing>")
        )?;
        writeln!(
            f,
            "Expected entrypoint fingerprint: {}",
            self.expected_fingerprint
        )?;
        writeln!(
            f,
            "Observed entrypoint fingerprint: {}",
            self.observed_fingerprint.as_deref().unwrap_or("<missing>")
        )?;
        writeln!(f, "Finding: {}", self.kind.code())?;
        write!(
            f,
            "Remediation: regenerate the governed entrypoints using the installed Decapod release"
        )
    }
}

pub fn canonical_template(surface: &str) -> Option<String> {
    assets::canonical_template(surface)
}

fn computed_entrypoints() -> &'static [String; 4] {
    COMPUTED_ENTRYPOINTS.get_or_init(|| {
        ENTRYPOINT_FILES.map(|surface| {
            let payload = canonical_template(surface)
                .expect("every governed entrypoint must have a canonical template");
            fingerprint_for_payload(surface, RELEASE_VERSION, &payload)
        })
    })
}

pub fn expected_fingerprint(surface: &str) -> Option<&'static str> {
    let index = ENTRYPOINT_FILES
        .iter()
        .position(|entry| *entry == surface)?;
    Some(computed_entrypoints()[index].as_str())
}

pub fn fingerprint(payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn fingerprint_input(surface: &str, release: &str, payload: &str) -> String {
    format!(
        "decapod-entrypoint:{surface}\n<!-- decapod-release: {release} -->\n<!-- decapod-fingerprint: {FINGERPRINT_PLACEHOLDER} -->\n{payload}"
    )
}

fn fingerprint_for_payload(surface: &str, release: &str, payload: &str) -> String {
    fingerprint(&fingerprint_input(surface, release, payload))
}

pub(crate) fn render_entrypoint_with_body(surface: &str, release: &str, payload: &str) -> String {
    let expected = fingerprint_for_payload(surface, release, payload);
    format!(
        "<!-- decapod-release: {release} -->\n<!-- decapod-fingerprint: {expected} -->\n{payload}"
    )
}

/// Render the canonical entrypoint for an explicit Decapod release.
///
/// Commit-history validation uses this to recognize a release-bound rewrite
/// that was canonical when an earlier Decapod release was installed. The
/// payload is still sourced from the current canonical template, so changing
/// the body or inventing a matching fingerprint does not become valid.
pub fn render_entrypoint_for_release(surface: &str, release: &str) -> Option<String> {
    let payload = canonical_template(surface)?;
    Some(render_entrypoint_with_body(surface, release, &payload))
}

pub fn render_entrypoint(surface: &str) -> Option<String> {
    render_entrypoint_for_release(surface, RELEASE_VERSION)
}

/// Refresh release-bound entrypoints when they do not match the evaluating binary.
///
/// **Always verify; write only on mismatch.**
///
/// - If on-disk content is already byte-identical to [`render_entrypoint`] for
///   this binary's [`RELEASE_VERSION`], do nothing (subsequent project PRs on
///   the same Decapod version produce no entrypoint churn).
/// - If the release pin or fingerprint is stale (project or CI moved to a newer
///   Decapod) **and** the body is still the canonical template, rewrite to the
///   evaluating template so the agent can commit a real pin/fingerprint bump.
/// - Hand-edited (non-canonical) bodies are left alone so validation can hard-fail
///   them via [`validate_entrypoint`] instead of silently overwriting project text.
///
/// Agents must call this path early (validate / workspace entry) so Decapod
/// version alignment is established before implementation work.
pub fn refresh_entrypoint_metadata(project_root: &Path) -> Result<usize, error::DecapodError> {
    let mut updated = 0;
    for surface in ENTRYPOINT_FILES {
        let path = project_root.join(surface);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error::DecapodError::IoError(error)),
        };
        if !metadata.file_type().is_file() {
            continue;
        }

        let existing = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
        let Ok((managed_existing, user_block)) = split_managed_and_user_authored(&existing) else {
            continue;
        };
        if matches!(
            development_alignment(project_root, surface, managed_existing),
            Ok(Some(true))
        ) {
            continue;
        }
        let Some(rendered) = render_entrypoint(surface) else {
            continue;
        };
        let target_rendered = if let Some(ub) = user_block {
            format!("{rendered}{ub}\n")
        } else {
            rendered.clone()
        };
        // Fast path: already matches evaluating release → verify-only, no write.
        if existing == target_rendered {
            continue;
        }

        let mut lines = managed_existing.splitn(3, '\n');
        let Some(first) = lines.next() else {
            continue;
        };
        let Some(second) = lines.next() else {
            continue;
        };
        let Some(payload) = lines.next() else {
            continue;
        };
        let Some(Ok(declared_release)) = marker_value(first, RELEASE_MARKER) else {
            continue;
        };
        // Accept only the current or an exact published prior canonical
        // template body (#2883). A self-computed fingerprint cannot authorize
        // arbitrary hand edits.
        let migrating_previous = assets::recognized_prior_templates(surface)
            .iter()
            .any(|prior| prior == payload);
        if canonical_template(surface).as_deref() != Some(payload) && !migrating_previous {
            continue;
        }

        let declared_fingerprint = marker_value(second, FINGERPRINT_MARKER)
            .and_then(|result| result.ok())
            .unwrap_or_default();
        let fingerprint_valid_for_declared = !declared_fingerprint.is_empty()
            && fingerprint_for_payload(surface, &declared_release, payload) == declared_fingerprint;
        let legacy_binary_marker =
            matches!(marker_value(second, LEGACY_BINARY_MARKER), Some(Ok(_)));
        if migrating_previous && !fingerprint_valid_for_declared {
            continue;
        }
        let release_mismatch = declared_release != RELEASE_VERSION;

        // Rewrite when on-disk pin is stale relative to the evaluating binary:
        // - release pin differs (project upgraded / CI evaluates newer Decapod), or
        // - legacy binary marker still present, or
        // - declared fingerprint is consistent with the declared (older) release
        //   so a pure header migration to the evaluating release is safe.
        // A mismatched fingerprint for the evaluating release is deliberately
        // not auto-healed: it is an operator edit/tamper and must remain
        // visible to validate_entrypoint.
        let should_rewrite =
            release_mismatch || legacy_binary_marker || fingerprint_valid_for_declared;
        if !should_rewrite {
            continue;
        }

        fs::write(&path, target_rendered).map_err(error::DecapodError::IoError)?;
        updated += 1;
    }
    Ok(updated)
}

/// Classify on-disk entrypoint alignment with the evaluating binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrypointAlignment {
    /// Meets the evaluating binary's entrypoint alignment policy.
    MatchesEvaluatingRelease,
    /// Canonical body but stale release pin and/or fingerprint (heal will bump).
    StalePin,
    /// Missing, non-canonical, or otherwise not auto-healable.
    Divergent,
}

/// Inspect whether a surface already matches the evaluating Decapod release.
pub fn classify_entrypoint_alignment(
    project_root: &Path,
    surface: &str,
) -> Result<EntrypointAlignment, error::DecapodError> {
    let path = project_root.join(surface);
    let existing = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(EntrypointAlignment::Divergent);
        }
        Err(error) => return Err(error::DecapodError::IoError(error)),
    };
    let Ok((managed_existing, _)) = split_managed_and_user_authored(&existing) else {
        return Ok(EntrypointAlignment::Divergent);
    };
    let Some(rendered) = render_entrypoint(surface) else {
        return Ok(EntrypointAlignment::Divergent);
    };
    match development_alignment(project_root, surface, managed_existing) {
        Ok(Some(true)) => return Ok(EntrypointAlignment::MatchesEvaluatingRelease),
        Ok(Some(false)) | Err(_) => return Ok(EntrypointAlignment::Divergent),
        Ok(None) => (),
    }
    if managed_existing == rendered {
        return Ok(EntrypointAlignment::MatchesEvaluatingRelease);
    }
    let mut lines = managed_existing.splitn(3, '\n');
    let Some(first) = lines.next() else {
        return Ok(EntrypointAlignment::Divergent);
    };
    let Some(second) = lines.next() else {
        return Ok(EntrypointAlignment::Divergent);
    };
    let Some(payload) = lines.next() else {
        return Ok(EntrypointAlignment::Divergent);
    };
    if canonical_template(surface).as_deref() == Some(payload) {
        return Ok(EntrypointAlignment::StalePin);
    }
    if let Some(Ok(declared_release)) = marker_value(first, RELEASE_MARKER)
        && let Some(Ok(declared_fingerprint)) = marker_value(second, FINGERPRINT_MARKER)
        && assets::recognized_prior_templates(surface)
            .iter()
            .any(|prior| prior == payload)
        && fingerprint_for_payload(surface, &declared_release, payload) == declared_fingerprint
    {
        Ok(EntrypointAlignment::StalePin)
    } else {
        Ok(EntrypointAlignment::Divergent)
    }
}

fn marker_value(line: &str, prefix: &str) -> Option<Result<String, ()>> {
    let line = line.trim_end_matches(['\r', '\n']).trim();
    if !line.starts_with(prefix) {
        return None;
    }
    Some(
        line.strip_prefix(prefix)
            .and_then(|value| value.strip_suffix("-->"))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or(()),
    )
}

fn finding(
    surface: &str,
    kind: FindingKind,
    declared_release: Option<String>,
    observed_fingerprint: Option<String>,
) -> Box<Finding> {
    Box::new(Finding {
        surface: surface.to_string(),
        running_release: RELEASE_VERSION.to_string(),
        declared_release,
        expected_fingerprint: expected_fingerprint(surface)
            .unwrap_or("<unknown>")
            .to_string(),
        observed_fingerprint,
        kind,
    })
}

pub fn validate_entrypoint(project_root: &Path, surface: &str) -> Result<(), Box<Finding>> {
    let Some(expected) = expected_fingerprint(surface) else {
        return Err(finding(surface, FindingKind::Missing, None, None));
    };
    let path = project_root.join(surface);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(finding(surface, FindingKind::Missing, None, None));
        }
        Err(_) => {
            return Err(finding(
                surface,
                FindingKind::UnsupportedFileType,
                None,
                None,
            ));
        }
    };
    if !metadata.file_type().is_file() {
        return Err(finding(
            surface,
            FindingKind::UnsupportedFileType,
            None,
            None,
        ));
    }

    let bytes = fs::read(&path)
        .map_err(|_| finding(surface, FindingKind::UnsupportedFileType, None, None))?;
    let content = String::from_utf8(bytes)
        .map_err(|_| finding(surface, FindingKind::PayloadModified, None, None))?;
    let (managed_content, _) = split_managed_and_user_authored(&content)
        .map_err(|kind| finding(surface, kind, None, None))?;
    match development_alignment(project_root, surface, managed_content) {
        Ok(Some(true)) => return Ok(()),
        Ok(Some(false)) | Err(_) => {
            return Err(finding(surface, FindingKind::PayloadModified, None, None));
        }
        Ok(None) => (),
    }
    let mut lines = managed_content.split_inclusive('\n');
    let first = lines.next().unwrap_or("");
    let second = lines.next().unwrap_or("");
    let payload_offset = first.len() + second.len();
    let payload = &managed_content[payload_offset..];

    let release = marker_value(first, RELEASE_MARKER);
    let declared_fingerprint = marker_value(second, FINGERPRINT_MARKER);
    let malformed = release.as_ref().is_some_and(Result::is_err)
        || declared_fingerprint.as_ref().is_some_and(Result::is_err);
    let declared_release = release.and_then(Result::ok);
    let declared_fingerprint = declared_fingerprint.and_then(Result::ok);
    if malformed {
        return Err(finding(
            surface,
            FindingKind::MetadataMalformed,
            declared_release,
            declared_fingerprint,
        ));
    }
    if declared_release.is_none() || declared_fingerprint.is_none() {
        return Err(finding(
            surface,
            FindingKind::MetadataMissing,
            declared_release,
            declared_fingerprint,
        ));
    }

    let declared_release = declared_release.unwrap();
    let declared_fingerprint = declared_fingerprint.unwrap();
    let observed_fingerprint = fingerprint_for_payload(surface, &declared_release, payload);
    if declared_release != RELEASE_VERSION {
        return Err(finding(
            surface,
            FindingKind::ReleaseMismatch,
            Some(declared_release),
            Some(observed_fingerprint),
        ));
    }
    if declared_fingerprint != expected {
        return Err(finding(
            surface,
            FindingKind::FingerprintMismatch,
            Some(declared_release),
            Some(observed_fingerprint),
        ));
    }

    let canonical = canonical_template(surface).unwrap_or_default();
    if payload != canonical || observed_fingerprint != expected {
        return Err(finding(
            surface,
            FindingKind::PayloadModified,
            Some(declared_release),
            Some(observed_fingerprint),
        ));
    }
    Ok(())
}
#[cfg(test)]
#[path = "../../../tests/unit/core/entrypoint_integrity_tests.rs"]
mod tests;
