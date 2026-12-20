//! Instance-owned path preservation across governed template upgrades, rebases,
//! and fast-forwards (#2601).
//!
//! This module is strictly application-agnostic: it contains zero application-specific
//! path literals. Repositories declare instance-owned paths in `.decapod/config.toml`
//! under `[upgrade]` (`preserve_paths`, `include_protected_paths`) and `[[external_configs]]`
//! (`protect_on_upgrade = true`, default).
//!
//! Guarantees:
//! - Accepted local policy (from `<base>:.decapod/config.toml`) is resolved BEFORE integrating
//!   any upstream tree.
//! - A candidate/upstream release cannot remove a protection and overwrite the protected path
//!   in the same operation (`UPGRADE_POLICY_DOWNGRADE`).
//! - Local blob/subtree OID, file mode, AND absence are preserved verbatim across upstream
//!   replacement, deletion, rename, introduction, and file/directory/symlink swaps.
//! - Planning/fetching is separated from application; apply re-checks the proposed tree,
//!   base commit, and working-tree cleanliness before fast-forwarding without resetting local work.

use crate::core::error::DecapodError;
use crate::core::external_config::{self, canonical_instance_owned_path};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub const UPGRADE_PRESERVATION_SCHEMA_VERSION: &str = "decapod.upgrade.preservation.v1";
pub const UPGRADE_PLAN_SCHEMA_VERSION: &str = "decapod.upgrade.plan.v1";
pub const UPGRADE_VERIFY_SCHEMA_VERSION: &str = "decapod.upgrade.verify.v1";
pub const UPGRADE_APPLY_SCHEMA_VERSION: &str = "decapod.upgrade.apply.v1";

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InstanceUpgradePolicyConfig {
    /// Repository-relative paths (files or directory subtrees) owned by the local instance
    /// and preserved verbatim (blob/subtree OID, mode, or absence) across governed upgrades.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserve_paths: Vec<String>,
    /// Opt-in: include `governance.protected_paths` in the effective upgrade preservation set.
    /// Defaults to false so existing `governance.protected_paths` users retain exact behavior.
    #[serde(default, skip_serializing_if = "is_false")]
    pub include_protected_paths: bool,
}

impl InstanceUpgradePolicyConfig {
    pub fn is_default(&self) -> bool {
        self.preserve_paths.is_empty() && !self.include_protected_paths
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpgradePreservationReport {
    pub schema_version: String,
    pub source_rev: String,
    pub include_protected_paths: bool,
    pub preserve_paths: Vec<String>,
    pub governance_protected_paths: Vec<String>,
    pub external_config_paths: Vec<String>,
    pub effective_paths: Vec<String>,
    pub effective_roots: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreservedPathSnapshot {
    pub path: String,
    pub present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oid: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpgradePlanInput {
    pub base: String,
    pub upstream: String,
    pub branch: Option<String>,
    pub reject_submodules: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpgradePlanReport {
    pub schema_version: String,
    pub status: String,
    pub base: String,
    pub upstream: String,
    pub base_tree: String,
    pub upstream_tree: String,
    pub planned_tree: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub preserved_paths: Vec<PreservedPathSnapshot>,
    pub changed_paths: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct UpgradeVerifyInput {
    pub base: String,
    pub upstream: String,
    pub candidate: String,
    pub reject_submodules: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpgradeVerifyReport {
    pub schema_version: String,
    pub status: String,
    pub base: String,
    pub upstream: String,
    pub candidate: String,
    pub candidate_tree: String,
    pub preserved_paths: Vec<PreservedPathSnapshot>,
}

#[derive(Debug, Clone)]
pub struct UpgradeApplyInput {
    pub base: String,
    pub upstream: String,
    pub candidate: String,
    pub reject_submodules: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpgradeApplyReport {
    pub schema_version: String,
    pub status: String,
    pub base: String,
    pub upstream: String,
    pub candidate: String,
    pub preserved_paths: Vec<PreservedPathSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeEntry {
    mode: String,
    obj_type: String,
    oid: String,
    name: String,
}

fn git_out(
    repo_root: &Path,
    args: &[&str],
    stdin_data: Option<&[u8]>,
) -> Result<Vec<u8>, DecapodError> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo_root).args(args);
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(DecapodError::IoError)?;
    if let Some(data) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(data).map_err(DecapodError::IoError)?;
    }
    let output = child.wait_with_output().map_err(DecapodError::IoError)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_GIT_ERROR: git {} failed: {stderr}",
            args.join(" ")
        )));
    }
    Ok(output.stdout)
}

fn rev_parse_commit(repo_root: &Path, rev: &str) -> Result<String, DecapodError> {
    let spec = format!("{rev}^{{commit}}");
    let out = git_out(repo_root, &["rev-parse", "--verify", &spec], None)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

fn rev_parse_tree(repo_root: &Path, rev: &str) -> Result<String, DecapodError> {
    let spec = format!("{rev}^{{tree}}");
    let out = git_out(repo_root, &["rev-parse", "--verify", &spec], None)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

fn load_config_at_rev_opt(
    repo_root: &Path,
    rev: &str,
) -> Result<Option<crate::cli::DecapodProjectConfig>, DecapodError> {
    let spec = format!("{rev}:.decapod/config.toml");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["show", &spec])
        .output()
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        // Distinguish missing file from git failure by checking ls-tree
        let ls = git_out(
            repo_root,
            &["ls-tree", "-z", rev, "--", ".decapod/config.toml"],
            None,
        )?;
        if ls.is_empty() {
            return Ok(None);
        }
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_POLICY_READ_ERROR: failed to read .decapod/config.toml at '{rev}'"
        )));
    }
    let content = String::from_utf8(output.stdout).map_err(|e| {
        DecapodError::ValidationError(format!(
            "UPGRADE_POLICY_INVALID: non-UTF8 .decapod/config.toml at '{rev}': {e}"
        ))
    })?;
    let cfg = crate::cli::DecapodProjectConfig::parse(&content)?;
    Ok(Some(cfg))
}

/// Compute the validated, canonical effective preservation policy from a `DecapodProjectConfig`.
pub fn compute_preservation_from_config(
    cfg: &crate::cli::DecapodProjectConfig,
    source_rev: &str,
) -> Result<UpgradePreservationReport, DecapodError> {
    let mut preserve_paths = Vec::new();
    for raw in &cfg.upgrade.preserve_paths {
        preserve_paths.push(canonical_instance_owned_path(raw)?);
    }
    preserve_paths.sort();
    preserve_paths.dedup();

    let external_decls = external_config::validate_declarations(&cfg.external_configs)?;
    let mut external_config_paths: Vec<String> = external_decls
        .iter()
        .filter(|d| d.protect_on_upgrade)
        .map(|d| d.path.clone())
        .collect();
    external_config_paths.sort();
    external_config_paths.dedup();

    let mut governance_protected_paths = Vec::new();
    if cfg.upgrade.include_protected_paths {
        for raw in &cfg.governance.protected_paths {
            governance_protected_paths.push(canonical_instance_owned_path(raw)?);
        }
        governance_protected_paths.sort();
        governance_protected_paths.dedup();
    }

    let mut effective_set = BTreeSet::new();
    for p in &preserve_paths {
        effective_set.insert(p.clone());
    }
    for p in &external_config_paths {
        effective_set.insert(p.clone());
    }
    for p in &governance_protected_paths {
        effective_set.insert(p.clone());
    }
    let effective_paths: Vec<String> = effective_set.into_iter().collect();

    // Minimal non-redundant roots: if "dir" is preserved, "dir/sub" is already subsumed.
    let mut effective_roots: Vec<String> = Vec::new();
    for path in &effective_paths {
        let subsumed = effective_roots
            .iter()
            .any(|root| path == root || path.starts_with(&format!("{root}/")));
        if !subsumed {
            effective_roots.push(path.clone());
        }
    }

    Ok(UpgradePreservationReport {
        schema_version: UPGRADE_PRESERVATION_SCHEMA_VERSION.to_string(),
        source_rev: source_rev.to_string(),
        include_protected_paths: cfg.upgrade.include_protected_paths,
        preserve_paths,
        governance_protected_paths,
        external_config_paths,
        effective_paths,
        effective_roots,
    })
}

/// Resolve the effective upgrade preservation set from accepted local policy.
pub fn resolve_preservation_policy(
    repo_root: &Path,
    rev: Option<&str>,
) -> Result<UpgradePreservationReport, DecapodError> {
    if let Some(r) = rev {
        let oid = rev_parse_commit(repo_root, r)?;
        let cfg = load_config_at_rev_opt(repo_root, &oid)?.ok_or_else(|| {
            DecapodError::ValidationError(format!(
                "UPGRADE_POLICY_MISSING: .decapod/config.toml not found at revision '{r}'"
            ))
        })?;
        return compute_preservation_from_config(&cfg, &oid);
    }
    match crate::core::db_maintenance::resolve_accepted_project_config(repo_root) {
        Ok((_main_root, accepted_cfg, _unmerged)) => {
            compute_preservation_from_config(&accepted_cfg, "accepted_base")
        }
        Err(_) => {
            let wt_cfg = crate::cli::DecapodProjectConfig::load(repo_root)?;
            compute_preservation_from_config(&wt_cfg, "working_tree")
        }
    }
}

/// Fail closed if `upstream` removes or weakens accepted local preservation policy.
fn check_upgrade_policy_downgrade(
    repo_root: &Path,
    base_oid: &str,
    upstream_oid: &str,
    base_cfg: &crate::cli::DecapodProjectConfig,
    base_policy: &UpgradePreservationReport,
) -> Result<(), DecapodError> {
    let Some(upstream_cfg) = load_config_at_rev_opt(repo_root, upstream_oid)? else {
        if !base_policy.effective_paths.is_empty()
            || !base_cfg.governance.protected_paths.is_empty()
        {
            return Err(DecapodError::ValidationError(format!(
                "UPGRADE_POLICY_DOWNGRADE: upstream '{upstream_oid}' removes .decapod/config.toml while base '{base_oid}' declares protected/preserved paths"
            )));
        }
        return Ok(());
    };
    let upstream_policy = compute_preservation_from_config(&upstream_cfg, upstream_oid)?;

    let upstream_effective: BTreeSet<&str> = upstream_policy
        .effective_paths
        .iter()
        .map(String::as_str)
        .collect();
    for required_path in &base_policy.effective_paths {
        let still_covered = upstream_effective.contains(required_path.as_str())
            || upstream_policy
                .effective_roots
                .iter()
                .any(|r| required_path == r || required_path.starts_with(&format!("{r}/")));
        if !still_covered {
            return Err(DecapodError::ValidationError(format!(
                "UPGRADE_POLICY_DOWNGRADE: upstream '{upstream_oid}' removes accepted preservation protection for '{required_path}'"
            )));
        }
    }

    if base_cfg.upgrade.include_protected_paths && !upstream_cfg.upgrade.include_protected_paths {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_POLICY_DOWNGRADE: upstream '{upstream_oid}' weakens upgrade.include_protected_paths from true to false"
        )));
    }

    let upstream_gov_protected: BTreeSet<&str> = upstream_cfg
        .governance
        .protected_paths
        .iter()
        .map(String::as_str)
        .collect();
    for p in &base_cfg.governance.protected_paths {
        if !upstream_gov_protected.contains(p.as_str()) {
            return Err(DecapodError::ValidationError(format!(
                "UPGRADE_POLICY_DOWNGRADE: upstream '{upstream_oid}' removes accepted governance.protected_paths entry '{p}'"
            )));
        }
    }

    Ok(())
}

fn assert_no_submodules(repo_root: &Path, rev: &str) -> Result<(), DecapodError> {
    let out = git_out(repo_root, &["ls-tree", "-r", "-z", rev], None)?;
    for record in out.split(|b| *b == 0) {
        if record.is_empty() {
            continue;
        }
        let Some(tab) = record.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let header = std::str::from_utf8(&record[..tab]).unwrap_or("");
        let path = std::str::from_utf8(&record[tab + 1..]).unwrap_or("");
        if header.starts_with("160000 ") || path == ".gitmodules" || path.ends_with("/.gitmodules")
        {
            return Err(DecapodError::ValidationError(format!(
                "UPGRADE_SUBMODULE_DENIED: submodules are forbidden in upgrade source '{rev}' (found '{path}')"
            )));
        }
    }
    Ok(())
}

fn read_tree_entries(repo_root: &Path, tree_oid: &str) -> Result<Vec<TreeEntry>, DecapodError> {
    let out = git_out(repo_root, &["ls-tree", "-z", tree_oid], None)?;
    let mut entries = Vec::new();
    for record in out.split(|b| *b == 0) {
        if record.is_empty() {
            continue;
        }
        let tab = record.iter().position(|b| *b == b'\t').ok_or_else(|| {
            DecapodError::ValidationError("UPGRADE_GIT_ERROR: malformed ls-tree record".into())
        })?;
        let header = std::str::from_utf8(&record[..tab]).map_err(|_| {
            DecapodError::ValidationError("UPGRADE_GIT_ERROR: non-UTF8 ls-tree header".into())
        })?;
        let name = std::str::from_utf8(&record[tab + 1..])
            .map_err(|_| {
                DecapodError::ValidationError("UPGRADE_GIT_ERROR: non-UTF8 path in tree".into())
            })?
            .to_string();
        let mut parts = header.split_whitespace();
        let mode = parts.next().unwrap_or("").to_string();
        let obj_type = parts.next().unwrap_or("").to_string();
        let oid = parts.next().unwrap_or("").to_string();
        entries.push(TreeEntry {
            mode,
            obj_type,
            oid,
            name,
        });
    }
    Ok(entries)
}

fn write_tree_entries(repo_root: &Path, entries: &[TreeEntry]) -> Result<String, DecapodError> {
    let mut buf = Vec::new();
    for e in entries {
        buf.extend_from_slice(e.mode.as_bytes());
        buf.push(b' ');
        buf.extend_from_slice(e.obj_type.as_bytes());
        buf.push(b' ');
        buf.extend_from_slice(e.oid.as_bytes());
        buf.push(b'\t');
        buf.extend_from_slice(e.name.as_bytes());
        buf.push(0);
    }
    let out = git_out(repo_root, &["mktree", "-z"], Some(&buf))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

fn splice_tree_recursive(
    repo_root: &Path,
    base_tree: Option<&str>,
    upstream_tree: Option<&str>,
    preserve_specs: &[Vec<&str>],
) -> Result<Option<String>, DecapodError> {
    let base_entries = match base_tree {
        Some(oid) => read_tree_entries(repo_root, oid)?,
        None => Vec::new(),
    };
    let upstream_entries = match upstream_tree {
        Some(oid) => read_tree_entries(repo_root, oid)?,
        None => Vec::new(),
    };

    let base_map: BTreeMap<String, TreeEntry> = base_entries
        .into_iter()
        .map(|e| (e.name.clone(), e))
        .collect();
    let mut out_map: BTreeMap<String, TreeEntry> = upstream_entries
        .into_iter()
        .map(|e| (e.name.clone(), e))
        .collect();

    // Group preserve specs by their first path segment.
    let mut grouped: BTreeMap<&str, Vec<Vec<&str>>> = BTreeMap::new();
    for spec in preserve_specs {
        if let Some((first, rest)) = spec.split_first() {
            grouped.entry(*first).or_default().push(rest.to_vec());
        }
    }

    for (seg, sub_specs) in grouped {
        let preserve_whole_seg = sub_specs.iter().any(|r| r.is_empty());
        if preserve_whole_seg {
            // Preserve local entry (blob, symlink, or subtree) OR absence verbatim.
            out_map.remove(seg);
            if let Some(base_entry) = base_map.get(seg) {
                out_map.insert(seg.to_string(), base_entry.clone());
            }
            continue;
        }

        // Nested preservation under `seg/`.
        let base_child = base_map.get(seg);
        let upstream_child = out_map.get(seg).cloned();

        let base_child_tree = match base_child {
            Some(e) if e.obj_type == "tree" => Some(e.oid.as_str()),
            Some(e) => {
                return Err(DecapodError::ValidationError(format!(
                    "UPGRADE_PATH_TYPE_CONFLICT: base has non-directory '{}' (type '{}') along preserved nested path",
                    seg, e.obj_type
                )));
            }
            None => None,
        };

        let upstream_child_tree = match &upstream_child {
            Some(e) if e.obj_type == "tree" => Some(e.oid.as_str()),
            Some(_) => {
                // Upstream swapped directory `seg` to a file/symlink.
                // If base has any preserved entry under `seg`, fail closed rather than clobbering.
                if base_child_tree.is_some() {
                    return Err(DecapodError::ValidationError(format!(
                        "UPGRADE_TYPE_SWAP_CONFLICT: upstream replaced directory '{seg}' with a non-directory while local preserved nested paths exist"
                    )));
                }
                // Base did not have `seg` at all, so nested preserved paths are absent in base
                // and cannot exist inside a non-directory entry in upstream.
                continue;
            }
            None => None,
        };

        let spliced =
            splice_tree_recursive(repo_root, base_child_tree, upstream_child_tree, &sub_specs)?;
        match spliced {
            Some(new_tree_oid) => {
                out_map.insert(
                    seg.to_string(),
                    TreeEntry {
                        mode: "040000".to_string(),
                        obj_type: "tree".to_string(),
                        oid: new_tree_oid,
                        name: seg.to_string(),
                    },
                );
            }
            None => {
                out_map.remove(seg);
            }
        }
    }

    if out_map.is_empty() && upstream_tree.is_none() {
        return Ok(None);
    }
    let entries: Vec<TreeEntry> = out_map.into_values().collect();
    let oid = write_tree_entries(repo_root, &entries)?;
    Ok(Some(oid))
}

fn build_preserved_tree(
    repo_root: &Path,
    base_tree: &str,
    upstream_tree: &str,
    effective_roots: &[String],
) -> Result<String, DecapodError> {
    let specs: Vec<Vec<&str>> = effective_roots
        .iter()
        .map(|p| p.split('/').collect::<Vec<&str>>())
        .collect();
    let result = splice_tree_recursive(repo_root, Some(base_tree), Some(upstream_tree), &specs)?;
    match result {
        Some(oid) => Ok(oid),
        None => write_tree_entries(repo_root, &[]),
    }
}

fn snapshot_preserved_path(
    repo_root: &Path,
    rev_or_tree: &str,
    path: &str,
) -> Result<PreservedPathSnapshot, DecapodError> {
    let out = git_out(repo_root, &["ls-tree", "-z", rev_or_tree, "--", path], None)?;
    if out.is_empty() {
        return Ok(PreservedPathSnapshot {
            path: path.to_string(),
            present: false,
            mode: None,
            object_type: None,
            oid: None,
        });
    }
    let record = out.split(|b| *b == 0).next().unwrap_or(&[]);
    let tab = record
        .iter()
        .position(|b| *b == b'\t')
        .unwrap_or(record.len());
    let header = std::str::from_utf8(&record[..tab]).unwrap_or("");
    let mut parts = header.split_whitespace();
    let mode = parts.next().map(String::from);
    let object_type = parts.next().map(String::from);
    let oid = parts.next().map(String::from);
    Ok(PreservedPathSnapshot {
        path: path.to_string(),
        present: true,
        mode,
        object_type,
        oid,
    })
}

fn validate_upgrade_ref(branch: &str) -> Result<String, DecapodError> {
    let trimmed = branch.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.contains(' ')
    {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_INVALID_BRANCH: unsafe branch ref '{branch}'"
        )));
    }
    let full = if trimmed.starts_with("refs/") {
        trimmed.to_string()
    } else {
        format!("refs/heads/{trimmed}")
    };
    if !full.starts_with("refs/heads/") {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_INVALID_BRANCH: target branch must be under refs/heads/: '{branch}'"
        )));
    }
    Ok(full)
}

/// Plan a governed template upgrade without modifying the working tree.
pub fn plan_upgrade(
    repo_root: &Path,
    input: &UpgradePlanInput,
) -> Result<UpgradePlanReport, DecapodError> {
    let base_oid = rev_parse_commit(repo_root, &input.base)?;
    let upstream_oid = rev_parse_commit(repo_root, &input.upstream)?;
    if input.reject_submodules {
        assert_no_submodules(repo_root, &upstream_oid)?;
    }

    let base_cfg = load_config_at_rev_opt(repo_root, &base_oid)?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "UPGRADE_POLICY_MISSING: .decapod/config.toml not found at base '{base_oid}'"
        ))
    })?;
    let base_policy = compute_preservation_from_config(&base_cfg, &base_oid)?;
    check_upgrade_policy_downgrade(repo_root, &base_oid, &upstream_oid, &base_cfg, &base_policy)?;

    let base_tree = rev_parse_tree(repo_root, &base_oid)?;
    let upstream_tree = rev_parse_tree(repo_root, &upstream_oid)?;
    let planned_tree = build_preserved_tree(
        repo_root,
        &base_tree,
        &upstream_tree,
        &base_policy.effective_roots,
    )?;

    let mut preserved_paths = Vec::new();
    for p in &base_policy.effective_paths {
        preserved_paths.push(snapshot_preserved_path(repo_root, &base_tree, p)?);
    }

    if planned_tree == base_tree {
        return Ok(UpgradePlanReport {
            schema_version: UPGRADE_PLAN_SCHEMA_VERSION.to_string(),
            status: "up_to_date".to_string(),
            base: base_oid,
            upstream: upstream_oid,
            base_tree,
            upstream_tree,
            planned_tree,
            branch: None,
            commit: None,
            preserved_paths,
            changed_paths: Vec::new(),
        });
    }

    let diff_out = git_out(
        repo_root,
        &["diff-tree", "-r", "--name-only", &base_tree, &planned_tree],
        None,
    )?;
    let mut changed_paths: Vec<String> = String::from_utf8_lossy(&diff_out)
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    changed_paths.sort();

    let (branch_ref, commit_oid) = if let Some(branch) = input.branch.as_deref() {
        let full_ref = validate_upgrade_ref(branch)?;
        let msg = format!(
            "chore(upgrade): apply governed template upgrade from {}\n\nBase: {}\nUpstream: {}\nPreserved-Paths: {}\n",
            &upstream_oid[..upstream_oid.len().min(12)],
            base_oid,
            upstream_oid,
            base_policy.effective_paths.join(", ")
        );
        let commit_out = git_out(
            repo_root,
            &["commit-tree", &planned_tree, "-p", &base_oid, "-m", &msg],
            None,
        )?;
        let commit = String::from_utf8_lossy(&commit_out).trim().to_string();
        git_out(repo_root, &["update-ref", &full_ref, &commit], None)?;
        (Some(full_ref), Some(commit))
    } else {
        (None, None)
    };

    Ok(UpgradePlanReport {
        schema_version: UPGRADE_PLAN_SCHEMA_VERSION.to_string(),
        status: "planned".to_string(),
        base: base_oid,
        upstream: upstream_oid,
        base_tree,
        upstream_tree,
        planned_tree,
        branch: branch_ref,
        commit: commit_oid,
        preserved_paths,
        changed_paths,
    })
}

/// Verify that a candidate upgrade commit matches the exact preserved tree derived from
/// accepted local policy at `<base>` and `<upstream>`.
pub fn verify_upgrade(
    repo_root: &Path,
    input: &UpgradeVerifyInput,
) -> Result<UpgradeVerifyReport, DecapodError> {
    let base_oid = rev_parse_commit(repo_root, &input.base)?;
    let upstream_oid = rev_parse_commit(repo_root, &input.upstream)?;
    let candidate_oid = rev_parse_commit(repo_root, &input.candidate)?;
    if input.reject_submodules {
        assert_no_submodules(repo_root, &upstream_oid)?;
        assert_no_submodules(repo_root, &candidate_oid)?;
    }

    // Verify single-parent fast-forward lineage from base.
    let parents_out = git_out(
        repo_root,
        &["rev-list", "--parents", "-n", "1", &candidate_oid],
        None,
    )?;
    let parents_line = String::from_utf8_lossy(&parents_out);
    let tokens: Vec<&str> = parents_line.split_whitespace().collect();
    if tokens.len() != 2 || tokens[0] != candidate_oid || tokens[1] != base_oid {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_LINEAGE_INVALID: candidate '{candidate_oid}' must be a single-parent child of base '{base_oid}'"
        )));
    }

    let base_cfg = load_config_at_rev_opt(repo_root, &base_oid)?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "UPGRADE_POLICY_MISSING: .decapod/config.toml not found at base '{base_oid}'"
        ))
    })?;
    let base_policy = compute_preservation_from_config(&base_cfg, &base_oid)?;
    check_upgrade_policy_downgrade(repo_root, &base_oid, &upstream_oid, &base_cfg, &base_policy)?;

    let base_tree = rev_parse_tree(repo_root, &base_oid)?;
    let upstream_tree = rev_parse_tree(repo_root, &upstream_oid)?;
    let candidate_tree = rev_parse_tree(repo_root, &candidate_oid)?;
    let expected_tree = build_preserved_tree(
        repo_root,
        &base_tree,
        &upstream_tree,
        &base_policy.effective_roots,
    )?;

    if candidate_tree == base_tree {
        return Err(DecapodError::ValidationError(
            "UPGRADE_NOOP_CANDIDATE: candidate tree is identical to base tree".to_string(),
        ));
    }
    if candidate_tree != expected_tree {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_TREE_MISMATCH: candidate tree '{candidate_tree}' does not match expected preserved tree '{expected_tree}'"
        )));
    }

    let mut preserved_paths = Vec::new();
    for p in &base_policy.effective_paths {
        let before = snapshot_preserved_path(repo_root, &base_tree, p)?;
        let after = snapshot_preserved_path(repo_root, &candidate_tree, p)?;
        if before != after {
            return Err(DecapodError::ValidationError(format!(
                "UPGRADE_PRESERVATION_VIOLATION: preserved path '{p}' changed between base and candidate"
            )));
        }
        preserved_paths.push(after);
    }

    Ok(UpgradeVerifyReport {
        schema_version: UPGRADE_VERIFY_SCHEMA_VERSION.to_string(),
        status: "verified".to_string(),
        base: base_oid,
        upstream: upstream_oid,
        candidate: candidate_oid,
        candidate_tree,
        preserved_paths,
    })
}

/// Apply a verified upgrade candidate via fast-forward merge after re-checking base,
/// cleanliness, and preservation invariants at apply time.
pub fn apply_upgrade(
    repo_root: &Path,
    input: &UpgradeApplyInput,
) -> Result<UpgradeApplyReport, DecapodError> {
    let base_oid = rev_parse_commit(repo_root, &input.base)?;
    let head_oid = rev_parse_commit(repo_root, "HEAD")?;
    if head_oid != base_oid {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_STALE_BASE: HEAD ({head_oid}) no longer matches expected base ({base_oid}); aborting without modifying working tree"
        )));
    }

    let status_out = git_out(
        repo_root,
        &["status", "--porcelain", "--untracked-files=normal"],
        None,
    )?;
    if !status_out.is_empty() {
        return Err(DecapodError::ValidationError(
            "UPGRADE_DIRTY_WORKING_TREE: working tree has uncommitted or untracked changes; aborting without resetting local work"
                .to_string(),
        ));
    }

    let verified = verify_upgrade(
        repo_root,
        &UpgradeVerifyInput {
            base: base_oid.clone(),
            upstream: input.upstream.clone(),
            candidate: input.candidate.clone(),
            reject_submodules: input.reject_submodules,
        },
    )?;

    git_out(
        repo_root,
        &[
            "merge",
            "--ff-only",
            "--no-overwrite-ignore",
            &verified.candidate,
        ],
        None,
    )?;

    let post_head = rev_parse_commit(repo_root, "HEAD")?;
    if post_head != verified.candidate {
        return Err(DecapodError::ValidationError(format!(
            "UPGRADE_POST_APPLY_MISMATCH: HEAD ({post_head}) does not match applied candidate ({})",
            verified.candidate
        )));
    }

    Ok(UpgradeApplyReport {
        schema_version: UPGRADE_APPLY_SCHEMA_VERSION.to_string(),
        status: "applied".to_string(),
        base: verified.base,
        upstream: verified.upstream,
        candidate: verified.candidate,
        preserved_paths: verified.preserved_paths,
    })
}

pub fn render_preservation_human(report: &UpgradePreservationReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Upgrade Preservation Policy ({}, source={})\n",
        report.schema_version, report.source_rev
    ));
    out.push_str(&format!(
        "Include governance.protected_paths: {}\n",
        report.include_protected_paths
    ));
    out.push_str(&format!(
        "Effective preserved paths ({}): {}\n",
        report.effective_paths.len(),
        if report.effective_paths.is_empty() {
            "(none)".to_string()
        } else {
            report.effective_paths.join(", ")
        }
    ));
    out
}
