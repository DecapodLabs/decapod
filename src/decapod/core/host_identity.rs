//! Shared host identity derivation (`DecapodLabs/decapod#2775`).
//!
//! Promotes `os_current_host_id()` from `core::broker` to a shared primitive
//! and derives a privacy-preserving, domain-separated SHA-256 `machine_id`
//! so raw OS hardware UUIDs or `/etc/machine-id` values are never persisted
//! in shared Git refs or sent over the network.
//!
//! For containers or platforms where the OS does not expose a stable host ID,
//! a cryptographically random fallback token is persisted locally with `0600`
//! permissions and passed through the exact same domain-separated SHA-256
//! derivation.

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

/// Domain separator for privacy-preserving `machine_id` derivation.
pub const MACHINE_ID_DOMAIN_SEPARATOR: &str = "decapod.host-identity.machine-id.v1\0";

/// Environment override used in deterministic tests or isolated container hosts
/// to point to an explicit fallback identity file outside the repository.
pub const MACHINE_ID_FILE_ENV: &str = "DECAPOD_MACHINE_ID_FILE";

/// Environment override for deterministic multi-machine tests (raw seed is still
/// domain-separated and SHA-256 hashed, never used verbatim).
pub const MACHINE_ID_SEED_ENV: &str = "DECAPOD_MACHINE_ID_SEED";

/// Source from which the local host identity was derived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostIdentitySource {
    MacosHostUuid,
    LinuxMachineId,
    PersistedLocalFallback,
    EnvSeedOverride,
}

impl HostIdentitySource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacosHostUuid => "macos_host_uuid",
            Self::LinuxMachineId => "linux_machine_id",
            Self::PersistedLocalFallback => "persisted_local_fallback",
            Self::EnvSeedOverride => "env_seed_override",
        }
    }
}

/// Privacy-preserving host identity derived for sidecar machine registration
/// and offline lease binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedHostIdentity {
    /// Domain-separated SHA-256 hex digest (`64` lowercase hex chars).
    /// Never contains the raw OS UUID or `/etc/machine-id`.
    pub machine_id: String,
    pub source: HostIdentitySource,
    pub os_arch: String,
}

/// Return the raw OS-level host identifier when available on this platform.
///
/// Promoted from `core::broker` so both broker liveness provenance and
/// per-repository machine identity share a single OS probe implementation.
#[cfg(target_os = "macos")]
pub fn os_current_host_id() -> Option<String> {
    let mut uuid = [0u8; 16];
    let timeout = libc::timespec {
        tv_sec: 0,
        tv_nsec: 100_000_000,
    };
    let rc = unsafe { libc::gethostuuid(uuid.as_mut_ptr(), &timeout) };
    if rc != 0 || uuid == [0u8; 16] {
        return None;
    }
    Some(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        uuid[0],
        uuid[1],
        uuid[2],
        uuid[3],
        uuid[4],
        uuid[5],
        uuid[6],
        uuid[7],
        uuid[8],
        uuid[9],
        uuid[10],
        uuid[11],
        uuid[12],
        uuid[13],
        uuid[14],
        uuid[15],
    ))
}

#[cfg(target_os = "linux")]
fn read_trimmed_file(path: &str) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Return the raw OS-level host identifier when available on this platform.
#[cfg(target_os = "linux")]
pub fn os_current_host_id() -> Option<String> {
    read_trimmed_file("/etc/machine-id").or_else(|| read_trimmed_file("/var/lib/dbus/machine-id"))
}

/// Return the raw OS-level host identifier when available on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn os_current_host_id() -> Option<String> {
    None
}

/// Canonical `os-arch` string for the current binary (e.g. `macos-aarch64`, `linux-x86_64`).
pub fn current_os_arch() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Canonical Rust-style target triple for the current host platform.
pub fn current_host_target_triple() -> String {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin".to_string(),
        ("macos", "x86_64") => "x86_64-apple-darwin".to_string(),
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu".to_string(),
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu".to_string(),
        ("windows", "x86_64") => "x86_64-pc-windows-msvc".to_string(),
        ("windows", "aarch64") => "aarch64-pc-windows-msvc".to_string(),
        (os, arch) => format!("{arch}-unknown-{os}"),
    }
}

/// Detect whether the current process is executing inside a CI environment.
pub fn detect_is_ci() -> bool {
    for var in [
        "CI",
        "GITHUB_ACTIONS",
        "BUILDKITE",
        "GITLAB_CI",
        "CIRCLECI",
        "TRAVIS",
        "JENKINS_URL",
        "TF_BUILD",
    ] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("false") && trimmed != "0" {
                return true;
            }
        }
    }
    false
}

/// Derive a privacy-preserving domain-separated SHA-256 `machine_id` from a raw
/// host identifier and optional scope salt (e.g., repository or fallback context).
pub fn derive_machine_id(raw_host_id: &str, scope_salt: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(MACHINE_ID_DOMAIN_SEPARATOR.as_bytes());
    hasher.update(raw_host_id.trim().as_bytes());
    if let Some(salt) = scope_salt {
        let trimmed = salt.trim();
        if !trimmed.is_empty() {
            hasher.update(b"\0scope:");
            hasher.update(trimmed.as_bytes());
        }
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Default location for persisted local fallback host identity outside any repository.
pub fn default_fallback_identity_path() -> PathBuf {
    if let Ok(explicit) = std::env::var(MACHINE_ID_FILE_ENV) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("decapod")
                .join("host-fallback-id");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join(".local")
                .join("share")
                .join("decapod")
                .join("host-fallback-id");
        }
    }
    std::env::temp_dir()
        .join("decapod")
        .join("host-fallback-id")
}

/// Read or atomically create a persisted local fallback host seed at `path`.
pub fn load_or_create_fallback_seed(path: &Path) -> Result<String, String> {
    if let Ok(existing) = fs::read_to_string(path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 32
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("HOST_IDENTITY_DIR_CREATE_FAILED: {e}"))?;
    }
    let mut raw = [0u8; 32];
    SystemRandom::new()
        .fill(&mut raw)
        .map_err(|_| "HOST_IDENTITY_RNG_FAILED".to_string())?;
    let mut seed = String::with_capacity(64);
    for b in raw {
        use std::fmt::Write;
        let _ = write!(&mut seed, "{b:02x}");
    }
    let tmp_path = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp_path, format!("{seed}\n"))
        .map_err(|e| format!("HOST_IDENTITY_FALLBACK_WRITE_FAILED: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp_path, path)
        .map_err(|e| format!("HOST_IDENTITY_FALLBACK_RENAME_FAILED: {e}"))?;
    Ok(seed)
}

/// Resolve the current host's privacy-preserving `ResolvedHostIdentity`.
///
/// Resolution order:
/// 1. `DECAPOD_MACHINE_ID_SEED` (when set for isolated/container tests — still hashed!)
/// 2. `os_current_host_id()` (macOS `gethostuuid` or Linux `/etc/machine-id`)
/// 3. Persisted local fallback file (`fallback_path` or `default_fallback_identity_path()`)
pub fn resolve_host_identity(
    fallback_path: Option<&Path>,
    scope_salt: Option<&str>,
) -> Result<ResolvedHostIdentity, String> {
    if let Ok(seed) = std::env::var(MACHINE_ID_SEED_ENV) {
        let trimmed = seed.trim();
        if !trimmed.is_empty() {
            return Ok(ResolvedHostIdentity {
                machine_id: derive_machine_id(trimmed, scope_salt),
                source: HostIdentitySource::EnvSeedOverride,
                os_arch: current_os_arch(),
            });
        }
    }
    if let Some(raw_id) = os_current_host_id() {
        let source = if cfg!(target_os = "macos") {
            HostIdentitySource::MacosHostUuid
        } else {
            HostIdentitySource::LinuxMachineId
        };
        return Ok(ResolvedHostIdentity {
            machine_id: derive_machine_id(&raw_id, scope_salt),
            source,
            os_arch: current_os_arch(),
        });
    }
    let path = fallback_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_fallback_identity_path);
    let seed = load_or_create_fallback_seed(&path)?;
    Ok(ResolvedHostIdentity {
        machine_id: derive_machine_id(&seed, scope_salt),
        source: HostIdentitySource::PersistedLocalFallback,
        os_arch: current_os_arch(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_id_is_domain_separated_sha256_and_never_exposes_raw_host_id() {
        let raw = "550e8400-e29b-41d4-a716-446655440000";
        let m1 = derive_machine_id(raw, None);
        let m2 = derive_machine_id(raw, None);
        let m_scoped = derive_machine_id(raw, Some("owner/repo"));
        assert_eq!(m1.len(), 64);
        assert_eq!(m1, m2);
        assert_ne!(m1, m_scoped);
        assert!(!m1.contains(raw));
        assert!(
            m1.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }

    #[test]
    fn fallback_seed_persists_stably_across_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fallback-id");
        let s1 = load_or_create_fallback_seed(&path).unwrap();
        let s2 = load_or_create_fallback_seed(&path).unwrap();
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 64);
    }

    #[test]
    fn current_host_identity_resolves_deterministically() {
        let dir = tempfile::tempdir().unwrap();
        let fallback = dir.path().join("fallback-id");
        let id1 = resolve_host_identity(Some(&fallback), None).unwrap();
        let id2 = resolve_host_identity(Some(&fallback), None).unwrap();
        assert_eq!(id1.machine_id, id2.machine_id);
        assert_eq!(id1.machine_id.len(), 64);
        assert!(!id1.os_arch.is_empty());
    }
}
