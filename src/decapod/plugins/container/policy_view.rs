//! Give the host-root policy resolver a read-only Git boundary without
//! mounting the host object database, refs, hooks, index or remote URLs.
use super::{CONTROL_TIMEOUT, run_git};
use crate::core::{
    bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination},
    db_maintenance,
    error::DecapodError,
};
use std::{path::Path, process::Command};
use tempfile::TempDir;

fn invalid(reason: &str) -> DecapodError {
    DecapodError::ValidationError(format!("CONTAINER_POLICY_VIEW_UNAVAILABLE: {reason}"))
}

/// Retain the directory for the entire runtime invocation. In particular,
/// never derive the policy ref from a proposed --pr-base or a writable clone.
pub(super) fn prepare(repo: &Path, base: &str) -> Result<TempDir, DecapodError> {
    // An inherited Git directory could redirect init or update-ref to the host.
    for key in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
    ] {
        if std::env::var_os(key).is_some() {
            return Err(invalid("unexpected Git directory override"));
        }
    }
    let (_, cfg, revision, violation) =
        db_maintenance::resolve_repository_policy(repo).map_err(|(code, _)| invalid(code))?;
    let effective_backend = cfg.repo.effective_backend();
    if !effective_backend.is_offline_local()
        || violation.is_some()
        || !matches!(revision.split_once(':'), Some((oid, "clean" | "accepted-ref")) if oid == base)
    {
        return Err(invalid(
            "expected a clean accepted policy at the captured base",
        ));
    }
    let branch = cfg.repo.base_branch.as_deref().unwrap_or("master");
    let reference = format!("refs/remotes/origin/{branch}");
    let local = format!("refs/heads/{branch}");
    run_git(repo, &["check-ref-format", &reference])?;
    run_git(repo, &["check-ref-format", &local])?;
    let view = tempfile::Builder::new()
        .prefix("decapod-policy-")
        .tempdir()?;
    let root = view.path();
    let format = match base.len() {
        40 => "--object-format=sha1",
        64 => "--object-format=sha256",
        _ => return Err(invalid("invalid base object ID")),
    };
    run_git(root, &["init", "--quiet", "--template=", format])?;

    // Explicit object list, no revision walk. Git can verify the original
    // commit -> root tree -> .decapod tree -> policy blob chain offline.
    let objects = Command::new("git")
        .current_dir(repo)
        .args([
            "--no-replace-objects",
            "rev-parse",
            base,
            &format!("{base}^{{tree}}"),
            &format!("{base}:.decapod"),
            &format!("{base}:.decapod/config.toml"),
        ])
        .bounded_output(CONTROL_TIMEOUT)?;
    if !objects.status.success() {
        return Err(invalid("accepted policy objects missing"));
    }
    let prefix = root.join(".git/objects/pack/pack");
    let pack = Command::new("git")
        .current_dir(repo)
        .args(["--no-replace-objects", "pack-objects", "--no-reuse-delta"])
        .arg(prefix)
        .bounded_capture_with_stdin(
            &objects.stdout,
            ProcessLimits {
                timeout: CONTROL_TIMEOUT,
                max_output_bytes: 4096,
            },
            &Cancellation::default(),
        )?;
    if pack.termination != Termination::Exited || !pack.output.status.success() {
        return Err(invalid("cannot pack accepted policy objects"));
    }
    // A remote-tracking ref cannot confer local authority. Only project a local
    // branch when the host actually has that exact accepted tip.
    let local = format!("refs/heads/{branch}");
    run_git(repo, &["check-ref-format", &local])?;
    let tip = crate::core::entrypoint_integrity::history_git(
        repo,
        &["rev-parse", "--verify", &format!("{local}^{{commit}}")],
    );
    if tip.is_some_and(|out| {
        out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == base
    }) {
        run_git(root, &["update-ref", &local, base])?;
    } else if cfg
        .proof
        .repository_contract
        .as_ref()
        .is_some_and(|contract| contract.canonical_local_target)
    {
        return Err(invalid(
            "local branch does not match the accepted policy commit",
        ));
    }
    run_git(root, &["update-ref", &reference, base])?;
    run_git(
        root,
        &["symbolic-ref", "refs/remotes/origin/HEAD", &reference],
    )?;
    run_git(root, &["update-ref", "--no-deref", "HEAD", base])?;
    // Canonical local readiness reads refs/heads/<base>. Both names must
    // resolve to the same captured object without attaching HEAD to either.
    run_git(root, &["update-ref", &local, base])?;
    Ok(view)
}
