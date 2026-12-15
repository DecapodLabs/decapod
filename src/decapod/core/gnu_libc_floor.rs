//! Declared GNU Linux glibc compatibility floor and fail-closed verification.
//!
//! Issue #2159: GNU Linux release artifacts must declare their minimum supported
//! glibc version per target architecture and verify observed ELF versioned
//! `GLIBC_*` symbols against that floor prior to publication so that release host
//! libc upgrades (e.g. Ubuntu 24.04 glibc 2.39) never silently break downstream
//! Debian 12 (`bookworm`, glibc 2.36) native proof environments.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;

/// Concrete Debian 12 (`bookworm`) runtime image matching the declared GNU Linux floor.
pub const GNU_LINUX_FLOOR_RUNTIME_IMAGE: &str = "debian:bookworm-slim";

/// Declared maximum allowed glibc symbol version for GNU Linux release archives
/// (Debian 12 `bookworm` ships glibc 2.36).
pub const DEBIAN_12_GLIBC_FLOOR: GlibcVersion = GlibcVersion {
    major: 2,
    minor: 36,
    patch: 0,
};

/// Parsed `GLIBC_<major>.<minor>[.<patch>]` versioned ELF symbol tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GlibcVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GlibcVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parse a strict `GLIBC_<major>.<minor>[.<patch>]` or `<major>.<minor>[.<patch>]` token.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let version = trimmed.strip_prefix("GLIBC_").unwrap_or(trimmed);
        let parts: Vec<&str> = version.split('.').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(format!("invalid glibc version token '{raw}'"));
        }
        let parse_part = |part: &str| -> Result<u32, String> {
            if part.is_empty()
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
            {
                return Err(format!("invalid numeric component '{part}' in '{raw}'"));
            }
            part.parse::<u32>()
                .map_err(|e| format!("overflow in glibc version '{raw}': {e}"))
        };
        let major = parse_part(parts[0])?;
        let minor = parse_part(parts[1])?;
        let patch = if parts.len() == 3 {
            parse_part(parts[2])?
        } else {
            0
        };
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

impl Ord for GlibcVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for GlibcVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for GlibcVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.patch == 0 {
            write!(f, "GLIBC_{}.{}", self.major, self.minor)
        } else {
            write!(f, "GLIBC_{}.{}.{}", self.major, self.minor, self.patch)
        }
    }
}

/// Declared compatibility floor for a single GNU Linux release target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GnuLinuxTargetFloor {
    pub target: &'static str,
    pub max_glibc: GlibcVersion,
    pub floor_distribution: &'static str,
    pub floor_runtime_image: &'static str,
    pub older_distribution_fallback: &'static str,
}

const OLDER_DISTRO_FALLBACK: &str = "Use the checksum-verified musl container image \
    (ghcr.io/decapodlabs/decapod:<version>-alpine) or build natively from the \
    checksum-verified published crates.io release crate on the target host.";

/// Canonical declared GNU Linux libc compatibility floors for all released GNU targets.
pub const SUPPORTED_GNU_LINUX_FLOORS: &[GnuLinuxTargetFloor] = &[
    GnuLinuxTargetFloor {
        target: "x86_64-unknown-linux-gnu",
        max_glibc: DEBIAN_12_GLIBC_FLOOR,
        floor_distribution: "Debian 12 (bookworm)",
        floor_runtime_image: GNU_LINUX_FLOOR_RUNTIME_IMAGE,
        older_distribution_fallback: OLDER_DISTRO_FALLBACK,
    },
    GnuLinuxTargetFloor {
        target: "aarch64-unknown-linux-gnu",
        max_glibc: DEBIAN_12_GLIBC_FLOOR,
        floor_distribution: "Debian 12 (bookworm)",
        floor_runtime_image: GNU_LINUX_FLOOR_RUNTIME_IMAGE,
        older_distribution_fallback: OLDER_DISTRO_FALLBACK,
    },
];

/// Look up the declared compatibility floor for a GNU Linux target triple.
pub fn floor_for_target(target: &str) -> Option<&'static GnuLinuxTargetFloor> {
    SUPPORTED_GNU_LINUX_FLOORS
        .iter()
        .find(|entry| entry.target == target)
}

/// Extract all valid `GLIBC_<major>.<minor>[.<patch>]` symbol versions from
/// `readelf -Ws`, `objdump -T`, or `nm -D` output.
pub fn extract_glibc_symbol_versions(symbol_table_output: &str) -> BTreeSet<GlibcVersion> {
    let mut versions = BTreeSet::new();
    let bytes = symbol_table_output.as_bytes();
    let mut idx = 0;
    while idx + 6 < bytes.len() {
        if &bytes[idx..idx + 6] == b"GLIBC_" {
            let start = idx;
            let mut end = idx + 6;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            if let Ok(token) = std::str::from_utf8(&bytes[start..end])
                && let Ok(parsed) = GlibcVersion::parse(token)
            {
                versions.insert(parsed);
            }
            idx = end;
        } else {
            idx += 1;
        }
    }
    versions
}

/// Structured verification result for a GNU Linux archive binary against its declared floor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlibcFloorVerification {
    pub target: String,
    pub declared_floor: GlibcVersion,
    pub floor_runtime_image: String,
    pub max_observed: Option<GlibcVersion>,
    pub violating_versions: Vec<GlibcVersion>,
    pub compliant: bool,
    pub older_distribution_fallback: String,
}

/// Verify that all observed `GLIBC_*` symbols for `target` satisfy the declared floor.
///
/// Fails closed if `target` has no declared GNU Linux floor or if no `GLIBC_*` symbols
/// were observed in an expected dynamic GNU binary.
pub fn verify_glibc_floor(
    target: &str,
    observed: &BTreeSet<GlibcVersion>,
) -> Result<GlibcFloorVerification, String> {
    let floor = floor_for_target(target)
        .ok_or_else(|| format!("unsupported GNU Linux release target '{target}'"))?;
    if observed.is_empty() {
        return Err(format!(
            "no GLIBC_* versioned symbols observed for dynamic GNU target '{target}'"
        ));
    }
    let max_observed = observed.iter().next_back().copied();
    let violating_versions: Vec<GlibcVersion> = observed
        .iter()
        .copied()
        .filter(|ver| *ver > floor.max_glibc)
        .collect();
    let compliant = violating_versions.is_empty();
    Ok(GlibcFloorVerification {
        target: target.to_string(),
        declared_floor: floor.max_glibc,
        floor_runtime_image: floor.floor_runtime_image.to_string(),
        max_observed,
        violating_versions,
        compliant,
        older_distribution_fallback: floor.older_distribution_fallback.to_string(),
    })
}

/// Convenience helper that extracts `GLIBC_*` versions from raw `readelf`/`objdump` output
/// and verifies compliance against the declared target floor.
pub fn verify_symbol_table_output(
    target: &str,
    symbol_table_output: &str,
) -> Result<GlibcFloorVerification, String> {
    let observed = extract_glibc_symbol_versions(symbol_table_output);
    verify_glibc_floor(target, &observed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_version_ordering_avoids_lexicographic_bugs() {
        let v2_9 = GlibcVersion::parse("GLIBC_2.9").unwrap();
        let v2_34 = GlibcVersion::parse("GLIBC_2.34").unwrap();
        let v2_36 = GlibcVersion::parse("GLIBC_2.36").unwrap();
        let v2_36_1 = GlibcVersion::parse("GLIBC_2.36.1").unwrap();
        let v2_39 = GlibcVersion::parse("GLIBC_2.39").unwrap();
        assert!(v2_9 < v2_34);
        assert!(v2_34 < v2_36);
        assert!(v2_36 < v2_36_1);
        assert!(v2_36_1 < v2_39);
        assert_eq!(v2_36.to_string(), "GLIBC_2.36");
        assert_eq!(v2_36_1.to_string(), "GLIBC_2.36.1");
    }

    #[test]
    fn rejects_malformed_version_tokens() {
        assert!(GlibcVersion::parse("GLIBC_").is_err());
        assert!(GlibcVersion::parse("GLIBC_2").is_err());
        assert!(GlibcVersion::parse("GLIBC_2.036").is_err());
        assert!(GlibcVersion::parse("GLIBC_2.36.0.1").is_err());
        assert!(GlibcVersion::parse("GLIBC_2.x").is_err());
    }

    #[test]
    fn issue_2159_rejects_glibc_2_39_on_debian_12_arm64_floor() {
        let readelf_v0173 = "\
           12: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND __libc_start_main@GLIBC_2.34 (2)
           13: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND pidfd_getpid@GLIBC_2.39 (4)
           14: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND clock_gettime@GLIBC_2.17 (3)";
        let report =
            verify_symbol_table_output("aarch64-unknown-linux-gnu", readelf_v0173).unwrap();
        assert!(!report.compliant);
        assert_eq!(report.declared_floor, DEBIAN_12_GLIBC_FLOOR);
        assert_eq!(report.floor_runtime_image, "debian:bookworm-slim");
        assert_eq!(report.max_observed, Some(GlibcVersion::new(2, 39, 0)));
        assert_eq!(report.violating_versions, vec![GlibcVersion::new(2, 39, 0)]);
        assert!(report.older_distribution_fallback.contains("-alpine"));
    }

    #[test]
    fn accepts_debian_12_compatible_gnu_binaries_through_glibc_2_36() {
        let readelf_ok = "\
            5: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND statx@GLIBC_2.28 (2)
            6: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND pthread_create@GLIBC_2.34 (3)
            7: 0000000000000000     0 FUNC    GLOBAL DEFAULT  UND arc4random@GLIBC_2.36 (4)";
        for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
            let report = verify_symbol_table_output(target, readelf_ok).unwrap();
            assert!(report.compliant, "expected {target} to satisfy GLIBC_2.36");
            assert_eq!(report.max_observed, Some(GlibcVersion::new(2, 36, 0)));
            assert!(report.violating_versions.is_empty());
        }
    }

    #[test]
    fn fails_closed_on_unknown_target_or_empty_symbols() {
        let err = verify_symbol_table_output("aarch64-apple-darwin", "GLIBC_2.34").unwrap_err();
        assert!(err.contains("unsupported GNU Linux release target"));

        let err = verify_symbol_table_output("x86_64-unknown-linux-gnu", "no dynamic symbols")
            .unwrap_err();
        assert!(err.contains("no GLIBC_* versioned symbols observed"));
    }
}
