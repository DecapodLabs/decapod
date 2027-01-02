//! Source-preserving, bounded preparation of an owned execution snapshot.
//!
//! Git history is imported from a freshly generated local bundle. No source Git
//! config, hooks, remotes or object-store links are copied. No fetch/clone or
//! networking is used. The caller must independently review input sensitivity;
//! filename/signature checks below are fail-closed defenses, not a universal
//! secret detector. Git history is already authorized repository data and may
//! contain data not visible in current files; it is never transmitted externally.
use super::*;
use crate::core::init_reconciliation::{TOOLCHAIN_ALIAS, TOOLCHAIN_TARGET, reviewed_source_alias};
use std::io::Write;

const FIXTURE_ALIAS: &str = "tests/fixtures/state_commit_repo/symlink_test";
const FIXTURE_TARGET: &str = "tests/fixtures/state_commit_repo/target.txt";

// These are exact, source-reviewed repository aliases, not a general permit
// for symlinks. In particular the immutable golden-vector fixture must retain
// its Git mode and link bytes; copying its referent as a regular file changes
// that proof. Targets must independently exist as regular repository material.
fn reviewed_alias(relative: &str) -> Option<(&'static str, &'static str)> {
    match relative {
        TOOLCHAIN_ALIAS => Some((TOOLCHAIN_TARGET, TOOLCHAIN_TARGET)),
        FIXTURE_ALIAS => Some(("target.txt", FIXTURE_TARGET)),
        _ => None,
    }
}

fn source_alias(root: &Path, relative: &str) -> io::Result<Vec<u8>> {
    if relative == TOOLCHAIN_ALIAS {
        return reviewed_source_alias(root, relative)
            .map_err(|error| invalid(error.to_string()))?
            .ok_or_else(|| invalid("snapshot requires the reviewed Rust toolchain alias"));
    }
    let (link, target) = reviewed_alias(relative)
        .ok_or_else(|| invalid("snapshot only supports exact reviewed source aliases"))?;
    let mut parent = root.to_path_buf();
    for component in Path::new(relative).parent().unwrap().components() {
        parent.push(component);
        let metadata = fs::symlink_metadata(&parent)?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(invalid("snapshot reviewed alias has an unsafe parent"));
        }
    }
    let metadata = fs::symlink_metadata(root.join(relative))?;
    let target_metadata = fs::symlink_metadata(root.join(target))?;
    if !metadata.file_type().is_symlink()
        || fs::read_link(root.join(relative))? != Path::new(link)
        || !target_metadata.is_file()
        || target_metadata.file_type().is_symlink()
    {
        return Err(invalid("snapshot reviewed alias or regular target differs"));
    }
    Ok(link.as_bytes().to_vec())
}
fn alias_blob(root: &Path, relative: &str, oid: &str, budget: &mut Budget<'_>) -> io::Result<()> {
    let (link, _) =
        reviewed_alias(relative).ok_or_else(|| invalid("snapshot unreviewed alias blob"))?;
    if budget.git(root, &["cat-file", "blob", oid])? != link.as_bytes() {
        return Err(invalid("snapshot committed/index alias target differs"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct SnapshotReview {
    pub source_branch: String,
    pub head_revision: String,
    pub accepted_base_revision: String,
    pub content_digest: String,
    /// Additional exact paths the caller identified as sensitive. They cannot
    /// be overridden by a matching digest or a declaration as an input.
    pub denied_paths: BTreeSet<String>,
}
impl SnapshotReview {
    /// Freezes identity only. It does not itself authorize or classify inputs.
    pub fn frozen(identity: &MaterialIdentity, denied_paths: BTreeSet<String>) -> Self {
        Self {
            source_branch: identity.work_branch.clone(),
            head_revision: identity.head_revision.clone(),
            accepted_base_revision: identity.accepted_base_revision.clone(),
            content_digest: identity.tree_digest.clone(),
            denied_paths,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotLimits {
    pub timeout: Duration,
    /// Bundle + repository metadata + copied working material. Individual Git
    /// output files are additionally constrained by a child-local RLIMIT_FSIZE.
    pub max_snapshot_bytes: u64,
    pub max_files: usize,
    /// Total source/destination hashing and copying work, including repeated
    /// captures. Exceeding a budget fails rather than omitting any input.
    pub max_io_bytes: u64,
    pub git_output_limit: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct IndexEntry {
    mode: String,
    oid: String,
    path: String,
}

fn relative_input(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".." && p != ".git")
}
fn sensitive_path(path: &str, review: &SnapshotReview) -> bool {
    if review
        .denied_paths
        .iter()
        .any(|p| path == p || path.starts_with(&format!("{p}/")))
    {
        return true;
    }
    path.split('/').any(|part| {
        let name = part.to_ascii_lowercase();
        [
            ".ssh",
            ".aws",
            ".gnupg",
            ".azure",
            ".netrc",
            ".npmrc",
            ".pypirc",
            "credentials",
            "credentials.json",
            "service-account.json",
            "id_rsa",
            "id_ed25519",
            ".env",
        ]
        .contains(&name.as_str())
            || (name.starts_with(".env.")
                && ![".env.example", ".env.sample", ".env.template"].contains(&name.as_str()))
            || [".pem", ".p12", ".pfx", ".key"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    })
}
fn check_input(path: &str, review: &SnapshotReview) -> io::Result<()> {
    if !relative_input(path) {
        return Err(invalid("snapshot input has an unsafe path"));
    }
    if sensitive_path(path, review) {
        return Err(invalid(format!(
            "snapshot refuses sensitive input path: {path}"
        )));
    }
    Ok(())
}
fn secret_signature_window(bytes: &[u8], starts_at_line_start: bool) -> bool {
    // No matched bytes are returned or logged. Deliberately conservative known
    // credential formats supplement the caller's explicit sensitivity review.
    const HEADERS: [&[u8]; 4] = [
        b"-----BEGIN PRIVATE KEY-----",
        b"-----BEGIN RSA PRIVATE KEY-----",
        b"-----BEGIN EC PRIVATE KEY-----",
        b"-----BEGIN OPENSSH PRIVATE KEY-----",
    ];
    if bytes
        .split(|b| *b == b'\n')
        .enumerate()
        .any(|(index, line)| {
            if index == 0 && !starts_at_line_start {
                return false;
            }
            let line = line.trim_ascii();
            HEADERS.iter().any(|header| line.starts_with(header))
        })
    {
        return true;
    }
    for (prefix, minimum) in [
        (b"ghp_".as_slice(), 36),
        (b"github_pat_".as_slice(), 60),
        (b"sk-proj-".as_slice(), 24),
        (b"AKIA".as_slice(), 16),
        (b"ASIA".as_slice(), 16),
    ] {
        for start in 0..bytes.len().saturating_sub(prefix.len() + minimum - 1) {
            if bytes[start..].starts_with(prefix)
                && bytes[start + prefix.len()..start + prefix.len() + minimum]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            {
                return true;
            }
        }
    }
    false
}

struct SecretStreamScanner<'a> {
    path: &'a str,
    carry: Vec<u8>,
    carry_starts_line: bool,
}
impl<'a> SecretStreamScanner<'a> {
    fn new(path: &'a str) -> Self {
        Self {
            path,
            carry: Vec::new(),
            carry_starts_line: true,
        }
    }
    fn scan_chunk(&mut self, chunk: &[u8]) -> io::Result<()> {
        if chunk.is_empty() {
            return Ok(());
        }
        self.carry.extend_from_slice(chunk);
        if secret_signature_window(&self.carry, self.carry_starts_line) {
            return Err(invalid(format!(
                "snapshot refuses credential-like content in input: {}",
                self.path
            )));
        }
        const OVERLAP: usize = 256;
        if self.carry.len() > OVERLAP {
            let drop_len = self.carry.len() - OVERLAP;
            let mut starts_line = self.carry_starts_line;
            for &b in &self.carry[..drop_len] {
                if b == b'\n' {
                    starts_line = true;
                } else if !b.is_ascii_whitespace() {
                    starts_line = false;
                }
            }
            self.carry.drain(..drop_len);
            self.carry_starts_line = starts_line;
        }
        Ok(())
    }
}
fn parse_index(bytes: &[u8], review: &SnapshotReview) -> io::Result<BTreeMap<String, IndexEntry>> {
    let mut entries = BTreeMap::new();
    for record in bytes.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let record = std::str::from_utf8(record)
            .map_err(|_| invalid("snapshot requires UTF-8 index paths"))?;
        let (metadata, path) = record
            .split_once('\t')
            .ok_or_else(|| invalid("invalid Git index record"))?;
        if material::is_bookkeeping(path) {
            continue;
        }
        check_input(path, review)?;
        let fields: Vec<_> = metadata.split_whitespace().collect();
        if fields.len() != 3
            || fields[2] != "0"
            || !(matches!(fields[0], "100644" | "100755")
                || (fields[0] == "120000" && reviewed_alias(path).is_some()))
        {
            return Err(invalid(
                "snapshot does not support index conflicts, unreviewed symlinks or submodules",
            ));
        }
        let entry = IndexEntry {
            mode: fields[0].into(),
            oid: fields[1].into(),
            path: path.into(),
        };
        if entries.insert(path.into(), entry).is_some() {
            return Err(invalid("duplicate snapshot index input"));
        }
    }
    Ok(entries)
}
fn validate_source(
    paths: &IdentityInputs,
    review: &SnapshotReview,
    budget: &mut Budget<'_>,
    max_files: usize,
) -> io::Result<(material::WorkingMaterial, BTreeMap<String, IndexEntry>)> {
    // Inspect names before reading working/staged content, so well-known secret
    // files are rejected without copying them into the snapshot.
    let index = parse_index(
        &budget.git(&paths.root, &["ls-files", "--stage", "-z"])?,
        review,
    )?;
    for alias in index.values().filter(|entry| entry.mode == "120000") {
        alias_blob(&paths.root, &alias.path, &alias.oid, budget)?;
        let (_, target) = reviewed_alias(&alias.path).unwrap();
        if !index
            .get(target)
            .is_some_and(|entry| matches!(entry.mode.as_str(), "100644" | "100755"))
        {
            return Err(invalid(
                "snapshot alias destination is not a regular indexed input",
            ));
        }
    }
    let mut tree_alias_targets = BTreeSet::new();
    let mut tree_regular = BTreeSet::new();
    let tree = budget.git(&paths.root, &["ls-tree", "-rz", "--full-tree", "HEAD"])?;
    for record in tree.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let record = std::str::from_utf8(record)
            .map_err(|_| invalid("snapshot requires UTF-8 tree paths"))?;
        let (metadata, path) = record
            .split_once('\t')
            .ok_or_else(|| invalid("invalid Git tree record"))?;
        if material::is_bookkeeping(path) {
            continue;
        }
        check_input(path, review)?;
        if metadata.starts_with("100644 blob ") || metadata.starts_with("100755 blob ") {
            tree_regular.insert(path.to_owned());
        }
        if reviewed_alias(path).is_some() && metadata.starts_with("120000 blob ") {
            alias_blob(
                &paths.root,
                path,
                metadata.strip_prefix("120000 blob ").unwrap(),
                budget,
            )?;
            tree_alias_targets.insert(reviewed_alias(path).unwrap().1);
        } else if !metadata.starts_with("100644 blob ") && !metadata.starts_with("100755 blob ") {
            return Err(invalid(
                "snapshot does not support unreviewed tree symlinks or submodules",
            ));
        }
    }
    if tree_alias_targets
        .iter()
        .any(|target| !tree_regular.contains(*target))
    {
        return Err(invalid(
            "snapshot committed alias lacks its regular destination",
        ));
    }
    for path in &paths.declared_untracked {
        check_input(path, review)?;
    }
    let captured = material::capture_with_io(&paths.root, &paths.declared_untracked, budget)?;
    if captured.files.len() > max_files {
        return Err(invalid("snapshot file-count budget exceeded"));
    }
    for (path, entry) in &captured.files {
        check_input(path, review)?;
        if entry.mode == "120000" && reviewed_alias(path).is_some() {
            let link = source_alias(&paths.root, path)?;
            let (_, target) = reviewed_alias(path).unwrap();
            if entry.content_digest.as_deref() != Some(&bytes_digest(&link))
                || !captured
                    .files
                    .get(target)
                    .is_some_and(|target| matches!(target.mode.as_str(), "100644" | "100755"))
            {
                return Err(invalid(
                    "snapshot alias or its regular material destination changed",
                ));
            }
        } else if !matches!(entry.mode.as_str(), "100644" | "100755" | "000000") {
            return Err(invalid(
                "snapshot does not support unreviewed working symlinks or special files",
            ));
        }
    }
    let base = text(budget.git(
        &paths.root,
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", paths.accepted_base_ref),
        ],
    )?)?;
    if captured.work_branch != review.source_branch
        || captured.head_revision != review.head_revision
        || base != review.accepted_base_revision
        || captured.content_digest().map_err(io::Error::other)? != review.content_digest
    {
        return Err(invalid(
            "source changed from the independently frozen snapshot review",
        ));
    }
    Ok((captured, index))
}

fn git_path(
    inputs: &IdentityInputs,
    relative: &str,
    budget: &mut Budget<'_>,
) -> io::Result<PathBuf> {
    Ok(PathBuf::from(text(budget.git(
        &inputs.root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            relative,
        ],
    )?)?))
}
fn check_history(inputs: &IdentityInputs, budget: &mut Budget<'_>) -> io::Result<()> {
    if text(budget.git(&inputs.root, &["rev-parse", "--is-shallow-repository"])?)? != "false" {
        return Err(invalid(
            "snapshot requires complete, non-shallow local history",
        ));
    }
    if !budget
        .git(
            &inputs.root,
            &["for-each-ref", "--format=%(refname)", "refs/replace/"],
        )?
        .is_empty()
    {
        return Err(invalid("snapshot does not support Git replace refs"));
    }
    for name in ["objects/info/alternates", "info/grafts"] {
        if git_path(inputs, name, budget)?.exists() {
            return Err(invalid(
                "snapshot does not support alternate object stores or grafts",
            ));
        }
    }
    let partial = budget.git_accepted(
        &inputs.root,
        &[
            "config",
            "--null",
            "--get-regexp",
            r"^(extensions\.partialclone|remote\..*\.promisor)$",
        ],
        None,
        &[0, 1],
    )?;
    if !partial.is_empty() {
        return Err(invalid(
            "snapshot does not support partial/promisor repositories",
        ));
    }
    for entry in fs::read_dir(git_path(inputs, "objects/pack", budget)?)? {
        budget.remaining()?;
        if entry?
            .path()
            .extension()
            .is_some_and(|ext| ext == "promisor")
        {
            return Err(invalid("snapshot does not support promisor object packs"));
        }
    }
    Ok(())
}
fn tree_bytes(path: &Path, budget: &mut Budget<'_>, limit: u64) -> io::Result<u64> {
    let owned_checkout = path.join("checkout");
    let mut pending = vec![path.to_path_buf()];
    let mut total = 0u64;
    while let Some(path) = pending.pop() {
        budget.remaining()?;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if metadata.file_type().is_symlink() {
                let full = entry.path();
                let relative = full
                    .strip_prefix(&owned_checkout)
                    .ok()
                    .and_then(Path::to_str)
                    .filter(|relative| reviewed_alias(relative).is_some())
                    .ok_or_else(|| invalid("snapshot metadata contains an unsupported symlink"))?;
                let link = source_alias(&owned_checkout, relative)?;
                total = total
                    .checked_add(link.len() as u64)
                    .ok_or_else(|| invalid("snapshot size overflow"))?;
                if total > limit {
                    return Err(invalid("snapshot byte budget exceeded"));
                }
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                total = total
                    .checked_add(metadata.len())
                    .ok_or_else(|| invalid("snapshot size overflow"))?;
                if total > limit {
                    return Err(invalid("snapshot byte budget exceeded"));
                }
            } else {
                return Err(invalid("snapshot contains an unsupported special file"));
            }
        }
    }
    Ok(total)
}
fn copy_material(
    source: &Path,
    destination: &Path,
    relative: &str,
    entry: &material::MaterialEntry,
    budget: &mut Budget<'_>,
    remaining: &mut u64,
) -> io::Result<()> {
    if entry.mode == "000000" {
        return Ok(());
    }
    if entry.mode == "120000" {
        let link = source_alias(source, relative)?;
        if entry.content_digest.as_deref() != Some(&bytes_digest(&link)) {
            return Err(invalid("source alias changed during snapshot copy"));
        }
        budget.remaining()?;
        budget.remaining_bytes = budget
            .remaining_bytes
            .checked_sub(link.len() as u64)
            .ok_or_else(|| invalid("snapshot I/O byte budget exceeded"))?;
        *remaining = remaining
            .checked_sub(link.len() as u64)
            .ok_or_else(|| invalid("snapshot byte budget exceeded"))?;
        #[cfg(unix)]
        {
            let (link, _) = reviewed_alias(relative).unwrap();
            let path = destination.join(relative);
            fs::create_dir_all(path.parent().unwrap())?;
            std::os::unix::fs::symlink(link, path)?;
        }
        #[cfg(not(unix))]
        {
            return Err(invalid("reviewed source alias requires Unix"));
        }
        return Ok(());
    }
    let source = source.join(relative);
    let destination = destination.join(relative);
    let source_meta = fs::symlink_metadata(&source)?;
    if !source_meta.is_file()
        || source_meta.file_type().is_symlink()
        || source_meta.len() > *remaining
    {
        return Err(invalid(
            "snapshot source changed type or exceeds byte budget",
        ));
    }
    fs::create_dir_all(
        destination
            .parent()
            .ok_or_else(|| invalid("snapshot file has no parent"))?,
    )?;
    let mut read = fs::OpenOptions::new();
    read.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        read.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut source = read.open(source)?;
    if !source.metadata()?.is_file() {
        return Err(invalid("snapshot source is not a regular file"));
    }
    let mut destination = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    let mut scanner = SecretStreamScanner::new(relative);
    loop {
        budget.remaining()?;
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        budget.remaining_bytes = budget
            .remaining_bytes
            .checked_sub(n as u64)
            .ok_or_else(|| invalid("snapshot I/O byte budget exceeded"))?;
        *remaining = remaining
            .checked_sub(n as u64)
            .ok_or_else(|| invalid("snapshot byte budget exceeded"))?;
        scanner.scan_chunk(&buffer[..n])?;
        hash.update(&buffer[..n]);
        destination.write_all(&buffer[..n])?;
    }
    if entry.content_digest.as_deref() != Some(&format!("sha256:{:x}", hash.finalize())) {
        return Err(invalid("source bytes changed during snapshot copy"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        destination.set_permissions(fs::Permissions::from_mode(if entry.mode == "100755" {
            0o755
        } else {
            0o644
        }))?;
    }
    Ok(())
}

/// Prepare a full, independently owned local Git snapshot. Any unsupported or
/// unreviewed input fails; files/platforms are never silently dropped.
pub fn prepare_snapshot(
    inputs: &IdentityInputs,
    review: &SnapshotReview,
    limits: SnapshotLimits,
    scratch_parent: &Path,
    cancel: &Cancellation,
) -> io::Result<OwnedExecutionSnapshot> {
    NativePlatform::current()?;
    native_executable(&inputs.git_program)?;
    if inputs.git_program.file_name().and_then(|n| n.to_str()) != Some("git")
        || inputs.root.canonicalize()? != inputs.root
        || !inputs.accepted_base_ref.starts_with("refs/")
        || limits.timeout.is_zero()
        || limits.max_snapshot_bytes == 0
        || limits.max_files == 0
        || limits.max_io_bytes == 0
        || limits.git_output_limit == 0
        || limits.git_output_limit > 64 * 1024 * 1024
    {
        return Err(invalid("invalid snapshot input/tool/budget"));
    }
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("snapshot deadline overflow"))?,
        cancel,
        limits.max_io_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    budget.remaining()?;
    let scratch_parent = scratch_parent.canonicalize()?;
    let common_git = PathBuf::from(text(budget.git(
        &inputs.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?)?)
    .canonicalize()?;
    if scratch_parent.starts_with(&inputs.root) || scratch_parent.starts_with(common_git) {
        return Err(invalid(
            "snapshot scratch must not be inside source worktree or Git metadata",
        ));
    }
    check_history(inputs, &mut budget)?;
    let (before, index) = validate_source(inputs, review, &mut budget, limits.max_files)?;
    let tags = tag_refs(&inputs.root, &mut budget)?;
    if tags.len() > limits.max_files {
        return Err(invalid("snapshot tag inventory exceeds count budget"));
    }
    // The index can retain credential-like bytes that are absent from the dirty
    // working copy. Stream every unique meaningful staged blob through the
    // bounded sensitivity scanner before creating a bundle, including unchanged
    // HEAD/index blobs, without buffering whole blobs against git_output_limit.
    let mut checked_blobs = BTreeSet::new();
    for entry in index.values() {
        if checked_blobs.insert(entry.oid.clone()) {
            let mut scanner = SecretStreamScanner::new(&entry.path);
            budget.git_stream_stdout(
                &inputs.root,
                &["cat-file", "blob", &entry.oid],
                "snapshot staged sensitivity-scan budget exceeded",
                &mut |chunk| scanner.scan_chunk(chunk),
            )?;
        }
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("native-snapshot-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let storage = builder.tempdir_in(&scratch_parent)?;
    let bundle = storage.path().join("source.bundle");
    let root = storage.path().join("checkout");
    let mut directory = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(&root)?;
    // Source-side Git writes only this owned bundle; no source refs/index/object
    // writes, hooks, external transport, clone or fetch are invoked.
    budget.git_bounded(
        &inputs.root,
        &[
            "bundle",
            "create",
            "--version=2",
            bundle
                .to_str()
                .ok_or_else(|| invalid("non-UTF-8 snapshot path"))?,
            "HEAD",
            &inputs.accepted_base_ref,
            "--tags",
        ],
        Some(limits.max_snapshot_bytes),
    )?;
    let bundle_size = fs::metadata(&bundle)?.len();
    if bundle_size > limits.max_snapshot_bytes {
        return Err(invalid("snapshot bundle exceeds byte budget"));
    }
    let git_limit = Some(limits.max_snapshot_bytes.saturating_sub(bundle_size));
    if git_limit == Some(0) {
        return Err(invalid("snapshot has no remaining metadata budget"));
    }
    budget.git_bounded(
        &root,
        &["init", "--template=", "--initial-branch=snapshot-unused"],
        git_limit,
    )?;
    budget.git_bounded(
        &root,
        &["bundle", "unbundle", bundle.to_str().unwrap()],
        git_limit,
    )?;
    tree_bytes(storage.path(), &mut budget, limits.max_snapshot_bytes)?;
    fs::remove_file(&bundle)?;
    budget.git_bounded(
        &root,
        &[
            "update-ref",
            &format!("refs/heads/{}", review.source_branch),
            &review.head_revision,
        ],
        git_limit,
    )?;
    budget.git_bounded(
        &root,
        &[
            "update-ref",
            &inputs.accepted_base_ref,
            &review.accepted_base_revision,
        ],
        git_limit,
    )?;
    for (name, oid) in &tags {
        budget.git_bounded(&root, &["update-ref", name, oid], git_limit)?;
    }
    budget.git_bounded(
        &root,
        &["update-ref", "--no-deref", "HEAD", &review.head_revision],
        git_limit,
    )?;
    budget.git_bounded(&root, &["read-tree", &review.head_revision], git_limit)?;
    let snapshot_head_index =
        parse_index(&budget.git(&root, &["ls-files", "--stage", "-z"])?, review)?;
    // Preserve index modes/blob IDs, including staged additions and deletions.
    // Changed staged blobs may not be reachable from H and need explicit import.
    for (path, entry) in &index {
        if snapshot_head_index.get(path) == Some(entry) {
            continue;
        }
        let used_before = tree_bytes(storage.path(), &mut budget, limits.max_snapshot_bytes)?;
        let max_blob_bytes = limits.max_snapshot_bytes.saturating_sub(used_before);
        let staged = storage.path().join("staged-blob");
        let mut staged_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        let mut scanner = SecretStreamScanner::new(path);
        let mut written = 0u64;
        let stream_result = budget
            .git_stream_stdout(
                &inputs.root,
                &["cat-file", "blob", &entry.oid],
                "snapshot staged I/O budget exceeded",
                &mut |chunk| {
                    scanner.scan_chunk(chunk)?;
                    written = written
                        .checked_add(chunk.len() as u64)
                        .ok_or_else(|| invalid("snapshot staged blob exceeds byte budget"))?;
                    if written > max_blob_bytes {
                        return Err(invalid("snapshot staged blob exceeds byte budget"));
                    }
                    staged_file.write_all(chunk)
                },
            )
            .and_then(|bytes| {
                staged_file.flush()?;
                Ok(bytes)
            });
        drop(staged_file);
        if let Err(err) = stream_result {
            let _ = fs::remove_file(&staged);
            return Err(err);
        }
        let object = text(budget.git_bounded(
            &root,
            &[
                "hash-object",
                "-w",
                "--no-filters",
                staged.to_str().unwrap(),
            ],
            git_limit,
        )?)?;
        fs::remove_file(staged)?;
        if object != entry.oid {
            return Err(invalid("snapshot staged object identity mismatch"));
        }
        budget.git_bounded(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{},{},{}", entry.mode, entry.oid, path),
            ],
            git_limit,
        )?;
    }
    for path in snapshot_head_index
        .keys()
        .filter(|path| !index.contains_key(*path))
    {
        budget.git_bounded(
            &root,
            &["update-index", "--force-remove", "--", path],
            git_limit,
        )?;
    }
    let used = tree_bytes(storage.path(), &mut budget, limits.max_snapshot_bytes)?;
    let mut remaining = limits.max_snapshot_bytes - used;
    for (path, entry) in &before.files {
        copy_material(
            &inputs.root,
            &root,
            path,
            entry,
            &mut budget,
            &mut remaining,
        )?;
    }
    tree_bytes(storage.path(), &mut budget, limits.max_snapshot_bytes)?;
    check_history(inputs, &mut budget)?;
    let (after, after_index) = validate_source(inputs, review, &mut budget, limits.max_files)?;
    if before != after || index != after_index {
        return Err(invalid("source changed during snapshot preparation"));
    }
    // HEAD and the accepted target are checked by validate_source. Tags are
    // the only additional refs included in the bundle.
    if tag_refs(&inputs.root, &mut budget)? != tags {
        return Err(invalid(
            "source tag inventory changed during snapshot preparation",
        ));
    }
    let snapshot = OwnedExecutionSnapshot::prepared(storage, Path::new("checkout"))?;
    let captured = material::capture_detached_with_io(
        snapshot.root(),
        &inputs.declared_untracked,
        &mut budget,
    )?;
    if captured.head_revision != review.head_revision
        || captured.content_digest().map_err(io::Error::other)? != review.content_digest
    {
        return Err(invalid(
            "prepared snapshot differs from frozen source material",
        ));
    }
    if parse_index(
        &budget.git(snapshot.root(), &["ls-files", "--stage", "-z"])?,
        review,
    )? != index
    {
        return Err(invalid(
            "prepared snapshot index differs from frozen source index",
        ));
    }
    if tag_refs(snapshot.root(), &mut budget)? != tags {
        return Err(invalid(
            "prepared snapshot tag inventory differs from original source",
        ));
    }
    if !budget.git(snapshot.root(), &["remote"])?.is_empty()
        || snapshot.root().join(".git/hooks").exists()
    {
        return Err(invalid("snapshot unexpectedly contains remotes or hooks"));
    }
    budget.remaining()?;
    Ok(snapshot)
}

fn safe_overlay_target(root: &Path, relative: &str) -> io::Result<PathBuf> {
    if !relative_input(relative) {
        return Err(invalid(format!(
            "dual-root overlay path is unsafe: {relative}"
        )));
    }
    let mut cursor = root.to_path_buf();
    let components: Vec<&str> = relative.split('/').collect();
    for parent in &components[..components.len().saturating_sub(1)] {
        cursor.push(parent);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(invalid(format!(
                        "dual-root overlay ancestor is not a regular directory: {relative}"
                    )));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&cursor)?;
            }
            Err(err) => return Err(err),
        }
    }
    cursor.push(components[components.len() - 1]);
    match fs::symlink_metadata(&cursor) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            return Err(invalid(format!(
                "dual-root overlay target is not a regular file: {relative}"
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    Ok(cursor)
}

fn write_overlay_regular_file(path: &Path, bytes: &[u8], executable: bool) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(invalid("dual-root overlay refuses non-regular target"));
            }
            fs::remove_file(path)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(if executable {
            0o755
        } else {
            0o644
        }))?;
    }
    Ok(())
}

/// List every tracked path whose staged snapshot content differs from
/// `accepted_base_sha` (additions, modifications and deletions, renames split).
/// Overlaying exactly these paths from the accepted base onto a frozen candidate
/// snapshot reconstructs the unmodified accepted-base tree, which the dual-root
/// broken-base parity diagnostic uses (#2915). Read-only against the snapshot.
pub fn accepted_base_divergent_paths(
    snapshot: &OwnedExecutionSnapshot,
    inputs: &IdentityInputs,
    accepted_base_sha: &str,
    limits: SnapshotLimits,
    cancel: &Cancellation,
) -> io::Result<BTreeSet<String>> {
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("dual-root parity deadline overflow"))?,
        cancel,
        limits.max_io_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    budget.remaining()?;
    let raw = budget.git(
        snapshot.root(),
        &[
            "diff-index",
            "--cached",
            "--no-renames",
            "--name-only",
            "-z",
            accepted_base_sha,
        ],
    )?;
    let mut paths = BTreeSet::new();
    for record in raw.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let path =
            std::str::from_utf8(record).map_err(|_| invalid("dual-root parity non-UTF-8 path"))?;
        paths.insert(path.to_string());
    }
    Ok(paths)
}

/// Overlay exact `accepted_base_sha` blob bytes & modes for `base_verifier_paths`
/// (and accepted-base `package.json` `scripts` when `overlay_package_json_scripts`
/// is true), removing any verified net-new candidate-only whole-package test files
/// in `exclude_candidate_only_paths` that did not exist at `accepted_base_sha`
/// (#2294, #1949, #2871).
#[allow(clippy::too_many_arguments)]
pub fn overlay_accepted_base_verifiers(
    snapshot: &OwnedExecutionSnapshot,
    inputs: &IdentityInputs,
    accepted_base_sha: &str,
    base_verifier_paths: &BTreeSet<String>,
    exclude_candidate_only_paths: &BTreeSet<String>,
    overlay_package_json_scripts: bool,
    limits: SnapshotLimits,
    cancel: &Cancellation,
) -> io::Result<()> {
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("dual-root overlay deadline overflow"))?,
        cancel,
        limits.max_io_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    budget.remaining()?;
    let snapshot_base = text(budget.git(
        snapshot.root(),
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", inputs.accepted_base_ref),
        ],
    )?)?;
    if snapshot_base != accepted_base_sha {
        return Err(invalid(
            "dual-root overlay accepted base revision differs from snapshot",
        ));
    }

    for relative in exclude_candidate_only_paths {
        budget.remaining()?;
        let target = safe_overlay_target(snapshot.root(), relative)?;
        let raw = budget.git(
            snapshot.root(),
            &["ls-tree", "-z", accepted_base_sha, "--", relative],
        )?;
        let exists_at_base = raw.split(|b| *b == 0).any(|record| !record.is_empty());
        if exists_at_base {
            return Err(invalid(format!(
                "dual-root candidate-only exclusion refused: path exists at accepted base: {relative}"
            )));
        }
        if target.exists() {
            fs::remove_file(&target)?;
        }
    }

    for relative in base_verifier_paths {
        budget.remaining()?;
        let target = safe_overlay_target(snapshot.root(), relative)?;
        let raw = budget.git(
            snapshot.root(),
            &["ls-tree", "-z", accepted_base_sha, "--", relative],
        )?;
        let entry = raw.split(|b| *b == 0).find(|record| !record.is_empty());
        let Some(record) = entry else {
            if target.exists() {
                fs::remove_file(&target)?;
            }
            continue;
        };
        let record_str = std::str::from_utf8(record)
            .map_err(|_| invalid("dual-root overlay non-UTF-8 Git tree record"))?;
        let (header, entry_path) = record_str
            .split_once('\t')
            .ok_or_else(|| invalid("dual-root overlay malformed Git tree record"))?;
        if entry_path != relative {
            return Err(invalid("dual-root overlay path mismatch"));
        }
        let mut parts = header.split_whitespace();
        let mode = parts
            .next()
            .ok_or_else(|| invalid("dual-root overlay missing mode"))?;
        let obj_type = parts
            .next()
            .ok_or_else(|| invalid("dual-root overlay missing type"))?;
        let oid = parts
            .next()
            .ok_or_else(|| invalid("dual-root overlay missing oid"))?;
        if obj_type != "blob" || !matches!(mode, "100644" | "100755") {
            return Err(invalid(format!(
                "dual-root overlay unsupported object for {relative}: {mode} {obj_type}"
            )));
        }
        let bytes = budget.git(snapshot.root(), &["cat-file", "blob", oid])?;
        write_overlay_regular_file(&target, &bytes, mode == "100755")?;
    }

    if overlay_package_json_scripts {
        budget.remaining()?;
        let raw = budget.git(
            snapshot.root(),
            &["ls-tree", "-z", accepted_base_sha, "--", "package.json"],
        )?;
        let record = raw
            .split(|b| *b == 0)
            .find(|r| !r.is_empty())
            .ok_or_else(|| invalid("dual-root overlay missing accepted base package.json"))?;
        let record_str = std::str::from_utf8(record)
            .map_err(|_| invalid("dual-root overlay non-UTF-8 package.json record"))?;
        let (header, _) = record_str
            .split_once('\t')
            .ok_or_else(|| invalid("dual-root overlay malformed package.json record"))?;
        let oid = header
            .split_whitespace()
            .nth(2)
            .ok_or_else(|| invalid("dual-root overlay missing package.json oid"))?;
        let base_bytes = budget.git(snapshot.root(), &["cat-file", "blob", oid])?;
        let base_pkg: serde_json::Value = serde_json::from_slice(&base_bytes)
            .map_err(|e| invalid(format!("dual-root overlay invalid base package.json: {e}")))?;

        let target = safe_overlay_target(snapshot.root(), "package.json")?;
        let mut merged_pkg: serde_json::Value = if target.exists() {
            let cand_bytes = fs::read(&target)?;
            serde_json::from_slice(&cand_bytes).map_err(|e| {
                invalid(format!(
                    "dual-root overlay invalid candidate package.json: {e}"
                ))
            })?
        } else {
            serde_json::json!({})
        };
        let merged_obj = merged_pkg
            .as_object_mut()
            .ok_or_else(|| invalid("dual-root overlay candidate package.json must be an object"))?;
        match base_pkg.get("scripts") {
            Some(base_scripts) => {
                merged_obj.insert("scripts".to_string(), base_scripts.clone());
            }
            None => {
                merged_obj.remove("scripts");
            }
        }
        let serialized = serde_json::to_vec_pretty(&merged_pkg).map_err(io::Error::other)?;
        write_overlay_regular_file(&target, &serialized, false)?;
    }

    Ok(())
}
