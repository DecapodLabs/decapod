//! Read-only immutable-history assessment shared with the strict publication gate.
//! Missing historical proof is an evidence gap, not proof that can be invented at HEAD.
use super::*;

const CHECKPOINT_TRAILER_KEY: &str = "Decapod-Checkpoint";
const MAX_CHECKPOINT_TRAILER_BYTES: usize = 8192;

/// Attached to an immutable commit that changes exactly one material path.
/// Its checkpoint binds the same inputs as the cumulative journal form.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommitCheckpoint {
    version: u8,
    parent: String,
    change_id: String,
    checkpoint: Checkpoint,
}

fn is_single_material_edit(
    root: &Path,
    parent: &str,
    revision: Option<&str>,
) -> Result<bool, DecapodError> {
    let mut args = vec![
        "diff",
        "--no-renames",
        "--no-ext-diff",
        "--ignore-submodules=none",
        "--name-only",
        "-z",
    ];
    if revision.is_none() {
        args.push("--cached");
    }
    args.push(parent);
    args.extend(revision);
    args.push("--");
    let output = crate::core::entrypoint_integrity::history_git(root, &args)
        .filter(|output| output.status.success())
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE: cannot read one-file delta"))?;
    let paths = std::str::from_utf8(&output.stdout)
        .map_err(|_| invalid("Non-UTF-8 Git path is unsupported by governance proof"))?;
    let mut paths = paths.split_terminator('\0');
    Ok(paths
        .next()
        .is_some_and(|path| !path.is_empty() && material_path(path))
        && paths.next().is_none())
}

fn valid_trailer_fields(checkpoint: &Checkpoint) -> bool {
    !checkpoint.id.trim().is_empty()
        && !checkpoint.summary.is_empty()
        && checkpoint.summary.trim() == checkpoint.summary
        && !checkpoint.summary.contains(['\n', '\r', '\0'])
        && checkpoint
            .proof_refs
            .iter()
            .all(|reference| !reference.trim().is_empty())
}

/// Produce the trailer from the staged source and its unchanged parent journal.
/// This is read-only. Ordinary Git commit creation attaches the result.
pub fn checkpoint_trailer(
    root: &Path,
    id: &str,
    summary: &str,
    mut proof_refs: Vec<String>,
) -> Result<String, DecapodError> {
    crate::core::entrypoint_integrity::ensure_ungrafted(root).map_err(invalid)?;
    proof_refs.sort();
    proof_refs.dedup();
    with_lock(root, || {
        require_staged_material(root)?;
        let parent = git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        if !is_single_material_edit(root, &parent, None)?
            || !git(root, &["diff", "--name-only", "--", GOVERNANCE_PATH])?.is_empty()
        {
            return Err(invalid(
                "GOVERNANCE_CHECKPOINT_TRAILER_SCOPE: stage exactly one material path and record any outstanding governance changes separately",
            ));
        }
        let document =
            parse(git(root, &["show", &format!("{parent}:{GOVERNANCE_PATH}")])?.as_bytes())?;
        let change_id = document
            .change
            .as_ref()
            .ok_or_else(|| {
                invalid(
                    "GOVERNANCE_PR_IDENTITY_MISSING: commit the current workstream journal first",
                )
            })?
            .id
            .clone();
        let checkpoint = Checkpoint {
            id: id.into(),
            summary: summary.into(),
            input_digest: material_digest(root, &document, None)?,
            proof_refs,
        };
        if !valid_trailer_fields(&checkpoint)
            || document
                .checkpoints
                .iter()
                .any(|prior| prior.id == checkpoint.id)
        {
            return Err(invalid(
                "GOVERNANCE_CHECKPOINT_TRAILER_INVALID: use a new ID, one-line commit subject and nonempty proof references",
            ));
        }
        let value = serde_json::to_string(&CommitCheckpoint {
            version: 1,
            parent,
            change_id,
            checkpoint,
        })
        .map_err(|error| invalid(error.to_string()))?;
        if value.len() > MAX_CHECKPOINT_TRAILER_BYTES {
            return Err(invalid(
                "GOVERNANCE_CHECKPOINT_TRAILER_INVALID: trailer exceeds the size limit",
            ));
        }
        Ok(format!("{CHECKPOINT_TRAILER_KEY}: {value}"))
    })
}

fn validate_commit_trailer(
    root: &Path,
    commit: &str,
    parents: &[&str],
    document: &GovernanceDocument,
    change: &ChangeIdentity,
    expected: &str,
) -> Result<Option<Checkpoint>, HistoryFault> {
    let format = format!("--format=%(trailers:key={CHECKPOINT_TRAILER_KEY},valueonly)");
    let encoded = git(
        root,
        &[
            "-c",
            "trailer.separators=:",
            "show",
            "-s",
            "--no-show-signature",
            &format,
            commit,
        ],
    )?;
    if encoded.is_empty() {
        return Ok(None);
    }
    let invalid_trailer = || {
        HistoryFault::invalid(
            HistoryObligation::CheckpointForMaterial,
            format!(
                "GOVERNANCE_CHECKPOINT_TRAILER_INVALID: commit {commit} does not bind a single material edit to its exact parent, subject, and workstream",
            ),
        )
    };
    if encoded.len() > MAX_CHECKPOINT_TRAILER_BYTES || encoded.contains(['\n', '\r']) {
        return Err(invalid_trailer());
    }
    let recorded: CommitCheckpoint =
        serde_json::from_str(&encoded).map_err(|_| invalid_trailer())?;
    let [parent] = parents else {
        return Err(invalid_trailer());
    };
    if recorded.version != 1
        || recorded.change_id != change.id
        || recorded.parent != *parent
        || recorded.checkpoint.input_digest != expected
        || !valid_trailer_fields(&recorded.checkpoint)
        || document
            .checkpoints
            .iter()
            .any(|prior| prior.id == recorded.checkpoint.id)
        || recorded.checkpoint.summary
            != git(
                root,
                &["show", "-s", "--no-show-signature", "--format=%s", commit],
            )?
        || !is_single_material_edit(root, parent, Some(commit))?
    {
        return Err(invalid_trailer());
    }
    Ok(Some(recorded.checkpoint))
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryDisposition {
    Proven,
    UnprovenHistory,
    InvalidHistory,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryObligation {
    CanonicalRecord,
    CheckpointForMaterial,
    PreservePriorEvidence,
    WorkstreamIdentity,
    AcceptedBase,
    GitInput,
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryFinding {
    pub commit: String,
    pub tree: String,
    pub disposition: HistoryDisposition,
    pub obligation: HistoryObligation,
    pub code: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_input_digest: Option<String>,
    pub prior_event_can_be_regenerated: bool,
    pub recovery: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckpointHistoryReport {
    pub schema: &'static str,
    pub scope: &'static str,
    pub disposition: HistoryDisposition,
    pub base_commit: String,
    pub head_commit: String,
    pub history_proven: bool,
    pub inspection_complete: bool,
    /// This report covers checkpoint history, not complete publication readiness.
    pub publication_ready: bool,
    pub verified_commits: Vec<String>,
    pub findings: Vec<HistoryFinding>,
}

impl CheckpointHistoryReport {
    pub fn require_proven(&self) -> Result<(), DecapodError> {
        match self.findings.first() {
            Some(finding) => Err(invalid(finding.detail.clone())),
            None if self.history_proven => Ok(()),
            None => Err(invalid(
                "GOVERNANCE_HISTORY_NOT_PROVEN: no history proof was produced",
            )),
        }
    }
}

struct HistoryFault {
    disposition: HistoryDisposition,
    obligation: HistoryObligation,
    code: &'static str,
    detail: String,
    expected_input_digest: Option<String>,
}
impl HistoryFault {
    fn missing_record(commit: &str) -> Self {
        Self {
            disposition: HistoryDisposition::UnprovenHistory,
            obligation: HistoryObligation::CanonicalRecord,
            code: "GOVERNANCE_CHECKPOINT_MISSING",
            detail: format!(
                "GOVERNANCE_CHECKPOINT_MISSING: commit {commit} has no canonical record"
            ),
            expected_input_digest: None,
        }
    }
    fn missing_checkpoint(commit: &str, expected: String) -> Self {
        Self {
            disposition: HistoryDisposition::UnprovenHistory,
            obligation: HistoryObligation::CheckpointForMaterial,
            code: "GOVERNANCE_CHECKPOINT_MISSING",
            detail: format!(
                "GOVERNANCE_CHECKPOINT_MISSING: commit {commit} needs a new checkpoint bound to its exact material tree and governance inputs"
            ),
            expected_input_digest: Some(expected),
        }
    }
    fn invalid(obligation: HistoryObligation, message: impl Into<String>) -> Self {
        Self {
            disposition: HistoryDisposition::InvalidHistory,
            obligation,
            code: "GOVERNANCE_HISTORY_INVALID",
            detail: message.into(),
            expected_input_digest: None,
        }
    }
    fn invalid_error(error: DecapodError) -> Self {
        Self::invalid(HistoryObligation::CanonicalRecord, error.to_string())
    }
}
impl From<DecapodError> for HistoryFault {
    fn from(error: DecapodError) -> Self {
        Self {
            disposition: HistoryDisposition::Unavailable,
            obligation: HistoryObligation::GitInput,
            code: "GOVERNANCE_HISTORY_INPUT_UNAVAILABLE",
            detail: error.to_string(),
            expected_input_digest: None,
        }
    }
}

/// Absence is observed from the immutable tree, not inferred from a failed read.
fn committed_record(root: &Path, commit: &str) -> Result<Option<String>, HistoryFault> {
    let entry = git(root, &["ls-tree", commit, "--", GOVERNANCE_PATH])?;
    if entry.is_empty() {
        return Ok(None);
    }
    if !entry.starts_with("100644 blob ") {
        return Err(HistoryFault::invalid(
            HistoryObligation::CanonicalRecord,
            format!(
                "GOVERNANCE_HISTORY_INVALID: commit {commit} canonical governance must be a regular non-executable blob"
            ),
        ));
    }
    git(root, &["show", &format!("{commit}:{GOVERNANCE_PATH}")])
        .map(Some)
        .map_err(HistoryFault::from)
}

struct HistoryContext<'a> {
    head: &'a GovernanceDocument,
    identity: &'a str,
    first_parent_commits: BTreeSet<&'a str>,
    accepted_commits: BTreeSet<&'a str>,
    base_has_document: bool,
}

fn inspect_commit(
    root: &Path,
    commit: &str,
    context: &HistoryContext<'_>,
) -> Result<bool, HistoryFault> {
    let content = match committed_record(root, commit)? {
        Some(content) => content,
        None if !context.base_has_document
            && context.first_parent_commits.contains(commit)
            && git(
                root,
                &["log", "-1", "--format=%H", commit, "--", GOVERNANCE_PATH],
            )?
            .is_empty() =>
        {
            return Ok(false);
        }
        None => return Err(HistoryFault::missing_record(commit)),
    };
    let document = parse(content.as_bytes()).map_err(HistoryFault::invalid_error)?;
    let change = document.change.as_ref().ok_or_else(|| {
        HistoryFault::invalid(
            HistoryObligation::WorkstreamIdentity,
            format!("GOVERNANCE_PR_IDENTITY_MISSING: commit {commit}"),
        )
    })?;
    if context.first_parent_commits.contains(commit) {
        if document
            .change
            .as_ref()
            .map(|change| (&change.base_commit, &change.target_base))
            != context
                .head
                .change
                .as_ref()
                .map(|change| (&change.base_commit, &change.target_base))
        {
            return Err(HistoryFault::invalid(
                HistoryObligation::AcceptedBase,
                "GOVERNANCE_PR_BASE_MISMATCH: base identity changed inside the PR",
            ));
        }
        if change.id != context.identity {
            return Err(HistoryFault::invalid(
                HistoryObligation::WorkstreamIdentity,
                format!(
                    "GOVERNANCE_PR_IDENTITY_CONFLICT: commit {commit} belongs to a different PR"
                ),
            ));
        }
    } else {
        // A historical lineage must start from an immutable, already
        // accepted base and prove its own original checkpoints. Neither a
        // branch name nor equality with a later accepted tree is a waiver.
        if !context
            .accepted_commits
            .contains(change.base_commit.as_str())
        {
            return Err(HistoryFault::invalid(
                HistoryObligation::AcceptedBase,
                format!(
                    "GOVERNANCE_PR_BASE_MISMATCH: imported commit {commit} has an unaccepted base"
                ),
            ));
        }
        verify_base_binding(
            root,
            &document,
            &change.base_commit,
            commit,
            context
                .head
                .change
                .as_ref()
                .map(|change| change.target_base.as_str()),
        )
        .map_err(|error| {
            HistoryFault::invalid(HistoryObligation::AcceptedBase, error.to_string())
        })?;
    }
    let parent_line = git(root, &["rev-list", "--parents", "-n", "1", commit])?;
    let parents: Vec<_> = parent_line.split_whitespace().skip(1).collect();
    let mut prior_ids = BTreeSet::new();
    for parent in parents.iter().take(1) {
        let Some(parent_text) = committed_record(root, parent)? else {
            continue;
        };
        let prior = parse(parent_text.as_bytes()).map_err(HistoryFault::invalid_error)?;
        if prior.change.as_ref().map(|change| change.id.as_str()) != Some(change.id.as_str()) {
            if prior.change.is_some() && !context.accepted_commits.contains(parent) {
                return Err(HistoryFault::invalid(
                    HistoryObligation::WorkstreamIdentity,
                    format!(
                        "GOVERNANCE_PR_IDENTITY_CONFLICT: commit {commit} changed identity inside an unaccepted lineage"
                    ),
                ));
            }
            continue;
        }
        if prior
            .change
            .as_ref()
            .map(|change| (&change.base_commit, &change.target_base))
            != Some((&change.base_commit, &change.target_base))
        {
            return Err(HistoryFault::invalid(
                HistoryObligation::AcceptedBase,
                format!(
                    "GOVERNANCE_PR_BASE_MISMATCH: commit {commit} changed its first-parent base identity"
                ),
            ));
        }
        for old in &prior.checkpoints {
            prior_ids.insert(old.id.clone());
            if !document.checkpoints.iter().any(|entry| {
                entry.id == old.id
                    && entry.input_digest == old.input_digest
                    && entry.summary == old.summary
                    && entry.proof_refs == old.proof_refs
            }) {
                return Err(HistoryFault::invalid(
                    HistoryObligation::PreservePriorEvidence,
                    format!(
                        "GOVERNANCE_CHECKPOINT_HISTORY_CHANGED: commit {commit} erased or rewrote a parent checkpoint"
                    ),
                ));
            }
        }
    }
    // Transport commits may reuse proof only for exact whole-tree equality,
    // including the governance document, and only with one source parent.
    // That source is independently checked in this topological walk (or is
    // already accepted). Material edits and all merges need a new checkpoint.
    let unchanged_transport = parents.len() == 1
        && git(root, &["rev-parse", &format!("{commit}^{{tree}}")])?
            == git(root, &["rev-parse", &format!("{}^{{tree}}", parents[0])])?;
    let expected = material_digest(root, &document, Some(commit))?;
    if !document.checkpoints.iter().any(|entry| {
        entry.input_digest == expected && (unchanged_transport || !prior_ids.contains(&entry.id))
    }) && validate_commit_trailer(root, commit, &parents, &document, change, &expected)?
        .is_none()
    {
        return Err(HistoryFault::missing_checkpoint(commit, expected));
    }
    Ok(true)
}

/// Inspect all authored commits without changing Git, governance, or admission.
/// Capture ref identities once so concurrent branch movement cannot retarget a report.
pub fn inspect_checkpoint_history(
    root: &Path,
    base_ref: &str,
    head_ref: &str,
    target_base: Option<&str>,
) -> Result<CheckpointHistoryReport, DecapodError> {
    crate::core::entrypoint_integrity::ensure_ungrafted(root).map_err(invalid)?;
    let base = git(
        root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )?;
    let head_commit = git(
        root,
        &["rev-parse", "--verify", &format!("{head_ref}^{{commit}}")],
    )?;
    let ancestry = crate::core::entrypoint_integrity::history_git(
        root,
        &["merge-base", "--is-ancestor", &base, &head_commit],
    )
    .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
    match ancestry.status.code() {
        Some(0) => (),
        Some(1) => {
            return incomplete_report(
                root,
                base,
                &head_commit,
                HistoryFault::invalid(
                    HistoryObligation::AcceptedBase,
                    "GOVERNANCE_PR_BASE_MISMATCH: accepted base must be an ancestor of the verified head",
                ),
            );
        }
        _ => return Err(invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE")),
    }
    let head_text = match committed_record(root, &head_commit) {
        Ok(Some(text)) => text,
        Ok(None) => {
            return incomplete_report(
                root,
                base,
                &head_commit,
                HistoryFault::missing_record(&head_commit),
            );
        }
        Err(fault) => return incomplete_report(root, base, &head_commit, fault),
    };
    let head = match parse(head_text.as_bytes()) {
        Ok(document) => document,
        Err(error) => {
            return incomplete_report(root, base, &head_commit, HistoryFault::invalid_error(error));
        }
    };
    if let Err(error) = verify_base_binding(root, &head, &base, &head_commit, target_base) {
        return incomplete_report(
            root,
            base,
            &head_commit,
            HistoryFault::invalid(HistoryObligation::AcceptedBase, error.to_string()),
        );
    }
    let identity = &head
        .change
        .as_ref()
        .ok_or_else(|| invalid("GOVERNANCE_PR_IDENTITY_MISSING: final head"))?
        .id;
    let commits = git(
        root,
        &[
            "rev-list",
            "--reverse",
            "--topo-order",
            &format!("{base}..{head_commit}"),
        ],
    )?;
    let first_parent = git(
        root,
        &[
            "rev-list",
            "--first-parent",
            &format!("{base}..{head_commit}"),
        ],
    )?;
    let accepted = git(root, &["rev-list", &base])?;
    let base_has_document = !git(root, &["ls-tree", &base, "--", GOVERNANCE_PATH])?.is_empty();
    let context = HistoryContext {
        head: &head,
        identity,
        first_parent_commits: first_parent.lines().collect(),
        accepted_commits: accepted.lines().collect(),
        base_has_document,
    };
    let mut report = CheckpointHistoryReport {
        schema: "decapod.checkpoint-history.v1",
        scope: "checkpoint_history",
        disposition: HistoryDisposition::Unavailable,
        base_commit: base,
        head_commit: head_commit.clone(),
        history_proven: false,
        inspection_complete: true,
        publication_ready: false,
        verified_commits: Vec::new(),
        findings: Vec::new(),
    };
    for commit in commits.lines().filter(|line| !line.is_empty()) {
        match inspect_commit(root, commit, &context) {
            Ok(true) => report.verified_commits.push(commit.to_string()),
            Ok(false) => (), // Pre-governance bootstrap, as in the strict verifier.
            Err(fault) => report.findings.push(finding(root, commit, fault)?),
        }
    }
    if !commits.is_empty() && report.verified_commits.is_empty() && report.findings.is_empty() {
        report.findings.push(finding(
            root,
            &head_commit,
            HistoryFault::missing_record(&head_commit),
        )?);
    }
    if !report
        .verified_commits
        .iter()
        .any(|commit| commit == &head_commit)
        && !report
            .findings
            .iter()
            .any(|finding| finding.commit == head_commit)
    {
        let expected = material_digest(root, &head, Some(&head_commit))?;
        if !head
            .checkpoints
            .iter()
            .any(|entry| entry.input_digest == expected)
        {
            report.findings.push(finding(
                root,
                &head_commit,
                HistoryFault::missing_checkpoint(&head_commit, expected),
            )?);
        }
    }
    report.history_proven = report.findings.is_empty();
    report.disposition = if report.history_proven {
        HistoryDisposition::Proven
    } else if report
        .findings
        .iter()
        .any(|finding| finding.disposition == HistoryDisposition::Unavailable)
    {
        HistoryDisposition::Unavailable
    } else if report
        .findings
        .iter()
        .any(|finding| finding.disposition == HistoryDisposition::InvalidHistory)
    {
        HistoryDisposition::InvalidHistory
    } else {
        HistoryDisposition::UnprovenHistory
    };
    report.inspection_complete = report.disposition != HistoryDisposition::Unavailable;
    Ok(report)
}

fn finding(root: &Path, commit: &str, fault: HistoryFault) -> Result<HistoryFinding, DecapodError> {
    let recovery = match fault.disposition {
        HistoryDisposition::UnprovenHistory => {
            "A checkpoint written now cannot establish that this immutable commit carried a checkpoint. Preserve the source ref and evidence; create a fresh claimed workspace from the accepted target, reauthor the reviewed material with current intent/spec reviews and checkpoints, and rerun independent validation. No current policy authorizes a candidate-local history waiver."
        }
        HistoryDisposition::InvalidHistory => {
            "Preserve the invalid commit and genuine prior evidence. Do not overwrite checkpoints or relabel provenance; inspect the affected obligation and reauthor in a fresh governed workspace if authentic historical evidence is unavailable."
        }
        HistoryDisposition::Unavailable => {
            "Restore access to the actual immutable Git objects and retry inspection. Missing or unreadable input is not proof of a historical violation."
        }
        HistoryDisposition::Proven => "No history recovery required.",
    };
    Ok(HistoryFinding {
        commit: commit.to_string(),
        tree: git(root, &["rev-parse", &format!("{commit}^{{tree}}")])?,
        disposition: fault.disposition,
        obligation: fault.obligation,
        code: fault.code.to_string(),
        detail: fault.detail,
        expected_input_digest: fault.expected_input_digest,
        prior_event_can_be_regenerated: false,
        recovery: recovery.to_string(),
    })
}

fn incomplete_report(
    root: &Path,
    base: String,
    head: &str,
    fault: HistoryFault,
) -> Result<CheckpointHistoryReport, DecapodError> {
    Ok(CheckpointHistoryReport {
        schema: "decapod.checkpoint-history.v1",
        scope: "checkpoint_history",
        disposition: fault.disposition,
        base_commit: base,
        head_commit: head.to_string(),
        history_proven: false,
        inspection_complete: false,
        publication_ready: false,
        verified_commits: Vec::new(),
        findings: vec![finding(root, head, fault)?],
    })
}

/// Parsed representation of a `Decapod-Checkpoint:` commit trailer.
/// Supports both the canonical JSON `CommitCheckpoint` form and legacy plain checkpoint IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommitCheckpointTrailer {
    pub checkpoint_id: String,
    pub parent: Option<String>,
    pub change_id: Option<String>,
    pub input_digest: Option<String>,
    pub summary: Option<String>,
    pub structured: bool,
}

/// Parse all `Decapod-Checkpoint:` trailer values from a commit message body without mutating Git.
pub fn parse_commit_checkpoint_trailers(body: &str) -> Vec<ParsedCommitCheckpointTrailer> {
    let mut parsed = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Decapod-Checkpoint:") else {
            continue;
        };
        let value = rest.trim();
        if value.is_empty() || value.len() > MAX_CHECKPOINT_TRAILER_BYTES {
            continue;
        }
        if value.starts_with('{') {
            if let Ok(cc) = serde_json::from_str::<CommitCheckpoint>(value)
                && cc.version == 1
                && valid_trailer_fields(&cc.checkpoint)
            {
                parsed.push(ParsedCommitCheckpointTrailer {
                    checkpoint_id: cc.checkpoint.id,
                    parent: Some(cc.parent),
                    change_id: Some(cc.change_id),
                    input_digest: Some(cc.checkpoint.input_digest),
                    summary: Some(cc.checkpoint.summary),
                    structured: true,
                });
            }
        } else {
            parsed.push(ParsedCommitCheckpointTrailer {
                checkpoint_id: value.to_string(),
                parent: None,
                change_id: None,
                input_digest: None,
                summary: None,
                structured: false,
            });
        }
    }
    parsed
}

/// Per-revision verification state for Git-backed hash-linked governance history replay (#2477).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GovernanceHistoryRevisionStatus {
    Verified,
    Unverified,
    Absent,
    Inaccessible,
    Invalid,
    DivergedFromTrusted,
}

/// One immutable revision observed during deterministic read-only governance history replay (#2477).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GovernanceHistoryNode {
    pub commit: String,
    pub parents: Vec<String>,
    pub tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_blob_oid: Option<String>,
    pub journal_changed_from_parents: bool,
    pub status: GovernanceHistoryRevisionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoint_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer_checkpoint_id: Option<String>,
    pub material_changed_from_parents: bool,
    pub reason: String,
}

/// Deterministic, strictly read-only replay of successive committed `.decapod/governance.json`
/// iterations linked by Git commit and blob hashes (#2477).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GovernanceHistoryReplayReport {
    pub schema: String,
    pub read_only: bool,
    pub head_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_commit: Option<String>,
    pub diverged_from_trusted: bool,
    pub shallow_or_grafted: bool,
    pub revisions: Vec<GovernanceHistoryNode>,
    pub digest: String,
}

fn journal_blob_oid_at(root: &Path, commit: &str) -> Result<Option<String>, DecapodError> {
    let entry = git(root, &["ls-tree", commit, "--", GOVERNANCE_PATH])?;
    if entry.is_empty() {
        return Ok(None);
    }
    if !entry.starts_with("100644 blob ") {
        return Err(invalid(format!(
            "GOVERNANCE_HISTORY_INVALID: commit {commit} canonical governance must be a regular non-executable blob"
        )));
    }
    let oid = entry
        .split_whitespace()
        .nth(2)
        .ok_or_else(|| invalid("GOVERNANCE_HISTORY_INVALID: malformed ls-tree output"))?;
    Ok(Some(oid.to_string()))
}

fn commit_changes_material(
    root: &Path,
    commit: &str,
    parents: &[String],
) -> Result<bool, DecapodError> {
    if parents.is_empty() {
        let output = crate::core::entrypoint_integrity::history_git(
            root,
            &["ls-tree", "-r", "--name-only", "-z", commit],
        )
        .filter(|o| o.status.success())
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|_| invalid("Non-UTF-8 Git path in commit tree"))?;
        return Ok(text
            .split_terminator('\0')
            .any(|p| !p.is_empty() && material_path(p)));
    }
    for parent in parents {
        let output = crate::core::entrypoint_integrity::history_git(
            root,
            &[
                "diff",
                "--no-renames",
                "--no-ext-diff",
                "--ignore-submodules=none",
                "--name-only",
                "-z",
                parent,
                commit,
                "--",
            ],
        )
        .filter(|o| o.status.success())
        .ok_or_else(|| invalid("GOVERNANCE_GIT_PROOF_UNAVAILABLE"))?;
        let text = std::str::from_utf8(&output.stdout)
            .map_err(|_| invalid("Non-UTF-8 Git path in commit diff"))?;
        if text
            .split_terminator('\0')
            .any(|p| !p.is_empty() && material_path(p))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Replay successive committed iterations of `.decapod/governance.json` strictly read-only (#2477).
///
/// Reuses Git's immutable commit/blob hash graph and existing `checkpoint_history` validation
/// without introducing any new ledger or journal format. Distinguishes verified, unverified,
/// absent, inaccessible (e.g., shallow/grafted clone), invalid, and diverged-from-trusted history.
pub fn replay_governance_history(
    root: &Path,
    head_ref: &str,
    trusted_commit: Option<&str>,
    max_commits: usize,
) -> Result<GovernanceHistoryReplayReport, DecapodError> {
    let limit = max_commits.clamp(1, 256);
    let head_commit = git(
        root,
        &["rev-parse", "--verify", &format!("{head_ref}^{{commit}}")],
    )?;
    let is_shallow = git(root, &["rev-parse", "--is-shallow-repository"])
        .ok()
        .as_deref()
        == Some("true");
    let shallow_or_grafted =
        is_shallow || crate::core::entrypoint_integrity::ensure_ungrafted(root).is_err();

    let mut diverged_from_trusted = false;
    let mut trusted_inaccessible = false;
    let resolved_trusted = if let Some(trusted_ref) = trusted_commit {
        match git(
            root,
            &[
                "rev-parse",
                "--verify",
                &format!("{trusted_ref}^{{commit}}"),
            ],
        ) {
            Ok(trusted_sha) => {
                let ancestry = crate::core::entrypoint_integrity::history_git(
                    root,
                    &["merge-base", "--is-ancestor", &trusted_sha, &head_commit],
                );
                match ancestry.and_then(|o| o.status.code()) {
                    Some(0) => Some(trusted_sha),
                    Some(1) => {
                        diverged_from_trusted = true;
                        Some(trusted_sha)
                    }
                    _ => {
                        trusted_inaccessible = true;
                        Some(trusted_sha)
                    }
                }
            }
            Err(_) => {
                trusted_inaccessible = true;
                Some(trusted_ref.to_string())
            }
        }
    } else {
        None
    };

    let limit_arg = format!("-n{limit}");
    let commit_list = git(
        root,
        &[
            "rev-list",
            "--reverse",
            "--topo-order",
            &limit_arg,
            &head_commit,
        ],
    )?;

    let mut revisions = Vec::new();
    for commit in commit_list.lines().filter(|line| !line.is_empty()) {
        let tree = git(root, &["rev-parse", &format!("{commit}^{{tree}}")])?;
        let parent_line = git(root, &["rev-list", "--parents", "-n", "1", commit])?;
        let parents: Vec<String> = parent_line
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect();
        let parent_refs: Vec<&str> = parents.iter().map(String::as_str).collect();

        let journal_blob_oid = match journal_blob_oid_at(root, commit) {
            Ok(oid) => oid,
            Err(err) => {
                revisions.push(GovernanceHistoryNode {
                    commit: commit.to_string(),
                    parents,
                    tree,
                    journal_blob_oid: None,
                    journal_changed_from_parents: false,
                    status: GovernanceHistoryRevisionStatus::Invalid,
                    change_id: None,
                    checkpoint_ids: Vec::new(),
                    trailer_checkpoint_id: None,
                    material_changed_from_parents: false,
                    reason: err.to_string(),
                });
                continue;
            }
        };

        let mut parent_journal_oids = Vec::new();
        let mut parent_access_failed = false;
        for parent in &parents {
            match journal_blob_oid_at(root, parent) {
                Ok(oid) => parent_journal_oids.push(oid),
                Err(_) => parent_access_failed = true,
            }
        }
        let journal_changed_from_parents = if parents.is_empty() {
            journal_blob_oid.is_some()
        } else {
            parent_journal_oids
                .iter()
                .any(|p_oid| p_oid != &journal_blob_oid)
        };
        let material_changed_from_parents =
            commit_changes_material(root, commit, &parents).unwrap_or(false);

        if shallow_or_grafted || trusted_inaccessible || parent_access_failed {
            revisions.push(GovernanceHistoryNode {
                commit: commit.to_string(),
                parents,
                tree,
                journal_blob_oid,
                journal_changed_from_parents,
                status: GovernanceHistoryRevisionStatus::Inaccessible,
                change_id: None,
                checkpoint_ids: Vec::new(),
                trailer_checkpoint_id: None,
                material_changed_from_parents,
                reason: if shallow_or_grafted {
                    "Repository history is shallow or grafted; complete immutable lineage is inaccessible."
                        .to_string()
                } else {
                    "Referenced parent or trusted Git object is inaccessible.".to_string()
                },
            });
            continue;
        }

        if diverged_from_trusted {
            revisions.push(GovernanceHistoryNode {
                commit: commit.to_string(),
                parents,
                tree,
                journal_blob_oid,
                journal_changed_from_parents,
                status: GovernanceHistoryRevisionStatus::DivergedFromTrusted,
                change_id: None,
                checkpoint_ids: Vec::new(),
                trailer_checkpoint_id: None,
                material_changed_from_parents,
                reason: "Selected head diverged from caller-supplied trusted commit.".to_string(),
            });
            continue;
        }

        let Some(_blob_oid) = journal_blob_oid.as_ref() else {
            revisions.push(GovernanceHistoryNode {
                commit: commit.to_string(),
                parents,
                tree,
                journal_blob_oid: None,
                journal_changed_from_parents: false,
                status: GovernanceHistoryRevisionStatus::Absent,
                change_id: None,
                checkpoint_ids: Vec::new(),
                trailer_checkpoint_id: None,
                material_changed_from_parents,
                reason: "No .decapod/governance.json present at this commit.".to_string(),
            });
            continue;
        };

        let raw_text = match committed_record(root, commit) {
            Ok(Some(text)) => text,
            Ok(None) => {
                revisions.push(GovernanceHistoryNode {
                    commit: commit.to_string(),
                    parents,
                    tree,
                    journal_blob_oid,
                    journal_changed_from_parents,
                    status: GovernanceHistoryRevisionStatus::Absent,
                    change_id: None,
                    checkpoint_ids: Vec::new(),
                    trailer_checkpoint_id: None,
                    material_changed_from_parents,
                    reason: "No .decapod/governance.json present at this commit.".to_string(),
                });
                continue;
            }
            Err(fault) => {
                revisions.push(GovernanceHistoryNode {
                    commit: commit.to_string(),
                    parents,
                    tree,
                    journal_blob_oid,
                    journal_changed_from_parents,
                    status: GovernanceHistoryRevisionStatus::Inaccessible,
                    change_id: None,
                    checkpoint_ids: Vec::new(),
                    trailer_checkpoint_id: None,
                    material_changed_from_parents,
                    reason: fault.detail,
                });
                continue;
            }
        };

        let doc = match parse(raw_text.as_bytes()) {
            Ok(doc) => doc,
            Err(err) => {
                revisions.push(GovernanceHistoryNode {
                    commit: commit.to_string(),
                    parents,
                    tree,
                    journal_blob_oid,
                    journal_changed_from_parents,
                    status: GovernanceHistoryRevisionStatus::Invalid,
                    change_id: None,
                    checkpoint_ids: Vec::new(),
                    trailer_checkpoint_id: None,
                    material_changed_from_parents,
                    reason: err.to_string(),
                });
                continue;
            }
        };

        let change_id = doc.change.as_ref().map(|c| c.id.clone());
        let checkpoint_ids: Vec<String> = doc.checkpoints.iter().map(|c| c.id.clone()).collect();
        let body = git(
            root,
            &["show", "-s", "--no-show-signature", "--format=%B", commit],
        )
        .unwrap_or_default();
        let trailers = parse_commit_checkpoint_trailers(&body);
        let trailer_checkpoint_id = trailers.first().map(|t| t.checkpoint_id.clone());

        let mut prior_ids = BTreeSet::new();
        for parent in parents.iter().take(1) {
            if let Ok(Some(parent_text)) = committed_record(root, parent)
                && let Ok(prior_doc) = parse(parent_text.as_bytes())
                && prior_doc.change.as_ref().map(|c| c.id.as_str()) == change_id.as_deref()
            {
                for old in &prior_doc.checkpoints {
                    prior_ids.insert(old.id.clone());
                }
            }
        }

        let unchanged_transport = parents.len() == 1
            && git(root, &["rev-parse", &format!("{}^{{tree}}", parents[0])])
                .ok()
                .as_deref()
                == Some(tree.as_str());

        let (status, reason) = match material_digest(root, &doc, Some(commit)) {
            Ok(expected) => {
                let has_new_doc_checkpoint = doc.checkpoints.iter().any(|entry| {
                    entry.input_digest == expected
                        && (unchanged_transport || !prior_ids.contains(&entry.id))
                });
                let has_valid_trailer = doc
                    .change
                    .as_ref()
                    .and_then(|change| {
                        validate_commit_trailer(root, commit, &parent_refs, &doc, change, &expected)
                            .ok()
                    })
                    .flatten()
                    .is_some();
                if has_new_doc_checkpoint || has_valid_trailer {
                    (
                        GovernanceHistoryRevisionStatus::Verified,
                        if has_valid_trailer {
                            "Verified via commit Decapod-Checkpoint trailer bound to exact parent and material tree."
                                .to_string()
                        } else if unchanged_transport {
                            "Verified unchanged whole-tree transport commit.".to_string()
                        } else {
                            "Verified via new canonical checkpoint bound to exact material tree."
                                .to_string()
                        },
                    )
                } else if !journal_changed_from_parents && material_changed_from_parents {
                    (
                        GovernanceHistoryRevisionStatus::Unverified,
                        "Inherited unchanged .decapod/governance.json across a material change without a new checkpoint or valid commit trailer."
                            .to_string(),
                    )
                } else {
                    (
                        GovernanceHistoryRevisionStatus::Unverified,
                        "Canonical governance document lacks a new checkpoint matching this commit's material digest."
                            .to_string(),
                    )
                }
            }
            Err(err) => (
                GovernanceHistoryRevisionStatus::Inaccessible,
                err.to_string(),
            ),
        };

        revisions.push(GovernanceHistoryNode {
            commit: commit.to_string(),
            parents,
            tree,
            journal_blob_oid,
            journal_changed_from_parents,
            status,
            change_id,
            checkpoint_ids,
            trailer_checkpoint_id,
            material_changed_from_parents,
            reason,
        });
    }

    let digest_payload = serde_json::to_vec(&(
        "decapod.governance-history-replay.v1",
        &head_commit,
        &resolved_trusted,
        diverged_from_trusted,
        shallow_or_grafted,
        &revisions,
    ))
    .map_err(|e| invalid(e.to_string()))?;
    let digest = format!("sha256:{:x}", Sha256::digest(&digest_payload));

    Ok(GovernanceHistoryReplayReport {
        schema: "decapod.governance-history-replay.v1".to_string(),
        read_only: true,
        head_commit,
        trusted_commit: resolved_trusted,
        diverged_from_trusted,
        shallow_or_grafted,
        revisions,
        digest,
    })
}

/// Observe one material edit, without walking or authorizing the branch.
/// A fresh cumulative entry and the supported one-file trailer are separate carriers.
pub(crate) fn observed_edit_checkpoints(
    root: &Path,
    commit: &str,
    document: &GovernanceDocument,
    path: &str,
) -> Result<Vec<String>, DecapodError> {
    let Some(change) = document.change.as_ref() else {
        return Ok(Vec::new());
    };
    crate::core::entrypoint_integrity::ensure_ungrafted(root).map_err(invalid)?;
    let line = git(root, &["rev-list", "--parents", "-n", "1", commit])?;
    let parents: Vec<_> = line.split_whitespace().skip(1).collect();
    let failure = || invalid("Cannot verify one historical edit");
    let mut previous = BTreeSet::new();
    for parent in &parents {
        if let Some(text) = committed_record(root, parent).map_err(|_| failure())? {
            let prior = parse(text.as_bytes())?;
            if prior.change.as_ref().is_some_and(|c| c.id == change.id) {
                for old in prior.checkpoints {
                    if !document.checkpoints.contains(&old) {
                        return Err(failure());
                    }
                    previous.insert(old.id);
                }
            }
        }
    }
    let expected = material_digest(root, document, Some(commit))?;
    let mut matches: Vec<String> = document
        .checkpoints
        .iter()
        .filter(|cp| {
            !previous.contains(&cp.id)
                && cp.input_digest == expected
                && cp.proof_refs.iter().any(|p| p == path)
        })
        .map(|cp| cp.id.clone())
        .collect();
    if matches.is_empty()
        && let Some(cp) =
            validate_commit_trailer(root, commit, &parents, document, change, &expected)
                .map_err(|_| failure())?
    {
        matches.push(cp.id);
    }
    Ok(matches)
}
