//! Repository-owned, local-native readiness adapter.
//!
//! This host supplies invocations to the existing immutable-snapshot runner. It
//! neither interprets workflows nor manufactures provider execution evidence.
//! Tool installations and their declared closure are explicitly reviewed; no
//! Rust, Cargo, Decapod executable, ambient PATH or installation is assumed.
use super::*;
use crate::core::snapshot_provider;
use crate::core::{proof::ProofDef, repository_profile};

pub struct RepositoryHost<'a> {
    options: Options,
    repository: Option<snapshot_provider::Repository>,
    local_target_root: Option<PathBuf>,
    git_remote_url: Option<String>,
    remote_url: String,
    carrier_proof: Option<PathBuf>,
    project_check: PrerequisiteCallback<'a>,
    authorize: NativeAuthorizer<'a>,
    authorized_commands: BTreeMap<CheckKey, AuthorizedRepositoryProof>,
}

/// In-process authority for one exact, validated repository proof invocation.
/// Only this host can mint the seal, after the complete source/command contract
/// and selection have been checked. Serialized declarations are not seals.
pub struct AuthorizedRepositoryProof {
    invocation_digest: String,
    toolchain_digest: String,
    command_contract_digest: String,
    source_inventory_digest: String,
    source_root: PathBuf,
    repository: String,
    target: Option<String>,
    /// Verified symlink -> canonical target mappings observed at selection time
    /// (for declared `program`, `toolchain_files`, `PATH` directories, and
    /// symlinked executables inside `PATH`). Re-checked before and after launch
    /// so concurrent link retargeting fails closed.
    verified_symlinks: BTreeMap<PathBuf, PathBuf>,
    deadline: Instant,
    cancel: Cancellation,
}

impl AuthorizedRepositoryProof {
    pub(crate) fn verify(&self, invocation: &Invocation) -> io::Result<()> {
        let remaining = self
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "REPOSITORY_PROOF_SEAL_EXPIRED: original validation deadline elapsed",
                )
            })?;
        for (link, expected_target) in &self.verified_symlinks {
            let current_target = fs::canonicalize(link).map_err(|error| {
                invalid(format!(
                    "REPOSITORY_PROOF_SEAL_MISMATCH: verified symlink {:?} is no longer resolvable: {error}",
                    link.display()
                ))
            })?;
            if current_target != *expected_target {
                return Err(invalid(format!(
                    "REPOSITORY_PROOF_SEAL_MISMATCH: verified symlink {:?} retargeted from {:?} to {:?}",
                    link.display(),
                    expected_target.display(),
                    current_target.display()
                )));
            }
        }
        if invocation.capabilities
            != native_proof::ReviewedCapabilities::RepositoryDeclaredLocalCheck
            || invocation.digest()? != self.invocation_digest
            || native_proof::toolchain_digest_bounded(invocation, remaining, &self.cancel)?
                != self.toolchain_digest
        {
            return Err(invalid(
                "REPOSITORY_PROOF_SEAL_MISMATCH: invocation or measured tools changed",
            ));
        }
        Ok(())
    }

    fn verify_context(&self, project: &CurrentProject) -> io::Result<()> {
        let declaration = project
            .configuration
            .required_profile
            .as_ref()
            .ok_or_else(|| invalid("repository proof declaration missing"))?;
        let contract = project
            .configuration
            .repository_contract
            .as_ref()
            .ok_or_else(|| invalid("repository proof contract missing"))?;
        let catalog = repository_profile::required_catalog_for_target(
            declaration,
            &project.sources,
            &project.facts,
            &project.configuration.commands,
            contract,
            self.target.as_deref(),
        )
        .map_err(io::Error::other)?;
        if project.configuration.validation_buildkite_preflights
            || project.identity_inputs.root != self.source_root
            || project.identity_inputs.repository != self.repository
            || project.target_scope.as_ref().map(|s| s.target.as_str()) != self.target.as_deref()
            || catalog.obligations() != project.catalog.obligations()
            || project.sources.digest().map_err(io::Error::other)? != self.source_inventory_digest
            || contract.reviewed_commands_digest != self.command_contract_digest
        {
            return Err(invalid(
                "REPOSITORY_PROOF_SEAL_STALE: reviewed source or command contract changed",
            ));
        }
        Ok(())
    }
}

impl<'a> RepositoryHost<'a> {
    pub fn new<P, A>(
        options: Options,
        remote_url: String,
        project_check: P,
        authorize: A,
    ) -> io::Result<Self>
    where
        P: FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a,
        A: FnMut(NativeAction<'_>) -> io::Result<()> + 'a,
    {
        let name = remote_url
            .strip_prefix("https://github.com/")
            .and_then(|value| value.strip_suffix(".git"))
            .ok_or_else(|| invalid("expected canonical HTTPS GitHub remote"))?;
        let (owner, repository) = name
            .split_once('/')
            .ok_or_else(|| invalid("invalid repository target identity"))?;
        let repository = snapshot_provider::Repository::new(owner, repository)?;
        if repository.https_url() != remote_url
            || ![name, remote_url.as_str()].contains(&options.repository.as_str())
        {
            return Err(invalid(
                "canonical remote differs from independently resolved repository",
            ));
        }
        Ok(Self {
            options,
            repository: Some(repository),
            local_target_root: None,
            git_remote_url: None,
            remote_url,
            carrier_proof: None,
            project_check: Box::new(project_check),
            authorize: Box::new(authorize),
            authorized_commands: BTreeMap::new(),
        })
    }

    /// Forge-independent pure-Git remote target (`DeliveryTier::GitPublished`)
    /// under accepted `repo.pr-readiness.v1` local proof (#2216). Re-verifies
    /// the resolved remote at construction and at every accepted-target read.
    pub(crate) fn git_remote<P, A>(
        options: Options,
        remote_url: String,
        project_check: P,
        authorize: A,
    ) -> io::Result<Self>
    where
        P: FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a,
        A: FnMut(NativeAction<'_>) -> io::Result<()> + 'a,
    {
        let resolved = crate::core::workspace::resolve_readiness_repository(&options.root)
            .map_err(io::Error::other)?;
        if resolved.delivery_tier != crate::core::workspace::DeliveryTier::GitPublished
            || resolved.local_target_root.is_some()
            || resolved.canonical_name != options.repository
            || resolved.remote_url != remote_url
        {
            return Err(invalid("GIT_REMOTE_TARGET_IDENTITY_CHANGED"));
        }
        Ok(Self {
            options,
            repository: None,
            local_target_root: None,
            git_remote_url: Some(remote_url.clone()),
            remote_url,
            carrier_proof: None,
            project_check: Box::new(project_check),
            authorize: Box::new(authorize),
            authorized_commands: BTreeMap::new(),
        })
    }

    /// Local authority is selected by the accepted canonical resolver, never by
    /// a URL argument or provider failure. The proof runner remains unchanged.
    pub(crate) fn canonical_local<P, A>(
        options: Options,
        root: PathBuf,
        project_check: P,
        authorize: A,
    ) -> io::Result<Self>
    where
        P: FnMut(&RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> + 'a,
        A: FnMut(NativeAction<'_>) -> io::Result<()> + 'a,
    {
        let resolved = crate::core::workspace::resolve_readiness_repository(&options.root)
            .map_err(io::Error::other)?;
        if resolved.local_target_root.as_ref() != Some(&root)
            || resolved.canonical_name != options.repository
        {
            return Err(invalid("LOCAL_TARGET_IDENTITY_CHANGED"));
        }
        Ok(Self {
            options,
            repository: None,
            remote_url: root.to_string_lossy().into_owned(),
            local_target_root: Some(root),
            git_remote_url: None,
            carrier_proof: None,
            project_check: Box::new(project_check),
            authorize: Box::new(authorize),
            authorized_commands: BTreeMap::new(),
        })
    }

    pub(crate) fn with_carrier_proof(mut self, path: Option<PathBuf>) -> Self {
        self.carrier_proof = path;
        self
    }

    fn query_target(
        &mut self,
        repository: &str,
        branch: &str,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<String> {
        if repository != self.options.repository || branch != self.options.base_branch {
            return Err(invalid("target query identity changed"));
        }
        let reference = format!("refs/heads/{branch}");
        if !snapshot_provider::branch(&reference) {
            return Err(invalid("invalid accepted target branch"));
        }
        (self.authorize)(NativeAction::TargetRead {
            program: &self.options.git,
            remote_url: &self.remote_url,
            full_ref: &reference,
        })?;
        if let Some(root) = &self.local_target_root {
            // Re-resolve the accepted authority at every target observation.
            // An authority/branch/path change never switches to another host.
            let current = crate::core::workspace::resolve_readiness_repository(&self.options.root)
                .map_err(io::Error::other)?;
            if current.local_target_root.as_ref() != Some(root)
                || current.canonical_name != repository
            {
                return Err(invalid("LOCAL_TARGET_IDENTITY_CHANGED"));
            }
            let oid = crate::core::workspace::read_canonical_local_git(
                root,
                &self.options.git,
                &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
            )
            .map_err(io::Error::other)?;
            budget.remaining()?;
            if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid(
                    "LOCAL_TARGET_INVALID: expected exact commit identity",
                ));
            }
            return Ok(oid);
        }
        if let Some(git_remote) = &self.git_remote_url {
            let current = crate::core::workspace::resolve_readiness_repository(&self.options.root)
                .map_err(io::Error::other)?;
            if current.delivery_tier != crate::core::workspace::DeliveryTier::GitPublished
                || current.local_target_root.is_some()
                || current.canonical_name != repository
                || current.remote_url != *git_remote
            {
                return Err(invalid("GIT_REMOTE_TARGET_IDENTITY_CHANGED"));
            }
            let allow_local_file =
                crate::core::workspace::is_local_filesystem_remote_url(git_remote);
            let line = crate::core::workspace::read_git_remote_ref_line(
                &self.options.git,
                git_remote,
                &reference,
                allow_local_file,
            )
            .map_err(io::Error::other)?;
            budget.remaining()?;
            let Some((oid, _)) = line.split_once('\t') else {
                return Err(invalid(
                    "GIT_REMOTE_TARGET_INVALID: expected exact commit identity",
                ));
            };
            return Ok(oid.to_string());
        }
        // The operation above authorizes this exact read. Reuse the existing
        // transport's configured authentication and URL-rewrite guard; do not
        // inspect credentials, change configuration or try an auth fallback.
        let mut runner =
            snapshot_provider::OfficialCli::git_only(self.options.git.clone(), |_, _| Ok(()))?;
        let query_budget = snapshot_provider::Budget::new(
            budget.remaining()?.min(Duration::from_secs(30)),
            budget.output_limit().min(16 * 1024 * 1024),
            budget.cancellation(),
        )?;
        snapshot_provider::snapshot::accepted_target(
            &mut runner,
            &self.options.root,
            self.repository
                .as_ref()
                .ok_or_else(|| invalid("GitHub target identity missing"))?,
            &reference,
            &query_budget,
        )?
        .ok_or_else(|| invalid("ACCEPTED_TARGET_UNAVAILABLE: accepted branch was not found"))
    }
}

impl Host for RepositoryHost<'_> {
    fn carrier_proof_path(&self) -> Option<&Path> {
        self.carrier_proof.as_deref()
    }

    fn target_remote_url(&self) -> Option<&str> {
        Some(self.remote_url.as_str())
    }

    fn project_check(&mut self, budget: &RuntimeBudget<'_>) -> io::Result<ProjectPrerequisites> {
        (self.project_check)(budget)
    }

    fn accepted_target(
        &mut self,
        repository: &str,
        branch: &str,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<String> {
        self.query_target(repository, branch, budget)
    }

    fn select(
        &mut self,
        project: &CurrentProject,
        budget: &RuntimeBudget<'_>,
    ) -> Result<ExecutionSelection, Vec<Blocker>> {
        self.authorized_commands.clear();
        if project
            .configuration
            .repository_contract
            .as_ref()
            .is_some_and(|contract| contract.canonical_local_target)
            != self.local_target_root.is_some()
        {
            return Err(vec![Blocker::new(
                "LOCAL_TARGET_HOST_MISMATCH",
                "accepted target authority differs from the selected sealed host",
            )]);
        }
        let platform = native_proof::NativePlatform::current().map_err(|error| {
            vec![Blocker::new(
                "REPOSITORY_COMMAND_PLATFORM",
                error.to_string(),
            )]
        })?;
        let (selection, verified_symlinks_by_key) =
            select_commands_for_platform_with_links(project, budget, platform)?;
        let sources = project
            .sources
            .digest()
            .map_err(|error| vec![Blocker::new("REPOSITORY_PROOF_SEAL", error.to_string())])?;
        let contract = project
            .configuration
            .repository_contract
            .as_ref()
            .ok_or_else(|| {
                vec![Blocker::new(
                    "REPOSITORY_PROOF_SEAL",
                    "validated contract disappeared",
                )]
            })?;
        for (key, binding) in &selection.bindings {
            self.authorized_commands.insert(
                key.clone(),
                AuthorizedRepositoryProof {
                    invocation_digest: binding.invocation_digest.clone(),
                    toolchain_digest: binding.toolchain_digest.clone(),
                    command_contract_digest: contract.reviewed_commands_digest.clone(),
                    source_inventory_digest: sources.clone(),
                    source_root: project.identity_inputs.root.clone(),
                    repository: project.identity_inputs.repository.clone(),
                    target: project.target_scope.as_ref().map(|s| s.target.clone()),
                    verified_symlinks: verified_symlinks_by_key
                        .get(key)
                        .cloned()
                        .unwrap_or_default(),
                    deadline: budget.deadline,
                    cancel: budget.cancel.clone(),
                },
            );
        }
        Ok(selection)
    }

    fn execute(
        &mut self,
        project: &CurrentProject,
        selection: &ExecutionSelection,
        plan: &evidence::ExpectedPlan,
        identity: &evidence::MaterialIdentity,
        evidence_directory: &Path,
        budget: &RuntimeBudget<'_>,
    ) -> io::Result<ExecutedSuite> {
        // Authorize the complete frozen selection before executing any check.
        // The common runner retains bounded execution, snapshot custody and
        // independent before/after executable, source and target measurement.
        if selection.native_invocations.keys().collect::<BTreeSet<_>>()
            != self.authorized_commands.keys().collect::<BTreeSet<_>>()
        {
            return Err(invalid(
                "REPOSITORY_PROOF_SEAL_MISSING: select the complete reviewed contract before execution",
            ));
        }
        let mut path = begin_native_path(project, identity, plan, evidence_directory)?;
        for (key, invocation) in &selection.native_invocations {
            budget.remaining()?;
            let seal = &self.authorized_commands[key];
            seal.verify_context(project)?;
            seal.verify(invocation)?;
            verify_invocation_path(invocation, &project.identity_inputs.root, budget)?;
            (self.authorize)(NativeAction::RepositoryCheck { invocation, seal })?;
            if let Some(observed) = &mut path {
                observed.authorized(key, &invocation.digest()?)?;
            }
        }
        let mut result = execute_native(
            project,
            selection,
            plan,
            identity,
            evidence_directory,
            budget,
        )?;
        for (key, invocation) in &selection.native_invocations {
            let seal = &self.authorized_commands[key];
            seal.verify(invocation)?;
            verify_invocation_path(invocation, &project.identity_inputs.root, budget)?;
        }
        finish_native_path(
            project,
            identity,
            plan,
            evidence_directory,
            path,
            &mut result,
        )?;
        Ok(result)
    }
}

pub(crate) fn path_is_inside_checkout(path: &Path, root: &Path, canonical_root: &Path) -> bool {
    path.starts_with(root) || path.starts_with(canonical_root)
}

pub(crate) fn installed_file(raw_path: &str, root: &Path) -> io::Result<PathBuf> {
    let path = PathBuf::from(raw_path);
    if raw_path.trim().is_empty() || !path.is_absolute() {
        return Err(invalid(format!(
            "installed tool path {raw_path:?} rejected (reason=not_absolute): repository tools must be absolute installed files outside the source checkout"
        )));
    }
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if path_is_inside_checkout(&path, root, &canonical_root) {
        return Err(invalid(format!(
            "installed tool path {raw_path:?} rejected (reason=inside_checkout): repository tools must be outside the source checkout"
        )));
    }
    let link_meta = fs::symlink_metadata(&path).map_err(|error| {
        let reason = if error.kind() == io::ErrorKind::NotFound {
            "missing"
        } else {
            "metadata_unreadable"
        };
        invalid(format!(
            "installed tool path {raw_path:?} rejected (reason={reason}): {error}"
        ))
    })?;
    let is_symlink = link_meta.file_type().is_symlink();
    let canonical = fs::canonicalize(&path).map_err(|error| {
        let reason = match (is_symlink, error.kind()) {
            (true, io::ErrorKind::NotFound) => "symlink_target_missing",
            (true, _) => "symlink_unresolvable",
            (false, io::ErrorKind::NotFound) => "missing",
            (false, _) => "canonicalize_failed",
        };
        invalid(format!(
            "installed tool path {raw_path:?} rejected (reason={reason}): {error}"
        ))
    })?;
    if path_is_inside_checkout(&canonical, root, &canonical_root) {
        return Err(invalid(format!(
            "installed tool path {raw_path:?} -> {:?} rejected (reason=inside_checkout): resolved canonical target must be outside the source checkout",
            canonical.display()
        )));
    }
    let target_meta = fs::symlink_metadata(&canonical).map_err(|error| {
        invalid(format!(
            "installed tool path {raw_path:?} -> {:?} rejected (reason=target_metadata_unreadable): {error}",
            canonical.display()
        ))
    })?;
    if !target_meta.is_file() {
        return Err(invalid(format!(
            "installed tool path {raw_path:?} -> {:?} rejected (reason=not_regular_file): resolved canonical target must be a regular file",
            canonical.display()
        )));
    }
    Ok(canonical)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedDeclaredPath {
    canonical_path: String,
    projection: Option<BTreeMap<String, PathBuf>>,
    verified_symlinks: BTreeMap<PathBuf, PathBuf>,
}

fn declared_path(
    path: Option<&String>,
    installed: &BTreeSet<PathBuf>,
    root: &Path,
    budget: &RuntimeBudget<'_>,
) -> io::Result<ResolvedDeclaredPath> {
    inspect_path(path, installed, root, budget, false)
}

/// Literal search paths must still contain only reviewed tools. During selection
/// we may instead freeze a name-to-object map and never expose the original PATH.
fn inspect_path(
    path: Option<&String>,
    installed: &BTreeSet<PathBuf>,
    root: &Path,
    budget: &RuntimeBudget<'_>,
    allow_projection: bool,
) -> io::Result<ResolvedDeclaredPath> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Ok(ResolvedDeclaredPath {
            canonical_path: String::new(),
            projection: None,
            verified_symlinks: BTreeMap::new(),
        });
    };
    let mut excluded = BTreeSet::new();
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut entries_left = 4096_usize;
    let mut canonical_dirs = Vec::new();
    let mut seen_dirs = BTreeSet::new();
    let mut seen_executables: BTreeMap<std::ffi::OsString, PathBuf> = BTreeMap::new();
    let mut verified_symlinks = BTreeMap::new();
    for directory in std::env::split_paths(path) {
        budget.remaining()?;
        if directory.as_os_str().is_empty() {
            return Err(invalid(
                "repository PATH entry \"\" rejected (reason=empty_path_entry): empty PATH segments implicitly search the working directory",
            ));
        }
        if !directory.is_absolute() {
            return Err(invalid(format!(
                "repository PATH entry {:?} rejected (reason=not_absolute): repository PATH must name absolute installed tool directories",
                directory.display()
            )));
        }
        if path_is_inside_checkout(&directory, root, &canonical_root) {
            return Err(invalid(format!(
                "repository PATH entry {:?} rejected (reason=inside_checkout): repository PATH directory must be outside the source checkout",
                directory.display()
            )));
        }
        let dir_meta = fs::symlink_metadata(&directory).map_err(|error| {
            let reason = if error.kind() == io::ErrorKind::NotFound {
                "missing"
            } else {
                "metadata_unreadable"
            };
            invalid(format!(
                "repository PATH entry {:?} rejected (reason={reason}): {error}",
                directory.display()
            ))
        })?;
        let dir_is_symlink = dir_meta.file_type().is_symlink();
        let canonical_dir = fs::canonicalize(&directory).map_err(|error| {
            let reason = match (dir_is_symlink, error.kind()) {
                (true, io::ErrorKind::NotFound) => "symlink_target_missing",
                (true, _) => "symlink_unresolvable",
                (false, io::ErrorKind::NotFound) => "missing",
                (false, _) => "canonicalize_failed",
            };
            invalid(format!(
                "repository PATH entry {:?} rejected (reason={reason}): {error}",
                directory.display()
            ))
        })?;
        if path_is_inside_checkout(&canonical_dir, root, &canonical_root) {
            return Err(invalid(format!(
                "repository PATH entry {:?} -> {:?} rejected (reason=inside_checkout): resolved PATH directory must be outside the source checkout",
                directory.display(),
                canonical_dir.display()
            )));
        }
        if !canonical_dir.is_dir() {
            return Err(invalid(format!(
                "repository PATH entry {:?} -> {:?} rejected (reason=not_directory): resolved PATH entry must be a directory",
                directory.display(),
                canonical_dir.display()
            )));
        }
        if canonical_dir != directory {
            verified_symlinks.insert(directory.clone(), canonical_dir.clone());
        }
        if !seen_dirs.insert(canonical_dir.clone()) {
            continue;
        }
        canonical_dirs.push(canonical_dir.clone());
        for entry in fs::read_dir(&canonical_dir)? {
            budget.remaining()?;
            entries_left = entries_left
                .checked_sub(1)
                .ok_or_else(|| invalid("repository PATH inventory exceeds its bound"))?;
            let entry = entry?;
            let entry_path = entry.path();
            let file_type = entry.file_type()?;
            let target = if file_type.is_symlink() {
                let target = fs::canonicalize(&entry_path).map_err(|error| {
                    let reason = if error.kind() == io::ErrorKind::NotFound {
                        "symlink_target_missing"
                    } else {
                        "symlink_unresolvable"
                    };
                    invalid(format!(
                        "repository PATH entry {:?} rejected (reason={reason}): {error}",
                        entry_path.display()
                    ))
                })?;
                let target_meta = fs::symlink_metadata(&target).map_err(|error| {
                    invalid(format!(
                        "repository PATH entry {:?} -> {:?} rejected (reason=target_metadata_unreadable): {error}",
                        entry_path.display(),
                        target.display()
                    ))
                })?;
                if target_meta.is_dir() {
                    continue;
                }
                if !target_meta.is_file() {
                    return Err(invalid(format!(
                        "repository PATH entry {:?} -> {:?} rejected (reason=not_regular_file): non-regular file in reviewed PATH directory",
                        entry_path.display(),
                        target.display()
                    )));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if target_meta.permissions().mode() & 0o111 == 0 {
                        continue;
                    }
                }
                if path_is_inside_checkout(&target, root, &canonical_root) {
                    return Err(invalid(format!(
                        "repository PATH entry {:?} -> {:?} rejected (reason=inside_checkout): executable symlink target must be outside the source checkout",
                        entry_path.display(),
                        target.display()
                    )));
                }
                target
            } else {
                let metadata = fs::symlink_metadata(&entry_path)?;
                if !metadata.is_file() {
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o111 == 0 {
                        continue;
                    }
                }
                fs::canonicalize(&entry_path)?
            };
            let name = entry.file_name();
            let measured = installed.contains(&target);
            if !measured && (!allow_projection || !cfg!(unix)) {
                return Err(invalid(format!(
                    "repository PATH entry {:?} rejected (reason=unmeasured_executable): repository PATH exposes an executable outside the declared toolchain; use a dedicated reviewed tool directory",
                    entry_path.display()
                )));
            }
            // Never skip over a shadow to reach a differently resolved tool.
            if (measured && excluded.contains(&name))
                || seen_executables
                    .get(&name)
                    .is_some_and(|prior| prior != &target)
            {
                return Err(invalid(format!(
                    "repository PATH entry {:?} rejected (reason=ambiguous_shadowed_executable)",
                    entry_path.display()
                )));
            }
            if !measured {
                excluded.insert(name);
                continue;
            }
            if file_type.is_symlink() {
                verified_symlinks.insert(entry_path, target.clone());
            }
            seen_executables.insert(name, target);
        }
    }
    let projection = if excluded.is_empty() {
        None
    } else {
        let mut links = BTreeMap::new();
        for (name, target) in seen_executables {
            let name = name
                .into_string()
                .map_err(|_| invalid("non-UTF8 measured tool name"))?;
            links.insert(name, target);
        }
        Some(links)
    };
    let joined = std::env::join_paths(&canonical_dirs)
        .map_err(|error| invalid(format!("failed to join canonical repository PATH: {error}")))?;
    let canonical_path = joined
        .into_string()
        .map_err(|_| invalid("canonical repository PATH is not valid UTF-8"))?;
    Ok(ResolvedDeclaredPath {
        canonical_path,
        projection,
        verified_symlinks,
    })
}

fn verify_invocation_path(
    invocation: &Invocation,
    root: &Path,
    budget: &RuntimeBudget<'_>,
) -> io::Result<()> {
    let installed = invocation
        .toolchain_files
        .values()
        .cloned()
        .chain(std::iter::once(invocation.program.clone()))
        .collect();
    match invocation.environment.get("PATH") {
        Some(native_proof::Value::Literal(path)) => {
            declared_path(Some(path), &installed, root, budget)?;
            Ok(())
        }
        Some(native_proof::Value::MeasuredPath { directories, links }) => {
            let current = inspect_path(Some(directories), &installed, root, budget, true)?;
            if current.projection.as_ref() != Some(links) || &current.canonical_path != directories
            {
                return Err(invalid(
                    "REPOSITORY_PROOF_SEAL_MISMATCH: measured PATH changed",
                ));
            }
            Ok(())
        }
        _ => Err(invalid(
            "repository execution requires an explicit reviewed PATH",
        )),
    }
}

#[cfg(test)]
fn command_invocation(
    command: &ProofDef,
    execution: &repository_profile::RepositoryExecution,
    root: &Path,
    budget: &RuntimeBudget<'_>,
) -> io::Result<Invocation> {
    command_invocation_for_platform(
        command,
        execution,
        root,
        budget,
        native_proof::NativePlatform::current()?,
    )
    .map(|(invocation, _)| invocation)
}

type VerifiedSymlinkMap = BTreeMap<PathBuf, PathBuf>;
type VerifiedSymlinksByCheck = BTreeMap<CheckKey, VerifiedSymlinkMap>;

fn command_invocation_for_platform(
    command: &ProofDef,
    execution: &repository_profile::RepositoryExecution,
    root: &Path,
    budget: &RuntimeBudget<'_>,
    platform: native_proof::NativePlatform,
) -> io::Result<(Invocation, VerifiedSymlinkMap)> {
    budget.remaining()?;
    let (declared_program, declared_toolchain) = execution
        .resolve_for_platform(platform)
        .map_err(io::Error::other)?;
    let resolved_env = execution
        .resolve_environment_for_platform(platform)
        .map_err(io::Error::other)?;
    let mut verified_symlinks = BTreeMap::new();
    let program = installed_file(declared_program, root)?;
    let declared_program_path = PathBuf::from(declared_program);
    if declared_program_path != program {
        verified_symlinks.insert(declared_program_path, program.clone());
    }
    let mut toolchain_files = BTreeMap::new();
    for (name, path) in declared_toolchain {
        budget.remaining()?;
        if name.trim().is_empty() || name == "program" {
            return Err(invalid("invalid declared toolchain label"));
        }
        let canonical = installed_file(path, root)?;
        let declared_path_buf = PathBuf::from(path);
        if declared_path_buf != canonical {
            verified_symlinks.insert(declared_path_buf, canonical.clone());
        }
        toolchain_files.insert(name.clone(), canonical);
    }
    if toolchain_files.is_empty() {
        return Err(invalid(
            "repository command requires its declared runtime/toolchain files",
        ));
    }
    let installed = toolchain_files
        .values()
        .cloned()
        .chain(std::iter::once(program.clone()))
        .collect();
    // Older cross-platform contracts may include another platform's missing
    // program directory in their shared PATH. Only omit that exact directory.
    let mut search = resolved_env.get("PATH").cloned();
    if let Some(path) = search.as_ref().filter(|p| !p.is_empty()) {
        if std::env::split_paths(path).any(|dir| dir.as_os_str().is_empty()) {
            return Err(invalid(
                "repository PATH rejected (reason=empty_path_entry)",
            ));
        }
        let key = repository_profile::platform_key(platform);
        let dirs = std::env::split_paths(path).filter(|dir| {
            let foreign = execution.platforms.iter().any(|(name, other)| {
                repository_profile::is_valid_platform_key(name)
                    && Some(name.as_str()) != key
                    && Path::new(&other.program).parent() == Some(dir.as_path())
            });
            !(foreign
                && dir.is_absolute()
                && !dir
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
                && Path::new(declared_program).parent() != Some(dir.as_path())
                && fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
        });
        search = Some(
            std::env::join_paths(dirs)
                .map_err(|_| invalid("invalid PATH"))?
                .into_string()
                .map_err(|_| invalid("non-UTF8 PATH"))?,
        );
    }
    let resolved_path = inspect_path(search.as_ref(), &installed, root, budget, true)?;
    verified_symlinks.extend(resolved_path.verified_symlinks);
    if resolved_env.contains_key("HOME") {
        return Err(invalid(
            "repository HOME is reserved for owned execution scratch",
        ));
    }
    let mut environment: BTreeMap<_, _> = resolved_env
        .iter()
        .map(|(name, value)| (name.clone(), native_proof::Value::Literal(value.clone())))
        .collect();
    environment.insert(
        "HOME".into(),
        native_proof::Value::ScratchPath("home".into()),
    );
    // An absent PATH can trigger libc's default executable search path. Keep
    // both the caller's PATH and that implicit fallback out of this contract.
    // Store the canonicalized PATH directories so link retargeting cannot
    // redirect PATH resolution after verification.
    environment.insert(
        "PATH".into(),
        match resolved_path.projection {
            Some(links) => native_proof::Value::MeasuredPath {
                directories: resolved_path.canonical_path,
                links,
            },
            None => native_proof::Value::Literal(resolved_path.canonical_path),
        },
    );
    Ok((
        Invocation {
            platform,
            program,
            toolchain_files,
            arguments: command
                .args
                .iter()
                .cloned()
                .map(native_proof::Value::Literal)
                .collect(),
            directory: PathBuf::from(&execution.directory),
            environment,
            purpose: native_proof::ExecutionPurpose::SourceCheck,
            capabilities: native_proof::ReviewedCapabilities::RepositoryDeclaredLocalCheck,
            timeout_ms: execution.timeout_seconds.saturating_mul(1000),
            output_limit: budget.output_limit().min(64 * 1024 * 1024),
            artifacts: BTreeSet::new(),
            following: Vec::new(),
        },
        verified_symlinks,
    ))
}

/// Select every required repository command only after independently checking
/// the explicit profile, source and command/execution contract. This seam is
/// shared by production and real-run fixtures; it imports no execution receipt.
pub fn select_commands(
    project: &CurrentProject,
    budget: &RuntimeBudget<'_>,
) -> Result<ExecutionSelection, Vec<Blocker>> {
    let platform = native_proof::NativePlatform::current().map_err(|error| {
        vec![Blocker::new(
            "REPOSITORY_COMMAND_PLATFORM",
            error.to_string(),
        )]
    })?;
    select_commands_for_platform(project, budget, platform)
}

fn select_commands_for_platform(
    project: &CurrentProject,
    budget: &RuntimeBudget<'_>,
    platform: native_proof::NativePlatform,
) -> Result<ExecutionSelection, Vec<Blocker>> {
    select_commands_for_platform_with_links(project, budget, platform)
        .map(|(selection, _)| selection)
}

fn select_commands_for_platform_with_links(
    project: &CurrentProject,
    budget: &RuntimeBudget<'_>,
    platform: native_proof::NativePlatform,
) -> Result<(ExecutionSelection, VerifiedSymlinksByCheck), Vec<Blocker>> {
    let contract = (|| -> io::Result<_> {
        budget.remaining()?;
        if project.configuration.validation_buildkite_preflights {
            return Err(invalid(
                "repository local commands cannot supply Buildkite execution evidence",
            ));
        }
        let declaration = project
            .configuration
            .required_profile
            .as_ref()
            .ok_or_else(|| invalid("repository profile is missing"))?;
        let contract = project
            .configuration
            .repository_contract
            .as_ref()
            .ok_or_else(|| invalid("repository command contract is missing"))?;
        let catalog = repository_profile::required_catalog_for_target(
            declaration,
            &project.sources,
            &project.facts,
            &project.configuration.commands,
            contract,
            project.target_scope.as_ref().map(|s| s.target.as_str()),
        )
        .map_err(io::Error::other)?;
        if catalog.obligations() != project.catalog.obligations() {
            return Err(invalid(
                "repository command catalog differs from the reviewed contract",
            ));
        }
        if let Some(scope) = &project.target_scope {
            let expected_scope = repository_profile::resolve_target_closure(
                contract,
                &scope.target,
                Some(&project.facts.changed_paths),
            )
            .map_err(io::Error::other)?;
            if &expected_scope != scope {
                return Err(invalid(
                    "repository deployment target closure differs from the reviewed contract",
                ));
            }
            let current_platform = native_proof::NativePlatform::current()
                .ok()
                .and_then(repository_profile::platform_key);
            for target_name in &scope.resolved_targets {
                let target_def = contract.targets.get(target_name).ok_or_else(|| {
                    invalid(format!("UNKNOWN_DEPLOYMENT_TARGET: {target_name:?}"))
                })?;
                if !target_def.platforms.is_empty()
                    && !current_platform
                        .is_some_and(|key| target_def.platforms.iter().any(|p| p == key))
                {
                    return Err(invalid(format!(
                        "INCOMPATIBLE_TARGET_EXECUTOR: deployment target {target_name:?} requires platform {:?}, current host executor is {:?}",
                        target_def.platforms, current_platform
                    )));
                }
            }
        }
        Ok(contract)
    })()
    .map_err(|error| {
        vec![Blocker::new(
            "REPOSITORY_COMMAND_CONTRACT",
            error.to_string(),
        )]
    })?;

    let mut blockers = Vec::new();
    let mut bindings = BTreeMap::new();
    let mut native_invocations = BTreeMap::new();
    let mut executors = BTreeMap::new();
    let mut verified_symlinks_by_key = BTreeMap::new();
    for obligation in project.catalog.obligations() {
        let selected = (|| -> io::Result<_> {
            let command = project
                .configuration
                .commands
                .iter()
                .find(|command| command.name == obligation.key.job)
                .ok_or_else(|| invalid("required repository command missing"))?;
            let execution = contract
                .executions
                .get(&command.name)
                .ok_or_else(|| invalid("required execution declaration missing"))?;
            let (invocation, verified_symlinks) = command_invocation_for_platform(
                command,
                execution,
                &project.identity_inputs.root,
                budget,
                platform,
            )?;
            let invocation_digest = invocation.digest()?;
            let toolchain_digest = native_proof::toolchain_digest_bounded(
                &invocation,
                budget.remaining()?,
                budget.cancel,
            )?;
            budget.remaining()?;
            Ok((
                invocation,
                invocation_digest,
                toolchain_digest,
                verified_symlinks,
            ))
        })();
        match selected {
            Ok((invocation, invocation_digest, toolchain_digest, verified_symlinks)) => {
                bindings.insert(
                    obligation.key.clone(),
                    ExecutionBinding {
                        role: obligation.role,
                        definition_digest: obligation.definition_digest.clone(),
                        invocation_digest,
                        toolchain_digest,
                        executor: evidence::Provider::Native,
                        dependencies: Vec::new(),
                    },
                );
                executors.insert(obligation.key.clone(), evidence::Provider::Native);
                native_invocations.insert(obligation.key.clone(), invocation);
                verified_symlinks_by_key.insert(obligation.key.clone(), verified_symlinks);
            }
            Err(error) => {
                blockers.push(Blocker::missing(obligation.key.clone(), error.to_string()));
            }
        }
    }
    if blockers.is_empty() {
        Ok((
            ExecutionSelection {
                policy: ExecutionPolicy {
                    buildkite_preflights: false,
                    github_actions_preflights: false,
                    executors,
                },
                bindings,
                native_invocations,
            },
            verified_symlinks_by_key,
        ))
    } else {
        Err(blockers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn options(root: &Path) -> Options {
        Options {
            root: root.into(),
            git: root.join("unavailable-git"),
            repository: "consumer/project".into(),
            base_branch: "main".into(),
            accepted_base_ref: "refs/remotes/origin/main".into(),
            evidence_parent: root.into(),
            timeout: Duration::from_secs(5),
            max_input_bytes: 1024,
            max_files: 100,
            max_output_bytes: 1024,
            target: None,
        }
    }

    #[test]
    fn target_constructor_requires_the_independently_resolved_repository() {
        let root = tempfile::tempdir().unwrap();
        for remote in [
            "https://github.com/other/project.git",
            "https://github.com/consumer/project/extra.git",
            "https://github.com/consumer/../project.git",
            "http://github.com/consumer/project.git",
            "https://token@github.com/consumer/project.git",
        ] {
            assert!(
                RepositoryHost::new(
                    options(root.path()),
                    remote.into(),
                    |_| Ok(ProjectPrerequisites::Passed),
                    |_| Ok(()),
                )
                .is_err()
            );
        }
        assert!(
            RepositoryHost::new(
                options(root.path()),
                "https://github.com/consumer/project.git".into(),
                |_| Ok(ProjectPrerequisites::Passed),
                |_| Ok(()),
            )
            .is_ok()
        );
    }

    #[test]
    fn target_denial_stops_before_git_or_authentication_access() {
        let root = tempfile::tempdir().unwrap();
        let observed = Cell::new(false);
        let mut host = RepositoryHost::new(
            options(root.path()),
            "https://github.com/consumer/project.git".into(),
            |_| Ok(ProjectPrerequisites::Passed),
            |action| {
                if let NativeAction::TargetRead {
                    remote_url,
                    full_ref,
                    ..
                } = action
                {
                    assert_eq!(remote_url, "https://github.com/consumer/project.git");
                    assert_eq!(full_ref, "refs/heads/main");
                    observed.set(true);
                } else {
                    panic!("unexpected authorization request");
                }
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
            },
        )
        .unwrap();
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        assert!(
            host.accepted_target("other/project", "main", &budget)
                .is_err()
        );
        assert!(!observed.get());
        let error = host
            .accepted_target("consumer/project", "main", &budget)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(observed.get());
    }

    #[test]
    fn command_selection_preserves_arguments_and_reserves_owned_home() {
        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        let program = root.join("proof-tool");
        let runtime = root.join("runtime");
        fs::write(&program, b"fixture executable bytes").unwrap();
        fs::write(&runtime, b"fixture runtime bytes").unwrap();
        let command = ProofDef {
            name: "inspect-source".into(),
            command: "proof-tool".into(),
            args: vec!["with spaces".into(), "$HOME".into(), "--exact=value".into()],
            description: String::new(),
            required: true,
        };
        let mut execution = repository_profile::RepositoryExecution {
            program: program.to_string_lossy().into(),
            toolchain_files: BTreeMap::from([("runtime".into(), runtime.to_string_lossy().into())]),
            platforms: BTreeMap::new(),
            environment: BTreeMap::from([("LANG".into(), "C".into())]),
            directory: ".".into(),
            timeout_seconds: 5,
        };
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        let invocation = command_invocation(&command, &execution, &source, &budget).unwrap();
        assert_eq!(
            invocation.arguments,
            command
                .args
                .iter()
                .cloned()
                .map(native_proof::Value::Literal)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            invocation.environment["LANG"],
            native_proof::Value::Literal("C".into())
        );
        assert_eq!(
            invocation.environment["PATH"],
            native_proof::Value::Literal(String::new())
        );
        assert_eq!(
            invocation.environment["HOME"],
            native_proof::Value::ScratchPath("home".into())
        );
        assert_eq!(
            invocation.capabilities,
            native_proof::ReviewedCapabilities::RepositoryDeclaredLocalCheck
        );
        execution
            .environment
            .insert("HOME".into(), "/home/user".into());
        assert!(command_invocation(&command, &execution, &source, &budget).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn mixed_path_excludes_siblings_and_rechecks_names_without_skipping_shadows() {
        use native_proof::NativePlatform::MacosAarch64;
        use std::os::unix::fs::{PermissionsExt, symlink};
        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let bin = root.join("bin");
        let shadow = root.join("shadow");
        let source = root.join("source");
        for dir in [&bin, &shadow, &source] {
            fs::create_dir(dir).unwrap();
        }
        let cargo = bin.join("cargo");
        let rustc = bin.join("rustc");
        let sibling = bin.join("clippy-driver");
        for tool in [&cargo, &rustc, &sibling] {
            fs::write(tool, b"fixture executable").unwrap();
            fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let alias = bin.join("compiler");
        symlink(&rustc, &alias).unwrap();
        let foreign = root.join("intel/bin");
        let selected = repository_profile::PlatformExecution {
            program: cargo.to_string_lossy().into_owned(),
            toolchain_files: BTreeMap::from([(
                "rustc".into(),
                rustc.to_string_lossy().into_owned(),
            )]),
            environment: BTreeMap::new(),
        };
        let other = repository_profile::PlatformExecution {
            program: foreign.join("cargo").to_string_lossy().into_owned(),
            ..selected.clone()
        };
        let mut execution = repository_profile::RepositoryExecution {
            program: String::new(),
            toolchain_files: BTreeMap::new(),
            platforms: BTreeMap::from([
                ("macos-aarch64".into(), selected),
                ("macos-x86_64".into(), other),
            ]),
            environment: BTreeMap::from([(
                "PATH".into(),
                format!("{}:{}", bin.display(), foreign.display()),
            )]),
            directory: ".".into(),
            timeout_seconds: 5,
        };
        let command = ProofDef {
            name: "inspect-source".into(),
            command: "cargo".into(),
            args: vec![],
            description: String::new(),
            required: true,
        };
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        let select = |exec: &repository_profile::RepositoryExecution| {
            command_invocation_for_platform(&command, exec, &source, &budget, MacosAarch64)
        };
        let (invocation, _) = select(&execution).unwrap();
        assert_eq!(
            invocation.environment["PATH"],
            native_proof::Value::MeasuredPath {
                directories: bin.to_string_lossy().into_owned(),
                links: BTreeMap::from([
                    ("cargo".into(), cargo),
                    ("rustc".into(), rustc.clone()),
                    ("compiler".into(), rustc.clone())
                ]),
            }
        );
        verify_invocation_path(&invocation, &source, &budget).unwrap();
        // Changing an excluded sibling must not affect the measured toolchain.
        // Replacing a declared helper in place must invalidate its proof even
        // though the name-to-target mapping has not changed.
        let digest = || {
            native_proof::toolchain_digest_bounded(&invocation, Duration::from_secs(5), &cancel)
                .unwrap()
        };
        let original = digest();
        fs::write(&sibling, b"updated sibling").unwrap();
        assert_eq!(digest(), original);
        fs::write(&rustc, b"updated compiler").unwrap();
        assert_ne!(digest(), original);
        verify_invocation_path(&invocation, &source, &budget).unwrap();
        fs::remove_file(&alias).unwrap();
        symlink(&sibling, &alias).unwrap();
        assert!(verify_invocation_path(&invocation, &source, &budget).is_err());
        symlink(&sibling, shadow.join("rustc")).unwrap();
        for (first, second) in [(&bin, &shadow), (&shadow, &bin)] {
            execution.environment.insert(
                "PATH".into(),
                format!("{}:{}", first.display(), second.display()),
            );
            assert!(
                select(&execution)
                    .unwrap_err()
                    .to_string()
                    .contains("ambiguous_shadowed_executable")
            );
        }
        execution.environment.insert(
            "PATH".into(),
            root.join("missing").to_string_lossy().into_owned(),
        );
        assert!(select(&execution).is_err());
        execution.environment.clear();
        fs::remove_file(rustc).unwrap();
        assert!(select(&execution).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn declared_path_rejects_unmeasured_executables_and_retargetable_aliases() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let bin = root.join("bin");
        fs::create_dir(&bin).unwrap();
        let first = bin.join("first");
        let second = bin.join("second");
        for tool in [&first, &second] {
            fs::write(tool, b"fixture executable bytes").unwrap();
            fs::set_permissions(tool, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = bin.to_string_lossy().into_owned();
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        let source = root.join("source");
        let mut installed = BTreeSet::from([first.clone()]);
        let err = declared_path(Some(&path), &installed, &source, &budget)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=unmeasured_executable"), "{err}");
        assert!(err.contains(&second.display().to_string()), "{err}");
        installed.insert(second);
        assert!(declared_path(Some(&path), &installed, &source, &budget).is_ok());
        // A symlink alias to an already-measured executable outside the checkout is allowed
        // and recorded in verified_symlinks so retargeting before launch is detected.
        symlink(&first, bin.join("alias")).unwrap();
        let resolved = declared_path(Some(&path), &installed, &source, &budget).unwrap();
        assert_eq!(
            resolved.verified_symlinks.get(&bin.join("alias")),
            Some(&first)
        );
        // A symlink alias to an unmeasured executable is still rejected.
        let unmeasured = root.join("unmeasured");
        fs::write(&unmeasured, b"unmeasured bytes").unwrap();
        fs::set_permissions(&unmeasured, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&unmeasured, bin.join("bad-alias")).unwrap();
        let err = declared_path(Some(&path), &installed, &source, &budget)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=unmeasured_executable"), "{err}");
        assert!(err.contains("bad-alias"), "{err}");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn host_seals_reject_tampered_invocations_tools_and_stale_contracts() {
        use crate::core::external_action::authorize_repository_proof;
        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        let program = root.join("proof-tool");
        let runtime = root.join("runtime");
        fs::write(&program, b"measured executable fixture").unwrap();
        fs::write(&runtime, b"measured runtime fixture").unwrap();
        let commands = vec![ProofDef {
            name: "inspect".into(),
            command: "proof-tool".into(),
            args: vec!["input".into()],
            description: String::new(),
            required: true,
        }];
        let mut contract = repository_profile::RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: Vec::new(),
            executions: BTreeMap::from([(
                "inspect".into(),
                repository_profile::RepositoryExecution {
                    program: program.to_string_lossy().into(),
                    toolchain_files: BTreeMap::from([(
                        "runtime".into(),
                        runtime.to_string_lossy().into(),
                    )]),
                    platforms: BTreeMap::new(),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 5,
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&commands, &contract).unwrap();
        let sources = SourceInventory {
            files: BTreeMap::from([("tool.conf".into(), hash(b"reviewed source"))]),
        };
        let declaration = ProfileDeclaration {
            id: repository_profile::REQUIRED_PROFILE.into(),
            reviewed_sources_digest: sources.digest().unwrap(),
        };
        let facts = ApplicabilityFacts {
            event: "pull_request".into(),
            target_branch: "main".into(),
            changed_paths: BTreeSet::new(),
        };
        let catalog = repository_profile::required_catalog(
            &declaration,
            &sources,
            &facts,
            &commands,
            &contract,
        )
        .unwrap();
        let mut project = CurrentProject {
            configuration: ProofConfiguration {
                observed_path: None,
                selected_work: None,
                validation_buildkite_preflights: false,
                validation_github_actions_preflights: false,
                required_profile: Some(declaration),
                commands,
                repository_contract: Some(contract),
                ci_attested: None,
                rust_workers: None,
                carrier: None,
                contract_transition_owner_keys: Vec::new(),
                contract_transitions: Vec::new(),
            },
            sources,
            executor: None,
            facts,
            release: None,
            catalog,
            target_scope: None,
            dual_root_verification: None,
            identity_inputs: IdentityInputs {
                root: source.clone(),
                git_program: root.join("unused-git"),
                repository: "consumer/project".into(),
                base_branch: "main".into(),
                accepted_base_ref: "refs/remotes/origin/main".into(),
                declared_untracked: BTreeSet::new(),
                configuration: BTreeSet::new(),
                workflows: BTreeSet::new(),
                candidate_inputs: BTreeSet::new(),
            },
        };
        let mut host = RepositoryHost::new(
            options(&source),
            "https://github.com/consumer/project.git".into(),
            |_| Ok(ProjectPrerequisites::Passed),
            |_| Ok(()),
        )
        .unwrap();
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        let selection = host.select(&project, &budget).unwrap();
        let (key, invocation) = selection.native_invocations.first_key_value().unwrap();
        let seal = &host.authorized_commands[key];
        let store = source.join(".decapod/data");
        authorize_repository_proof(&store, invocation, seal).unwrap();
        seal.verify_context(&project).unwrap();
        let mut tampered = invocation.clone();
        tampered
            .arguments
            .push(native_proof::Value::Literal("extra".into()));
        assert!(authorize_repository_proof(&store, &tampered, seal).is_err());
        fs::write(&runtime, b"replacement runtime fixture").unwrap();
        assert!(authorize_repository_proof(&store, invocation, seal).is_err());
        fs::write(&runtime, b"measured runtime fixture").unwrap();
        project.configuration.commands[0]
            .args
            .push("new argument".into());
        assert!(seal.verify_context(&project).is_err());
        cancel.cancel();
        assert_eq!(
            seal.verify(invocation).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let seal = host.authorized_commands.get_mut(key).unwrap();
        seal.cancel = Cancellation::default();
        seal.deadline = Instant::now() - Duration::from_secs(1);
        assert_eq!(
            seal.verify(invocation).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        let contract = project.configuration.repository_contract.as_mut().unwrap();
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&project.configuration.commands, contract)
                .unwrap();
        // Even an independently re-reviewed changed declaration needs a fresh
        // selection; an old in-process seal cannot authorize the new contract.
        assert!(seal.verify_context(&project).is_err());
        project.configuration.commands[0].args.pop();
        let contract = project.configuration.repository_contract.as_mut().unwrap();
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&project.configuration.commands, contract)
                .unwrap();
        project
            .sources
            .files
            .insert("tool.conf".into(), hash(b"changed source"));
        project
            .configuration
            .required_profile
            .as_mut()
            .unwrap()
            .reviewed_sources_digest = project.sources.digest().unwrap();
        assert!(seal.verify_context(&project).is_err());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn select_commands_for_platform_picks_only_host_entry_and_fails_closed_when_missing() {
        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();

        let linux_dir = root.join("nix-linux");
        let macos_dir = root.join("nix-macos");
        fs::create_dir(&linux_dir).unwrap();
        fs::create_dir(&macos_dir).unwrap();
        let linux_prog = linux_dir.join("proof-tool");
        let linux_rt = linux_dir.join("linux-rt");
        let macos_prog = macos_dir.join("proof-tool");
        let macos_rt = macos_dir.join("macos-rt");
        fs::write(&linux_prog, b"linux tool bytes").unwrap();
        fs::write(&linux_rt, b"linux runtime bytes").unwrap();
        fs::write(&macos_prog, b"macos tool bytes").unwrap();
        fs::write(&macos_rt, b"macos runtime bytes").unwrap();

        let commands = vec![ProofDef {
            name: "inspect".into(),
            command: "proof-tool".into(),
            args: vec!["--check".into()],
            description: String::new(),
            required: true,
        }];
        let mut contract = repository_profile::RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: Vec::new(),
            executions: BTreeMap::from([(
                "inspect".into(),
                repository_profile::RepositoryExecution {
                    program: String::new(),
                    toolchain_files: BTreeMap::new(),
                    platforms: BTreeMap::from([
                        (
                            "linux-x86_64".into(),
                            repository_profile::PlatformExecution {
                                program: linux_prog.to_string_lossy().into(),
                                toolchain_files: BTreeMap::from([(
                                    "runtime".into(),
                                    linux_rt.to_string_lossy().into(),
                                )]),
                                environment: BTreeMap::new(),
                            },
                        ),
                        (
                            "macos-aarch64".into(),
                            repository_profile::PlatformExecution {
                                program: macos_prog.to_string_lossy().into(),
                                toolchain_files: BTreeMap::from([(
                                    "runtime".into(),
                                    macos_rt.to_string_lossy().into(),
                                )]),
                                environment: BTreeMap::new(),
                            },
                        ),
                        // Non-existent path on a third platform must not break selection for linux-x86_64 or macos-aarch64.
                        (
                            "macos-x86_64".into(),
                            repository_profile::PlatformExecution {
                                program: "/nonexistent-nix/bin/proof-tool".into(),
                                toolchain_files: BTreeMap::from([(
                                    "runtime".into(),
                                    "/nonexistent-nix/lib/runtime".into(),
                                )]),
                                environment: BTreeMap::new(),
                            },
                        ),
                    ]),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 5,
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&commands, &contract).unwrap();
        let sources = SourceInventory {
            files: BTreeMap::from([("tool.conf".into(), hash(b"reviewed source"))]),
        };
        let declaration = ProfileDeclaration {
            id: repository_profile::REQUIRED_PROFILE.into(),
            reviewed_sources_digest: sources.digest().unwrap(),
        };
        let facts = ApplicabilityFacts {
            event: "pull_request".into(),
            target_branch: "main".into(),
            changed_paths: BTreeSet::new(),
        };
        let catalog = repository_profile::required_catalog(
            &declaration,
            &sources,
            &facts,
            &commands,
            &contract,
        )
        .unwrap();
        let project = CurrentProject {
            configuration: ProofConfiguration {
                observed_path: None,
                selected_work: None,
                validation_buildkite_preflights: false,
                validation_github_actions_preflights: false,
                required_profile: Some(declaration),
                commands,
                repository_contract: Some(contract),
                ci_attested: None,
                rust_workers: None,
                carrier: None,
                contract_transition_owner_keys: Vec::new(),
                contract_transitions: Vec::new(),
            },
            sources,
            executor: None,
            facts,
            release: None,
            catalog,
            identity_inputs: IdentityInputs {
                root: source,
                git_program: root.join("unused-git"),
                repository: "consumer/project".into(),
                base_branch: "main".into(),
                accepted_base_ref: "refs/remotes/origin/main".into(),
                declared_untracked: BTreeSet::new(),
                configuration: BTreeSet::new(),
                workflows: BTreeSet::new(),
                candidate_inputs: BTreeSet::new(),
            },
            target_scope: None,
            dual_root_verification: None,
        };
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };

        let linux_sel = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::LinuxX86_64,
        )
        .unwrap();
        let (_, linux_inv) = linux_sel.native_invocations.first_key_value().unwrap();
        assert_eq!(
            linux_inv.platform,
            native_proof::NativePlatform::LinuxX86_64
        );
        assert_eq!(linux_inv.program, linux_prog);
        assert_eq!(linux_inv.toolchain_files["runtime"], linux_rt);

        let macos_sel = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::MacosAarch64,
        )
        .unwrap();
        let (_, macos_inv) = macos_sel.native_invocations.first_key_value().unwrap();
        assert_eq!(
            macos_inv.platform,
            native_proof::NativePlatform::MacosAarch64
        );
        assert_eq!(macos_inv.program, macos_prog);
        assert_eq!(macos_inv.toolchain_files["runtime"], macos_rt);

        // Selected platform binaries/closures produce distinct measured toolchain digests.
        let (k, linux_binding) = linux_sel.bindings.first_key_value().unwrap();
        let macos_binding = &macos_sel.bindings[k];
        assert_ne!(
            linux_binding.toolchain_digest,
            macos_binding.toolchain_digest
        );
        assert_eq!(
            linux_binding.definition_digest,
            macos_binding.definition_digest
        );

        // Missing platform entry fails closed without falling back to another platform.
        let Err(missing_err) = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::LinuxAarch64,
        ) else {
            panic!("expected missing platform failure");
        };
        assert!(
            missing_err
                .iter()
                .any(|b| b.detail.contains("MISSING_PLATFORM_EXECUTION")),
            "{missing_err:?}"
        );

        // Unsupported host platform fails closed.
        let Err(unsupported_err) = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::WindowsX86_64,
        ) else {
            panic!("expected unsupported platform failure");
        };
        assert!(
            unsupported_err
                .iter()
                .any(|b| b.detail.contains("UNSUPPORTED_PLATFORM")),
            "{unsupported_err:?}"
        );

        // Seal measures the selected host platform's executable + toolchain_files
        // and rejects tampering on the selected host while ignoring non-host entries.
        let current = native_proof::NativePlatform::current().unwrap();
        if matches!(
            current,
            native_proof::NativePlatform::LinuxX86_64 | native_proof::NativePlatform::MacosAarch64
        ) {
            let mut host = RepositoryHost::new(
                options(&project.identity_inputs.root),
                "https://github.com/consumer/project.git".into(),
                |_| Ok(ProjectPrerequisites::Passed),
                |_| Ok(()),
            )
            .unwrap();
            let selection = host.select(&project, &budget).unwrap();
            let (key, invocation) = selection.native_invocations.first_key_value().unwrap();
            let seal = &host.authorized_commands[key];
            seal.verify(invocation).unwrap();

            let (host_rt, other_rt) = if current == native_proof::NativePlatform::LinuxX86_64 {
                (&linux_rt, &macos_rt)
            } else {
                (&macos_rt, &linux_rt)
            };
            fs::write(other_rt, b"non-host runtime changed").unwrap();
            seal.verify(invocation).unwrap();
            fs::write(host_rt, b"tampered host runtime").unwrap();
            assert!(seal.verify(invocation).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn homebrew_symlinks_linux_bin_aliases_and_platform_scoped_environment_work_safely() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();

        // Simulate macOS Homebrew layout:
        //   opt/rust/bin -> ../Cellar/rust/1.100.1/bin
        //   opt/rust/bin/cargo -> Cellar/rust/1.100.1/bin/cargo
        let cellar_v1 = root.join("homebrew/Cellar/rust/1.100.1/bin");
        let cellar_v2 = root.join("homebrew/Cellar/rust/1.101.0/bin");
        fs::create_dir_all(&cellar_v1).unwrap();
        fs::create_dir_all(&cellar_v2).unwrap();
        let cargo_v1 = cellar_v1.join("cargo");
        let rustc_v1 = cellar_v1.join("rustc");
        let cargo_v2 = cellar_v2.join("cargo");
        let rustc_v2 = cellar_v2.join("rustc");
        for (path, bytes) in [
            (&cargo_v1, b"cargo 1.100.1 bytes".as_slice()),
            (&rustc_v1, b"rustc 1.100.1 bytes".as_slice()),
            (&cargo_v2, b"cargo 1.101.0 bytes".as_slice()),
            (&rustc_v2, b"rustc 1.101.0 bytes".as_slice()),
        ] {
            fs::write(path, bytes).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let opt_rust = root.join("homebrew/opt/rust");
        fs::create_dir_all(&opt_rust).unwrap();
        let opt_rust_bin = opt_rust.join("bin");
        symlink(&cellar_v1, &opt_rust_bin).unwrap();
        let opt_cargo = opt_rust_bin.join("cargo");
        let opt_rustc = opt_rust_bin.join("rustc");

        // Simulate Linux /bin -> /usr/bin alias layout.
        let usr_bin = root.join("linux/usr/bin");
        fs::create_dir_all(&usr_bin).unwrap();
        let linux_cargo = usr_bin.join("cargo");
        let linux_rustc = usr_bin.join("rustc");
        for (path, bytes) in [
            (&linux_cargo, b"linux cargo bytes".as_slice()),
            (&linux_rustc, b"linux rustc bytes".as_slice()),
        ] {
            fs::write(path, bytes).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let linux_bin_alias = root.join("linux/bin");
        symlink(&usr_bin, &linux_bin_alias).unwrap();
        let linux_path_env = format!("{}:{}", usr_bin.display(), linux_bin_alias.display());

        let commands = vec![ProofDef {
            name: "test".into(),
            command: "cargo".into(),
            args: vec!["test".into()],
            description: String::new(),
            required: true,
        }];
        let mut contract = repository_profile::RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: Vec::new(),
            executions: BTreeMap::from([(
                "test".into(),
                repository_profile::RepositoryExecution {
                    program: String::new(),
                    toolchain_files: BTreeMap::new(),
                    platforms: BTreeMap::from([
                        (
                            "macos-aarch64".into(),
                            repository_profile::PlatformExecution {
                                program: opt_cargo.to_string_lossy().into(),
                                toolchain_files: BTreeMap::from([(
                                    "rustc".into(),
                                    opt_rustc.to_string_lossy().into(),
                                )]),
                                environment: BTreeMap::from([(
                                    "PATH".into(),
                                    opt_rust_bin.to_string_lossy().into(),
                                )]),
                            },
                        ),
                        (
                            "linux-x86_64".into(),
                            repository_profile::PlatformExecution {
                                program: linux_bin_alias.join("cargo").to_string_lossy().into(),
                                toolchain_files: BTreeMap::from([(
                                    "rustc".into(),
                                    linux_bin_alias.join("rustc").to_string_lossy().into(),
                                )]),
                                environment: BTreeMap::from([("PATH".into(), linux_path_env)]),
                            },
                        ),
                        // Non-existent x86_64 Homebrew path must not break macos-aarch64 or linux-x86_64.
                        (
                            "macos-x86_64".into(),
                            repository_profile::PlatformExecution {
                                program: "/usr/local/opt/rust/bin/cargo".into(),
                                toolchain_files: BTreeMap::from([(
                                    "rustc".into(),
                                    "/usr/local/opt/rust/bin/rustc".into(),
                                )]),
                                environment: BTreeMap::from([(
                                    "PATH".into(),
                                    "/usr/local/opt/rust/bin".into(),
                                )]),
                            },
                        ),
                    ]),
                    environment: BTreeMap::from([("LANG".into(), "C".into())]),
                    directory: ".".into(),
                    timeout_seconds: 5,
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest =
            repository_profile::command_contract_digest(&commands, &contract).unwrap();
        let sources = SourceInventory {
            files: BTreeMap::from([("Cargo.toml".into(), hash(b"[package]"))]),
        };
        let declaration = ProfileDeclaration {
            id: repository_profile::REQUIRED_PROFILE.into(),
            reviewed_sources_digest: sources.digest().unwrap(),
        };
        let facts = ApplicabilityFacts {
            event: "pull_request".into(),
            target_branch: "main".into(),
            changed_paths: BTreeSet::new(),
        };
        let catalog = repository_profile::required_catalog(
            &declaration,
            &sources,
            &facts,
            &commands,
            &contract,
        )
        .unwrap();
        let project = CurrentProject {
            configuration: ProofConfiguration {
                observed_path: None,
                selected_work: None,
                validation_buildkite_preflights: false,
                validation_github_actions_preflights: false,
                required_profile: Some(declaration),
                commands,
                repository_contract: Some(contract),
                ci_attested: None,
                rust_workers: None,
                carrier: None,
                contract_transition_owner_keys: Vec::new(),
                contract_transitions: Vec::new(),
            },
            sources,
            executor: None,
            facts,
            release: None,
            catalog,
            target_scope: None,
            dual_root_verification: None,
            identity_inputs: IdentityInputs {
                root: source.clone(),
                git_program: root.join("unused-git"),
                repository: "consumer/project".into(),
                base_branch: "main".into(),
                accepted_base_ref: "refs/remotes/origin/main".into(),
                declared_untracked: BTreeSet::new(),
                configuration: BTreeSet::new(),
                workflows: BTreeSet::new(),
                candidate_inputs: BTreeSet::new(),
            },
        };
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };

        // 1. macOS Homebrew symlink resolves to canonical Cellar target & canonical PATH.
        let (mac_sel_v1, mac_links_v1) = select_commands_for_platform_with_links(
            &project,
            &budget,
            native_proof::NativePlatform::MacosAarch64,
        )
        .unwrap();
        let (key, mac_inv_v1) = mac_sel_v1.native_invocations.first_key_value().unwrap();
        assert_eq!(mac_inv_v1.program, cargo_v1);
        assert_eq!(mac_inv_v1.toolchain_files["rustc"], rustc_v1);
        assert_eq!(
            mac_inv_v1.environment["PATH"],
            native_proof::Value::Literal(cellar_v1.to_string_lossy().into())
        );
        assert_eq!(
            mac_inv_v1.environment["LANG"],
            native_proof::Value::Literal("C".into())
        );
        assert_eq!(mac_links_v1[key].get(&opt_cargo), Some(&cargo_v1));
        assert_eq!(mac_links_v1[key].get(&opt_rust_bin), Some(&cellar_v1));

        // 2. Linux /usr/bin:/bin alias deduplicates cleanly to canonical /usr/bin.
        let linux_sel = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::LinuxX86_64,
        )
        .unwrap();
        let (_, linux_inv) = linux_sel.native_invocations.first_key_value().unwrap();
        assert_eq!(linux_inv.program, linux_cargo);
        assert_eq!(
            linux_inv.environment["PATH"],
            native_proof::Value::Literal(usr_bin.to_string_lossy().into())
        );

        // 3. Version upgrade behind the stable Homebrew symlink (1.100.1 -> 1.101.0)
        //    MUST change both invocation_digest and toolchain_digest, AND invalidate
        //    any in-process seal minted before retargeting.
        let seal_v1 = AuthorizedRepositoryProof {
            invocation_digest: mac_sel_v1.bindings[key].invocation_digest.clone(),
            toolchain_digest: mac_sel_v1.bindings[key].toolchain_digest.clone(),
            command_contract_digest: project
                .configuration
                .repository_contract
                .as_ref()
                .unwrap()
                .reviewed_commands_digest
                .clone(),
            source_inventory_digest: project.sources.digest().unwrap(),
            source_root: source.clone(),
            repository: "consumer/project".into(),
            target: None,
            verified_symlinks: mac_links_v1[key].clone(),
            deadline: budget.deadline,
            cancel: cancel.clone(),
        };
        seal_v1.verify(mac_inv_v1).unwrap();

        fs::remove_file(&opt_rust_bin).unwrap();
        symlink(&cellar_v2, &opt_rust_bin).unwrap();

        // Seal minted before retargeting fails closed on verify().
        let retarget_err = seal_v1.verify(mac_inv_v1).unwrap_err().to_string();
        assert!(
            retarget_err.contains("REPOSITORY_PROOF_SEAL_MISMATCH")
                && retarget_err.contains("retargeted"),
            "{retarget_err}"
        );

        // Fresh selection after upgrade detects both new canonical executable & new digest.
        let mac_sel_v2 = select_commands_for_platform(
            &project,
            &budget,
            native_proof::NativePlatform::MacosAarch64,
        )
        .unwrap();
        assert_ne!(
            mac_sel_v1.bindings[key].invocation_digest,
            mac_sel_v2.bindings[key].invocation_digest
        );
        assert_ne!(
            mac_sel_v1.bindings[key].toolchain_digest,
            mac_sel_v2.bindings[key].toolchain_digest
        );
        assert_eq!(mac_sel_v2.native_invocations[key].program, cargo_v2);
    }

    #[cfg(unix)]
    #[test]
    fn installed_file_and_declared_path_emit_exact_path_and_reason_diagnostics() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let source = root.join("source");
        fs::create_dir(&source).unwrap();

        // 1. Missing installed file -> reason=missing + exact path.
        let missing = root.join("does-not-exist");
        let err = installed_file(missing.to_str().unwrap(), &source)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=missing"), "{err}");
        assert!(err.contains(&missing.display().to_string()), "{err}");

        // 2. Broken symlink -> reason=symlink_target_missing + exact path.
        let broken = root.join("broken-link");
        symlink(root.join("nonexistent-target"), &broken).unwrap();
        let err = installed_file(broken.to_str().unwrap(), &source)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=symlink_target_missing"), "{err}");
        assert!(err.contains(&broken.display().to_string()), "{err}");

        // 3. Symlink outside checkout pointing INSIDE checkout -> reason=inside_checkout.
        let in_repo_tool = source.join("evil-cargo");
        fs::write(&in_repo_tool, b"evil bytes").unwrap();
        fs::set_permissions(&in_repo_tool, fs::Permissions::from_mode(0o755)).unwrap();
        let escape_link = root.join("opt-cargo");
        symlink(&in_repo_tool, &escape_link).unwrap();
        let err = installed_file(escape_link.to_str().unwrap(), &source)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=inside_checkout"), "{err}");
        assert!(err.contains(&escape_link.display().to_string()), "{err}");

        // 4. Directory passed to installed_file -> reason=not_regular_file.
        let some_dir = root.join("tool-dir");
        fs::create_dir(&some_dir).unwrap();
        let err = installed_file(some_dir.to_str().unwrap(), &source)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=not_regular_file"), "{err}");
        assert!(err.contains(&some_dir.display().to_string()), "{err}");

        // 5. Shadowing / ambiguous executable across two PATH directories -> reason=ambiguous_shadowed_executable.
        let dir_a = root.join("dir_a");
        let dir_b = root.join("dir_b");
        fs::create_dir(&dir_a).unwrap();
        fs::create_dir(&dir_b).unwrap();
        let tool_a = dir_a.join("tool");
        let tool_b = dir_b.join("tool");
        fs::write(&tool_a, b"tool a").unwrap();
        fs::write(&tool_b, b"tool b").unwrap();
        fs::set_permissions(&tool_a, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&tool_b, fs::Permissions::from_mode(0o755)).unwrap();
        let installed = BTreeSet::from([tool_a.clone(), tool_b.clone()]);
        let shadow_path = format!("{}:{}", dir_a.display(), dir_b.display());
        let cancel = Cancellation::default();
        let budget = RuntimeBudget {
            deadline: Instant::now() + Duration::from_secs(5),
            cancel: &cancel,
            max_output_bytes: 1024,
            bytes_left: 1024,
        };
        let err = declared_path(Some(&shadow_path), &installed, &source, &budget)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("reason=ambiguous_shadowed_executable"),
            "{err}"
        );
        assert!(err.contains(&tool_b.display().to_string()), "{err}");

        // 6. Empty PATH segment -> reason=empty_path_entry.
        let empty_seg = format!("{}:", dir_a.display());
        let err = declared_path(Some(&empty_seg), &installed, &source, &budget)
            .unwrap_err()
            .to_string();
        assert!(err.contains("reason=empty_path_entry"), "{err}");
    }
}
