//! Carry a reviewed strict inventory across accepted version-only releases.

use super::{Options, ProfileDeclaration, ProofConfiguration, RuntimeBudget, SourceInventory};
use super::{git, hash, profile, text};
use crate::core::{init_reconciliation, release_metadata};
use std::io;

const CARGO_INPUTS: [&str; 2] = ["Cargo.toml", "Cargo.lock"];
const MAX_RELEASE_TRANSITIONS: &str = "--max-count=8";

pub(super) fn reviewed_declaration(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    base: &str,
    head: &str,
    configuration: &ProofConfiguration,
    accepted: &ProofConfiguration,
    sources: &SourceInventory,
) -> io::Result<Option<ProfileDeclaration>> {
    let Some(declaration) = configuration.required_profile.as_ref() else {
        return Ok(None);
    };
    if !configuration.validation_github_actions_preflights
        || !accepted.validation_github_actions_preflights
        || declaration.id != profile::REQUIRED_PROFILE
        || Some(declaration) != accepted.required_profile.as_ref()
    {
        return Ok(None);
    }
    let current_digest = sources.digest().map_err(io::Error::other)?;
    if current_digest == declaration.reviewed_sources_digest {
        return Ok(None);
    }

    // Compare all discovery roots, including deleted sources and case aliases.
    // A candidate cannot use historical release metadata to change the build
    // contract accepted at the current target.
    let pathspecs: Vec<_> = init_reconciliation::SOURCE_DIRECTORIES
        .iter()
        .chain(init_reconciliation::SOURCE_FILES)
        .chain(profile::catalog_source_paths())
        .map(|path| format!(":(icase,literal){path}"))
        .collect();
    let mut source_delta = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--name-only",
        "-z",
        base,
        head,
        "--",
    ];
    source_delta.extend(pathspecs.iter().map(String::as_str));
    if !git(options, budget, &source_delta)?.is_empty() {
        return Ok(None);
    }

    // Walk only accepted first-parent transitions that touched the Cargo
    // inputs. Ordinary accepted commits between releases can keep the pin.
    let history = text(git(
        options,
        budget,
        &[
            "log",
            "--first-parent",
            MAX_RELEASE_TRANSITIONS,
            "--format=%H",
            base,
            "--",
            CARGO_INPUTS[0],
            CARGO_INPUTS[1],
        ],
    )?)?;
    let cargo = |revision: &str, path: &str| {
        String::from_utf8(git(
            options,
            budget,
            &["show", &format!("{revision}:{path}")],
        )?)
        .map_err(io::Error::other)
    };
    let mut previous_inventory = sources.clone();
    for release in history.lines() {
        let parents = text(git(
            options,
            budget,
            &["show", "-s", "--format=%P", release],
        )?)?;
        let Some(parent) = parents.split_ascii_whitespace().next() else {
            break;
        };
        if !metadata_paths_only(options, budget, parent, release)? {
            break;
        }
        let old_manifest = cargo(parent, CARGO_INPUTS[0])?;
        let new_manifest = cargo(release, CARGO_INPUTS[0])?;
        let old_lock = cargo(parent, CARGO_INPUTS[1])?;
        let new_lock = cargo(release, CARGO_INPUTS[1])?;
        let Some((old, new)) =
            release_metadata::version_only_manifest(&old_manifest, &new_manifest)
        else {
            break;
        };
        if !release_metadata::version_only_lock(&old_lock, &new_lock, &old, &new)
            || CARGO_INPUTS
                .into_iter()
                .zip([&new_manifest, &new_lock])
                .any(|(path, contents)| {
                    previous_inventory.files.get(path) != Some(&hash(contents.as_bytes()))
                })
        {
            break;
        }
        for (path, contents) in CARGO_INPUTS.into_iter().zip([old_manifest, old_lock]) {
            previous_inventory
                .files
                .insert(path.into(), hash(contents.as_bytes()));
        }
        if previous_inventory.digest().map_err(io::Error::other)?
            == declaration.reviewed_sources_digest
        {
            // Only planning uses this equivalent declaration. The real source
            // inventory and current candidate remain the evidence subjects.
            return Ok(Some(ProfileDeclaration {
                id: declaration.id.clone(),
                reviewed_sources_digest: current_digest,
            }));
        }
    }
    Ok(None)
}

fn metadata_paths_only(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    parent: &str,
    release: &str,
) -> io::Result<bool> {
    let changes = text(git(
        options,
        budget,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--raw",
            "-z",
            parent,
            release,
            "--",
        ],
    )?)?;
    let mut fields = changes.split_terminator('\0');
    let mut paths = Vec::new();
    while let Some(metadata) = fields.next() {
        let header: Vec<_> = metadata.split_ascii_whitespace().collect();
        let [":100644", "100644", _, _, "M"] = header.as_slice() else {
            return Ok(false);
        };
        let Some(path @ ("Cargo.toml" | "Cargo.lock" | "CHANGELOG.md")) = fields.next() else {
            return Ok(false);
        };
        paths.push(path);
    }
    Ok(CARGO_INPUTS.iter().all(|path| paths.contains(path)))
}
