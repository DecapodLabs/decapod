//! Canonical repository identity for hosted and forge-agnostic backends.
//!
//! The project file may describe a desired backend, but it must not be allowed
//! to choose which repository slice receives hosted state. The active backend
//! path therefore derives the canonical repository identity from the Git remote.
//! GitHub remotes normalize to `<owner>/<repo>` for backward compatibility;
//! non-GitHub HTTPS/SSH origins (GitLab, Forgejo, Gitea, self-hosted Git)
//! normalize additively to `<host>/<namespace>/<repo>` with a deterministic
//! `remote_identity_digest`. The external service remains responsible for
//! authenticating and authorizing that identity; this module only produces the
//! deterministic client binding.

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

pub const DOGFOOD_REPOSITORY: &str = "DecapodLabs/decapod";
const REMOTE_IDENTITY_DIGEST_DOMAIN: &[u8] = b"decapod.remote-identity.v1\n";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryIdentity {
    pub canonical_name: String,
    pub owner: String,
    pub repository: String,
    pub remote_url: String,
}

impl RepositoryIdentity {
    /// Deterministic, protocol-independent SHA-256 digest of this repository's
    /// canonical remote identity (`sha256:<64 lower hex>`).
    ///
    /// HTTPS and SSH URLs targeting the same host and repository path produce
    /// the exact same digest.
    pub fn remote_identity_digest(&self) -> String {
        compute_remote_identity_digest(self)
    }
}

/// Compute a deterministic `sha256:<64 lower hex>` digest for a [`RepositoryIdentity`].
pub fn compute_remote_identity_digest(identity: &RepositoryIdentity) -> String {
    let canonical_target = if parse_github_repository(&identity.remote_url).is_some()
        || !identity.canonical_name.contains('.')
    {
        format!(
            "github.com/{}",
            identity.canonical_name.to_ascii_lowercase()
        )
    } else {
        identity.canonical_name.to_ascii_lowercase()
    };
    let mut hasher = Sha256::new();
    hasher.update(REMOTE_IDENTITY_DIGEST_DOMAIN);
    hasher.update(canonical_target.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

pub fn resolve_repository_identity(repo_root: &Path) -> Result<RepositoryIdentity, DecapodError> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(["remote", "get-url", "origin"])
        .output()
        .map_err(|error| {
            DecapodError::ValidationError(format!(
                "unable to resolve the repository origin remote: {error}"
            ))
        })?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(
            "cloud backend requires a configured origin Git remote".to_string(),
        ));
    }
    let remote_url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    resolve_repository_identity_from_remote(&remote_url)
}

pub fn resolve_repository_identity_from_remote(
    remote_url: &str,
) -> Result<RepositoryIdentity, DecapodError> {
    if let Some(canonical_name) = parse_github_repository(remote_url) {
        let (owner, repository) = canonical_name.split_once('/').ok_or_else(|| {
            DecapodError::ValidationError("GitHub remote did not resolve to owner/name".to_string())
        })?;
        let owner = owner.to_string();
        let repository = repository.to_string();
        return Ok(RepositoryIdentity {
            canonical_name,
            owner,
            repository,
            remote_url: remote_url.trim().to_string(),
        });
    }

    if let Some((host, owner, repository)) = parse_forge_agnostic_remote(remote_url) {
        let canonical_name = format!("{host}/{owner}/{repository}");
        return Ok(RepositoryIdentity {
            canonical_name,
            owner,
            repository,
            remote_url: remote_url.trim().to_string(),
        });
    }

    Err(DecapodError::ValidationError(format!(
        "cloud backend requires a supported HTTPS or SSH Git origin remote; got unsupported remote `{remote_url}`"
    )))
}

/// Compatibility alias for callers that adopted the earlier dogfood naming.
/// Runtime identity is no longer restricted to this repository; authorization
/// belongs to the cloud service after it verifies the authenticated identity.
pub fn resolve_dogfood_repository_identity(
    repo_root: &Path,
) -> Result<RepositoryIdentity, DecapodError> {
    resolve_repository_identity(repo_root)
}

/// Compatibility alias for the earlier dogfood-specific API.
pub fn resolve_dogfood_repository_from_remote(
    remote_url: &str,
) -> Result<RepositoryIdentity, DecapodError> {
    resolve_repository_identity_from_remote(remote_url)
}

pub fn parse_github_repository(remote_url: &str) -> Option<String> {
    let value = remote_url.trim().trim_end_matches('/');
    let path = value
        .strip_prefix("git@github.com:")
        .or_else(|| value.strip_prefix("ssh://git@github.com/"))
        .or_else(|| value.strip_prefix("https://github.com/"))
        .or_else(|| value.strip_prefix("http://github.com/"))?;
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Parse non-GitHub HTTPS/HTTP/SSH/SCP-style Git remotes (GitLab, Forgejo,
/// Gitea, self-hosted Git) into `(lowercase_host, namespace_owner, repository)`.
///
/// Rejects embedded HTTP(S) credentials, query/fragment components, path
/// traversal segments, whitespace/control chars, and ambiguous `github.com` URLs
/// (which are strictly governed by [`parse_github_repository`]).
pub fn parse_forge_agnostic_remote(remote_url: &str) -> Option<(String, String, String)> {
    let value = remote_url.trim().trim_end_matches('/');
    if value.is_empty()
        || value
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || value.contains('?')
        || value.contains('#')
    {
        return None;
    }

    let (raw_authority, raw_path, is_http_scheme) =
        if let Some(rest) = value.strip_prefix("https://") {
            let (auth, path) = rest.split_once('/')?;
            (auth, path, true)
        } else if let Some(rest) = value.strip_prefix("http://") {
            let (auth, path) = rest.split_once('/')?;
            (auth, path, true)
        } else if let Some(rest) = value.strip_prefix("ssh://") {
            let (auth, path) = rest.split_once('/')?;
            (auth, path, false)
        } else if let Some((left, path)) = value.split_once(':') {
            // SCP-like SSH remote: `[user@]host:namespace/repo[.git]`
            if left.contains('/') || left.is_empty() || path.starts_with('/') {
                return None;
            }
            (left, path, false)
        } else {
            return None;
        };

    // Never allow embedded credentials in HTTP(S) remotes.
    if is_http_scheme && raw_authority.contains('@') {
        return None;
    }

    let host_port = if let Some((user, host)) = raw_authority.rsplit_once('@') {
        if user.is_empty() || user.contains(':') {
            return None;
        }
        host
    } else {
        raw_authority
    };
    if host_port.is_empty() || host_port.starts_with('[') {
        return None;
    }
    let host_only = match host_port.split_once(':') {
        Some((h, port)) => {
            if h.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            h
        }
        None => host_port,
    };
    if !host_only
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        || host_only.starts_with('-')
        || host_only.starts_with('.')
        || host_only.ends_with('.')
        || host_only.contains("..")
    {
        return None;
    }
    let host = host_only.to_ascii_lowercase();
    // Ambiguous github.com URLs (e.g. /owner/repo/issues) must never slip through here.
    if host == "github.com" {
        return None;
    }

    let clean_path = raw_path
        .trim_start_matches('/')
        .strip_suffix(".git")
        .unwrap_or(raw_path.trim_start_matches('/'));
    let segments: Vec<&str> = clean_path.split('/').collect();
    if segments.len() < 2 {
        return None;
    }
    for seg in &segments {
        if seg.is_empty()
            || *seg == "."
            || *seg == ".."
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return None;
        }
    }
    let repository = segments.last()?.to_string();
    let owner = segments[..segments.len() - 1].join("/");
    Some((host, owner, repository))
}

#[cfg(test)]
#[path = "../../../tests/unit/core/repo_identity_tests.rs"]
mod tests;
