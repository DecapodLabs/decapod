//! Documentation CLI for accessing embedded constitution.
//!
//! This module implements the `decapod docs` command family for querying
//! Decapod's embedded methodology documents.

use crate::core::{assets, docs, error};
use clap::Subcommand;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// CLI structure for `decapod docs` command
#[derive(clap::Args, Debug)]
pub struct DocsCli {
    #[clap(subcommand)]
    pub command: DocsCommand,
}

/// Document source selector for viewing constitution docs
#[derive(Debug, Clone, clap::ValueEnum)]
pub enum DocumentSource {
    /// Show only the embedded content (from the binary)
    Embedded,
    /// Show only the override content (from .decapod/OVERRIDE.md sections)
    Override,
    /// Show merged content (embedded base + project override appended)
    Merged,
}

/// Subcommands for the `decapod docs` CLI
#[derive(Subcommand, Debug)]
pub enum DocsCommand {
    /// List all embedded Decapod methodology documents.
    List,
    /// Display the content of a specific embedded document.
    Show {
        #[clap(value_parser)]
        path: String,
        /// Source to display: embedded (binary), override (.decapod), or merged (default)
        #[clap(long, short, value_enum, default_value = "merged")]
        source: DocumentSource,
    },
    /// Dump all embedded constitution for agentic ingestion.
    Ingest,
    /// Return scoped constitution fragments relevant to a concrete query.
    Search {
        /// Problem/query text to scope against constitution docs.
        #[clap(long)]
        query: String,
        /// Optional operation context (e.g. workspace.ensure, store.upsert).
        #[clap(long)]
        op: Option<String>,
        /// Optional touched paths (repeatable).
        #[clap(long = "path")]
        path: Vec<String>,
        /// Optional intent tags (repeatable).
        #[clap(long = "tag")]
        tag: Vec<String>,
        /// Max fragments to return.
        #[clap(long, default_value_t = 5)]
        limit: usize,
        /// Output format: text or json.
        #[clap(long, default_value = "text")]
        format: String,
    },
    /// Validate and cache OVERRIDE.md checksum.
    Override {
        /// Force re-cache even if unchanged
        #[clap(long, short)]
        force: bool,
    },
    /// Autogenerate/Sync documentation from code implementation.
    Build {
        /// Only update docs for specific files that were touched.
        #[clap(long, num_args(1..))]
        touched: Option<Vec<PathBuf>>,
    },
    /// Read embedded binary changelog (`changelog_reader`), surface deprecation/sunset/config notices, and optionally check crates.io for newer releases.
    Changelog {
        /// Show releases strictly newer than this semver (defaults to repository entrypoint release when detected).
        #[clap(long)]
        since: Option<String>,
        /// Maximum number of recent releases to display when `--since` is omitted or matched.
        #[clap(long, default_value_t = 5)]
        limit: usize,
        /// Check crates.io for a newer published Decapod release (read-only metadata; fails gracefully offline).
        #[clap(long)]
        check_update: bool,
        /// Output format: text or json.
        #[clap(long, default_value = "text")]
        format: String,
    },
}

#[derive(Debug, Default)]
pub struct DocsRunResult {
    pub ingested_core_constitution: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverrideChecksumStatus {
    MissingOverride,
    UnmarkedInactive,
    Cached,
    Updated,
    Unchanged,
}

pub fn sync_override_checksum(
    repo_root: &Path,
    force: bool,
    dry_run: bool,
) -> Result<OverrideChecksumStatus, error::DecapodError> {
    let override_path = repo_root.join(".decapod").join("OVERRIDE.md");

    if !override_path.exists() {
        return Ok(OverrideChecksumStatus::MissingOverride);
    }

    let raw_content =
        std::fs::read_to_string(&override_path).map_err(error::DecapodError::IoError)?;
    if assets::is_unmarked_override_content(&raw_content) {
        // Authored text without the generated boundary marker is preserved
        // verbatim and reported distinctly as inactive without caching success (#2832).
        return Ok(OverrideChecksumStatus::UnmarkedInactive);
    }

    // Validate override directive syntax and authority chain BEFORE refreshing
    // or confirming any cached checksum state, even with --force or cache hit (#2832).
    assets::validate_override_structure(repo_root)?;

    let current_checksum = calculate_sha256(&override_path)?;
    if force {
        if !dry_run {
            cache_checksum(repo_root, &current_checksum)?;
        }
        return Ok(OverrideChecksumStatus::Cached);
    }

    match get_cached_checksum(repo_root) {
        Some(cached_checksum) if cached_checksum == current_checksum => {
            Ok(OverrideChecksumStatus::Unchanged)
        }
        Some(_) => {
            if !dry_run {
                cache_checksum(repo_root, &current_checksum)?;
            }
            Ok(OverrideChecksumStatus::Updated)
        }
        None => {
            if !dry_run {
                cache_checksum(repo_root, &current_checksum)?;
            }
            Ok(OverrideChecksumStatus::Cached)
        }
    }
}

pub fn run_docs_cli(cli: DocsCli) -> Result<DocsRunResult, error::DecapodError> {
    match cli.command {
        DocsCommand::List => {
            let all_docs = assets::list_docs();
            let docs: Vec<_> = all_docs
                .into_iter()
                .filter(|d| d.starts_with("docs/agent/"))
                .collect();

            if !docs.is_empty() {
                println!("Decapod Agent Documentation:");
                for doc in docs {
                    println!("- embedded/{doc}");
                }
            } else {
                println!("No agent documentation found.");
            }
            Ok(DocsRunResult::default())
        }
        DocsCommand::Show { path, source } => {
            let normalized_path = normalize_agent_doc_path(&path);

            if !normalized_path.starts_with("docs/agent/") {
                return Err(error::DecapodError::ValidationError(format!(
                    "Access denied: 'decapod docs' is restricted to 'docs/agent/' paths. Use 'decapod constitution' for other sections. Invalid path: {path}"
                )));
            }

            // It's a direct document, not a constitution section
            let content = match source {
                DocumentSource::Embedded => assets::get_embedded_doc(&normalized_path),
                DocumentSource::Override => {
                    let current_dir =
                        std::env::current_dir().map_err(error::DecapodError::IoError)?;
                    let repo_root = find_repo_root(&current_dir)?;
                    assets::get_override_doc(&repo_root, &normalized_path)
                }
                DocumentSource::Merged => {
                    let current_dir =
                        std::env::current_dir().map_err(error::DecapodError::IoError)?;
                    let repo_root = find_repo_root(&current_dir)?;
                    assets::get_merged_doc(&repo_root, &normalized_path)
                }
            };

            match content {
                Some(content) => {
                    println!("{content}");
                    Ok(DocsRunResult::default())
                }
                None => Err(error::DecapodError::NotFound(format!(
                    "Document not found: {path}"
                ))),
            }
        }
        DocsCommand::Build { touched } => {
            build_docs(touched.unwrap_or_default())?;
            Ok(DocsRunResult::default())
        }
        DocsCommand::Changelog {
            since,
            limit,
            check_update: _,
            format,
        } => {
            run_changelog_cli(since.as_deref(), limit, &format, "skipped", None)?;
            Ok(DocsRunResult::default())
        }

        DocsCommand::Ingest => {
            let docs = assets::list_docs();
            // Determine repo root for override merging
            let current_dir = std::env::current_dir().map_err(error::DecapodError::IoError)?;
            let repo_root = find_repo_root(&current_dir)?;
            let mut ingested_core_constitution = false;

            // Always ingest the embedded Kernel Minimum Orientation first so
            // kernel-only projects satisfy orientation awareness offline with zero plugins (#2767).
            if let Some(orientation) =
                assets::get_merged_doc(&repo_root, assets::KERNEL_ORIENTATION_ID)
            {
                ingested_core_constitution = true;
                println!(
                    "--- BEGIN embedded/kernel_orientation#{} (version={} sha256={}) ---",
                    assets::KERNEL_ORIENTATION_ID,
                    assets::kernel_orientation_version(),
                    assets::kernel_orientation_sha256(),
                );
                println!("{orientation}");
                println!(
                    "--- END embedded/kernel_orientation#{} ---",
                    assets::KERNEL_ORIENTATION_ID
                );
            }

            for doc_path in docs {
                if !doc_path.starts_with("docs/agent/") {
                    continue;
                }

                // Convert embedded path to relative path for override merging
                let relative_path = doc_path.strip_prefix("embedded/").unwrap_or(&doc_path);
                if relative_path.starts_with("core/") {
                    ingested_core_constitution = true;
                }

                if let Some(content) = assets::get_merged_doc(&repo_root, relative_path) {
                    println!("--- BEGIN embedded/constitution.json#{doc_path} ---");
                    println!("{content}");
                    println!("--- END embedded/constitution.json#{doc_path} ---");
                }
            }
            Ok(DocsRunResult {
                ingested_core_constitution,
            })
        }
        DocsCommand::Search {
            query,
            op,
            path,
            tag,
            limit,
            format,
        } => {
            let current_dir = std::env::current_dir().map_err(error::DecapodError::IoError)?;
            let repo_root = find_repo_root(&current_dir)?;
            assets::validate_override_structure(&repo_root)?;
            let context = docs::resolve_scoped_context(
                &repo_root,
                Some(&query),
                op.as_deref(),
                &path,
                &tag,
                limit,
                Some("docs/agent"),
            );

            // Filter for only docs/agent/
            let fragments = context.fragments;

            if format.eq_ignore_ascii_case("json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "query": query,
                        "op": op,
                        "paths": path,
                        "tags": tag,
                        "fragments": fragments,
                        "selection": context.selection,
                    }))
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!("Scoped agent documentation context:");
                if fragments.is_empty() {
                    println!("No matching agent documentation found.");
                }
                for (idx, fragment) in fragments.iter().enumerate() {
                    println!("\n{}. {} ({})", idx + 1, fragment.title, fragment.r#ref);
                    println!("{}", fragment.excerpt);
                }
            }
            Ok(DocsRunResult::default())
        }
        DocsCommand::Override { force } => {
            let current_dir = std::env::current_dir().map_err(error::DecapodError::IoError)?;
            let repo_root = find_repo_root(&current_dir)?;
            let override_path = repo_root.join(".decapod").join("OVERRIDE.md");
            match sync_override_checksum(&repo_root, force, false)? {
                OverrideChecksumStatus::MissingOverride => {
                    println!("ℹ No OVERRIDE.md found at {}", override_path.display());
                    println!("  Run `decapod init` to create one.");
                }
                OverrideChecksumStatus::UnmarkedInactive => {
                    println!(
                        "⚠ {} contains authored text without the boundary marker (`{}`)",
                        override_path.display(),
                        assets::OVERRIDE_BOUNDARY_MARKER
                    );
                    println!(
                        "  Status: inactive (0 active directives; authored bytes preserved without modification)."
                    );
                    println!(
                        "  Proposed migration: add `<!-- {} -->` above any `### <directive/ID>` sections you intend to activate, then re-run `decapod docs override`.",
                        assets::OVERRIDE_BOUNDARY_MARKER
                    );
                }
                OverrideChecksumStatus::Cached => {
                    println!("✓ OVERRIDE.md checksum cached");
                }
                OverrideChecksumStatus::Updated => {
                    println!("📝 OVERRIDE.md checksum refreshed");
                }
                OverrideChecksumStatus::Unchanged => {
                    println!("✓ OVERRIDE.md unchanged");
                }
            }

            Ok(DocsRunResult::default())
        }
    }
}

fn normalize_agent_doc_path(path: &str) -> String {
    let path = path.strip_prefix("embedded/").unwrap_or(path);
    if path.starts_with("docs/agent/") {
        return path.to_string();
    }

    let short_name = path.strip_suffix(".md").unwrap_or(path);
    if !short_name.contains('/') {
        return format!("docs/agent/{short_name}.md");
    }

    path.to_string()
}

/// Helper function to find the .decapod repo root
/// (This is a simplified version; a real implementation might be more robust)
fn find_repo_root(start_dir: &Path) -> Result<PathBuf, error::DecapodError> {
    // Check for developer override first
    let override_root = std::env::var("DECAPOD_DEV_OVERRIDE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| start_dir.to_path_buf());

    let mut current_dir = override_root;
    loop {
        if current_dir.join(".decapod").exists() {
            return Ok(current_dir);
        }
        if !current_dir.pop() {
            return Err(error::DecapodError::NotFound(
                "'.decapod' directory not found in current or parent directories.".to_string(),
            ));
        }
    }
}

/// Calculate SHA256 checksum of a file
use clap::CommandFactory;
use std::io::Write;

/// Shared by the generated command contracts and their regression tests.
pub fn readiness_contract() -> &'static str {
    r#"- **Subject:** The exact current work branch, its accepted target tip, source and governance material, reviewed CI/release definitions, toolchain and applicable complete check matrix.
- **Outcome:** Exit 0 only after all required evidence passes. Missing, empty, stale, running, skipped-required or failed proof returns nonzero. Any relevant branch or target change invalidates earlier success.
- **Publication loop:** Work branch pushes and iteration are allowed before preflight. Hold PR creation (including a draft) until intent is converged, the branch is mergeable into the accepted target, and full validation succeeds against the exact current candidate and accepted target. Follow the validation report's actionable instructions, repair reported root causes on the work branch, and rerun exact-candidate validation until it succeeds; never bypass a reported gate or fabricate evidence. `workspace publish` combines branch push and PR creation, so it remains held at this readiness boundary; earlier standalone branch pushes are allowed. RPC `validate.run` enforces the same validation contract.
- **CI context:** Inside GitHub Actions (`GITHUB_ACTIONS=true`) or Buildkite (`BUILDKITE=true`), public CLI/alias/RPC validation executes the real bounded local gates and ignores remote preflight configuration. It reports `scope=ci_local` and `publication_ready=false`, never writes a full-readiness receipt or waits for its own suite, and rejects snapshot transport arguments. Provider environment flags alone cannot authorize publication: the publisher independently invokes the complete workbranch readiness boundary.
- **Prerequisites:** Once source and required governance material are ready, checkpoint and commit the candidate, then run plain `decapod validate`. Validation owns configured build prerequisites and tests; do not run a separate manual build or shadow preflight. `decapod govern project-check` runs bounded project/governance prerequisites for bootstrap and finite native/CI recipe execution. Its partial success never grants publication readiness. Complete workbranch validation runs outside CI and aggregates actual source checks without recursion.
- **Providers:** `proof.validation_buildkite_preflights = false` selects native execution; true selects remote execution on the current Decapod workspace branch. The `decapod.pr-readiness.v1` profile retains the complete finite source-CI contract on either route. Consumer `repo.pr-readiness.v1` instead proves explicitly reviewed required local commands with `scope=repository_local_readiness`; it cannot select Buildkite or attest hosted CI, release or deployment execution. Explicitly accepted `canonical_local_target = true` on the canonical local branch selects `scope=repository_local_git_readiness` with forge `publication_ready=false`; candidate-only activation and cloud/strict-profile fallback are rejected. Missing capabilities and unknown or unreconciled contracts fail explicitly.
- **Automatic provider execution:** With Buildkite validation enabled outside CI, `validate` pushes or reuses the exact current workspace branch commit, waits for every required imported Buildkite workflow, collects authenticated execution artifacts once, and rechecks the candidate, accepted target and provider attempt identities before returning success. The required project checks execute on Buildkite; this route neither runs a duplicate local prerequisite suite nor requires a fresh local validation receipt before submission. It uses already configured official Git access, repository check URLs only to locate Buildkite runs, and the reviewed Buildkite reader; missing tools, access denial, timeout, cancellation, failed jobs or incomplete custody return nonzero. It never installs credentials or falls back after an authorization failure.
- **Host handoff:** `validate --snapshot-prepare` prepares private metadata for the existing workspace branch and returns nonzero while proof is pending. An authorized host may push only the same exact candidate commit to that branch. `validate --snapshot-resume <HANDOFF> --snapshot-adopt <H>` independently verifies the unchanged source/tree/target and the exact remote branch tip; it cannot accept a different commit or a temporary branch. If a host object API changes commit identity, first checkpoint and review that real source identity before preparing a new handoff. Never edit a handoff to assert success. `validate --snapshot-resume <HANDOFF>` independently verifies Buildkite identities, raw artifact digests and execution evidence. No per-run branch or synthetic commit is created, and validation cleanup never deletes the workspace branch. Existing GitHub workflows may run independently; GitHub workflow results and artifacts never satisfy or block this Buildkite validation profile. This is not a compatibility claim for a separate `bk preflight` command.
- **Boundaries:** Validation may perform the authorized non-forced push of its existing workspace branch. It does not open a PR, create a release/tag, upload a package/image or deploy. Remote CI submission needs existing authorized access and remains subject to external-action policy. The core source-PR profile requires actual compile, test and build execution. Release-only packaging is outside this profile and has no packaging-assurance claim; publish/deploy dispositions describe simulation only, never actual delivery.
- **Todo-scoped `/tmp` cleanup:** Once validation passes and PR creation completes (`decapod workspace publish` or post-validation PR creation), flush ONLY the current todo's `/tmp` build and scratch directories (such as `/tmp/decapod_validate/<task-id>` and any todo-scoped `CARGO_TARGET_DIR` under `/tmp`). Never perform wildcard or root-level deletion of `/tmp`, never delete another concurrent agent's or sibling todo's `/tmp` path, and never remove shared `/tmp/decapod` controller sockets/state or active sibling directories.
- **Recovery:** Do not ask again before an already-authorized configured validation push or a supported, safely replayable retry to the same repository and workspace branch. Recheck the exact source and accepted target; stop on explicit cancellation, access or authorization denial, or a change that requires new authority. Follow the validation report's actionable recovery instructions, preserve blockers requiring human input, repair root causes or missing proof, and rerun against the exact candidate. For supported remote source-CI contracts, validation uses the accepted target’s independently verified executor to build and test the candidate, even when candidate helper bytes change. The controller keeps the required graph and final verdict; candidate output cannot authorize itself. `CONTROLLER_CONTRACT_UNSUPPORTED` identifies an unsupported carrier, protocol or accepted executor. Rerunning the same controller, repinning configuration or running a manual build cannot resolve that blocker; use an independently supported controller for this exact contract, and preserve the blocker if none is available. No automatic controller replacement is performed. Do not mark unexecuted checks green, weaken the required profile to pass, or replace unavailable provider evidence with a local receipt."#
}

pub fn todo_handoff_contract() -> &'static str {
    r#"## `todo handoff`: caller and ownership recovery

The acting caller is captured from the active `DECAPOD_AGENT_ID` request before
broker execution. `--from` is an optional expected-current-owner precondition;
it never selects the actor or supplies that owner's trust. `--to` selects only
the receiver. Ordinary owner handoff can omit `--from`. A missing caller is a
`HANDOFF_CALLER_MISSING` error rather than an assumed `unknown` owner.

`govern policy eval --command todo.handoff --path <task-id>` reports the same
handoff zone as mutation: verified trust and explicit approval by default,
subject to the existing operator policy. Output also states the stronger
cross-owner recovery conditions. Dependency and lease gates remain. Logical source overlap is advisory; named shared-resource reservations still exclude.

Only the AI agent/harness interfaces with and executes Decapod after setup;
the only Decapod command a user executes is `decapod init`. Humans provide
intent and approval through the agent/harness, not through operator CLI sessions.
When a recorded owner is unavailable or incorrect, the authorized agent/harness:

1. Inspects `todo get --id <task-id>` and preserves its owner and history.
2. Evaluates `govern policy eval --command todo.handoff --path <task-id>` under
   its established request identity and presents the exact source owner,
   intended receiver and reason to the human for a decision.
3. After receiving the required explicit human approval, executes the diagnostic's
   exact approval command with a bounded lifetime, recording the approving
   decision separately from the executing caller. It must not manufacture approval.
   A command-wide or different-task approval cannot authorize recovery.
4. Under the same established authorized caller identity, executes
   `todo handoff --id <task-id> --from <recorded-owner> --to <intended-receiver>
   --summary <reason>` and reports the audited result.

The actual caller must already satisfy the existing trust and ownership policy.
An authorized harness may use its already established local operator role; a
verified agent may recover under its own identity with the same exact approval.
Neither may select a stronger role, promote its own trust, or impersonate the
old owner merely to pass a denied gate. Missing authority remains a blocker to
resolve through the authorized harness, not a request for a human CLI command.
The reserved `operator`, `cli` and `decapod`
roles retain the existing local cooperative policy semantics; environment labels
are not OS authentication, credentials, or proof against a hostile local process.
No agent trust row is promoted by recovery.

Cross-owner recovery requires a live approval bound to task, current owner, lease
generation and receiver, with at most 24 hours remaining, even when a
broader operator policy suppresses ordinary handoff prompts. Successful recovery
consumes its exact approval records in the same transaction as the ownership
change. Failed preconditions preserve both custody and approval. The event and
result record the actual actor, previous owner, receiver, recovery flag and
consumed approval IDs. Repeating a transfer requires fresh authority; a stale
`--from` fails rather than silently transferring changed custody. This operation
never marks task work verified or waives proof gates.

Recovery is discoverable in the failed invocation itself, not only in this
reference: handoff validation errors retain their original reason and append
`HANDOFF_RECOVERY:` with a `decapod.todo.handoff-recovery.v1` JSON diagnostic;
non-success handoff JSON results include that diagnostic in `recovery`. It names
the task, actual caller, expected owner and receiver, and supplies bounded
`inspect_argv` and `evaluate_argv` arrays to the invoking agent/harness. Its
`next_action` requires inspection before retry (reconciliation can fail after a
committed transfer), established caller authority, and human decision through
conversation when required. It never returns a self-authorizing approval step."#
}

fn claim_scope_contract() -> &'static str {
    r#"## Explicit claim file scopes

Agents can create a todo with `--scope 'paths:["src/a.rs","tests/a.rs"]'`
and `--dir <repository-directory>`. This declares the intended literal file or
directory footprint; it is coordination metadata, not proof of actual edits or
an OS write sandbox. The existing task journal and transfer carry the scope.
Use 1–256 bounded ASCII relative paths; traversal, absolute paths, glob syntax and
existing symlink traversal are rejected. Disjoint explicit footprints avoid the
old repository-root path conflict. Equal paths and parent/child paths report integration risk; they do not exclude independently owned tasks.
Explicit footprint comparison conservatively folds ASCII case on every platform
to prevent case-only aliases on case-insensitive filesystems. Unicode paths are
unsupported; retain a conservative directory claim instead. Case-only distinct
Linux files may therefore report an advisory alias risk.
A legacy or malformed scope retains a conservative directory footprint for diagnostics. Existing
broad claims must be resolved rather than silently narrowed by another caller.
Categories remain routing metadata. Dependency, lease, approval and explicit resource-custody gates remain independent.
File scopes do not create verified isolated-worktree custody or waive shared
resource exclusion. Work-claim projections and fleet overlap diagnostics use
the same footprint. Different explicit scopes are not fuzzy-merged as duplicate
todos even when their titles are similar. This is not a trust-grant API: shared
claims retain their existing verified-trust requirement. Humans provide intent
through the agent; the only human-executed Decapod command remains init.

Checkout authoring admission (`workspace.authoring.bind` / `workspace.authoring.release`)
maintains a 1-to-1 invariant between live registered Git worktrees and active task
leases (`authoring_bindings(worktree_id)` primary key plus unique `task_id` index):
one checkout binds at most one active task (`AUTHORING_CHECKOUT_OCCUPIED`), and one
active task lease binds at most one live worktree (`AUTHORING_TASK_ALREADY_BOUND`),
while deleted/unregistered worktrees are replaced atomically on retry (`replaced_missing_worktree`).
Same-owner `todo renew` advances an already-admitted binding's `lease_generation`
in-transaction (`authoring.renew`), whereas `yield`, `release`, `reclaim`, `handoff`,
`done`, `archive`, and `workspace prune` retire bindings and emit `authoring.release`.
Explicit `--scope 'resource:<name>'` reservations do not claim repository source
paths; they exclude conflicting resource claims (`predicate=resource_reservation`)
and gate shared mutations (`release lineage-sync` on `resource:release`; `workspace publish`
on `resource:integration` / `resource:integration:<base_branch>`) with `SHARED_RESOURCE_OCCUPIED`
while leaving isolated worktree authoring and local validation unblocked.

`infer orientation`, branch governance seeding (`trajectory.repo_scope` and custody
`intent.constraints`), and `govern trajectory {init,record}` parse explicit `paths:[...]`
JSON arrays through `fleet_coord::declared_paths` rather than splitting on commas.
Already-generated fragmented projections in `.decapod/governance.json` can be repaired
with `decapod govern trajectory reconcile-scope [--task-id <id>] [--run-id <id>]`,
which requires the prior journal to be archived in Git (`SCOPE_RECONCILIATION_ARCHIVE_REQUIRED`),
rejects ambiguous task or scope matches (`SCOPE_RECONCILIATION_AMBIGUOUS`), preserves
original intent, custody events, checks, and checkpoints, resets plan approval to `DRAFT`,
and is idempotent once canonical.

- `decapod workspace gc [--dry-run] [--apply] [--before YYYY-MM-DD] [--json] [--legacy-plan] [--include-scratch] [--force]`: Unified daemonless post-merge workspace and execution-scratch garbage collector (#2034). Defaults to dry-run unless `--apply` is specified. Verifies merge ancestry/patch-equivalence or authenticated PR merge evidence, Cloud custody resolution (fail-closed when unresolved/offline), directory identity `(dev, ino, birth/xattr)` under flock, and full uniqueness preservation (dirty state, hidden index flags `ls-files -v`, submodules, stashes, extra local refs/tags, reflog-only unique commits, ignored non-reproducible assets). `--force` never bypasses identity, ownership, custody, Cloud unresolved state, or unique unpublished work.
- `decapod workspace storage [--json]`: Reports physical byte accounting (`blocks * 512`, hardlink-deduplicated by `(st_dev, st_ino)`, never following symlinks), apparent vs physical vs shared/COW bytes, storage amplification ratio, and #2035 category attribution (`git_packs`, `tracked_checkout`, `reproducible_build_outputs`, `ignored_nonreproducible`, `model_assets`, `evidence`, `decapod_state`, `shared_caches`, `container_runtime`).
- RPC ops `workspace.gc` and `workspace.storage` expose the same contracts structurally."#
}

pub fn readiness_config_contract() -> &'static str {
    r#"## Required proof and execution provider

`[proof].validation_buildkite_preflights` is a boolean, default false. False runs
the native readiness backend; it does not disable compile, test or CI proof.
True pushes or reuses the exact current Decapod workspace branch commit, waits
for its real required Buildkite checks, and downloads verified execution evidence.
The eventual PR uses that same branch; validation creates no temporary branches. It does not run or collect GitHub Actions; normal
PR workflows on that service remain independent.
`[proof.required_profile]` selects the reviewed repository contract. The Decapod
profile binds its finite source-CI contract; `repo.pr-readiness.v1` binds the
explicit local-proof contract below without hosted-CI or release assurance.
A missing, unknown or changed contract fails readiness; an empty
`commands` list cannot prove completion. Init and initial agent execution
reconcile existing repository contracts, preserve user-authored choices, and
report missing or conflicting obligations for repair. Successful init is not
successful validation. Existing repositories must reconcile their contract and
provide the required capabilities before validate can authorize publication.
A declaration matching the current inventory does not override the controller's
compiled workflow/helper contract. For supported remote source-CI contracts, validation uses the accepted target’s independently verified executor to build and test the candidate, even when candidate helper bytes change. The controller keeps the required graph and final verdict; candidate output cannot authorize itself. `CONTROLLER_CONTRACT_UNSUPPORTED` identifies an unsupported carrier, protocol or accepted executor. Rerunning the same controller, repinning configuration or running a manual build cannot resolve that blocker; use an independently supported controller for this exact contract, and preserve the blocker if none is available. No automatic controller replacement is performed."#
}

pub fn specs_refresh_contract() -> &'static str {
    r#"## Living-spec refresh surfaces

- **RPC:** `decapod rpc --op specs.refresh` refreshes supported spec fingerprints,
  attestations, overlays, generated boundaries and the manifest.
- **Validation flag:** `decapod validate --refresh-specs` requests the same
  supported refresh while running validation. Validation remains authoritative;
  this flag does not make unrelated gates pass.
- **Preconditions:** Use an active session and the claimed, isolated workspace.
  Review and author the material living-spec prose before refreshing it.
- **Authored scope:** Living specs describe the configured project from purpose
  to architecture to implementation depth. Lead with the whole product, then
  explain components and source-grounded behavior. A narrow task updates the
  relevant part without replacing project-wide identity. Cite repository paths
  and symbols; distinguish implemented behavior, plans, assumptions, and gaps.
  Templates and capability declarations are obligations, not runtime evidence.
- **Boundary:** Refresh does not rewrite authored intent or architecture and
  cannot substitute for the required material spec change. It does not approve
  a plan or mark a todo complete.
- **Recovery:** There is no top-level `decapod specs.refresh` command. Use one of
  the two invocations above, inspect the refreshed files, and rerun validation."#
}

/// Render the trajectory input contract from the existing artifact schema.
/// `docs build` and its regression tests share this renderer; enum values are
/// never independently maintained in the documentation generator.
pub fn trajectory_record_contract() -> Result<String, error::DecapodError> {
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../assets/schemas/trajectory.schema.json"
    ))
    .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?;
    let loop_schema = &schema["$defs"]["loop"];
    let properties = loop_schema["properties"].as_object().ok_or_else(|| {
        error::DecapodError::ValidationError(
            "trajectory schema is missing loop properties".to_string(),
        )
    })?;
    let mut contract = String::from(
        "### `decapod govern trajectory record`\n\n\
         - **Preconditions:** Use an active session and initialize the run with `decapod govern trajectory init --run-id <run-id> --original-intent \"...\" --derived-intent \"...\"`.\n\
         - **Inputs:** Repeat `--loop-json '<object>'` for typed loop attempts and `--check \"name=status\"` for named check results. Each loop input is one JSON object, not an array.\n\
         - **Schema:** The tables and required fields below are generated by `decapod docs build` from [trajectory.schema.json](../../assets/schemas/trajectory.schema.json), `$defs.loop` and `$defs.check`. They are embedded in `decapod docs ingest` and `decapod docs show command-contracts --source embedded`.\n",
    );
    contract.push_str(&format!(
        "- **Required loop fields:** {}.\n\n",
        schema_code_list(&loop_schema["required"])?
    ));
    contract.push_str("| Input | Canonical values |\n| --- | --- |\n");
    for (field, definition) in properties {
        if let Some(values) = definition.get("enum") {
            contract.push_str(&format!("| `{field}` | {} |\n", schema_code_list(values)?));
        }
    }
    contract.push_str(&format!(
        "| `--check status` | {} |\n\n",
        schema_code_list(&schema["$defs"]["check"]["properties"]["status"]["enum"])?
    ));
    contract.push_str(
        "- **Exact JSON values:** Loop enum strings are case-sensitive. In particular, `grader_result` uses `pass` / `fail`, while loop `status` uses `passed` / `failed`. Arbitrary trigger descriptions are not enum values.\n\
         - **Check aliases:** The check parser additionally accepts `pass` as `passed` and `fail` as `failed`, ignoring status case and surrounding whitespace. Check names must be non-empty. `no_checks_run` is a computed proof status, not an accepted check input.\n\
         - **Identity and attempts:** Non-empty `intent_id`, `trajectory_id`, and `loop_id` are required. `trajectory_id` must equal `--run-id`; `intent_id` must match the initialized intent (by default `intent:<run-id>`). Attempts for each `loop_id` start at 1 and remain contiguous, without duplicates.\n\
         - **Verification evidence:** A verification loop with `grader_result: \"pass\"` requires at least one `proof_refs` entry, and every entry must be non-empty; `grader_result: \"fail\"` requires non-empty `feedback`. Feedback on every loop is limited to 2048 bytes. A passing enum value is not evidence by itself.\n\
         - **Optional loop fields:** `parent_loop_id`, `tool_calls`, `observations`, `feedback`, `proof_refs`, and `custody_event_id`. Event and improvement loops record evidence; a mutation proposal does not apply a change.\n\
         - **Example:** See [the minimal trajectory record](payload-examples.md#trajectory-record) for an initialized run and an unverified inspection.\n",
    );
    Ok(contract)
}

fn schema_code_list(values: &serde_json::Value) -> Result<String, error::DecapodError> {
    let values: Vec<String> = serde_json::from_value(values.clone()).map_err(|error| {
        error::DecapodError::ValidationError(format!(
            "trajectory contract expects a schema string array: {error}"
        ))
    })?;
    Ok(values
        .iter()
        .map(|value| format!("`{value}`"))
        .collect::<Vec<_>>()
        .join(", "))
}

/// Retain historical completion guidance in generated command contracts.
fn historical_validation_contract() -> &'static str {
    r#"## Historical validation and task completion

- **Inspect:** `decapod qa verify commit <full-candidate-sha>` reads the canonical
  local full-validation history without session, migration or workspace mutation.
  Historical inspection never grants publication readiness.
- **Complete:** `decapod todo done <task-id> --validated --commit <full-candidate-sha>`
  completes the original task from its own recorded full proof after verifiable
  integration. The original task contract and supported ownership lineage must
  remain intact. The normal session, dependency and atomic revision checks apply.
- **Repair:** The same command can repair a done-but-unverified task without
  reopening it or changing its completion timestamp. It does not require another
  pending PR, a different task's admitted workspace or a fresh validation child.
- **Evidence:** Full proof is stored outside the validated candidate and indexed
  by its complete immutable SHA. `.decapod/governance.json` retains its legacy
  prerequisite validation section; that section alone is insufficient.
- **Limits:** Missing historical full proof cannot be reconstructed from a green
  PR badge. A new candidate or task change requires fresh proof. Historical
  completion permission never satisfies `workspace publish`. Cloud-backed
  historical lookup/completion is unsupported; ordinary cloud validation is
  unchanged.
- **Integration boundary:** This version observes public GitHub accepted branches
  over HTTPS. Fetch missing accepted Git objects through the normal governed VCS
  path before retrying. Private-repository integration is unsupported. Ordinary
  merge/fast-forward ancestry is sufficient; squash/rebase requires an exact
  complete candidate tree in the bounded accepted history. New lease generations
  and additional task-specific proof gates cannot inherit the old result."#
}

fn build_docs(touched: Vec<PathBuf>) -> Result<(), error::DecapodError> {
    let current_dir = std::env::current_dir().map_err(error::DecapodError::IoError)?;
    let repo_root = find_repo_root(&current_dir)?;

    let contracts_path = repo_root.join("docs/agent/command-contracts.md");
    let _schema_path = repo_root.join("docs/agent/config-schema.md");

    // Only update if relevant files are touched, or if touched is empty (full build)
    let update_contracts = touched.is_empty()
        || touched.iter().any(|p| {
            let p_str = p.to_string_lossy();
            p_str.contains("src/decapod/cli.rs")
                || p_str.contains("src/decapod/core/docs_cli.rs")
                || p_str.contains("assets/schemas/trajectory.schema.json")
        });

    let update_schema = touched.is_empty()
        || touched.iter().any(|p| {
            let p_str = p.to_string_lossy();
            p_str.contains("src/decapod/cli.rs")
        });

    if update_contracts {
        println!("Updating docs/agent/command-contracts.md...");
        let mut file = std::fs::File::create(&contracts_path)?;
        writeln!(file, "# Command Contracts\n")?;
        writeln!(
            file,
            "This document defines the normative operational contracts for the Decapod CLI.\n"
        )?;

        let cmd = crate::cli::Cli::command();
        for sub in cmd.get_subcommands() {
            if sub.is_hide_set() {
                continue;
            }
            let name = sub.get_name();
            if name == "decide" {
                continue;
            }
            let about = sub.get_about().map(|a| a.to_string()).unwrap_or_default();

            writeln!(file, "## `decapod {name}`")?;
            writeln!(file, "- **Intent:** {about}")?;

            // Extract more info if it's a known core command
            match name {
                "govern" => {
                    writeln!(file, "\n{}", plan_revision_contract())?;
                    writeln!(file, "\n{}", trajectory_record_contract()?)?;
                }
                "docs" => {
                    writeln!(
                        file,
                        "- **Restriction:** Only handles documents under `docs/agent/`."
                    )?;
                }
                "todo" => {
                    writeln!(
                        file,
                        "- **Preconditions:** Agent must have an active session."
                    )?;
                    writeln!(file, "- **State Transition:** Managed via `todo.db`.")?;
                }
                "workspace" => {
                    writeln!(file, "- **Preconditions:** Task must be claimed.")?;
                    writeln!(
                        file,
                        "- **State Transition:** Creates git worktrees/containers."
                    )?;
                    writeln!(
                        file,
                        "- **Publication:** Publication is a governed transition and remains blocked while required validation or evidence is unsatisfied."
                    )?;
                    writeln!(
                        file,
                        "- **Scratch cleanup:** When PR creation succeeds (`workspace publish`), flush ONLY that todo's `/tmp` build and scratch directories (such as `/tmp/decapod_validate/<task-id>` and any todo-scoped `CARGO_TARGET_DIR` under `/tmp`). Never perform wildcard or root-level deletion of `/tmp`, never delete another concurrent agent's or sibling todo's `/tmp` path, and never remove shared `/tmp/decapod` controller sockets/state or active sibling directories."
                    )?;
                    writeln!(
                        file,
                        r#"
### Workspace diagnosis

`decapod workspace diagnose [--json] [--format text|json] [--offline] [--pr <number>] [--operation <name>]`
(also reachable as `decapod workspace effective-state --format json`) reads
checkout and custody state, accepted policy, candidate config and override
proposals, artifact freshness, top-level `dirty_files`, ordered `next_actions`,
and historical proof. Optional GitHub readback observes the exact PR head and
required forge checks. For a requested PR, `target_pr.merge_observation` reports
`open`, `closed_unmerged`, `observed_merged` with the forge's merge commit, or
`unavailable`. Two compatible reads must agree on the repository, PR identity,
head, base, and merge outcome. `matches_workspace_candidate` describes whether
that observation matches the unchanged checkout and configured target branch.
Reopen the diagnosis after an interrupted merge request to inspect the same PR.
Current validation and delegated authority remain independent of historical
merge evidence. `--offline` skips remote reads. Credentials appear as
capability status. Diagnosis does not acquire sessions or repair files.

JSON uses `decapod.workspace-diagnostic.v1`. Exit 0 means the selected local
operation has no observed blocker. Exit 1 means blockers remain, 2 means
candidate config is invalid, and 3 means the default publication diagnosis
lacks verified remote evidence. Use the ordered next actions to recover.
Live validation and readback remain owned by `workspace publish`.

### Workspace publication modes and dry-run planning

`decapod workspace publish [--pr <number>] [--branch <name>] [--mode full|governance-only] [--dry-run]`
supports explicit target-PR reuse (`--pr`), same-branch assertion (`--branch`),
governance-only artifact filtering (`--mode governance-only`), and zero-mutation
dry-run planning (`--dry-run` returning `decapod.workspace-publish-plan.v1` with
fast-forward vs `diverged_decision_gate` classification). Remote divergence
always stops at a decision gate; Decapod never force-pushes silently."#
                    )?;
                }
                "analyze" => {
                    writeln!(
                        file,
                        r#"
### Lower-level read-only repository analysis (`decapod analyze --read-only`)

`decapod analyze [--read-only] [--format text|json] [--max-files N] [--max-bytes N] [--timeout-ms N] [--draft-spec] [PATH]`
executes under `OperationClass::AnalyzeReadOnly` before startup migrations,
sessions, or storage locks. It performs zero mutations to the target repository
or `.decapod/`, skips symlinks and sensitive files, scans instruction files via
prompt-safety checks without executing repository code, separates observed facts
from advisory `draft` inferred capabilities and non-blocking governance
observations, and requires explicit promotion before any `GovernedChange`."#
                    )?;
                }
                "discover" => {
                    writeln!(
                        file,
                        r#"
### Zero-config committed-tree repository discovery (`decapod discover` / `observe.discover`)

`decapod discover [--format text|json] [--rev <REV>] [--max-files N] [--max-bytes N] [PATH]`
and allowlisted read-only RPC `observe.discover` scan committed Git trees using
read-only Git commands (`GIT_OPTIONAL_LOCKS=0`, `--no-optional-locks`, `--no-renames`)
before startup migrations, sessions, or storage locks. Discovery performs zero
filesystem mutations and zero network egress, excludes sensitive files before reading,
extracts declared environment key names only from `.env.example`-style templates
(never secret values), detects languages, build systems, CI workflows, IaC/deployment
definitions, database migrations, API specs, and baseline static CBOM algorithm
occurrences, and anchors every observation explicitly to
`(repo_id, commit_sha, hash_alg, branch, tag)`."#
                    )?;
                }
                "onboarding" => {
                    writeln!(
                        file,
                        r#"
### Read-only agent onboarding inspection (`decapod onboarding`)

`decapod onboarding [--dir <PATH>] [--format text|json]` executes under
`OperationClass::AnalyzeReadOnly` before startup migrations, sessions, or storage
locks. It performs zero filesystem mutations and zero network probes, inspects the
exact Git root, installed Decapod version, whether `.decapod/` is already
initialized (`initialized_resume` vs `uninitialized_bootstrap`, never instructing
reinitialization of an existing governed clone), existing repository instruction
files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`,
`.github/copilot-instructions.md`) to preserve, active backend (`local`, `state`,
or `darkmatter`), and emits only exact verified CLI commands plus the embedded
product field guide reference (`docs/agent/product-field-guide.md`)."#
                    )?;
                }
                "validate" => {
                    writeln!(file, "{}", readiness_contract())?;
                    writeln!(
                        file,
                        r#"
### Pre-build structural validation (`decapod validate --pre-build`)

`decapod validate --pre-build [--format text|json]` runs read-only structural
and completeness checks (`.decapod/config.toml` schema, `.decapod/governance.json`
sections, living specs layout, agent entrypoints, and feature-branch material
specs diff) without compiling, running tests, or mutating `.decapod/`. It always
reports `scope=pre_build`, `publication_ready=false`, and `proof_ready=false`."#
                    )?;
                }
                "data" => {
                    writeln!(file, "\n{}", db_maintenance_command_contract())?;
                    writeln!(file, "\n{}", broker_audit_command_contract())?;
                    writeln!(file, "\n{}", knowledge_trace_command_contract())?;
                }
                "auto" => {
                    writeln!(file, "\n{}", auto_container_command_contract())?;
                }
                "system" => {
                    writeln!(file, "\n{}", system_command_contract())?;
                }
                "integration" => {
                    writeln!(file, "\n{}", integration_removal_contract())?;
                }
                "capabilities" => {
                    writeln!(file, "\n{}", capability_contracts_command_contract())?;
                }
                "constitution" => {
                    writeln!(file, "\n{}", constitution_overlay_command_contract())?;
                }
                "cloud" => {
                    writeln!(file, "\n{}", cloud_admin_command_contract())?;
                }
                "auth" => {
                    writeln!(file, "\n{}", enterprise_auth_command_contract())?;
                }
                "config" => {
                    writeln!(file, "\n{}", effective_config_command_contract())?;
                }
                "inquisition" => {
                    writeln!(file, "\n{}", inquisition_command_contract())?;
                }
                "observe" => {
                    writeln!(file, "\n{}", observe_causal_graph_contract())?;
                    writeln!(file, "\n{}", observe_simulate_command_contract())?;
                }
                "secret" => {
                    writeln!(
                        file,
                        "\n### Zero-Plaintext Secret Reference Registry (`decapod secret ref ...`, `#2449`)\n\n\
                         - Enforces `INV-ZERO-PLAINTEXT-SECRETS` across `decapod.secret.ref.v1` registries (rejects raw secret values, credential-bearing DSNs, PEM private keys, JWTs, and static tokens).\n\
                         - `decapod secret ref list|inspect|drift` (RPC: `secret.ref.list`, `secret.ref.inspect`, `secret.ref.drift`) operate strictly read-only on metadata and classify all 7 drift states (`undeclared`, `orphaned`, `missing_in_target`, `unrotated`, `expired`, `over_scoped`, `auth_unavailable`)."
                    )?;
                }
                "ext" => {
                    writeln!(
                        file,
                        "\n### Universal Extension SDK, Author Simulator & Runtime Admission (`decapod ext ...`, `#2450`, `#2764`, `#2765`)\n\n\
                         - Explicit machine-readable stage and artifact-state separation: `valid_author_draft` (`decapod ext skill-preview <PATH>`, `decapod ext lint`, RPC `ext.lint`), `conforming_dev_build` (`decapod ext verify --manifest <PATH> [--artifact <PATH>]`, `decapod ext simulate`, `decapod ext package`), and `admitted_installed_release` (`decapod ext admit` / `#2768` marketplace install). Every stage unconditionally enforces `grants_readiness: false`.\n\
                         - `decapod ext skill-preview <PATH>` runs completely offline with zero account or upload: parses one self-contained UTF-8 `SKILL.md` (frontmatter + markdown), emits content SHA-256, metadata, `decapod.plugin-capabilities.v1`, compatibility, inert-text audit, and actionable errors while refusing multi-file packages, scripts, local dependency links, undeclared resources, ambiguous metadata, or unsupported frontmatter.\n\
                         - `decapod ext init <DIR> --name <ID> --carrier <stdio|wasm> [--license <open|closed>]` scaffolds a deterministic starter plugin, manifest, capability declaration, and `decapod.plugin.rpc.v1` fixture.\n\
                         - `decapod ext simulate` executes strictly offline with scrubbed environment, ephemeral working directory, zero host credentials, zero project writes, and zero trust-root bypass.\n\
                         - `decapod ext providers` lists the open-source Tier-1 and Tier-2 read-only reference infrastructure providers anchored to `decapod.infra.graph.v1`."
                    )?;
                }
                "marketplace" => {
                    writeln!(
                        file,
                        "\n### Public Marketplace Client, Verified Installer & Governed Live Plugin Host (`decapod marketplace|plugin|plugins ...`, `#2768`, `#2816`)\n\n\
                         - Commands & RPC parity: `search`, `inspect`, `login`, `library`, `restore`, `install`, `update`, `pin`, `status`, `rollback`, `remove`, `logout`, `sync`, `run`, `verify-receipt` (`marketplace.*`; aliases `decapod plugin`, `decapod plugins`).\n\
                         - Downloaded binaries and declared resources live strictly outside the source repository and outside `<project>.decapod` sidecars (XDG user data dir or `DECAPOD_MARKETPLACE_HOME`), staged non-executably under per-listing exclusive locks (single-flight deduplication), re-sampling wall time at admission after transfer completes, and verifying exact length + SHA-256 + dual-root admission before atomic promotion (`MARKET_ROOTS_UNPROVISIONED` fails closed when trust roots are unprovisioned).\n\
                         - `decapod plugin sync [--repo]` synchronizes declarative `[plugins]` pins from `.decapod/config.toml` idempotently without silently editing pins/config or purchasing, reporting conflicts, incompatible targets, and unavailable versions.\n\
                         - `decapod plugin run <ID> <METHOD>` (and project-opted-in canonical legacy CLI/RPC routing) executes through ONE admitted `decapod.plugin.rpc.v1` host with TOCTOU-proof `0500` immutable ephemeral staging, scrubbed env, zero-egress guards, bounded stdout/stderr, wall-time/cancel enforcement, post-execution mid-run refund and emergency security hold/quarantine re-verification (`MARKET_RUN_REVOKED_MID_FLIGHT` / `MARKET_RUN_HELD_MID_FLIGHT`, forbidding rollback to held bytes with `MARKET_ROLLBACK_TARGET_HELD`), explicit offline exposure disclosure (`instant_airgapped_recall_possible: false`), and offline-verifiable run receipts (`decapod.plugin-run-receipt.v1`, `decapod plugin verify-receipt <ID>`)."
                    )?;
                }
                "machines" => {
                    writeln!(
                        file,
                        "\n### Per-Repository Machine Registration & Offline Signed Leases (`decapod machines ...`, `#2775`)\n\n\
                         - `decapod machines status|list|retire` (RPC: `machines.status`, `machines.list`, `machines.retire`) inspects and manages disjoint per-machine descriptors (`refs/decapod/machines/<machine_id>`) using privacy-preserving domain-separated SHA-256 host IDs, debounced host-locally under `<project>.decapod/.local/`.\n\
                         - Optional Ed25519 signed offline leases (`<project>.decapod/.local/lease.json`) and offline signed Site License bundles verify completely offline; read-only CI validation and offline receipt replay remain unconditionally permitted even on `slot_limit_reached`."
                    )?;
                }
                "crypto" => {
                    writeln!(
                        file,
                        "\n### Post-Quantum Crypto-Agility & CBOM (`decapod crypto cbom`, `#2454`)\n\n\
                         - `decapod crypto cbom [--path <DIR>] [--max-files <N>]` (RPC: `crypto.cbom`) executes a deterministic, zero-write static scan producing `decapod.cbom.v1` posture classifications (`weak_deprecated`, `classical`, `hybrid_post_quantum`, `post_quantum`) aligned with `decapod.crypto-agility.v1` (NIST FIPS 203/204/205 + SHA3-256 + dual-hash Git anchors)."
                    )?;
                }
                "compliance" => {
                    writeln!(
                        file,
                        "\n### Deterministic Merkle Compliance Packs (`decapod compliance ...`, `#2454`)\n\n\
                         - `decapod compliance check|compile-pack|verify-pack` (RPC: `compliance.check`, `compliance.verify_pack`) evaluates open declarative mappings (`soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, `eu_ai_act.v1`), emits honest 5-state verdicts (`satisfied | partial | unsatisfied | unobserved | not_applicable` without fabricating satisfied on missing evidence), and compiles/verifies canonical Merkle roots and inclusion proofs completely offline."
                    )?;
                }
                "group" => {
                    writeln!(file, "\n{}", federation_group_command_contract())?;
                }
                "supply-chain" => {
                    writeln!(file, "\n{}", supply_chain_command_contract())?;
                }
                "fleet" => {
                    writeln!(file, "\n{}", fleet_workforce_command_contract())?;
                }
                "delivery" => {
                    writeln!(file, "\n{}", delivery_execution_command_contract())?;
                }
                "verify-envelope" => {
                    writeln!(file, "\n{}", verify_envelope_command_contract())?;
                }
                "verify-admission" => {
                    writeln!(file, "\n{}", verify_admission_command_contract())?;
                }
                "data-gov" => {
                    writeln!(file, "\n{}", data_gov_command_contract())?;
                }
                "meter" => {
                    writeln!(file, "\n{}", meter_command_contract())?;
                }
                "identity" => {
                    writeln!(file, "\n{}", identity_command_contract())?;
                }
                "scorecard" => {
                    writeln!(file, "\n{}", scorecard_command_contract())?;
                }
                "attest" => {
                    writeln!(file, "\n{}", attest_command_contract())?;
                }
                "memoria" => {
                    writeln!(file, "\n{}", memoria_command_contract())?;
                }
                "infer" => {
                    writeln!(file, "\n{}", infer_qualify_local_command_contract())?;
                }
                _ => {}
            }
            writeln!(file)?;
            if name == "obligation" {
                writeln!(file, "{}\n", historical_validation_contract())?;
            }
            if name == "validate" {
                writeln!(file, "{}\n", specs_refresh_contract())?;
            }
        }

        // Auto-scan for RPCs
        writeln!(file, "# RPC Operations (Auto-generated)\n")?;
        let rpc_src =
            std::fs::read_to_string(repo_root.join("src/decapod/core/rpc.rs")).unwrap_or_default();
        for line in rpc_src.lines() {
            if line.contains("pub struct ") && line.contains("Params {") {
                let rpc_name = line
                    .split("pub struct ")
                    .nth(1)
                    .unwrap_or("")
                    .split("Params")
                    .next()
                    .unwrap_or("");
                if !rpc_name.is_empty() {
                    writeln!(file, "### Operation: `{rpc_name}`")?;
                }
            }
        }

        writeln!(file, "\n{}", governance_artifacts_contract().trim_end())?;
        writeln!(file, "\n{}", todo_handoff_contract().trim_end())?;
        writeln!(file, "\n{}", claim_scope_contract().trim_end())?;
        writeln!(file, "\n{}", legacy_todo_recovery_contract().trim_end())?;
        writeln!(file, "\n{}", action_security_command_contract().trim_end())?;
        writeln!(file, "\n{}", wave6_governance_contracts().trim_end())?;
    }

    if update_schema {
        println!("Updating docs/agent/config-schema.md...");
        let schema_path = repo_root.join("docs/agent/config-schema.md");
        let mut file = std::fs::File::create(&schema_path)?;
        writeln!(file, "# Configuration Schema (Auto-generated)\n")?;

        let config_src =
            std::fs::read_to_string(repo_root.join("src/decapod/cli.rs")).unwrap_or_default();
        if let Some(start) = config_src.find("pub struct DecapodProjectConfig {") {
            let end = config_src[start..].find('}').unwrap_or(0);
            let fields = &config_src[start..start + end + 1];
            writeln!(file, "```rust\n{fields}\n```")?;
        }
        writeln!(file, "\n{}", shared_claim_config_contract())?;
        writeln!(file, "\n{}", backend_selection_config_contract())?;
        writeln!(file, "\n{}", readiness_config_contract())?;
        writeln!(file, "\n{}", repository_readiness_contract().trim_end())?;
        writeln!(
            file,
            "\n{}",
            legacy_todo_recovery_config_contract().trim_end()
        )?;
        writeln!(file, "\n{}", security_config_contract().trim_end())?;
        writeln!(
            file,
            "\n{}",
            supply_chain_and_delivery_config_contract().trim_end()
        )?;
        writeln!(file, "\n{}", agent_routing_config_contract().trim_end())?;
        writeln!(file, "\n{}", project_plugins_config_contract().trim_end())?;
    }

    Ok(())
}

fn db_maintenance_command_contract() -> &'static str {
    r#"### Governed Local Database Maintenance (`decapod data db ...`)

- **Read-only inventory (ungated):** `decapod data database inspect` / RPC `data.database.inspect` remains non-initializing and read-only.
- **Lossless compaction (`#1630`):** `decapod data compact [--dry-run] [--reclaim-pages] [--format json|text]` / RPC `data.compact` compacts historical events into `_ce_v1` envelopes, deduplicates `agent_prompts`, collects unreferenced `storage_components`, and verifies byte-for-byte logical event SHA-256 parity; SQLite `VACUUM` page reclamation runs only when `--reclaim-pages` is explicitly requested, and `backend = "darkmatter"` fails closed with `DATA_COMPACT_CLOUD_UNSUPPORTED`.
- **Governed capabilities (default-deny):** `decapod data db capabilities`, `decapod data db lock {diagnose,retry,release-own}`, `decapod data db maintain {inspect|diagnose,verify|integrity-check,lock-inspect,wal-checkpoint,backup,recover}`, and `decapod data db audit` (plus `data.database.{capabilities,maintain.inspect,verify,backup,recover,lock.diagnose,lock.retry,lock.release_own,wal_checkpoint,audit}`) require an authenticated local `DECAPOD_AGENT_ID` + `DECAPOD_SESSION_PASSWORD` inside the agent's claimed `.decapod/workspaces/*` worktree and canonical main-repository `[governance.db_maintenance] enabled = true` (or top-level `[maintenance] enabled = true` or `[agent_maintenance] enabled = true`; configuring multiple sections fails closed with `AMBIGUOUS_MAINTENANCE_POLICY`). Cloud capability discovery and execution additionally accept `--delegated-grant-id` / `delegated_grant_id` and enforce server-verified `propodus_repository_access_v1` plus Propodus migration `037` (`propodus_delegated_grants_v1`) revocation/expiry/policy/session generations without touching local SQLite.
- **Boundaries:** `db.wal.checkpoint` runs bounded SQLite `PRAGMA wal_checkpoint(PASSIVE)` only and requires explicit allowlisting; `db.backup` writes only to non-existing paths under `.decapod/backups/` (`<= 512 MiB`) and never implies `db.recover`; governed `db.recover` requires repository `owner` repair authority (`#1590`) and confines its archive destination directly inside `.decapod/data/` so it shares the active `decapod.db` parent directory required by Dactyl (`RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR`, `#2720`); unauthenticated `backend = "darkmatter"` fails closed (`CLOUD_PRINCIPAL_UNVERIFIED`), and local-SQLite-only maintenance ops fail closed (`CLOUD_LOCAL_SQLITE_UNSUPPORTED` / `CLOUD_OWNER_REPAIR_RPC_REQUIRED`) on Cloud; raw SQL, `sqlite3`, vacuum, and restore are unmodeled (`CAPABILITY_UNSUPPORTED`).
- **Direct local-operator bootstrap recovery (`#2720`):** When a local SQLite `decapod.db` is corrupt (blocking `todo add` and `workspace ensure`), a human operator running top-level `decapod data db {verify,backup,recover}` on the canonical protected `local`-backend main repository root—with `DECAPOD_AGENT_ID` unset and without `--governed`/`--actor`/`--operation-id`/`--expected-policy-sha256`/`--delegated-grant-id`—dispatches directly to Dactyl's verified maintenance primitive (bypasses startup migrations, writes a redacted `local-operator` entry to `.decapod/data/maintenance/audit.ndjson` with `implies_validation_ready = false`). Invocations inside `.decapod/workspaces/*`, with `DECAPOD_AGENT_ID` set, on unmerged branches, with governed flags, via `data db maintain ...` / RPC, or on `backend = "darkmatter"` / `"state"` remain strictly fail-closed under governed maintenance."#
}

fn cloud_admin_command_contract() -> &'static str {
    r#"### Darkmatter Onboarding & Administration (`decapod cloud ...` / `cloud.*` RPC)

- **Remote knowledge revision (#2795)** — `decapod cloud knowledge-ref [REFERENCE]` reads one branch or tag using the current repository session. The default is `refs/heads/main`. A short name selects a branch. Use `refs/tags/NAME` for a tag. A successful JSON result contains `project`, `ref`, `oid` and `generation`. Missing access, an absent ref or an inconsistent reply fails the command. It never substitutes the local checkout or starts interactive sign-in.
- **Control-plane surface:** `decapod cloud {orgs,members,invites,identity,billing,admins,recovery,policies,upgrades}` plus `decapod cloud project enroll`, `decapod cloud projection {publish,status,recover,readback}` (`#2405`), and matching JSON RPC ops (`cloud.orgs`, `cloud.members`, `cloud.invites`, `cloud.identity`, `cloud.billing`, `cloud.enroll`, `cloud.admins`, `cloud.recovery`, `cloud.policies`, `cloud.upgrades`, `cloud.projection.{publish,status,recover,readback}`) route through Dactyl's authenticated transport. Operational data stays in the selected Darkmatter service.
- **Revision-bound observation publication (#2405):** Repositories opting in via `[repo.observation_publication]` under `backend = "cloud"` publish opaque, bounded (`<= 256 KiB` per unit) schema-versioned observations via `decapod cloud projection publish --stdin|--file|--rev` (with `--dry-run`, `--operation-id`, `--scope`), inspect durable revision-bound obligation status via `decapod cloud projection status`, chronologically recover pending/failed/unknown obligations via `decapod cloud projection recover`, and perform independent readback via `decapod cloud projection readback`. Explicit `backend = "local"` repositories refuse hosted observation publication with zero network egress (`OBSERVATION_LOCAL_BACKEND_DENIED`); Cloud mode never silently falls back to local SQLite and never fabricates verified readback when a service readback RPC is unsupported (`readback_status = unsupported_by_service`). Workspace retirement (`workspace gc`) preserves unique unrecovered observation evidence if the merged commit is not yet published or present in accepted Git history.
- **Repository contributor access:** A Cloud-configured checkout uses its Git remote for repository routing. Dactyl forwards the contributor authentication purpose. Propodus verifies the GitHub identity and activates the existing repository grant. The agent resumes the originating action after authorization.
- **DPoP device gateway & container signer:** Operational cloud reads/writes/control RPCs auto-enroll Ed25519 device keys, retry `use_dpop_nonce` challenges, cache repository-scoped `dpc_at_`/`dpc_rt_` sidecar sessions, and route through `/functions/v1/decapod-onboarding/cloud-{query,batch,control}` with RFC 9449 DPoP proofs (or host container signer Unix socket), while human-bearer admin operations remain strictly bearer-authenticated without DPoP downgrade.
- **Orthogonal roles & zero-seat invites (#215):** `orgs` and `admins` explicitly surface `admin` vs `paid_repo_seat_assigned` and `paid_repo_count`; `invites create` / `accept` state explicitly that workspace membership grants zero paid repository seats until an admin assigns a seat via `cloud members assign`.
- **Secret handling:** `invites accept --secret-stdin` and `identity confirm-link --secret-stdin` read secrets strictly from stdin (zero secret CLI flags); RPC secret operations reject `--params` argv secrets and require `decapod rpc --stdin`. All secrets and URL fragments are redacted from `Debug`, stderr, error diagnostics, and RPC receipts.
- **URL, AAL2 MFA, staged origin & post-send semantics:** `billing portal` and `project enroll` strictly enforce an `https://` origin with zero embedded userinfo/fragments/credential query parameters; privileged mutations propagate typed `mfa_step_up_required` (`MfaRequired`), `grant_revoked`/`scope_denied`, tenant lifecycle (`tenant_upgrade_required`/`tenant_upgrading`/`tenant_suspended`/`tenant_archived`), and post-send `outcome_unknown` (`OutcomeUnknown`, never blindly replayed) diagnostics, plus `billing limits` (`AccountOperation::ResourceLimits`) / `status --live` `spend_cap_warning` (including `overage_cap_exhausted`) and explicit opt-in staged `FIRST_PARTY_CLOUD_ORIGIN` (`DECAPOD_CLOUD_FIRST_PARTY_ORIGIN=1`)."#
}

fn enterprise_auth_command_contract() -> &'static str {
    r#"### Enterprise Workforce & Non-Human Agent Authentication (`decapod auth ...` / `auth.status`, `auth.whoami`)

- **Read-only inspection (zero-write, session-free, zero egress):** `decapod auth status [--format text|json]` (RPC `auth.status`) returns `decapod.auth-session.v1` custody and posture; `decapod auth whoami [--format text|json]` (RPC `auth.whoami`) returns canonical `decapod.principal.v1` identity (`human | non_human_agent | workload`, subject ID, delegating human, role, org/repo scopes, `aal1 | aal2`, expiration, revocation epoch, and DPoP key thumbprint). Neither emits plaintext tokens, refresh material, or secrets, and neither writes to `.decapod/` or session directories.
- **Workforce & workload login (`decapod auth login`):** Supports interactive OIDC/SAML PKCE/device flows for human principals and short-lived OIDC/SPIFFE/X.509 + RFC 9449 Ed25519 DPoP proof-of-possession sessions for `non_human_agent` and `workload` principals. Strictly enforces `zero_static_keys = true`: static long-lived API keys and oversized non-human TTLs fail closed with `AUTH_STATIC_KEY_FORBIDDEN`, and non-human agent sessions require a bound `--delegating-human` (`AUTH_DELEGATING_HUMAN_REQUIRED`).
- **Outside-repository `0600` custody:** Enterprise session files and bound DPoP keys are persisted strictly outside repository checkouts with mode `0600` (rejecting in-repo paths with `AUTH_SESSION_PATH_FORBIDDEN`, symlinks with `AUTH_SESSION_SYMLINK_REJECTED`, wide permissions with `AUTH_SESSION_INSECURE_PERMISSIONS`, and cross-origin/cross-repo replay with `AUTH_SCOPE_MISMATCH`).
- **AAL2 step-up & fail-closed revocation (`decapod auth step-up`, `decapod auth verify-revocation`, `decapod auth logout`):** `step-up` elevates active sessions from `aal1` to `aal2` for a bounded window without echoing assertions; `verify-revocation` checks principal and delegating-human/SCIM revocation epochs fail-closed (`AUTH_PRINCIPAL_REVOKED` / `AUTH_REVOCATION_UNAVAILABLE`) and immediately deletes local session custody on expiry or revocation; `logout` immediately removes local session custody.
- **Offline local-first preservation:** Local-mode repositories operate with zero account requirement and zero network egress."#
}

fn effective_config_command_contract() -> &'static str {
    r#"### Read-Only Effective Runtime Configuration (`decapod config effective` / `config.effective`)

- **Strictly read-only (zero-write, session-free, zero egress):** `decapod config effective [--format text|json] [--offline] [--remote-snapshot <path>]` (RPC `config.effective`) merges local `.decapod/config.toml` with optional authenticated remote backend effective-policy snapshots into a single `decapod.effective-config.v1` envelope without modifying repository or `.decapod/` state.
- **Non-secret policy envelope:** Exposes active backend mode (`local | remote`), principal role (`admin | contributor | observer`) and AAL, effective delivery policy mode (`observe_only | operator_governed_execute | autonomous_hook_delivery`, conservatively narrowed when unauthenticated or observer-scoped), egress default-deny and PII guard posture, non-secret `decapod.secret.ref.v1` slot names only (rejecting embedded plaintext secrets with `EFFECTIVE_CONFIG_SECRET_LEAK_REJECTED`), and explicit `observed | unobserved | unavailable` honesty when offline or unauthenticated.
- **Administrative boundary:** Intentionally read-only; organization, billing, and identity provider mutation surfaces are excluded from `decapod config`."#
}

fn broker_audit_command_contract() -> &'static str {
    r#"### Broker Audit Verification & Orphan Recovery (`decapod data broker ...`)

- **Writer incarnation provenance:** New `pending` broker audit events record optional OS writer provenance (`writer_pid`, `writer_start_id`, `writer_boot_id`, `writer_host_id`, and Linux `writer_pid_ns`).
- **Liveness classification:** `decapod data broker verify` and `decapod data broker repair` establish `writer_liveness = "stopped"` only when provenance proves either (a) same host/boot/PID-namespace with an absent PID or a different observed `writer_start_id` (PID reuse), or (b) a different prior boot on the same verified host. Event age alone and bare PID checks without start-identity/boot correlation never establish writer termination.
- **Fail-closed unknown handling:** Active writers (`writer_liveness = "active"`) are always refused. Legacy provenance-free, cross-host, or unverifiable pending events report `writer_liveness = "unknown"` (`human_review_required = true`) in `verify` and `repair` preview, and `decapod data broker repair --apply` refuses unless `--acknowledge-unknown-writer` is explicitly provided after human review."#
}

fn knowledge_trace_command_contract() -> &'static str {
    r#"### Exact Advice-to-Decision Reverse Trace (`decapod data knowledge trace`, `#2737`)

- **Strictly read-only & non-initializing:** `decapod data knowledge trace --scope <repo|root> (--item-id <ID> --item-revision <REV> | --decision-record-id <RECORD>) [--repo-id <ID>] [--cursor <CURSOR>] [--limit <N>] [--format json]` runs before startup migrations or session acquisition, never creates or migrates datastores, and never falls back across backends.
- **Bounded response (`decapod.knowledge-trace.v1`):** Returns up to `64` rows per page with snapshot-bound cursor pagination, rechecking visibility on every page. Keeps `stage`, `presentation` (`"unknown"` when unobserved; rendering changes never create new revisions or corroboration), optional bound `application` receipt, `support_state` (`active|archived|suppressed|superseded`), visible local `correction_paths`, two-hop `derived_dependents`, and `independent_checks` verdicts strictly separate.
- **Storage routes & honesty:** Supports legacy SQLite, project `.decapod/memoria/`, and local `<repo>.decapod` sidecar stores (without requiring `decapod.db`); hosted cloud backends report `unsupported` without silent fallback. An unversioned decision reference returns `item_revision: null` with zero inferred work; stale cursors, scope denials, and unavailable/revoked records return zero rows (`coverage_incomplete = true`)."#
}

fn integration_removal_contract() -> &'static str {
    r#"### Reversible Repository Integration Removal (`decapod integration ...`)

- **Read-only preview (`decapod integration preview`):** Makes zero filesystem, Git, SQLite, session, or network mutations. Classifies `generated`, `edited`, `authored`, `unknown`, and `active` resources separately using ownership and digest evidence. A file is never classified as `generated` solely by filename.
- **Bounded apply (`decapod integration remove --authorize`):** Requires explicit `--authorize`. Removes only positively owned, unchanged generated entrypoints, hooks, CI workflows, `.gitignore` rules, and untouched scaffolds while preserving edited/shared/unknown entries, authored instructions/overrides/specs, `.decapod/data/`, `.decapod/governance.json`, `*.bak` backups, global config, and credentials. Refuses uncertain ownership, symlink replacement, and active-custody conflicts (active todo leases, authoring bindings, registered/dirty worktrees, storage locks) with non-zero exit. Writes `.decapod/integration-restore-manifest.json` atomically before removal so interrupted or repeated invocations remain idempotent.
- **Restore (`decapod integration restore`):** Restores removed generated files and `.gitignore` entries byte-for-byte from the restoration manifest while refusing to overwrite conflicting newly authored files or symlinks.
- **Authority boundaries:** Permanent deletion of `.decapod/data` (`--purge-state`) and protected governance removal (`--remove-protected-governance`) are refused by integration removal and remain separate explicit authority boundaries."#
}

fn system_command_contract() -> &'static str {
    r#"### Read-Only System & Migration Inspection (`decapod system ...`)

- **Non-initializing diagnostics (`decapod system migrations`, `decapod system doctor check`, `decapod system version`, `decapod system capabilities`):** Run without requiring `DECAPOD_SESSION_PASSWORD`, without creating `.decapod/data/`, without modifying `version_counter.json`, `applied.json`, or `catalog.json`, and without consuming a pending migration notice.
- **Migration inspection (`decapod system migrations --format {json,text}`):** Resolves `workspace_root`, `governance_root`, and `decapod_root` (following the main repository `.decapod` from governed worktrees) and exposes `version_counter`, `applied`, compiled/on-disk `catalog`, `pending_migrations`, `action_required`, `reason_codes`, and actionable `instructions`.
- **Version inspection (`decapod system version [--format {text,json}]`):** Emits Decapod's version and compiled `memoria-core` engine version (`memoria_core_version`, `memoria_core`, and `memoria` metadata in JSON mode; backwards-compatible `Decapod version: <ver>` header in text mode) without opening or mutating `.decapod/`."#
}

fn memoria_command_contract() -> &'static str {
    r#"### Embedded Memoria Engine & Standalone CLI Bridge (`decapod memoria ...`)

- **Zero-dependency embedded engine:** Every `decapod` binary embeds pure-Rust `memoria-core` (`decapod_dependency = false`, zero cyclic dependency) and exposes `decapod memoria {version|discover|schema|init|status|remember|recall|search|exec}`.
- **Non-initializing discovery (`decapod memoria version|discover|schema`):** Runs without a Decapod repository, without `DECAPOD_SESSION_PASSWORD`, and without a standalone `memoria` binary on `PATH`, emitting `decapod.memoria-version.v1`, the v2 wire manifest, and the mandatory 14-field classification schema.
- **Dual store modes:** Targets repository-owned `.decapod/memoria/` by default (`RepoMemoriaStore`), or an external Git-native Memoria store via `--store <PATH>` / `MEMORIA_STORE` powered directly by `memoria_core::engine::MemoriaEngine` (refusing nested Git stores inside `.decapod/` with `MEMORIA_NESTED_GIT_FORBIDDEN`).
- **Fail-closed standalone CLI handoff (`decapod memoria exec -- <ARGS...>`):** Verifies any standalone `memoria` executable outside the governed checkout via `MemoriaCliAdapter::resolve_and_verify` (`version == 2`, `max_datagram_bytes == 256`), rejecting checkout-local binaries (`MEMORIA_CLI_UNTRUSTED_BINARY`) and missing binaries (`MEMORIA_CLI_UNAVAILABLE`)."#
}

fn backend_selection_config_contract() -> &'static str {
    r#"## Repository Backends: Decapod Local (`<repo>.decapod` Memoria Sidecar), Darkmatter, and Legacy SQLite

### Canonical Configuration Matrix (`#2725`, `#2722`, `#2534`, `#2652`)

This matrix is the single authoritative contract superseding earlier stage-specific notes in `#1110` and `#2652`, while preserving `#2534` / `DecapodLabs/dactyl#207` hosted spelling compatibility:

| `[repo].backend` (input) | Emitted `[repo].backend` | Emitted `[state].backend` | Existing pre-migration `.decapod/data/decapod.db`? | Active Runtime Storage | Silent upload / authority change? |
| --- | --- | --- | --- | --- | --- |
| *(omitted)* or `"local"` | `"local"` | `"sidecar"` (on fresh `init`) | **No** (or migrated) | **Memoria sidecar** (`<parent>/<repo>.decapod` + Plane 4 host-local `witnesses.db`); zero `decapod.db` created | None |
| *(omitted)* or `"local"` | `"local"` | *(omitted)* | **Yes** (no persisted migration receipt in `<repo>.decapod/.local/witnesses.db`, no `<repo>.decapod`, no `[state].backend = "sidecar"`) | **Legacy SQLite compatibility mode** (`.decapod/data/decapod.db`) until explicit `decapod state migrate` | None |
| `"state"` or `"sidecar"` *(compatible aliases)* | `"local"` | `"sidecar"` | Any (explicit sidecar selection) | **Memoria sidecar** (`<parent>/<repo>.decapod` + Plane 4 `witnesses.db`) | None |
| `"sqlite"` | `"sqlite"` | `"sqlite"` | Explicit legacy opt-in / verified rollback | **Legacy SQLite** (`.decapod/data/decapod.db`); refused as a candidate downgrade from accepted sidecar (`BACKEND_POLICY_DOWNGRADE`) | None |
| `"darkmatter"` or `"cloud"` *(compatible alias)* | `"darkmatter"` | *(cloud)* | Never opened or created | **Darkmatter hosted** via Dactyl (`decapod cloud login\|status\|projects\|project`); zero local SQLite fallback | None |
| Any unknown value | *(rejected)* | *(rejected)* | N/A | **Fail-closed:** CLI exits code `2`; config parse fails with `INVALID_CONFIG_SCHEMA` | None |

- **Decapod Local (`repo.backend = "local"`, default; compatible aliases `"state"`, `"sidecar"`):** Free, offline Git-native sibling state, knowledge, and orchestration repository (`<parent>/<repo>.decapod` ↔ `<org>/<repo>.decapod`) powered by `memoria-core` plus host-local Plane 4 `witnesses.db`, creating zero `.decapod/data/decapod.db` files on fresh installs or migrated repos (`decapod init`, `decapod state {explain|status|init|migrate|verify|rollback}`). Existing unmigrated repositories carrying a pre-migration `.decapod/data/decapod.db` remain safely readable in legacy SQLite compatibility mode until explicit `decapod state migrate`.
- **Single-writer cutover & cold-interruption safety (`decapod state migrate` / `verify` / `rollback`):** `decapod state migrate` acquires an exclusive OS lock (`$TMPDIR/decapod-locks/state-migrate-<repo-hash>.lock`), writes a SHA-256-verified frozen pre-v1 backup (`.decapod/data/decapod.db.pre-v1-backup`) and a crash-resumable migration checkpoint in `<parent>/<repo>.decapod/.local/witnesses.db` (`host_kv_meta`, namespace `state_migration`), fences concurrent SQLite and Sidecar mutations fail-closed with `MIGRATION_IN_PROGRESS` so two active writers can never split-brain, re-verifies `decapod.db` SHA-256 and read-back parity before atomically switching `.decapod/config.toml` to `[repo].backend = "local"` + `[state].backend = "sidecar"` and retiring active `decapod.db`, persists the verified migration receipt in `.local/witnesses.db` (`host_kv_meta`), and clears the checkpoint entry only after cutover completes (legacy `.decapod/data/migration_checkpoint.json` / `migration_receipt.json` files are read only for backward compatibility and are never newly written). Interrupted migrations resume cleanly on restart (`decapod state migrate`) or abort non-destructively (`decapod state rollback`).
- **Darkmatter (`repo.backend = "darkmatter"`, alias `"cloud"`):** Optional Pro hosted repository-bound backend via Dactyl (`decapod init --backend darkmatter`, `decapod init --proof --backend cloud`, `decapod cloud login|status|projects|project`). Preserves canonical emitted `"darkmatter"` spelling while accepting both `"darkmatter"` and `"cloud"` on input. Routes `todo` and `knowledge` operations natively over unified Memoria Cloud (`/functions/v1/decapod-onboarding/cloud-control` `memoria_write`/`memoria_read`), honoring loopback `DECAPOD_CLOUD_TEST_ORIGIN` when `DECAPOD_TEST_MODE=1`, emitting `"backend": "darkmatter"` in JSON envelopes, and failing closed without ever falling back to local Git `"state"` sidecar or local SQLite and without silently uploading local state.
- **Legacy SQLite (`repo.backend = "sqlite"`):** Explicit opt-in local SQLite datastore (`.decapod/data/decapod.db`) for pre-migration compatibility and verified `decapod state rollback` (`decapod init --backend sqlite`).
- **Explicit cloud adapter environment:** Explicit adapter/test callers configure `DECAPOD_CLOUD_API_URL`, `DECAPOD_CLOUD_DATASTORE`, and `DECAPOD_CLOUD_PROVIDER` (`DECAPOD_PROPODUS_API_URL` remains a deprecated backwards-compatible alias that emits a structured deprecation warning; no obsolete preview URL default is assumed when unconfigured)."#
}

fn shared_claim_config_contract() -> &'static str {
    r#"## Minimum disk space and capacity budgets for managed workspaces (#2035)

For each new managed worktree or container clone, Decapod reads the selected
committed base's `workspace.min_free_bytes`. When omitted, the default floor is
5% of the destination volume's total capacity, rounded down to bytes and
clamped between 512 MiB and 32 GiB. A 100 GiB volume therefore requires 5 GiB
free. An explicit positive value sets the floor in bytes. An explicit zero
disables this floor. Other configured budgets still apply.

Use `decapod workspace storage --json` for the local default base's
`disk_floor` observation (base_commit, min_free_bytes, available_bytes and
source, either committed or default). Null means unknown. This read does
not fetch or allocate. A different base or a later fetch can change the floor.

Admission refuses allocation below the floor or when it cannot measure the
required space. Reuse of a registered worktree does not allocate another
checkout. This point-in-time check does not reserve filesystem space.

Additional optional committed-base `[workspace]` keys govern #2034/#2035 storage
budgets and N-agent admission:
- `workspace.soft_free_bytes`: soft free-space threshold that triggers bounded automatic GC before admission.
- `workspace.repo_budget_bytes`: physical byte budget across the repository and managed workspaces.
- `workspace.workstream_budget_bytes`: physical byte budget per workstream.
- `workspace.max_concurrent_workspaces`: concurrent active workspace cap.
- `workspace.isolation_mode`: `auto | linked_worktree | standalone_clone | reflink_clone | trusted_alternates | sparse_worktree`.
- `workspace.gc_debounce_seconds`: minimum interval between opportunistic bounded GC passes (bypassed under capacity pressure).
- `workspace.override_authority`: explicit authority label required to override soft/budget capacity denials.

When pressure exceeds a configured budget or floor, admission runs bounded #2034
GC once before denying with `WORKSPACE_CAPACITY_EXCEEDED` or
`WORKSPACE_DISK_SPACE_LOW` diagnostics carrying `reclaimable_bytes`, `live_bytes`,
and `uncertain_bytes`.

## Invalid configuration and repair (#1771)

A repository can commit a minimal `[repo]` section with `backend = "darkmatter"`.
The legacy value `"cloud"` selects the same hosted backend. Upgrade all clients before switching an existing checkout to `"darkmatter"`.
Omitted `schema_version` and `[init]` use the current defaults. An explicit
`schema_version` must be `"1.0.0"`. Invalid TOML, known field types/enums,
unsupported versions and unknown fields in protected sections reject ordinary
mutation with `INVALID_CONFIG_SCHEMA`. The diagnostic identifies the offending
input and points to `decapod docs show config-schema --source embedded`.
Read-only `data schema` and RPC `schema.get` remain usable before config,
sessions, migrations or workspace preparation. Correct the candidate config
and retry the ordinary operation; schema validity does not grant authority.
Unknown extension sections retain their existing compatibility; this is not
a universal unknown-key prohibition.

## RBAC exceptions and Laya

`[governance.rbac]` declares `actor_roles`, `journal_repair_roles`,
`legacy_todo_reconcile_roles` and `validation_bypass_roles`, all empty/denied by
default. The main
repository's existing branch-safe resolver supplies the bounded policy read.
An unaccepted main-root feature checkout cannot grant exceptions, shared
claims or remove Git-backed approval requirements. Its base selector cannot
declare that same feature ref protected. Protected main/mainline policy and
independently selected accepted refs remain cooperative host-local authority;
Git administrator access and mounted host policy require their external host
boundary. Journal
repair requires an explicitly granted role and records the policy fingerprint
with the reviewed repairs. `validate --bypass-validation --bypass-reason`
requires its own role and leaves proof and publication readiness false.
These actor labels are cooperative identities, not authenticated users.

`[governance.db_maintenance]` is default-deny (`enabled = false`). When the
canonical main-repository `.decapod/config.toml` sets `enabled = true` on a
`local` backend, authenticated agents inside their claimed `.decapod/workspaces/*`
worktree may invoke the allowlisted safe capability slice (`db.inspect`,
`db.verify`, `db.lock.diagnose`, `db.lock.retry`, `db.lock.release_own`,
`db.backup` under `.decapod/backups/`). Worktree or unmerged-branch config edits
cannot self-elevate, `db.recover` remains reserved for repository `owner` repair
authority (`#1590`), `backend = "darkmatter"` fails closed (`CLOUD_PRINCIPAL_UNVERIFIED`)
until Darkmatter verifies a repository-privileged human principal, raw SQL /
`sqlite3` / vacuum / restore remain unmodeled, and every attempt writes a
redacted NDJSON audit entry (`implies_validation_ready = false`).

`[laya] mode = "disabled"` is the default. Set `mode = "required"`
and install the reviewed profile to opt in to post-proof Laya judgment.
Required accepted policy cannot be silently disabled.

## Direct main-merge policy (#1468)

`[governance].main_merge` defaults to `false` (fail-closed) and is omitted when
false. A human maintainer may explicitly opt in to direct merge to main after
full validation passes by setting `main_merge = true` in the accepted base
repository's `.decapod/config.toml`. A candidate workbranch cannot self-authorize
`main_merge = true` beyond accepted policy (`POLICY_SELF_AUTHORIZATION_REJECTED`),
and direct merge always fails closed if the target base moves after validation.

## Pull request review

An agent may merge a PR in an accepted PR workflow after exact candidate and
target validation passes and the forge confirms every required check and
approval. Set `require_human_pr_review = true` under `[governance]` on the
accepted base to require a human review before merge. The default is `false`.
This requirement takes precedence over `standing_pr_merge` and `main_merge`.
A candidate cannot remove it to authorize itself. The legacy
`standing_pr_merge` setting still declares a PR workflow and retains its
separate effect on autonomous hook permissions.

For `govern plan advance-delivery`, pass `--pr-reviews-satisfied` when the
forge confirms all applicable reviews are satisfied, including a confirmed
empty set of required reviews. Unknown or pending requirements block merge.
## Local validation before GitHub PR submission (`skip_validation`)

By default (`skip_validation = false`), Decapod-managed repositories refuse to
submit GitHub PRs via `decapod workspace publish` (and `decapod setup hook --pre-push`)
until local validation passes green (`LOCAL_VALIDATION_REQUIRED_BEFORE_PR`), even
when remote CI preflights (`validation_github_actions_preflights` or
`validation_buildkite_preflights`) are also configured.

Projects that explicitly want to allow unvalidated or broken PR submissions may
opt in by committing `skip_validation = true` (at the top level, under `[proof]`,
or under `[governance]`) in the accepted base branch's `.decapod/config.toml`.
Candidate branches cannot self-authorize `skip_validation = true` beyond the
accepted base policy (`POLICY_SELF_AUTHORIZATION_REJECTED`). When active,
`workspace publish` emits an explicit warning and never fabricates a passing
validation proof.

## Cooperative shared-claim policy

`[governance].allow_basic_shared_claims` defaults to `false`. A project may set
it to `true` in the main repository's `.decapod/config.toml` to allow a
basic-trust agent to join an existing task with a different primary owner as a
secondary owner. This setting affects the local backend's `todo.claim.shared`
verified-trust threshold only. It does not raise the stored trust level, allow
untrusted agents, create a primary claim, weaken a stronger trust requirement,
or bypass approval, dependency or other gates. Cloud-backed claims do not use
this policy. The false default is omitted when Decapod serializes config;
older versions may reject a config that explicitly contains the new field.

This is a cooperative local policy, not authentication. An independently
accepted main policy can enable the switch, and agent labels can be impersonated. The
config fingerprint in an audit record shows the bytes used, not who edited them
or who invoked the claim. The main repository config is read rather than the
candidate workspace config; if the main root cannot be resolved or the config
is malformed, oversized, a symlink or not a regular file, the opt-in fails
closed. This feature does not defend against hostile processes with the same
filesystem or datastore access.

A successful use records the asserted agent and primary owner labels, task and
config SHA-256 in a `policy.basic_shared_claim.used` event in the ownership
transaction. Each operation snapshots config before acquiring the write lock;
a change after that snapshot may not stop an in-flight claim. Turning the flag
off prevents later uses but does not remove existing secondary owners. This is
not an audited grant of verified trust or proof of human approval.
"#
}

fn plan_revision_contract() -> &'static str {
    r#"### `decapod govern plan` contract revisions

- Plan acceptance applies to the recorded execution contract. A real change to
  title, intent, task bindings, proof hooks, questions, stop conditions,
  contradictions, deferrals, scope constraints, or phase/gate definitions returns
  the plan to `DRAFT` and clears all phase and gate progress, including timestamps.
  Phase ordering can make later evidence depend on earlier definitions, so a
  revision conservatively requires replay of every declared phase.
- Exact no-op updates preserve acceptance and progress. Spec-review records are
  retained, including unresolved human decisions; their independent content-bound
  review rules still apply.
- After a material edit, review the revised contract and use the separate
  `decapod govern plan approve` transition. Editing and accepting a changed
  contract in the same low-level patch is rejected without writing the document.
  An explicit state transition remains a declared approval, not authenticated
  proof of a human identity or semantic correctness.
- `enter-phase` and `exit-phase` require an approved or executing plan. Completing
  phases cannot promote a draft or annotating plan to `DONE`. Reapproval does not
  restore progress erased by a contract revision; satisfy the current gates and
  replay the phases in declaration order.
- Execution and publication reject `DONE` plans with incomplete phases and
  completed phases with unsatisfied gates. These structural checks supplement
  exact-candidate validation and do not substitute for actual proof execution."#
}

/// Authored local-profile guidance is part of generated schema output too;
/// regeneration must not erase the supported consumer contract.
fn repository_readiness_contract() -> &'static str {
    include_str!("../../../docs/agent/repository-readiness.md")
}

fn calculate_sha256(path: &Path) -> Result<String, error::DecapodError> {
    let content = std::fs::read(path).map_err(error::DecapodError::IoError)?;
    let hash = Sha256::digest(&content);
    Ok(format!("{hash:x}"))
}

/// Get cached checksum for OVERRIDE.md
fn get_cached_checksum(repo_root: &Path) -> Option<String> {
    let checksum_path = repo_root
        .join(".decapod")
        .join("managed")
        .join("override.checksum");
    std::fs::read_to_string(checksum_path).ok()
}

/// Cache checksum for OVERRIDE.md
fn cache_checksum(repo_root: &Path, checksum: &str) -> Result<(), error::DecapodError> {
    let checksum_path = repo_root
        .join(".decapod")
        .join("managed")
        .join("override.checksum");
    // Ensure generated directory exists
    if let Some(parent) = checksum_path.parent() {
        std::fs::create_dir_all(parent).map_err(error::DecapodError::IoError)?;
    }
    std::fs::write(checksum_path, checksum).map_err(error::DecapodError::IoError)
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "docs",
        "type": "object",
        "properties": {
            "list": {
                "type": "null",
                "description": "List all embedded Decapod methodology documents"
            },
            "show": {
                "type": "string",
                "description": "Display a specific embedded document"
            },
            "ingest": {
                "type": "null",
                "description": "Dump all embedded constitution for agentic ingestion"
            },
            "search": {
                "type": "object",
                "description": "Return scoped constitution fragments for a problem query",
                "properties": {
                    "query": { "type": "string" },
                    "op": { "type": "string" },
                    "path": { "type": "array", "items": { "type": "string" } },
                    "tag": { "type": "array", "items": { "type": "string" } },
                    "limit": { "type": "integer" },
                    "format": { "type": "string", "enum": ["text", "json"] }
                }
            },
            "override": {
                "type": "object",
                "description": "Validate and cache OVERRIDE.md checksum",
                "properties": {
                    "force": {
                        "type": "boolean",
                        "description": "Force re-cache even if unchanged"
                    }
                }
            }
        }
    })
}

/// Generated governance guidance must survive `docs build` without restoring
/// retired split-file authorities or encouraging end-of-run reconstruction.
fn governance_artifacts_contract() -> &'static str {
    r#"# Runtime Checkpoints and Recovery

Runtime journals use the existing canonical datastore. They do not replace Git
as the authority for authored governance or grant publication readiness.
Workunit mutations require an initialized local runtime (`decapod init`). A
missing or partial policy store fails before any workunit journal append.

- `decapod todo journal checkpoint` records the selected store's current task
  state as an explicit baseline or current checkpoint
- `decapod todo journal verify` inspects integrity without repairing state
- `decapod todo journal restore --expected-current-digest <digest>` verifies
  the complete chain and the observed live-state precondition before restoring
  an absent or known predecessor projection; divergent authority is preserved
- `decapod todo transfer export --id <id> --to <receiver> --output <private-file>`
  seals a previously yielded standalone local task and exports at most 4 MiB
  of task-scoped provenance; only the actor that yielded it can export
- `decapod todo transfer recover --id <id> --transfer-id <id> --output <new-file>`
  republishes the identical durable artifact after interrupted publication
- `decapod todo transfer import --input <private-file> --expected-digest <sha256:digest> --accept-source-transfer`
  requires operator-authenticated source handoff, matching GitHub origin and
  receiver, fetched source commit, and absent destination identity/history.
  Imported proof is historical; claim, orientation and local proof are required.
  Connected/shared tasks, replay and conflicting authority fail closed. Source
  sealing is local cooperative enforcement, not global exclusivity across clones.
- `decapod govern workunit checkpoint --task-id <id> --operation-id <id>`
  records a checkpoint, with optional `--expected-generation <n>`
- `decapod govern workunit journal-status --task-id <id>` inspects the journal,
  JSON projection, `proof_status` (`proven`, `not_proven`, `stale`, `absent`),
  and split-store audit records; `recover --task-id <id>` restores the exact
  recorded manifest without refreshing verification
- `decapod govern workunit resume --task-id <id> --operation-id <id>` checks
  current execution authority before continuing, with the same optional
  generation precondition
- `decapod govern workunit converge [--task-id <id>] [--dry-run]` inspects or
  archives a separately initialized workspace-local datastore as `not_proven`
  audit history (`WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED`) without promoting
  split-store records to `VERIFIED`, converging the workspace onto the canonical
  atomic store

- `decapod govern trajectory checkpoint --run-id <id> --checkpoint-id <id>`
  records bounded source, intent, plan, trajectory, task custody, and policy
  bindings; repeat `--approval-id <id>` for explicit required approval references
- `decapod govern trajectory verify-resume --run-id <id> --checkpoint-id <id>`
  rechecks those bindings and current approval validity without mutating them

An approval reference never issues a grant. Resume requires live task custody
and current dependency readiness. Checkpoint-only commits may descend from the
captured commit; branch changes, rewinds, changed source, or changed authority
require review and a fresh checkpoint. Existing execution checkpoints cannot
silently drop required approval references.

Reuse an operation ID only for an identical request. A failed file publication
may follow a successful durable journal append; inspect status and reconcile
that operation rather than submitting a changed request with the old ID. Legacy
baseline records describe observed current state, not reconstructed prior
history. Neither successful replay nor a readable manifest proves current
source, task, approval, or validation freshness. Full `decapod validate` and the
governed publisher retain their existing independent proof requirements.

# Governance Artifact Ownership

`.decapod/governance.json` is the sole tracked governance document. Its logical
plan, trajectory, validation, and claims sections share normalized
intent and epoch records. Health Engine operational claims remain separate in
`.decapod/data/decapod.db`; workunit runtime manifests live in `.decapod/data/workunits/`.
Do not hand-edit either control-plane authority.

Use `decapod govern artifacts migrate` for lossless legacy adoption and
`begin-pr --id <change> --base-branch <branch>` for an explicit new-PR boundary.
Normal `workspace ensure`, `agent.init`, and validation initialize a proven fresh
worktree branch from the embedded governance template and current claimed task.
The plan starts DRAFT and the trajectory has no checks or completion proof; only
actual successful validation writes a receipt. Protected refs and read-only
status/inventory never trigger initialization. Repeats, renames, and rebases keep
the active change identity and journal. Dirty inherited or ambiguous context
fails closed rather than being overwritten.
The boundary requires discarded state to be recoverable from Git, keeps explicit
unresolved obligations, and leaves accepted completed claims in Git history.
Use `claim` for actual current-PR claims and `resolve-obligation` with proof
references to retire a carried obligation explicitly. Status and
`verify-checkpoints` are read-only and never migrate state.

Populate in order: stable PR identity → intent/scope plan → actual current claims
and planned checks → work/evidence trajectory → validation → staged-material
checkpoint per commit. Persist meaningful boundaries as work progresses; do not
wait until the final response or repeatedly rewrite unchanged content.

Before each authored commit, stage code/spec changes, run
`decapod govern artifacts checkpoint --id <unique-id> --summary "..." --proof-ref <evidence>`,
then stage governance.json and commit. Publication checks exact material and
cumulative checkpoint preservation across the entire commit graph, including merges.
Checkpoint IDs are immutable within the active PR. Repeating an ID succeeds
without a write only when the summary, normalized proof-reference set, and
current material digest match its original record. Different code, governed
inputs, summary, or proof references return `GOVERNANCE_CHECKPOINT_ID_CONFLICT`
without replacing history. Record changed work with a new ID. This check runs
under the existing governance-document lock; independent history verification
still rejects erased or rewritten records in authored commits.

For an exact one-file commit, first commit the current workstream journal with
the usual checkpoint. Stage the single material path, then attach a checkpoint
trailer using the same one-line text as the Git commit subject:

```sh
subject='Fix the parser edge case'
trailer="$(decapod govern artifacts checkpoint --id parser-fix --summary "$subject" --trailer)" &&
  git commit -m "$subject" --trailer "$trailer"
```

The trailer command leaves the canonical journal unchanged. History verification
recomputes the full staged material digest from the commit, checks its subject,
first parent and workstream, and verifies that exactly one material path changed.
Use the cumulative journal checkpoint for governance changes and merges. A
controller that supports commit trailers must run the ordinary publication gate.

Historical inspection is available without task acquisition:
`verify-checkpoints --base-branch <accepted> --head-ref <source> --target-base <target> --format json`
reports exact commits, material obligations and recovery dispositions. A missing
historical checkpoint remains unproven; a new tip checkpoint cannot prove it.
The report always says `publication_ready=false` because it is not full validation.
To recover work, preserve the source branch, acquire a new task and a fresh
workspace from the accepted target, then use
`record-history-recovery --source-ref <immutable-source> --reason <rationale>`.
This records present-time gap custody, not an authorized exception. Review and
reauthor selected source, review specs, checkpoint and commit the observation.
Only after that archive exists may `resolve-obligation` record the current
recovery disposition with evidence references. Preserve the old unproven
history; never fabricate its checkpoints or treat a decision label as authority.
When a Git merge (`MERGE_HEAD` present) leaves `.decapod/governance.json`
conflicted or with a trajectory/custody hash mismatch, run
`decapod govern artifacts reconcile-merge` before committing the merge. It
reads immutable commit states (`HEAD`, `MERGE_HEAD`, `merge-base --all`),
refuses non-merge states or conflicting unaccepted PR authority, preserves
complete active journal history and failed/missing proof states, and recomputes
canonical trajectory hashes without fabricating passing proof.
`inventory --claims-note "..."` records a current-PR checkpoint, not a fake claim
or a policy-history append. `inventory --compact` performs lossless legacy
normalization. Neither surface repairs malformed evidence by overwriting it.
"#
}

#[cfg(test)]
mod governance_contract_tests {
    use super::governance_artifacts_contract;

    #[test]
    fn generated_contract_preserves_normalized_population_order() {
        let contract = governance_artifacts_contract();
        assert!(
            contract.contains("`.decapod/governance.json` is the sole tracked governance document")
        );
        assert!(!contract.contains(".decapod/governance/claims.json"));
        assert!(!contract.contains("oversized research ledger"));
        assert!(contract.contains("todo journal restore --expected-current-digest"));
        assert!(contract.contains("trajectory verify-resume"));
        assert!(contract.contains("GOVERNANCE_CHECKPOINT_ID_CONFLICT"));
        let ordered = [
            "stable PR identity",
            "intent/scope plan",
            "actual current claims",
            "planned checks",
            "work/evidence trajectory",
            "validation → staged-material",
            "checkpoint per commit",
        ];
        let mut end = contract.find("Populate in order:").unwrap();
        for part in ordered {
            let found = contract[end..]
                .find(part)
                .unwrap_or_else(|| panic!("Missing ordered step {part}"));
            end += found + part.len();
        }
        assert!(contract.contains("Persist meaningful boundaries as work progresses"));
        assert!(contract.contains("not a fake claim"));
        assert!(
            contract.contains("Read operations never")
                || contract.contains("read-only and never migrate")
        );
    }
}

#[cfg(test)]
mod touched_path_tests {
    use super::{DocsCli, DocsCommand};
    use clap::Parser;
    use std::path::PathBuf;

    #[derive(Parser)]
    struct DocsParser {
        #[command(flatten)]
        docs: DocsCli,
    }

    #[test]
    fn touched_keeps_each_argv_path_whole() {
        let paths = [
            "./a path with spaces.rs",
            "./tab\tand\nnewline.rs",
            "./--help",
            "./second.rs",
        ];
        let args = ["docs", "build", "--touched"].into_iter().chain(paths);
        let parsed = DocsParser::try_parse_from(args).unwrap();
        let DocsCommand::Build {
            touched: Some(touched),
        } = parsed.docs.command
        else {
            panic!("expected touched paths")
        };
        assert_eq!(touched, paths.map(PathBuf::from));
    }

    #[cfg(unix)]
    #[test]
    fn touched_preserves_non_utf8_filename_bytes() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        let path = OsString::from_vec(b"./non-utf8-\xff.rs".to_vec());
        let parsed = DocsParser::try_parse_from([
            OsString::from("docs"),
            OsString::from("build"),
            OsString::from("--touched"),
            path.clone(),
        ])
        .unwrap();
        let DocsCommand::Build {
            touched: Some(touched),
        } = parsed.docs.command
        else {
            panic!("expected touched paths")
        };
        assert_eq!(touched, [PathBuf::from(path)]);
    }
}

#[cfg(test)]
mod validation_contract_tests {
    #[test]
    fn generated_docs_preserve_plan_revision_and_consumer_readiness_contracts() {
        let plan = super::plan_revision_contract();
        assert!(plan.contains("returns\n  the plan to `DRAFT`"));
        assert!(plan.contains("Exact no-op updates preserve acceptance and progress"));
        let consumer = super::repository_readiness_contract();
        assert!(consumer.contains("repo.pr-readiness.v1"));
        assert!(consumer.contains("repository_local_readiness"));
        assert!(consumer.contains("reviewed_commands_digest"));
        assert!(consumer.contains("repository_proof_exec"));
        assert!(consumer.contains("not execution of GitHub Actions"));
    }

    #[test]
    fn canonical_readiness_guidance_assigns_execution_and_preserves_controller_blockers() {
        let contract = super::readiness_contract();
        assert!(contract.contains("Once source and required governance material are ready, checkpoint and commit the candidate, then run plain `decapod validate`"));
        assert!(contract.contains("Validation owns configured build prerequisites and tests"));
        assert!(contract.contains("do not run a separate manual build or shadow preflight"));
        for body in [contract, super::readiness_config_contract()] {
            assert!(body.contains("CONTROLLER_CONTRACT_UNSUPPORTED"));
            assert!(
                body.contains("identifies an unsupported carrier, protocol or accepted executor")
            );
            assert!(body.contains("Rerunning the same controller, repinning configuration or running a manual build cannot resolve"));
            assert!(body.contains("independently supported controller"));
            assert!(body.contains("preserve the blocker if none is available"));
            assert!(body.contains("No automatic controller replacement is performed"));
        }
    }
}

fn auto_container_command_contract() -> &'static str {
    r#"### `decapod auto container run`

- **Delegated cgroup parent (`#1820`):** Accepts an optional `--cgroup-parent <path-or-slice>` flag (or `DECAPOD_CONTAINER_CGROUP_PARENT` environment variable; CLI flag takes precedence) and passes `--cgroup-parent` to the container runtime while keeping `--cpus`, `--memory`, and `--pids-limit` enforced. Cgroups are never disabled.
- **Fail-closed validation:** Only canonical absolute cgroup hierarchy paths (e.g. `/delegated/decapod`, without the `/sys/fs/cgroup` mount prefix, trailing slashes, empty segments, `.` or `..` traversal, whitespace, control characters, or metacharacters) and systemd slice names (`*.slice`) are accepted. Invalid values fail closed with `container_invalid_cgroup_parent` before touching the container runtime.
- **Rootless Podman `cgroupfs` auto-detection:** When neither `--cgroup-parent` nor `DECAPOD_CONTAINER_CGROUP_PARENT` is set and local `podman info` reports rootless `cgroupfs` on cgroup v2 (`serviceIsRemote: false`), Decapod inspects `/proc/self/cgroup` and selects the deepest non-root writable ancestor under `/sys/fs/cgroup` whose `cgroup.subtree_control` enables `cpu`, `memory`, and `pids` without traversing symlinks.
- **Diagnostics:** OCI/cgroupfs permission errors (`crun`/`runc` `cannot set limits without cgroups`, `/sys/fs/cgroup` permission denied) return `container_cgroup_permission_denied` with delegated cgroup parent remediation, distinct from `container_workspace_permission_denied`."#
}

fn legacy_todo_recovery_contract() -> &'static str {
    r#"## `decapod todo journal reconcile-legacy`

Review the canonical main repository's quiesced local legacy TODO input before
normal startup without opening live `todo.db` directly. Default retirement
accepts only empty/no-schema input and a byte-identical canonical copy; other
layouts remain blocked unless explicitly exported, quarantined, or imported.
The returned review digest binds source/canonical bytes, Unix identities/modes,
policy and actor. Apply using `--expected-review sha256:<digest>` under an
active local session and the explicit canonical `todo.legacy.reconcile` grant:
- `--prepare-only` persists an unresolved operation while preserving the source.
- `--export <PATH>` non-destructively exports a deterministic JSON inspection
  bundle (tasks, events, conflicts, digests) to a new file without mutating
  either datastore.
- `--quarantine` archives any reviewed legacy store (`logically_equivalent`,
  `divergent`, `unmatched`, `corrupt`) to `todo.db.legacy-recovery-v1.archive`
  and retires `todo.db` without mutating canonical `decapod.db`.
- `--import-missing` imports only missing legacy tasks into canonical
  `decapod.db` with verified task-journal checkpoints when ZERO conflicting task
  IDs exist; conflicts fail closed (`LEGACY_TODO_CONFLICT_BLOCKED`) without
  silent overwrites.
Resume with the same apply command after interruption; never edit its receipt to
assert success. Responses keep `publication_ready=false` and
`completion_proven=false`, including committed replays. See
`docs/architecture/legacy-todo-recovery.md` for bounds and limits."#
}

fn legacy_todo_recovery_config_contract() -> &'static str {
    r#"## Explicit legacy TODO retirement permission

`governance.rbac.legacy_todo_reconcile_roles = ["maintainer"]` grants only
`todo.legacy.reconcile` to actors holding that role in the canonical main
repository's `actor_roles`. It defaults to empty and is separate from journal
repair, maintenance and validation bypass. Worktree-only edits cannot grant it.
The versioned physical recovery command supports empty input/exact canonical
copies only, requires an active local session for apply, and never establishes
task completion or publication readiness. Actor labels and policy files remain
in the local host's trust domain; protect them independently when needed."#
}

fn capability_contracts_command_contract() -> &'static str {
    r#"### `decapod capabilities contracts`

- **Intent:** Deterministic, read-only inspection of composed service capability contracts (`Decapod -> Dactyl -> Propodus`) for schema, operation, auth scope, revision, policy-copy, prestate, shared-invariant, and two-step fault/severed-ack drift before governed admission.
- **Usage:** `decapod capabilities contracts [--fixture] [--contract <PATH>] [--dir <PATH>] [--format text|json]` (also via RPC `interop.capability_contracts`).
- **Offline isolation:** Never requires network calls or Darkmatter credentials; unrelated local offline repositories remain unaffected and usable (`local_offline_usable=true`, Cloud capability marked `unsupported`).
- **Validation gate:** When `.decapod/contracts/capability_contract.json` exists, `decapod validate` checks it against accepted host policy and fails closed on drift, dropped negative cases, or self-certification (`SELF_VERIFICATION_REJECTED`).

### `decapod capabilities parity`

- **Intent:** Deterministic, read-only inspection of the versioned Local vs Cloud logical operation and evidence parity matrix (`decapod.cloud-parity-matrix.v1`), including explicit enumeration of unsupported Cloud operations and placement opacity boundaries.
- **Usage:** `decapod capabilities parity [--dir <PATH>] [--format text|json]` (also via RPC `interop.cloud_parity`).
- **No blanket parity / no local SQLite fallback:** Reports supported logical operations separately from Cloud-unsupported operations (`todo.claim.shared`, `todo.edit`, `todo.comment`, `todo.archive`, `todo.transfer.export_import`, `todo.journal.reconcile_legacy`, `qa.verify.commit`, `data.database.maintenance`) and never creates or touches `.decapod/data/decapod.db`."#
}

fn constitution_overlay_command_contract() -> &'static str {
    r#"### `decapod constitution get` & `decapod constitution overlay`

- **4-Layer Precedence Order (`#877`):** `1. binary_embedded` -> `2. organization_overlay` (explicit local path under `[context.organization_overlay]` or verified imported cache `.decapod/managed/organization-overlay.json`) -> `3. repository_project_override` (`.decapod/OVERRIDE.md`) -> `4. task_context_projection` (strictly non-authoritative projection).
- **Overridability & Fail-Closed Enforcement:** Organization directives specify `overridable`, `extend_only` (rejects weakening via `ORG_OVERLAY_EXTEND_ONLY_WEAKENING_REJECTED`), or `non_overridable` (rejects any `.decapod/OVERRIDE.md` override via `ORG_OVERLAY_NON_OVERRIDABLE_CONFLICT`).
- **Verification & Offline Use:** `decapod constitution overlay status [--format text|json]` inspects trust (`verified_signature`, `verified_digest`, `local_configured`, `tampered`) and freshness (`fresh`, `offline_cached`, `stale`). `verify` fails closed on invalid, tampered, stale, or conflicting overlays. `import <PATH>` verifies and caches bundles locally for disconnected offline execution; `clear` removes the imported cache.
- **No Secret Leakage:** `organization_private` directives retain hash provenance in context capsules while redacting private policy text from portable context bundles (`ORG_OVERLAY_PRIVATE_LEAK_REJECTED`).
- **RPC:** `constitution.get` (`resolved: true`) and `constitution.overlay.status` (read-only)."#
}

fn action_security_command_contract() -> &'static str {
    r#"## Independently Authorized Execution and Causal Witnesses (`decapod action`, `#2031`, `#2032`, `#2145`)

- **Orientation & Status:** `decapod action status [--task-id <ID>] [--format json|text]` (RPC: `action.status`) inspects the accepted `[security]` enforcement profile (`cooperative`, `host_mediated`, or `oci_confined`), active durable flow taint, witnessed vs unwitnessed candidate files, and current security readiness blockers without mutating state.
- **Host Conformance Matrix:** `decapod action matrix [--format json|text]` (RPC: `action.matrix`) emits the versioned `decapod.host-enforcement-matrix.v1` classifying `observed_oci_isolation`, `observed_host_mediated`, `cooperative_adapter_only`, `simulated_profile`, and `unmediated_bypass`.
- **Kernel-Mediated Execution:** `decapod action write --task-id <ID> --path <REL> (--content <TEXT> | --from-file <PATH>) --purpose <TEXT>` and `decapod action exec --task-id <ID> [--image <IMG>] [--target <REL>] --purpose <TEXT> -- <ARGV...>` invoke the authoritative three-step kernel sequence (`action.admit` -> `action.execute_confined` -> `action.reconcile`) so pre-action admission, rootless OCI or atomic host-mediated execution, causal `KernelExecutionWitness` persistence, and atomic `ActionEffectReceipt` reconciliation are bound to live custody and accepted policy.
- **Four-Question Audit:** `decapod action audit [--task-id <ID>] [--format json|text]` (RPC: `action.audit`) evaluates the composite Intent, Custody, Trajectory, and Proof invariant (`decapod.four-question-audit.v1`) against current repository state.
- **Validation & Publication Enforcement:** Under `host_mediated` or `oci_confined`, `decapod validate` and `decapod workspace publish` fail closed whenever an authored candidate file lacks a matching authoritative reconciled causal execution witness (`SECURITY_UNWITNESSED_MUTATION`), an execution claim is left unreconciled (`SECURITY_UNRECONCILED_EXECUTION`), an adverse receipt is unremediated (`SECURITY_ADVERSE_RECEIPT`), or a candidate attempts to weaken accepted `[security]`, `[custody]`, or `[governance]` policy (`SECURITY_POLICY_DOWNGRADE`)."#
}

fn inquisition_command_contract() -> &'static str {
    r#"### Native Zero-Write Causal Inquisitions (`decapod inquisition ...`, `#2447`)

- **Commands & RPCs:** `decapod inquisition {impact,coverage,root-cause,delivery-chain,handoff}` (and `decapod observe inquisition ...`, RPC `inquisition.{impact,coverage,root_cause,delivery_chain,handoff}`, MCP `decapod_inquisition_*`) execute strictly read-only causal queries over the 22-entity, 6-stratum `decapod.causal-graph.v1` evidence model.
- **Physical zero-write invariant:** Runs against a consistent WAL snapshot (`PRAGMA query_only = ON`) with zero mutations to SQLite, WAL/SHM, traces, files, or Git; receipts unconditionally assert `read_only = true`, `authoritative = false`, and `grants_current_readiness = false`.
- **Epistemic zero-fabrication honesty:**
  - `impact`: deterministic blast-radius rings (`direct_code`, `transitive_code`, `governance_and_spec`, `verification_and_release`) plus explicit `unmapped_changed_paths` and `STRUCTURAL_OBSERVATION_ABSENT` disclosure when code-graph observations are absent.
  - `coverage`: 6-bucket partition (`covered_verified`, `covered_unverified`, `uncovered_in_scope`, `unmapped_evidence`, `stale_evidence`, `unknown_scope`) with exact integer denominators (`ratio_numerator`, `ratio_denominator`) and zero synthetic percentages when the denominator is zero or unobserved.
  - `root-cause`: ranked competing causal hypotheses bound to temporal, scope, and metric evidence; retracts contradicted claims and emits explicit `cause_unknown` abstention when evidence is missing, stale, or contradictory.
  - `delivery-chain`: deterministic 8-link custody grading (`intent -> task -> workspace -> code_change -> checkpoint -> validation -> artifact -> release_deployment`) pinning `first_broken_link` on the earliest broken, missing, or stale link.
  - `handoff`: emits zero-transcript `PortableContextBundleV2` (`decapod.portable-context-bundle.v2`) carrying commit anchor, active intent, verified vs unverified claims, ADR `RejectedAlternative` records, `lesson -> regression_task` bindings, scoped open obligations with bounded keyset pagination (`--max-obligations-per-page <1..=128>`, `--continuation-cursor <CURSOR>`, RPC `max_obligations_per_page` / `continuation_cursor`, MCP `decapod_inquisition_handoff`), explicit 4-way source coverage (`complete | partial | unavailable | denied`), unresolved assumptions, and abstention signals (`#2447`, `#2881`)."#
}

fn observe_causal_graph_contract() -> &'static str {
    r#"### Causal SDLC Graph & Local Observation Ingestion (`decapod observe {graph,ingest}`, `#2446`)

- **Read-only graph projection:** `decapod observe graph [--commit <SHA>] [--stratum <STRATUM>] [--format json|text]` (RPC `observe.causal_graph`) projects `decapod.causal-graph.v1` with dual SHA-1 (40-hex) / SHA-256 (64-hex) `(repo_id, commit_sha, hash_alg, branch, tag)` anchoring, bi-temporal `TemporalFacets`, explicit `unanchored_sha` diagnostics for malformed/missing SHAs, and `grants_current_readiness = false`.
- **Local-first zero-egress observation ingestion:** `decapod observe ingest (--file <PATH> | --stdin)` (RPC `observe.ingest`) ingests bounded (`<= 256 KiB`, TTL `1..=31536000` seconds) external observations keyed by `(extension_id, subject_key)` into lazily initialized local tables enforcing SQLite `CHECK(grants_readiness = 0)`, externalizing payloads `> 4 KiB` to `storage_components`, rejecting raw secrets/credentials (`OBSERVATION_SECRET_DETECTED`), performing zero network egress, and failing closed (`OBSERVATION_REMOTE_TRANSPORT_DELEGATED`) on hosted remote backends."#
}
fn observe_simulate_command_contract() -> &'static str {
    r#"### Pre-merge counterfactual simulation (`decapod observe simulate`, RPC `inquisition.simulate`, `#2460`)

- **Zero-write guarantee:** `decapod observe simulate [--base <REF> --head <REF>] [--patch <FILE>] [--request <JSON>] [--dir <PATH>] [--format json|text]` and RPC `inquisition.simulate` execute strictly read-only without mutating working trees, Git refs, or `.decapod/data`.
- **Epistemic honesty:** Reports use schema `decapod.simulation-report.v1` with `epistemic_label="CounterfactualEstimate"`, `authoritative=false`, `grants_readiness=false`, `bypasses_decapod_validate=false`, `mutates_repository=false`, integer basis-point scores/bounds (`0..=10000`), and mandatory non-empty `unobserved_disclosures`. `decapod observe simulate-verify --report <FILE>` fails closed if any invariant or digest is violated."#
}

fn attest_command_contract() -> &'static str {
    r#"### Federated post-quantum attestation & 30-year archival custody (`decapod attest`, RPC `attest.verify_upstream`, `#2463`)

- **Selective disclosure:** `decapod attest publish --input <JSON> [--seal] [--retention-years 30] [--out <FILE>]` produces a `decapod.federated-attestation.v1` envelope (or `decapod.archival-seal.v1` seal) with dual Git SHA-1/SHA-256 commit anchors, Merkle commitments over disclosed and redacted claims, native Ed25519 signatures, and NIST FIPS 203/204/205 (`ML-KEM`, `ML-DSA`, `SLH-DSA`) hybrid custody descriptors.
- **Offline verification:** `decapod attest verify-upstream --artifact <FILE> [--policy <FILE>]` and RPC `attest.verify_upstream` verify payloads, Merkle roots, Ed25519 signatures, PQ transcript bindings, and append-only renewal chains completely offline without access to upstream private source or trajectories.
- **Archival rollover:** `decapod attest renew --seal <FILE> --reason <REASON> --pq-alg <ALG> --pq-public-key-sha256 <DIGEST>` appends hash-chained key-rotation or algorithm-migration links across 10–30+ year horizons without mutating `genesis_payload_sha256`."#
}

fn wave6_governance_contracts() -> &'static str {
    r#"## Autonomous Maintenance & Formal Verification Lanes (`decapod govern maintenance`, `decapod govern formal`, `#2461`, `#2462`)

- **Policy-bounded autonomous maintenance (`#2461`):** `decapod govern maintenance verify-contract --program <FILE>` and `decapod govern maintenance evaluate --program <FILE> --state <FILE> --candidate <FILE>` (RPC: `maintenance.evaluate`) enforce `decapod.maintenance-program.v1` across `cve_remediation`, `flaky_test_quarantine_and_fix`, `iac_drift_reconciliation`, and `pq_crypto_migration` using exact-integer `u64`/`u128` budgets, canonical path allowlists, monotonic retry ceilings, consecutive-failure and stale-baseline circuit breakers, full causal lineage, mandatory `decapod_validate`, and `auto_merged=false`.
- **Formal verification proof lane (`#2462`):** `decapod govern formal verify --artifact <FILE> [--dir <PATH> | --context <FILE>]` (RPC: `verify.lane.formal`) evaluates `decapod.formal-proof.v1` proof carriers (`kani`, `tla_plus`, `verus`, `lean`, `property_symbolic`) under `VerifyLaneClass::FormalProof`, enforcing strict 5-way `FormalVerificationOutcome` honesty (`unproven`, `counterexample_found`, `proof_obligation_discharged`, `solver_timeout`, `solver_unavailable` — timeouts and unavailable solvers never count as discharged), automatic invalidation to `unproven` when any guarded file's SHA-256 digest diverges, and `grants_validation_or_release_readiness=false`."#
}

fn security_config_contract() -> &'static str {
    r#"## Accepted Security Enforcement Policy (`[security]`)

`[security]` in `.decapod/config.toml` configures repository-level mediation requirements:

- `enforcement_profile`: `"cooperative"` (default backwards-compatible mode; never promoted to kernel-enforced), `"host_mediated"` (requires `observed_host_mediated` or stronger causal witnesses for authored candidate changes), or `"oci_confined"` (requires `observed_oci_isolation` rootless OCI execution with `--network=none`, `--cap-drop=ALL`, `--read-only`, and live runtime inspection).
- `required_action_classes`: explicit list of governed action classes (`workspace_write`, `process_exec`, `network_egress`, `vcs_mutation`, `remote_publication`, `credential_access`).
- `allowed_write_subpaths`: optional repository-relative subpath allowlist enforced by kernel admission.
- `allowed_egress_hosts`: exact non-wildcard host allowlist for mediated network egress (default empty = deny all).
- `require_causal_witness`: always `true` under `host_mediated` and `oci_confined` (cannot be disabled).
- `require_forge_protection`: requires independently verified forge protection for governed remote publication.
- `oci_image`: optional default OCI image for `oci_confined`.

Accepted base policy is authoritative: candidate branches cannot weaken `security.enforcement_profile`, disable `require_causal_witness` or `require_forge_protection`, remove required action classes, widen `allowed_egress_hosts` or `allowed_write_subpaths`, weaken `custody.isolation`, remove `governance.protected_paths` / `governance.approval_categories`, or add `governance.rbac.validation_bypass_roles`."#
}

fn federation_group_command_contract() -> &'static str {
    r#"### Federated Repository Groups (`decapod group`, `#2448`)

- **Manifest (`decapod.federation.group.v1`):** Deterministic TOML/JSON manifest (`decapod-group.toml`, `.decapod/federation-group.toml`, or JSON parity, plus optional offline Ed25519-signed bundle verification) declaring member repositories, typed cross-repo edges (`contract`, `artifact`, `iac`, `runtime`), and ordered `release_trains`.
- **Zero-Egress Read-Only Discovery:** `decapod group init|discover|status` scans local workspace checkouts strictly read-only, recording independent per-repo `(repo_id, commit_sha, hash_alg, branch, tag, tree_sha)` watermarks with `atomic_global_snapshot: false` and explicit `unobserved`/`stale` disclosures.
- **Bounded Cross-Repo Inquisition:** `decapod group convergence|blast-radius|lineage` (RPC: `observe.group.convergence`, `observe.group.blast_radius`, `observe.group.lineage`) evaluate cross-repo drift, release-train stage readiness, and transitive impact across at most 4 hops.
- **Non-Spoofing Provenance & Receipts:** Canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` refs and `decapod group verify-receipt` (RPC: `group.verify_receipt`) enforce `grants_downstream_readiness: false`; upstream receipts act strictly as input preconditions and never weaken downstream `decapod validate` or `CompositionalAuthority`."#
}

fn supply_chain_command_contract() -> &'static str {
    r#"### Supply-Chain SBOM, Provenance & Runtime Digest Verification (`decapod supply-chain`, `#2451`)

- **Zero-Egress Static SBOM (`supply_chain.sbom.v1`):** `decapod supply-chain sbom` (RPC: `observe.supply_chain`) performs a local-only read of `Cargo.lock`, `go.sum`, `package-lock.json`, and `Dockerfile` / `.decapod/managed/Dockerfile.decapod` digest pins, emitting bounded (`<= 256 KiB`) `ObservationUnitRequest` envelopes.
- **Non-Collapsing 7-State Provenance Taxonomy:** `unverified_source_only`, `lockfile_sbom_only`, `build_witnessed`, `slsa_cosign_verified`, `runtime_digest_matched`, `runtime_drift_detected`, and `runtime_unobserved`. Missing, expired, or unverified provenance never upgrades to verified.
- **Verification & Runtime Binding:** `decapod supply-chain verify|attest|bind-runtime|policy-check` (RPC: `supply_chain.verify`, `supply_chain.bind_runtime`) verify SLSA/in-toto/Sigstore envelopes, match expected vs observed runtime workload digests, and enforce repo-local `[supply_chain]` validation gates."#
}

fn fleet_workforce_command_contract() -> &'static str {
    r#"### Heterogeneous Agent Fleet Custody & Zero-Transcript Handoffs (`decapod fleet`, `#2455`)

- **Fleet Projection & Drift Receipts:** `decapod.fleet-projection.v1` binds harness-agnostic agent/reviewer presence to worktrees, leases, intent anchors, and consumed capsules; `decapod fleet capsule-drift` (RPC: `fleet.capsule_drift`) emits `ContextCapsuleDriftReceipt` (`decapod.context-capsule-drift.v1`) surfacing base-commit, living-spec, policy, and interface drift explicitly.
- **Anti-Flattening `FleetDispute` Arena:** Conflicting claims, leases, or counterexamples on `(repo_id, candidate_sha, requirement_id)` preserve all competing positions without silent overwrite; resolution requires independent execution or distinct human adjudication (`DISPUTE_SELF_ADJUDICATION_FORBIDDEN`).
- **Bounded Zero-Transcript Handoffs (`decapod.handoff-envelope.v2`):** `decapod fleet handoff-compile|handoff-verify` (RPC: `fleet.handoff.verify`) enforce `<= 256 KiB`, atomic `Yielded` lease-generation fencing (`next_minimum_lease_generation = source + 1`), strict `DelegationGrant` narrowing, zero raw conversation transcripts or secrets, and SHA-256 tamper verification.
- **Postmortem Proposals (`decapod.postmortem.v1`):** `decapod fleet postmortem` (RPC: `fleet.postmortem.propose`) emits proposal-only (`auto_applied: false`) links to regression counterexamples, living-spec diff proposals, and remediation todos."#
}

fn delivery_execution_command_contract() -> &'static str {
    r#"### Tri-Mode Delivery Policy, Lifecycle Hooks & BYO Executor Contract (`decapod delivery`, `#2457`)

- **Tri-Mode Policy (`decapod.delivery.policy.v1`):** `decapod delivery policy-eval` (RPC: `delivery.policy.evaluate`) resolves per-`(repo, branch/tag pattern, environment)` delivery posture: `observe_only` (fail-closed default refusing all execution verbs with `DELIVERY_EXECUTION_DISABLED`), `operator_governed_execute` (authorized RBAC/step-up human operators + unexpired exact-SHA `decapod validate` proof + `action.admit`), and `autonomous_hook_delivery` (signed idempotent `decapod.delivery-hook.v1` envelopes strictly after deterministic proof verification, with instant kill-switch fallback to `observe_only`).
- **BYO-Tooling Executor Contract (`decapod.delivery.executor.v1`):** `decapod delivery dispatch|readback` (RPC: `delivery.executor.dispatch`, `delivery.readback.reconcile`) standardize the 5-verb interface (`observe`, `plan`, `execute`, `abort_or_rollback`, `readback`), scrub ambient secret environment variables, and fail ambiguous readbacks closed to `unknown_outcome`.
- **Hash-Chained Receipts (`decapod.delivery.receipt.v1`):** `decapod delivery verify-receipts` (RPC: `delivery.receipt.verify`) verifies unbroken SHA-256 receipt chains and enforces `grants_readiness: false` on every record."#
}

fn supply_chain_and_delivery_config_contract() -> &'static str {
    r#"## Supply-Chain (`[supply_chain]`) and Delivery (`[delivery]`) Policy Sections

- **`[supply_chain]` (`#2451`):** Optional repo-local validation gates (`enabled`, `denied_licenses`, `max_cve_severity` requiring signed VEX exceptions, `require_pinned_dockerfile_digests`, `required_provenance_tiers` per release branch/tag pattern, `provenance_file`, `runtime_binding_file`, `trusted_public_key_hex`). Evaluated during `decapod validate` when `enabled = true`.
- **`[delivery]` (`#2457`):** Optional repo-local `decapod.delivery.policy.v1` declaration (`default_mode` must remain `observe_only`, `global_kill_switch`, and scoped `rules[]` per `(repo_id, ref_pattern, environment)`)."#
}

fn agent_routing_config_contract() -> &'static str {
    r#"## Agent Routing Preferences (`[agent.routing]`, `#2567`, `#2940`)

Optional repository-level defaults declaring preferred primary, secondary, and tertiary agent harness and model routes. Users may override these defaults locally in Darkmatter UI or inline in prompts (for example `"with antigravity"`). Omitting `[agent]` or `[agent.routing]` is valid with zero warnings and defaults to `orchestrator_policy = "primary_first"`. Routing preferences are strictly advisory and never change Decapod kernel authority.

- **`orchestrator_policy`**: Optional string defaulting to `"primary_first"`. Allowed values: `"primary_first"` (route prompts straight to the configured primary orchestrator agent) or `"explicit_only"` (require explicit per-prompt or local UI harness selection).
- **`primary`, `secondary`, `tertiary`**: Optional route slot tables (`AgentRouteTarget`), each with:
  - `harness`: Required non-empty lowercase ASCII slug matching `[a-z0-9._-]+`. Canonical supported harnesses are `"antigravity"`, `"claude"`, `"codex"`, and `"pincher"` (routing directly to NVIDIA NIM and free open-source endpoints); custom/future lowercase ASCII slugs remain accepted.
  - `model`: Optional non-empty trimmed string identifying the preferred model for that harness.
  - `provider`: Optional lowercase ASCII slug identifying the local/provider API dialect (for example `"openai_compatible"`, `"ollama_compatible"`, or `"custom_loopback"`).
  - `endpoint`: Optional trimmed endpoint URL (`http://` loopback only when `local_only = true`; non-loopback endpoints require `https://` with zero embedded userinfo or fragments).
  - `revision`: Optional non-empty trimmed expected model revision pin.
  - `digest`: Optional canonical `sha256:<64 lowercase hex>` expected model digest pin.
  - `local_only`: Optional boolean; when `true`, fails closed if `endpoint` is non-loopback (`127.0.0.1`, `localhost`, and `[::1]` only).

```toml
[agent.routing]
orchestrator_policy = "primary_first"

[agent.routing.primary]
harness = "antigravity"
model = "gemini-2.5-pro"

[agent.routing.secondary]
harness = "claude"
model = "claude-sonnet-4-5"

[agent.routing.tertiary]
harness = "pincher"
model = "meta/llama-3.3-70b-instruct"
```"#
}

fn infer_qualify_local_command_contract() -> &'static str {
    r#"### Local Open-Weight Endpoint Qualification (`decapod infer qualify-local`, `#2940`)

- **Strictly read-only & non-authoritative:** `decapod infer qualify-local --endpoint <URL> --model <ID> [--dialect openai|ollama|custom] [--revision <REV>] [--digest sha256:<HEX>] [--timeout-ms <MS>] [--probe-only] [--format json|text]` runs pre-startup with zero `.decapod/` writes, zero session requirements, and always emits `is_observation_only: true`, `grants_authority: false`, `grants_readiness: false`, and `kernel_authority_unchanged: true`.
- **Loopback-only, no silent fallback, credential-isolated:** Accepts only `http://` loopback targets (`127.0.0.1`, `localhost`, `[::1]`), refuses HTTP `3xx` redirects, enforces bounded request/response byte caps and timeouts, never transmits ambient cloud API keys, and strips model-emitted self-authorization assertions (`publication_ready`, `grants_authority`, `grants_readiness`)."#
}

fn project_plugins_config_contract() -> &'static str {
    r#"## Declarative Project Plugin Pins (`[plugins]`, `#2816`)

Optional repository-level declaration of Marketplace plugins enabled for this project, exact version pins, and explicit canonical provider overrides. Never stores tokens, credentials, or secrets (`MARKET_SYNC_SECRET_FORBIDDEN`).

- **`enabled`**: Optional list of Marketplace listing IDs enabled for this repository (for example `["official.qa-suite", "official.handoff"]`).
- **`pins`**: Optional map of `listing_id = "exact-semver"` version pins synchronized by `decapod plugin sync --repo` without silently altering pins, initiating purchases, or editing user/project configuration.
- **`provider_overrides`**: Optional map of explicit route capability overrides (for example `selective_test = "official.fleet-ops"` to select `official.fleet-ops` `fleet.plan_selective_tests` instead of default `official.qa-suite` `qa.selective_test_plan`).
- **Project-scoped auto-routing:** Legacy extracted CLI/RPC commands auto-route through the governed `decapod.plugin.rpc.v1` host only when the resolved plugin is installed AND explicitly listed in `[plugins].enabled`; preserved `[plugins.pins]` or `[plugins.provider_overrides]` entries alone never activate auto-routing when a plugin is disabled, and globally installed plugins never hijack kernel-only repositories.

```toml
[plugins]
enabled = ["official.qa-suite"]

[plugins.pins]
"official.qa-suite" = "1.0.0"

[plugins.provider_overrides]
selective_test = "official.fleet-ops"
```"#
}
fn verify_admission_command_contract() -> &'static str {
    r#"### Offline Cryptographic Admission Verification (`decapod verify-admission`)

- **Pure offline verification:** `decapod verify-admission --receipt <PATH> --trust-root <PATH> --candidate-commit <SHA> --candidate-tree <SHA> --accepted-base-commit <SHA> --accepted-base-tree <SHA> --target-ref <REF> --policy-digest <SHA256> --manifest-digest <SHA256> --release-fingerprints-digest <SHA256> --checkpoints-digest <SHA256> [--now-epoch <SECS>] [--format json|text]` verifies a detached `decapod.admission-receipt-envelope.v1` against a pinned public trust root with zero network calls and zero repository writes.
- **Fail-closed cryptographic binding:** Verifies SHA-256 public-key fingerprint continuity, active trust-root lifecycle state, key epoch currency, canonical lexicographically sorted payload digest, domain-separated signature (`ed25519`, `ecdsa_p256_sha256`, or hybrid PQ), non-empty canonical `sha256:` evidence digests, validity window, and byte-for-byte candidate/base/policy/manifest/release-fingerprint/checkpoint equality; exits `0` on valid admission and non-zero with a typed `ADMISSION_*` error code on any tamper or mismatch."#
}

fn verify_envelope_command_contract() -> &'static str {
    r#"### Verification Depth Envelopes & AI/ML Lineage (`decapod verify-envelope`, `#2452`)

- **Read-only evaluation:** `decapod verify-envelope evaluate --input <FILE> [--format json|text]` and `decapod verify-envelope ai-lineage --input <FILE> [--format json|text]` (RPC: `verify.envelope.evaluate`) perform zero repository mutations and always report `grants_readiness: false`.
- **Anti-masking & 5-state freshness:** Retry passes MUST emit `flaky_pass_on_retry` (never overwritten as clean pass); Chaos/DR drills preserve `Verified | Stale | Failing | Unobserved | NotApplicable` without fabricating green when unexecuted.
- **AI/ML lineage gates (`decapod.ai-lineage.v1`):** Refuse mutable floating tags (`latest`), stale vector indexes, `silent_model_routing: true`, `auto_promotion_enabled: true`, and keep LLM-as-judge / probabilistic evaluations strictly `InferredHypothesized` (non-authoritative)."#
}

fn data_gov_command_contract() -> &'static str {
    r#"### Schema Compatibility & Metadata-Only PII/Egress Governance (`decapod data-gov`, `#2453`)

- **Schema diff proofs:** `decapod data-gov schema-diff --schema-format <sql|protobuf|openapi3|json_schema|graphql> --before <FILE> --after <FILE>` classifies diffs into `additive_safe | breaking_wire_or_lock | unknown_requires_review` and fails closed absent approval, backup receipt, and expand-contract obligations.
- **Zero row sampling:** `decapod data-gov classify` and `decapod data-gov egress-audit` (RPC: `data_gov.evaluate`) inspect field-name metadata and declared sinks/allowlists exclusively (`row_sampling_performed: false`); wildcard egress allowlists and disallowed sensitive log sinks fail closed."#
}

fn meter_command_contract() -> &'static str {
    r#"### Neutral Exact-Integer Commit-Correlated Resource Metering (`decapod meter`, `#2453`)

- **Lossless integer accounting:** `decapod meter record|ingest-focus|report|regression-check` (RPC: `observe.resource_accounting`) uses exact `u64`/`u128` counters (zero floats, zero commercial pricing logic) correlated to `(commit_sha, branch, tag, iac_apply_ref)`.
- **Counter honesty:** Preserves `Measured | EmptyDenominator | Incomplete | Unobserved` distinctly and never silently reports `0` for unobserved counters."#
}

fn identity_command_contract() -> &'static str {
    r#"### Principal Contracts, Compositional RBAC/ABAC/ReBAC & Federation (`decapod identity`, `#2456`)

- **Principal contract (`decapod.principal.v1`):** `decapod identity principal --input <FILE> --now-unix <N>` enforces `zero_static_keys: true` and short-lived leases for `NonHumanAgent` and `Workload` principals plus instant monotonic revocation fencing across delegating humans.
- **Compositional authz & federation:** `decapod identity authz` and `decapod identity federation` (RPC: `identity.authz.evaluate`) evaluate fail-closed default-deny RBAC/ABAC/ReBAC (`allow | deny | abstain_requires_authority`), peer-approved JIT elevation, and zero-secret bidirectional OIDC/SAML/SPIFFE/X.509 claims."#
}

fn scorecard_command_contract() -> &'static str {
    r#"### Evidence-Backed Engineering Maturity Scorecards (`decapod scorecard`, `#2459`)

- **Read-only evaluation:** `decapod scorecard evaluate|eval|explain|rubric [--dir <PATH>] [--rubric <FILE>] [--evidence <FILE>] [--min-tier <TIER>] [--format json|text]` (RPC: `observe.scorecard`) never mutates repository files or `.decapod/data/`.
- **Exact denominators & strict min-tier ceiling:** Compiles exact `pass/total` integer ratios (`unobserved (0/0)` with zero synthetic percentages on empty denominators), enforces `Failing < Unobserved < Bronze < Silver < Gold < Platinum` group ceilings, rejects un-digested self-reported passes, and always sets `grants_readiness: false`."#
}

// ============================================================================
// Embedded Binary Changelog Reader (`changelog_reader`: `decapod docs changelog`)
// ============================================================================

pub const CHANGELOG_REPORT_SCHEMA: &str = "decapod.changelog-reader.v1";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangelogNotice {
    pub severity: String,
    pub category: String,
    pub version: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangelogRelease {
    pub version: String,
    pub date: Option<String>,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangelogReport {
    pub schema_version: String,
    pub running_version: String,
    pub repo_recorded_version: Option<String>,
    pub active_repo_backend: Option<String>,
    pub update_check_status: String,
    pub latest_crates_version: Option<String>,
    pub update_available: bool,
    pub upgrade_hint: Option<String>,
    pub releases_included: usize,
    pub notices: Vec<ChangelogNotice>,
    pub releases: Vec<ChangelogRelease>,
}

/// Parse Keep-a-Changelog sections (`## [x.y.z](...) - YYYY-MM-DD` or `## [x.y.z] - YYYY-MM-DD`).
pub fn parse_embedded_changelog(raw: &str) -> Vec<ChangelogRelease> {
    let mut releases: Vec<ChangelogRelease> = Vec::new();
    let mut current: Option<ChangelogRelease> = None;
    let mut current_section = String::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## [") {
            if let Some(prev) = current.take() {
                releases.push(prev);
            }
            let Some((ver_part, after_bracket)) = rest.split_once(']') else {
                continue;
            };
            let ver = ver_part.trim();
            if ver.eq_ignore_ascii_case("unreleased") || ver.is_empty() {
                continue;
            }
            let date = after_bracket
                .rsplit_once(" - ")
                .map(|(_, d)| d.trim().to_string())
                .filter(|d| !d.is_empty());
            current_section.clear();
            current = Some(ChangelogRelease {
                version: ver.to_string(),
                date,
                entries: Vec::new(),
            });
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix("### ") {
            current_section = sec.trim().to_string();
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ")
            && let Some(ref mut rel) = current
        {
            let entry = if current_section.is_empty() {
                item.trim().to_string()
            } else {
                format!("[{}] {}", current_section, item.trim())
            };
            rel.entries.push(entry);
        }
    }
    if let Some(prev) = current {
        releases.push(prev);
    }
    releases
}

fn parse_semver_tuple(v: &str) -> Option<(u64, u64, u64)> {
    let clean = v.trim().trim_start_matches('v');
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn is_version_newer(candidate: &str, baseline: &str) -> bool {
    match (parse_semver_tuple(candidate), parse_semver_tuple(baseline)) {
        (Some(c), Some(b)) => c > b,
        _ => false,
    }
}

fn detect_repo_recorded_version(repo_root: &Path) -> Option<String> {
    for name in ["AGENTS.md", "GEMINI.md", "CLAUDE.md", "CODEX.md"] {
        let p = repo_root.join(name);
        if let Ok(raw) = std::fs::read_to_string(p) {
            for line in raw.lines().take(5) {
                if let Some(rest) = line.trim().strip_prefix("<!-- decapod-release:")
                    && let Some(ver) = rest.strip_suffix("-->")
                {
                    let trimmed = ver.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

fn extract_changelog_notices(
    releases: &[ChangelogRelease],
    active_backend: Option<&str>,
    update_available: bool,
    running_version: &str,
    latest_version: Option<&str>,
) -> Vec<ChangelogNotice> {
    let mut notices = Vec::new();
    if update_available && let Some(latest) = latest_version {
        notices.push(ChangelogNotice {
            severity: "warning".to_string(),
            category: "update_available".to_string(),
            version: latest.to_string(),
            message: format!(
                "Newer Decapod release v{latest} is published on crates.io (running v{running_version}). Inform the user or run `decapod session acquire` with `repo.session_auto_update = true` / `cargo install decapod`."
            ),
        });
    }
    for rel in releases {
        for entry in &rel.entries {
            let lower = entry.to_ascii_lowercase();
            let category = if lower.contains("sunset") || lower.contains("removed") {
                Some(("warning", "sunset"))
            } else if lower.contains("deprecat") {
                Some(("warning", "deprecation"))
            } else if lower.contains("breaking") {
                Some(("warning", "breaking_change"))
            } else if lower.contains("config.toml")
                || lower.contains("backend = \"state\"")
                || lower.contains("migrate")
            {
                Some(("info", "config_migration"))
            } else {
                None
            };
            if let Some((severity, cat)) = category {
                notices.push(ChangelogNotice {
                    severity: severity.to_string(),
                    category: cat.to_string(),
                    version: rel.version.clone(),
                    message: entry.clone(),
                });
            }
        }
    }
    if active_backend == Some("sqlite") || active_backend == Some("local_legacy_sqlite") {
        notices.push(ChangelogNotice {
            severity: "info".to_string(),
            category: "feature_opt_in".to_string(),
            version: running_version.to_string(),
            message: "Legacy SQLite `.decapod/data/decapod.db` is active. Cut over to Git-native `[repo] backend = \"local\"` (`<repo>.decapod` Memoria sidecar) via `decapod state migrate --dry-run` then `decapod state migrate` without losing existing local data.".to_string(),
        });
    }
    notices
}

/// Build a structured `ChangelogReport` from the binary's embedded changelog and optional
/// crates.io update check outcome.
pub fn build_changelog_report(
    repo_root: Option<&Path>,
    since: Option<&str>,
    limit: usize,
    update_check_status: &str,
    latest_crates_version: Option<&str>,
) -> ChangelogReport {
    let running_version = env!("CARGO_PKG_VERSION").to_string();
    let repo_recorded_version = repo_root.and_then(detect_repo_recorded_version);
    let active_repo_backend = repo_root.and_then(|root| {
        crate::cli::DecapodProjectConfig::load(root)
            .ok()
            .map(|c| c.repo.effective_backend().as_str().to_string())
    });
    let notice_backend_key = repo_root.and_then(|root| {
        let cfg = crate::cli::DecapodProjectConfig::load(root).ok()?;
        let logical = cfg.repo.effective_backend();
        if logical.is_sqlite() {
            Some("sqlite")
        } else if logical.is_local() && crate::core::state_runtime::is_sqlite_project(root) {
            Some("local_legacy_sqlite")
        } else {
            Some(logical.as_str())
        }
    });

    let raw = assets::get_embedded_changelog().unwrap_or_default();
    let all_releases = parse_embedded_changelog(&raw);
    let effective_since = since.or(repo_recorded_version.as_deref());
    let bounded_limit = limit.clamp(1, 25);

    let filtered: Vec<ChangelogRelease> = if let Some(since_ver) = effective_since {
        let newer: Vec<ChangelogRelease> = all_releases
            .iter()
            .filter(|r| is_version_newer(&r.version, since_ver))
            .take(bounded_limit)
            .cloned()
            .collect();
        if newer.is_empty() {
            all_releases.into_iter().take(bounded_limit).collect()
        } else {
            newer
        }
    } else {
        all_releases.into_iter().take(bounded_limit).collect()
    };

    let update_available =
        latest_crates_version.is_some_and(|latest| is_version_newer(latest, &running_version));
    let upgrade_hint = if update_available {
        latest_crates_version.map(|latest| {
            format!(
                "Upgrade v{running_version} -> v{latest}: enable `[repo] session_auto_update = true` and run `decapod session acquire`, or run `cargo install decapod --locked`."
            )
        })
    } else {
        None
    };

    let notices = extract_changelog_notices(
        &filtered,
        notice_backend_key,
        update_available,
        &running_version,
        latest_crates_version,
    );

    ChangelogReport {
        schema_version: CHANGELOG_REPORT_SCHEMA.to_string(),
        running_version,
        repo_recorded_version,
        active_repo_backend,
        update_check_status: update_check_status.to_string(),
        latest_crates_version: latest_crates_version.map(str::to_string),
        update_available,
        upgrade_hint,
        releases_included: filtered.len(),
        notices,
        releases: filtered,
    }
}

/// Print the embedded changelog & update report in `text` or `json` format.
pub fn run_changelog_cli(
    since: Option<&str>,
    limit: usize,
    format: &str,
    update_check_status: &str,
    latest_crates_version: Option<&str>,
) -> Result<(), error::DecapodError> {
    let repo_root = std::env::current_dir()
        .ok()
        .and_then(|d| find_repo_root(&d).ok());
    let report = build_changelog_report(
        repo_root.as_deref(),
        since,
        limit,
        update_check_status,
        latest_crates_version,
    );
    if format.eq_ignore_ascii_case("json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        );
        return Ok(());
    }

    println!(
        "Decapod changelog_reader (binary v{})",
        report.running_version
    );
    if let Some(ref repo_ver) = report.repo_recorded_version {
        println!("  Repo entrypoint release: v{repo_ver}");
    }
    if let Some(ref backend) = report.active_repo_backend {
        println!("  Active [repo].backend:   {backend}");
    }
    println!(
        "  crates.io update check:  {} (latest: {})",
        report.update_check_status,
        report
            .latest_crates_version
            .as_deref()
            .unwrap_or("unobserved")
    );
    if let Some(ref hint) = report.upgrade_hint {
        println!("  Upgrade available:       {hint}");
    }
    if !report.notices.is_empty() {
        println!("\nActionable Notices ({}):", report.notices.len());
        for n in &report.notices {
            println!(
                "  [{}][{}][v{}] {}",
                n.severity, n.category, n.version, n.message
            );
        }
    }
    println!("\nRecent Releases ({}):", report.releases.len());
    for rel in &report.releases {
        let date = rel.date.as_deref().unwrap_or("undated");
        println!("  ## [{}] - {}", rel.version, date);
        for item in rel.entries.iter().take(8) {
            println!("    - {item}");
        }
        if rel.entries.len() > 8 {
            println!("    - ... ({} more entries)", rel.entries.len() - 8);
        }
    }
    Ok(())
}
