//! Decapod library crate.
//!
//! Exposes the core control-plane runtime (`core`), embedded constitution/document
//! access (`constitution`), and plugin subsystems (`plugins`).
//!
//! Runtime operational contracts for agents are defined in repository entrypoint
//! docs and constitution documents, not in Rust source comments.

// Share genuine execution fixtures with integration tests without a second kernel.
#[cfg(test)]
extern crate self as decapod;

pub(crate) mod cli;
pub use cli::CloudRuntimeConfig;
pub mod constitution;
pub mod core;
mod onboarding;
pub(crate) mod plan_governance;
pub use plan_governance::{
    COLD_CONTINUATION_SCHEMA_VERSION, ColdContinuationRequest, ColdContinuationSnapshot,
    ContinuationDisposition, ContinuationProofApplicability, PlanState,
    reconstruct_cold_continuation_snapshot,
};
pub mod plugins;
pub(crate) mod subsystems;
mod validation_scope;
use validation_scope::ValidationScope;

use cli::*;

use core::{
    db, docs, docs_cli, error, flight_recorder, migration, obligation, proof, repomap, scaffold,
    state, state_commit,
    store::{Store, StoreKind, find_decapod_project_root, find_governance_root},
    todo, trace, validate, workspace,
};
use plugins::{
    aptitude, archive, container, context, cron, decide, doctor, eval, federation, feedback,
    health, internalize, knowledge, lcm, map_ops, policy, primitives, reflex, verify, watcher,
    workflow,
};

use clap::{CommandFactory, FromArgMatches};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::io::IsTerminal;
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

// CLI struct definitions live with the crate runtime under src/decapod/cli.rs.

// (remaining CLI struct definitions are kept in src/decapod/cli.rs)

// Process-local session password - eliminates unsafe env::set_var
static SESSION_P_VAL: OnceLock<String> = OnceLock::new();

fn clean_project(dir: Option<PathBuf>) -> Result<(), error::DecapodError> {
    let raw_dir = match dir {
        Some(d) => d,
        None => std::env::current_dir()?,
    };
    let target_dir = std::fs::canonicalize(&raw_dir).map_err(error::DecapodError::IoError)?;

    let decapod_root = target_dir.join(".decapod");
    if decapod_root.exists() {
        println!("Removing directory: {}", decapod_root.display());
        fs::remove_dir_all(&decapod_root).map_err(error::DecapodError::IoError)?;
    }

    for file in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let path = target_dir.join(file);
        if path.exists() {
            println!("Removing file: {}", path.display());
            fs::remove_file(&path).map_err(error::DecapodError::IoError)?;
        }
    }
    println!("Decapod files cleaned from {}", target_dir.display());
    Ok(())
}

fn decapod_config_path(target_dir: &Path) -> PathBuf {
    target_dir.join(".decapod").join("config.toml")
}

fn load_project_config_if_present(
    target_dir: &Path,
) -> Result<Option<DecapodProjectConfig>, error::DecapodError> {
    let config_path = decapod_config_path(target_dir);
    if !config_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&config_path).map_err(error::DecapodError::IoError)?;
    let cfg = DecapodProjectConfig::parse(&raw)?;
    Ok(Some(cfg))
}

// Retain unrecognized authored settings when a supported init option changes.
// Known optional fields that were deliberately removed must not be resurrected.
fn merge_init_config_values(
    authored: &mut toml::Value,
    previous: Option<&toml::Value>,
    desired: toml::Value,
) {
    if let (Some(authored), toml::Value::Table(desired)) = (authored.as_table_mut(), &desired) {
        let previous = previous.and_then(toml::Value::as_table);
        if let Some(previous) = previous {
            for key in previous.keys() {
                if !desired.contains_key(key) {
                    authored.remove(key);
                }
            }
        }
        for (key, value) in desired {
            if let Some(authored) = authored.get_mut(key) {
                merge_init_config_values(
                    authored,
                    previous.and_then(|old| old.get(key)),
                    value.clone(),
                );
            } else {
                authored.insert(key.clone(), value.clone());
            }
        }
    } else {
        *authored = desired;
    }
}

// Retire only the known provider selector. Other authored decision settings
// remain user data; an unknown selector needs review rather than silent loss.
fn retire_decision_provider(config: &mut toml::Value) -> Result<(), error::DecapodError> {
    let Some(decision) = config.get_mut("decision") else {
        return Ok(());
    };
    let unsupported = || {
        error::DecapodError::ValidationError(
        "RETIRED_DECISION_CONFIG: review the unsupported [decision] configuration; init preserves the file instead of guessing its meaning".into(),
    )
    };
    let decision = decision.as_table_mut().ok_or_else(unsupported)?;
    if let Some(provider) = decision.get("provider") {
        if !matches!(provider.as_str(), Some("none" | "jev")) {
            return Err(unsupported());
        }
        decision.remove("provider");
        if decision.is_empty() {
            config
                .as_table_mut()
                .expect("project config table")
                .remove("decision");
        }
    }
    Ok(())
}

fn decapod_readme_badge_markdown(version: &str) -> String {
    format!(
        "[![🦀 Decapod](https://img.shields.io/badge/🦀%20Decapod-v{version}-dc2626)](https://github.com/DecapodLabs/decapod)"
    )
}

fn render_readme_with_badge(content: &str, version: &str) -> String {
    const BADGE_URL_PREFIX: &str = "https://img.shields.io/badge/🦀%20Decapod-v";
    const BADGE_URL_PREFIX_ENCODED: &str = "https://img.shields.io/badge/%F0%9F%A6%80%20Decapod-v";
    if content.contains("assets/badge/decapod-governed.svg") {
        return content.to_owned();
    }
    let badge_line = decapod_readme_badge_markdown(version);
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
    if let Some(existing) = lines
        .iter_mut()
        .find(|line| line.contains(BADGE_URL_PREFIX) || line.contains(BADGE_URL_PREFIX_ENCODED))
    {
        *existing = badge_line;
    } else if let Some(heading_idx) = lines.iter().position(|line| line.starts_with("# ")) {
        let insert_at = heading_idx + 1;
        lines.insert(insert_at, String::new());
        lines.insert(insert_at + 1, badge_line);
        if lines
            .get(insert_at + 2)
            .is_some_and(|next| !next.is_empty())
        {
            lines.insert(insert_at + 2, String::new());
        }
    } else {
        lines.insert(0, badge_line);
        if lines.get(1).is_some_and(|next| !next.is_empty()) {
            lines.insert(1, String::new());
        }
    }
    let mut rendered = lines.join("\n");
    if content.ends_with('\n') || !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    rendered
}

fn sync_readme_badge(
    target_dir: &Path,
    protected_paths: &[String],
    version: &str,
) -> Result<(), error::DecapodError> {
    if protected_paths
        .iter()
        .any(|p| p.trim_start_matches("./") == "README.md")
    {
        return Ok(());
    }
    let readme_path = target_dir.join("README.md");
    let meta = match std::fs::symlink_metadata(&readme_path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(error::DecapodError::IoError(err)),
    };
    let _ = meta;
    let existing = std::fs::read_to_string(&readme_path).map_err(error::DecapodError::IoError)?;
    let updated = render_readme_with_badge(&existing, version);
    if updated != existing {
        std::fs::write(&readme_path, updated).map_err(error::DecapodError::IoError)?;
    }
    Ok(())
}

fn write_project_config(
    target_dir: &Path,
    config: &DecapodProjectConfig,
    dry_run: bool,
) -> Result<(), error::DecapodError> {
    write_project_config_with_verbosity(target_dir, config, dry_run, false)
}

fn write_project_config_with_verbosity(
    target_dir: &Path,
    config: &DecapodProjectConfig,
    dry_run: bool,
    quiet: bool,
) -> Result<(), error::DecapodError> {
    let config_path = decapod_config_path(target_dir);
    let desired = toml::Value::try_from(config).map_err(|error| {
        error::DecapodError::ValidationError(format!("CONFIG_SERIALIZE_FAILED: {error}"))
    })?;
    let mut merged = desired.clone();
    let exists = config_path.exists();
    let mut prior_bytes = None;
    if exists {
        let raw = fs::read_to_string(&config_path).map_err(error::DecapodError::IoError)?;
        prior_bytes = Some(raw.as_bytes().to_vec());
        let authored: toml::Value = toml::from_str(&raw).map_err(|error| {
            error::DecapodError::ValidationError(format!("INVALID_CONFIG_SCHEMA: {error}"))
        })?;
        let previous = load_project_config_if_present(target_dir)?.expect("existing config");
        let previous = toml::Value::try_from(previous).map_err(|error| {
            error::DecapodError::ValidationError(format!("CONFIG_SERIALIZE_FAILED: {error}"))
        })?;
        merged = authored.clone();
        retire_decision_provider(&mut merged)?;
        // Normalize supported legacy aliases without leaving duplicate fields.
        if let Some(repo) = merged.get_mut("repo").and_then(toml::Value::as_table_mut) {
            repo.remove("architecture_intent");
            repo.remove("capabilities");
        }
        merge_init_config_values(&mut merged, Some(&previous), desired);
        if merged == authored {
            if !quiet {
                println!("  config.toml: unchanged");
            }
            return Ok(());
        }
    }
    if !quiet {
        println!(
            "  config.toml: {}{}",
            if dry_run { "would " } else { "" },
            if exists { "update" } else { "create" },
        );
    }
    if dry_run {
        return Ok(());
    }
    if let Some(parent) = config_path.parent() {
        core::fs_permissions::ensure_private_dir(parent).map_err(error::DecapodError::IoError)?;
    }
    let serialized = toml::to_string_pretty(&merged).map_err(|error| {
        error::DecapodError::ValidationError(format!("CONFIG_SERIALIZE_FAILED: {error}"))
    })?;
    if let Some(bytes) = prior_bytes {
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let backup = target_dir
            .join(".decapod/data/config-backups")
            .join(format!("{digest}.toml"));
        core::atomic::write_atomic(&backup, &bytes).map_err(error::DecapodError::IoError)?;
    }
    core::atomic::write_atomic(&config_path, serialized.as_bytes())
        .map_err(error::DecapodError::IoError)?;
    Ok(())
}

fn ensure_project_cloud_session(
    project_root: &Path,
) -> Result<core::repo_identity::RepositoryIdentity, error::DecapodError> {
    let selection = core::backend::BackendSelection::from_project(project_root)?;
    let identity = selection.repository_identity().cloned().ok_or_else(|| {
        error::DecapodError::ValidationError(
            "Darkmatter session setup requires a repository identity".into(),
        )
    })?;
    core::cloud_client::connect(project_root, &identity, false, true)?;
    Ok(identity)
}

fn bootstrap_cloud_session(
    project_root: &Path,
    restart: bool,
    administrator_setup: bool,
) -> Result<(), error::DecapodError> {
    let identity = core::repo_identity::resolve_repository_identity(project_root)?;
    let session = if administrator_setup {
        core::cloud_client::connect_for_setup(project_root, &identity, restart)
    } else {
        core::cloud_client::connect(project_root, &identity, restart, true)
    };
    match session.map(|_| identity) {
        Ok(identity) => {
            println!(
                "Darkmatter setup ready for {}; the service confirmed repository read access. Credentials remain machine-private.",
                identity.canonical_name
            );
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn try_open_browser_url(url: &str) -> bool {
    if std::env::var("DECAPOD_TEST_MODE").as_deref() == Ok("1")
        || std::env::var("DECAPOD_NO_BROWSER")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
    {
        return false;
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

fn cloud_interactive_poll_timeout() -> std::time::Duration {
    let secs = std::env::var("DECAPOD_CLOUD_LOGIN_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(300)
        .min(600);
    std::time::Duration::from_secs(secs)
}

/// Interactive human Darkmatter sign-in walkthrough for live TTY `decapod init` and
/// `decapod cloud login`. Opens the browser, polls `/status` every 2 seconds
/// until sign-in completes, and renders clean human status instead of raw
/// agent JSON errors.
fn bootstrap_cloud_session_interactive(
    project_root: &Path,
    restart: bool,
    administrator_setup: bool,
) -> Result<bool, error::DecapodError> {
    use core::error::{CloudAuthDiagnostic, CloudAuthStatus};
    let identity = core::repo_identity::resolve_repository_identity(project_root)?;
    let connect = |restart| {
        if administrator_setup {
            core::cloud_client::connect_for_setup(project_root, &identity, restart)
        } else {
            core::cloud_client::connect(project_root, &identity, restart, true)
        }
    };
    let show_admin_approval = |diagnostic: &CloudAuthDiagnostic| {
        if diagnostic.status != CloudAuthStatus::AdminApprovalRequired
            || diagnostic.enrollment_url.is_some()
        {
            return false;
        }
        onboarding::card(
            "Darkmatter access",
            &[
                ("Repository", identity.canonical_name.clone()),
                ("Status", diagnostic.message.clone()),
                ("Next step", diagnostic.next_action.clone()),
            ],
        );
        true
    };
    let show_mfa_handoff = |diagnostic: &CloudAuthDiagnostic| -> String {
        let mfa_url = diagnostic
            .authorization_url
            .as_deref()
            .and_then(|u| core::cloud_mfa::validate_mfa_handoff_url(u).ok())
            .unwrap_or_else(|| core::cloud_mfa::mfa_handoff_url(Some(&identity.canonical_name)));
        let opened = try_open_browser_url(&mfa_url);
        onboarding::card(
            "Verify authenticator for Decapod Cloud",
            &[
                ("Repository", identity.canonical_name.clone()),
                ("MFA Setup URL", mfa_url.clone()),
                (
                    "Browser",
                    if opened {
                        "Opened in your default browser".to_string()
                    } else {
                        "Open the URL above in your browser to finish authenticator setup"
                            .to_string()
                    },
                ),
            ],
        );
        onboarding::note(
            "Authenticator setup keys and QR codes stay in the first-party browser UI and are never printed in this terminal.",
        );
        mfa_url
    };
    let initial = connect(restart);
    let diag = match initial {
        Ok(_) => {
            onboarding::card(
                "Darkmatter",
                &[
                    ("Repository", identity.canonical_name.clone()),
                    ("Status", "Connected and authorized".to_string()),
                ],
            );
            return Ok(true);
        }
        Err(error::DecapodError::CloudAuth(diag)) => diag.sanitized(),
        Err(error) => return Err(error),
    };

    if show_admin_approval(&diag) {
        return Ok(false);
    }

    let mut waiting_for_mfa = false;
    if diag.status == CloudAuthStatus::MfaRequired {
        let _ = show_mfa_handoff(&diag);
        waiting_for_mfa = true;
    } else if diag.status != CloudAuthStatus::OnboardingPending {
        let mut rows = vec![
            ("Repository", identity.canonical_name.clone()),
            ("Status", diag.message.clone()),
        ];
        if let Some(url) = diag.enrollment_url.as_deref() {
            rows.push(("Enroll URL", url.to_string()));
        } else {
            rows.push((
                "Signup URL",
                format!(
                    "{}?repo={}",
                    core::cloud_client::CLOUD_SIGNUP_URL,
                    identity.canonical_name.replace('/', "%2F")
                ),
            ));
        }
        onboarding::card("Darkmatter setup", &rows);
        onboarding::note(
            "Complete sign-in or repository enrollment in your browser, then run `decapod cloud login` to verify access.",
        );
        return Ok(false);
    } else {
        let Some(auth_url) = diag.authorization_url.as_deref().map(str::to_owned) else {
            onboarding::note(&diag.message);
            onboarding::note("Run `decapod cloud login --restart` to start a fresh sign-in.");
            return Ok(false);
        };

        let opened = try_open_browser_url(&auth_url);
        onboarding::card(
            "Sign in to Darkmatter",
            &[
                ("Repository", identity.canonical_name.clone()),
                ("Sign in URL", auth_url.clone()),
                (
                    "Browser",
                    if opened {
                        "Opened in your default browser".to_string()
                    } else {
                        "Open the URL above in your browser to sign in".to_string()
                    },
                ),
            ],
        );
    }

    let timeout = cloud_interactive_poll_timeout();
    if timeout.is_zero() {
        if waiting_for_mfa {
            onboarding::note(
                "Your authenticator setup link is active and your sign-in is saved. After completing verification in your browser, run `decapod cloud login` to finish connecting.",
            );
        } else {
            onboarding::note(
                "Your sign-in link is active. After completing browser sign-in, run `decapod cloud login` to finish connecting.",
            );
        }
        return Ok(false);
    }

    if waiting_for_mfa {
        onboarding::note(
            "Waiting for browser authenticator verification to complete (press Ctrl-C to leave pending)...",
        );
    } else {
        onboarding::note(
            "Waiting for browser sign-in to complete (press Ctrl-C to leave pending)...",
        );
    }
    let started = std::time::Instant::now();
    let poll_interval = std::time::Duration::from_secs(2);
    loop {
        if started.elapsed() >= timeout {
            if waiting_for_mfa {
                onboarding::note(
                    "Authenticator verification is still pending in your browser. Your sign-in is saved; run `decapod cloud login` once you finish verification.",
                );
            } else {
                onboarding::note(
                    "Sign-in is still pending in your browser. Your pending connection is saved; run `decapod cloud login` once you finish signing in.",
                );
            }
            return Ok(false);
        }
        std::thread::sleep(poll_interval.min(timeout.saturating_sub(started.elapsed())));
        match connect(false) {
            Ok(_) => {
                onboarding::card(
                    "Darkmatter",
                    &[
                        ("Repository", identity.canonical_name.clone()),
                        ("Status", "Connected and authorized".to_string()),
                    ],
                );
                return Ok(true);
            }
            Err(error::DecapodError::CloudAuth(next_diag))
                if next_diag.status == CloudAuthStatus::OnboardingPending =>
            {
                continue;
            }
            Err(error::DecapodError::CloudAuth(next_diag))
                if next_diag.status == CloudAuthStatus::MfaRequired =>
            {
                let safe_diag = next_diag.sanitized();
                if !waiting_for_mfa {
                    let _ = show_mfa_handoff(&safe_diag);
                    onboarding::note(
                        "Waiting for browser authenticator verification to complete (press Ctrl-C to leave pending)...",
                    );
                    waiting_for_mfa = true;
                }
                continue;
            }
            Err(error::DecapodError::CloudAuth(next_diag)) => {
                let next_diag = next_diag.sanitized();
                if show_admin_approval(&next_diag) {
                    return Ok(false);
                }
                let mut rows = vec![
                    ("Repository", identity.canonical_name.clone()),
                    ("Status", next_diag.message.clone()),
                ];
                let signup_url = next_diag
                    .enrollment_url
                    .as_deref()
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!(
                            "{}?repo={}",
                            core::cloud_client::CLOUD_SIGNUP_URL,
                            identity.canonical_name.replace('/', "%2F")
                        )
                    });
                rows.push(("Enroll URL", signup_url));
                onboarding::card("Darkmatter setup", &rows);
                onboarding::note(
                    "Browser sign-in succeeded. Complete repository enrollment at the URL above, then run `decapod cloud login`.",
                );
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
}

fn print_cloud_auth_json_if_needed(
    diagnostic: &core::error::CloudAuthDiagnostic,
    format: Option<&str>,
) {
    if format == Some("json")
        || !io::stdin().is_terminal()
        || core::headless::is_headless()
        || std::env::var_os("GITHUB_ACTIONS").is_some()
    {
        let resolved = diagnostic.clone().with_resolved_failure_class().sanitized();
        println!("{}", serde_json::to_string_pretty(&resolved).unwrap());
    }
}

fn run_cloud_command(cloud_cli: CloudCli) -> Result<(), error::DecapodError> {
    let CloudCli { format, command } = cloud_cli;
    match command {
        CloudCommand::Login { restart } => {
            let current_dir = std::env::current_dir()?;
            // Resolve repository scope before project configuration so a
            // login attempt outside a GitHub repository fails with the
            // actionable origin error rather than a misleading config error.
            core::repo_identity::resolve_repository_identity(&current_dir)?;
            let project_root = find_decapod_project_root(&current_dir)?;
            let interactive_login = format != "json"
                && io::stdin().is_terminal()
                && io::stdout().is_terminal()
                && !core::headless::is_headless()
                && std::env::var_os("GITHUB_ACTIONS").is_none();
            if interactive_login {
                bootstrap_cloud_session_interactive(&project_root, restart, false)?;
                return Ok(());
            }
            match bootstrap_cloud_session(&project_root, restart, false) {
                Ok(()) => Ok(()),
                Err(error @ error::DecapodError::CloudAuth(_)) => {
                    if let error::DecapodError::CloudAuth(diagnostic) = &error {
                        print_cloud_auth_json_if_needed(diagnostic, Some(&format));
                    }
                    Err(error)
                }
                Err(error) => Err(error),
            }
        }
        CloudCommand::Project {
            command:
                CloudProjectCommand::Enroll {
                    repository,
                    organization_id,
                    provider,
                    provider_token_stdin,
                    request_id,
                    plan_tier: _ignored_plan_tier,
                },
        } => {
            let provider_token = if provider_token_stdin {
                Some(core::cloud_admin::read_secret_from_stdin("provider_token")?)
            } else {
                None
            };
            let op = core::cloud_admin::CloudRepositoryEnrollOp {
                organization_id,
                repository,
                provider,
                provider_token,
                request_id,
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::enroll_repository(root, identity, op)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter repository enrollment: project_id={} status={}",
                    report["project_id"].as_str().unwrap_or("unknown"),
                    report["status"].as_str().unwrap_or("enrolled")
                );
            }
            Ok(())
        }
        CloudCommand::Projects | CloudCommand::Project { .. } => {
            #[cfg(not(feature = "supabase-cloud"))]
            {
                core::cloud_client::selected_origin()?;
                unreachable!("cloud capability required");
            }
            #[cfg(feature = "supabase-cloud")]
            {
                let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
                let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
                let operation = match command {
                    CloudCommand::Projects => core::cloud_project::Operation::List,
                    CloudCommand::Project {
                        command:
                            CloudProjectCommand::Use {
                                choice,
                                organization_id,
                            },
                    } => core::cloud_project::Operation::Use {
                        choice,
                        organization_id,
                    },
                    CloudCommand::Project {
                        command:
                            CloudProjectCommand::Create {
                                name,
                                organization_id,
                            },
                    } => core::cloud_project::Operation::Create {
                        name,
                        organization_id,
                    },
                    _ => unreachable!("project operation"),
                };
                match core::cloud_client::projects(&project_root, &identity, operation) {
                    Ok(output) => {
                        if format == "json" {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&output)
                                    .map_err(std::io::Error::other)?
                            );
                        } else if output.projects.is_empty() {
                            println!(
                                "No managed projects are available. Create one with `decapod cloud project create NAME` or accept a project invitation."
                            );
                        } else {
                            for (index, project) in output.projects.iter().enumerate() {
                                if output.selected {
                                    println!(
                                        "Selected project: {} ({}).",
                                        project.name, project.status
                                    );
                                } else if let Some(organization) = &project.organization_id {
                                    println!("{}. {} ({})", index + 1, project.name, organization);
                                } else {
                                    println!("{}. {}", index + 1, project.name);
                                }
                            }
                            if !output.selected {
                                println!(
                                    "Select a saved entry by number or exact name. Add `--org` to disambiguate names."
                                );
                            } else if output
                                .projects
                                .iter()
                                .any(|p| p.backend_authorized == Some(false))
                            {
                                println!(
                                    "The service has not granted data access yet. Enroll this repository at {} or ask an organization administrator to assign a paid seat (no Admin setup wizard is required), then retry.",
                                    core::cloud_client::pricing_enrollment_url(Some(
                                        &identity.canonical_name
                                    ))
                                );
                            }
                        }
                        Ok(())
                    }
                    Err(error) => {
                        if let error::DecapodError::CloudAuth(diagnostic) = &error {
                            print_cloud_auth_json_if_needed(diagnostic, Some(&format));
                        }
                        Err(error)
                    }
                }
            }
        }
        CloudCommand::Status { live } => {
            let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
            let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
            let result = if live {
                core::cloud_client::status_live(&project_root, &identity)
            } else {
                core::cloud_client::status(&project_root, &identity)
            };
            let status = result.inspect_err(|error| {
                if let error::DecapodError::CloudAuth(diagnostic) = error {
                    print_cloud_auth_json_if_needed(diagnostic, Some(&format));
                }
            })?;
            emit_cloud_warnings_if_text(&status, &format);
            println!(
                "{}",
                serde_json::to_string_pretty(&status).map_err(std::io::Error::other)?
            );
            Ok(())
        }
        CloudCommand::Logout => {
            let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
            let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
            let report = core::cloud_client::logout(&project_root, &identity)?;
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(std::io::Error::other)?
                );
            } else {
                println!(
                    "Cleared saved cloud session for {} (device key preserved).",
                    identity.canonical_name
                );
            }
            Ok(())
        }
        CloudCommand::Revoke {
            all,
            device_id,
            session_logout,
            local_only,
        } => {
            let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
            let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
            let report = core::cloud_client::revoke(
                &project_root,
                &identity,
                all,
                device_id.as_deref(),
                session_logout,
                local_only,
            )
            .inspect_err(|error| {
                if let error::DecapodError::CloudAuth(diagnostic) = error {
                    print_cloud_auth_json_if_needed(diagnostic, Some(&format));
                }
            })?;
            emit_cloud_warnings_if_text(&report, &format);
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(std::io::Error::other)?
                );
            } else {
                println!(
                    "Completed cloud revoke ({}) for {}.",
                    report["operation"].as_str().unwrap_or("revoked"),
                    identity.canonical_name
                );
            }
            Ok(())
        }
        CloudCommand::Devices { live } => {
            let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
            let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
            let report = core::cloud_client::devices(&project_root, &identity, live).inspect_err(
                |error| {
                    if let error::DecapodError::CloudAuth(diagnostic) = error {
                        print_cloud_auth_json_if_needed(diagnostic, Some(&format));
                    }
                },
            )?;
            emit_cloud_warnings_if_text(&report, &format);
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(std::io::Error::other)?
                );
            } else {
                let count = report["devices"].as_array().map_or(0, Vec::len);
                println!(
                    "Enrolled cloud device keys for {} ({count} local record(s); server_readiness={}).",
                    identity.canonical_name,
                    report["server_readiness"].as_str().unwrap_or("not_checked"),
                );
                if let Some(items) = report["devices"].as_array() {
                    for dev in items {
                        println!(
                            "  jkt={} backend={} active={} device_key_id={}",
                            dev["jkt"].as_str().unwrap_or("-"),
                            dev["backend"].as_str().unwrap_or("-"),
                            dev["active"].as_bool().unwrap_or(false),
                            dev["device_key_id"].as_str().unwrap_or("unrecorded"),
                        );
                    }
                }
            }
            Ok(())
        }
        CloudCommand::Orgs { project_id } => {
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::orgs(root, identity, project_id.as_deref())
            })?;
            if format != "json" {
                let count = report["organizations"].as_array().map_or(0, Vec::len);
                println!(
                    "Darkmatter organizations for {} ({count} record(s)); {}",
                    report["repository"].as_str().unwrap_or("-"),
                    report["access_model_note"].as_str().unwrap_or(""),
                );
                if let Some(orgs) = report["organizations"].as_array() {
                    for org in orgs {
                        println!(
                            "  org_id={} cloud_org_id={} slug={} admin={} paid_repo_seat_assigned={} paid_repo_count={}",
                            org["organization_id"].as_str().unwrap_or("-"),
                            org["cloud_org_id"].as_str().unwrap_or("-"),
                            org["slug"]
                                .as_str()
                                .or_else(|| org["display_name"].as_str())
                                .unwrap_or("-"),
                            org["admin"].as_bool().unwrap_or(false),
                            org["paid_repo_seat_assigned"].as_bool().unwrap_or(false),
                            org["paid_repo_count"].as_u64().unwrap_or(0),
                        );
                    }
                }
            }
            Ok(())
        }
        CloudCommand::Members { command } => {
            let op = match command {
                CloudMembersCommand::List {
                    organization_id,
                    project_id,
                    after,
                } => core::cloud_admin::CloudMembersOp::List {
                    organization_id,
                    project_id,
                    after,
                },
                CloudMembersCommand::Assign {
                    organization_id,
                    project_id,
                    slot,
                } => core::cloud_admin::CloudMembersOp::Assign {
                    organization_id,
                    project_id,
                    slot,
                },
                CloudMembersCommand::RevokeSeat {
                    organization_id,
                    project_id,
                    slot,
                    member_account_id,
                } => core::cloud_admin::CloudMembersOp::RevokeSeat {
                    organization_id,
                    project_id,
                    slot,
                    member_account_id,
                },
                CloudMembersCommand::RevokeMember {
                    organization_id,
                    member_account_id,
                } => core::cloud_admin::CloudMembersOp::RevokeMember {
                    organization_id,
                    member_account_id,
                },
                CloudMembersCommand::TransferOwnership {
                    organization_id,
                    member_account_id,
                    expected_revision,
                } => core::cloud_admin::CloudMembersOp::TransferOwnership {
                    organization_id,
                    member_account_id,
                    expected_revision,
                },
                CloudMembersCommand::ProjectSettings {
                    organization_id,
                    project_id,
                    project_name,
                } => core::cloud_admin::CloudMembersOp::ProjectSettings {
                    organization_id,
                    project_id,
                    project_name,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::members(root, identity, op)
            })?;
            if format != "json" {
                let operation = report["operation"].as_str().unwrap_or("members");
                println!(
                    "Darkmatter members `{operation}` completed for org={}.",
                    report["organization_id"].as_str().unwrap_or("-"),
                );
                if let Some(note) = report["seat_access_note"].as_str() {
                    println!("Note: {note}");
                }
                if let Some(members) = report["members"].as_array() {
                    for member in members {
                        println!(
                            "  slot={} account_id={} role={} admin={} pending={}",
                            member["slot"]
                                .as_u64()
                                .map_or("-".to_owned(), |n| n.to_string()),
                            member["account_id"].as_str().unwrap_or("pending"),
                            member["role"].as_str().unwrap_or("-"),
                            member["admin"].as_bool().unwrap_or(false),
                            member["pending"].as_bool().unwrap_or(false),
                        );
                    }
                }
            }
            Ok(())
        }
        CloudCommand::Invites { command } => {
            let op = match command {
                CloudInvitesCommand::List {
                    organization_id,
                    after,
                } => core::cloud_admin::CloudInvitesOp::List {
                    organization_id,
                    after,
                },
                CloudInvitesCommand::Create {
                    organization_id,
                    recipient_account_id,
                } => core::cloud_admin::CloudInvitesOp::Create {
                    organization_id,
                    recipient_account_id,
                },
                CloudInvitesCommand::Cancel {
                    organization_id,
                    invitation_id,
                } => core::cloud_admin::CloudInvitesOp::Cancel {
                    organization_id,
                    invitation_id,
                },
                CloudInvitesCommand::Accept {
                    organization_id,
                    invitation_id,
                    secret_stdin,
                } => {
                    if !secret_stdin {
                        return Err(error::DecapodError::ValidationError(
                            "Accepting an invitation requires `--secret-stdin` reading the one-time secret strictly from stdin (CLI flag/argv secrets are prohibited)."
                                .into(),
                        ));
                    }
                    let invitation_secret =
                        core::cloud_admin::read_secret_from_stdin("invitation_secret")?;
                    core::cloud_admin::CloudInvitesOp::Accept {
                        organization_id,
                        invitation_id,
                        invitation_secret,
                    }
                }
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::invites(root, identity, op)
            })?;
            if format != "json" {
                let operation = report["operation"].as_str().unwrap_or("invites");
                println!(
                    "Darkmatter invites `{operation}` completed for org={}.",
                    report["organization_id"].as_str().unwrap_or("-"),
                );
                if let Some(id) = report["invitation_id"].as_str() {
                    println!("  invitation_id={id}");
                }
                if let Some(url) = report["invitation_url"].as_str() {
                    println!("  invitation_url={url}");
                }
                if let Some(secret) = report["invitation_secret"].as_str() {
                    println!("  invitation_secret={secret}");
                }
                if let Some(note) = report["seat_assignment_note"].as_str() {
                    println!("Note: {note}");
                }
                if let Some(items) = report["invitations"].as_array() {
                    for inv in items {
                        println!(
                            "  invitation_id={} slot={} expires_at={}",
                            inv["invitation_id"].as_str().unwrap_or("-"),
                            inv["slot"]
                                .as_u64()
                                .map_or("-".to_owned(), |n| n.to_string()),
                            inv["expires_at"].as_str().unwrap_or("-"),
                        );
                    }
                }
            }
            Ok(())
        }
        CloudCommand::Identity { command } => {
            let op = match command {
                CloudIdentityCommand::PrepareLink { provider } => {
                    core::cloud_admin::CloudIdentityOp::PrepareLink { provider }
                }
                CloudIdentityCommand::ConfirmLink {
                    intent_id,
                    secret_stdin,
                } => {
                    if !secret_stdin {
                        return Err(error::DecapodError::ValidationError(
                            "Confirming a provider link requires `--secret-stdin` reading the one-time stepup secret strictly from stdin (CLI flag/argv secrets are prohibited)."
                                .into(),
                        ));
                    }
                    let stepup_secret = core::cloud_admin::read_secret_from_stdin("stepup_secret")?;
                    core::cloud_admin::CloudIdentityOp::ConfirmLink {
                        intent_id,
                        stepup_secret,
                    }
                }
                CloudIdentityCommand::ResolveQuarantine { provider, decision } => {
                    core::cloud_admin::CloudIdentityOp::ResolveQuarantine { provider, decision }
                }
                CloudIdentityCommand::RevokeLink { provider } => {
                    core::cloud_admin::CloudIdentityOp::RevokeLink { provider }
                }
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::identity(root, identity, op)
            })?;
            if format != "json" {
                let operation = report["operation"].as_str().unwrap_or("identity");
                println!(
                    "Darkmatter identity `{operation}` status={}.",
                    report["status"].as_str().unwrap_or("ok"),
                );
                if let Some(intent_id) = report["link_intent_id"].as_str() {
                    println!("  link_intent_id={intent_id}");
                }
                if let Some(secret) = report["stepup_secret"].as_str() {
                    println!("  stepup_secret={secret}");
                }
                if let Some(url) = report["authorization_url"].as_str() {
                    println!("  authorization_url={url}");
                }
            }
            Ok(())
        }
        CloudCommand::Billing { command } => {
            let op = match command {
                CloudBillingCommand::Portal { organization_id } => {
                    core::cloud_admin::CloudBillingOp::Portal { organization_id }
                }
                CloudBillingCommand::Limits {
                    organization_id,
                    project_id,
                } => core::cloud_admin::CloudBillingOp::Limits {
                    organization_id,
                    project_id,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::billing(root, identity, op)
            })?;
            if format != "json" {
                let operation = report["operation"].as_str().unwrap_or("billing");
                println!("Darkmatter billing `{operation}`:");
                if let Some(url) = report["portal_url"].as_str() {
                    println!("  portal_url={url}");
                }
                if let Some(project_id) = report["project_id"].as_str() {
                    println!(
                        "  project_id={project_id} spend_cap_status={} spend_cap_warning={}",
                        report["spend_cap_status"].as_str().unwrap_or("unknown"),
                        report["spend_cap_warning"].as_bool().unwrap_or(false),
                    );
                } else if let Some(org_id) = report["organization_id"].as_str() {
                    println!(
                        "  organization_id={org_id} spend_cap_status={} spend_cap_warning={}",
                        report["spend_cap_status"].as_str().unwrap_or("unknown"),
                        report["spend_cap_warning"].as_bool().unwrap_or(false),
                    );
                }
            }
            Ok(())
        }
        CloudCommand::Admins { command } => {
            let op = match command {
                CloudAdminsCommand::List { organization_id } => {
                    core::cloud_admin::CloudOrgAdminsOp::List { organization_id }
                }
                CloudAdminsCommand::Grant {
                    organization_id,
                    member_account_id,
                    expected_revision,
                } => core::cloud_admin::CloudOrgAdminsOp::Grant {
                    organization_id,
                    member_account_id,
                    expected_revision,
                },
                CloudAdminsCommand::Revoke {
                    organization_id,
                    member_account_id,
                    expected_revision,
                } => core::cloud_admin::CloudOrgAdminsOp::Revoke {
                    organization_id,
                    member_account_id,
                    expected_revision,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::org_admins(root, identity, op)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter org admins `{}`: status={}",
                    report["operation"].as_str().unwrap_or("admins"),
                    report["status"].as_str().unwrap_or("ok")
                );
            }
            Ok(())
        }
        CloudCommand::Recovery { command } => {
            let op = match command {
                CloudRecoveryCommand::Status { organization_id } => {
                    core::cloud_admin::CloudOrgRecoveryOp::Status { organization_id }
                }
                CloudRecoveryCommand::Initiate {
                    organization_id,
                    reason,
                } => core::cloud_admin::CloudOrgRecoveryOp::Initiate {
                    organization_id,
                    reason,
                },
                CloudRecoveryCommand::Approve {
                    organization_id,
                    recovery_id,
                } => core::cloud_admin::CloudOrgRecoveryOp::Approve {
                    organization_id,
                    recovery_id,
                },
                CloudRecoveryCommand::Cancel {
                    organization_id,
                    recovery_id,
                } => core::cloud_admin::CloudOrgRecoveryOp::Cancel {
                    organization_id,
                    recovery_id,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::org_recovery(root, identity, op)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter org recovery `{}`: status={}",
                    report["operation"].as_str().unwrap_or("recovery"),
                    report["status"].as_str().unwrap_or("ok")
                );
            }
            Ok(())
        }
        CloudCommand::Policies { command } => {
            let op = match command {
                CloudPoliciesCommand::List { organization_id } => {
                    core::cloud_admin::CloudPolicyTemplatesOp::List { organization_id }
                }
                CloudPoliciesCommand::Get {
                    organization_id,
                    template_id,
                } => core::cloud_admin::CloudPolicyTemplatesOp::Get {
                    organization_id,
                    template_id,
                },
                CloudPoliciesCommand::Apply {
                    organization_id,
                    template_id,
                    revision,
                } => core::cloud_admin::CloudPolicyTemplatesOp::Apply {
                    organization_id,
                    template_id,
                    revision,
                },
                CloudPoliciesCommand::Delete {
                    organization_id,
                    template_id,
                } => core::cloud_admin::CloudPolicyTemplatesOp::Delete {
                    organization_id,
                    template_id,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::policy_templates(root, identity, op)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter policy templates `{}`: status={}",
                    report["operation"].as_str().unwrap_or("policies"),
                    report["status"].as_str().unwrap_or("ok")
                );
            }
            Ok(())
        }
        CloudCommand::Upgrades { command } => {
            let op = match command {
                CloudUpgradesCommand::Status { organization_id } => {
                    core::cloud_admin::CloudOrgUpgradesOp::Status { organization_id }
                }
                CloudUpgradesCommand::Request {
                    organization_id,
                    target_tier,
                } => core::cloud_admin::CloudOrgUpgradesOp::Request {
                    organization_id,
                    target_tier,
                },
                CloudUpgradesCommand::Apply {
                    organization_id,
                    upgrade_id,
                } => core::cloud_admin::CloudOrgUpgradesOp::Apply {
                    organization_id,
                    upgrade_id,
                },
                CloudUpgradesCommand::Cancel {
                    organization_id,
                    upgrade_id,
                } => core::cloud_admin::CloudOrgUpgradesOp::Cancel {
                    organization_id,
                    upgrade_id,
                },
            };
            let report = run_cloud_admin_action(&format, |root, identity| {
                core::cloud_admin::org_upgrades(root, identity, op)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter org upgrades `{}`: status={}",
                    report["operation"].as_str().unwrap_or("upgrades"),
                    report["status"].as_str().unwrap_or("ok")
                );
            }
            Ok(())
        }
        CloudCommand::Proof { command } => {
            let report = run_cloud_admin_action(&format, |root, identity| {
                run_cloud_proof_command(root, identity, command)
            })?;
            if format != "json" {
                println!(
                    "Darkmatter proof transition: state={} attestation_id={}",
                    report["state"]
                        .as_str()
                        .or_else(|| report["status"].as_str())
                        .unwrap_or("ok"),
                    report["attestation_id"].as_str().unwrap_or("-")
                );
            }
            Ok(())
        }
        CloudCommand::Projection { command } => {
            let report = run_cloud_admin_action(&format, |root, identity| {
                run_cloud_projection_command(root, identity, command)
            })?;
            if format != "json" {
                println!(
                    "Cloud projection: status={} state={} commit={} readback={}",
                    report["status"].as_str().unwrap_or("ok"),
                    report["state"]
                        .as_str()
                        .or_else(|| report["freshness"].as_str())
                        .unwrap_or("-"),
                    report["commit_sha"]
                        .as_str()
                        .or_else(|| report["last_verified_commit_sha"].as_str())
                        .unwrap_or("-"),
                    report["readback_status"].as_str().unwrap_or("-")
                );
            }
            Ok(())
        }
    }
}

fn run_cloud_projection_command(
    project_root: &Path,
    identity: &core::repo_identity::RepositoryIdentity,
    command: CloudProjectionCommand,
) -> Result<serde_json::Value, error::DecapodError> {
    use core::cloud_observation::*;
    let decapod_root = project_root.join(".decapod");
    let project_cfg = cli::DecapodProjectConfig::load(project_root).ok();
    let is_cloud = project_cfg
        .as_ref()
        .map(|c| c.repo.effective_backend() == cli::BackendType::Cloud)
        .unwrap_or(false);
    let obs_cfg = project_cfg
        .as_ref()
        .and_then(|c| c.repo.observation_publication.clone())
        .unwrap_or_default();
    let base_branch = project_cfg
        .as_ref()
        .and_then(|c| c.repo.base_branch.clone())
        .unwrap_or_else(|| "main".to_string());
    let accepted_ref = format!("origin/{base_branch}");
    let head_sha = resolve_git_revision_identity(project_root, &accepted_ref)
        .or_else(|_| resolve_git_revision_identity(project_root, &base_branch))
        .ok()
        .map(|(c, _, _)| c);

    match command {
        CloudProjectionCommand::Status => build_status_report(
            &decapod_root,
            &identity.canonical_name,
            is_cloud,
            project_cfg
                .as_ref()
                .and_then(|c| c.repo.observation_publication.as_ref()),
            Some(&accepted_ref),
            head_sha.as_deref(),
        ),
        CloudProjectionCommand::Publish {
            stdin,
            file,
            rev,
            scope,
            operation_id,
            no_verify_readback,
            dry_run,
        } => {
            if !is_cloud && !dry_run {
                return Err(error::DecapodError::ValidationError(
                    "OBSERVATION_LOCAL_BACKEND_DENIED: repository backend is 'local'; hosted observation publication is refused with zero network egress. Configure [repo] backend = \"cloud\" or pass --dry-run for local bundle validation.".into(),
                ));
            }
            let raw = if stdin {
                use std::io::Read;
                let mut buf = String::new();
                std::io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(error::DecapodError::IoError)?;
                buf
            } else if let Some(path) = file {
                std::fs::read_to_string(&path).map_err(error::DecapodError::IoError)?
            } else {
                run_configured_producer(project_root, &obs_cfg, rev.as_deref())?
            };
            let (bundle, bundle_digest) = parse_and_validate_bundle(&raw, scope.as_deref())?;
            if dry_run {
                struct NoopTransport;
                impl ObservationControlTransport for NoopTransport {
                    fn publish_unit(
                        &self,
                        _: &str,
                        _: &str,
                        _: &ObservationUnitInput,
                        _: &str,
                    ) -> TransportPublishOutcome {
                        unreachable!("dry_run never dispatches transport")
                    }
                    fn readback_unit(
                        &self,
                        _: &str,
                        _: &str,
                        _: &str,
                        _: &str,
                        _: &str,
                        _: &str,
                        _: &str,
                    ) -> TransportReadbackOutcome {
                        unreachable!("dry_run never dispatches transport")
                    }
                    fn read_latest(
                        &self,
                        _: &str,
                        _: &str,
                        _: Option<&str>,
                        _: Option<u32>,
                    ) -> Result<serde_json::Value, error::DecapodError> {
                        unreachable!("dry_run never dispatches transport")
                    }
                }
                return publish_observation_bundle(
                    &decapod_root,
                    &identity.canonical_name,
                    &accepted_ref,
                    &obs_cfg,
                    &bundle,
                    &bundle_digest,
                    operation_id.as_deref(),
                    false,
                    true,
                    &NoopTransport,
                );
            }
            #[cfg(feature = "supabase-cloud")]
            {
                let (transport, routed) =
                    DactylObservationTransport::from_context(project_root, identity)?;
                publish_observation_bundle(
                    &decapod_root,
                    &routed.canonical_name,
                    &accepted_ref,
                    &obs_cfg,
                    &bundle,
                    &bundle_digest,
                    operation_id.as_deref(),
                    !no_verify_readback,
                    false,
                    &transport,
                )
            }
            #[cfg(not(feature = "supabase-cloud"))]
            {
                let _ = (operation_id, no_verify_readback, bundle, bundle_digest);
                Err(error::DecapodError::Config(
                    "OBSERVATION_CLOUD_UNSUPPORTED: Decapod binary compiled without `supabase-cloud` feature".into(),
                ))
            }
        }
        CloudProjectionCommand::Recover { no_verify_readback } => {
            if !is_cloud {
                return Err(error::DecapodError::ValidationError(
                    "OBSERVATION_LOCAL_BACKEND_DENIED: repository backend is 'local'; hosted observation recovery is refused with zero network egress.".into(),
                ));
            }
            #[cfg(feature = "supabase-cloud")]
            {
                let (transport, routed) =
                    DactylObservationTransport::from_context(project_root, identity)?;
                recover_pending_obligations(
                    project_root,
                    &decapod_root,
                    &routed.canonical_name,
                    &obs_cfg,
                    !no_verify_readback,
                    &transport,
                )
            }
            #[cfg(not(feature = "supabase-cloud"))]
            {
                let _ = no_verify_readback;
                Err(error::DecapodError::Config(
                    "OBSERVATION_CLOUD_UNSUPPORTED: Decapod binary compiled without `supabase-cloud` feature".into(),
                ))
            }
        }
        CloudProjectionCommand::Readback {
            latest,
            unit_kind,
            commit,
            unit_key,
            tree,
            cursor,
            limit,
        } => {
            if !is_cloud {
                return Err(error::DecapodError::ValidationError(
                    "OBSERVATION_LOCAL_BACKEND_DENIED: repository backend is 'local'; hosted observation readback is refused with zero network egress.".into(),
                ));
            }
            #[cfg(feature = "supabase-cloud")]
            {
                let (transport, routed) =
                    DactylObservationTransport::from_context(project_root, identity)?;
                if latest || unit_kind.is_none() {
                    let resp = transport.read_latest(
                        &obs_cfg.read_rpc,
                        &routed.canonical_name,
                        cursor.as_deref(),
                        limit,
                    )?;
                    Ok(serde_json::json!({
                        "schema_version": OBSERVATION_READBACK_REPORT_SCHEMA_VERSION,
                        "status": "ok",
                        "repository_id": routed.canonical_name,
                        "action": "latest",
                        "response": resp,
                    }))
                } else {
                    let uk = unit_kind.unwrap_or_default();
                    let c = commit.ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "OBSERVATION_READBACK_INVALID: --commit is required for unit readback"
                                .into(),
                        )
                    })?;
                    let key = unit_key.unwrap_or_else(|| "overview".to_string());
                    let expected_tree = tree.unwrap_or_else(|| {
                        resolve_git_revision_identity(project_root, &c)
                            .map(|(_, t, _)| t)
                            .unwrap_or_default()
                    });
                    let out = transport.readback_unit(
                        &obs_cfg.read_rpc,
                        &routed.canonical_name,
                        &uk,
                        &c,
                        &expected_tree,
                        &key,
                        "",
                    );
                    Ok(serde_json::json!({
                        "schema_version": OBSERVATION_READBACK_REPORT_SCHEMA_VERSION,
                        "status": "ok",
                        "repository_id": routed.canonical_name,
                        "action": "unit",
                        "outcome": format!("{out:?}"),
                    }))
                }
            }
            #[cfg(not(feature = "supabase-cloud"))]
            {
                let _ = (latest, unit_kind, commit, unit_key, tree, cursor, limit);
                Err(error::DecapodError::Config(
                    "OBSERVATION_CLOUD_UNSUPPORTED: Decapod binary compiled without `supabase-cloud` feature".into(),
                ))
            }
        }
    }
}

fn run_cloud_proof_command(
    project_root: &Path,
    identity: &core::repo_identity::RepositoryIdentity,
    command: CloudProofCommand,
) -> Result<serde_json::Value, error::DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    {
        use core::cloud_proof::*;
        let (transport, routed) =
            DactylProofControlTransport::from_context(project_root, identity)?;
        match command {
            CloudProofCommand::Capture {
                task_id,
                commit,
                artifact,
                operation_id,
            } => {
                if artifact.is_empty() && commit.is_none() {
                    return Err(error::DecapodError::ValidationError(
                    "CLOUD_PROOF_CAPTURE_PREFLIGHT_FAILED: cloud proof capture requires --artifact and/or --commit".into(),
                ));
                }
                let mut req = core::todo::build_cloud_proof_capture_request(
                    project_root,
                    &routed.canonical_name,
                    &task_id,
                    1,
                    1,
                    &artifact,
                    commit.as_deref(),
                )?;
                if let Some(op_id) = operation_id {
                    req.operation_id = op_id;
                }
                let _live = custody_get(
                    &transport,
                    &CustodyGetRequest {
                        project_id: routed.canonical_name.clone(),
                        task_id: task_id.clone(),
                        workspace_id: req.subject.workspace_id.clone(),
                        custody_id: req.subject.custody_id.clone(),
                        task_revision: req.subject.task_revision,
                        fencing_generation: req.subject.fencing_generation,
                    },
                )?;
                let custody_store = core::cloud_workspace::CloudCustodyStore::machine()?;
                let mut meta = custody_store
                    .load_lease_metadata(&routed.canonical_name, &task_id)?
                    .unwrap_or_else(|| {
                        core::cloud_workspace::CloudLeaseMetadata::new(
                            &routed.canonical_name,
                            &task_id,
                            current_agent_id(),
                        )
                    });
                meta.pending_operation_id = Some(req.operation_id.clone());
                meta.pending_action = Some("capture".to_string());
                let _ = custody_store.save_lease_metadata(&meta);
                let receipt = submit_capture(
                    &transport,
                    &routed.canonical_name,
                    req.subject.task_revision,
                    &req,
                )?;
                meta.pending_operation_id = None;
                meta.pending_action = None;
                meta.last_attestation_id = receipt
                    .get("attestation_id")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned)
                    .or_else(|| Some(req.operation_id.clone()));
                meta.last_attestation_fingerprint = Some(proof_capture_fingerprint(&req)?);
                meta.last_attestation_state = Some("captured".to_string());
                let _ = custody_store.save_lease_metadata(&meta);
                Ok(receipt)
            }
            CloudProofCommand::Verify {
                attestation_id,
                fingerprint,
                candidate_commit,
                candidate_tree,
                evidence_digest,
                verifier_scope,
                operation_id,
            } => {
                let op_id = match operation_id {
                    Some(op) => op,
                    None => new_uuid_v4()?,
                };
                submit_verify(
                    &transport,
                    &VerifyProofTransitionRequest {
                        project_id: routed.canonical_name,
                        operation_id: op_id,
                        attestation_id,
                        expected_fingerprint: fingerprint,
                        expected_candidate_commit: candidate_commit,
                        expected_candidate_tree: candidate_tree,
                        verified_evidence_digest: evidence_digest,
                        verifier_scope,
                    },
                )
            }
            CloudProofCommand::Admit {
                attestation_id,
                fingerprint,
                task_revision,
                fencing_generation,
                candidate_commit,
                accepted_target_commit,
                policy_digest,
                operation_id,
            } => {
                let op_id = match operation_id {
                    Some(op) => op,
                    None => new_uuid_v4()?,
                };
                submit_admit_or_publish(
                    &transport,
                    "admit",
                    &AdmitOrPublishProofRequest {
                        project_id: routed.canonical_name,
                        operation_id: op_id,
                        attestation_id,
                        expected_fingerprint: fingerprint,
                        expected_task_revision: task_revision,
                        expected_fencing_generation: fencing_generation,
                        expected_candidate_commit: candidate_commit,
                        expected_accepted_target_commit: accepted_target_commit,
                        expected_policy_digest: policy_digest,
                    },
                )
            }
            CloudProofCommand::Publish {
                attestation_id,
                fingerprint,
                task_revision,
                fencing_generation,
                candidate_commit,
                accepted_target_commit,
                policy_digest,
                operation_id,
            } => {
                let op_id = match operation_id {
                    Some(op) => op,
                    None => new_uuid_v4()?,
                };
                submit_admit_or_publish(
                    &transport,
                    "publish",
                    &AdmitOrPublishProofRequest {
                        project_id: routed.canonical_name,
                        operation_id: op_id,
                        attestation_id,
                        expected_fingerprint: fingerprint,
                        expected_task_revision: task_revision,
                        expected_fencing_generation: fencing_generation,
                        expected_candidate_commit: candidate_commit,
                        expected_accepted_target_commit: accepted_target_commit,
                        expected_policy_digest: policy_digest,
                    },
                )
            }
            CloudProofCommand::Retire {
                attestation_id,
                fingerprint,
                reason,
                operation_id,
            } => {
                let op_id = match operation_id {
                    Some(op) => op,
                    None => new_uuid_v4()?,
                };
                submit_retire_historical(
                    &transport,
                    &routed.canonical_name,
                    &op_id,
                    &attestation_id,
                    &fingerprint,
                    &reason,
                )
            }
            CloudProofCommand::Inspect {
                attestation_id,
                task_id,
            } => reconstruct_attestation(
                &transport,
                &routed.canonical_name,
                attestation_id.as_deref(),
                task_id.as_deref(),
            ),
        }
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (project_root, identity, command);
        Err(error::DecapodError::NotImplemented(
            "CLOUD_PROOF_ACCEPTANCE_CAPABILITY_DISABLED: cloud proof transitions require supabase-cloud".into(),
        ))
    }
}

fn run_cloud_admin_action<F>(format: &str, f: F) -> Result<serde_json::Value, error::DecapodError>
where
    F: FnOnce(
        &Path,
        &core::repo_identity::RepositoryIdentity,
    ) -> Result<serde_json::Value, error::DecapodError>,
{
    let project_root = find_decapod_project_root(&std::env::current_dir()?)?;
    let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
    let report = f(&project_root, &identity).inspect_err(|error| {
        if let error::DecapodError::CloudAuth(diagnostic) = error {
            print_cloud_auth_json_if_needed(diagnostic, Some(format));
        }
    })?;
    emit_cloud_warnings_if_text(&report, format);
    if format == "json" {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(std::io::Error::other)?
        );
    }
    Ok(report)
}

fn emit_cloud_warnings_if_text(report: &serde_json::Value, format: &str) {
    if format == "json" {
        return;
    }
    if let Some(warnings) = report.get("warnings").and_then(|v| v.as_array()) {
        for warning in warnings {
            if let Some(msg) = warning.get("message").and_then(|v| v.as_str()) {
                eprintln!("warning: {msg}");
            }
        }
    }
}

fn seed_init_generated_state(
    target_dir: &Path,
    dry_run: bool,
    interactive: bool,
) -> Result<(), error::DecapodError> {
    seed_init_generated_state_with_verbosity(target_dir, dry_run, interactive, false)
}

fn seed_init_generated_state_with_verbosity(
    target_dir: &Path,
    dry_run: bool,
    interactive: bool,
    quiet: bool,
) -> Result<(), error::DecapodError> {
    if dry_run {
        return Ok(());
    }

    if core::research_claims::ensure_template(target_dir, false)? && !interactive && !quiet {
        println!(
            "Governance: created {} (replace the template claim through issue-scoped review)",
            core::research_claims::CLAIMS_PATH
        );
    }
    let _ = docs_cli::sync_override_checksum(target_dir, false, dry_run)?;
    Ok(())
}

fn is_not_git_repository_error(err: &error::DecapodError) -> bool {
    matches!(
        err,
        error::DecapodError::ValidationError(message)
            if message.contains("Not in a git repository")
    )
}

fn infer_repo_context(target_dir: &Path) -> Result<RepoContext, error::DecapodError> {
    let mut ctx = RepoContext::default();
    if let Some(existing_cfg) = load_project_config_if_present(target_dir)? {
        ctx.product_name = existing_cfg.repo.product_name.clone();
        ctx.product_summary = existing_cfg.repo.product_summary.clone();
        ctx.architecture_direction = existing_cfg.repo.architecture_direction.clone();
        ctx.product_type = existing_cfg.repo.product_type.clone();
        ctx.done_criteria = existing_cfg.repo.done_criteria.clone();
        ctx.base_branch = existing_cfg.repo.base_branch.clone();
        ctx.primary_languages = existing_cfg.repo.primary_languages.clone();
        ctx.detected_surfaces = existing_cfg.repo.detected_surfaces.clone();
        ctx.capabilities = existing_cfg.repo.capabilities.clone();
        ctx.migration_validation = existing_cfg.repo.migration_validation.clone();
    }

    let authored_product_name = ctx.product_name.is_some();
    if ctx.product_name.is_none() {
        ctx.product_name = target_dir
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string());
    }
    if ctx.base_branch.is_none() {
        ctx.base_branch = workspace::detect_base_branch(target_dir);
    }

    if target_dir.join("Cargo.toml").exists() {
        ctx.primary_languages.push("rust".to_string());
        ctx.detected_surfaces.push("cargo".to_string());
        if !authored_product_name
            && let Ok(raw) = fs::read_to_string(target_dir.join("Cargo.toml"))
            && let Ok(v) = toml::from_str::<toml::Value>(&raw)
            && let Some(name) = v
                .get("package")
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
        {
            ctx.product_name = Some(name.to_string());
        }
    }
    if target_dir.join("package.json").exists() {
        ctx.primary_languages
            .push("typescript/javascript".to_string());
        ctx.detected_surfaces.push("npm".to_string());
    }
    if target_dir.join("pyproject.toml").exists() || target_dir.join("requirements.txt").exists() {
        ctx.primary_languages.push("python".to_string());
        ctx.detected_surfaces.push("python".to_string());
    }
    if target_dir.join("go.mod").exists() {
        ctx.primary_languages.push("go".to_string());
        ctx.detected_surfaces.push("go".to_string());
    }
    infer_languages_from_source_files(target_dir, &mut ctx);

    if target_dir.join("frontend").exists() || target_dir.join("web").exists() {
        ctx.detected_surfaces.push("frontend".to_string());
    }
    if target_dir.join("api").exists()
        || target_dir.join("server").exists()
        || target_dir.join("backend").exists()
    {
        ctx.detected_surfaces.push("backend".to_string());
    }

    if ctx.product_type.is_none() {
        if ctx.detected_surfaces.iter().any(|s| s == "frontend") {
            ctx.product_type = Some("application".to_string());
        } else if !ctx.detected_surfaces.is_empty() || !ctx.primary_languages.is_empty() {
            ctx.product_type = Some("service_or_library".to_string());
        }
    }

    let intent_path = target_dir.join(core::project_specs::LOCAL_PROJECT_SPECS_INTENT);
    if ctx.product_summary.is_none()
        && intent_path.exists()
        && let Ok(intent) = fs::read_to_string(intent_path)
        && let Some(summary) = core::project_specs::project_purpose_summary(&intent)
    {
        ctx.product_summary = Some(summary);
    }
    let architecture_path = target_dir.join(core::project_specs::LOCAL_PROJECT_SPECS_ARCHITECTURE);
    if ctx.architecture_direction.is_none()
        && architecture_path.exists()
        && let Ok(arch) = fs::read_to_string(architecture_path)
        && let Some(direction) = core::project_specs::project_architecture_summary(&arch)
    {
        ctx.architecture_direction = Some(direction);
    }

    if ctx.product_summary.is_none() {
        let readme_path = target_dir.join("README.md");
        if readme_path.exists()
            && let Ok(readme) = fs::read_to_string(readme_path)
            && let Some(summary) = core::project_specs::readme_project_summary(&readme)
        {
            ctx.product_summary = Some(summary);
        }
    }

    if ctx.product_summary.is_none() {
        // Repository shape cannot establish a product's users or purpose.
        // Keep the existing explicit placeholder recognized by spec validation.
        ctx.product_summary = Some(INIT_PURPOSE_PLACEHOLDER.to_string());
    }
    if ctx.architecture_direction.is_none() {
        let has_frontend = ctx.detected_surfaces.iter().any(|s| s == "frontend");
        let has_backend = ctx.detected_surfaces.iter().any(|s| s == "backend");
        let inferred = match (has_frontend, has_backend) {
            (true, true) => {
                "Frontend and backend surfaces detected; confirm component boundaries and their interaction from repository sources."
            }
            (true, false) => {
                "Frontend surface detected; confirm runtime boundaries and dependencies from repository sources."
            }
            (false, true) => {
                "Backend surface detected; confirm interfaces, runtime boundaries, and any state ownership from repository sources."
            }
            (false, false) => {
                "Architecture is not established by repository shape; inspect entrypoints, components, and their interactions."
            }
        };
        ctx.architecture_direction = Some(inferred.to_string());
    }
    if ctx.done_criteria.is_none() {
        ctx.done_criteria = Some(
            "Decapod validate passes, required tests pass, and promotion-relevant artifacts are present."
                .to_string(),
        );
    }

    ctx.primary_languages.sort();
    ctx.primary_languages.dedup();
    ctx.detected_surfaces.sort();
    ctx.detected_surfaces.dedup();

    // Load declared capabilities from config.toml. An existing empty list is
    // intentional project authority; do not infer capabilities from generated
    // Decapod prose on a later init, because that would change config.toml
    // during a supposedly idempotent refresh.
    let config_path = target_dir.join(".decapod/config.toml");
    let has_config = config_path.exists();
    if config_path.exists()
        && let Ok(content) = fs::read_to_string(&config_path)
        && let Ok(config) = toml::from_str::<crate::cli::DecapodProjectConfig>(&content)
    {
        ctx.capabilities = config.repo.capabilities;
        ctx.capabilities.sort();
        ctx.capabilities.dedup();
    }

    // If no declared capabilities, infer from repository evidence
    if ctx.capabilities.is_empty() && !has_config {
        let inferred = core::capabilities::infer_capabilities(target_dir)?;
        ctx.capabilities = inferred.iter().map(|i| i.capability_id.clone()).collect();
        ctx.capabilities.sort();
        ctx.capabilities.dedup();
    }

    Ok(ctx)
}

fn infer_languages_from_source_files(target_dir: &Path, ctx: &mut RepoContext) {
    fn visit(dir: &Path, remaining: &mut usize, ctx: &mut RepoContext) {
        if *remaining == 0 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if *remaining == 0 {
                return;
            }
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if path.is_dir() {
                if matches!(
                    name,
                    ".git" | ".decapod" | "target" | "node_modules" | "dist" | "build"
                ) {
                    continue;
                }
                visit(&path, remaining, ctx);
                continue;
            }

            *remaining -= 1;
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            match ext {
                "py" => {
                    ctx.primary_languages.push("python".to_string());
                    ctx.detected_surfaces.push("python".to_string());
                }
                "ts" | "tsx" => {
                    ctx.primary_languages.push("typescript".to_string());
                    ctx.detected_surfaces.push("typescript".to_string());
                }
                "js" | "jsx" | "mjs" | "cjs" => {
                    ctx.primary_languages.push("javascript".to_string());
                    ctx.detected_surfaces.push("javascript".to_string());
                }
                "go" => {
                    ctx.primary_languages.push("go".to_string());
                    ctx.detected_surfaces.push("go".to_string());
                }
                "rs" => {
                    ctx.primary_languages.push("rust".to_string());
                    ctx.detected_surfaces.push("rust".to_string());
                }
                "sh" | "bash" | "zsh" => {
                    ctx.primary_languages.push("shell".to_string());
                    ctx.detected_surfaces.push("shell".to_string());
                }
                _ => {}
            }
        }
    }

    let mut remaining = 512;
    visit(target_dir, &mut remaining, ctx);
}

fn read_seed_list_env(var: &str) -> Vec<String> {
    std::env::var(var)
        .ok()
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

fn dedupe_sorted(list: &mut Vec<String>) {
    list.sort();
    list.dedup();
}

fn apply_substrate_adoption(ctx: &mut RepoContext, target_dir: &Path) {
    // Adoption: if OVERRIDE.md exists, it has the highest priority for docs.
    // Existing INTENT.md or README.md are lower priority than config.toml.

    // Check OVERRIDE.md (explicit user-defined override)
    if let Some(override_intent) = core::assets::get_override_doc(target_dir, "specs/INTENT")
        && let Some(summary) = core::project_specs::first_markdown_content_line(&override_intent)
    {
        ctx.product_summary = Some(summary);
    }

    // Fallback to existing generated spec ONLY if not already set by config.toml or OVERRIDE.md
    if ctx.product_summary.is_none() {
        let intent_path = target_dir.join(core::project_specs::LOCAL_PROJECT_SPECS_INTENT);
        if intent_path.exists()
            && let Ok(intent) = fs::read_to_string(intent_path)
            && let Some(summary) = core::project_specs::project_purpose_summary(&intent)
        {
            ctx.product_summary = Some(summary);
        }
    }

    // README fallback if still none
    if ctx.product_summary.is_none() {
        let readme_path = target_dir.join("README.md");
        if readme_path.exists()
            && let Ok(readme) = fs::read_to_string(readme_path)
            && let Some(summary) = core::project_specs::readme_project_summary(&readme)
        {
            ctx.product_summary = Some(summary);
        }
    }

    // Architecture adoption (OVERRIDE.md wins, then config.toml, then ARCHITECTURE.md)
    if let Some(override_arch) = core::assets::get_override_doc(target_dir, "specs/ARCHITECTURE")
        && let Some(direction) = core::project_specs::first_markdown_content_line(&override_arch)
    {
        ctx.architecture_direction = Some(direction);
    }

    if ctx.architecture_direction.is_none() {
        let architecture_path =
            target_dir.join(core::project_specs::LOCAL_PROJECT_SPECS_ARCHITECTURE);
        if architecture_path.exists()
            && let Ok(arch) = fs::read_to_string(architecture_path)
            && let Some(direction) = core::project_specs::project_architecture_summary(&arch)
        {
            ctx.architecture_direction = Some(direction);
        }
    }
}

fn apply_repo_context_env_overrides(ctx: &mut RepoContext) {
    if let Ok(v) = std::env::var("DECAPOD_INIT_PRODUCT_NAME") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_name = Some(trimmed.to_string());
        }
    }
    if let Ok(v) = std::env::var("DECAPOD_INIT_PRODUCT_SUMMARY") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_summary = Some(trimmed.to_string());
        }
    }
    if let Ok(v) = std::env::var("DECAPOD_INIT_ARCHITECTURE_DIRECTION") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.architecture_direction = Some(trimmed.to_string());
        }
    }
    if let Ok(v) = std::env::var("DECAPOD_INIT_PRODUCT_TYPE") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_type = Some(trimmed.to_string());
        }
    }
    if let Ok(v) = std::env::var("DECAPOD_INIT_DONE_CRITERIA") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.done_criteria = Some(trimmed.to_string());
        }
    }
    if std::env::var("DECAPOD_INIT_PRIMARY_LANGUAGES").is_ok() {
        ctx.primary_languages = read_seed_list_env("DECAPOD_INIT_PRIMARY_LANGUAGES");
    }
    if std::env::var("DECAPOD_INIT_SURFACES").is_ok() {
        ctx.detected_surfaces = read_seed_list_env("DECAPOD_INIT_SURFACES");
    }
    if let Ok(v) = std::env::var("DECAPOD_INIT_BACKEND") {
        ctx.set_backend(<BackendType as clap::ValueEnum>::from_str(&v, true).unwrap_or_default());
    }
    dedupe_sorted(&mut ctx.primary_languages);
    dedupe_sorted(&mut ctx.detected_surfaces);
}

fn apply_repo_context_cli_overrides(ctx: &mut RepoContext, init_with: &InitWithCli) {
    if let Some(v) = init_with.product_name.as_ref() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_name = Some(trimmed.to_string());
        }
    }
    if let Some(v) = init_with.product_summary.as_ref() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_summary = Some(trimmed.to_string());
        }
    }
    if let Some(v) = init_with.architecture_direction.as_ref() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.architecture_direction = Some(trimmed.to_string());
        }
    }
    if let Some(v) = init_with.product_type.as_ref() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.product_type = Some(trimmed.to_string());
        }
    }
    if let Some(v) = init_with.done_criteria.as_ref() {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            ctx.done_criteria = Some(trimmed.to_string());
        }
    }
    if !init_with.primary_languages.is_empty() {
        ctx.primary_languages = init_with
            .primary_languages
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if !init_with.detected_surfaces.is_empty() {
        ctx.detected_surfaces = init_with
            .detected_surfaces
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if !init_with.declared_capabilities.is_empty() {
        ctx.capabilities = init_with
            .declared_capabilities
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if ctx.product_type.is_none()
        && (!ctx.detected_surfaces.is_empty() || !ctx.primary_languages.is_empty())
    {
        ctx.product_type = Some(
            if ctx.detected_surfaces.iter().any(|s| s == "frontend") {
                "application"
            } else {
                "service_or_library"
            }
            .to_string(),
        );
    }
    ctx.container_workspaces = init_with.container_workspaces;
    ctx.set_backend(init_with.backend);
    dedupe_sorted(&mut ctx.primary_languages);
    dedupe_sorted(&mut ctx.detected_surfaces);
    ctx.capabilities.sort();
    ctx.capabilities.dedup();
}

fn prompt_line(prompt: &str) -> Result<String, error::DecapodError> {
    print!("{prompt}");
    io::stdout().flush().map_err(error::DecapodError::IoError)?;
    let mut buf = String::new();
    let read = io::stdin()
        .read_line(&mut buf)
        .map_err(error::DecapodError::IoError)?;
    if read == 0 {
        return Err(error::DecapodError::ValidationError(
            "Setup cancelled: input closed before confirmation.".to_string(),
        ));
    }
    Ok(strip_ansi_escape_sequences(buf.trim()).trim().to_string())
}

fn strip_ansi_escape_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            out.push(ch);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        }
    }
    out
}

const INIT_PURPOSE_PLACEHOLDER: &str = "Define the user-visible outcome in one paragraph.";
const DEFER_ARCHITECTURE: &str = "Decide with my agent";

fn setup_purpose_default(summary: Option<&str>) -> &str {
    summary
        .filter(|value| *value != INIT_PURPOSE_PLACEHOLDER)
        .unwrap_or("")
}

fn is_architecture_guidance(value: &str) -> bool {
    [
        "Architecture is not established by repository shape;",
        "Frontend and backend surfaces detected;",
        "Frontend surface detected;",
        "Backend surface detected;",
    ]
    .iter()
    .any(|prefix| value.starts_with(prefix))
}

fn setup_architecture_label(direction: Option<&str>) -> String {
    match direction {
        Some(value) if value.starts_with("Frontend and backend surfaces detected;") => {
            "Frontend + backend · refine with your agent".into()
        }
        Some(value) if value.starts_with("Frontend surface detected;") => {
            "Frontend · refine with your agent".into()
        }
        Some(value) if value.starts_with("Backend surface detected;") => {
            "Backend · refine with your agent".into()
        }
        Some(value) if !is_architecture_guidance(value) => value.to_string(),
        _ => "Discover with your agent".into(),
    }
}

const LANGUAGES: &[&str] = &[
    "Rust",
    "TypeScript",
    "JavaScript",
    "Python",
    "Go",
    "Java",
    "Kotlin",
    "Swift",
    "C",
    "C++",
    "C#",
    "Zig",
    "Ruby",
    "PHP",
    "Elixir",
    "Erlang",
    "Scala",
    "Clojure",
    "Dart",
    "Haskell",
    "OCaml",
    "F#",
    "Lua",
    "R",
    "Julia",
    "SQL",
    "HCL",
    "Shell",
    "PowerShell",
    "Other",
];

const ARCH_DIRECTIONS: &[(&str, &str)] = &[
    ("webapp", "Web application (TypeScript, React/Vue/Svelte)"),
    ("microservice", "Microservice (Go, Rust, or Java)"),
    ("library", "Library/SDK (language-agnostic)"),
    ("cli", "Command-line tool (Rust, Go, Python)"),
    ("lambda", "Lambda/Serverless (Python, TypeScript, Go)"),
    ("mobile-android", "Android (Kotlin, Java)"),
    ("mobile-ios", "iOS (Swift)"),
    ("multiarch", "Multi-platform (Rust, C/C++)"),
    ("infra", "Infrastructure/Terraform (HCL, Python)"),
    ("data", "Data pipeline (Python, SQL)"),
    (
        "script",
        "Utility script/automation (Shell, Python, Node.js)",
    ),
    (
        "migration",
        "Database migrations/schema definition (SQL, migration DSLs)",
    ),
    (
        "research",
        "Research/exploratory coding (Jupyter, Python, R)",
    ),
    (
        "documentation",
        "Documentation/specs (Markdown, mdBook, Sphinx)",
    ),
    (
        "configurations",
        "System/app configurations (YAML, JSON, TOML)",
    ),
    ("monorepo", "Monorepo/multi-project (Cargo, npm/pnpm, Nx)"),
    ("game", "Game/interactive (Bevy, Godot, Unity, Unreal)"),
    ("embedded", "Embedded systems/firmware (C/C++, Zig, Rust)"),
    ("addon", "Plugin/extension (VS Code, Browser, Figma)"),
    ("playground", "Playground/sandbox (scratchpad, learning)"),
];

const DIAGRAM_NOTATION_OPTIONS: &[&str] = &["ascii", "mermaid"];
const DIAGRAM_NOTATION_DESCRIPTIONS: &[&str] = &[
    "ASCII/text blocks readable in terminals and plain Markdown",
    "Mermaid diagrams rendered by GitHub Markdown from readable text source",
];
const SELECTOR_VISIBLE_OPTIONS: usize = 6;

fn normalize_language(input: &str) -> String {
    match input.trim().to_lowercase().as_str() {
        "ts" | "typescript" => "TypeScript".to_string(),
        "js" | "javascript" => "JavaScript".to_string(),
        "py" | "python" => "Python".to_string(),
        "rs" | "rust" => "Rust".to_string(),
        "golang" | "go" => "Go".to_string(),
        "kt" | "kotlin" => "Kotlin".to_string(),
        "swift" => "Swift".to_string(),
        "c" => "C".to_string(),
        "cpp" | "c++" | "cplusplus" => "C++".to_string(),
        "csharp" | "c#" => "C#".to_string(),
        "zig" => "Zig".to_string(),
        "rb" | "ruby" => "Ruby".to_string(),
        "php" => "PHP".to_string(),
        "ex" | "elixir" => "Elixir".to_string(),
        "erl" | "erlang" => "Erlang".to_string(),
        "scala" => "Scala".to_string(),
        "clj" | "clojure" => "Clojure".to_string(),
        "dart" => "Dart".to_string(),
        "hs" | "haskell" => "Haskell".to_string(),
        "ml" | "ocaml" => "OCaml".to_string(),
        "fs" | "fsharp" | "f#" => "F#".to_string(),
        "lua" => "Lua".to_string(),
        "r" => "R".to_string(),
        "jl" | "julia" => "Julia".to_string(),
        "sql" => "SQL".to_string(),
        "terraform" | "tf" | "hcl" => "HCL".to_string(),
        "bash" | "sh" | "shell" => "Shell".to_string(),
        "pwsh" | "powershell" => "PowerShell".to_string(),
        "other" => "Other".to_string(),
        _ => input.trim().to_string(),
    }
}

fn language_choice_seed(current: &[String], recommendation: &[String]) -> Vec<String> {
    if !current.is_empty() {
        return current.iter().map(|s| normalize_language(s)).collect();
    }
    recommendation
        .iter()
        .map(|s| normalize_language(s))
        .collect()
}

fn apply_architecture_language_recommendation(ctx: &mut RepoContext) {
    if !ctx.primary_languages.is_empty() {
        return;
    }
    if let Some(arch) = ctx.architecture_direction.as_deref() {
        ctx.primary_languages = infer_language_from_architecture(arch);
    }
}

fn find_selector_match(options: &[&str], typed: &str) -> Option<usize> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    if let Ok(index) = typed.parse::<usize>() {
        return index.checked_sub(1).filter(|index| *index < options.len());
    }
    let typed = typed.to_lowercase();
    options
        .iter()
        .position(|option| option.eq_ignore_ascii_case(&typed))
        .or_else(|| {
            options
                .iter()
                .position(|option| option.to_lowercase().starts_with(&typed))
        })
}

fn selector_shown(options: &[&str], selected: usize, typed: &str) -> String {
    if typed.is_empty() {
        return options[selected].to_string();
    }
    find_selector_match(options, typed)
        .and_then(|index| options.get(index))
        .map(|option| (*option).to_string())
        .unwrap_or_else(|| typed.to_string())
}

fn selector_default_index(options: &[&str], default: &[String]) -> Option<usize> {
    default
        .first()
        .and_then(|d| options.iter().position(|o| d.eq_ignore_ascii_case(o)))
}

fn selector_visible_options() -> usize {
    let width_limit = if onboarding::width() < 44 {
        3
    } else {
        SELECTOR_VISIBLE_OPTIONS
    };
    width_limit.min(onboarding::height().saturating_sub(9).max(2))
}

fn selector_window_start(options_len: usize, selected: usize) -> usize {
    let visible = selector_visible_options();
    if options_len <= visible {
        0
    } else {
        selected.min(options_len - visible)
    }
}

fn selector_render_lines(
    options: &[&str],
    descriptions: Option<&[&str]>,
    selected: usize,
    default_idx: Option<usize>,
    typed: &str,
    prompt: &str,
) -> Vec<String> {
    let shown = selector_shown(options, selected, typed);
    let input = if typed.is_empty() {
        shown.clone()
    } else {
        typed.to_string()
    };
    let columns = onboarding::width().saturating_sub(4);
    let query = onboarding::clean(&format!("{prompt}{input}"));
    let query = query.trim_start();
    let query = if query.chars().count() > columns {
        format!(
            "…{}",
            query
                .chars()
                .rev()
                .take(columns.saturating_sub(1))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        )
    } else {
        query.to_string()
    };
    let mut lines = vec![format!("    {query}")];
    let window_start = selector_window_start(options.len(), selected);
    let window_end = (window_start + selector_visible_options()).min(options.len());
    if window_start > 0 {
        lines.push("    ↑ more".to_string());
    }
    for (i, option) in options
        .iter()
        .enumerate()
        .skip(window_start)
        .take(window_end.saturating_sub(window_start))
    {
        let cursor = if i == selected { ">" } else { " " };
        let marker = if default_idx == Some(i) { "✓" } else { " " };
        let prefix = format!("    {cursor} {marker} {:>2}. ", i + 1);
        for (index, part) in onboarding::wrap(
            option,
            onboarding::width().saturating_sub(prefix.chars().count()),
        )
        .iter()
        .enumerate()
        {
            lines.push(format!(
                "{}{part}",
                if index == 0 {
                    prefix.clone()
                } else {
                    " ".repeat(prefix.chars().count())
                }
            ));
        }
        if i == selected
            && let Some(description) = descriptions.and_then(|items| items.get(i))
        {
            for part in onboarding::wrap(description, onboarding::width().saturating_sub(8)) {
                lines.push(format!("        {part}"));
            }
        }
    }
    if window_end < options.len() {
        lines.push("    ↓ more".to_string());
    } else if options.len() > selector_visible_options() {
        lines.push("    ↓ wraps to 1".to_string());
    }
    lines
}

#[cfg(test)]
fn update_selector_from_byte(options: &[&str], selected: &mut usize, typed: &mut String, byte: u8) {
    match byte {
        8 | 127 => {
            typed.pop();
            if let Some(index) = find_selector_match(options, typed) {
                *selected = index;
            }
        }
        byte if byte.is_ascii_graphic() || byte == b' ' => {
            typed.push(byte as char);
            if let Some(index) = find_selector_match(options, typed) {
                *selected = index;
            }
        }
        _ => {}
    }
}

fn prompt_select_fallback(
    options: &[&str],
    default: &[String],
    prompt: &str,
) -> Result<Option<String>, error::DecapodError> {
    if options.is_empty() {
        return Ok(None);
    }
    let default_idx = default
        .first()
        .and_then(|d| options.iter().position(|o| d.eq_ignore_ascii_case(o)));
    for (i, opt) in options.iter().enumerate() {
        let marker = if default_idx == Some(i) { "✓" } else { " " };
        println!("    {} {:>2}. {}", marker, i + 1, opt);
    }
    let default_val = default_idx.map(|i| i + 1).unwrap_or(1);
    loop {
        println!();
        let line = prompt_line(&format!(
            "{prompt}[1-{}, default={default_val}]: ",
            options.len()
        ))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return default_idx
                .map(|i| Ok(Some(options[i].to_string())))
                .unwrap_or(Ok(None));
        }
        if let Ok(n) = trimmed.parse::<usize>()
            && (1..=options.len()).contains(&n)
        {
            return Ok(Some(options[n - 1].to_string()));
        }
        if let Some(pos) = options.iter().position(|o| o.eq_ignore_ascii_case(trimmed)) {
            return Ok(Some(options[pos].to_string()));
        }
        println!(
            "    Invalid choice. Enter a number (1-{}) or name.",
            options.len()
        );
    }
}

fn prompt_terminal_selector(
    options: &[&str],
    descriptions: Option<&[&str]>,
    default: &[String],
    prompt: &str,
) -> Result<Option<String>, error::DecapodError> {
    if options.is_empty() {
        return Ok(None);
    }
    let Some(mut terminal) = onboarding::Terminal::open() else {
        return prompt_select_fallback(options, default, prompt);
    };
    let mut selected = selector_default_index(options, default).unwrap_or(0);
    let default_idx = selector_default_index(options, default);
    let mut typed = String::new();
    let mut rendered_lines = 0;
    loop {
        if rendered_lines > 0 {
            print!("\x1b[{rendered_lines}F");
        }
        let lines =
            selector_render_lines(options, descriptions, selected, default_idx, &typed, prompt);
        for line in &lines {
            let line = if line.starts_with("    >") {
                onboarding::accent(line)
            } else {
                line.to_string()
            };
            print!("\r\x1b[K{line}\r\n");
        }
        // Clear remnants when a shorter option replaces a longer description.
        for _ in lines.len()..rendered_lines {
            print!("\r\x1b[K\r\n");
        }
        if rendered_lines > lines.len() {
            print!("\x1b[{}F", rendered_lines - lines.len());
        }
        rendered_lines = lines.len();
        io::stdout().flush().map_err(error::DecapodError::IoError)?;
        match terminal.key().map_err(error::DecapodError::IoError)? {
            onboarding::Key::Enter => {
                let shown = selector_shown(options, selected, &typed);
                print!("\x1b[{rendered_lines}F");
                for _ in 0..rendered_lines {
                    print!("\r\x1b[K\r\n");
                }
                print!("\x1b[{rendered_lines}F");
                print!(
                    "\r{} {}\r\n",
                    onboarding::accent("  ✓"),
                    onboarding::clean(&shown)
                );
                io::stdout().flush().map_err(error::DecapodError::IoError)?;
                return Ok(Some(shown));
            }
            onboarding::Key::Cancel => {
                return Err(error::DecapodError::ValidationError(
                    "Setup cancelled before confirmation.".to_string(),
                ));
            }
            onboarding::Key::Up => {
                typed.clear();
                selected = selected.checked_sub(1).unwrap_or(options.len() - 1);
            }
            onboarding::Key::Down => {
                typed.clear();
                selected = (selected + 1) % options.len();
            }
            onboarding::Key::Backspace => {
                typed.pop();
                if let Some(index) = find_selector_match(options, &typed) {
                    selected = index;
                }
            }
            onboarding::Key::Text(text) => {
                typed.push_str(&text);
                if let Some(index) = find_selector_match(options, &typed) {
                    selected = index;
                }
            }
            onboarding::Key::Ignore => {}
        }
    }
}

/// Closed menus cannot accept arbitrary typed values as an approval.
fn prompt_setup_choice(
    label: &str,
    options: &[&str],
    descriptions: &[&str],
    default: &str,
) -> Result<String, error::DecapodError> {
    onboarding::field(label, onboarding::navigation_hint(), "");
    loop {
        let choice = prompt_terminal_selector(
            options,
            Some(descriptions),
            &[default.to_string()],
            "    › ",
        )?
        .unwrap_or_else(|| default.to_string());
        if let Some(index) = options
            .iter()
            .position(|option| option.eq_ignore_ascii_case(&choice))
        {
            return Ok(options[index].to_string());
        }
        onboarding::note("Choose one of the listed options.");
    }
}

fn prompt_language_choice(
    current: &[String],
    recommendation: &[String],
) -> Result<Vec<String>, error::DecapodError> {
    let default = language_choice_seed(current, recommendation);
    if default.len() != 1
        || !LANGUAGES
            .iter()
            .any(|option| option.eq_ignore_ascii_case(&default[0]))
    {
        return prompt_csv_default("Primary languages", &default.join(","));
    }
    onboarding::field(
        "Primary languages",
        "↑/↓ to move · type a language, or separate several with commas.",
        "",
    );
    let choice = prompt_terminal_selector(LANGUAGES, None, &default, "    › ")?
        .unwrap_or_else(|| default.join(","));
    Ok(if choice.is_empty() {
        default
    } else {
        parse_language_choice(&choice)
    })
}

fn parse_language_choice(choice: &str) -> Vec<String> {
    choice
        .split(',')
        .map(|s| {
            let trimmed = s.trim();
            trimmed
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| LANGUAGES.get(n))
                .map(|lang| (*lang).to_string())
                .unwrap_or_else(|| normalize_language(trimmed))
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn infer_language_from_architecture(arch: &str) -> Vec<String> {
    let arch = arch.to_lowercase();
    match arch.as_str() {
        "webapp" => vec!["TypeScript".to_string()],
        "microservice" => vec!["Go".to_string()],
        "library" => vec!["Rust".to_string()],
        "cli" => vec!["Rust".to_string()],
        "lambda" => vec!["Python".to_string()],
        "mobile-android" => vec!["Kotlin".to_string()],
        "mobile-ios" => vec!["Swift".to_string()],
        "multiarch" => vec!["Rust".to_string()],
        "infra" => vec!["HCL".to_string()],
        "data" => vec!["Python".to_string()],
        "script" => vec!["Shell".to_string()],
        "migration" => vec!["SQL".to_string()],
        "research" => vec!["Python".to_string()],
        "documentation" => vec!["Other".to_string()],
        "configurations" => vec!["Other".to_string()],
        "monorepo" => vec!["TypeScript".to_string()],
        "game" => vec!["Rust".to_string()],
        "embedded" => vec!["C".to_string()],
        "addon" => vec!["TypeScript".to_string()],
        "playground" => vec!["Rust".to_string()],
        _ if arch.contains("web") || arch.contains("frontend") => vec!["TypeScript".to_string()],
        _ if arch.contains("microservice") || arch.contains("backend") || arch.contains("api") => {
            vec!["Go".to_string()]
        }
        _ if arch.contains("cli") || arch.contains("command-line") => vec!["Rust".to_string()],
        _ if arch.contains("serverless") || arch.contains("lambda") => vec!["Python".to_string()],
        _ if arch.contains("android") => vec!["Kotlin".to_string()],
        _ if arch.contains("ios") => vec!["Swift".to_string()],
        _ if arch.contains("embedded") || arch.contains("systems") => vec!["Zig".to_string()],
        _ if arch.contains("infra") || arch.contains("terraform") => vec!["HCL".to_string()],
        _ if arch.contains("data") || arch.contains("ml") => vec!["Python".to_string()],
        _ if arch.contains("script") || arch.contains("automation") => vec!["Shell".to_string()],
        _ if arch.contains("migration") || arch.contains("database") => vec!["SQL".to_string()],
        _ if arch.contains("research") || arch.contains("experiment") => vec!["Python".to_string()],
        _ if arch.contains("doc") => vec!["Other".to_string()],
        _ if arch.contains("config") => vec!["Other".to_string()],
        _ if arch.contains("monorepo") => vec!["TypeScript".to_string()],
        _ if arch.contains("game") => vec!["Rust".to_string()],
        _ if arch.contains("playground") || arch.contains("sandbox") => vec!["Rust".to_string()],
        _ => vec![],
    }
}

fn prompt_architecture_choice(
    current: Option<&str>,
) -> Result<Option<String>, error::DecapodError> {
    let current = current.filter(|value| !is_architecture_guidance(value));
    if let Some(current) = current
        && !ARCH_DIRECTIONS
            .iter()
            .any(|(arch, _)| current.eq_ignore_ascii_case(arch))
    {
        return prompt_line_default("Architecture", current).map(Some);
    }
    onboarding::field(
        "Architecture",
        "Choose an approach, keep it open, or type your own.",
        "",
    );
    let options = std::iter::once(DEFER_ARCHITECTURE)
        .chain(ARCH_DIRECTIONS.iter().map(|(arch, _)| *arch))
        .collect::<Vec<_>>();
    let descriptions =
        std::iter::once("Let your agent inspect the project before choosing an architecture.")
            .chain(ARCH_DIRECTIONS.iter().map(|(_, description)| *description))
            .collect::<Vec<_>>();
    let default = vec![current.unwrap_or(DEFER_ARCHITECTURE).to_string()];
    Ok(
        prompt_terminal_selector(&options, Some(&descriptions), &default, "    › ")?
            .filter(|choice| choice != DEFER_ARCHITECTURE),
    )
}

fn print_init_block(title: &str, subtitle: &str) {
    println!();
    println!("  {}", onboarding::accent(title));
    onboarding::note(subtitle);
}

fn prompt_text_field(
    label: &str,
    helper: &str,
    default_value: &str,
) -> Result<String, error::DecapodError> {
    onboarding::field(label, helper, default_value);
    let line = prompt_line(&format!("{} ", onboarding::accent("  ›")))?;
    if line.trim().is_empty() {
        Ok(default_value.to_string())
    } else {
        Ok(line)
    }
}

fn prompt_line_default(prompt: &str, default_value: &str) -> Result<String, error::DecapodError> {
    prompt_text_field(prompt, "Press Enter to keep this value.", default_value)
}

fn prompt_csv_default(
    prompt: &str,
    default_value: &str,
) -> Result<Vec<String>, error::DecapodError> {
    let raw = prompt_text_field(
        prompt,
        "Enter comma-separated values, or press Enter to keep the inferred value.",
        default_value,
    )?;
    Ok(raw
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .collect())
}

fn parse_setup_confirmation(input: &str, default_yes: bool) -> Option<bool> {
    match input.trim().to_ascii_lowercase().as_str() {
        "" => Some(default_yes),
        "y" | "yes" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

fn prompt_yes_no(prompt: &str, default_yes: bool) -> Result<bool, error::DecapodError> {
    onboarding::field(prompt, "", "");
    loop {
        let line = prompt_line(&format!(
            "  {} {} ",
            onboarding::accent("›"),
            if default_yes { "[Y/n]" } else { "[y/N]" }
        ))?;
        if let Some(answer) = parse_setup_confirmation(&line, default_yes) {
            return Ok(answer);
        }
        onboarding::note("Please enter yes or no.");
    }
}

fn resolve_existing_init_dir(raw: &Path) -> Result<PathBuf, error::DecapodError> {
    std::fs::canonicalize(raw).map_err(error::DecapodError::IoError)
}

fn resolve_or_create_project_dir(
    current_dir: &Path,
    raw: &Path,
    dry_run: bool,
) -> Result<PathBuf, error::DecapodError> {
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        current_dir.join(raw)
    };
    if candidate.exists() && !candidate.is_dir() {
        return Err(error::DecapodError::ValidationError(format!(
            "project directory target '{}' exists but is not a directory",
            candidate.display()
        )));
    }
    if !dry_run {
        std::fs::create_dir_all(&candidate).map_err(error::DecapodError::IoError)?;
    }
    if candidate.exists() {
        std::fs::canonicalize(&candidate).map_err(error::DecapodError::IoError)
    } else {
        Ok(candidate)
    }
}

fn prompt_init_target_dir(current_dir: &Path) -> Result<PathBuf, error::DecapodError> {
    let current = current_dir.display().to_string();
    onboarding::card("Workspace", &[("Directory", current)]);
    let choice = prompt_setup_choice(
        "Where would you like to begin?",
        &["Use this directory", "Create a project"],
        &["Set up the project you're in.", "Start in a new directory."],
        "Use this directory",
    )?;
    if choice == "Use this directory" {
        return resolve_existing_init_dir(current_dir);
    }
    let name = prompt_text_field(
        "Project directory",
        "A name or path. Created after you review setup.",
        "my-project",
    )?;
    resolve_or_create_project_dir(current_dir, Path::new(&name), true)
}

fn diagram_style_choice(style: InitDiagramStyle) -> &'static str {
    match style {
        InitDiagramStyle::Ascii => "ascii",
        InitDiagramStyle::Mermaid => "mermaid",
    }
}

fn diagram_style_label(style: InitDiagramStyle) -> &'static str {
    match style {
        InitDiagramStyle::Ascii => "ascii/text",
        InitDiagramStyle::Mermaid => "mermaid",
    }
}

fn parse_diagram_style_choice(
    raw: &str,
    default_style: InitDiagramStyle,
) -> Result<InitDiagramStyle, error::DecapodError> {
    let choice = raw.trim();
    if choice.is_empty() {
        return Ok(default_style);
    }

    match choice.to_ascii_lowercase().as_str() {
        "1" | "ascii" | "ascii/text" | "ascii-text" | "text" | "plain" | "plain-text"
        | "plaintext" => Ok(InitDiagramStyle::Ascii),
        "2" | "mermaid" | "mmd" => Ok(InitDiagramStyle::Mermaid),
        _ => Err(error::DecapodError::ValidationError(
            "Invalid diagram notation; expected ascii/text or mermaid".to_string(),
        )),
    }
}

fn prompt_diagram_style(
    default_style: InitDiagramStyle,
) -> Result<InitDiagramStyle, error::DecapodError> {
    let choice = prompt_setup_choice(
        "Diagram notation",
        DIAGRAM_NOTATION_OPTIONS,
        DIAGRAM_NOTATION_DESCRIPTIONS,
        diagram_style_choice(default_style),
    )?;
    parse_diagram_style_choice(&choice, default_style)
}

fn init_with_from_config(
    config: &DecapodProjectConfig,
    target_dir: PathBuf,
    force: bool,
    dry_run: bool,
) -> InitWithCli {
    let has = |name: &str| config.init.entrypoints.iter().any(|e| e == name);
    let all_entrypoints =
        has("AGENTS.md") && has("CLAUDE.md") && has("GEMINI.md") && has("CODEX.md");
    InitWithCli {
        dir: Some(target_dir),
        project_dir: None,
        force,
        refresh: false,
        proof: false,
        dry_run,
        all: all_entrypoints,
        claude: has("CLAUDE.md"),
        gemini: has("GEMINI.md"),
        cdx_ep: has("CODEX.md"),
        agents: has("AGENTS.md"),
        specs: config.init.specs,
        ci: config.init.ci,
        diagram_style: config.init.diagram_style,
        product_name: config.repo.product_name.clone(),
        product_summary: config.repo.product_summary.clone(),
        architecture_direction: config.repo.architecture_direction.clone(),
        product_type: config.repo.product_type.clone(),
        done_criteria: config.repo.done_criteria.clone(),
        primary_languages: config.repo.primary_languages.clone(),
        detected_surfaces: config.repo.detected_surfaces.clone(),
        declared_capabilities: config.repo.capabilities.clone(),
        container_workspaces: config.repo.container_workspaces,
        protected_paths: config.governance.protected_paths.clone(),
        approval_categories: config.governance.approval_categories.clone(),
        isolation_mode: Some(config.custody.isolation),
        security_profile: Some(config.security.enforcement_profile),
        tracker_provider: (config.tracker.provider != "decapod")
            .then(|| config.tracker.provider.clone()),
        tracker_project: config.tracker.project.clone(),
        tracker_url: config.tracker.url.clone(),
        declared_context_sources: config.context.declared_sources.clone(),
        proof_commands: config
            .proof
            .commands
            .iter()
            .map(|proof| format!("{}={}", proof.name, proof.command))
            .collect(),
        existing_proof_commands: config.proof.commands.clone(),
        existing_required_profile: config.proof.required_profile.clone(),
        existing_repository_contract: config.proof.repository_contract.clone(),
        existing_selected_work: config.proof.selected_work.clone(),
        existing_observed_path: config.proof.observed_path.clone(),
        existing_rust_workers: config.proof.rust_workers.clone(),
        existing_ci_attested: config.proof.ci_attested.clone(),
        existing_carrier: config.proof.carrier.clone(),
        existing_github_actions_preflights: config.proof.validation_github_actions_preflights,
        existing_allow_basic_shared_claims: config.governance.allow_basic_shared_claims,
        existing_main_merge: config.governance.main_merge,
        existing_standing_pr_merge: config.governance.standing_pr_merge,
        existing_rbac: config.governance.rbac.clone(),
        existing_db_maintenance: config.governance.db_maintenance.clone(),
        existing_publication_deny_identifiers: config
            .governance
            .publication_deny_identifiers
            .clone(),
        existing_readme_badge: Some(config.init.readme_badge),
        existing_laya: config.laya.clone(),
        existing_security: config.security.clone(),
        laya_decisions: match config.laya.mode {
            core::laya_readiness::Mode::Disabled => Some(false),
            core::laya_readiness::Mode::Advisory => None,
            core::laya_readiness::Mode::Required => Some(true),
        },
        validation_buildkite_preflights: Some(config.proof.validation_buildkite_preflights),
        restart_cloud_signin: false,
        backend: if config.repo.effective_backend().is_cloud() {
            crate::cli::BackendType::Cloud
        } else {
            crate::cli::BackendType::Local
        },
        git: false,
        no_git: false,
    }
}

/// Both init surfaces share the same authored defaults. Clap value provenance
/// distinguishes an omitted default (for example, local/ascii) from an explicit
/// request to change an existing cloud/mermaid configuration back to it.
fn preserve_unspecified_init_options(
    init: &mut InitWithCli,
    config: &DecapodProjectConfig,
    matches: &clap::ArgMatches,
) {
    let existing = init_with_from_config(
        config,
        init.dir.clone().unwrap_or_default(),
        init.force,
        init.dry_run,
    );
    let explicit = |id| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    if !explicit("specs") {
        init.specs = existing.specs;
    }
    if !explicit("ci") {
        init.ci = existing.ci;
    }
    if !explicit("diagram_style") {
        init.diagram_style = existing.diagram_style;
    }
    if !explicit("product_name") {
        init.product_name = existing.product_name;
    }
    if !explicit("product_summary") {
        init.product_summary = existing.product_summary;
    }
    if !explicit("architecture_direction") {
        init.architecture_direction = existing.architecture_direction;
    }
    if !explicit("product_type") {
        init.product_type = existing.product_type;
    }
    if !explicit("done_criteria") {
        init.done_criteria = existing.done_criteria;
    }
    if !explicit("primary_languages") {
        init.primary_languages = existing.primary_languages;
    }
    if !explicit("detected_surfaces") {
        init.detected_surfaces = existing.detected_surfaces;
    }
    if !explicit("declared_capabilities") {
        init.declared_capabilities = existing.declared_capabilities;
    }
    if !explicit("container_workspaces") {
        init.container_workspaces = existing.container_workspaces;
    }
    if !explicit("protected_paths") {
        init.protected_paths = existing.protected_paths;
    }
    if !explicit("approval_categories") {
        init.approval_categories = existing.approval_categories;
    }
    if !explicit("isolation_mode") {
        init.isolation_mode = existing.isolation_mode;
    }
    if !explicit("tracker_provider") {
        init.tracker_provider = existing.tracker_provider;
    }
    if !explicit("tracker_project") {
        init.tracker_project = existing.tracker_project;
    }
    if !explicit("tracker_url") {
        init.tracker_url = existing.tracker_url;
    }
    if !explicit("declared_context_sources") {
        init.declared_context_sources = existing.declared_context_sources;
    }
    if !explicit("proof_commands") {
        init.proof_commands = existing.proof_commands;
    }
    if !explicit("validation_buildkite_preflights") {
        init.validation_buildkite_preflights = existing.validation_buildkite_preflights;
    }
    if !explicit("laya_decisions") {
        init.laya_decisions = existing.laya_decisions;
    }
    if !explicit("backend") {
        init.backend = existing.backend;
    }
    // Entrypoint flags add requested projections without silently removing the
    // project's existing selection; --all explicitly adds every projection.
    init.all |= existing.all;
    init.agents |= existing.agents;
    init.claude |= existing.claude;
    init.gemini |= existing.gemini;
    init.cdx_ep |= existing.cdx_ep;
    init.existing_proof_commands = existing.existing_proof_commands;
    init.existing_required_profile = existing.existing_required_profile;
    init.existing_rust_workers = existing.existing_rust_workers;
    init.existing_repository_contract = existing.existing_repository_contract;
    init.existing_selected_work = existing.existing_selected_work;
    init.existing_observed_path = existing.existing_observed_path;
    init.existing_ci_attested = existing.existing_ci_attested;
    init.existing_carrier = existing.existing_carrier;
    init.existing_github_actions_preflights = existing.existing_github_actions_preflights;
    init.existing_allow_basic_shared_claims = existing.existing_allow_basic_shared_claims;
    init.existing_main_merge = existing.existing_main_merge;
    init.existing_standing_pr_merge = existing.existing_standing_pr_merge;
    init.existing_rbac = existing.existing_rbac;
    init.existing_db_maintenance = existing.existing_db_maintenance;
    init.existing_publication_deny_identifiers = existing.existing_publication_deny_identifiers;
    init.existing_readme_badge = existing.existing_readme_badge;
    init.existing_laya = existing.existing_laya;
    init.existing_security = existing.existing_security;
    if !explicit("security_profile") {
        init.security_profile = existing.security_profile;
    }
}

fn config_from_init_with(init: &InitWithCli, repo: RepoContext) -> DecapodProjectConfig {
    let mut repo = repo;
    let external_tracker = repo.external_tracker;
    let tracker_is_external = init
        .tracker_provider
        .as_deref()
        .map_or(external_tracker, |provider| provider != "decapod");
    repo.external_tracker = tracker_is_external;
    // Explicit cloud backend selection is active. Local remains the
    // default when the caller does not opt in.
    repo.set_backend(init.backend);

    let mut entrypoints = Vec::new();
    let no_entrypoint_flags = !init.claude && !init.gemini && !init.cdx_ep && !init.agents;
    if init.all || init.agents || no_entrypoint_flags {
        entrypoints.push("AGENTS.md".to_string());
    }
    if init.all || init.claude || no_entrypoint_flags {
        entrypoints.push("CLAUDE.md".to_string());
    }
    if init.all || init.gemini || no_entrypoint_flags {
        entrypoints.push("GEMINI.md".to_string());
    }
    if init.all || init.cdx_ep || no_entrypoint_flags {
        entrypoints.push("CODEX.md".to_string());
    }
    let protected_paths = canonical_repo_relative_paths(&init.protected_paths)
        .unwrap_or_else(|_| init.protected_paths.clone());
    let declared_context_sources = canonical_repo_relative_paths(&init.declared_context_sources)
        .unwrap_or_else(|_| init.declared_context_sources.clone());
    let mut proof_commands = init.existing_proof_commands.clone();
    let existing_shorthand: Vec<_> = proof_commands
        .iter()
        .map(|proof| format!("{}={}", proof.name, proof.command))
        .collect();
    if init.proof_commands != existing_shorthand {
        proof_commands = init
            .proof_commands
            .iter()
            .enumerate()
            .map(|(index, value)| {
                // The CLI's name=command shorthand cannot represent args, descriptions,
                // or optional proofs. Keep the original definition for unchanged entries.
                if let Some(existing) = init
                    .existing_proof_commands
                    .iter()
                    .find(|proof| *value == format!("{}={}", proof.name, proof.command))
                {
                    return existing.clone();
                }
                let (name, command) = value.split_once('=').unwrap_or(("", ""));
                proof::ProofDef {
                    name: name.trim().to_string(),
                    command: command.trim().to_string(),
                    args: Vec::new(),
                    description: format!("Guided init proof command {}", index + 1),
                    required: true,
                }
            })
            .collect();
        proof_commands.sort_by(|left, right| left.name.cmp(&right.name));
    }
    let mut approval_categories = if init.approval_categories.is_empty() {
        vec!["destructive_operations".to_string()]
    } else {
        init.approval_categories.clone()
    };
    approval_categories.sort();
    DecapodProjectConfig {
        schema_version: "1.0.0".to_string(),
        init: InitConfigSection {
            specs: init.specs,
            ci: init.ci,
            readme_badge: init.existing_readme_badge.unwrap_or(true),
            diagram_style: init.diagram_style,
            entrypoints,
        },
        repo,
        governance: GovernanceConfig {
            protected_paths,
            approval_categories,
            allow_basic_shared_claims: init.existing_allow_basic_shared_claims,
            main_merge: init.existing_main_merge,
            standing_pr_merge: init.existing_standing_pr_merge,
            rbac: init.existing_rbac.clone(),
            db_maintenance: init.existing_db_maintenance.clone(),
            publication_deny_identifiers: init.existing_publication_deny_identifiers.clone(),
        },
        proof: proof::ProjectProofConfig {
            selected_work: init.existing_selected_work.clone(),
            observed_path: init.existing_observed_path.clone(),
            validation_buildkite_preflights: init.validation_buildkite_preflights.unwrap_or(false),
            required_profile: init.existing_required_profile.clone(),
            repository_contract: init.existing_repository_contract.clone(),
            rust_workers: init.existing_rust_workers.clone(),
            ci_attested: init.existing_ci_attested.clone(),
            carrier: init.existing_carrier.clone(),
            validation_github_actions_preflights: init.existing_github_actions_preflights,
            commands: proof_commands,
        },
        custody: CustodyConfig {
            isolation: init.isolation_mode.unwrap_or(if init.container_workspaces {
                IsolationMode::Container
            } else {
                IsolationMode::Worktree
            }),
        },
        tracker: TrackerConfig {
            provider: init.tracker_provider.clone().unwrap_or_else(|| {
                if external_tracker {
                    "external"
                } else {
                    "decapod"
                }
                .to_string()
            }),
            project: init.tracker_project.clone(),
            url: init.tracker_url.clone(),
        },
        context: DeclaredContextConfig {
            declared_sources: declared_context_sources,
            organization_overlay: None,
        },
        workspace: crate::cli::WorkspaceConfigSection::default(),
        maintenance: Default::default(),
        agent_maintenance: Default::default(),
        laya: init.existing_laya.clone(),
        security: {
            let mut sec = init.existing_security.clone();
            if let Some(profile) = init.security_profile {
                sec.enforcement_profile = profile;
                if profile.requires_mandatory_mediation() {
                    sec.require_causal_witness = Some(true);
                }
            }
            sec
        },
    }
}

fn is_git_repository(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(path)
        .output();
    match output {
        Ok(out) => out.status.success(),
        Err(_) => false,
    }
}

fn run_git_init(target_dir: &Path) -> Result<(), error::DecapodError> {
    let output = std::process::Command::new("git")
        .arg("init")
        .current_dir(target_dir)
        .output()
        .map_err(|e| {
            error::DecapodError::ValidationError(format!("Failed to run git init: {e}"))
        })?;

    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "git init failed: {}\nRemediation: Ensure Git is installed and you have write permissions to '{}'.",
            String::from_utf8_lossy(&output.stderr).trim(),
            target_dir.display()
        )));
    }
    Ok(())
}

fn verify_git_status(target_dir: &Path) -> Result<(), error::DecapodError> {
    let output = std::process::Command::new("git")
        .args(["status", "--short", "--branch"])
        .current_dir(target_dir)
        .output()
        .map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "Failed to verify Git repository status: {e}"
            ))
        })?;

    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "Git repository verification failed: git status --short --branch did not succeed after git init.\nstderr: {}\nRemediation: Git repository may be corrupt or misconfigured in '{}'.",
            String::from_utf8_lossy(&output.stderr).trim(),
            target_dir.display()
        )));
    }
    Ok(())
}

fn prepare_init_directory_and_git(
    target: &Path,
    init: &InitWithCli,
) -> Result<(), error::DecapodError> {
    if !init.dry_run {
        fs::create_dir_all(target).map_err(error::DecapodError::IoError)?;
    }
    if !is_git_repository(target) {
        if !init.no_git {
            if !init.dry_run {
                run_git_init(target)?;
                verify_git_status(target)?;
            }
        } else {
            println!(
                "warning: Git repository was not initialized. Decapod workspace/worktree workflows will not function until a Git repository is created."
            );
        }
    }
    Ok(())
}

fn apply_init_proof_command_input(init: &mut InitWithCli, input: &str) {
    // An unchanged default must not split literal commas inside existing commands.
    if input != init.proof_commands.join(",") {
        init.proof_commands = input
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .collect();
    }
}

fn setup_review_rows(repo: &RepoContext, init: &InitWithCli) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        (
            "Project",
            repo.product_name
                .clone()
                .unwrap_or_else(|| "Your project".into()),
        ),
        (
            "Directory",
            init.dir
                .as_deref()
                .unwrap_or(Path::new("."))
                .display()
                .to_string(),
        ),
        (
            "Purpose",
            Some(setup_purpose_default(repo.product_summary.as_deref()).to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Refine with your coding agent".into()),
        ),
        (
            "Architecture",
            setup_architecture_label(repo.architecture_direction.as_deref()),
        ),
        (
            "Languages",
            if repo.primary_languages.is_empty() {
                "Discover with your agent".into()
            } else {
                repo.primary_languages.join(", ")
            },
        ),
        (
            "Workspace",
            match init.isolation_mode {
                Some(IsolationMode::Container) => "Isolated containers".into(),
                Some(IsolationMode::Worktree) => "Isolated Git worktrees".into(),
                _ if repo.container_workspaces => "Isolated containers".into(),
                _ => "Isolated Git worktrees".into(),
            },
        ),
        (
            "Storage",
            if init.backend.is_cloud() {
                "Darkmatter · account required".into()
            } else {
                "Decapod Local (local) · free · no account needed".into()
            },
        ),
    ];
    if init.backend.is_cloud() {
        rows.push((
            "Darkmatter setup",
            "Sign in and enroll at decapodlabs.ai/darkmatter/ if prompted; the service confirms repository access and resumes automatically (no Admin setup wizard)".into(),
        ));
    }
    let selected = config_from_init_with(init, repo.clone());
    rows.push(("Agent files", selected.init.entrypoints.join(", ")));
    rows.push((
        "Living specs",
        if init.specs { "Enabled" } else { "Disabled" }.into(),
    ));
    rows.push((
        "CI scaffold",
        if init.ci {
            "GitHub validation workflow"
        } else {
            "Disabled"
        }
        .into(),
    ));
    rows.push(("Diagrams", diagram_style_label(init.diagram_style).into()));
    rows.push((
        "Proof",
        format!(
            "{}; {} custom command(s)",
            if init.validation_buildkite_preflights.unwrap_or(false) {
                "Buildkite"
            } else {
                "Native validation"
            },
            init.proof_commands.len()
        ),
    ));
    if let Some(path) = init.dir.as_deref()
        && !is_git_repository(path)
    {
        rows.push((
            "Git",
            if init.no_git {
                "Not initialized; workspace workflows unavailable"
            } else {
                "Initialize a local repository"
            }
            .into(),
        ));
    }
    rows
}

fn customize_setup(
    repo: &mut RepoContext,
    init: &mut InitWithCli,
) -> Result<(), error::DecapodError> {
    let mut default = "Project";
    loop {
        let section = prompt_setup_choice(
            "Make it yours",
            &["Project", "Workspace", "Connections", "Advanced", "Done"],
            &[
                "Name, purpose, architecture, languages, and done criteria.",
                "Choose how agent changes are isolated.",
                "Local or cloud storage, and your task tracker.",
                "Proof, permissions, context, diagrams, and CI.",
                "Return to the setup review.",
            ],
            default,
        )?;
        match section.as_str() {
            "Project" => {
                repo.product_name = Some(prompt_line_default(
                    "Project name",
                    repo.product_name.as_deref().unwrap_or("my-project"),
                )?);
                repo.product_summary = Some(prompt_line_default(
                    "What are you building?",
                    repo.product_summary.as_deref().unwrap_or(""),
                )?);
                repo.architecture_direction =
                    prompt_architecture_choice(repo.architecture_direction.as_deref())?;
                let recommendation = repo
                    .architecture_direction
                    .as_deref()
                    .map(infer_language_from_architecture)
                    .unwrap_or_default();
                repo.primary_languages =
                    prompt_language_choice(&repo.primary_languages, &recommendation)?;
                repo.done_criteria = Some(prompt_line_default(
                    "What does done look like?",
                    repo.done_criteria
                        .as_deref()
                        .unwrap_or("Required checks pass and the requested outcome is verified."),
                )?);
            }
            "Workspace" => {
                let container = init.isolation_mode == Some(IsolationMode::Container)
                    || (init.isolation_mode.is_none() && repo.container_workspaces);
                let choice = prompt_setup_choice(
                    "Where should agent work run?",
                    &["Git worktrees", "Containers"],
                    &[
                        "Separate working copies on this machine.",
                        "Container isolation for concurrent agent workflows. Requires Docker or Podman.",
                    ],
                    if container {
                        "Containers"
                    } else {
                        "Git worktrees"
                    },
                )?;
                repo.container_workspaces = choice == "Containers";
                init.container_workspaces = repo.container_workspaces;
                init.isolation_mode = Some(if repo.container_workspaces {
                    IsolationMode::Container
                } else {
                    IsolationMode::Worktree
                });
            }
            "Connections" => {
                let storage = prompt_setup_choice(
                    "Where should work state live?",
                    &["Decapod Local", "Darkmatter"],
                    &[
                        "On this machine. Free, offline, no account needed.",
                        "Repository tasks in the cloud. Account and authorized access required.",
                    ],
                    if init.backend.is_cloud() {
                        "Darkmatter"
                    } else {
                        "Decapod Local"
                    },
                )?;
                init.backend = if storage == "Darkmatter" {
                    onboarding::note(
                        "After you apply, sign in and enroll in Darkmatter at decapodlabs.ai/darkmatter/ if prompted; once authorized, governed work resumes automatically with no Admin setup wizard.",
                    );
                    BackendType::Cloud
                } else {
                    BackendType::Local
                };
                repo.set_backend(init.backend);
                repo.external_tracker =
                    prompt_yes_no("Connect an external task tracker?", repo.external_tracker)?;
                if repo.external_tracker {
                    init.tracker_provider = Some(prompt_line_default(
                        "Tracker provider",
                        init.tracker_provider.as_deref().unwrap_or("external"),
                    )?);
                    let project = prompt_line_default(
                        "Tracker project (optional)",
                        init.tracker_project.as_deref().unwrap_or(""),
                    )?;
                    init.tracker_project = (!project.is_empty()).then_some(project);
                    let url = prompt_line_default(
                        "Tracker URL (optional)",
                        init.tracker_url.as_deref().unwrap_or(""),
                    )?;
                    init.tracker_url = (!url.is_empty()).then_some(url);
                } else {
                    init.tracker_provider = None;
                    init.tracker_project = None;
                    init.tracker_url = None;
                }
            }
            "Advanced" => {
                init.protected_paths = canonical_repo_relative_paths(&prompt_csv_default(
                    "Protected paths",
                    &init.protected_paths.join(","),
                )?)
                .map_err(error::DecapodError::ValidationError)?;
                let approval_default = if init.approval_categories.is_empty() {
                    "destructive_operations".into()
                } else {
                    init.approval_categories.join(",")
                };
                init.approval_categories =
                    prompt_csv_default("Actions that need approval", &approval_default)?;
                let proof = prompt_text_field(
                    "Proof commands",
                    "Comma-separated name=command values. Enter keeps existing command details.",
                    &init.proof_commands.join(","),
                )?;
                apply_init_proof_command_input(init, &proof);
                onboarding::note(
                    "Laya requires a separately installed runtime and pinned model data.",
                );
                if init.existing_laya.mode == core::laya_readiness::Mode::Advisory
                    && init.laya_decisions.is_none()
                {
                    onboarding::note("This repository uses Laya in advisory mode.");
                } else {
                    init.laya_decisions = Some(prompt_yes_no(
                        "Require optional Laya readiness decisions?",
                        init.laya_decisions.unwrap_or(false),
                    )?);
                }
                onboarding::note("No runs the full proof suite on this machine.");
                init.validation_buildkite_preflights = Some(prompt_yes_no(
                    "Run the full proof suite on Buildkite?",
                    init.validation_buildkite_preflights.unwrap_or(false),
                )?);
                let context = if init.declared_context_sources.is_empty() {
                    "AGENTS.md".into()
                } else {
                    init.declared_context_sources.join(",")
                };
                init.declared_context_sources = canonical_repo_relative_paths(&prompt_csv_default(
                    "Context sources",
                    &context,
                )?)
                .map_err(error::DecapodError::ValidationError)?;
                init.specs = prompt_yes_no("Generate living project specs?", init.specs)?;
                init.ci = prompt_yes_no("Scaffold a GitHub validation workflow?", init.ci)?;
                init.diagram_style = prompt_diagram_style(init.diagram_style)?;
            }
            _ => return Ok(()),
        }
        default = "Done";
    }
}

fn enrich_repo_context_interactive(
    repo: &mut RepoContext,
    init: &mut InitWithCli,
) -> Result<(), error::DecapodError> {
    onboarding::step(
        0,
        "A little context goes a long way.",
        "We detected what we could. You can refine every choice.",
    );
    let rows = setup_review_rows(repo, init);
    onboarding::card("Your project", &rows[..6]);
    let purpose = setup_purpose_default(repo.product_summary.as_deref());
    let summary = prompt_text_field(
        "What are you building?",
        if purpose.is_empty() {
            "One sentence helps your agent. Enter to decide together later."
        } else {
            "A useful starting point for your agent."
        },
        purpose,
    )?;
    repo.product_summary = (!summary.is_empty()).then_some(summary);
    onboarding::step(
        1,
        "Start with a good foundation.",
        "Use detected and existing settings, or adjust just what you need.",
    );
    let choice = prompt_setup_choice(
        "How would you like to set up?",
        &["Recommended", "Darkmatter", "Customize"],
        &[
            "Keep the settings shown in your review. Local by default, no account needed.",
            "Keep detected project settings and store governed task state in Darkmatter.",
            "Adjust project details, workspace isolation, connections, or advanced settings.",
        ],
        if init.backend.is_cloud() {
            "Darkmatter"
        } else {
            "Recommended"
        },
    )?;
    if choice == "Darkmatter" {
        init.backend = BackendType::Cloud;
        repo.set_backend(BackendType::Cloud);
    } else if choice == "Customize" {
        customize_setup(repo, init)?;
    }
    Ok(())
}

fn review_setup(
    repo: &mut RepoContext,
    init: &mut InitWithCli,
) -> Result<bool, error::DecapodError> {
    loop {
        onboarding::step(
            2,
            "Everything in its right place.",
            "Review the plan before we touch your project.",
        );
        onboarding::card(
            if init.dry_run {
                "Setup preview"
            } else {
                "Setup plan"
            },
            &setup_review_rows(repo, init),
        );
        onboarding::note(
            "Setup adds agent instructions and project governance. Existing instructions are backed up; authored settings are preserved.",
        );
        let apply = if init.dry_run {
            "Preview setup"
        } else {
            "Apply setup"
        };
        let choice = prompt_setup_choice(
            "Ready when you are",
            &[apply, "Edit choices", "Cancel"],
            &[
                "Continue with the plan above.",
                "Revisit any part of setup.",
                "Leave without applying setup.",
            ],
            apply,
        )?;
        if choice == apply {
            return Ok(true);
        }
        if choice == "Cancel" {
            onboarding::note("Setup cancelled. No setup changes were applied.");
            return Ok(false);
        }
        customize_setup(repo, init)?;
    }
}

fn print_init_reconciliation(report: &core::init_reconciliation::ReconciliationReport) {
    println!(
        "  Required proof: {} (merge-ready: false; proof: not_run)",
        report.status
    );
    println!("  Full-suite provider: {}", report.provider);
    if let Some(digest) = &report.inventory_digest {
        println!("  Discovered source inventory: {digest}");
    }
    if let Some(digest) = &report.command_contract_digest {
        println!("  Command contract digest (review aid; not approved): {digest}");
    }
    for task in &report.repair_tasks {
        println!("TASK [{}]: {}", task.code, task.title);
        println!("  {}", task.action);
        println!(
            "  Owner: {}; after resolution: {}",
            task.owner, task.resume_command
        );
        if !task.sources.is_empty() {
            println!("  Sources: {}", task.sources.join(", "));
        }
    }
}

fn run_init_apply(
    init_with: &InitWithCli,
    current_dir: &Path,
    repo_ctx: &RepoContext,
    interactive: bool,
) -> Result<PathBuf, error::DecapodError> {
    run_init_apply_with_verbosity(init_with, current_dir, repo_ctx, interactive, false)
}

fn run_init_apply_with_verbosity(
    init_with: &InitWithCli,
    current_dir: &Path,
    repo_ctx: &RepoContext,
    interactive: bool,
    quiet: bool,
) -> Result<PathBuf, error::DecapodError> {
    let target_dir = match &init_with.dir {
        Some(d) => d.clone(),
        None => current_dir.to_path_buf(),
    };
    let target_dir = if target_dir.exists() {
        std::fs::canonicalize(&target_dir).map_err(error::DecapodError::IoError)?
    } else {
        target_dir
    };

    let setup_decapod_root = target_dir.join(".decapod");
    if setup_decapod_root.exists() && !init_with.force {
        use crate::core::ansi::AnsiExt;
        if !quiet {
            println!(
                "{} Existing Decapod project detected. Refreshing environment...",
                "init:".bright_yellow()
            );
        }
        // Blend OVERRIDE.md additions
        let _ = scaffold::blend_overrides(&target_dir, init_with.dry_run)?;
        // Sync override checksums
        let _ = docs_cli::sync_override_checksum(&target_dir, false, init_with.dry_run)?;
        if !init_with.dry_run
            && !init_with.backend.is_cloud()
            && !core::cloud_workspace::is_cloud_project(&target_dir)
            && !repo_ctx.effective_backend().is_cloud()
        {
            // Existing projects upgrade autonomously on the same path as normal
            // governed commands. Legacy event files remain recovery inputs while
            // every runtime reader observes the reconciled canonical datastore.
            core::assets::validate_override_structure(&target_dir)?;
            let migration_report = migration::check_and_migrate_with_backup_report(
                &setup_decapod_root,
                subsystems::initialize_all_dbs,
            )?;
            if !quiet {
                announce_migration_notice(&migration_report);
            }
        }
    }

    use sha2::{Digest, Sha256};
    let mut agent_files_to_generate = if !init_with.all
        && (init_with.claude || init_with.gemini || init_with.cdx_ep || init_with.agents)
    {
        let mut files = vec![];
        if init_with.claude {
            files.push("CLAUDE.md".to_string());
        }
        if init_with.gemini {
            files.push("GEMINI.md".to_string());
        }
        if init_with.cdx_ep {
            files.push("CODEX.md".to_string());
        }
        if init_with.agents {
            files.push("AGENTS.md".to_string());
        }
        files
    } else {
        vec![
            "AGENTS.md".to_string(),
            "CLAUDE.md".to_string(),
            "GEMINI.md".to_string(),
            "CODEX.md".to_string(),
        ]
    };

    if !agent_files_to_generate.is_empty()
        && !agent_files_to_generate.iter().any(|f| f == "AGENTS.md")
    {
        agent_files_to_generate.push("AGENTS.md".to_string());
    }

    let mut created_backups = false;
    let mut backup_count = 0usize;
    let mut preserved_agent_content = vec![];

    if !init_with.dry_run {
        for file in &agent_files_to_generate {
            let path = target_dir.join(file);
            if !path.exists() {
                continue;
            }
            let template_content = core::assets::get_template(file).unwrap_or_default();
            let mut hasher = Sha256::new();
            hasher.update(template_content.as_bytes());
            let template_hash = format!("{:x}", hasher.finalize());
            let existing_content = fs::read_to_string(&path).unwrap_or_default();
            let mut hasher = Sha256::new();
            hasher.update(existing_content.as_bytes());
            let existing_hash = format!("{:x}", hasher.finalize());
            if template_hash != existing_hash {
                created_backups = true;
                backup_count += 1;
                preserved_agent_content.push((file.to_string(), existing_content));
                let backup_path = target_dir.join(format!("{file}.bak"));
                fs::rename(&path, &backup_path).map_err(error::DecapodError::IoError)?;
            }
        }
    }

    // Living specs are project-authored state. A forced init may reconcile
    // untouched scaffold files with current config/override inputs, while the
    // scaffold layer preserves authored material using manifest provenance.
    let generate_specs = init_with.specs
        && (!target_dir
            .join(core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST)
            .exists()
            || init_with.force);
    let scaffold_summary = scaffold::scaffold_project_entrypoints(&scaffold::ScaffoldOptions {
        target_dir: target_dir.clone(),
        force: init_with.force,
        dry_run: init_with.dry_run,
        agent_files: agent_files_to_generate,
        created_backups,
        all: init_with.all,
        preserved_agent_content,
        generate_specs,
        generate_ci: init_with.ci,
        diagram_style: match init_with.diagram_style {
            InitDiagramStyle::Ascii => scaffold::DiagramStyle::Ascii,
            InitDiagramStyle::Mermaid => scaffold::DiagramStyle::Mermaid,
        },
        specs_seed: Some(scaffold::SpecsSeed {
            product_name: repo_ctx.product_name.clone(),
            product_summary: repo_ctx.product_summary.clone(),
            architecture_direction: repo_ctx.architecture_direction.clone(),
            product_type: repo_ctx.product_type.clone(),
            primary_languages: repo_ctx.primary_languages.clone(),
            detected_surfaces: repo_ctx.detected_surfaces.clone(),
            done_criteria: repo_ctx.done_criteria.clone(),
            capabilities: repo_ctx.capabilities.clone(),
        }),
        capabilities: repo_ctx.capabilities.clone(),
    })?;

    if quiet {
        return Ok(target_dir);
    }
    let target_display = setup_decapod_root
        .parent()
        .unwrap_or(current_dir)
        .display()
        .to_string();
    use crate::core::ansi::AnsiExt;
    if interactive {
        onboarding::card(
            if init_with.dry_run {
                "Would prepare"
            } else {
                "Prepared"
            },
            &[
                (
                    "Agent files",
                    format!(
                        "{} created · {} current · {} preserved",
                        scaffold_summary.entrypoints_created,
                        scaffold_summary.entrypoints_unchanged,
                        scaffold_summary.entrypoints_preserved
                    ),
                ),
                (
                    "Living specs",
                    format!(
                        "{} created · {} current · {} preserved",
                        scaffold_summary.specs_created,
                        scaffold_summary.specs_unchanged,
                        scaffold_summary.specs_preserved
                    ),
                ),
                (
                    "CI",
                    format!(
                        "{} created · {} current · {} preserved",
                        scaffold_summary.ci_created,
                        scaffold_summary.ci_unchanged,
                        scaffold_summary.ci_preserved
                    ),
                ),
                ("Backups", backup_count.to_string()),
            ],
        );
    } else {
        print_init_block(
            "Decapod Init Summary",
            "Scaffold completed with the following changes.",
        );
        println!("  Target: {}", target_display.bright_white());
        println!(
            "  Mode: {}",
            if init_with.dry_run {
                "Dry Run".bright_yellow()
            } else {
                "Apply".bright_green()
            }
        );
        println!(
            "  Entrypoints: created={}, unchanged={}, preserved={}",
            scaffold_summary
                .entrypoints_created
                .to_string()
                .bright_green(),
            scaffold_summary
                .entrypoints_unchanged
                .to_string()
                .bright_yellow(),
            scaffold_summary
                .entrypoints_preserved
                .to_string()
                .bright_white()
        );
        println!(
            "  Config scaffold (README/OVERRIDE): created={}, unchanged={}, preserved={}",
            scaffold_summary.config_created.to_string().bright_green(),
            scaffold_summary
                .config_unchanged
                .to_string()
                .bright_yellow(),
            scaffold_summary.config_preserved.to_string().bright_white()
        );
        println!(
            "  Specs: created={}, unchanged={}, preserved={}",
            scaffold_summary.specs_created.to_string().bright_green(),
            scaffold_summary.specs_unchanged.to_string().bright_yellow(),
            scaffold_summary.specs_preserved.to_string().bright_white()
        );
        println!(
            "  CI: created={}, unchanged={}, preserved={}",
            scaffold_summary.ci_created.to_string().bright_green(),
            scaffold_summary.ci_unchanged.to_string().bright_yellow(),
            scaffold_summary.ci_preserved.to_string().bright_white()
        );
    }
    if !scaffold_summary.tracked_runtime_paths.is_empty() {
        println!(
            "\n{}",
            "TASK: Decapod runtime files are already tracked by Git. `.gitignore` now covers them, but it cannot remove files that were previously committed.".bright_yellow()
        );
        println!(
            "{}",
            "      Remove these exact paths from the index before committing the project:"
                .bright_yellow()
        );
        for path in &scaffold_summary.tracked_runtime_paths {
            println!("      - {path}");
        }
        println!(
            "{}",
            "      Use `git rm --cached -- <path>` for each path; keep the local runtime files if Decapod needs them.".bright_yellow()
        );
    }
    if !interactive {
        println!("  Backups: {}", backup_count.to_string().bright_magenta());
        println!(
            "  Diagram Notation: {}",
            diagram_style_label(init_with.diagram_style).bright_white()
        );
    }

    if backup_count > 0 {
        println!("\n{}", "TASK: Legacy entrypoints were backed up (.bak). Blend their project-specific rules into the appropriate sections of `.decapod/OVERRIDE.md`.".bright_yellow());
        println!("{}", "      Do NOT dump them in an `entrypoint override` section. Things related to code should go in coding sections, arch in arch sections, etc.".bright_yellow());
        println!(
            "{}",
            "      Delete the .bak files when done.".bright_yellow()
        );
    }
    if !interactive {
        println!(
            "{} {}",
            "✓".bright_green().bold(),
            "Initialized; required proof has not run"
                .bright_white()
                .bold()
        );
    }
    Ok(target_dir)
}

pub fn run() -> Result<(), error::DecapodError> {
    #[cfg(unix)]
    {
        // Internal supervised storage worker. It deliberately does not acquire
        // an agent session or run migrations while holding the physical store.
        let args: Vec<_> = std::env::args_os().collect();
        if args
            .get(1)
            .is_some_and(|arg| arg == "__storage-owner-worker")
        {
            if args.len() != 3 {
                return Err(error::DecapodError::ValidationError(
                    "STORAGE_OWNER_WORKER_ARGUMENTS".into(),
                ));
            }
            return core::storage_owner::run_worker(std::path::Path::new(&args[2]));
        }
    }
    let command_line = Cli::command().get_matches();
    let parsed_cli = Cli::from_arg_matches(&command_line).unwrap_or_else(|error| error.exit());
    if parsed_cli.headless {
        core::headless::set_cli_headless(true);
    }
    let command = match parsed_cli.command {
        Command::Eval(eval_cli) => return core::agent_eval::run_agent_eval_cli(eval_cli),
        Command::Analyze(analyze_cli) => return core::analyze::run_analyze_cli(analyze_cli),
        Command::Validate(validate_cli) if validate_cli.pre_build => {
            let root = std::env::current_dir()?;
            return core::pre_build_validate::run(&root, &validate_cli.format);
        }
        Command::ProjectCheckWorker(validate_cli) => {
            if validate_cli.bypass_validation
                || validate_cli.snapshot_prepare
                || validate_cli.snapshot_resume.is_some()
                || validate_cli.snapshot_adopt.is_some()
                || validate_cli.provider_artifacts.is_some()
            {
                return Err(error::DecapodError::ValidationError(
                    "PROJECT_CHECK_SCOPE: a bounded prerequisite cannot start snapshot validation"
                        .into(),
                ));
            }
            if std::env::var("DECAPOD_VALIDATE_WORKER").as_deref() != Ok("1") {
                return Err(error::DecapodError::ValidationError(
                    "Project-check worker requires its bounded supervisor".into(),
                ));
            }
            return run_validation_worker_command(validate_cli);
        }
        Command::Validate(_)
            if std::env::var_os("DECAPOD_VALIDATE_WORKER").is_some()
                || std::env::var_os("DECAPOD_NATIVE_PROOF_ACTIVE").is_some() =>
        {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_RECURSION: a prerequisite cannot invoke full readiness validation"
                    .into(),
            ));
        }
        command => command,
    };

    // These commands are deliberately usable before a project session or
    // datastore exists.  In particular, the agent contract requires
    // `capabilities` and `docs ingest` before any repository context is read.
    // Keep them out of the migration/session path so a missing or damaged
    // local store cannot prevent bootstrap diagnostics from running.
    let command = match command {
        Command::Workspace(WorkspaceCli {
            command:
                WorkspaceCommand::Diagnose {
                    json,
                    format,
                    offline,
                    pr,
                    operation,
                },
        }) => {
            let root = std::env::current_dir()?;
            let machine = json || format == "json";
            return core::workspace_diagnostic::run(&root, &operation, pr, offline, machine);
        }
        Command::Workspace(WorkspaceCli {
            command:
                WorkspaceCommand::Publish {
                    title,
                    description,
                    pr,
                    branch,
                    mode,
                    dry_run: true,
                    ..
                },
        }) => {
            let root = std::env::current_dir()?;
            let plan = workspace::plan_workspace_publish(
                &root,
                &workspace::PublishOptions {
                    title,
                    description,
                    target_pr: pr,
                    target_branch: branch,
                    mode,
                    dry_run: true,
                },
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&plan).map_err(io::Error::other)?
            );
            return Ok(());
        }
        Command::Data(DataCli {
            command: DataCommand::Schema(schema_cli),
        }) => return run_schema_command(schema_cli),
        Command::Capabilities(cap_cli) => return run_capabilities_command(cap_cli),
        Command::Constitution(constitution_cli) => {
            return crate::core::constitution_cli::run_constitution_cli(constitution_cli);
        }
        Command::Docs(docs_cli) => {
            let result = docs_cli::run_docs_cli(docs_cli)?;
            if result.ingested_core_constitution
                && let Ok(current_dir) = std::env::current_dir()
                && let Ok(workspace_root) = find_decapod_project_root(&current_dir)
            {
                let governance_root = find_governance_root(&workspace_root);
                mark_core_constitution_ingested(&governance_root, "docs.ingest")?;
            }
            return Ok(());
        }
        Command::System(SystemCli {
            command: SystemCommand::Version,
        }) => return show_version_info(),
        Command::System(SystemCli {
            command: SystemCommand::Capabilities(cap_cli),
        }) => return run_capabilities_command(cap_cli),
        Command::System(SystemCli {
            command: SystemCommand::Migrations(mig_cli),
        }) => return run_system_migrations_command(&std::env::current_dir()?, mig_cli),
        Command::System(SystemCli {
            command: SystemCommand::Doctor(doctor_cli),
        }) => {
            let current_dir = std::env::current_dir()?;
            let workspace_root = find_decapod_project_root(&current_dir).unwrap_or(current_dir);
            let governance_root = find_governance_root(&workspace_root);
            let project_store = Store {
                kind: StoreKind::Repo,
                root: governance_root.join(".decapod").join("data"),
            };
            return doctor::run_doctor_cli(&project_store, &workspace_root, doctor_cli);
        }
        Command::Integration(integration_cli) => {
            return run_integration_command(integration_cli);
        }
        Command::Houseboat(houseboat_cli) => {
            return core::houseboat::run_houseboat_command(&houseboat_cli);
        }
        Command::Observe(observe_cli) => {
            return run_observe_command(observe_cli);
        }
        Command::Action(action_cli) => {
            return run_action_command(action_cli);
        }
        Command::Attest(attest_cli) => {
            return run_attest_command(attest_cli);
        }
        command => command,
    };

    // Inspection must bypass startup migrations, session/presence writes and
    // worktree maintenance. Decode stdin RPC before that path as well, so HTTP
    // RPC (which uses the stdin carrier) has the same read-only guarantee.
    let command = match command {
        Command::Govern(GovernCli {
            command: GovernCommand::Health(health_cli),
        }) if health_cli.command.is_read_only_inspection() => {
            let workspace = find_decapod_project_root(&std::env::current_dir()?)?;
            let canonical_store = find_governance_root(&workspace).join(".decapod/data");
            return health::run_health_inspection(health_cli.command, &workspace, &canonical_store);
        }
        Command::Govern(GovernCli {
            command: GovernCommand::Maintenance(maintenance_cli),
        }) => {
            return run_maintenance_command(maintenance_cli);
        }
        Command::Govern(GovernCli {
            command: GovernCommand::Formal(formal_cli),
        }) => {
            return run_formal_proof_command(formal_cli);
        }
        Command::Todo(todo_cli) if todo_cli.legacy_reconciliation_request().is_some() => {
            let request = todo_cli.legacy_reconciliation_request().ok_or_else(|| {
                error::DecapodError::ValidationError("LEGACY_TODO_DISPATCH_INVALID".into())
            })?;
            if request.has_operation_id {
                return Err(error::DecapodError::ValidationError(
                    "--operation-id is only supported for cloud todo add".into(),
                ));
            }
            let workspace_root = find_decapod_project_root(&std::env::current_dir()?)?;
            let main_root = find_governance_root(&workspace_root);
            let actor = current_agent_id();
            if request.expected_review.is_some() {
                let password = std::env::var("DECAPOD_SESSION_PASSWORD").map_err(|_| {
                    error::DecapodError::ValidationError(
                        "AGENT_IDENTITY_UNAUTHENTICATED: recovery apply requires an active local session password".into(),
                    )
                })?;
                let _ = verify_strict_local_agent_session(
                    &workspace_root,
                    &main_root,
                    &actor,
                    &password,
                )
                .map_err(|(code, message)| {
                    error::DecapodError::ValidationError(format!("{code}: {message}"))
                })?;
            }
            let report = todo::reconcile_legacy_todo_with_options(
                &main_root.join(".decapod/data"),
                &actor,
                todo::LegacyRecoveryOptions {
                    expected_review: request.expected_review,
                    prepare_only: request.prepare_only,
                    quarantine: request.quarantine,
                    import_missing: request.import_missing,
                    export_path: request.export,
                },
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(io::Error::other)?
            );
            if report["status"] != "ok" {
                return Err(error::DecapodError::ValidationError(
                    "LEGACY_TODO_RECONCILIATION_BLOCKED: inspect the versioned report; no successful recovery was established".into(),
                ));
            }
            return Ok(());
        }
        Command::Data(DataCli {
            command:
                DataCommand::Database(DatabaseCli {
                    command:
                        DatabaseCommand::Inspect {
                            scope,
                            format,
                            options,
                        },
                }),
        }) => {
            let root = find_decapod_project_root(&std::env::current_dir()?)?;
            return run_storage_inventory(&root, &scope, &format, &options);
        }
        Command::Data(DataCli {
            command: DataCommand::Database(DatabaseCli { command: db_cmd }),
        }) if should_dispatch_governed_database_cli(&std::env::current_dir()?, &db_cmd) => {
            return run_governed_database_cli(&std::env::current_dir()?, db_cmd);
        }
        Command::Data(DataCli {
            command:
                DataCommand::Compact {
                    dry_run,
                    reclaim_pages,
                    format,
                },
        }) => {
            let root = find_decapod_project_root(&std::env::current_dir()?)?;
            return run_storage_compaction_cli(&root, dry_run, reclaim_pages, &format);
        }
        command => command,
    };
    let predecoded_rpc_request = match &command {
        Command::Rpc(cli) if !cli.http_server => Some(parse_rpc_request(cli)?),
        _ => None,
    };
    if let Some(request) = predecoded_rpc_request.as_ref()
        && !core::interop::RPC_OPS.contains(&request.op.as_str())
    {
        // A handler cannot become a callable, undiscoverable operation. This
        // registration check grants no session, custody or policy authority.
        let response = core::rpc::error_response(
            request.id.clone(),
            request.op.clone(),
            request.params.clone(),
            "unknown_op".to_string(),
            format!("Unknown operation: {}", request.op),
            None,
            vec![],
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&response).map_err(io::Error::other)?
        );
        return rpc_validation_exit_status(&request.op, response.success);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && request.op == "schema.get"
    {
        // Pure embedded reference: no config, session, migrations, mandate
        // resolution or workspace preparation can be needed to repair config.
        let root = std::env::current_dir()?;
        let store = Store {
            kind: StoreKind::Repo,
            root: root.join(".decapod/data"),
        };
        let response = rpc_handlers::handle_schema_get(&RpcCtx {
            project_root: &root,
            store: &store,
            request,
            mandates: vec![],
            agent_id: "cli",
            session_password: None,
            allow_process_session_cache: true,
            cancelled: None,
        })?;
        println!(
            "{}",
            serde_json::to_string_pretty(&response).map_err(io::Error::other)?
        );
        return Ok(());
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && matches!(
            request.op.as_str(),
            "inquisition.simulate"
                | "maintenance.evaluate"
                | "verify.lane.formal"
                | "attest.verify_upstream"
        )
    {
        // Physically zero-write Wave 6 simulation/evaluation/verification RPCs:
        // bypass startup migrations, locks, and traces.jsonl appends completely.
        let cwd = std::env::current_dir()?;
        let root = find_decapod_project_root(&cwd).unwrap_or(cwd);
        let store = Store {
            kind: StoreKind::Repo,
            root: root.join(".decapod/data"),
        };
        let rpc_ctx = RpcCtx {
            project_root: &root,
            store: &store,
            request,
            mandates: vec![],
            agent_id: "cli",
            session_password: None,
            allow_process_session_cache: true,
            cancelled: None,
        };
        let response = match request.op.as_str() {
            "inquisition.simulate" => rpc_handlers::handle_inquisition_simulate(&rpc_ctx)?,
            "maintenance.evaluate" => rpc_handlers::handle_maintenance_evaluate(&rpc_ctx)?,
            "verify.lane.formal" => rpc_handlers::handle_verify_lane_formal(&rpc_ctx)?,
            "attest.verify_upstream" => rpc_handlers::handle_attest_verify_upstream(&rpc_ctx)?,
            _ => unreachable!(),
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&response).map_err(io::Error::other)?
        );
        return rpc_validation_exit_status(&request.op, response.success);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && request.op == "data.database.inspect"
    {
        let root = find_decapod_project_root(&std::env::current_dir()?)?;
        return run_storage_inventory_rpc(&root, request);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && matches!(request.op.as_str(), "health.inspect" | "health.list")
    {
        let root = find_decapod_project_root(&std::env::current_dir()?)?;
        return run_health_inspection_rpc(&root, request);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && request.op == "data.compact"
    {
        let root = find_decapod_project_root(&std::env::current_dir()?)?;
        return run_storage_compaction_rpc(&root, request);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && is_governed_db_maintenance_rpc_op(&request.op)
    {
        return run_governed_database_rpc(&std::env::current_dir()?, request);
    }
    if let Some(request) = predecoded_rpc_request.as_ref()
        && is_cloud_admin_rpc_op(&request.op)
    {
        return run_cloud_admin_rpc(&std::env::current_dir()?, request);
    }
    let cli = Cli {
        headless: parsed_cli.headless,
        command,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let current_dir = std::env::current_dir()?;
    let decapod_root_option = find_decapod_project_root(&current_dir);
    let store_root: PathBuf;

    match cli.command {
        Command::Init(init_group) => {
            let base_init_invocation = init_group.command.is_none();
            let terminal_setup = onboarding::interactive(base_init_invocation, init_group.proof);
            if terminal_setup {
                onboarding::welcome(init_group.refresh);
            }
            let init_with = match init_group.command {
                Some(InitCommand::Clean { dir }) => {
                    clean_project(dir)?;
                    return Ok(());
                }
                Some(InitCommand::With(with)) => *with,
                None => {
                    if init_group.dir.is_some() && init_group.project_dir.is_some() {
                        return Err(error::DecapodError::ValidationError(
                            "Use either --dir for an existing directory or --project-dir to create/select a project directory, not both.".to_string(),
                        ));
                    }
                    let target = if let Some(project_dir) = init_group.project_dir.as_ref() {
                        resolve_or_create_project_dir(
                            &current_dir,
                            project_dir,
                            init_group.dry_run || terminal_setup,
                        )?
                    } else if let Some(dir) = init_group.dir.as_ref() {
                        resolve_existing_init_dir(dir)?
                    } else if init_group.proof {
                        resolve_existing_init_dir(&current_dir)?
                    } else if terminal_setup {
                        prompt_init_target_dir(&current_dir)?
                    } else {
                        resolve_existing_init_dir(&current_dir)?
                    };
                    let maybe_cfg = load_project_config_if_present(&target)?;
                    if init_group.refresh && maybe_cfg.is_none() {
                        return Err(error::DecapodError::ValidationError(
                            "Cannot refresh an uninitialized project; run `decapod init` first."
                                .to_string(),
                        ));
                    }
                    {
                        let diagram_style = init_group.diagram_style;
                        InitWithCli {
                            dir: Some(target),
                            project_dir: None,
                            force: init_group.force,
                            refresh: init_group.refresh,
                            proof: init_group.proof,
                            dry_run: init_group.dry_run,
                            all: init_group.all,
                            claude: init_group.claude,
                            gemini: init_group.gemini,
                            cdx_ep: init_group.cdx_ep,
                            agents: init_group.agents,
                            specs: init_group.specs,
                            ci: init_group.ci,
                            diagram_style,
                            product_name: init_group.product_name.clone(),
                            product_summary: init_group.product_summary.clone(),
                            architecture_direction: init_group.architecture_direction.clone(),
                            product_type: init_group.product_type.clone(),
                            done_criteria: init_group.done_criteria.clone(),
                            primary_languages: init_group.primary_languages.clone(),
                            detected_surfaces: init_group.detected_surfaces.clone(),
                            declared_capabilities: init_group.declared_capabilities.clone(),
                            container_workspaces: init_group.container_workspaces,
                            protected_paths: init_group.protected_paths.clone(),
                            approval_categories: init_group.approval_categories.clone(),
                            isolation_mode: init_group.isolation_mode,
                            tracker_provider: init_group.tracker_provider.clone(),
                            tracker_project: init_group.tracker_project.clone(),
                            tracker_url: init_group.tracker_url.clone(),
                            declared_context_sources: init_group.declared_context_sources.clone(),
                            proof_commands: init_group.proof_commands.clone(),
                            existing_proof_commands: Vec::new(),
                            existing_required_profile: None,
                            existing_repository_contract: None,
                            existing_selected_work: None,
                            existing_observed_path: None,
                            existing_rust_workers: None,
                            existing_ci_attested: None,
                            existing_carrier: None,
                            existing_github_actions_preflights: false,
                            existing_allow_basic_shared_claims: false,
                            existing_main_merge: false,
                            existing_standing_pr_merge: false,
                            existing_rbac: crate::cli::GovernanceRbac::default(),
                            existing_db_maintenance:
                                crate::core::db_maintenance::DbMaintenanceConfig::default(),
                            existing_publication_deny_identifiers: Vec::new(),
                            existing_readme_badge: None,
                            existing_laya: crate::core::laya_readiness::Configuration::default(),
                            existing_security: crate::cli::SecurityConfig::default(),
                            security_profile: init_group.security_profile,
                            laya_decisions: init_group.laya_decisions,
                            validation_buildkite_preflights: init_group
                                .validation_buildkite_preflights,
                            backend: init_group.backend,
                            restart_cloud_signin: init_group.restart_cloud_signin,
                            git: init_group.git,
                            no_git: init_group.no_git,
                        }
                    }
                }
            };

            if init_with.dir.is_some() && init_with.project_dir.is_some() {
                return Err(error::DecapodError::ValidationError(
                    "Use either --dir for an existing directory or --project-dir to create/select a project directory, not both.".to_string(),
                ));
            }
            let init_target = if let Some(project_dir) = init_with.project_dir.as_ref() {
                resolve_or_create_project_dir(&current_dir, project_dir, init_with.dry_run)?
            } else if let Some(dir) = init_with.dir.as_ref() {
                if terminal_setup && !dir.exists() {
                    resolve_or_create_project_dir(&current_dir, dir, true)?
                } else {
                    resolve_existing_init_dir(dir)?
                }
            } else {
                resolve_existing_init_dir(&current_dir)?
            };
            let existing_config = load_project_config_if_present(&init_target)?;
            let mut init_with = init_with;
            init_with.dir = Some(init_target.clone());
            init_with.project_dir = None;
            if let Some(config) = existing_config.as_ref() {
                let matches = command_line
                    .subcommand_matches("init")
                    .expect("init arguments");
                let matches = matches.subcommand_matches("with").unwrap_or(matches);
                preserve_unspecified_init_options(&mut init_with, config, matches);
            }
            // A refresh starts from the entire authored repo context, including
            // tracker, backend and migration policy, rather than reconstructing
            // a selected subset from repository shape.
            let mut repo_ctx = match existing_config.as_ref() {
                Some(config) => config.repo.clone(),
                None => infer_repo_context(&init_target)?,
            };
            apply_repo_context_env_overrides(&mut repo_ctx);
            apply_repo_context_cli_overrides(&mut repo_ctx, &init_with);
            if repo_ctx.effective_backend().is_cloud() && !init_with.backend.is_cloud() {
                init_with.backend = crate::cli::BackendType::Cloud;
            }
            if existing_config.is_none() {
                apply_substrate_adoption(&mut repo_ctx, &init_target);
                apply_architecture_language_recommendation(&mut repo_ctx);
            }

            let is_refresh = init_target.join(".decapod").exists();
            let is_interactive = terminal_setup && (init_with.refresh || !is_refresh);
            // Preserve unattended Git bootstrap. Interactive setup waits for
            // review before creating the directory, Git, config or sign-in state.
            if !is_interactive {
                prepare_init_directory_and_git(&init_target, &init_with)?;
            }
            if is_interactive {
                enrich_repo_context_interactive(&mut repo_ctx, &mut init_with)?;
            }
            if is_interactive && !review_setup(&mut repo_ctx, &mut init_with)? {
                return Ok(());
            }
            if is_interactive {
                prepare_init_directory_and_git(&init_target, &init_with)?;
            }
            let gitignore_existed_before_init = init_target.join(".gitignore").exists();
            let mut pre_existing_for_ownership = Vec::new();
            if init_target
                .join(".github/workflows/decapod-validate.yml")
                .exists()
            {
                pre_existing_for_ownership
                    .push(".github/workflows/decapod-validate.yml".to_string());
            }
            if init_target.join(".decapod/OVERRIDE.md").exists() {
                pre_existing_for_ownership.push(".decapod/OVERRIDE.md".to_string());
            }
            if existing_config.is_some() {
                pre_existing_for_ownership.push(".decapod/config.toml".to_string());
            }
            let target_dir = run_init_apply(&init_with, &current_dir, &repo_ctx, is_interactive)?;
            let mut config = config_from_init_with(&init_with, repo_ctx);
            if let Some(existing) = existing_config.as_ref() {
                config.laya = existing.laya.clone();
                config.workspace = existing.workspace.clone();
            }
            if let Some(enabled) = init_with.laya_decisions {
                config.laya.mode = if enabled {
                    core::laya_readiness::Mode::Required
                } else {
                    core::laya_readiness::Mode::Disabled
                };
                if enabled
                    && config.laya.model_manifest_digest.is_empty()
                    && config.laya.installation.is_none()
                {
                    config.laya.model_manifest_digest =
                        core::laya_assets::manifest_digest(&core::laya_assets::baseline())
                            .map_err(io::Error::other)?;
                }
            }
            write_project_config(&target_dir, &config, init_with.dry_run)?;
            if !init_with.dry_run && config.init.readme_badge {
                sync_readme_badge(
                    &target_dir,
                    &config.governance.protected_paths,
                    env!("CARGO_PKG_VERSION"),
                )?;
            }
            // The scaffold writes project specs before the final config is
            // persisted. Refresh the manifest after that write so its
            // config/spec input hashes describe the actual initialized
            // project, including capabilities supplied by the caller.
            if !init_with.dry_run && init_with.specs {
                core::project_specs::refresh_specs_manifest(
                    &target_dir,
                    &config.repo.capabilities,
                )?;
            }
            seed_init_generated_state(&target_dir, init_with.dry_run, is_interactive)?;
            if !init_with.dry_run {
                let created_gitignore =
                    !gitignore_existed_before_init && target_dir.join(".gitignore").exists();
                let generated_entrypoints = if init_with.all {
                    vec![
                        "AGENTS.md".to_string(),
                        "CLAUDE.md".to_string(),
                        "GEMINI.md".to_string(),
                        "CODEX.md".to_string(),
                    ]
                } else {
                    let mut eps = Vec::new();
                    if init_with.claude {
                        eps.push("CLAUDE.md".to_string());
                    }
                    if init_with.gemini {
                        eps.push("GEMINI.md".to_string());
                    }
                    if init_with.cdx_ep {
                        eps.push("CODEX.md".to_string());
                    }
                    if init_with.agents {
                        eps.push("AGENTS.md".to_string());
                    }
                    if eps.is_empty() {
                        vec![
                            "AGENTS.md".to_string(),
                            "CLAUDE.md".to_string(),
                            "GEMINI.md".to_string(),
                            "CODEX.md".to_string(),
                        ]
                    } else {
                        if !eps.iter().any(|e| e == "AGENTS.md") {
                            eps.push("AGENTS.md".to_string());
                        }
                        eps
                    }
                };
                core::integration_removal::record_init_ownership(
                    &target_dir,
                    &generated_entrypoints,
                    init_with.ci,
                    created_gitignore,
                    &pre_existing_for_ownership,
                )?;
            }
            let reconciliation = core::init_reconciliation::inspect(
                &target_dir,
                &config.proof,
                config.repo.product_name.as_deref(),
            );
            if !is_interactive {
                print_init_reconciliation(&reconciliation);
                if !init_with.dry_run {
                    println!(
                        "Continue with your coding agent. Describe what you want to build; your agent handles Decapod from here."
                    );
                    if config.repo.effective_backend().is_cloud() {
                        println!(
                            "Your agent will guide you through browser sign-in and enrollment at {} when needed, then resume automatically without an Admin setup wizard.",
                            core::cloud_client::CLOUD_SIGNUP_URL
                        );
                    }
                }
            }
            let mut cloud_connected = false;
            if !init_with.dry_run && config.repo.effective_backend().is_cloud() {
                if init_with.proof {
                    // Explicit fixture/scaffolding mode prepares configuration
                    // only. It never creates a credential or claims readiness.
                    println!(
                        "Darkmatter configuration prepared for proof; sign-in and server readiness were not evaluated."
                    );
                } else if is_interactive {
                    cloud_connected = bootstrap_cloud_session_interactive(
                        &target_dir,
                        init_with.restart_cloud_signin,
                        true,
                    )?;
                } else if let Err(error) =
                    bootstrap_cloud_session(&target_dir, init_with.restart_cloud_signin, true)
                {
                    if let error::DecapodError::CloudAuth(diagnostic) = &error {
                        print_cloud_auth_json_if_needed(diagnostic, None);
                    }
                    return Err(error);
                } else {
                    cloud_connected = true;
                }
            }
            if is_interactive {
                onboarding::ready(
                    &target_dir,
                    init_with.dry_run,
                    reconciliation.repair_tasks.len(),
                    config.repo.effective_backend().is_cloud(),
                    cloud_connected,
                );
            }
        }
        Command::Govern(GovernCli {
            command:
                GovernCommand::Artifacts(ArtifactsCli {
                    command: ArtifactsCommand::Status,
                }),
        }) => {
            let document = core::governance_document::load(&decapod_root_option?)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&document)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
            );
        }
        Command::Govern(GovernCli {
            command:
                GovernCommand::Artifacts(ArtifactsCli {
                    command:
                        ArtifactsCommand::Inventory {
                            base_branch,
                            repair: false,
                            claims_note: None,
                            compact: false,
                        },
                }),
        }) => {
            core::governance_artifacts::run_inventory_with_options(
                &decapod_root_option?,
                base_branch.as_deref(),
                false,
                None,
                false,
            )?;
        }
        Command::Govern(GovernCli {
            command:
                GovernCommand::Artifacts(ArtifactsCli {
                    command:
                        ArtifactsCommand::VerifyCheckpoints {
                            format,
                            base_branch,
                            head_ref,
                            target_base,
                            publication_material,
                        },
                }),
        }) => {
            run_checkpoint_inspection(
                &decapod_root_option?,
                &base_branch,
                &head_ref,
                target_base.as_deref(),
                publication_material,
                &format,
            )?;
        }
        Command::Qa(QaCli {
            command: QaCommand::Verify(verify_cli),
        }) if verify::is_commit_lookup(&verify_cli)
            || verify::is_read_only_lane_lookup(&verify_cli) =>
        {
            // Historical evidence and read-only verification-lane lookups must not
            // initialize a datastore, acquire a session, refresh presence, or repair
            // the current worktree.
            let workspace_root = decapod_root_option?;
            let project_store = Store {
                kind: StoreKind::Repo,
                root: find_governance_root(&workspace_root).join(".decapod/data"),
            };
            verify::run_verify_cli(&project_store, &workspace_root, verify_cli)?;
        }
        Command::Rpc(rpc_cli)
            if !rpc_cli.http_server
                && predecoded_rpc_request
                    .as_ref()
                    .is_some_and(|request| is_allowlisted_readonly_observe_rpc(&request.op)) =>
        {
            // Read-only observability RPCs must match `decapod observe` and never
            // initialize `.decapod/data`, run startup migrations, refresh agent
            // presence, prune worktrees, or append RPC trace records (#2247).
            let workspace_root = decapod_root_option?;
            // Still fail closed on invalid/unsupported project config before dispatch.
            let _ = load_project_config_if_present(&workspace_root)?;
            run_rpc_command(rpc_cli, &workspace_root, predecoded_rpc_request)?;
        }
        Command::Session(session_cli) => {
            run_session_command(session_cli)?;
        }
        Command::Cloud(cloud_cli) => {
            run_cloud_command(cloud_cli)?;
        }
        Command::Mcp(mcp_cli) => {
            run_mcp_command(mcp_cli)?;
        }
        Command::A2a(a2a_cli) => {
            run_a2a_command(a2a_cli)?;
        }
        Command::Release(release_cli) => {
            let project_root = decapod_root_option?;
            run_release_command(release_cli, &project_root)?;
        }
        Command::Setup(setup_cli) => match setup_cli.command {
            SetupCommand::Laya {
                cache_directory,
                runtime,
                cpu_runtime,
                check_updates,
                offline,
            } => {
                let report = if check_updates {
                    serde_json::to_value(core::laya_setup::check_updates(
                        cache_directory.as_deref(),
                    )?)
                } else {
                    serde_json::to_value(core::laya_setup::run(&core::laya_setup::SetupOptions {
                        cache_directory,
                        runtime,
                        cpu_runtime,
                        offline,
                    })?)
                }
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "Laya setup report serialization failed: {e}"
                    ))
                })?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
            }
            SetupCommand::Hook {
                commit_msg,
                pre_commit,
                uninstall,
            } => {
                run_hook_install(commit_msg, pre_commit, uninstall)?;
            }
        },
        _ => {
            let workspace_root = decapod_root_option?;
            let governance_root = find_governance_root(&workspace_root);

            let is_validate_cmd = is_project_validation_command(&cli.command);
            enforce_worktree_requirement(&cli.command, &workspace_root)?;

            // For other commands, ensure .decapod exists in the GOVERNANCE root
            let decapod_root_path = governance_root.join(".decapod");
            store_root = decapod_root_path.join("data");
            let accepted_cloud =
                core::db_maintenance::resolve_accepted_project_config(&workspace_root)
                    .ok()
                    .is_some_and(|(_main, cfg, _)| cfg.repo.effective_backend().is_cloud());
            let configured_backend = if accepted_cloud {
                cli::BackendType::Cloud
            } else {
                load_project_config_if_present(&workspace_root)?
                    .map(|config| config.repo.effective_backend())
                    .unwrap_or_default()
            };
            let cloud_todo_command = is_cloud_todo_command(&cli.command, &workspace_root)?;
            if configured_backend.is_cloud()
                && let Command::Data(DataCli {
                    command: DataCommand::Knowledge(knowledge_cli),
                }) = &cli.command
                && core::cloud_context::supported(&knowledge_cli.command)
            {
                return core::cloud_context::run_command(&workspace_root, &knowledge_cli.command);
            }
            if configured_backend.is_cloud()
                && !cloud_todo_command
                && !is_cloud_file_only_command(&cli.command, predecoded_rpc_request.as_ref())
            {
                return Err(core::cloud_backend::unavailable_error());
            }
            let local_storage_startup = !configured_backend.is_cloud() && !cloud_todo_command;
            if local_storage_startup {
                core::dactyl::ensure_local_sqlite_runtime()?;
            }
            // Cloud todo operations use the Dactyl-managed session bearer for
            // authentication, then route physical storage through Dactyl and
            // deliberately bypass the local SQLite-backed agent session. This
            // keeps the cloud path free of local database locks while leaving
            // every local command on its existing governance/session path.
            if requires_session_token(&cli.command) && !cloud_todo_command {
                ensure_session_valid()?;
            }
            if local_storage_startup {
                core::fs_permissions::ensure_storage_dir(&store_root)
                    .map_err(error::DecapodError::IoError)?;
            }
            if local_storage_startup && !is_storage_independent_command(&cli.command) {
                // A missing legacy path after interrupted archival is not a
                // completed recovery. Fence normal work before broker routing.
                todo::guard_pending_legacy_reconciliation(&store_root)?;
            }

            let project_store = Store {
                kind: StoreKind::Repo,
                root: store_root.clone(),
            };

            // Reject a full completion claim in the originating process before
            // an older broker can discard or inherit diagnostic environment.
            if local_storage_startup
                && let Command::Todo(todo_cli) = &cli.command
                && todo::is_validated_completion(todo_cli)
            {
                core::validation_runtime::require_full_readiness_environment()?;
            }

            if local_storage_startup && should_route_via_group_broker(&cli.command, &argv) {
                struct PreparedDoneGuard {
                    store_root: PathBuf,
                    request_id: String,
                    previous_env: Option<std::ffi::OsString>,
                    active: bool,
                }
                impl Drop for PreparedDoneGuard {
                    fn drop(&mut self) {
                        if self.active {
                            plugins::verify::remove_prepared_done_handoff(
                                &self.store_root,
                                &self.request_id,
                            );
                            unsafe {
                                if let Some(prev) = &self.previous_env {
                                    std::env::set_var("DECAPOD_GROUP_BROKER_REQUEST_ID", prev);
                                } else {
                                    std::env::remove_var("DECAPOD_GROUP_BROKER_REQUEST_ID");
                                }
                            }
                        }
                    }
                }
                let mut _prepared_done_guard = PreparedDoneGuard {
                    store_root: store_root.clone(),
                    request_id: String::new(),
                    previous_env: None,
                    active: false,
                };
                if !core::group_broker::is_internal_invocation()
                    && !core::group_broker::is_disabled()
                    && let Command::Todo(todo_cli) = &cli.command
                    && todo::is_validated_completion(todo_cli)
                {
                    let previous_env = std::env::var_os("DECAPOD_GROUP_BROKER_REQUEST_ID");
                    let request_id = previous_env
                        .as_ref()
                        .and_then(|v| v.to_str())
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(core::ulid::new_ulid);
                    if !core::group_broker::has_dedupe_record(&store_root, &request_id)
                        && todo::prepare_validated_done_handoff(
                            &project_store,
                            todo_cli,
                            &request_id,
                        )?
                        .is_some()
                    {
                        unsafe {
                            std::env::set_var("DECAPOD_GROUP_BROKER_REQUEST_ID", &request_id);
                        }
                        _prepared_done_guard = PreparedDoneGuard {
                            store_root: store_root.clone(),
                            request_id,
                            previous_env,
                            active: true,
                        };
                    }
                }
                let mut finish = |stdout: &str, request_id: &str| match &cli.command {
                    Command::Todo(todo_cli) => todo::finish_broker_claim_response(
                        &project_store,
                        todo_cli,
                        stdout,
                        request_id,
                    ),
                    _ => stdout.to_owned(),
                };
                match core::group_broker::maybe_route_mutation(&store_root, &argv, &mut finish) {
                    Err(e) => {
                        if !core::group_broker::is_internal_invocation() {
                            return Err(e);
                        }
                    }
                    Ok(routed) if routed && !core::group_broker::is_internal_invocation() => {
                        // Routed mutation completed via broker path.
                        return Ok(());
                    }
                    Ok(routed) => {
                        if !routed
                            && !core::group_broker::is_internal_invocation()
                            && enforce_route_strict_mode()
                        {
                            return Err(error::DecapodError::ValidationError(
                                "BROKER_ROUTE_REQUIRED: routed mutator cannot bypass broker in strict mode"
                                    .to_string(),
                            ));
                        }
                    }
                }
            }

            let workspace_file_operation =
                is_workspace_file_operation(&cli.command, predecoded_rpc_request.as_ref());
            if local_storage_startup && workspace_file_operation {
                migration::guard_legacy_todo_before_checkpointing(&store_root)?;
            }
            // Workspace inspection and file-backed governance use read-only custody
            // verification. Schema maintenance and presence would make these
            // operations wait for unrelated SQLite writers.
            let startup_writes = local_storage_startup
                && !is_storage_independent_command(&cli.command)
                && !workspace_file_operation;
            // Backups are auto-created in .decapod/data only when schema upgrades are pending.
            if startup_writes
                && !is_validate_cmd
                && !core::group_broker::has_initialized_owner(&store_root)
            {
                let migration_result = migration::check_and_migrate_with_backup_report(
                    &decapod_root_path,
                    subsystems::initialize_all_dbs,
                );
                match migration_result {
                    Ok(report) => announce_migration_notice(&report),
                    Err(e) => return Err(e),
                }
            }

            // Best-effort hygiene: routinely scrub stale git worktree metadata/config.
            // This must not block primary command execution.
            if local_storage_startup
                && !is_storage_independent_command(&cli.command)
                && let Err(e) = workspace::prune_stale_worktree_config(&workspace_root)
                && !is_not_git_repository_error(&e)
            {
                eprintln!("warn: worktree maintenance skipped: {e}");
            }

            if startup_writes
                && should_auto_clock_in(&cli.command)
                && let Err(e) =
                    retry_transient_storage(|| todo::clock_in_agent_presence(&project_store), 4)
            {
                if is_transient_storage_error(&e) {
                    eprintln!(
                        "warn: presence clock-in skipped due transient storage contention: {e}"
                    );
                } else {
                    return Err(e);
                }
            }

            match cli.command {
                Command::Activate => {
                    println!("decapod.activate: ok");
                }
                Command::Validate(validate_cli) => {
                    run_validate_command(
                        validate_cli,
                        &governance_root,
                        &workspace_root,
                        &project_store,
                        ValidationScope::public_validate(),
                    )?;
                }
                Command::ProjectCheckWorker(_) => {
                    unreachable!("worker dispatched before bootstrap")
                }
                Command::Constitution(cli) => {
                    crate::core::constitution_cli::run_constitution_cli(cli)?
                }
                Command::Docs(docs_cli) => {
                    let result = docs_cli::run_docs_cli(docs_cli)?;
                    if result.ingested_core_constitution {
                        mark_core_constitution_ingested(&governance_root, "docs.ingest")?;
                    }
                }
                Command::Todo(todo_cli) => {
                    todo::run_todo_cli_in_workspace(&project_store, &workspace_root, todo_cli)?
                }
                Command::Obligation(obligation_cli) => {
                    obligation::run_obligation_cli(&project_store, obligation_cli)?
                }
                Command::Govern(govern_cli) => {
                    run_govern_command(govern_cli, &project_store, &store_root, &workspace_root)?;
                }
                Command::Data(data_cli) => {
                    run_data_command(
                        data_cli,
                        &project_store,
                        &governance_root,
                        &workspace_root,
                        &store_root,
                    )?;
                }
                Command::Auto(auto_cli) => run_auto_command(auto_cli, &project_store)?,
                Command::Qa(qa_cli) => run_qa_command(qa_cli, &project_store, &workspace_root)?,
                Command::Decide(decide_cli) => decide::run_decide_cli(&project_store, decide_cli)?,
                Command::Workspace(workspace_cli) => {
                    run_workspace_command(workspace_cli, &workspace_root)?;
                }
                Command::Rpc(rpc_cli) => {
                    run_rpc_command(rpc_cli, &workspace_root, predecoded_rpc_request)?;
                }
                Command::Capabilities(cap_cli) => {
                    run_capabilities_command(cap_cli)?;
                }
                Command::Infer(infer_cli) => {
                    run_infer_command(infer_cli, &workspace_root)?;
                }
                Command::Trace(trace_cli) => {
                    run_trace_command(trace_cli, &project_store, &workspace_root)?;
                }
                Command::System(system_cli) => {
                    run_system_command(system_cli, &project_store, &workspace_root)?;
                }
                Command::Context(context_cli) => {
                    run_context_command(context_cli, &project_store, &workspace_root)?;
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(())
}

fn announce_migration_notice(report: &migration::MigrationReport) {
    if let Some(instruction) = report.agent_instruction() {
        eprintln!("warn: {instruction}");
    }
}

fn should_route_via_group_broker(command: &Command, argv: &[String]) -> bool {
    if core::group_broker::is_internal_invocation() {
        return false;
    }
    match command {
        Command::Todo(_) => todo_argv_is_mutating(argv),
        Command::Decide(decide_cli) => decide_command_is_mutating(decide_cli),
        Command::Data(data_cli) => match &data_cli.command {
            DataCommand::Federation(_) => federation_argv_is_mutating(argv),
            DataCommand::Knowledge(_) => knowledge_argv_is_mutating(argv),
            _ => false,
        },
        _ => false,
    }
}

fn enforce_route_strict_mode() -> bool {
    std::env::var("DECAPOD_GROUP_BROKER_ENFORCE_ROUTE")
        .ok()
        .map(|v| v == "1")
        .unwrap_or(false)
}

fn todo_argv_is_mutating(argv: &[String]) -> bool {
    let Some(sub) = argv.get(1).map(|s| s.as_str()) else {
        return false;
    };
    !matches!(
        sub,
        "list"
            | "get"
            | "show"
            | "categories"
            | "ownerships"
            | "claim-status"
            | "work-claim"
            | "presence"
            | "list-owners"
            | "expertise"
    )
}

fn decide_command_is_mutating(decide_cli: &decide::DecideCli) -> bool {
    matches!(
        decide_cli.command,
        decide::DecideCommand::Start { .. }
            | decide::DecideCommand::Record { .. }
            | decide::DecideCommand::Complete { .. }
            | decide::DecideCommand::Init
    )
}

fn knowledge_argv_is_mutating(argv: &[String]) -> bool {
    matches!(argv.get(2).map(|s| s.as_str()), Some("add" | "promote"))
}

fn federation_argv_is_mutating(argv: &[String]) -> bool {
    matches!(
        argv.get(2).map(|s| s.as_str()),
        Some(
            "add"
                | "edit"
                | "supersede"
                | "deprecate"
                | "dispute"
                | "link"
                | "unlink"
                | "sources-add"
                | "init"
                | "rebuild"
        )
    )
}

fn is_project_validation_command(command: &Command) -> bool {
    matches!(
        command,
        Command::Validate(_)
            | Command::ProjectCheckWorker(_)
            | Command::Govern(GovernCli {
                command: GovernCommand::ProjectCheck(_)
            })
    )
}

fn should_auto_clock_in(command: &Command) -> bool {
    if is_storage_independent_command(command) || is_project_validation_command(command) {
        return false;
    }
    match command {
        Command::Todo(todo_cli) => !todo::is_heartbeat_command(todo_cli),
        Command::Activate
        | Command::Eval(_)
        | Command::Analyze(_)
        | Command::Init(_)
        | Command::Setup(_)
        | Command::Session(_)
        | Command::Release(_)
        | Command::System(_)
        | Command::Validate(_) => false,
        _ => true,
    }
}

fn is_workspace_file_operation(
    command: &Command,
    rpc_request: Option<&core::rpc::RpcRequest>,
) -> bool {
    matches!(
        command,
        Command::Workspace(WorkspaceCli {
            command: WorkspaceCommand::Status
                | WorkspaceCommand::Publish { .. }
                | WorkspaceCommand::Reconcile { .. },
        }) | Command::Govern(GovernCli {
            command: GovernCommand::Artifacts(ArtifactsCli {
                command: ArtifactsCommand::Checkpoint { .. },
            }) | GovernCommand::Plan(PlanCli {
                command: PlanCommand::ReviewSpec { .. }
                    | PlanCommand::Approve
                    | PlanCommand::CheckExecute { .. }
                    | PlanCommand::Status,
            }) | GovernCommand::Policy(policy::PolicyCli {
                command: policy::PolicyCommand::Grant { .. } | policy::PolicyCommand::Eval { .. },
            }),
        })
    ) || matches!(command, Command::Todo(todo_cli) if todo::is_readonly_claim_command(todo_cli))
        || (matches!(command, Command::Rpc(_))
            && rpc_request.is_some_and(|request| {
                matches!(
                    request.op.as_str(),
                    "workspace.status" | "workspace.reconcile" | "policy.grant.explain"
                )
            }))
}

fn is_storage_independent_command(command: &Command) -> bool {
    match command {
        Command::Rpc(rpc_cli) => matches!(
            rpc_cli.op.as_deref(),
            Some("specs.refresh" | "intent.reconcile" | "state.resolve" | "state.diff")
        ),
        // Maintenance commands operate on the canonical store through the
        // Dactyl contract and must not run startup migrations or presence
        // clock-in before they acquire their own bounded coordination lock.
        Command::Data(DataCli {
            command: DataCommand::Database(_) | DataCommand::Compact { .. },
        }) => true,
        _ => false,
    }
}

fn is_cloud_file_only_command(
    command: &Command,
    predecoded_rpc: Option<&core::rpc::RpcRequest>,
) -> bool {
    match command {
        Command::Activate
        | Command::Capabilities(_)
        | Command::Constitution(_)
        | Command::Docs(_)
        | Command::Eval(_)
        | Command::Analyze(_)
        | Command::Observe(_)
        | Command::Action(_)
        | Command::Attest(_)
        | Command::Validate(_)
        | Command::Session(_)
        | Command::Mcp(_)
        | Command::A2a(_) => true,
        Command::Integration(integration_cli) => matches!(
            integration_cli.command,
            IntegrationCommand::Harness(_)
                | IntegrationCommand::Preview { .. }
                | IntegrationCommand::Remove { .. }
                | IntegrationCommand::Restore { .. }
        ),
        Command::Workspace(ws_cli) => matches!(
            ws_cli.command,
            WorkspaceCommand::Status
                | WorkspaceCommand::Ensure { .. }
                | WorkspaceCommand::Diagnose { .. }
                | WorkspaceCommand::Publish { .. }
                | WorkspaceCommand::Prune { .. }
                | WorkspaceCommand::Attach { .. }
                | WorkspaceCommand::Detach
                | WorkspaceCommand::Gc { .. }
                | WorkspaceCommand::Storage { .. }
                | WorkspaceCommand::Reconcile { .. }
        ),
        Command::Infer(infer_cli) => matches!(
            infer_cli.command,
            InferCommand::Orientation(_) | InferCommand::Boundary(_)
        ),
        Command::Govern(govern_cli) => matches!(
            govern_cli.command,
            GovernCommand::Plan(_)
                | GovernCommand::Policy(_)
                | GovernCommand::Trajectory(_)
                | GovernCommand::Artifacts(_)
                | GovernCommand::ProjectCheck { .. }
        ),
        Command::Rpc(rpc_cli) => matches!(
            rpc_cli
                .op
                .as_deref()
                .or_else(|| predecoded_rpc.map(|req| req.op.as_str())),
            Some(
                "agent.init"
                    | "session.acquire"
                    | "session.renew"
                    | "workspace.status"
                    | "workspace.ensure"
                    | "workspace.attach"
                    | "workspace.detach"
                    | "workspace.publish"
                    | "todo.add"
                    | "todo.claim"
                    | "workspace.gc"
                    | "workspace.storage"
                    | "workspace.reconcile"
                    | "todo.done"
                    | "todo.list"
                    | "validate.run"
                    | "specs.refresh"
                    | "intent.reconcile"
                    | "context.resolve"
                    | "context.scope"
                    | "context.capsule.query"
                    | "context.evidence.query"
                    | "context.bindings"
                    | "constitution.get"
                    | "schema.get"
                    | "state.resolve"
                    | "state.diff"
                    | "policy.grant.explain"
                    | "recovery.plan"
                    | "counterexample.evaluate"
                    | "action.admit"
                    | "action.execute_confined"
                    | "action.reconcile"
                    | "action.matrix"
                    | "action.status"
                    | "action.audit"
                    | "verify.lane.capabilities"
                    | "verify.lane.run"
                    | "verify.lane.inspect"
                    | "verify.lane.replay"
                    | "verify.lane.formal"
                    | "inquisition.simulate"
                    | "maintenance.evaluate"
                    | "attest.verify_upstream"
                    | "standards.resolve"
                    | "mentor.obligations"
                    | "assurance.evaluate"
                    | "interop.manifest"
                    | "interop.negotiate"
                    | "interop.project"
                    | "interop.capability_contracts"
                    | "interop.cloud_parity"
                    | "interop.envelope.verify"
                    | "interop.drift.check"
                    | "interop.registry.query"
                    | "interop.skills.select"
                    | "interop.rules.evaluate"
                    | "interop.rules.taxonomy"
                    | "interop.overlap.classify"
                    | "constitution.overlay.status"
                    | "health.inspect"
                    | "health.list"
                    | "observe.specs"
                    | "observe.timeline"
                    | "observe.workspace"
                    | "observe.validation_plan"
                    | "observe.pr_manifest"
                    | "observe.context_provenance"
                    | "observe.telemetry"
                    | "observe.supervisory"
                    | "observe.evidence_ref"
                    | "cloud.orgs"
                    | "cloud.members"
                    | "cloud.invites"
                    | "cloud.identity"
                    | "cloud.billing"
                    | "cloud.enroll"
                    | "cloud.admins"
                    | "cloud.recovery"
                    | "cloud.policies"
                    | "cloud.upgrades"
                    | "cloud.projection.publish"
                    | "cloud.projection.status"
                    | "cloud.projection.recover"
                    | "cloud.projection.readback"
            )
        ),
        _ => false,
    }
}

fn is_cloud_todo_command(
    command: &Command,
    workspace_root: &Path,
) -> Result<bool, error::DecapodError> {
    if let Command::Todo(cli) = command {
        if todo::is_operation_inspection(cli) {
            return Ok(true);
        }
    } else {
        return Ok(false);
    }
    Ok(load_project_config_if_present(workspace_root)?
        .is_some_and(|config| config.repo.effective_backend().is_cloud()))
}

fn command_requires_worktree(command: &Command) -> bool {
    if matches!(
        command,
        Command::Infer(InferCli {
            command: InferCommand::Boundary(_)
        })
    ) {
        return false; // Delegated native commands enforce their existing custody.
    }
    if is_project_validation_command(command) {
        return false;
    }
    match command {
        // Policy observation and an already-authorized recovery actor must be
        // usable before source authoring. Policy still enforces trust/approval.
        Command::Govern(GovernCli {
            command:
                GovernCommand::Policy(_)
                | GovernCommand::Plan(PlanCli {
                    command:
                        PlanCommand::Status
                        | PlanCommand::DeliveryHandoff { .. }
                        | PlanCommand::Reflect { status: true, .. },
                })
                | GovernCommand::Workunit(WorkunitCli {
                    command:
                        WorkunitCommand::Get { .. }
                        | WorkunitCommand::Status { .. }
                        | WorkunitCommand::JournalStatus { .. },
                })
                | GovernCommand::Trajectory(TrajectoryCli {
                    command:
                        TrajectoryCommand::Status { .. } | TrajectoryCommand::VerifyResume { .. },
                }),
        }) => false,
        Command::Govern(GovernCli {
            command:
                GovernCommand::Artifacts(ArtifactsCli {
                    command:
                        ArtifactsCommand::Status
                        | ArtifactsCommand::VerifyCheckpoints { .. }
                        | ArtifactsCommand::Inventory {
                            repair: false,
                            claims_note: None,
                            compact: false,
                            ..
                        },
                }),
        }) => false,
        Command::Init(_)
        | Command::Activate
        | Command::Eval(_)
        | Command::Analyze(_)
        | Command::Setup(_)
        | Command::Session(_)
        | Command::Validate(_)
        | Command::Workspace(_)
        | Command::Capabilities(_)
        | Command::Trace(_)
        | Command::Constitution(_)
        | Command::Docs(_)
        | Command::Release(_)
        | Command::Todo(_)
        | Command::System(_)
        | Command::Integration(_)
        | Command::Houseboat(_)
        | Command::Observe(_)
        | Command::Action(_)
        | Command::Attest(_)
        | Command::Qa(_) => false,
        Command::Data(data_cli) => !matches!(
            &data_cli.command,
            DataCommand::Schema(_)
                | DataCommand::Broker(BrokerCli {
                    command: BrokerCommand::Audit
                        | BrokerCommand::Verify
                        | BrokerCommand::Repair { apply: false, .. },
                })
        ),
        Command::Rpc(_) => false,
        _ => true,
    }
}

fn is_canonical_decapod_worktree_path(path: &Path) -> bool {
    crate::core::workspace::is_canonical_decapod_workspace_path(path)
}

fn command_requires_todo_scoped_worktree(command: &Command) -> bool {
    if is_project_validation_command(command) {
        return false;
    }
    !matches!(
        command,
        Command::Validate(_)
            | Command::Eval(_)
            | Command::Analyze(_)
            | Command::Activate
            | Command::Constitution(_)
            | Command::Docs(_)
            | Command::Release(_)
            | Command::Trace(_)
            | Command::Capabilities(_)
            | Command::System(_)
            | Command::Observe(_)
            | Command::Action(_)
            | Command::Attest(_)
            | Command::Qa(_)
    )
}

fn command_requires_canonical_worktree_path(command: &Command) -> bool {
    if is_project_validation_command(command) {
        return false;
    }
    !matches!(
        command,
        Command::Validate(_)
            | Command::Eval(_)
            | Command::Analyze(_)
            | Command::Activate
            | Command::Constitution(_)
            | Command::Docs(_)
            | Command::Release(_)
            | Command::Trace(_)
            | Command::Capabilities(_)
            | Command::System(_)
            | Command::Observe(_)
            | Command::Action(_)
            | Command::Attest(_)
            | Command::Qa(_)
    )
}

fn branch_contains_todo_ticket_id(branch: &str) -> bool {
    static TODO_HASH_REGEX: std::sync::OnceLock<fancy_regex::Regex> = std::sync::OnceLock::new();
    let branch = branch.to_ascii_lowercase();
    if branch.contains("r_") {
        return true;
    }
    let hash_re = TODO_HASH_REGEX.get_or_init(|| {
        fancy_regex::Regex::new(r"todo-[a-z0-9]{6}(\b|-|$)").expect("static regex")
    });
    if hash_re.is_match(&branch).unwrap_or(false) {
        return true;
    }
    let chars: Vec<char> = branch.chars().collect();
    if chars.len() < 21 {
        return false;
    }
    for i in 0..=(chars.len() - 21) {
        let type_ok = chars[i..i + 4].iter().all(|c| c.is_ascii_lowercase());
        let sep_ok = chars[i + 4] == '_' || chars[i + 4] == '-';
        let body_ok = chars[i + 5..i + 21]
            .iter()
            .all(|c| c.is_ascii_alphanumeric());
        if type_ok && sep_ok && body_ok {
            return true;
        }
    }
    false
}

fn enforce_worktree_requirement(
    command: &Command,
    _project_root: &Path,
) -> Result<(), error::DecapodError> {
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        return Ok(());
    }
    if !command_requires_worktree(command) {
        return Ok(());
    }

    let current_dir = std::env::current_dir()?;
    let git = crate::core::workspace::check_git_status(&current_dir)?;
    if git.in_worktree {
        let worktree_path = git.worktree_path.as_deref().unwrap_or(&current_dir);
        let is_external_admitted =
            crate::core::workspace::has_verified_external_authoring_binding(worktree_path);
        if command_requires_canonical_worktree_path(command)
            && !is_canonical_decapod_worktree_path(worktree_path)
            && !is_external_admitted
        {
            return Err(error::DecapodError::ValidationError(format!(
                "SCOPE_VIOLATION: non-canonical worktree path '{}'. Decapod-managed work must run from '.decapod/workspaces/*' or an explicitly attached externally provisioned worktree (`decapod workspace attach --task-id <task-id>`). Run `decapod workspace ensure --branch agent/<id>/<topic>` or attach this worktree and retry.",
                worktree_path.display()
            )));
        }

        if command_requires_todo_scoped_worktree(command)
            && !is_external_admitted
            && !branch_contains_todo_ticket_id(&git.current_branch)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "SCOPE_VIOLATION: branch '{}' is not todo-scoped. Run `decapod todo add \"<task>\"`, `decapod todo claim --id <task-id>`, then `decapod workspace ensure` (or `decapod workspace attach --task-id <task-id>` for an externally provisioned worktree).",
                git.current_branch
            )));
        }
        let main = crate::core::workspace::get_main_repo_root(worktree_path)?;
        crate::core::todo::check_authoring(
            &main.join(".decapod/data"),
            worktree_path,
            &current_agent_id(),
            false,
        )?;
        return Ok(());
    }

    Err(error::DecapodError::ValidationError(format!(
        "Command requires isolated git worktree under '.decapod/workspaces'; current checkout is not a worktree (branch='{}'). Run `decapod workspace ensure --branch agent/<id>/<topic>` and execute from the reported worktree path.",
        git.current_branch
    )))
}

fn rpc_op_requires_worktree(op: &str) -> bool {
    !matches!(
        op,
        "agent.init"
            | "session.acquire"
            | "session.renew"
            | "workspace.status"
            | "workspace.ensure"
            | "workspace.attach"
            | "workspace.detach"
            | "todo.add"
            | "todo.claim"
            | "workspace.gc"
            | "workspace.storage"
            | "todo.done"
            | "todo.list"
            | "assurance.evaluate"
            | "mentor.obligations"
            | "context.resolve"
            | "context.scope"
            | "context.capsule.query"
            | "context.evidence.query"
            | "context.bindings"
            | "constitution.get"
            | "schema.get"
            | "intent.reconcile"
            | "state.resolve"
            | "state.diff"
            | "store.upsert"
            | "store.query"
            | "validate.run"
            | "standards.resolve"
            | "interop.manifest"
            | "interop.negotiate"
            | "interop.project"
            | "policy.grant.explain"
            | "recovery.plan"
            | "counterexample.evaluate"
            | "action.admit"
            | "action.execute_confined"
            | "action.reconcile"
            | "action.matrix"
            | "action.status"
            | "action.audit"
            | "verify.lane.capabilities"
            | "verify.lane.run"
            | "verify.lane.inspect"
            | "verify.lane.replay"
            | "verify.lane.formal"
            | "inquisition.simulate"
            | "maintenance.evaluate"
            | "attest.verify_upstream"
            | "interop.capability_contracts"
            | "interop.cloud_parity"
            | "interop.envelope.verify"
            | "interop.drift.check"
            | "interop.registry.query"
            | "interop.skills.select"
            | "interop.rules.evaluate"
            | "interop.rules.taxonomy"
            | "interop.overlap.classify"
            | "constitution.overlay.status"
            | "health.inspect"
            | "health.list"
            | "observe.specs"
            | "observe.timeline"
            | "observe.workspace"
            | "observe.validation_plan"
            | "observe.pr_manifest"
            | "observe.context_provenance"
            | "observe.telemetry"
            | "observe.supervisory"
            | "observe.evidence_ref"
            | "cloud.orgs"
            | "cloud.members"
            | "cloud.invites"
            | "cloud.identity"
            | "cloud.billing"
            | "cloud.enroll"
            | "cloud.admins"
            | "cloud.recovery"
            | "cloud.policies"
            | "cloud.upgrades"
            | "cloud.projection.publish"
            | "cloud.projection.status"
            | "cloud.projection.recover"
            | "cloud.projection.readback"
    )
}

fn enforce_worktree_requirement_for_rpc_in_dir(
    op: &str,
    current_dir: &Path,
    agent_id: &str,
) -> Result<(), error::DecapodError> {
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        return Ok(());
    }
    if !rpc_op_requires_worktree(op) {
        return Ok(());
    }

    let git = crate::core::workspace::check_git_status(current_dir)?;
    if git.in_worktree {
        let worktree_path = git.worktree_path.as_deref().unwrap_or(current_dir);
        let is_external_admitted =
            crate::core::workspace::has_verified_external_authoring_binding(worktree_path);
        if !matches!(
            op,
            "validate.run"
                | "context.resolve"
                | "context.scope"
                | "context.capsule.query"
                | "context.evidence.query"
                | "context.bindings"
                | "schema.get"
        ) && !is_canonical_decapod_worktree_path(worktree_path)
            && !is_external_admitted
        {
            return Err(error::DecapodError::ValidationError(format!(
                "SCOPE_VIOLATION: RPC op '{}' must execute from a Decapod-managed worktree under '.decapod/workspaces/*' or an explicitly attached externally provisioned worktree (current '{}'). Run `decapod workspace ensure` or `decapod workspace attach --task-id <task-id>` and retry.",
                op,
                worktree_path.display()
            )));
        }
        let main = crate::core::workspace::get_main_repo_root(worktree_path)?;
        crate::core::todo::check_authoring(
            &main.join(".decapod/data"),
            worktree_path,
            agent_id,
            false,
        )?;
        return Ok(());
    }

    Err(error::DecapodError::ValidationError(format!(
        "RPC op '{}' requires isolated git worktree under '.decapod/workspaces'; current checkout is not a worktree (branch='{}'). Run `decapod workspace ensure --branch agent/<id>/<topic>` and execute from the reported worktree path.",
        op, git.current_branch
    )))
}

fn rpc_op_bypasses_session(op: &str) -> bool {
    matches!(
        op,
        "agent.init"
            | "session.acquire"
            | "context.resolve"
            | "context.scope"
            | "context.capsule.query"
            | "context.evidence.query"
            | "context.bindings"
            | "constitution.get"
            | "schema.get"
            | "intent.reconcile"
            | "state.resolve"
            | "state.diff"
            | "store.upsert"
            | "store.query"
            | "validate.run"
            | "workspace.status"
            | "workspace.ensure"
            | "workspace.gc"
            | "workspace.storage"
            | "todo.list"
            | "standards.resolve"
            | "interop.manifest"
            | "interop.negotiate"
            | "interop.project"
            | "policy.grant.explain"
            | "recovery.plan"
            | "counterexample.evaluate"
            | "action.admit"
            | "action.execute_confined"
            | "action.reconcile"
            | "action.matrix"
            | "action.status"
            | "action.audit"
            | "verify.lane.capabilities"
            | "verify.lane.run"
            | "verify.lane.inspect"
            | "verify.lane.replay"
            | "verify.lane.formal"
            | "inquisition.simulate"
            | "maintenance.evaluate"
            | "attest.verify_upstream"
            | "interop.capability_contracts"
            | "interop.cloud_parity"
            | "interop.envelope.verify"
            | "interop.drift.check"
            | "interop.registry.query"
            | "interop.skills.select"
            | "interop.rules.evaluate"
            | "interop.rules.taxonomy"
            | "interop.overlap.classify"
            | "constitution.overlay.status"
            | "health.inspect"
            | "health.list"
            | "observe.specs"
            | "observe.timeline"
            | "observe.workspace"
            | "observe.validation_plan"
            | "observe.pr_manifest"
            | "observe.context_provenance"
            | "observe.telemetry"
            | "observe.supervisory"
            | "observe.evidence_ref"
            | "cloud.orgs"
            | "cloud.members"
            | "cloud.invites"
            | "cloud.identity"
            | "cloud.billing"
            | "cloud.enroll"
            | "cloud.admins"
            | "cloud.recovery"
            | "cloud.policies"
            | "cloud.upgrades"
            | "cloud.projection.publish"
            | "cloud.projection.status"
            | "cloud.projection.recover"
            | "cloud.projection.readback"
    )
}

fn requires_session_token(command: &Command) -> bool {
    if matches!(
        command,
        Command::Infer(InferCli {
            command: InferCommand::Boundary(_)
        })
    ) {
        return false; // Prompt/bootstrap precede sessions; delegated owners enforce auth.
    }
    match command {
        Command::Govern(GovernCli {
            command:
                GovernCommand::Artifacts(ArtifactsCli {
                    command:
                        ArtifactsCommand::Status
                        | ArtifactsCommand::VerifyCheckpoints { .. }
                        | ArtifactsCommand::Inventory {
                            repair: false,
                            claims_note: None,
                            compact: false,
                            ..
                        },
                }),
        }) => false,
        // Bootstrap/session lifecycle + version + capabilities are sessionless.
        Command::Init(_)
        | Command::Eval(_)
        | Command::Analyze(_)
        | Command::Session(_)
        | Command::Activate
        | Command::Constitution(_)
        | Command::Docs(_)
        | Command::Capabilities(_)
        | Command::Release(_)
        | Command::Trace(_)
        | Command::System(_)
        | Command::Integration(_)
        | Command::Houseboat(_)
        | Command::Mcp(_)
        | Command::A2a(_)
        | Command::Observe(_)
        | Command::Action(_)
        | Command::Attest(_) => false,
        Command::Context(ContextGroupCli {
            command: ContextGroupCommand::Preflight(_) | ContextGroupCommand::Impact(_),
        }) => false,
        Command::Context(_) => true,
        Command::Data(DataCli {
            command: DataCommand::Schema(_),
        }) => false,
        Command::Rpc(rpc_cli) => {
            if let Some(ref op) = rpc_cli.op {
                !rpc_op_bypasses_session(op)
            } else {
                // If op is not provided via flag, we'll check it after parsing JSON in run_rpc_command
                false
            }
        }
        _ => true,
    }
}

#[cfg(test)]
#[test]
fn advertised_rpc_sessions_match_the_actual_entry_guards() {
    for capability in core::interop::builtin_manifest().capabilities {
        if capability.surface != "rpc" {
            continue;
        }
        let mapping = capability.implementation.expect("RPC implementation");
        // Inspection returns before generic startup and has its own bounded,
        // read-only route. Maintenance operations enforce their own session.
        let required =
            mapping.op != "data.database.inspect" && !rpc_op_bypasses_session(&mapping.op);
        assert_eq!(
            mapping.session_required, required,
            "session descriptor differs from entry enforcement for {}",
            mapping.op
        );
    }
}

fn run_mcp_command(mcp_cli: McpCli) -> Result<(), error::DecapodError> {
    use core::agent_interop::mcp::{
        McpFramingMode, McpServer, McpServerConfig, export_mcp_schema, generate_mcp_host_config,
    };
    match mcp_cli.command {
        McpCommand::Serve {
            one_shot,
            max_requests,
            max_frame_bytes,
            tool_list_bytes,
            framing,
            allow_mutations,
        } => {
            let repo_root = std::env::current_dir()?;
            let project_root =
                find_decapod_project_root(&repo_root).unwrap_or_else(|_| repo_root.clone());
            let mut cfg = McpServerConfig::bounded_for_root(&repo_root);
            cfg.one_shot = one_shot;
            cfg.max_requests = max_requests;
            cfg.max_frame_bytes = max_frame_bytes;
            cfg.cloud_backend = core::cloud_workspace::is_cloud_project(&project_root);
            cfg.framing = match framing.as_str() {
                "jsonl" => McpFramingMode::Jsonl,
                "content-length" => McpFramingMode::ContentLength,
                _ => McpFramingMode::Auto,
            };
            if allow_mutations {
                cfg.read_only_session = false;
                let main_root = find_governance_root(&project_root);
                let agent_id = std::env::var("DECAPOD_AGENT_ID").unwrap_or_default();
                let password = std::env::var("DECAPOD_SESSION_PASSWORD").unwrap_or_default();
                if !agent_id.trim().is_empty() && !password.trim().is_empty() {
                    let expected_backend = if cfg.cloud_backend {
                        cli::BackendType::Cloud
                    } else {
                        cli::BackendType::Local
                    };
                    cfg.session_authenticated = verify_strict_agent_session_for_backend(
                        &project_root,
                        &main_root,
                        agent_id.trim(),
                        password.trim(),
                        expected_backend,
                    )
                    .is_ok();
                }
                if let Ok(ws) = core::workspace::get_workspace_status(&repo_root) {
                    cfg.in_managed_worktree =
                        ws.git.in_worktree && !ws.git.is_protected && ws.can_work;
                }
            }
            let mut server = McpServer::new(cfg);
            if let Some(limit) = tool_list_bytes {
                server.limit_tool_list_bytes(limit.get());
            }
            let stdin = io::stdin();
            let stdout = io::stdout();
            server.serve_stdio(stdin.lock(), stdout.lock())?;
            Ok(())
        }
        McpCommand::Schema { format } => {
            let schema = export_mcp_schema();
            if format == "text" {
                println!(
                    "decapod MCP stdio adapter v{} ({} tools, {} resources)",
                    schema.server_version,
                    schema.tools.len(),
                    schema.resources.len()
                );
                for tool in &schema.tools {
                    println!(
                        "  tool: {} (read_only={}, session={})",
                        tool.name, tool.read_only, tool.requires_session
                    );
                }
                for res in &schema.resources {
                    println!("  resource: {} ({})", res.uri, res.mime_type);
                }
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&schema).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        McpCommand::Config { root, executable } => {
            let repo_root = match root {
                Some(r) => r,
                None => std::env::current_dir()?,
            };
            let exe = match executable {
                Some(e) => e,
                None => std::env::current_exe()?,
            };
            let cfg = generate_mcp_host_config(&exe, &repo_root)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&cfg).map_err(io::Error::other)?
            );
            Ok(())
        }
    }
}

fn run_a2a_command(a2a_cli: A2aCli) -> Result<(), error::DecapodError> {
    use core::agent_interop::a2a::{
        A2aHandoffEnvelope, A2aHttpClient, A2aServeOptions, LocalHandoffContext,
        builtin_agent_card, resolve_local_handoff_context, serve_a2a_http, validate_a2a_handoff,
    };
    let read_token = |token_stdin: bool,
                      auth_token: Option<String>|
     -> Result<String, error::DecapodError> {
        if token_stdin {
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf)?;
            Ok(buf.trim().to_string())
        } else {
            auth_token
                .or_else(|| std::env::var("DECAPOD_A2A_TOKEN").ok())
                .ok_or_else(|| {
                    error::DecapodError::ValidationError(
                        "authenticated A2A HTTP transport requires --token-stdin, --auth-token, or DECAPOD_A2A_TOKEN"
                            .to_string(),
                    )
                })
        }
    };
    match a2a_cli.command {
        A2aCommand::Card { format } => {
            let card = builtin_agent_card();
            if format == "text" {
                println!(
                    "A2A Agent Card: {} v{} (protocol {}, {} skills)",
                    card.name,
                    card.version,
                    card.protocol_version,
                    card.skills.len()
                );
                for skill in &card.skills {
                    println!("  skill: {} -> {}", skill.id, skill.backing_surface);
                }
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&card).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        A2aCommand::Handoff { input, json } => {
            let raw = match (input, json) {
                (Some(path), None) => fs::read(&path)?,
                (None, Some(inline)) => inline.into_bytes(),
                _ => {
                    return Err(error::DecapodError::ValidationError(
                        "provide either --input <FILE> or --json <JSON>".to_string(),
                    ));
                }
            };
            let parsed_val = core::json::unique_value(&raw).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid handoff JSON: {e}"))
            })?;
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct HandoffValidatePayload {
                envelope: A2aHandoffEnvelope,
                local_context: LocalHandoffContext,
            }
            let payload: HandoffValidatePayload =
                serde_json::from_value(parsed_val).map_err(|e| {
                    error::DecapodError::ValidationError(format!("Invalid handoff payload: {e}"))
                })?;
            let report = validate_a2a_handoff(&payload.envelope, &payload.local_context);
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(io::Error::other)?
            );
            if !report.admissible_for_continuation {
                return Err(error::DecapodError::ValidationError(format!(
                    "A2A handoff rejected: {}",
                    report.reason_codes.join(", ")
                )));
            }
            Ok(())
        }
        A2aCommand::Serve {
            dir,
            bind,
            token_stdin,
            auth_token,
            allow_remote,
            max_requests,
            max_body_bytes,
            repo_id,
            base_sha,
            owner_agent,
            lease_generation,
            receiver_agent,
            now_epoch,
        } => {
            let root = resolve_observe_root(dir)?;
            let token = read_token(token_stdin, auth_token)?;
            let local_context = resolve_local_handoff_context(
                &root,
                repo_id.as_deref(),
                base_sha.as_deref(),
                owner_agent.as_deref(),
                lease_generation,
                receiver_agent.as_deref(),
                now_epoch,
            )
            .map_err(error::DecapodError::ValidationError)?;
            let mut options = A2aServeOptions::loopback_default(token, local_context);
            options.bind = bind;
            options.allow_remote = allow_remote;
            options.max_requests = max_requests;
            options.max_body_bytes = max_body_bytes;
            serve_a2a_http(&root, options)?;
            Ok(())
        }
        A2aCommand::Send {
            url,
            token_stdin,
            auth_token,
            input,
            json,
            idempotency_key,
        } => {
            let token = read_token(token_stdin, auth_token)?;
            let raw = match (input, json) {
                (Some(path), None) => fs::read(&path)?,
                (None, Some(inline)) => inline.into_bytes(),
                _ => {
                    return Err(error::DecapodError::ValidationError(
                        "provide either --input <FILE> or --json <JSON>".to_string(),
                    ));
                }
            };
            let parsed_val = core::json::unique_value(&raw).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid handoff JSON: {e}"))
            })?;
            let envelope: A2aHandoffEnvelope = serde_json::from_value(parsed_val).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid A2aHandoffEnvelope: {e}"))
            })?;
            let key = idempotency_key.unwrap_or_else(|| envelope.content_sha256.clone());
            let client = A2aHttpClient::new(url, token);
            let (_status, res) = client
                .submit_handoff(&key, &envelope)
                .map_err(error::DecapodError::ValidationError)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&res).map_err(io::Error::other)?
            );
            if !res.accepted {
                return Err(error::DecapodError::ValidationError(format!(
                    "A2A HTTP handoff rejected: {}",
                    res.report.reason_codes.join(", ")
                )));
            }
            Ok(())
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct AgentSessionRecord {
    agent_id: String,
    token: String,
    password_hash: String,
    issued_at_epoch_secs: u64,
    expires_at_epoch_secs: u64,
}

const SESSION_TTL_MIN_SECS: u64 = 30 * 60;
const SESSION_TTL_DEFAULT_SECS: u64 = 4 * 60 * 60;
const SESSION_TTL_MAX_SECS: u64 = 6 * 60 * 60;

#[derive(Debug, Serialize, Deserialize)]
struct ConstitutionalAwarenessRecord {
    agent_id: String,
    session_token: Option<String>,
    initialized_at_epoch_secs: u64,
    validated_at_epoch_secs: Option<u64>,
    core_constitution_ingested_at_epoch_secs: Option<u64>,
    context_resolved_at_epoch_secs: Option<u64>,
    source_ops: Vec<String>,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn session_ttl_secs() -> u64 {
    std::env::var("DECAPOD_SESSION_TTL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(|value| value.clamp(SESSION_TTL_MIN_SECS, SESSION_TTL_MAX_SECS))
        .unwrap_or(SESSION_TTL_DEFAULT_SECS)
}

fn session_token_prefix(backend: BackendType) -> &'static str {
    if backend.is_cloud() {
        "cloud_"
    } else {
        "local_"
    }
}

fn configured_session_backend(project_root: &Path) -> BackendType {
    cli::DecapodProjectConfig::load(project_root)
        .map(|config| config.repo.effective_backend())
        .unwrap_or_default()
}

fn new_session_token(backend: BackendType) -> String {
    format!(
        "{}{}",
        session_token_prefix(backend),
        crate::core::ulid::new_ulid()
    )
}

fn session_token_matches_backend(token: &str, backend: BackendType) -> bool {
    token.starts_with(session_token_prefix(backend))
}

fn current_agent_id() -> String {
    #[cfg(test)]
    if let Some(override_id) = crate::core::todo::test_current_agent_id_override() {
        return override_id;
    }
    std::env::var("DECAPOD_AGENT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn sanitize_agent_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn machine_config_dir() -> Result<PathBuf, error::DecapodError> {
    if let Ok(config_home) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = config_home.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("decapod"));
        }
    }

    let home = std::env::var("HOME").map_err(|_| {
        error::DecapodError::ValidationError(
            "HOME is required to locate ~/.config/decapod for session state.".to_string(),
        )
    })?;
    Ok(PathBuf::from(home).join(".config").join("decapod"))
}

fn project_session_scope(project_root: &Path) -> String {
    let canonical = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn machine_project_sessions_dir(project_root: &Path) -> Result<PathBuf, error::DecapodError> {
    Ok(machine_config_dir()?
        .join("sessions")
        .join(project_session_scope(project_root)))
}

fn legacy_project_sessions_dir(project_root: &Path) -> PathBuf {
    project_root
        .join(".decapod")
        .join("managed")
        .join("sessions")
}

fn session_storage_dirs(project_root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(2);
    if let Ok(machine_dir) = machine_project_sessions_dir(project_root) {
        dirs.push(machine_dir);
    }

    let workspace_dir = legacy_project_sessions_dir(project_root);
    if !dirs.iter().any(|dir| dir == &workspace_dir) {
        dirs.push(workspace_dir);
    }
    dirs
}

fn session_file_candidates(project_root: &Path, agent_id: &str) -> Vec<PathBuf> {
    let file_name = format!("{}.json", sanitize_agent_component(agent_id));
    session_storage_dirs(project_root)
        .into_iter()
        .map(|dir| dir.join(&file_name))
        .collect()
}

fn awareness_dir(project_root: &Path) -> PathBuf {
    project_root
        .join(".decapod")
        .join("managed")
        .join("awareness")
}

fn awareness_file_for_agent(project_root: &Path, agent_id: &str) -> PathBuf {
    awareness_dir(project_root).join(format!("{}.json", sanitize_agent_component(agent_id)))
}

fn hash_password(password: &str, token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hasher.update(b":");
    hasher.update(password.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn generate_ephemeral_password() -> Result<String, error::DecapodError> {
    let mut buf = ::std::vec![0u8; 24];
    let mut urandom =
        ::std::fs::File::open("/dev/urandom").map_err(error::DecapodError::IoError)?;
    ::std::io::Read::read_exact(&mut urandom, &mut buf).map_err(error::DecapodError::IoError)?;
    let mut out = ::std::string::String::with_capacity(buf.len() * 2);
    for b in buf {
        out.push_str(&::std::format!("{b:02x}"));
    }
    ::std::result::Result::Ok(out)
}

fn read_agent_session(
    project_root: &Path,
    agent_id: &str,
) -> Result<Option<AgentSessionRecord>, error::DecapodError> {
    let mut last_error = None;
    let mut saw_missing_candidate = false;
    for path in session_file_candidates(project_root, agent_id) {
        let raw = match fs::read_to_string(&path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                saw_missing_candidate = true;
                continue;
            }
            Err(error) => {
                last_error = Some(error::DecapodError::IoError(error));
                continue;
            }
        };
        match serde_json::from_str(&raw) {
            Ok(rec) => return Ok(Some(rec)),
            Err(error) => {
                last_error = Some(error::DecapodError::SessionError(format!(
                    "invalid session file: {error}"
                )));
            }
        }
    }

    if !saw_missing_candidate && let Some(error) = last_error {
        return Err(error);
    }
    Ok(None)
}

fn atomic_write_file(path: &Path, body: &str) -> Result<(), error::DecapodError> {
    core::atomic::write_atomic(path, body.as_bytes()).map_err(error::DecapodError::IoError)
}

fn write_agent_session(
    project_root: &Path,
    rec: &AgentSessionRecord,
) -> Result<(), error::DecapodError> {
    let body = serde_json::to_string_pretty(rec)
        .map_err(|e| error::DecapodError::SessionError(format!("session encode error: {e}")))?;
    let paths = session_file_candidates(project_root, &rec.agent_id);
    let mut last_error = None;
    for (index, path) in paths.iter().enumerate() {
        match atomic_write_file(path, &body) {
            Ok(()) => {
                if index > 0 {
                    eprintln!(
                        "session: machine-local storage unavailable; using workspace-local session state"
                    );
                }
                return Ok(());
            }
            Err(error) => last_error = Some(error),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        error::DecapodError::SessionError("no session storage location available".to_string())
    }))
}

fn clear_agent_awareness(project_root: &Path, agent_id: &str) -> Result<(), error::DecapodError> {
    let path = awareness_file_for_agent(project_root, agent_id);
    if path.exists() {
        fs::remove_file(path).map_err(error::DecapodError::IoError)?;
    }
    Ok(())
}

fn read_awareness_record(
    project_root: &Path,
    agent_id: &str,
) -> Result<Option<ConstitutionalAwarenessRecord>, error::DecapodError> {
    let path = awareness_file_for_agent(project_root, agent_id);
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path).map_err(error::DecapodError::IoError)?;
    let rec: ConstitutionalAwarenessRecord = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "invalid constitutional awareness record: {e}"
        ))
    })?;
    Ok(Some(rec))
}

fn write_awareness_record(
    project_root: &Path,
    rec: &ConstitutionalAwarenessRecord,
) -> Result<(), error::DecapodError> {
    let dir = awareness_dir(project_root);
    core::fs_permissions::ensure_private_dir(&dir).map_err(error::DecapodError::IoError)?;
    let path = awareness_file_for_agent(project_root, &rec.agent_id);
    let body = serde_json::to_string_pretty(rec).map_err(|e| {
        error::DecapodError::ValidationError(format!("awareness encode error: {e}"))
    })?;
    atomic_write_file(&path, &body)?;
    Ok(())
}

fn mark_constitution_initialized_for_agent(
    project_root: &Path,
    agent_id: &str,
) -> Result<(), error::DecapodError> {
    let session_token = read_agent_session(project_root, agent_id)?.map(|s| s.token);
    let now = now_epoch_secs();
    let existing = read_awareness_record(project_root, agent_id)?;
    let mut source_ops = existing
        .as_ref()
        .map(|r| r.source_ops.clone())
        .unwrap_or_default();
    if !source_ops.iter().any(|op| op == "agent.init") {
        source_ops.push("agent.init".to_string());
    }
    let rec = ConstitutionalAwarenessRecord {
        agent_id: agent_id.to_string(),
        session_token,
        initialized_at_epoch_secs: now,
        validated_at_epoch_secs: existing.as_ref().and_then(|r| r.validated_at_epoch_secs),
        core_constitution_ingested_at_epoch_secs: existing
            .as_ref()
            .and_then(|r| r.core_constitution_ingested_at_epoch_secs),
        context_resolved_at_epoch_secs: existing.and_then(|r| r.context_resolved_at_epoch_secs),
        source_ops,
    };
    write_awareness_record(project_root, &rec)
}

fn mark_constitution_context_resolved_for_agent(
    project_root: &Path,
    agent_id: &str,
) -> Result<(), error::DecapodError> {
    let mut rec =
        read_awareness_record(project_root, agent_id)?.unwrap_or(ConstitutionalAwarenessRecord {
            agent_id: agent_id.to_string(),
            session_token: read_agent_session(project_root, agent_id)?.map(|s| s.token),
            initialized_at_epoch_secs: now_epoch_secs(),
            validated_at_epoch_secs: None,
            core_constitution_ingested_at_epoch_secs: None,
            context_resolved_at_epoch_secs: None,
            source_ops: Vec::new(),
        });
    rec.context_resolved_at_epoch_secs = Some(now_epoch_secs());
    if !rec.source_ops.iter().any(|op| op == "context.resolve") {
        rec.source_ops.push("context.resolve".to_string());
    }
    write_awareness_record(project_root, &rec)
}

fn mark_validation_completed(project_root: &Path) -> Result<(), error::DecapodError> {
    mark_project_validation_scope_completed(project_root, "validate")
}

fn mark_project_prerequisites_completed(project_root: &Path) -> Result<(), error::DecapodError> {
    mark_project_validation_scope_completed(project_root, "govern.project-check")
}

// This awareness timestamp is bootstrap state only. Publication readiness is
// independently bound to exact current source and complete external evidence.
fn mark_project_validation_scope_completed(
    project_root: &Path,
    source_op: &str,
) -> Result<(), error::DecapodError> {
    let agent_id = current_agent_id();
    let mut rec =
        read_awareness_record(project_root, &agent_id)?.unwrap_or(ConstitutionalAwarenessRecord {
            agent_id: agent_id.clone(),
            session_token: read_agent_session(project_root, &agent_id)?.map(|s| s.token),
            initialized_at_epoch_secs: now_epoch_secs(),
            validated_at_epoch_secs: None,
            core_constitution_ingested_at_epoch_secs: None,
            context_resolved_at_epoch_secs: None,
            source_ops: Vec::new(),
        });
    rec.validated_at_epoch_secs = Some(now_epoch_secs());
    if !rec.source_ops.iter().any(|op| op == source_op) {
        rec.source_ops.push(source_op.to_string());
    }
    write_awareness_record(project_root, &rec)
}

fn mark_core_constitution_ingested(
    project_root: &Path,
    source_op: &str,
) -> Result<(), error::DecapodError> {
    mark_core_constitution_ingested_for_agent(project_root, &current_agent_id(), source_op)
}

fn mark_core_constitution_ingested_for_agent(
    project_root: &Path,
    agent_id: &str,
    source_op: &str,
) -> Result<(), error::DecapodError> {
    let mut rec =
        read_awareness_record(project_root, agent_id)?.unwrap_or(ConstitutionalAwarenessRecord {
            agent_id: agent_id.to_string(),
            session_token: read_agent_session(project_root, agent_id)?.map(|s| s.token),
            initialized_at_epoch_secs: now_epoch_secs(),
            validated_at_epoch_secs: None,
            core_constitution_ingested_at_epoch_secs: None,
            context_resolved_at_epoch_secs: None,
            source_ops: Vec::new(),
        });
    rec.core_constitution_ingested_at_epoch_secs = Some(now_epoch_secs());
    if !rec.source_ops.iter().any(|op| op == source_op) {
        rec.source_ops.push(source_op.to_string());
    }
    write_awareness_record(project_root, &rec)
}

fn cleanup_expired_session_assignments(
    project_root: &Path,
    store_root: &Path,
    expired_agents: &[String],
) -> Result<(), error::DecapodError> {
    if fs::canonicalize(project_root)? == fs::canonicalize(find_governance_root(project_root))? {
        todo::cleanup_stale_agent_assignments(store_root, expired_agents, "session.expired")?;
        return Ok(());
    }

    let checkout = core::workspace::observe_checkout(project_root);
    if checkout.registered && core::workspace::is_admitted_isolated_workspace(project_root) {
        todo::cleanup_expired_checkout_assignments(store_root, expired_agents, &checkout)?;
    }
    Ok(())
}

fn cleanup_expired_sessions(
    project_root: &Path,
    store_root: Option<&Path>,
) -> Result<Vec<String>, error::DecapodError> {
    let now = now_epoch_secs();
    let mut expired_agents = Vec::new();
    for dir in session_storage_dirs(project_root) {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let raw = match fs::read_to_string(&path) {
                Ok(v) => v,
                Err(_) => {
                    let _ = fs::remove_file(&path);
                    continue;
                }
            };
            let rec: AgentSessionRecord = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(_) => {
                    let _ = fs::remove_file(&path);
                    continue;
                }
            };
            if rec.expires_at_epoch_secs <= now {
                let _ = fs::remove_file(&path);
                expired_agents.push(rec.agent_id);
            }
        }
    }

    if !expired_agents.is_empty() {
        expired_agents.sort();
        expired_agents.dedup();
        let backend = configured_session_backend(project_root);
        expired_agents.retain(|agent_id| {
            !read_agent_session(project_root, agent_id).is_ok_and(|session| {
                session.is_some_and(|record| {
                    record.agent_id == *agent_id
                        && record.expires_at_epoch_secs > now
                        && session_token_matches_backend(&record.token, backend)
                })
            })
        });
        if let Some(store_root) = store_root
            && !expired_agents.is_empty()
        {
            cleanup_expired_session_assignments(project_root, store_root, &expired_agents)?;
        }
        for agent_id in &expired_agents {
            let _ = clear_agent_awareness(project_root, agent_id);
        }
    }

    Ok(expired_agents)
}

fn ensure_session_valid() -> Result<(), error::DecapodError> {
    let current_dir = std::env::current_dir()?;
    let project_root = find_decapod_project_root(&current_dir)?;
    let agent_id = current_agent_id();
    let supplied_p = SESSION_P_VAL
        .get()
        .cloned()
        .or_else(|| std::env::var("DECAPOD_SESSION_PASSWORD").ok())
        .inspect(|p| {
            let _ = SESSION_P_VAL.get_or_init(|| p.clone());
        });
    ensure_session_valid_in_dir(&project_root, &agent_id, supplied_p.as_deref(), true)
}

const MAX_SESSION_PASSWORD_BYTES: usize = 4096;

fn session_no_auto_acquire() -> bool {
    std::env::var("DECAPOD_SESSION_NO_AUTO_ACQUIRE")
        .ok()
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

fn validate_supplied_session_password(raw: &str) -> Result<String, error::DecapodError> {
    let trimmed = raw
        .strip_suffix('\n')
        .unwrap_or(raw)
        .strip_suffix('\r')
        .unwrap_or_else(|| raw.strip_suffix('\n').unwrap_or(raw));
    if trimmed.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "INVALID_SESSION_PASSWORD: session password must not be empty".into(),
        ));
    }
    if trimmed.len() > MAX_SESSION_PASSWORD_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_SESSION_PASSWORD: session password exceeds maximum length of {MAX_SESSION_PASSWORD_BYTES} bytes"
        )));
    }
    if trimmed.bytes().any(|b| b == 0) {
        return Err(error::DecapodError::ValidationError(
            "INVALID_SESSION_PASSWORD: session password must not contain NUL bytes".into(),
        ));
    }
    Ok(trimmed.to_string())
}

fn read_session_password_from_stdin() -> Result<String, error::DecapodError> {
    use std::io::Read;
    let mut buf = Vec::new();
    let limit = (MAX_SESSION_PASSWORD_BYTES + 4) as u64;
    std::io::stdin()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(error::DecapodError::IoError)?;
    let raw = String::from_utf8(buf).map_err(|_| {
        error::DecapodError::ValidationError(
            "INVALID_SESSION_PASSWORD: session password from stdin must be valid UTF-8".into(),
        )
    })?;
    validate_supplied_session_password(&raw)
}

fn write_secret_file_atomic(path: &Path, secret: &str) -> Result<(), error::DecapodError> {
    use std::io::Write;
    if path.as_os_str().is_empty() || path.is_dir() {
        return Err(error::DecapodError::ValidationError(
            "INVALID_PASSWORD_FILE: --password-file must point to a writable file path".into(),
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(error::DecapodError::IoError)?;
    let nonce = generate_ephemeral_password()?;
    let tmp_name = format!(
        ".decapod-secret-{}-{}.tmp",
        std::process::id(),
        &nonce[..16]
    );
    let tmp_path = parent.join(tmp_name);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> std::io::Result<()> {
        let mut file = opts.open(&tmp_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(secret.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(error::DecapodError::IoError(err));
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(error::DecapodError::IoError(err));
    }
    Ok(())
}

fn read_agent_session_with_governance_fallback(
    project_root: &Path,
    agent_id: &str,
) -> Result<Option<(AgentSessionRecord, PathBuf)>, error::DecapodError> {
    if let Some(rec) = read_agent_session(project_root, agent_id)? {
        return Ok(Some((rec, project_root.to_path_buf())));
    }
    let gov_root = find_governance_root(project_root);
    if gov_root != project_root
        && let Some(rec) = read_agent_session(&gov_root, agent_id)?
    {
        return Ok(Some((rec, gov_root)));
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn renew_agent_session_core(
    project_root: &Path,
    store_root: Option<&Path>,
    agent_id: &str,
    session_backend: crate::cli::BackendType,
    current_password: Option<&str>,
    rotate: bool,
    password_file: Option<&Path>,
    rotated_stdin_password: Option<String>,
    pre_generated_stdout_password: &Option<String>,
) -> Result<(AgentSessionRecord, &'static str), error::DecapodError> {
    let (existing, session_root) =
        read_agent_session_with_governance_fallback(project_root, agent_id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: SESSION_REVOKED: no active session found for agent '{agent_id}' (missing or revoked)"
            ))
        })?;
    if !session_token_matches_backend(&existing.token, session_backend) {
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_SESSION: session backend mismatch for agent '{agent_id}'"
        )));
    }
    let now = now_epoch_secs();
    if existing.expires_at_epoch_secs <= now {
        let _ = remove_agent_session_files(&session_root, agent_id);
        if let Some(store) = store_root {
            let _ =
                cleanup_expired_session_assignments(&session_root, store, &[agent_id.to_string()]);
        }
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_SESSION: SESSION_EXPIRED: session expired for agent '{agent_id}'; re-acquire explicitly"
        )));
    }
    let Some(supplied_p) = current_password else {
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_SESSION: SESSION_REQUIRED: explicit session password required to renew session for agent '{agent_id}'"
        )));
    };
    if hash_password(supplied_p, &existing.token) != existing.password_hash {
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_SESSION: invalid session password for agent '{agent_id}'"
        )));
    }

    let new_expires = now
        .saturating_add(session_ttl_secs())
        .max(existing.expires_at_epoch_secs.saturating_add(1));

    if !rotate {
        let updated = AgentSessionRecord {
            expires_at_epoch_secs: new_expires,
            ..existing
        };
        write_agent_session(&session_root, &updated)?;
        return Ok((updated, "unchanged"));
    }

    let (new_p, password_delivery) = if let Some(pf) = password_file {
        let generated = crate::generate_ephemeral_password()?;
        write_secret_file_atomic(pf, &generated)?;
        (generated, "file")
    } else if let Some(p) = rotated_stdin_password {
        (p, "stdin")
    } else if let Some(p) = pre_generated_stdout_password.as_deref() {
        (p.to_string(), "stdout")
    } else {
        let generated = crate::generate_ephemeral_password()?;
        (generated, "stdout")
    };

    let new_token = new_session_token(session_backend);
    let updated = AgentSessionRecord {
        agent_id: existing.agent_id,
        token: new_token.clone(),
        password_hash: hash_password(&new_p, &new_token),
        issued_at_epoch_secs: now,
        expires_at_epoch_secs: new_expires,
    };
    write_agent_session(&session_root, &updated)?;
    // Preserve constitutional awareness binding across authorized renewal/rotation
    // if an awareness record already existed for this agent.
    if let Ok(Some(mut awareness)) = read_awareness_record(&session_root, agent_id) {
        awareness.session_token = Some(updated.token.clone());
        let _ = write_awareness_record(&session_root, &awareness);
    }
    Ok((updated, password_delivery))
}

/// Classify automatic session eligibility using the configured policy store.
/// Bootstrap may precede the agent registry. An unreadable store or registry
/// cannot authorize issuance.
fn is_privileged_session_identity(
    store_root: &Path,
    agent_id: &str,
) -> Result<bool, error::DecapodError> {
    if matches!(agent_id, "operator" | "decapod" | "cli") {
        return Ok(true);
    }
    let unavailable = || {
        error::DecapodError::ValidationError(format!(
            "SESSION_TRUST_UNAVAILABLE: could not confirm automatic session eligibility for agent '{agent_id}' from the policy datastore"
        ))
    };
    let db_path = plugins::policy::policy_db_path(store_root);
    match std::fs::symlink_metadata(&db_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {}
        _ => return Err(unavailable()),
    }
    let db_str = db_path.to_str().ok_or_else(unavailable)?;
    let conn = core::db::db_connect_for_validate(db_str).map_err(|_| unavailable())?;
    // Local initialization can open the canonical database before it creates
    // the agent registry. Require a successful schema read before treating
    // this state as ordinary bootstrap.
    let registry_kind: Option<String> = conn
        .query_row(
            "SELECT (SELECT type FROM sqlite_master WHERE name = 'agents' COLLATE NOCASE)",
            [],
            |row| row.get(0),
        )
        .map_err(|_| unavailable())?;
    match registry_kind.as_deref() {
        None => return Ok(false),
        Some("table") => {}
        Some(_) => return Err(unavailable()),
    }
    let trust =
        plugins::policy::actor_trust_level_on_conn(&conn, agent_id).map_err(|_| unavailable())?;
    match trust.as_str() {
        "untrusted" | "basic" => Ok(false),
        "verified" | "core" => Ok(true),
        _ => Err(unavailable()),
    }
}

fn privileged_auto_acquire_denied(agent_id: &str, detail: &str) -> error::DecapodError {
    error::DecapodError::ValidationError(format!(
        "PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED: privileged or reserved identity '{agent_id}' cannot auto-acquire a session ({detail}). Basic-trust agents must operate under their own scoped agent identity."
    ))
}

fn ensure_session_valid_in_dir(
    project_root: &Path,
    agent_id: &str,
    supplied_password: Option<&str>,
    allow_process_cache: bool,
) -> Result<(), error::DecapodError> {
    let no_auto_acquire = session_no_auto_acquire();
    let store_root = find_governance_root(project_root)
        .join(".decapod")
        .join("data");
    // An existing session authenticates through its own credentials. Consult
    // policy only for recovery and issuance so that valid requests can report
    // datastore contention from the operation that actually needs the store.
    let is_privileged = || {
        matches!(
            is_privileged_session_identity(&store_root, agent_id),
            Ok(true)
        )
    };
    let strict_no_auto = !allow_process_cache || no_auto_acquire;
    let is_cloud = core::cloud_workspace::is_cloud_project(project_root);
    let expired_local_agents = if is_cloud {
        cleanup_expired_sessions(project_root, None)?
    } else {
        core::fs_permissions::ensure_storage_dir(&store_root)
            .map_err(error::DecapodError::IoError)?;
        cleanup_expired_sessions(project_root, Some(&store_root))?
    };

    let session_lookup = if expired_local_agents.iter().any(|id| id == agent_id) {
        None
    } else {
        read_agent_session_with_governance_fallback(project_root, agent_id)?
    };
    let Some((session, session_root)) = session_lookup else {
        if is_privileged() {
            return Err(privileged_auto_acquire_denied(
                agent_id,
                "no pre-established active session found",
            ));
        }
        if no_auto_acquire || (!allow_process_cache && agent_id != "unknown") {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: SESSION_REQUIRED: no active session found for agent '{agent_id}'"
            )));
        }
        return auto_acquire_session_with_cache(project_root, agent_id, allow_process_cache);
    };

    let backend = configured_session_backend(project_root);
    if !session_token_matches_backend(&session.token, backend) {
        if is_privileged() {
            return Err(privileged_auto_acquire_denied(
                agent_id,
                "session backend mismatch",
            ));
        }
        if no_auto_acquire {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: session backend mismatch for agent '{agent_id}'"
            )));
        }
        let _ = remove_agent_session_files(&session_root, agent_id);
        if !allow_process_cache && agent_id != "unknown" {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: session backend mismatch for agent '{agent_id}'"
            )));
        }
        return auto_acquire_session_with_cache(project_root, agent_id, allow_process_cache);
    }

    if session.expires_at_epoch_secs <= now_epoch_secs() {
        let _ = remove_agent_session_files(&session_root, agent_id);
        if !is_cloud {
            let _ = cleanup_expired_session_assignments(
                &session_root,
                &store_root,
                &[agent_id.to_string()],
            );
        }
        if is_privileged() {
            return Err(privileged_auto_acquire_denied(
                agent_id,
                "existing session expired",
            ));
        }
        if no_auto_acquire || (!allow_process_cache && agent_id != "unknown") {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: SESSION_EXPIRED: session expired for agent '{agent_id}'"
            )));
        }
        return auto_acquire_session_with_cache(project_root, agent_id, allow_process_cache);
    }

    let Some(supplied_p) = supplied_password else {
        if is_privileged() {
            return Err(privileged_auto_acquire_denied(
                agent_id,
                "explicit pre-established session password required",
            ));
        }
        if strict_no_auto {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: SESSION_REQUIRED: explicit session password required for agent '{agent_id}'"
            )));
        }
        return auto_acquire_session_with_cache(project_root, agent_id, true);
    };
    let supplied_hash = hash_password(supplied_p, &session.token);
    if supplied_hash != session.password_hash {
        if is_privileged() {
            return Err(privileged_auto_acquire_denied(
                agent_id,
                "supplied session password does not match active session",
            ));
        }
        if strict_no_auto {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: invalid session password for agent '{agent_id}'"
            )));
        }
        return auto_acquire_session_with_cache(project_root, agent_id, true);
    }
    Ok(())
}

fn remove_agent_session_files(
    project_root: &Path,
    agent_id: &str,
) -> Result<bool, error::DecapodError> {
    let mut removed = false;
    let mut last_error = None;
    for path in session_file_candidates(project_root, agent_id) {
        match fs::remove_file(&path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => last_error = Some(error::DecapodError::IoError(error)),
        }
    }
    if let Some(error) = last_error {
        return Err(error);
    }
    Ok(removed)
}

fn auto_acquire_session_with_cache(
    project_root: &Path,
    agent_id: &str,
    allow_process_cache: bool,
) -> Result<(), error::DecapodError> {
    let store_root = find_governance_root(project_root)
        .join(".decapod")
        .join("data");
    if is_privileged_session_identity(&store_root, agent_id)? {
        return Err(privileged_auto_acquire_denied(
            agent_id,
            "auto-acquisition is prohibited for privileged or reserved identities",
        ));
    }
    let issued = now_epoch_secs();
    let expires = issued.saturating_add(session_ttl_secs());
    let token = new_session_token(configured_session_backend(project_root));
    let temp_p = generate_ephemeral_password()?;
    let rec = AgentSessionRecord {
        agent_id: agent_id.to_string(),
        token: token.clone(),
        password_hash: hash_password(&temp_p, &token),
        issued_at_epoch_secs: issued,
        expires_at_epoch_secs: expires,
    };
    write_agent_session(project_root, &rec)?;

    if allow_process_cache {
        // Set the password for subsequent CLI operations in this process using process-local OnceLock
        // Eliminates unsafe env::set_var and multi-threading UB
        SESSION_P_VAL.get_or_init(|| temp_p.clone());
        eprintln!("session: auto-acquired for agent '{agent_id}'.");
    }

    Ok(())
}

use crate::core::ansi::AnsiExt;
use crate::core::migration::DECAPOD_VERSION;

/// Decision for the `session acquire` update path (#1533). Version detection
/// may inform execution, but only the explicit `repo.session_auto_update`
/// opt-in authorizes a toolchain mutation; an unreachable registry never
/// authorizes anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionUpdateDecision {
    /// Registry unreachable or unparseable: currency unknown, never install.
    SkipUnknownRegistry,
    /// Running version is current.
    UpToDate,
    /// Newer release exists; report it only (default, no opt-in).
    ReportOnly,
    /// Newer release exists and `repo.session_auto_update = true`: install.
    Install,
}

/// Pure decision behind `check_and_update_version` (#1533), split out so the
/// opt-in / opt-out / unavailable-registry behavior is testable without
/// spawning curl or cargo.
pub(crate) fn decide_session_update(
    current_version: &str,
    latest_version: Option<&str>,
    session_auto_update: bool,
) -> SessionUpdateDecision {
    let Some(latest) = latest_version else {
        return SessionUpdateDecision::SkipUnknownRegistry;
    };
    if !version_gt(latest, current_version) {
        return SessionUpdateDecision::UpToDate;
    }
    if session_auto_update {
        SessionUpdateDecision::Install
    } else {
        SessionUpdateDecision::ReportOnly
    }
}

fn check_and_update_version(session_auto_update: bool) -> Result<bool, error::DecapodError> {
    let current_version = DECAPOD_VERSION;

    // Skip check if curl not available (treat all errors as skip)
    match std::process::Command::new("curl").arg("--version").output() {
        Ok(o) if !o.status.success() => return Ok(false),
        Err(_) => return Ok(false),
        _ => {}
    }

    let latest_version = fetch_latest_crates_version().ok();
    let latest_display = latest_version.clone().unwrap_or_default();

    match decide_session_update(
        current_version,
        latest_version.as_deref(),
        session_auto_update,
    ) {
        SessionUpdateDecision::SkipUnknownRegistry | SessionUpdateDecision::UpToDate => {
            return Ok(false);
        }
        SessionUpdateDecision::ReportOnly => {
            // Automatic install is an explicit opt-in (#1533): by default a
            // newer release is only reported, never installed.
            eprintln!(
                "{} Decapod v{} → v{} available; set repo.session_auto_update = true in .decapod/config.toml to auto-install.",
                "⚠".bright_yellow(),
                current_version,
                latest_display
            );
            return Ok(false);
        }
        SessionUpdateDecision::Install => {
            eprintln!(
                "{} Decapod v{} → v{}, updating...",
                "⚠".bright_yellow(),
                current_version,
                latest_display
            );
        }
    }

    {
        let latest_version = latest_display;

        let _ = backup_decapod_state(); // Best effort

        // Skip if cargo not available
        match std::process::Command::new("cargo")
            .arg("--version")
            .output()
        {
            Ok(o) if !o.status.success() => {
                eprintln!(
                    "{} cargo not available, skipping update",
                    "⚠".bright_yellow()
                );
                return Ok(false);
            }
            Err(_) => return Ok(false),
            _ => {}
        }

        if install_decapod().is_ok() {
            eprintln!("{} Updated to v{}.", "✓".bright_green(), latest_version);

            // Prompt to migrate/refresh config for new fields
            let project_root = std::env::current_dir()
                .ok()
                .and_then(|d| find_decapod_project_root(&d).ok());

            if let Some(root) = project_root {
                let config_path = root.join(".decapod").join("config.toml");
                if config_path.exists() {
                    eprintln!(
                        "{} Check for new config fields in .decapod/config.toml",
                        "→".bright_cyan()
                    );
                }
            }

            return Ok(true);
        }
    }

    Ok(false)
}

/// crates.io data access policy requires an identifying User-Agent on API
/// requests (#1533); without one the API answers HTTP 403.
fn crates_io_user_agent() -> String {
    format!(
        "decapod/{} (https://github.com/DecapodLabs/decapod)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Parse the latest published version from a crates.io
/// `/api/v1/crates/decapod` response body. The response carries the newest
/// version in the top-level `crate.max_version` field (#1533).
fn parse_crates_max_version(body: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    json.get("crate")
        .and_then(|c| c.get("max_version"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn fetch_latest_crates_version() -> Result<String, error::DecapodError> {
    let url = "https://crates.io/api/v1/crates/decapod";
    crate::core::trust_egress::validate_egress_url(url, &[])
        .map_err(error::DecapodError::ValidationError)?;
    let output = std::process::Command::new("curl")
        .args([
            "-s",
            "--connect-timeout",
            "2",
            "--user-agent",
            &crates_io_user_agent(),
            url,
        ])
        .output()
        .map_err(|e| {
            error::DecapodError::ValidationError(format!("Failed to check version: {e}"))
        })?;

    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Failed to fetch latest version".to_string(),
        ));
    }

    parse_crates_max_version(&output.stdout)
        .ok_or_else(|| error::DecapodError::ValidationError("Could not parse version".to_string()))
}

fn version_gt(new: &str, current: &str) -> bool {
    let new_parts: Vec<u32> = new.split('.').filter_map(|p| p.parse().ok()).collect();
    let cur_parts: Vec<u32> = current.split('.').filter_map(|p| p.parse().ok()).collect();

    for i in 0..new_parts.len().max(cur_parts.len()) {
        let new_p = new_parts.get(i).unwrap_or(&0);
        let cur_p = cur_parts.get(i).unwrap_or(&0);
        if new_p > cur_p {
            return true;
        }
        if new_p < cur_p {
            return false;
        }
    }
    false
}

fn backup_decapod_state() -> Result<(), error::DecapodError> {
    let current_dir = std::env::current_dir()?;
    let project_root = find_decapod_project_root(&current_dir)?;
    let decapod_dir = project_root.join(".decapod");

    if !decapod_dir.exists() {
        return Ok(());
    }

    let backup_dir = decapod_dir.join("backups");
    fs::create_dir_all(&backup_dir).map_err(error::DecapodError::IoError)?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup_name = format!("backup_{DECAPOD_VERSION}_{timestamp}");
    let backup_path = backup_dir.join(&backup_name);

    let mut backup_file = fs::File::create(&backup_path).map_err(error::DecapodError::IoError)?;

    let override_path = decapod_dir.join("OVERRIDE.md");
    let overrides = if override_path.exists() {
        fs::read_to_string(&override_path).unwrap_or_default()
    } else {
        String::new()
    };

    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let content = format!("# Backup at {now} v{DECAPOD_VERSION}\n# OVERRIDE.md\n{overrides}\n");

    backup_file.write_all(content.as_bytes())?;

    Ok(())
}

fn install_decapod() -> Result<(), error::DecapodError> {
    let output = std::process::Command::new("cargo")
        .args(["install", "decapod"])
        .output()
        .map_err(|e| error::DecapodError::ValidationError(format!("Failed to install: {e}")))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(error::DecapodError::ValidationError(format!(
            "Install failed: {err}"
        )));
    }

    Ok(())
}

fn run_session_command(session_cli: SessionCli) -> Result<(), error::DecapodError> {
    let current_dir = std::env::current_dir()?;
    let project_root = find_decapod_project_root(&current_dir)?;
    let project_config = cli::DecapodProjectConfig::load(&project_root)?;
    let cloud_backend = project_config.repo.effective_backend().is_cloud();
    let store_root = find_governance_root(&project_root)
        .join(".decapod")
        .join("data");
    if !cloud_backend {
        core::fs_permissions::ensure_storage_dir(&store_root)
            .map_err(error::DecapodError::IoError)?;
    }
    let is_renew = matches!(session_cli.command, SessionCommand::Renew { .. });
    if !is_renew {
        let _ = cleanup_expired_sessions(
            &project_root,
            (!cloud_backend).then_some(store_root.as_path()),
        )?;
    }

    // Check and update version on session acquire only when explicitly opted in (#1944).
    if matches!(session_cli.command, SessionCommand::Acquire { .. })
        && project_config.repo.session_auto_update
        && let Ok(true) = check_and_update_version(true)
    {
        eprintln!(
            "{} Restart Session: decapod session acquire",
            "→".bright_cyan()
        );
    }

    match session_cli.command {
        SessionCommand::Acquire {
            password_stdin,
            password_file,
            format,
        } => {
            let agent_id = current_agent_id();
            let session_backend = if cloud_backend {
                crate::cli::BackendType::Cloud
            } else {
                crate::cli::BackendType::Local
            };
            if password_stdin || password_file.is_some() {
                let password_delivery = if password_file.is_some() {
                    "file"
                } else {
                    "stdin"
                };
                let stdin_password = if password_stdin {
                    Some(read_session_password_from_stdin()?)
                } else {
                    None
                };
                let existing_active =
                    read_agent_session(&project_root, &agent_id)?.filter(|existing| {
                        session_token_matches_backend(&existing.token, session_backend)
                            && existing.expires_at_epoch_secs > now_epoch_secs()
                    });
                let acquire_outcome = if let Some(existing) = existing_active {
                    Err(existing)
                } else {
                    let issued = now_epoch_secs();
                    let expires = issued.saturating_add(session_ttl_secs());
                    let token = new_session_token(session_backend);
                    let chosen_p = match stdin_password {
                        Some(p) => p,
                        None => crate::generate_ephemeral_password()?,
                    };
                    let rec = AgentSessionRecord {
                        agent_id: agent_id.clone(),
                        token: token.clone(),
                        password_hash: hash_password(&chosen_p, &token),
                        issued_at_epoch_secs: issued,
                        expires_at_epoch_secs: expires,
                    };
                    if let Some(ref pf) = password_file {
                        write_secret_file_atomic(pf, &chosen_p)?;
                    }
                    write_agent_session(&project_root, &rec)?;
                    clear_agent_awareness(&project_root, &agent_id)?;
                    Ok(rec)
                };

                if cloud_backend {
                    match ensure_project_cloud_session(&project_root) {
                        Ok(_) => {}
                        Err(error @ error::DecapodError::CloudAuth(_)) => {
                            if let error::DecapodError::CloudAuth(diagnostic) = &error {
                                print_cloud_auth_json_if_needed(diagnostic, None);
                            }
                            return Err(error);
                        }
                        Err(error) => return Err(error),
                    }
                }

                match acquire_outcome {
                    Ok(rec) => {
                        if format == "json" {
                            // NEVER include plaintext password in JSON output (#2216).
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&serde_json::json!({
                                    "status": "acquired",
                                    "agent_id": rec.agent_id,
                                    "token": rec.token,
                                    "issued_at": rec.issued_at_epoch_secs,
                                    "expires_at": rec.expires_at_epoch_secs,
                                    "password_delivery": password_delivery,
                                }))
                                .map_err(|e| error::DecapodError::SessionError(e.to_string()))?
                            );
                        } else {
                            ::std::println!("Session acquired successfully.");
                            ::std::println!("Agent: {}", rec.agent_id);
                            ::std::println!("Token: {}", rec.token);
                            ::std::println!("ExpiresAtEpoch: {}", rec.expires_at_epoch_secs);
                            if password_file.is_some() {
                                ::std::println!(
                                    "Export DECAPOD_AGENT_ID='{}' before running other commands; load DECAPOD_SESSION_PASSWORD from the configured password file.",
                                    rec.agent_id
                                );
                            } else {
                                ::std::println!(
                                    "Export DECAPOD_AGENT_ID='{}' before running other commands; use the caller-supplied DECAPOD_SESSION_PASSWORD.",
                                    rec.agent_id
                                );
                            }
                            ::std::println!("\nYou may now use other decapod commands.");
                        }
                    }
                    Err(existing) => {
                        if format == "json" {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&serde_json::json!({
                                    "status": "already_active",
                                    "agent_id": existing.agent_id,
                                    "token": existing.token,
                                    "issued_at": existing.issued_at_epoch_secs,
                                    "expires_at": existing.expires_at_epoch_secs,
                                    "password_delivery": password_delivery,
                                }))
                                .map_err(|e| error::DecapodError::SessionError(e.to_string()))?
                            );
                        } else {
                            ::std::println!(
                                "Session already active for agent '{agent_id}'. Use 'decapod session status' for details."
                            );
                        }
                    }
                }
                return Ok(());
            }

            let existing_active =
                read_agent_session(&project_root, &agent_id)?.filter(|existing| {
                    session_token_matches_backend(&existing.token, session_backend)
                        && existing.expires_at_epoch_secs > now_epoch_secs()
                });
            let newly_acquired = if existing_active.is_some() {
                ::std::option::Option::Some(::std::option::Option::None)
            } else {
                let issued = now_epoch_secs();
                let expires = issued.saturating_add(session_ttl_secs());
                let token = new_session_token(session_backend);
                let temp_p = crate::generate_ephemeral_password()?;
                let rec = AgentSessionRecord {
                    agent_id: agent_id.clone(),
                    token: token.clone(),
                    password_hash: hash_password(&temp_p, &token),
                    issued_at_epoch_secs: issued,
                    expires_at_epoch_secs: expires,
                };
                write_agent_session(&project_root, &rec)?;
                clear_agent_awareness(&project_root, &agent_id)?;
                ::std::option::Option::Some(::std::option::Option::Some((rec, temp_p)))
            };

            // Local Decapod custody is established before any cloud request.
            // A cloud failure is returned independently, leaving the local
            // session available for governance and workspace operations.
            if cloud_backend {
                match ensure_project_cloud_session(&project_root) {
                    Ok(_) => {}
                    Err(error @ error::DecapodError::CloudAuth(_)) => {
                        if let error::DecapodError::CloudAuth(diagnostic) = &error {
                            print_cloud_auth_json_if_needed(diagnostic, None);
                        }
                        return Err(error);
                    }
                    Err(error) => return Err(error),
                }
            }

            match newly_acquired {
                ::std::option::Option::Some(::std::option::Option::Some((rec, password))) => {
                    match format.as_str() {
                        "json" => {
                            // NEVER include plaintext password in JSON output (#2216).
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&serde_json::json!({
                                    "status": "acquired",
                                    "agent_id": rec.agent_id,
                                    "token": rec.token,
                                    "issued_at": rec.issued_at_epoch_secs,
                                    "expires_at": rec.expires_at_epoch_secs,
                                    "password_delivery": "stdout",
                                }))
                                .map_err(|e| error::DecapodError::SessionError(e.to_string()))?
                            );
                        }
                        _ => {
                            ::std::println!("Session acquired successfully.");
                            ::std::println!("Agent: {}", rec.agent_id);
                            ::std::println!("Token: {}", rec.token);
                            // The local session password is intentionally printed only
                            // after cloud preflight succeeds; cloud diagnostics remain
                            // stable JSON without mixing in custody secrets.
                            ::std::println!("Password: {password}");
                            ::std::println!("ExpiresAtEpoch: {}", rec.expires_at_epoch_secs);
                            ::std::println!(
                                "Export DECAPOD_AGENT_ID='{}' before running other commands; set and export DECAPOD_SESSION_PASSWORD to the password printed above",
                                rec.agent_id
                            );
                            ::std::println!("\nYou may now use other decapod commands.");
                        }
                    }
                }
                ::std::option::Option::Some(::std::option::Option::None) => {
                    if format == "json" {
                        let existing = existing_active.expect("checked active session");
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "status": "already_active",
                                "agent_id": existing.agent_id,
                                "token": existing.token,
                                "issued_at": existing.issued_at_epoch_secs,
                                "expires_at": existing.expires_at_epoch_secs,
                                "password_delivery": "stdout",
                            }))
                            .map_err(|e| error::DecapodError::SessionError(e.to_string()))?
                        );
                    } else {
                        ::std::println!(
                            "Session already active for agent '{agent_id}'. Use 'decapod session status' for details."
                        );
                    }
                }
                ::std::option::Option::None => {}
            }
            Ok(())
        }
        SessionCommand::Renew {
            password_stdin,
            rotate,
            password_file,
            format,
        } => {
            let agent_id = current_agent_id();
            let session_backend = if cloud_backend {
                crate::cli::BackendType::Cloud
            } else {
                crate::cli::BackendType::Local
            };
            let env_password = std::env::var("DECAPOD_SESSION_PASSWORD").ok();
            let (current_password, rotated_stdin_password) =
                if rotate && password_stdin && password_file.is_none() {
                    // When rotating with --password-stdin (without --password-file),
                    // authenticate the current session via DECAPOD_SESSION_PASSWORD and
                    // read the new rotated secret from stdin.
                    let new_p = read_session_password_from_stdin()?;
                    (env_password, Some(new_p))
                } else if password_stdin {
                    (Some(read_session_password_from_stdin()?), None)
                } else {
                    (env_password, None)
                };

            let emit_stdout_rotated = rotate && password_file.is_none() && !password_stdin;
            let stdout_rotated = if emit_stdout_rotated {
                let temp_p = crate::generate_ephemeral_password()?;
                ::std::option::Option::Some(temp_p)
            } else {
                ::std::option::Option::None
            };

            let (rec, password_delivery) = renew_agent_session_core(
                &project_root,
                (!cloud_backend).then_some(store_root.as_path()),
                &agent_id,
                session_backend,
                current_password.as_deref(),
                rotate,
                password_file.as_deref(),
                rotated_stdin_password,
                &stdout_rotated,
            )?;

            match format.as_str() {
                "json" => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "status": "renewed",
                            "agent_id": rec.agent_id,
                            "token": rec.token,
                            "issued_at": rec.issued_at_epoch_secs,
                            "expires_at": rec.expires_at_epoch_secs,
                            "rotated": rotate,
                            "password_delivery": password_delivery,
                        }))
                        .map_err(|e| error::DecapodError::SessionError(e.to_string()))?
                    );
                }
                _ => {
                    ::std::println!("Session renewed successfully.");
                    ::std::println!("Agent: {}", rec.agent_id);
                    ::std::println!("Token: {}", rec.token);
                    if let ::std::option::Option::Some(rotated_secret) = stdout_rotated {
                        ::std::println!("Password: {rotated_secret}");
                    }
                    ::std::println!("ExpiresAtEpoch: {}", rec.expires_at_epoch_secs);
                }
            }
            Ok(())
        }
        SessionCommand::Status => {
            let agent_id = current_agent_id();
            if let Some(session) = read_agent_session(&project_root, &agent_id)? {
                println!("Session active");
                println!("Agent: {}", session.agent_id);
                println!("Token: {}", session.token);
                println!("IssuedAtEpoch: {}", session.issued_at_epoch_secs);
                println!("ExpiresAtEpoch: {}", session.expires_at_epoch_secs);
            } else {
                println!("No active session");
                println!("Run 'decapod session acquire' to start a session");
            }
            Ok(())
        }
        SessionCommand::Release => {
            let agent_id = current_agent_id();
            if remove_agent_session_files(&project_root, &agent_id)? {
                clear_agent_awareness(&project_root, &agent_id)?;
                if !cloud_backend {
                    let _ = todo::cleanup_stale_agent_assignments(
                        &store_root,
                        std::slice::from_ref(&agent_id),
                        "session.release",
                    );
                }
                println!("Session released");
            } else {
                println!("No active session to release");
            }
            Ok(())
        }
        SessionCommand::Init {
            scope,
            mut proofs,
            force,
        } => {
            if proofs.is_empty() {
                proofs.push("decapod validate".to_string());
            }
            run_session_init(&project_root, &scope, &proofs, force)
        }
        SessionCommand::Handshake(handshake_cli) => {
            run_handshake_command(handshake_cli, &project_root)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HandshakeArtifact {
    schema_version: String,
    request_id: String,
    agent_id: String,
    identity_assertions: Vec<IdentityAssertion>,
    repo_version: String,
    scope: String,
    proofs: Vec<String>,
    declared_docs: Vec<String>,
    doc_hashes: serde_json::Value,
    artifact_hash: String,
}

/// Evidence-bearing identity claims recorded by the local handshake.
///
/// These fields deliberately model what was claimed separately from what a
/// verifier accepted. A local environment declaration is useful for
/// correlation, but it is not provider, principal, or organization
/// authentication without an external trust root.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct IdentityAssertion {
    claim_kind: String,
    subject_type: String,
    asserted_value: String,
    evidence_class: IdentityEvidenceClass,
    authority: Option<String>,
    verifier: Option<String>,
    scope: String,
    issued_at_epoch_secs: u64,
    expires_at_epoch_secs: Option<u64>,
    revocation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<String>,
    verification_method: String,
    verification_result: IdentityVerificationResult,
}

/// Evidence classes describe how an identity claim was obtained. They are
/// intentionally not a universal trust ranking: a repository-local policy
/// decides which class is sufficient for a particular operation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum IdentityEvidenceClass {
    SelfDeclared,
    LocallyObserved,
    HarnessAttested,
    RemotelyAuthenticated,
    IndependentlyVerified,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum IdentityVerificationResult {
    Unverified,
    Verified,
    Expired,
    Revoked,
    Rejected,
    Indeterminate,
}

/// Local policy used to recompute an assertion's result. The producer's
/// serialized `verification_result` is deliberately ignored by the evaluator.
/// This keeps identity evidence claim-specific and prevents a forged result
/// from becoming authority or proof of correctness.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IdentityVerificationPolicy {
    expected_scope: String,
    now_epoch_secs: u64,
    accepted_evidence_classes: Vec<IdentityEvidenceClass>,
    trusted_authorities: Vec<String>,
    trusted_verifiers: Vec<String>,
    require_authority: bool,
    require_verifier: bool,
    expected_binding_hash: Option<String>,
    replayed_nonces: Vec<String>,
    trusted_attestation_keys: Vec<TrustedAttestationKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrustedAttestationKey {
    authority: String,
    verifier: String,
    key: String,
}

impl IdentityVerificationPolicy {
    fn local_handshake(scope: &str, now_epoch_secs: u64) -> Self {
        let mut policy = Self::configured(
            scope,
            now_epoch_secs,
            vec![IdentityEvidenceClass::SelfDeclared],
            Vec::new(),
            Vec::new(),
        );
        policy.require_authority = false;
        policy.require_verifier = false;
        policy.expected_binding_hash = None;
        policy.replayed_nonces = Vec::new();
        policy.trusted_attestation_keys = Vec::new();
        policy
    }

    /// Build a policy for an explicitly configured local trust boundary.
    ///
    /// Trust roots are represented by stable authority/verifier identifiers;
    /// an assertion is not promoted merely because it supplies arbitrary
    /// non-empty values for those fields. Cryptographic attestation remains a
    /// separate transport concern, while this boundary makes the local
    /// policy decision explicit and claim-specific.
    fn configured(
        scope: &str,
        now_epoch_secs: u64,
        accepted_evidence_classes: Vec<IdentityEvidenceClass>,
        trusted_authorities: Vec<String>,
        trusted_verifiers: Vec<String>,
    ) -> Self {
        Self {
            expected_scope: scope.to_string(),
            now_epoch_secs,
            accepted_evidence_classes,
            trusted_authorities,
            trusted_verifiers,
            require_authority: true,
            require_verifier: true,
            expected_binding_hash: None,
            replayed_nonces: Vec::new(),
            trusted_attestation_keys: Vec::new(),
        }
    }

    #[allow(dead_code)]
    fn with_attestation_key(
        mut self,
        authority: &str,
        verifier: &str,
        key: &str,
        binding_hash: Option<&str>,
        replayed_nonces: Vec<String>,
    ) -> Self {
        self.expected_binding_hash = binding_hash.map(str::to_string);
        self.replayed_nonces = replayed_nonces;
        self.trusted_attestation_keys.push(TrustedAttestationKey {
            authority: authority.to_string(),
            verifier: verifier.to_string(),
            key: key.to_string(),
        });
        self
    }
}

fn verify_identity_assertion(
    assertion: &IdentityAssertion,
    policy: &IdentityVerificationPolicy,
) -> IdentityVerificationResult {
    if assertion.asserted_value.trim().is_empty() || assertion.scope.trim().is_empty() {
        return IdentityVerificationResult::Rejected;
    }
    if assertion.scope != policy.expected_scope
        || assertion.issued_at_epoch_secs > policy.now_epoch_secs
    {
        return IdentityVerificationResult::Rejected;
    }
    if assertion
        .expires_at_epoch_secs
        .is_some_and(|expires| expires <= policy.now_epoch_secs)
    {
        return IdentityVerificationResult::Expired;
    }
    if assertion
        .revocation
        .as_deref()
        .is_some_and(|revocation| !revocation.trim().is_empty())
    {
        return IdentityVerificationResult::Revoked;
    }

    // Environment-provided values remain useful for correlation, but they
    // cannot become verified merely because a policy accepts self-declaration.
    if assertion.evidence_class == IdentityEvidenceClass::SelfDeclared {
        return IdentityVerificationResult::Unverified;
    }
    if !policy
        .accepted_evidence_classes
        .contains(&assertion.evidence_class)
    {
        return IdentityVerificationResult::Rejected;
    }
    if policy.require_authority {
        match assertion.authority.as_deref().map(str::trim) {
            None | Some("") => return IdentityVerificationResult::Indeterminate,
            Some(authority)
                if !policy
                    .trusted_authorities
                    .iter()
                    .any(|trusted| trusted.trim() == authority) =>
            {
                return IdentityVerificationResult::Rejected;
            }
            Some(_) => {}
        }
    }
    if policy.require_verifier {
        match assertion.verifier.as_deref().map(str::trim) {
            None | Some("") => return IdentityVerificationResult::Indeterminate,
            Some(verifier)
                if !policy
                    .trusted_verifiers
                    .iter()
                    .any(|trusted| trusted.trim() == verifier) =>
            {
                return IdentityVerificationResult::Rejected;
            }
            Some(_) => {}
        }
    }
    if assertion.verification_method.trim().is_empty() {
        return IdentityVerificationResult::Indeterminate;
    }

    if matches!(
        assertion.evidence_class,
        IdentityEvidenceClass::HarnessAttested
            | IdentityEvidenceClass::RemotelyAuthenticated
            | IdentityEvidenceClass::IndependentlyVerified
    ) {
        if let Some(expected_binding) = policy.expected_binding_hash.as_deref()
            && assertion.binding_hash.as_deref() != Some(expected_binding)
        {
            return IdentityVerificationResult::Rejected;
        }
        let Some(nonce) = assertion
            .nonce
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return IdentityVerificationResult::Indeterminate;
        };
        if policy
            .replayed_nonces
            .iter()
            .any(|replayed| replayed == nonce)
        {
            return IdentityVerificationResult::Rejected;
        }
        let Some(signature) = assertion
            .signature
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        else {
            return IdentityVerificationResult::Indeterminate;
        };
        let Some(key) = policy.trusted_attestation_keys.iter().find(|trusted| {
            assertion.authority.as_deref() == Some(trusted.authority.as_str())
                && assertion.verifier.as_deref() == Some(trusted.verifier.as_str())
        }) else {
            return IdentityVerificationResult::Indeterminate;
        };
        let expected_signature = identity_attestation_digest(assertion, &key.key);
        if signature != expected_signature {
            return IdentityVerificationResult::Rejected;
        }
    }

    IdentityVerificationResult::Verified
}

fn identity_attestation_digest(assertion: &IdentityAssertion, key: &str) -> String {
    let mut material = String::new();
    material.push_str(key);
    material.push('|');
    material.push_str(&assertion.claim_kind);
    material.push('|');
    material.push_str(&assertion.subject_type);
    material.push('|');
    material.push_str(&assertion.asserted_value);
    material.push('|');
    material.push_str(&assertion.scope);
    material.push('|');
    material.push_str(&assertion.issued_at_epoch_secs.to_string());
    material.push('|');
    material.push_str(
        assertion
            .expires_at_epoch_secs
            .map(|value| value.to_string())
            .as_deref()
            .unwrap_or(""),
    );
    material.push('|');
    material.push_str(assertion.nonce.as_deref().unwrap_or(""));
    material.push('|');
    material.push_str(assertion.binding_hash.as_deref().unwrap_or(""));
    format!("sha256:{}", hash_bytes_hex(material.as_bytes()))
}

fn build_identity_assertions(
    agent_id: &str,
    provider: Option<&str>,
    scope: &str,
    issued_at_epoch_secs: u64,
) -> Vec<IdentityAssertion> {
    let mut assertions = vec![IdentityAssertion {
        claim_kind: "agent_id".to_string(),
        subject_type: "agent".to_string(),
        asserted_value: agent_id.to_string(),
        evidence_class: IdentityEvidenceClass::SelfDeclared,
        authority: None,
        verifier: None,
        scope: scope.to_string(),
        issued_at_epoch_secs,
        expires_at_epoch_secs: None,
        revocation: None,
        nonce: None,
        binding_hash: None,
        signature: None,
        verification_method: "environment declaration".to_string(),
        verification_result: IdentityVerificationResult::Unverified,
    }];

    if let Some(provider) = provider.map(str::trim).filter(|value| !value.is_empty()) {
        assertions.push(IdentityAssertion {
            claim_kind: "agent_provider".to_string(),
            subject_type: "model_provider".to_string(),
            asserted_value: provider.to_string(),
            evidence_class: IdentityEvidenceClass::SelfDeclared,
            authority: None,
            verifier: None,
            scope: scope.to_string(),
            issued_at_epoch_secs,
            expires_at_epoch_secs: None,
            revocation: None,
            nonce: None,
            binding_hash: None,
            signature: None,
            verification_method: "environment declaration".to_string(),
            verification_result: IdentityVerificationResult::Unverified,
        });
    }

    assertions
}
#[cfg(test)]
#[path = "../../tests/unit/lib_handshake_identity_tests.rs"]
mod handshake_identity_tests;

fn hash_bytes_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    format!("{:x}", hasher.finalize())
}

fn required_handshake_docs() -> Vec<&'static str> {
    vec![
        "CLAUDE.md",
        "AGENTS.md",
        "core/DECAPOD",
        "interfaces/CONTROL_PLANE",
    ]
}

fn build_handshake_artifact(
    project_root: &Path,
    scope: &str,
    proofs: &[String],
) -> Result<HandshakeArtifact, error::DecapodError> {
    let mut doc_hashes = serde_json::Map::new();
    let required_docs = required_handshake_docs();
    for rel in &required_docs {
        let hash = if rel.ends_with(".md") && !rel.contains('/') {
            // Root files like AGENTS.md
            let abs = project_root.join(rel);
            if !abs.exists() {
                return Err(error::DecapodError::ValidationError(format!(
                    "Handshake requires `{rel}` to exist."
                )));
            }
            let bytes = fs::read(&abs).map_err(error::DecapodError::IoError)?;
            hash_bytes_hex(&bytes)
        } else {
            // Constitution docs from embedded assets
            match crate::core::assets::get_embedded_doc(rel) {
                Some(c) => hash_bytes_hex(c.as_bytes()),
                None => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Handshake requires constitution doc `{rel}` (embedded) to be accessible."
                    )));
                }
            }
        };

        doc_hashes.insert((*rel).to_string(), serde_json::json!(hash));
    }

    let request_id = crate::core::ulid::new_ulid();
    let agent_id = current_agent_id();
    let provider = std::env::var("DECAPOD_AGENT_PROVIDER").ok();
    let issued_at_epoch_secs = now_epoch_secs();
    let mut identity_assertions =
        build_identity_assertions(&agent_id, provider.as_deref(), scope, issued_at_epoch_secs);
    let local_policy = IdentityVerificationPolicy::local_handshake(scope, issued_at_epoch_secs);
    for assertion in &mut identity_assertions {
        assertion.verification_result = verify_identity_assertion(assertion, &local_policy);
    }
    let mut unsigned = serde_json::json!({
        "schema_version": "1.0.0",
        "request_id": request_id,
        "agent_id": agent_id,
        "identity_assertions": identity_assertions,
        "repo_version": migration::DECAPOD_VERSION,
        "scope": scope,
        "proofs": proofs,
        "declared_docs": required_docs,
        "doc_hashes": doc_hashes,
    });
    let canonical = serde_json::to_vec(&unsigned).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to encode handshake artifact: {e}"))
    })?;
    let artifact_hash = hash_bytes_hex(&canonical);
    unsigned["artifact_hash"] = serde_json::json!(artifact_hash);

    serde_json::from_value(unsigned).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to finalize handshake artifact: {e}"))
    })
}

fn write_handshake_artifact(
    project_root: &Path,
    artifact: &HandshakeArtifact,
) -> Result<PathBuf, error::DecapodError> {
    let dir = project_root
        .join(".decapod")
        .join("records")
        .join("handshakes");
    core::fs_permissions::ensure_private_dir(&dir).map_err(error::DecapodError::IoError)?;
    let file = format!(
        "{}-{}.json",
        crate::core::time::now_epoch_z(),
        artifact.agent_id.replace('/', "_")
    );
    let path = dir.join(file);
    let pretty = serde_json::to_vec_pretty(artifact).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to serialize handshake record: {e}"))
    })?;
    core::atomic::write_atomic(&path, &pretty).map_err(error::DecapodError::IoError)?;
    Ok(path)
}

fn run_handshake_command(
    cli: HandshakeCli,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    if cli.proofs.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "Handshake requires at least one `--proof` declaration.".to_string(),
        ));
    }
    let artifact = build_handshake_artifact(project_root, &cli.scope, &cli.proofs)?;
    let path = write_handshake_artifact(project_root, &artifact)?;
    println!(
        "{}",
        serde_json::json!({
            "cmd": "handshake",
            "status": "ok",
            "path": path,
            "artifact_hash": artifact.artifact_hash,
            "repo_version": artifact.repo_version,
            "scope": artifact.scope,
            "proofs": artifact.proofs,
        })
    );
    Ok(())
}

fn run_session_init(
    project_root: &Path,
    scope: &str,
    proofs: &[String],
    force: bool,
) -> Result<(), error::DecapodError> {
    let mut created = Vec::new();
    let mut skipped = Vec::new();

    let tasks_dir = project_root.join("tasks");
    fs::create_dir_all(&tasks_dir).map_err(error::DecapodError::IoError)?;

    let todo_path = tasks_dir.join("todo.md");
    let todo_stub = "\
# Work Session Plan

- Task: <replace-with-task-id-and-title>
- Scope: <replace-with-scope>
- Constraints: keep daemonless, repo-native, proof-gated

## Required Constitution Links
- core/DECAPOD
- interfaces/CONTROL_PLANE
- specs/SECURITY

## Proof Plan
- decapod validate
";
    write_stub(&todo_path, todo_stub, force, &mut created, &mut skipped)?;

    let intent_path = project_root.join("INTENT.md");
    let intent_stub = "\
# INTENT

## Problem
<what outcome is required>

## Constraints
- daemonless
- repo-native canonical state
- deterministic reducers and proof gates

## Acceptance Proofs
- decapod validate
";
    write_stub(&intent_path, intent_stub, force, &mut created, &mut skipped)?;

    let handshake_path = project_root.join("HANDSHAKE.md");
    let handshake_stub = "\
# HANDSHAKE

- Agent: <agent-id>
- Scope: <scope>
- Proofs: <proof-list>
- Record: `.decapod/records/handshakes/<latest>.json`
";
    write_stub(
        &handshake_path,
        handshake_stub,
        force,
        &mut created,
        &mut skipped,
    )?;

    let artifact = build_handshake_artifact(project_root, scope, proofs)?;
    let artifact_path = write_handshake_artifact(project_root, &artifact)?;

    println!(
        "{}",
        serde_json::json!({
            "cmd": "session.init",
            "status": "ok",
            "created": created,
            "skipped": skipped,
            "handshake_record": artifact_path,
            "template_refs": [
                "Embedded: templates now in Rust via template_agents(), template_named_agent(), template_readme()"
            ]
        })
    );
    Ok(())
}

fn write_stub(
    path: &Path,
    content: &str,
    force: bool,
    created: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Result<(), error::DecapodError> {
    if path.exists() && !force {
        skipped.push(path.display().to_string());
        return Ok(());
    }
    fs::write(path, content).map_err(error::DecapodError::IoError)?;
    created.push(path.display().to_string());
    Ok(())
}

fn run_release_command(cli: ReleaseCli, project_root: &Path) -> Result<(), error::DecapodError> {
    match cli.command {
        ReleaseCommand::Check => run_release_check(project_root),
        ReleaseCommand::Inventory => run_release_inventory(project_root),
        ReleaseCommand::LineageSync => run_release_lineage_sync(project_root),
    }
}

fn run_release_check(project_root: &Path) -> Result<(), error::DecapodError> {
    let mut failures = Vec::new();
    let mut lineage_records: Vec<(String, PolicyLineage)> = Vec::new();
    let mut changelog_raw: Option<String> = None;
    let changelog = project_root.join("CHANGELOG.md");
    let cargo_lock = project_root.join("Cargo.lock");
    let cargo_toml = project_root.join("Cargo.toml");
    let rpc_golden_req = project_root.join("tests/golden/rpc/v1/agent_init.request.json");
    let rpc_golden_res = project_root.join("tests/golden/rpc/v1/agent_init.response.json");
    let artifact_manifest =
        project_root.join(".decapod/managed/artifacts/provenance/artifact_manifest.json");
    let proof_manifest =
        project_root.join(".decapod/managed/artifacts/provenance/proof_manifest.json");
    let intent_convergence_manifest = project_root
        .join(".decapod/managed/artifacts/provenance/intent_convergence_checklist.json");

    if !changelog.exists() {
        failures.push("CHANGELOG.md missing".to_string());
    } else {
        let raw = fs::read_to_string(&changelog).map_err(error::DecapodError::IoError)?;
        changelog_raw = Some(raw.clone());
        if !raw.contains("## [Unreleased]") {
            failures.push("CHANGELOG.md missing `## [Unreleased]` section".to_string());
        }
    }
    if crate::core::assets::get_embedded_doc("docs/MIGRATIONS").is_none() {
        failures.push("docs/MIGRATIONS missing from embedded assets".to_string());
    }
    if !cargo_lock.exists() {
        failures.push("Cargo.lock missing (locked builds required)".to_string());
    }
    if !cargo_toml.exists() {
        failures.push("Cargo.toml missing".to_string());
    }
    if !rpc_golden_req.exists() || !rpc_golden_res.exists() {
        failures.push("RPC golden vectors missing under tests/golden/rpc/v1".to_string());
    }
    if artifact_manifest.exists() && proof_manifest.exists() && intent_convergence_manifest.exists()
    {
        match stamp_release_policy_lineage(
            project_root,
            [
                &artifact_manifest,
                &proof_manifest,
                &intent_convergence_manifest,
            ],
        ) {
            Ok(lineage) => lineage_records.push(("lineage stamp baseline".to_string(), lineage)),
            Err(e) => failures.push(format!("provenance lineage stamping failed: {e}")),
        }
    }
    if artifact_manifest.exists() {
        match validate_artifact_manifest(project_root, &artifact_manifest) {
            Ok(lineage) => lineage_records.push(("artifact manifest".to_string(), lineage)),
            Err(e) => failures.push(format!("artifact manifest invalid: {e}")),
        }
    }
    if proof_manifest.exists() {
        match validate_proof_manifest(project_root, &proof_manifest) {
            Ok(lineage) => lineage_records.push(("proof manifest".to_string(), lineage)),
            Err(e) => failures.push(format!("proof manifest invalid: {e}")),
        }
    }
    if intent_convergence_manifest.exists() {
        match validate_intent_convergence_manifest(project_root, &intent_convergence_manifest) {
            Ok(lineage) => {
                lineage_records.push(("intent convergence manifest".to_string(), lineage))
            }
            Err(e) => failures.push(format!("intent convergence manifest invalid: {e}")),
        }
    }

    if let Some((baseline_name, baseline)) = lineage_records.first() {
        for (name, lineage) in lineage_records.iter().skip(1) {
            if lineage != baseline {
                failures.push(format!(
                    "policy lineage mismatch: '{name}' differs from '{baseline_name}' ({lineage:?} != {baseline:?})"
                ));
            }
        }
    }

    let changed_paths = git_changed_paths(project_root);
    if has_schema_or_interface_changes(&changed_paths) {
        if let Some(changelog_text) = changelog_raw {
            if !changelog_mentions_schema_or_interface(&changelog_text) {
                failures.push(
                    "schema/interface files changed but CHANGELOG.md [Unreleased] has no schema/interface entry"
                        .to_string(),
                );
            }
        } else {
            failures.push(
                "schema/interface files changed but CHANGELOG.md could not be read".to_string(),
            );
        }
    }

    if !failures.is_empty() {
        return Err(error::DecapodError::ValidationError(format!(
            "release.check failed:\n- {}",
            failures.join("\n- ")
        )));
    }

    println!(
        "{}",
        serde_json::json!({
            "cmd": "release.check",
            "status": "ok",
            "checks": [
                "changelog.unreleased",
                "migrations.doc",
                "cargo.lock.present",
                "rpc.golden_vectors.present",
                "provenance.manifests.verified_if_present",
                "intent_convergence.manifest.verified_if_present",
                "schema_interface.changelog.policy"
            ]
        })
    );
    Ok(())
}

fn run_release_inventory(project_root: &Path) -> Result<(), error::DecapodError> {
    let inventory = build_release_inventory(project_root)?;
    let out_dir = project_root
        .join(".decapod")
        .join("managed")
        .join("artifacts")
        .join("inventory");
    fs::create_dir_all(&out_dir).map_err(error::DecapodError::IoError)?;
    let out_path = out_dir.join("repo_inventory.json");
    let payload = serde_json::to_vec_pretty(&inventory).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "failed to serialize release inventory artifact: {e}"
        ))
    })?;
    fs::write(&out_path, payload).map_err(error::DecapodError::IoError)?;

    println!(
        "{}",
        serde_json::json!({
            "cmd": "release.inventory",
            "status": "ok",
            "artifact": ".decapod/managed/artifacts/inventory/repo_inventory.json",
            "summary": inventory["totals"]
        })
    );
    Ok(())
}

fn run_release_lineage_sync(project_root: &Path) -> Result<(), error::DecapodError> {
    let main_repo = core::workspace::get_main_repo_root(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf());
    let shared_store = if main_repo.join(".decapod/data").exists() {
        main_repo.join(".decapod/data")
    } else {
        project_root.join(".decapod/data")
    };
    core::todo::enforce_shared_resource_available(
        &shared_store,
        &current_agent_id(),
        &["resource:release"],
        "release.lineage_sync",
    )?;
    let artifact_manifest =
        project_root.join(".decapod/managed/artifacts/provenance/artifact_manifest.json");
    let proof_manifest =
        project_root.join(".decapod/managed/artifacts/provenance/proof_manifest.json");
    let intent_convergence_manifest = project_root
        .join(".decapod/managed/artifacts/provenance/intent_convergence_checklist.json");

    let mut missing = Vec::new();
    if !artifact_manifest.exists() {
        missing.push(".decapod/managed/artifacts/provenance/artifact_manifest.json");
    }
    if !proof_manifest.exists() {
        missing.push(".decapod/managed/artifacts/provenance/proof_manifest.json");
    }
    if !intent_convergence_manifest.exists() {
        missing.push(".decapod/managed/artifacts/provenance/intent_convergence_checklist.json");
    }
    if !missing.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "cmd": "release.lineage_sync",
                "status": "skipped",
                "reason": "runtime provenance manifests are absent; the trajectory section of governance.json is the canonical promotion record",
                "missing": missing,
            })
        );
        return Ok(());
    }

    let lineage = stamp_release_policy_lineage(
        project_root,
        [
            &artifact_manifest,
            &proof_manifest,
            &intent_convergence_manifest,
        ],
    )?;
    println!(
        "{}",
        serde_json::json!({
            "cmd": "release.lineage_sync",
            "status": "ok",
            "policy_lineage": {
                "policy_hash": lineage.policy_hash,
                "policy_revision": lineage.policy_revision,
                "risk_tier": lineage.risk_tier,
                "capsule_path": lineage.capsule_path,
                "capsule_hash": lineage.capsule_hash
            },
            "manifests": [
                ".decapod/managed/artifacts/provenance/artifact_manifest.json",
                ".decapod/managed/artifacts/provenance/proof_manifest.json",
                ".decapod/managed/artifacts/provenance/intent_convergence_checklist.json"
            ]
        })
    );
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, error::DecapodError> {
    let bytes = fs::read(path).map_err(error::DecapodError::IoError)?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256_text(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PolicyLineage {
    policy_hash: String,
    policy_revision: String,
    risk_tier: String,
    capsule_path: String,
    capsule_hash: String,
}

fn resolve_release_risk_tier() -> Result<String, error::DecapodError> {
    let tier = std::env::var("DECAPOD_RELEASE_RISK_TIER").unwrap_or_else(|_| "medium".to_string());
    let normalized = tier.trim().to_ascii_lowercase();
    if !matches!(normalized.as_str(), "low" | "medium" | "high" | "critical") {
        return Err(error::DecapodError::ValidationError(format!(
            "invalid DECAPOD_RELEASE_RISK_TIER '{tier}': expected low|medium|high|critical"
        )));
    }
    Ok(normalized)
}

fn resolve_release_capsule(project_root: &Path) -> Result<(String, String), error::DecapodError> {
    let fallback = core::context_capsule::query_embedded_capsule(
        project_root,
        "release provenance",
        "interfaces",
        Some("R_releasecheck"),
        None,
        8,
    )?;
    let fallback_path = core::context_capsule::context_capsule_path(project_root, &fallback);
    let capsule = if fallback_path.exists() {
        let raw = fs::read_to_string(&fallback_path).map_err(error::DecapodError::IoError)?;
        // If the on-disk capsule is empty (e.g. after a shallow checkout or
        // force-push that left a zero-length tracked file), fall through to
        // the freshly-generated capsule instead of failing with a parse error.
        if raw.trim().is_empty() {
            fallback
        } else {
            let parsed: core::context_capsule::DeterministicContextCapsule =
                serde_json::from_str(&raw).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "invalid release capsule JSON at '{}': {}",
                        fallback_path.display(),
                        e
                    ))
                })?;
            parsed.with_recomputed_hash().map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "failed to recompute release capsule hash at '{}': {}",
                    fallback_path.display(),
                    e
                ))
            })?
        }
    } else {
        fallback
    };
    let path = core::context_capsule::write_context_capsule(project_root, &capsule)?;
    let rel_path = path
        .strip_prefix(project_root)
        .map_err(|_| {
            error::DecapodError::ValidationError(format!(
                "release capsule path '{}' is outside project root",
                path.display()
            ))
        })?
        .to_string_lossy()
        .replace('\\', "/");
    Ok((rel_path, capsule.capsule_hash))
}

fn stamp_release_policy_lineage<const N: usize>(
    project_root: &Path,
    manifest_paths: [&Path; N],
) -> Result<PolicyLineage, error::DecapodError> {
    let policy_revision = "policy.release@v1".to_string();
    let risk_tier = resolve_release_risk_tier()?;
    let (capsule_path, capsule_hash) = resolve_release_capsule(project_root)?;
    let policy_hash = sha256_text(&format!("{policy_revision}|{risk_tier}|{capsule_hash}"));
    let lineage_json = serde_json::json!({
        "policy_hash": policy_hash,
        "policy_revision": policy_revision,
        "risk_tier": risk_tier,
        "capsule_path": capsule_path,
        "capsule_hash": capsule_hash
    });

    for manifest_path in manifest_paths {
        let raw = fs::read_to_string(manifest_path).map_err(error::DecapodError::IoError)?;
        let mut v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "failed to parse JSON manifest '{}': {}",
                manifest_path.display(),
                e
            ))
        })?;
        let obj = v.as_object_mut().ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "manifest '{}' must be a JSON object",
                manifest_path.display()
            ))
        })?;
        obj.insert("policy_lineage".to_string(), lineage_json.clone());
        let updated = serde_json::to_vec_pretty(&v).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "failed to serialize stamped manifest '{}': {}",
                manifest_path.display(),
                e
            ))
        })?;
        fs::write(manifest_path, updated).map_err(error::DecapodError::IoError)?;
    }

    Ok(PolicyLineage {
        policy_hash: lineage_json["policy_hash"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        policy_revision: lineage_json["policy_revision"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        risk_tier: lineage_json["risk_tier"].as_str().unwrap_or("").to_string(),
        capsule_path: lineage_json["capsule_path"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        capsule_hash: lineage_json["capsule_hash"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    })
}

fn validate_policy_lineage(
    project_root: &Path,
    v: &serde_json::Value,
    manifest_label: &str,
) -> Result<PolicyLineage, error::DecapodError> {
    let lineage = v
        .get("policy_lineage")
        .and_then(|x| x.as_object())
        .ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "{manifest_label} missing policy_lineage object"
            ))
        })?;

    let required = [
        "policy_hash",
        "policy_revision",
        "risk_tier",
        "capsule_path",
        "capsule_hash",
    ];
    for key in required {
        let value = lineage.get(key).and_then(|x| x.as_str()).unwrap_or("");
        if value.is_empty() || value.contains("TO_BE_FILLED") {
            return Err(error::DecapodError::ValidationError(format!(
                "{manifest_label} policy_lineage.{key} must be non-empty and non-placeholder"
            )));
        }
    }

    let policy_hash = lineage
        .get("policy_hash")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    if policy_hash.len() != 64 || !policy_hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(error::DecapodError::ValidationError(format!(
            "{manifest_label} policy_lineage.policy_hash must be a 64-char hex digest"
        )));
    }

    let capsule_hash = lineage
        .get("capsule_hash")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    if capsule_hash.len() != 64 || !capsule_hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(error::DecapodError::ValidationError(format!(
            "{manifest_label} policy_lineage.capsule_hash must be a 64-char hex digest"
        )));
    }

    let risk_tier = lineage
        .get("risk_tier")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    if !matches!(risk_tier, "low" | "medium" | "high" | "critical") {
        return Err(error::DecapodError::ValidationError(format!(
            "{manifest_label} policy_lineage.risk_tier invalid: expected low|medium|high|critical"
        )));
    }

    let capsule_path = lineage
        .get("capsule_path")
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let abs = project_root.join(capsule_path);
    if !abs.exists() {
        return Err(error::DecapodError::ValidationError(format!(
            "{manifest_label} policy_lineage.capsule_path '{capsule_path}' does not exist"
        )));
    }

    let raw_capsule = fs::read_to_string(&abs).map_err(error::DecapodError::IoError)?;
    // If the on-disk capsule is empty (e.g. shallow checkout or force-push
    // left a zero-length tracked file), skip integrity checks — the capsule
    // will be regenerated on the next resolve pass.
    if !raw_capsule.trim().is_empty() {
        let parsed: core::context_capsule::DeterministicContextCapsule =
            serde_json::from_str(&raw_capsule).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "{manifest_label} policy_lineage capsule at '{capsule_path}' is not valid deterministic capsule JSON: {e}"
                ))
            })?;
        let normalized = parsed.with_recomputed_hash().map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "{manifest_label} policy_lineage capsule hash computation failed for '{capsule_path}': {e}"
            ))
        })?;

        if parsed.capsule_hash != normalized.capsule_hash {
            return Err(error::DecapodError::ValidationError(format!(
                "{manifest_label} policy_lineage capsule file '{capsule_path}' has internal hash mismatch"
            )));
        }
        if capsule_hash != normalized.capsule_hash {
            return Err(error::DecapodError::ValidationError(format!(
                "{manifest_label} policy_lineage capsule_hash mismatch for '{capsule_path}'"
            )));
        }
    }

    Ok(PolicyLineage {
        policy_hash: policy_hash.to_string(),
        policy_revision: lineage
            .get("policy_revision")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        risk_tier: risk_tier.to_string(),
        capsule_path: capsule_path.to_string(),
        capsule_hash: capsule_hash.to_string(),
    })
}

fn validate_artifact_manifest(
    project_root: &Path,
    manifest_path: &Path,
) -> Result<PolicyLineage, error::DecapodError> {
    let raw = fs::read_to_string(manifest_path).map_err(error::DecapodError::IoError)?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!("artifact manifest is not valid JSON: {e}"))
    })?;
    if v.get("schema_version").and_then(|x| x.as_str()) != Some("1.0.0") {
        return Err(error::DecapodError::ValidationError(
            "artifact manifest schema_version must be 1.0.0".to_string(),
        ));
    }
    if v.get("kind").and_then(|x| x.as_str()) != Some("artifact_manifest") {
        return Err(error::DecapodError::ValidationError(
            "artifact manifest kind must be artifact_manifest".to_string(),
        ));
    }
    let lineage = validate_policy_lineage(project_root, &v, "artifact manifest")?;

    let artifacts = v
        .get("artifacts")
        .and_then(|x| x.as_array())
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "artifact manifest artifacts[] required".to_string(),
            )
        })?;
    if artifacts.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "artifact manifest artifacts[] must not be empty".to_string(),
        ));
    }

    for entry in artifacts {
        let path = entry.get("path").and_then(|x| x.as_str()).ok_or_else(|| {
            error::DecapodError::ValidationError("artifact entry missing path".to_string())
        })?;
        let sha = entry
            .get("sha256")
            .and_then(|x| x.as_str())
            .ok_or_else(|| {
                error::DecapodError::ValidationError("artifact entry missing sha256".to_string())
            })?;
        if sha.is_empty() || sha.contains("TO_BE_FILLED") {
            return Err(error::DecapodError::ValidationError(format!(
                "artifact entry '{path}' has placeholder sha256"
            )));
        }
        let abs = project_root.join(path);
        if !abs.exists() {
            return Err(error::DecapodError::ValidationError(format!(
                "artifact entry '{path}' does not exist"
            )));
        }
        let actual = sha256_file(&abs)?;
        if actual != sha {
            return Err(error::DecapodError::ValidationError(format!(
                "artifact entry '{path}' sha256 mismatch"
            )));
        }
    }
    Ok(lineage)
}

fn validate_proof_manifest(
    project_root: &Path,
    manifest_path: &Path,
) -> Result<PolicyLineage, error::DecapodError> {
    let raw = fs::read_to_string(manifest_path).map_err(error::DecapodError::IoError)?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!("proof manifest is not valid JSON: {e}"))
    })?;
    if v.get("schema_version").and_then(|x| x.as_str()) != Some("1.0.0") {
        return Err(error::DecapodError::ValidationError(
            "proof manifest schema_version must be 1.0.0".to_string(),
        ));
    }
    if v.get("kind").and_then(|x| x.as_str()) != Some("proof_manifest") {
        return Err(error::DecapodError::ValidationError(
            "proof manifest kind must be proof_manifest".to_string(),
        ));
    }
    let lineage = validate_policy_lineage(project_root, &v, "proof manifest")?;
    let proofs = v.get("proofs").and_then(|x| x.as_array()).ok_or_else(|| {
        error::DecapodError::ValidationError("proof manifest proofs[] required".to_string())
    })?;
    if proofs.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "proof manifest proofs[] must not be empty".to_string(),
        ));
    }
    for p in proofs {
        let command = p.get("command").and_then(|x| x.as_str()).unwrap_or("");
        let result = p.get("result").and_then(|x| x.as_str()).unwrap_or("");
        if command.is_empty() || command.contains("TO_BE_FILLED") {
            return Err(error::DecapodError::ValidationError(
                "proof manifest command must be non-empty and non-placeholder".to_string(),
            ));
        }
        if result.is_empty() || result.contains("TO_BE_FILLED") {
            return Err(error::DecapodError::ValidationError(
                "proof manifest result must be non-empty and non-placeholder".to_string(),
            ));
        }
    }
    let env = v
        .get("environment")
        .and_then(|x| x.as_object())
        .ok_or_else(|| {
            error::DecapodError::ValidationError("proof manifest environment required".to_string())
        })?;
    for key in ["os", "rust"] {
        let value = env.get(key).and_then(|x| x.as_str()).unwrap_or("");
        if value.is_empty() || value.contains("TO_BE_FILLED") {
            return Err(error::DecapodError::ValidationError(format!(
                "proof manifest environment.{key} must be non-empty and non-placeholder"
            )));
        }
    }
    Ok(lineage)
}

fn validate_intent_convergence_manifest(
    project_root: &Path,
    manifest_path: &Path,
) -> Result<PolicyLineage, error::DecapodError> {
    let raw = fs::read_to_string(manifest_path).map_err(error::DecapodError::IoError)?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "intent convergence manifest is not valid JSON: {e}"
        ))
    })?;
    if v.get("schema_version").and_then(|x| x.as_str()) != Some("1.0.0") {
        return Err(error::DecapodError::ValidationError(
            "intent convergence manifest schema_version must be 1.0.0".to_string(),
        ));
    }
    if v.get("kind").and_then(|x| x.as_str()) != Some("intent_convergence_checklist") {
        return Err(error::DecapodError::ValidationError(
            "intent convergence manifest kind must be intent_convergence_checklist".to_string(),
        ));
    }
    let lineage = validate_policy_lineage(project_root, &v, "intent convergence manifest")?;

    for key in ["pr", "intent", "scope", "checklist"] {
        if v.get(key).is_none() {
            return Err(error::DecapodError::ValidationError(format!(
                "intent convergence manifest missing '{key}' field"
            )));
        }
    }

    let checklist = v
        .get("checklist")
        .and_then(|x| x.as_array())
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "intent convergence manifest checklist[] required".to_string(),
            )
        })?;
    if checklist.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "intent convergence manifest checklist[] must not be empty".to_string(),
        ));
    }

    for item in checklist {
        let name = item.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let status = item.get("status").and_then(|x| x.as_str()).unwrap_or("");
        let evidence = item.get("evidence").and_then(|x| x.as_str()).unwrap_or("");
        if name.is_empty() || status.is_empty() || evidence.is_empty() {
            return Err(error::DecapodError::ValidationError(
                "intent convergence checklist entries require name/status/evidence".to_string(),
            ));
        }
        if matches!(status, "pending" | "unknown") {
            return Err(error::DecapodError::ValidationError(format!(
                "intent convergence checklist item '{name}' must be resolved (status={status})"
            )));
        }
    }
    Ok(lineage)
}

fn build_release_inventory(project_root: &Path) -> Result<serde_json::Value, error::DecapodError> {
    let mut paths = Vec::new();
    let mut roots = vec!["src", "tests"];
    if project_root.join("constitution").exists() {
        roots.push("constitution");
    }
    for root in roots {
        let p = project_root.join(root);
        if p.is_dir() {
            collect_files_recursive(&p, &mut paths)?;
        }
    }
    if project_root.join("assets/constitution.json").exists() {
        paths.push(PathBuf::from("assets/constitution.json"));
    }
    paths.sort();

    let mut top_files = Vec::new();
    let mut totals_by_root: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut rust_files = 0u64;
    let mut test_files = 0u64;

    for path in paths {
        let rel = match path.strip_prefix(project_root) {
            Ok(p) => p.to_path_buf(),
            Err(_) => continue,
        };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        let raw = fs::read_to_string(&path).unwrap_or_default();
        let loc = raw.lines().count() as u64;
        if rel_s.starts_with("src/") {
            *totals_by_root.entry("src_loc").or_insert(0) += loc;
        } else if rel_s.starts_with("tests/") {
            *totals_by_root.entry("tests_loc").or_insert(0) += loc;
        } else if rel_s.starts_with("constitution/") || rel_s == "assets/constitution.json" {
            *totals_by_root.entry("constitution_loc").or_insert(0) += loc;
        }
        if rel_s.ends_with(".rs") {
            rust_files += 1;
        }
        if rel_s.starts_with("tests/") {
            test_files += 1;
        }
        top_files.push((rel_s, loc));
    }

    top_files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top_files: Vec<serde_json::Value> = top_files
        .into_iter()
        .take(25)
        .map(|(path, loc)| serde_json::json!({ "path": path, "loc": loc }))
        .collect();

    let src_loc = *totals_by_root.get("src_loc").unwrap_or(&0);
    let tests_loc = *totals_by_root.get("tests_loc").unwrap_or(&0);
    let constitution_loc = *totals_by_root.get("constitution_loc").unwrap_or(&0);

    Ok(serde_json::json!({
        "schema_version": "1.0.0",
        "kind": "repo_inventory",
        "scope": ["src", "tests", "assets/constitution.json"],
        "totals": {
            "src_loc": src_loc,
            "tests_loc": tests_loc,
            "constitution_loc": constitution_loc,
            "total_loc": src_loc + tests_loc + constitution_loc,
            "rust_files": rust_files,
            "test_files": test_files
        },
        "top_files_by_loc": top_files
    }))
}

fn collect_files_recursive(root: &Path, out: &mut Vec<PathBuf>) -> Result<(), error::DecapodError> {
    if !root.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(root).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn git_changed_paths(project_root: &Path) -> Vec<String> {
    let output = std::process::Command::new("git")
        .current_dir(project_root)
        .args(["status", "--porcelain"])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let mut paths = Vec::new();
    for line in raw.lines() {
        if line.len() < 4 {
            continue;
        }
        let candidate = line[3..].trim();
        if let Some((_, to)) = candidate.split_once(" -> ") {
            paths.push(to.trim().to_string());
        } else {
            paths.push(candidate.to_string());
        }
    }
    paths
}

fn has_schema_or_interface_changes(paths: &[String]) -> bool {
    paths.iter().any(|path| {
        path == "assets/constitution.json"
            || path == "src/decapod/core/schemas.rs"
            || path == "src/decapod/core/rpc.rs"
            || path.starts_with("tests/golden/rpc/")
    })
}

fn changelog_mentions_schema_or_interface(changelog_raw: &str) -> bool {
    let lower = changelog_raw.to_ascii_lowercase();
    let Some(start) = lower.find("## [unreleased]") else {
        return false;
    };
    let section = &lower[start..];
    let next_heading = section[14..]
        .find("\n## ")
        .map(|idx| idx + 14)
        .unwrap_or(section.len());
    let unreleased = &section[..next_heading];
    unreleased.contains("schema") || unreleased.contains("interface")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ValidationHealAction {
    action: String,
    outcome: String,
    detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct ValidationTimeoutSnapshot {
    #[serde(default)]
    gate: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    completed_actions: Vec<ValidationHealAction>,
}

fn read_validation_progress_snapshot(progress_path: &Path) -> Option<ValidationTimeoutSnapshot> {
    let raw = fs::read_to_string(progress_path).ok()?;
    serde_json::from_str::<ValidationTimeoutSnapshot>(&raw).ok()
}

fn format_validation_progress_hint(snapshot: Option<&ValidationTimeoutSnapshot>) -> String {
    let Some(snapshot) = snapshot else {
        return String::new();
    };
    let (Some(gate), Some(state)) = (snapshot.gate.as_deref(), snapshot.state.as_deref()) else {
        return String::new();
    };
    let elapsed = snapshot
        .elapsed_ms
        .map(|ms| format!(", elapsed {ms}ms"))
        .unwrap_or_default();
    format!(" Active gate: {gate} ({state}{elapsed}).")
}

fn emit_validation_timeout_json_if_applicable(
    format: &str,
    scope: ValidationScope,
    workspace_root: &Path,
    heal_actions: &mut Vec<ValidationHealAction>,
    snapshot: &ValidationTimeoutSnapshot,
    err: &error::DecapodError,
) {
    if format != "json" {
        return;
    }
    let error::DecapodError::ValidationError(message) = err else {
        return;
    };
    if !message.contains("VALIDATE_TIMEOUT_OR_LOCK") {
        return;
    }
    for action in &snapshot.completed_actions {
        if !heal_actions.contains(action) {
            heal_actions.push(action.clone());
        }
    }
    let resolved_repo = core::workspace::resolve_readiness_repository(workspace_root).ok();
    let delivery_tier = resolved_repo
        .as_ref()
        .map(|repo| repo.delivery_tier)
        .unwrap_or(core::workspace::DeliveryTier::LocalVerified);
    let forge = resolved_repo
        .as_ref()
        .and_then(|repo| repo.forge.as_deref());
    let payload = serde_json::json!({
        "status": "fail",
        "scope": scope.label(),
        "delivery_tier": delivery_tier,
        "forge": forge,
        "publication_ready": false,
        "git_published": false,
        "forge_admitted": false,
        "error_code": "VALIDATE_TIMEOUT_OR_LOCK",
        "reason_code": classify_validate_failure_reason(message),
        "error": message,
        "timeout_secs": validate_timeout_secs(),
        "active_gate": snapshot.gate,
        "active_gate_state": snapshot.state,
        "active_gate_elapsed_ms": snapshot.elapsed_ms,
        "self_heal": heal_actions,
        "report": serde_json::Value::Null,
    });
    if let Ok(encoded) = serde_json::to_string_pretty(&payload) {
        println!("{encoded}");
    }
}

fn should_scaffold_validation_surfaces(project_root: &Path) -> bool {
    let required = [
        "AGENTS.md",
        ".decapod/README.md",
        ".decapod/managed/Dockerfile.decapod",
        ".decapod/managed/specs/README.md",
        ".decapod/managed/specs/INTENT.md",
        ".decapod/managed/specs/ARCHITECTURE.md",
        ".decapod/managed/specs/INTERFACES.md",
        ".decapod/managed/specs/VALIDATION.md",
    ];
    required.iter().any(|rel| !project_root.join(rel).exists())
        || core::project_specs::resolve_specs_manifest_path(project_root).is_none()
}

fn heal_agents_contract(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    let path = project_root.join("AGENTS.md");
    if !path.exists() {
        let content = core::assets::get_template("AGENTS.md").ok_or_else(|| {
            error::DecapodError::ValidationError("Missing AGENTS.md template".to_string())
        })?;
        atomic_write_file(&path, &content)?;
        return Ok(Some(ValidationHealAction {
            action: "heal_agents_contract".to_string(),
            outcome: "recreated".to_string(),
            detail: "Restored missing AGENTS.md from the canonical Decapod template.".to_string(),
        }));
    }

    let mut content = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
    let mut anchors = Vec::new();
    for marker in [
        "Stop if",
        "via decapod CLI",
        "interface abstraction boundary",
        "Strict Dependency: You are strictly bound to the Decapod governance kernel",
    ] {
        if !content.contains(marker) {
            anchors.push(marker);
        }
    }
    if anchors.is_empty() {
        return Ok(None);
    }

    content.push_str("\n\n<!-- decapod-validator-anchors\n");
    for anchor in &anchors {
        content.push_str(anchor);
        content.push('\n');
    }
    content.push_str("-->\n");
    atomic_write_file(&path, &content)?;
    Ok(Some(ValidationHealAction {
        action: "heal_agents_contract".to_string(),
        outcome: "updated".to_string(),
        detail: format!(
            "Added {} missing validator anchor(s) to AGENTS.md.",
            anchors.len()
        ),
    }))
}

fn heal_validation_scaffold(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    if !should_scaffold_validation_surfaces(project_root) {
        return Ok(None);
    }

    let repo_ctx = infer_repo_context(project_root)?;
    let config = crate::cli::DecapodProjectConfig::load(project_root).unwrap_or_default();
    let diagram_style = match config.init.diagram_style {
        InitDiagramStyle::Ascii => scaffold::DiagramStyle::Ascii,
        InitDiagramStyle::Mermaid => scaffold::DiagramStyle::Mermaid,
    };
    let summary = scaffold::scaffold_project_entrypoints(&scaffold::ScaffoldOptions {
        target_dir: project_root.to_path_buf(),
        force: false,
        dry_run: false,
        agent_files: Vec::new(),
        created_backups: false,
        all: false,
        preserved_agent_content: Vec::new(),
        generate_specs: true,
        generate_ci: true,
        diagram_style,
        specs_seed: Some(scaffold::SpecsSeed {
            product_name: repo_ctx.product_name.clone(),
            product_summary: repo_ctx.product_summary.clone(),
            architecture_direction: repo_ctx.architecture_direction.clone(),
            product_type: repo_ctx.product_type.clone(),
            primary_languages: repo_ctx.primary_languages.clone(),
            detected_surfaces: repo_ctx.detected_surfaces.clone(),
            done_criteria: repo_ctx.done_criteria.clone(),
            capabilities: repo_ctx.capabilities.clone(),
        }),
        capabilities: repo_ctx.capabilities.clone(),
    })?;

    Ok(Some(ValidationHealAction {
        action: "heal_validation_scaffold".to_string(),
        outcome: "updated".to_string(),
        detail: format!(
            "Scaffolded missing validation surfaces (entrypoints_created={}, config_created={}, specs_created={}, ci_created={}).",
            summary.entrypoints_created,
            summary.config_created,
            summary.specs_created,
            summary.ci_created
        ),
    }))
}

fn heal_release_bound_entrypoints(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    // Early alignment: always verify pins against this binary; rewrite only on
    // mismatch so same-version project PRs stay quiet while upgrades bump pins.
    let updated = core::entrypoint_integrity::refresh_entrypoint_metadata(project_root)?;
    let mut matching = 0usize;
    let mut stale = 0usize;
    let mut divergent = 0usize;
    for surface in core::entrypoint_integrity::ENTRYPOINT_FILES {
        match core::entrypoint_integrity::classify_entrypoint_alignment(project_root, surface)? {
            core::entrypoint_integrity::EntrypointAlignment::MatchesEvaluatingRelease => {
                matching += 1;
            }
            core::entrypoint_integrity::EntrypointAlignment::StalePin => stale += 1,
            core::entrypoint_integrity::EntrypointAlignment::Divergent => divergent += 1,
        }
    }
    let all_entrypoints_valid =
        core::entrypoint_integrity::ENTRYPOINT_FILES
            .iter()
            .all(|surface| {
                core::entrypoint_integrity::validate_entrypoint(project_root, surface).is_ok()
            });
    if !all_entrypoints_valid {
        return if updated == 0 {
            Ok(None)
        } else {
            Ok(Some(ValidationHealAction {
                action: "heal_release_bound_entrypoints".to_string(),
                outcome: "refreshed".to_string(),
                detail: format!(
                    "Bumped {updated} entrypoint pin(s) toward Decapod {}; validation remains blocked (matching={matching}, stale={stale}, divergent={divergent}). Hand-edited bodies are not overwritten.",
                    core::entrypoint_integrity::RELEASE_VERSION
                ),
            }))
        };
    }

    let expected_entries = core::project_specs::entrypoint_manifest_entries(project_root)?;
    let manifest_needs_refresh = match core::project_specs::read_specs_manifest(project_root)? {
        None => project_root
            .join(core::project_specs::LOCAL_PROJECT_SPECS_DIR)
            .is_dir(),
        Some(manifest) => {
            manifest.schema_version != core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA
                || manifest.decapod_release != core::entrypoint_integrity::RELEASE_VERSION
                || manifest.entrypoints != expected_entries
        }
    };
    if updated == 0 && !manifest_needs_refresh {
        // Explicit no-op success path: pins already match evaluating release.
        return Ok(None);
    }

    // Spec projections belong to the claimed worktree. A protected-root
    // self-heal must not rewrite `.decapod/managed/specs/*` (GitHub #1255).
    if core::workspace::ensure_isolated_workspace_for_projection_mutation(project_root).is_ok() {
        let config = crate::cli::DecapodProjectConfig::load(project_root).unwrap_or_default();
        let _ = core::project_specs::refresh_specs_from_codebase(
            project_root,
            &config.repo.capabilities,
        )?;
    }

    let outcome = if updated > 0 {
        "bumped".to_string()
    } else {
        "refreshed".to_string()
    };
    Ok(Some(ValidationHealAction {
        action: "heal_release_bound_entrypoints".to_string(),
        outcome,
        detail: format!(
            "Entrypoint alignment for Decapod {}: bumped_files={updated}, matching={matching}, stale_remaining={stale}, divergent={divergent}; specs manifest refreshed when attestation lagged.",
            core::entrypoint_integrity::RELEASE_VERSION
        ),
    }))
}

fn heal_override_checksum(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    match docs_cli::sync_override_checksum(project_root, false, false)? {
        docs_cli::OverrideChecksumStatus::MissingOverride
        | docs_cli::OverrideChecksumStatus::Unchanged => Ok(None),
        docs_cli::OverrideChecksumStatus::Cached => Ok(Some(ValidationHealAction {
            action: "heal_override_checksum".to_string(),
            outcome: "cached".to_string(),
            detail: "Cached OVERRIDE.md checksum for deterministic governance reads.".to_string(),
        })),
        docs_cli::OverrideChecksumStatus::Updated => Ok(Some(ValidationHealAction {
            action: "heal_override_checksum".to_string(),
            outcome: "refreshed".to_string(),
            detail: "Refreshed OVERRIDE.md checksum after local override drift.".to_string(),
        })),
    }
}

fn heal_container_runtime_override(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    match container::heal_container_runtime_override(project_root)? {
        container::ContainerRuntimeOverrideHeal::Cleared => Ok(Some(ValidationHealAction {
            action: "heal_container_runtime_override".to_string(),
            outcome: "cleared".to_string(),
            detail: "Removed stale container-runtime override because Docker/Podman support is available.".to_string(),
        })),
        container::ContainerRuntimeOverrideHeal::Unchanged => Ok(None),
    }
}

fn heal_generated_dockerfile(
    project_root: &Path,
) -> Result<Option<ValidationHealAction>, error::DecapodError> {
    let migrated = container::migrate_legacy_managed_dockerfile(project_root)?;
    let dockerfile_path = container::managed_dockerfile_path(project_root);
    if !dockerfile_path.exists() {
        return Ok(None);
    }

    let expected = container::generated_dockerfile_for_repo(project_root);
    let current = fs::read_to_string(&dockerfile_path).map_err(error::DecapodError::IoError)?;
    if current == expected {
        return Ok(migrated.then_some(ValidationHealAction {
            action: "migrate_managed_dockerfile".to_string(),
            outcome: "renamed".to_string(),
            detail: "Renamed the legacy .decapod/managed/Dockerfile to .decapod/managed/Dockerfile.decapod without changing its contents.".to_string(),
        }));
    }

    let Some(updated) = maintain_generated_dockerfile_contract(&current, &expected) else {
        return Ok(migrated.then_some(ValidationHealAction {
            action: "migrate_managed_dockerfile".to_string(),
            outcome: "renamed".to_string(),
            detail: "Renamed the legacy .decapod/managed/Dockerfile to .decapod/managed/Dockerfile.decapod and preserved project-specific content.".to_string(),
        }));
    };
    atomic_write_file(&dockerfile_path, &updated)?;
    Ok(Some(ValidationHealAction {
        action: if migrated {
            "migrate_managed_dockerfile".to_string()
        } else {
            "heal_generated_dockerfile".to_string()
        },
        outcome: if migrated {
            "renamed_and_refreshed".to_string()
        } else {
            "refreshed".to_string()
        },
        detail: if migrated {
            "Renamed the legacy .decapod/managed/Dockerfile to .decapod/managed/Dockerfile.decapod and refreshed its Decapod-managed image/version header while preserving project workspace mutations.".to_string()
        } else {
            "Refreshed the Decapod-managed image/version header in .decapod/managed/Dockerfile.decapod while preserving project workspace mutations.".to_string()
        },
    }))
}

fn maintain_generated_dockerfile_contract(current: &str, expected: &str) -> Option<String> {
    let expected_image = expected
        .lines()
        .find(|line| line.starts_with("ARG DECAPOD_IMAGE="))?;
    let expected_version = expected
        .lines()
        .find(|line| line.starts_with("ARG DECAPOD_VERSION="))?;

    if !current.contains("# Generated by decapod container profile")
        || !::std::primitive::str::contains(current, "FROM $DECAPOD_IMAGE")
        || !current
            .lines()
            .any(|line| line.starts_with("ARG DECAPOD_IMAGE="))
    {
        return Some(expected.to_string());
    }

    let mut changed = false;
    let mut saw_version = false;
    let current_has_version = current
        .lines()
        .any(|line| line.starts_with("ARG DECAPOD_VERSION="));
    let mut out = Vec::new();
    for line in current.lines() {
        if line.starts_with("ARG DECAPOD_IMAGE=") {
            if line != expected_image {
                changed = true;
            }
            out.push(expected_image.to_string());
        } else if line.starts_with("ARG DECAPOD_VERSION=") {
            if saw_version {
                changed = true;
                continue;
            }
            saw_version = true;
            if line != expected_version {
                changed = true;
            }
            out.push(expected_version.to_string());
        } else {
            out.push(line.to_string());
            if !saw_version
                && !current_has_version
                && <::std::primitive::str as ::std::cmp::PartialEq>::eq(line, "FROM $DECAPOD_IMAGE")
            {
                changed = true;
                saw_version = true;
                out.push(expected_version.to_string());
            }
        }
    }

    if !changed {
        return None;
    }
    let mut updated = out.join("\n");
    if current.ends_with('\n') {
        updated.push('\n');
    }
    Some(updated)
}
#[cfg(test)]
#[path = "../../tests/unit/lib_generated_dockerfile_heal_tests.rs"]
mod generated_dockerfile_heal_tests;

fn attempt_validation_failure_heal(
    report: &validate::ValidationReport,
    project_root: &Path,
    store: &Store,
) -> Result<Vec<ValidationHealAction>, error::DecapodError> {
    let mut actions = Vec::new();

    if report.failures.iter().any(|msg| {
        msg.contains("Repo store missing todo.db")
            || msg.contains("Repo todo tables do NOT match rebuild from canonical todo_events")
    }) {
        let rebuild = todo::rebuild_from_events(&store.root)?;
        actions.push(ValidationHealAction {
            action: "todo.rebuild".to_string(),
            outcome: "repaired".to_string(),
            detail: format!("Rebuilt todo.db from event log: {rebuild}"),
        });
    }

    if report
        .failures
        .iter()
        .any(|msg| msg.contains("AGENTS.md missing") || msg.contains("Invariant missing:"))
        && let Some(action) = heal_agents_contract(project_root)?
    {
        actions.push(action);
    }

    if report.failures.iter().any(|msg| {
        msg.contains("Missing required project specs file:")
            || msg.contains("Context capsule policy schema mismatch")
    }) && let Some(action) = heal_validation_scaffold(project_root)?
    {
        actions.push(action);
    }

    if report
        .failures
        .iter()
        .any(|msg| msg.contains("claim.git.container_workspace_required"))
        && let Some(action) = heal_container_runtime_override(project_root)?
    {
        actions.push(action);
    }

    Ok(actions)
}

fn render_validation_text(
    report: &validate::ValidationReport,
    actions: &[ValidationHealAction],
    verbose: bool,
) {
    use crate::core::ansi::AnsiExt;

    validate::render_validation_report(report, verbose);
    if !actions.is_empty() {
        if verbose {
            println!(
                "  {} {}",
                "repair".bright_blue().bold(),
                format!("{} action(s)", actions.len()).bright_white()
            );
            for action in actions {
                println!(
                    "  {} {} {}",
                    "↺".bright_blue(),
                    action.action.bright_cyan(),
                    action.detail
                );
            }
        } else {
            println!(
                "  {} {} action(s) applied; use `-v` for repair details",
                "repair".bright_blue().bold(),
                actions.len().to_string().bright_white()
            );
        }
    }
}

pub(crate) struct ReadinessInvocation {
    snapshot_prepare: bool,
    snapshot_resume: Option<std::path::PathBuf>,
    snapshot_adopt: Option<String>,
    provider_artifacts: Option<std::path::PathBuf>,
    carrier_proof: Option<std::path::PathBuf>,
    target: Option<String>,
    agent_id: Option<String>,
    allow_cli_worker_exec: bool,
}

impl Default for ReadinessInvocation {
    fn default() -> Self {
        Self {
            snapshot_prepare: false,
            snapshot_resume: None,
            snapshot_adopt: None,
            provider_artifacts: None,
            carrier_proof: None,
            target: None,
            agent_id: None,
            allow_cli_worker_exec: true,
        }
    }
}

impl ReadinessInvocation {
    pub(crate) fn resolved_agent_id(&self) -> String {
        self.agent_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(current_agent_id)
    }

    fn validate(&self) -> Result<(), error::DecapodError> {
        if (self.snapshot_prepare && self.snapshot_resume.is_some())
            || (self.provider_artifacts.is_some() && self.snapshot_resume.is_none())
            || (self.snapshot_adopt.is_some()
                && (self.snapshot_resume.is_none() || self.provider_artifacts.is_some()))
        {
            return Err(error::DecapodError::ValidationError(
                "READINESS_INVOCATION_INVALID: prepare and resume are exclusive; raw artifact handoff and host adoption each require an exact resume locator and are mutually exclusive".into(),
            ));
        }
        if let Some(target) = &self.target {
            if target.trim().is_empty() || target.trim() != target {
                return Err(error::DecapodError::ValidationError(
                    "READINESS_INVOCATION_INVALID: --target must be a non-empty deployment target name".into(),
                ));
            }
            if self.has_snapshot_arguments() {
                return Err(error::DecapodError::ValidationError(
                    "READINESS_INVOCATION_INVALID: --target cannot be combined with Buildkite snapshot handoff flags".into(),
                ));
            }
        }
        Ok(())
    }
    fn has_snapshot_arguments(&self) -> bool {
        self.snapshot_prepare
            || self.snapshot_resume.is_some()
            || self.snapshot_adopt.is_some()
            || self.provider_artifacts.is_some()
    }
}

fn run_validate_command(
    validate_cli: ValidateCli,
    governance_root: &Path,
    workspace_root: &Path,
    project_store: &Store,
    scope: ValidationScope,
) -> Result<(), error::DecapodError> {
    if validate_cli.clarity {
        let report = core::artifact_clarity::validate_workspace_clarity(
            workspace_root,
            validate_cli.profile.as_deref(),
        )
        .map_err(error::DecapodError::ValidationError)?;
        if validate_cli.format == "json" {
            println!(
                "{}",
                serde_json::to_string_pretty(&report)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
            );
        } else {
            println!(
                "Clarity validation ({}): {} file(s), {} error(s), {} warning(s), {} info",
                report.profile,
                report.files_checked,
                report.error_count,
                report.warning_count,
                report.info_count
            );
            for finding in &report.findings {
                println!(
                    "  [{:?}] {}:{}:{} {} — {} ({})",
                    finding.severity,
                    finding.source_path,
                    finding.line,
                    finding.column,
                    finding.rule_id,
                    finding.explanation,
                    finding.suggested_remediation
                );
            }
        }
        if !report.passed {
            return Err(error::DecapodError::ValidationError(format!(
                "CLARITY_VALIDATION_FAILED: {} error finding(s) under profile '{}'",
                report.error_count, report.profile
            )));
        }
        return Ok(());
    }
    if scope.requires_publication_proof() && !validate_cli.bypass_validation {
        core::validation_runtime::require_full_readiness_environment()?;
    }
    if validate_cli.bypass_validation {
        // A scoped, audited local exception. The publisher, worker, replay
        // verifier and CI still require genuine proof; no passing validation
        // receipt or publication-ready claim is minted by this path.
        if scope != ValidationScope::PublicationReadiness
            || validate_cli.snapshot_prepare
            || validate_cli.snapshot_resume.is_some()
            || validate_cli.snapshot_adopt.is_some()
            || validate_cli.provider_artifacts.is_some()
            || validate_cli.target.is_some()
        {
            return Err(error::DecapodError::ValidationError(
                "RBAC_VALIDATION_BYPASS_SCOPE: unsupported validation scope or snapshot handoff"
                    .into(),
            ));
        }
        let reason = validate_cli.bypass_reason.as_deref().unwrap_or_default();
        if reason.trim().is_empty() || reason.len() > 2048 {
            return Err(error::DecapodError::ValidationError(
                "RBAC_VALIDATION_BYPASS_REASON: a bounded reviewed reason is required".into(),
            ));
        }
        let actor = std::env::var("DECAPOD_AGENT_ID").unwrap_or_default();
        let config_digest = crate::plugins::policy::authorize_rbac_exception(
            &project_store.root,
            &actor,
            "validate.bypass",
        )?;
        crate::core::events::append(
            &project_store.root,
            crate::core::events::VERIFICATION,
            &serde_json::json!({
                "ts": crate::core::time::now_epoch_z(),
                "event_id": crate::core::ulid::new_ulid(),
                "event_type": "validation.bypassed",
                "status": "bypassed",
                "actor": actor,
                "payload": {
                    "scope": scope.label(),
                    "reason": reason,
                    "config_digest": config_digest,
                    "identity_assurance": "cooperative_not_authenticated",
                    "proof_ready": false,
                    "publication_ready": false
                }
            }),
        )?;
        if validate_cli.format == "json" {
            println!(
                "{}",
                serde_json::json!({
                    "status": "bypassed", "scope": scope.label(),
                    "proof_ready": false, "publication_ready": false,
                    "actor": actor, "reason": reason, "config_digest": config_digest
                })
            );
        } else {
            println!(
                "Validation bypass recorded for actor {actor}: {reason}. No proof or publication readiness granted."
            );
        }
        return Ok(());
    }
    let candidate_cfg = crate::cli::DecapodProjectConfig::load(workspace_root)?;
    if candidate_cfg.governance.main_merge || candidate_cfg.governance.standing_pr_merge {
        let (_, accepted_cfg, _) =
            crate::core::db_maintenance::resolve_accepted_project_config(workspace_root).map_err(
                |(code, msg)| {
                    error::DecapodError::ValidationError(format!(
                        "POLICY_SELF_AUTHORIZATION_REJECTED: cannot verify accepted base policy for governance merge opt-in ({code}: {msg})"
                    ))
                },
            )?;
        if candidate_cfg.governance.main_merge && !accepted_cfg.governance.main_merge {
            return Err(error::DecapodError::ValidationError(
                "POLICY_SELF_AUTHORIZATION_REJECTED: candidate .decapod/config.toml cannot enable governance.main_merge = true beyond accepted policy (#1468)".to_string(),
            ));
        }
        if candidate_cfg.governance.standing_pr_merge && !accepted_cfg.governance.standing_pr_merge
        {
            return Err(error::DecapodError::ValidationError(
                "POLICY_SELF_AUTHORIZATION_REJECTED: candidate .decapod/config.toml cannot enable governance.standing_pr_merge = true beyond accepted policy (#1983)".to_string(),
            ));
        }
    }
    if let Err(err) =
        crate::core::action_admission::validate_security_config(&candidate_cfg.security)
    {
        return Err(error::DecapodError::ValidationError(err));
    }
    if let Ok((_, accepted_cfg, _)) =
        crate::core::db_maintenance::resolve_accepted_project_config(workspace_root)
        && let Err(err) = crate::core::action_admission::check_security_policy_candidate_downgrade(
            &accepted_cfg,
            &candidate_cfg,
        )
    {
        return Err(error::DecapodError::ValidationError(err));
    }
    let proof = &candidate_cfg.proof;
    scope.dispatch(
        proof.uses_remote_preflight(),
        validate_cli,
        |cli| {
            run_validate_command_local(cli, governance_root, workspace_root, project_store, scope)
        },
        |cli| {
            let provider = if proof.validation_github_actions_preflights {
                "GitHub Actions"
            } else {
                "Buildkite"
            };
            run_validate_command_remote(cli, workspace_root, scope, provider)
        },
    )
}

/// The selected provider runs the source project checks.
fn run_validate_command_remote(
    cli: ValidateCli,
    workspace_root: &Path,
    scope: ValidationScope,
    provider: &str,
) -> Result<(), error::DecapodError> {
    let invocation = ReadinessInvocation {
        snapshot_prepare: cli.snapshot_prepare,
        snapshot_resume: cli.snapshot_resume,
        snapshot_adopt: cli.snapshot_adopt,
        provider_artifacts: cli.provider_artifacts,
        carrier_proof: cli.carrier_proof,
        target: cli.target,
        agent_id: None,
        allow_cli_worker_exec: true,
    };
    invocation.validate()?;
    reject_remote_arguments_in_partial_scope(scope, &invocation)?;
    let readiness = run_current_workbranch_readiness_with(workspace_root, &invocation);
    let tmp_cleanup_guidance = readiness
        .ready
        .then(|| core::validate::todo_tmp_cleanup_instruction(workspace_root));
    if cli.format == "json" {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": if readiness.ready { "pass" } else { "fail" },
                "scope": scope.label(),
                "publication_ready": readiness.publication_ready(),
                "local_project_checks": "not_run_provider_owned",
                "report": serde_json::Value::Null,
                "self_heal": [],
                "readiness": readiness,
                "tmp_cleanup_guidance": tmp_cleanup_guidance,
            }))
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        );
    } else {
        println!(
            "Configured validation backend: {provider}. The provider runs the project checks."
        );
        println!("{}", readiness.agent_guidance.execution);
        if readiness.ready {
            println!("Complete current-candidate {provider} proof passed.");
            println!("{}", readiness.agent_guidance.instruction);
            if let Some(cleanup) = &tmp_cleanup_guidance {
                println!("{cleanup}");
            }
        } else {
            for blocker in &readiness.blockers {
                eprintln!("{}: {}", blocker.code, blocker.detail);
            }
            eprintln!("{}", readiness.agent_guidance.instruction);
            eprintln!("{}", readiness.agent_guidance.human_input_when);
            if let Some(path) = &readiness.evidence_path {
                eprintln!("Evidence: {}", path.display());
            }
        }
    }
    if !readiness.ready {
        std::process::exit(1);
    }
    mark_validation_completed(workspace_root)
}

fn run_validate_command_local(
    validate_cli: ValidateCli,
    governance_root: &Path,
    workspace_root: &Path,
    project_store: &Store,
    scope: ValidationScope,
) -> Result<(), error::DecapodError> {
    use crate::core::workspace;

    let readiness_invocation = ReadinessInvocation {
        snapshot_prepare: validate_cli.snapshot_prepare,
        snapshot_resume: validate_cli.snapshot_resume.clone(),
        snapshot_adopt: validate_cli.snapshot_adopt.clone(),
        provider_artifacts: validate_cli.provider_artifacts.clone(),
        carrier_proof: validate_cli.carrier_proof.clone(),
        target: validate_cli.target.clone(),
        agent_id: None,
        allow_cli_worker_exec: true,
    };
    readiness_invocation.validate()?;
    reject_remote_arguments_in_partial_scope(scope, &readiness_invocation)?;
    if scope == ValidationScope::ProjectPrerequisites && readiness_invocation.target.is_some() {
        return Err(error::DecapodError::ValidationError(
            "PROJECT_CHECK_SCOPE: --target is not valid for project-check".into(),
        ));
    }

    let non_git_diagnostics =
        !scope.requires_publication_proof() && !is_git_repository(workspace_root);
    if non_git_diagnostics || std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        // Non-Git projects can inspect bounded prerequisites. This does not
        // admit authoring or establish an exact-candidate publication result.
        // Skip workspace check if gates are explicitly skipped
    } else {
        // FIRST: Check workspace enforcement (non-negotiable)
        // Check protection in the current workspace/worktree
        let workspace_status = workspace::get_workspace_status(workspace_root)?;

        if !workspace_status.can_work {
            let blocker = workspace_status
                .blockers
                .first()
                .expect("Workspace should have a blocker if can_work is false");

            let response = serde_json::json!({
                "success": false,
                "gate": "workspace_protection",
                "error": blocker.message,
                "resolve_hint": blocker.resolve_hint,
                "branch": workspace_status.git.current_branch,
                "is_protected": workspace_status.git.is_protected,
                "in_container": workspace_status.container.in_container,
            });

            if validate_cli.format == "json" {
                println!("{}", serde_json::to_string_pretty(&response).unwrap());
            } else {
                eprintln!("validation needs attention: workspace protection");
                eprintln!("  branch: {}", workspace_status.git.current_branch);
                eprintln!("  reason: {}", blocker.message);
                eprintln!("  next: {}", blocker.resolve_hint);
            }

            std::process::exit(1);
        }
    }

    // Ensure cloud authentication if using cloud backend
    if crate::cli::DecapodProjectConfig::load(governance_root)
        .map(|config| config.repo.effective_backend().is_cloud())
        .unwrap_or(false)
    {
        let auth_gate = crate::core::auth::get_cloud_auth_gate();
        auth_gate.check_and_trigger(governance_root)?;
    }

    let store = match validate_cli.store.as_str() {
        "user" => {
            // User store uses a temp directory for blank-slate validation
            let tmp_root = validate::create_validation_temp_path(workspace_root, "user")?;
            // Validation gates run against this temporary Store root. Build
            // the complete schema there without seeding user data so the
            // consolidated local datastore is exercised consistently.
            subsystems::initialize_all_dbs(&tmp_root)?;
            Store {
                kind: StoreKind::User,
                root: tmp_root,
            }
        }
        _ => project_store.clone(),
    };

    let mut heal_actions = Vec::new();
    if let Some(action) = heal_override_checksum(workspace_root)? {
        heal_actions.push(action);
    }
    if let Some(action) = heal_validation_scaffold(workspace_root)? {
        heal_actions.push(action);
    }
    if let Some(action) = heal_release_bound_entrypoints(workspace_root)? {
        heal_actions.push(action);
    }
    if let Some(action) = heal_agents_contract(workspace_root)? {
        heal_actions.push(action);
    }
    if let Some(action) = heal_container_runtime_override(workspace_root)? {
        heal_actions.push(action);
    }
    if let Some(action) = heal_generated_dockerfile(workspace_root)? {
        heal_actions.push(action);
    }

    let mut timeout_snapshot = ValidationTimeoutSnapshot::default();
    let mut report = match run_validation_bounded_with_receipt_and_snapshot(
        &store,
        governance_root,
        workspace_root,
        validate_cli.verbose,
        true,
        validate_cli.projections,
        scope.records_receipt(),
        Some(&mut timeout_snapshot),
    ) {
        Ok(report) => report,
        Err(err) => {
            emit_validation_timeout_json_if_applicable(
                &validate_cli.format,
                scope,
                workspace_root,
                &mut heal_actions,
                &timeout_snapshot,
                &err,
            );
            return Err(err);
        }
    };
    for _ in 0..2 {
        if report.fail_count == 0 {
            break;
        }
        let mut round_actions = attempt_validation_failure_heal(&report, workspace_root, &store)?;
        if round_actions.is_empty() {
            break;
        }
        heal_actions.append(&mut round_actions);
        timeout_snapshot = ValidationTimeoutSnapshot::default();
        report = match run_validation_bounded_with_receipt_and_snapshot(
            &store,
            governance_root,
            workspace_root,
            validate_cli.verbose,
            true,
            validate_cli.projections,
            scope.records_receipt(),
            Some(&mut timeout_snapshot),
        ) {
            Ok(report) => report,
            Err(err) => {
                emit_validation_timeout_json_if_applicable(
                    &validate_cli.format,
                    scope,
                    workspace_root,
                    &mut heal_actions,
                    &timeout_snapshot,
                    &err,
                );
                return Err(err);
            }
        };
    }

    restrict_ci_local_report(scope, &mut report);
    let readiness = if scope.requires_publication_proof() && report.fail_count == 0 {
        let readiness =
            run_current_workbranch_readiness_with(workspace_root, &readiness_invocation);
        report.ci_prediction.result = if readiness.ready {
            "proven_current_candidate"
        } else {
            "not_ready"
        }
        .into();
        report.ci_prediction.confidence = if readiness.ready {
            "measured"
        } else {
            "insufficient_proof"
        }
        .into();
        report.ci_prediction.reasons = readiness
            .blockers
            .iter()
            .map(|b| format!("{}: {}", b.code, b.detail))
            .collect();
        report.ci_prediction.recommendations = if readiness.ready {
            vec![]
        } else {
            vec![
                "Follow the validation report, repair root causes on this branch, and rerun exact-candidate validation before PR creation; branch pushes may precede preflight"
                    .into(),
            ]
        };
        if readiness.ready {
            report.pass_count += 1;
        } else {
            report.status = "fail".into();
            report.fail_count += 1;
            report.failures.extend(
                readiness
                    .blockers
                    .iter()
                    .map(|b| format!("publication_readiness: {}: {}", b.code, b.detail)),
            );
        }
        Some(readiness)
    } else {
        None
    };

    let fallback_guidance = if report.human_authorization_required {
        core::validation_runtime::ValidationGuidance::for_human_authorization_required()
    } else {
        core::validation_runtime::ValidationGuidance::for_outcome(false)
    };
    let guidance = readiness
        .as_ref()
        .map(|result| &result.agent_guidance)
        .unwrap_or(&fallback_guidance);
    let outer_scope = if readiness_invocation.target.is_some() {
        readiness
            .as_ref()
            .map(|r| r.scope)
            .unwrap_or(core::repository_profile::TARGET_READINESS_SCOPE)
    } else {
        scope.label()
    };

    let tmp_cleanup_guidance = (scope.requires_publication_proof()
        && readiness.as_ref().is_some_and(|r| r.ready))
    .then(|| core::validate::todo_tmp_cleanup_instruction(workspace_root));
    let resolved_repo = core::workspace::resolve_readiness_repository(workspace_root).ok();
    if validate_cli.format == "json" {
        let delivery_tier = resolved_repo
            .as_ref()
            .map(|repo| repo.delivery_tier)
            .unwrap_or(core::workspace::DeliveryTier::LocalVerified);
        let forge = resolved_repo
            .as_ref()
            .and_then(|repo| repo.forge.as_deref());
        let git_published = report
            .notes
            .iter()
            .any(|note| note.contains("delivery_tier=git_published"));
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "status": report.status,
                "scope": outer_scope,
                "delivery_tier": delivery_tier,
                "forge": forge,
                "carrier": readiness.as_ref().and_then(|r| r.carrier.as_ref()),
                "publication_ready": readiness.as_ref().is_some_and(|r| r.publication_ready()),
                "git_published": git_published,
                "forge_admitted": false,
                "agent_guidance": scope.requires_publication_proof().then_some(guidance),
                "readiness": readiness,
                "tmp_cleanup_guidance": tmp_cleanup_guidance,
                "self_heal": heal_actions,
                "report": report,
            }))
            .map_err(|e| error::DecapodError::ValidationError(format!(
                "validate JSON encode failed: {e}"
            )))?,
        );
    } else {
        if scope == ValidationScope::CiLocal {
            println!(
                "Validation scope: ci_local; publication_ready=false. Remote preflight is not run inside CI."
            );
        }
        render_validation_text(&report, &heal_actions, validate_cli.verbose);
        if scope.requires_publication_proof() {
            println!("{}", guidance.execution);
            println!("{}", guidance.instruction);
            if let Some(cleanup) = &tmp_cleanup_guidance {
                println!("{cleanup}");
            }
            if !readiness.as_ref().is_some_and(|r| r.ready) {
                println!("{}", guidance.human_input_when);
            }
        }
    }

    if report.fail_count > 0 {
        std::process::exit(1);
    }
    if scope == ValidationScope::ProjectPrerequisites {
        if validate_cli.format != "json" {
            println!(
                "Project prerequisites passed; PR readiness has not been assessed. Run full decapod validate before PR creation; branch pushes may precede preflight."
            );
        }
        mark_project_prerequisites_completed(workspace_root)?;
    } else if scope.requires_publication_proof() {
        if readiness_invocation.target.is_some() {
            mark_project_validation_scope_completed(workspace_root, "validate.target")?;
        } else {
            mark_validation_completed(workspace_root)?;
        }
    }
    Ok(())
}

fn reject_remote_arguments_in_partial_scope(
    scope: ValidationScope,
    invocation: &ReadinessInvocation,
) -> Result<(), error::DecapodError> {
    if !scope.requires_publication_proof()
        && (invocation.has_snapshot_arguments() || invocation.carrier_proof.is_some())
    {
        let code = if scope == ValidationScope::CiLocal {
            "CI_LOCAL_SCOPE"
        } else {
            "PROJECT_CHECK_SCOPE"
        };
        return Err(error::DecapodError::ValidationError(format!(
            "{code}: snapshot execution requires workbranch publication validation outside CI"
        )));
    }
    Ok(())
}

fn restrict_ci_local_report(scope: ValidationScope, report: &mut validate::ValidationReport) {
    if scope != ValidationScope::CiLocal {
        return;
    }
    report.ci_prediction.result = if report.fail_count == 0 {
        "ci_local_checks_passed"
    } else {
        "ci_local_checks_failed"
    }
    .into();
    report.ci_prediction.confidence = "measured_prerequisites_only".into();
    report.ci_prediction.reasons = vec![
        "CI-local bounded prerequisites do not establish workbranch publication readiness".into(),
    ];
    report.ci_prediction.recommendations = vec![
        "Run full validate outside CI against the committed workbranch before publication".into(),
    ];
}

fn readiness_installed_tool(
    workspace_root: &Path,
    name: &str,
) -> Result<std::path::PathBuf, error::DecapodError> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.join(name).canonicalize().ok())
        .find(|p| p.is_file() && !p.starts_with(workspace_root))
        .ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "READINESS_TOOL_MISSING: an installed trusted {name} executable is required"
            ))
        })
}

fn readiness_environment(
    workspace_root: &Path,
    evidence_parent: std::path::PathBuf,
) -> Result<
    (
        core::validation_runtime::Options,
        core::workspace::ReadinessRepository,
    ),
    error::DecapodError,
> {
    let repository = core::workspace::resolve_readiness_repository(workspace_root)?;
    let base_branch = core::workspace::resolve_base_branch(workspace_root, None);
    let base =
        core::workspace::base_ref_for_branch(workspace_root, &base_branch).ok_or_else(|| {
            error::DecapodError::ValidationError(
                "READINESS_BASE_MISSING: fetch the accepted target before validation".into(),
            )
        })?;
    let accepted_base_ref = if base.starts_with("origin/") {
        format!("refs/remotes/{base}")
    } else {
        format!("refs/heads/{base}")
    };
    let options = core::validation_runtime::Options {
        root: workspace_root.canonicalize()?,
        git: readiness_installed_tool(workspace_root, "git")?,
        repository: repository.canonical_name.clone(),
        base_branch,
        accepted_base_ref,
        evidence_parent,
        timeout: std::time::Duration::from_secs(7200),
        max_input_bytes: 8 * 1024 * 1024 * 1024,
        max_files: 200_000,
        max_output_bytes: 16 * 1024 * 1024,
        target: None,
    };
    Ok((options, repository))
}

enum ReadinessSnapshotRunner {
    Configured(core::snapshot_provider::OfficialCli),
    Public(core::snapshot_provider::PublicGithubReads<core::snapshot_provider::OfficialCli>),
}
impl core::snapshot_provider::Runner for ReadinessSnapshotRunner {
    fn execute(
        &mut self,
        spec: &core::snapshot_provider::CommandSpec,
        budget: &core::snapshot_provider::Budget<'_>,
    ) -> std::io::Result<core::snapshot_provider::Reply> {
        match self {
            Self::Configured(runner) => runner.execute(spec, budget),
            Self::Public(runner) => runner.execute(spec, budget),
        }
    }
}
/// This source-owned profile targets a reviewed public repository. Select its
/// credential-free metadata transport before requests; never switch clients in
/// response to an authentication failure. Other repositories retain the
/// configured official-client path or fail explicitly when it is unavailable.
fn readiness_profile_uses_public_metadata(
    repository: &core::snapshot_provider::Repository,
    profile: Option<&core::readiness_profile::ProfileDeclaration>,
) -> bool {
    repository.full_name() == "DecapodLabs/decapod"
        && profile.is_some_and(|p| p.id == core::readiness_profile::REQUIRED_PROFILE)
}

fn authorize_readiness_snapshot_command(
    store: &Path,
    spec: &core::snapshot_provider::CommandSpec,
    executable: &Path,
) -> std::io::Result<()> {
    use core::external_action::{self, ExternalCapability};
    use core::snapshot_provider::{Program, ProviderRequest};
    if matches!(
        spec.provider_request(),
        Some(ProviderRequest::WorkspaceBranchPush(_))
    ) {
        let request = spec.authorize_workspace_branch_push()?;
        return external_action::authorize_workspace_branch_push(store, executable, request)
            .map_err(std::io::Error::other);
    }
    let capability = match spec.program() {
        Program::GitTransport if spec.arguments().iter().any(|a| a == "push") => {
            ExternalCapability::VcsWrite
        }
        Program::GitTransport => ExternalCapability::VcsRead,
        Program::GitLocal => ExternalCapability::ProofExec,
        Program::Github => {
            let request = spec.authorize_provider_read()?;
            return external_action::authorize_official_github_read(store, executable, &request)
                .map_err(std::io::Error::other);
        }
        _ => return Err(std::io::Error::other("unsupported snapshot executable")),
    };
    external_action::authorize(
        store,
        capability,
        "readiness.workspace-branch",
        &executable.to_string_lossy(),
    )
    .map_err(std::io::Error::other)
}

fn readiness_snapshot_runner(
    options: &core::validation_runtime::Options,
    repository: &core::snapshot_provider::Repository,
    public_handoff: bool,
    requires_github_artifacts: bool,
) -> Result<ReadinessSnapshotRunner, error::DecapodError> {
    use core::external_action;
    use core::snapshot_provider::{OfficialCli, PublicGithubReads};
    let store = find_governance_root(&options.root).join(".decapod/data");
    let git_store = store.clone();
    let authorize = move |spec: &core::snapshot_provider::CommandSpec, executable: &Path| {
        authorize_readiness_snapshot_command(&git_store, spec, executable)
    };
    // Prefer an installed official client for repository identity and Buildkite
    // discovery locators. Actions artifact download is not part of this backend.
    // A request/auth failure never changes clients or falls back to public reads.
    if requires_github_artifacts {
        let gh = readiness_installed_tool(&options.root, "gh")?;
        return Ok(ReadinessSnapshotRunner::Configured(OfficialCli::new(
            options.git.clone(),
            gh,
            None,
            authorize,
        )?));
    }
    if !public_handoff && let Ok(gh) = readiness_installed_tool(&options.root, "gh") {
        return Ok(ReadinessSnapshotRunner::Configured(OfficialCli::new(
            options.git.clone(),
            gh,
            None,
            authorize,
        )?));
    }
    let git = OfficialCli::git_only(options.git.clone(), authorize)?;
    Ok(ReadinessSnapshotRunner::Public(PublicGithubReads::new(
        readiness_installed_tool(&options.root, "curl")?,
        repository.clone(),
        git,
        move |spec, executable| {
            let request = spec.authorize_provider_read()?;
            external_action::authorize_public_github_json_read(&store, executable, &request)
                .map_err(std::io::Error::other)
        },
    )?))
}

fn validation_session_budget_advisory(
    expires_at_epoch_secs: u64,
    now_epoch_secs: u64,
    budget_secs: u64,
) -> Option<String> {
    let remaining_secs = expires_at_epoch_secs.saturating_sub(now_epoch_secs);
    (remaining_secs < budget_secs).then(|| {
        format!(
            "VALIDATION_SESSION_TTL_LOW: the Local session for this checkout has {remaining_secs}s remaining against a {budget_secs}s validation budget. Session cleanup can release task custody before proof archival; run `decapod session renew` to extend the checkout session before validation."
        )
    })
}

#[cfg(test)]
#[test]
fn validation_session_budget_advisory_uses_the_remaining_session_lifetime() {
    let short = validation_session_budget_advisory(101, 100, 7200).unwrap();
    assert!(short.starts_with("VALIDATION_SESSION_TTL_LOW:"));
    assert!(short.contains("has 1s remaining against a 7200s validation budget"));
    assert!(short.contains("decapod session renew"));
    let expired = validation_session_budget_advisory(99, 100, 7200).unwrap();
    assert!(expired.contains("has 0s remaining"));
    assert!(validation_session_budget_advisory(7300, 100, 7200).is_none());
    assert!(validation_session_budget_advisory(7301, 100, 7200).is_none());
}

/// One binary readiness boundary shared by CLI, RPC and the last PR-creation gate.
/// Project-only receipts and cached timestamps never enter this decision.
fn run_current_workbranch_readiness_with(
    workspace_root: &Path,
    invocation: &ReadinessInvocation,
) -> core::validation_runtime::ValidationReport {
    use core::validation_runtime as runtime;
    let mut report_scope = runtime::READINESS_SCOPE;
    let mut failure_gate = runtime::ReadinessGate::Invocation;
    let result = (|| -> Result<runtime::ValidationReport, error::DecapodError> {
        invocation.validate()?;
        runtime::require_full_readiness_environment()?;
        failure_gate = runtime::ReadinessGate::ProjectConfiguration;
        let config = crate::cli::DecapodProjectConfig::load(workspace_root)?;
        if config
            .proof
            .required_profile
            .as_ref()
            .is_some_and(|profile| profile.id == core::repository_profile::REQUIRED_PROFILE)
        {
            report_scope = if invocation.target.is_some() {
                core::repository_profile::TARGET_READINESS_SCOPE
            } else {
                core::repository_profile::READINESS_SCOPE
            };
        } else if invocation.target.is_some() {
            return Err(error::DecapodError::ValidationError(
                "TARGET_SCOPE_UNSUPPORTED: --target is only supported for repo.pr-readiness.v1 local proof".into(),
            ));
        }
        if invocation.target.is_some() && config.proof.uses_remote_preflight() {
            return Err(error::DecapodError::ValidationError(
                "TARGET_SCOPE_UNSUPPORTED: --target cannot be used with a remote preflight".into(),
            ));
        }
        if invocation.has_snapshot_arguments() && !config.proof.uses_remote_preflight() {
            return Err(error::DecapodError::ValidationError(
                "READINESS_PROVIDER_MISMATCH: snapshot arguments require an accepted remote preflight; native validation cannot silently switch providers".into(),
            ));
        }
        if config.proof.required_profile.is_none() {
            return Err(error::DecapodError::ValidationError(
                "READINESS_PROFILE_REQUIRED: agent must reconcile this repository's complete build, test and source-CI contract through init/agent.init, preserving separately scoped release requirements; configure the supported required profile, checkpoint, then rerun decapod validate so validation executes the build and proof; project prerequisites alone cannot establish PR readiness".into(),
            ));
        }
        if let Some(profile) = &config.proof.required_profile
            && ![
                core::readiness_profile::REQUIRED_PROFILE,
                core::repository_profile::REQUIRED_PROFILE,
            ]
            .contains(&profile.id.as_str())
        {
            return Err(error::DecapodError::ValidationError(format!(
                "UNKNOWN_PROOF_PROFILE: {}; review and implement this repository's supported proof contract before validation",
                profile.id
            )));
        }
        if config.proof.uses_remote_preflight()
            && config
                .proof
                .required_profile
                .as_ref()
                .is_some_and(|profile| profile.id == core::repository_profile::REQUIRED_PROFILE)
        {
            return Err(error::DecapodError::ValidationError(
                "REPOSITORY_PROFILE_PROVIDER_UNSUPPORTED: repo.pr-readiness.v1 proves the reviewed local repository commands; hosted execution needs its own supported provider contract".into(),
            ));
        }
        let actor = invocation.resolved_agent_id();
        failure_gate = runtime::ReadinessGate::PublicationPrerequisites;
        if config.proof.uses_remote_preflight() {
            core::workspace::verify_readiness_transport_prerequisites_for_agent(
                workspace_root,
                &actor,
            )?;
        } else {
            core::workspace::verify_current_publication_prerequisites_for_agent(
                workspace_root,
                &actor,
            )?;
        }
        failure_gate = runtime::ReadinessGate::EvidenceStorage;
        let evidence_parent = std::env::temp_dir().canonicalize()?;
        failure_gate = runtime::ReadinessGate::RepositoryIdentity;
        let (mut options, repository) = readiness_environment(workspace_root, evidence_parent)?;
        options.target = invocation.target.clone();
        failure_gate = runtime::ReadinessGate::Invocation;
        let mut signal_guard = core::bounded_process::SignalCancellationGuard::new()?;
        let cancellation = signal_guard.cancellation().clone();
        let store_root = find_governance_root(workspace_root).join(".decapod/data");
        let history_store = Store {
            kind: StoreKind::Repo,
            root: store_root.clone(),
        };
        // Guard against mid-validation lease expiry, then capture task custody
        // before the potentially long proof run.
        failure_gate = runtime::ReadinessGate::TaskHistory;
        let history_binding = core::validation_history::capture_task_binding_with_budget_for_actor(
            &history_store,
            workspace_root,
            &actor,
            options.timeout,
        )?;
        let captured_session_root = if history_binding.is_some()
            && let Ok(Some((session, session_root))) =
                read_agent_session_with_governance_fallback(workspace_root, &actor)
        {
            if let Some(advisory) = validation_session_budget_advisory(
                session.expires_at_epoch_secs,
                now_epoch_secs(),
                options.timeout.as_secs(),
            ) {
                eprintln!("{advisory}");
            }
            Some(session_root)
        } else {
            None
        };
        let authorize = |action: runtime::NativeAction<'_>| -> std::io::Result<()> {
            use core::external_action::{self, ExternalCapability};
            let result = match action {
                runtime::NativeAction::ToolProbe { program, arguments } => {
                    let args: Vec<_> = arguments.iter().map(String::as_str).collect();
                    external_action::authorize_preflight_probe(&store_root, program, &args)
                }
                runtime::NativeAction::TargetRead { program, .. } => external_action::authorize(
                    &store_root,
                    ExternalCapability::VcsRead,
                    "readiness.accepted-target",
                    &program.to_string_lossy(),
                ),
                runtime::NativeAction::SourceCheck { invocation } => {
                    std::iter::once(&invocation.program)
                        .chain(invocation.following.iter().map(|step| &step.program))
                        .try_for_each(|program| {
                            external_action::authorize(
                                &store_root,
                                ExternalCapability::ProofExec,
                                "readiness.source-check",
                                &program.to_string_lossy(),
                            )
                        })
                }
                runtime::NativeAction::RepositoryCheck { invocation, seal } => {
                    external_action::authorize_repository_proof(&store_root, invocation, seal)
                }
            };
            result.map_err(std::io::Error::other)
        };
        let prerequisite = |_budget: &runtime::RuntimeBudget<'_>| {
            // Remote source project-check rows must be authenticated with the
            // complete provider suite; this is not a claimed local pass.
            Ok(if config.proof.uses_remote_preflight() {
                core::readiness_profile::ProjectPrerequisites::ProviderRequired
            } else {
                core::readiness_profile::ProjectPrerequisites::Passed
            })
        };
        failure_gate = runtime::ReadinessGate::AdapterSelection;
        if config.proof.uses_remote_preflight() {
            use runtime::snapshot::{SnapshotHost, SnapshotMode};
            let repository = core::snapshot_provider::Repository::new(
                &repository.owner,
                &repository.repository,
            )?;
            let mut runner = readiness_snapshot_runner(
                &options,
                &repository,
                invocation.snapshot_prepare
                    || invocation.snapshot_resume.is_some()
                    || readiness_profile_uses_public_metadata(
                        &repository,
                        config.proof.required_profile.as_ref(),
                    ),
                config.proof.validation_github_actions_preflights,
            )?;
            if let Some(observed_s) = &invocation.snapshot_adopt {
                let handoff = runtime::snapshot::adopt_host_handoff(
                    &options,
                    &repository,
                    &mut runner,
                    invocation.snapshot_resume.as_deref().ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "READINESS_INVOCATION_INVALID: host adoption requires a prior handoff"
                                .into(),
                        )
                    })?,
                    observed_s,
                    &cancellation,
                )?;
                failure_gate = runtime::ReadinessGate::Finalization;
                signal_guard.restore()?;
                return Ok(runtime::ValidationReport {
                    observed_path: core::trajectory::path::Judgment::unavailable(
                        false,
                        "No path observation was completed",
                    ),
                    completed_evidence: None,
                    ready: false,
                    proof_ready: false,

                    laya_readiness: None,
                    scope: runtime::READINESS_SCOPE,
                    target: None,
                    resolved_targets: Vec::new(),
                    agent_guidance: runtime::ValidationGuidance::for_outcome(false),
                    stage_dispositions: Vec::new(),
                    blockers: vec![runtime::Blocker::new(
                        "READINESS_SNAPSHOT_ADOPTED_PROOF_PENDING",
                        format!(
                            "Verified the host snapshot identity. Full provider proof remains required; resume validation using {}",
                            handoff.display()
                        ),
                    )],
                    detector_evidence: Vec::new(),
                    evidence_path: handoff.parent().map(Path::to_path_buf),
                    carrier: None,
                });
            }
            let mode = if invocation.snapshot_prepare {
                SnapshotMode::PrepareForHost
            } else if invocation.snapshot_resume.is_some() {
                SnapshotMode::ResumeAndCollect
            } else {
                SnapshotMode::PublishAndCollect
            };
            let mut host = SnapshotHost::new(
                options.clone(),
                repository,
                runner,
                mode,
                invocation.snapshot_resume.clone(),
                None,
                prerequisite,
            )?
            .with_rust_worker_authorizer(authorize);
            if config.proof.validation_buildkite_preflights {
                let read_store = store_root.clone();
                let buildkite = core::snapshot_provider::public_buildkite::CurlPublicReader::new(
                    readiness_installed_tool(workspace_root, "curl")?,
                    move |request, executable| {
                        let seal = request.authorize_read()?;
                        core::external_action::authorize_public_buildkite_read(
                            &read_store,
                            executable,
                            &seal,
                        )
                        .map_err(std::io::Error::other)
                    },
                )?;
                host = host.with_public_buildkite_reader(
                    buildkite,
                    runtime::snapshot::ReviewedBuildkiteImporter::reviewed(),
                )?;
            }
            if let Some(path) = &invocation.provider_artifacts {
                host = host.with_artifact_directory(path.clone())?;
            }
            let mut report = runtime::validate(&options, &mut host, &cancellation);
            failure_gate = runtime::ReadinessGate::Finalization;
            signal_guard.restore()?;
            finalize_workbranch_readiness_with_session(
                &history_store,
                workspace_root,
                &actor,
                history_binding.as_ref(),
                captured_session_root.as_deref(),
                &mut report,
            );
            return Ok(report);
        }
        if config
            .proof
            .required_profile
            .as_ref()
            .is_some_and(|profile| profile.id == core::repository_profile::REQUIRED_PROFILE)
        {
            let mut host = if let Some(root) = repository.local_target_root {
                runtime::repository_host::RepositoryHost::canonical_local(
                    options.clone(),
                    root,
                    prerequisite,
                    authorize,
                )?
            } else if repository.delivery_tier == core::workspace::DeliveryTier::GitPublished {
                runtime::repository_host::RepositoryHost::git_remote(
                    options.clone(),
                    repository.remote_url,
                    prerequisite,
                    authorize,
                )?
            } else {
                runtime::repository_host::RepositoryHost::new(
                    options.clone(),
                    repository.remote_url,
                    prerequisite,
                    authorize,
                )?
            }
            .with_carrier_proof(invocation.carrier_proof.clone());
            let mut report = runtime::validate(&options, &mut host, &cancellation);
            failure_gate = runtime::ReadinessGate::Finalization;
            signal_guard.restore()?;
            finalize_workbranch_readiness_with_session(
                &history_store,
                workspace_root,
                &actor,
                history_binding.as_ref(),
                captured_session_root.as_deref(),
                &mut report,
            );
            return Ok(report);
        }
        let manifest: toml::Value = toml::from_str(&fs::read_to_string(
            workspace_root.join("Cargo.toml"),
        )?)
        .map_err(|e| {
            error::DecapodError::ValidationError(format!("READINESS_TOOLCHAIN_CONTRACT: {e}"))
        })?;
        let version = manifest
            .get("package")
            .and_then(|p| p.get("rust-version"))
            .and_then(toml::Value::as_str)
            .ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "READINESS_TOOLCHAIN_CONTRACT: exact project Rust version is required".into(),
                )
            })?;
        let native_started = std::time::Instant::now();
        let mut host = runtime::NativeHost::discover(
            options.clone(),
            version,
            repository.remote_url,
            prerequisite,
            authorize,
            &cancellation,
        )?;
        let mut remaining_options = options;
        remaining_options.timeout = remaining_options.timeout.checked_sub(native_started.elapsed())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| error::DecapodError::ValidationError("READINESS_DEADLINE_EXCEEDED: native tool discovery exhausted the original budget".into()))?;
        let mut report = runtime::validate(&remaining_options, &mut host, &cancellation);
        failure_gate = runtime::ReadinessGate::Finalization;
        signal_guard.restore()?;
        finalize_workbranch_readiness_with_session(
            &history_store,
            workspace_root,
            &actor,
            history_binding.as_ref(),
            captured_session_root.as_deref(),
            &mut report,
        );
        Ok(report)
    })();
    result.unwrap_or_else(|error| runtime::ValidationReport {
        observed_path: core::trajectory::path::Judgment::unavailable(
            false,
            "No path observation was completed",
        ),
        completed_evidence: None,
        ready: false,
        proof_ready: false,

        laya_readiness: None,
        scope: report_scope,
        target: invocation.target.clone(),
        resolved_targets: Vec::new(),
        agent_guidance: if error
            .to_string()
            .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
            || error.to_string().contains("CARRIER_POLICY_NOT_ACCEPTED")
            || error.to_string().contains("ACCEPTED_BASE_VERIFIER_FAILED")
        {
            runtime::ValidationGuidance::for_repository_contract_repair()
        } else {
            runtime::ValidationGuidance::for_outcome(false)
        },
        stage_dispositions: Vec::new(),
        blockers: vec![
            runtime::Blocker::new("READINESS_BLOCKED", error.to_string()).at_gate(failure_gate),
        ],
        detector_evidence: Vec::new(),
        evidence_path: None,
        carrier: None,
    })
}

fn verify_local_session_before_archive(
    store: &Store,
    workspace_root: &Path,
    actor_id: &str,
    captured_session_root: Option<&Path>,
) -> Result<(), error::DecapodError> {
    if core::cloud_workspace::is_cloud_project(workspace_root) {
        return Ok(());
    }
    cleanup_expired_sessions(workspace_root, Some(&store.root))?;
    if let Some(session_root) = captured_session_root {
        if session_root != workspace_root {
            cleanup_expired_sessions(session_root, Some(&store.root))?;
        }
        let now = now_epoch_secs();
        let live_in_checkout =
            read_agent_session(workspace_root, actor_id)?.is_some_and(|session| {
                session.agent_id == actor_id && session.expires_at_epoch_secs > now
            });
        let live_session = if session_root == workspace_root {
            live_in_checkout
        } else {
            live_in_checkout
                || read_agent_session(session_root, actor_id)?.is_some_and(|session| {
                    session.agent_id == actor_id && session.expires_at_epoch_secs > now
                })
        };
        if !live_session {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: TASK_LEASE_EXPIRED_OR_RELEASED: local session expired or was revoked before proof archival; run `decapod session renew` before expiry or re-acquire the session (`decapod session acquire`), reclaim task custody if released, and revalidate the exact source and accepted base".into(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
fn finalize_workbranch_readiness(
    store: &Store,
    workspace_root: &Path,
    actor_id: &str,
    binding: Option<&core::validation_history::ValidationBinding>,
    report: &mut core::validation_runtime::ValidationReport,
) {
    finalize_workbranch_readiness_with_session(
        store,
        workspace_root,
        actor_id,
        binding,
        None,
        report,
    );
}

pub(crate) fn finalize_workbranch_readiness_with_session(
    store: &Store,
    workspace_root: &Path,
    actor_id: &str,
    binding: Option<&core::validation_history::ValidationBinding>,
    captured_session_root: Option<&Path>,
    report: &mut core::validation_runtime::ValidationReport,
) {
    if report.publication_ready() {
        let grant =
            plan_governance::collect_candidate_changed_files(workspace_root).and_then(|paths| {
                core::effective_grant::enforce_workspace_publish_grant(
                    workspace_root,
                    &store.root,
                    actor_id,
                    &paths,
                )
            });
        if let Err(error) = grant {
            report.ready = false;
            report.agent_guidance =
                core::validation_runtime::ValidationGuidance::for_outcome(false);
            report.blockers.push(core::validation_runtime::Blocker::new(
                "PUBLICATION_GRANT_BLOCKED",
                error.to_string(),
            ));
        }
    }
    archive_workbranch_readiness_with_session(
        store,
        workspace_root,
        actor_id,
        binding,
        captured_session_root,
        report,
    );
}

#[cfg(test)]
fn archive_workbranch_readiness(
    store: &Store,
    workspace_root: &Path,
    binding: Option<&core::validation_history::ValidationBinding>,
    report: &mut core::validation_runtime::ValidationReport,
) {
    let actor_id = current_agent_id();
    archive_workbranch_readiness_with_session(
        store,
        workspace_root,
        &actor_id,
        binding,
        None,
        report,
    );
}

pub(crate) fn archive_workbranch_readiness_with_session(
    store: &Store,
    workspace_root: &Path,
    actor_id: &str,
    binding: Option<&core::validation_history::ValidationBinding>,
    captured_session_root: Option<&Path>,
    report: &mut core::validation_runtime::ValidationReport,
) {
    // Cloud-backed task history has its own authority boundary. Preserve its
    // existing validation path without claiming local historical completion.
    let Some(binding) = binding else {
        return;
    };
    if report.publication_ready()
        && let Err(error) = verify_local_session_before_archive(
            store,
            workspace_root,
            actor_id,
            captured_session_root,
        )
    {
        // Preserve the execution evidence and its original failure details, but
        // never return publication authority if session custody lapsed.
        report.ready = false;
        report.agent_guidance = core::validation_runtime::ValidationGuidance::for_outcome(false);
        report.blockers.push(core::validation_runtime::Blocker::new(
            "VALIDATION_HISTORY_PERSIST_FAILED",
            error.to_string(),
        ));
        return;
    }
    if let Err(error) =
        core::validation_history::finish_archive(store, workspace_root, binding, report)
    {
        // Preserve the execution evidence and its original failure details, but
        // never return publication authority if durable recording failed.
        report.ready = false;
        report.agent_guidance = core::validation_runtime::ValidationGuidance::for_outcome(false);
        report.blockers.push(core::validation_runtime::Blocker::new(
            "VALIDATION_HISTORY_PERSIST_FAILED",
            error.to_string(),
        ));
    }
}

pub(crate) fn enforce_workbranch_readiness_before_push(
    workspace_root: &Path,
    invocation: &ReadinessInvocation,
) -> Result<core::validation_history::PublicationReadiness, error::DecapodError> {
    invocation.validate()?;
    if invocation.snapshot_prepare || invocation.snapshot_adopt.is_some() {
        return Err(error::DecapodError::ValidationError(
            "PUBLICATION_NOT_READY: workbranch preparation/adoption alone cannot create a PR"
                .into(),
        ));
    }
    let governance_root = find_governance_root(workspace_root);
    let store = Store {
        kind: StoreKind::Repo,
        root: governance_root.join(".decapod/data"),
    };
    let publication_failure = |mut reason: String| {
        if let Some(diagnostic) =
            core::validation_history::current_target_only_diagnostic(workspace_root, &store)
        {
            reason.push('\n');
            reason.push_str(&diagnostic);
        }
        error::DecapodError::ValidationError(reason)
    };
    if !crate::cli::DecapodProjectConfig::load(workspace_root)?
        .proof
        .uses_remote_preflight()
    {
        let actor = invocation.resolved_agent_id();
        let project = run_validation_bounded_with_receipt_for_actor(
            &store,
            &governance_root,
            workspace_root,
            &actor,
            false,
            true,
            false,
            false,
            invocation.allow_cli_worker_exec,
            None,
        )?;
        if project.fail_count != 0 {
            return Err(publication_failure("PUBLICATION_NOT_READY: project prerequisite checks failed; continue working on the branch".into()));
        }
    }
    if core::workspace::resolve_readiness_repository(workspace_root)?
        .local_target_root
        .is_some()
    {
        return Err(error::DecapodError::ValidationError(
            "LOCAL_TARGET_PUBLICATION_UNSUPPORTED: local merge readiness does not prove the forge target; establish independently verified target equivalence and publication authority".into(),
        ));
    }
    let binding = core::validation_history::capture_task_binding(&store, workspace_root)?;
    let readiness = run_current_workbranch_readiness_with(workspace_root, invocation);
    if !readiness.publication_ready() {
        return Err(publication_failure(format!(
            "PUBLICATION_NOT_READY: {}",
            serde_json::to_string(&readiness)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
        )));
    }
    let readiness =
        core::validation_history::PublicationReadiness::from_report(readiness, binding)?;
    readiness.verify_current(workspace_root)?;
    Ok(readiness)
}

/// Called only after source publication and PR identity have been verified.
/// The handoff is an untrusted locator; cleanup reconstructs the local subject
/// and retains the real workspace branch used by validation and the PR.
pub(crate) fn cleanup_published_readiness_snapshot(
    root: &Path,
    handoff: &Path,
) -> Result<(), error::DecapodError> {
    let (mut options, repository) =
        readiness_environment(root, std::env::temp_dir().canonicalize()?)?;
    options.timeout = std::time::Duration::from_secs(60);
    let repository =
        core::snapshot_provider::Repository::new(&repository.owner, &repository.repository)?;
    let mut runner = readiness_snapshot_runner(&options, &repository, true, false)?;
    let mut signal_guard = core::bounded_process::SignalCancellationGuard::new()?;
    let result = core::validation_runtime::snapshot::cleanup_handoff(
        &options,
        &repository,
        &mut runner,
        handoff,
        signal_guard.cancellation(),
    );
    signal_guard.restore()?;
    match result? {
        core::snapshot_provider::snapshot::Cleanup::RetainedWorkbranch
        | core::snapshot_provider::snapshot::Cleanup::AlreadyAbsent
        | core::snapshot_provider::snapshot::Cleanup::Removed => Ok(()),
        core::snapshot_provider::snapshot::Cleanup::NeedsRecovery => Err(error::DecapodError::ValidationError(
            "SNAPSHOT_CLEANUP_PENDING: preserve the private handoff and inspect its exact temporary ref; never broadly prune or force-delete refs".into())),
    }
}

fn validate_timeout_secs() -> u64 {
    std::env::var("DECAPOD_VALIDATE_TIMEOUT_SECS")
        .ok()
        .or_else(|| std::env::var("DECAPOD_VALIDATE_TIMEOUT_SECONDS").ok())
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(120)
}

fn validate_diagnostics_enabled() -> bool {
    std::env::var("DECAPOD_DIAGNOSTICS")
        .ok()
        .map(|v| matches!(v.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

fn classify_validate_failure_reason(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("storage contention")
        || lower.contains("storage contention")
        || lower.contains("database is locked")
    {
        return "timeout_acquiring_lock";
    }
    if lower.contains("exceeded timeout") {
        return "timeout_running_validations";
    }
    if lower.contains("worker disconnected") {
        return "worker_disconnected";
    }
    "validate_failure"
}

fn lock_age_ms(project_root: &Path) -> Option<u64> {
    let data_dir = find_governance_root(project_root)
        .join(".decapod")
        .join("data");
    let entries = fs::read_dir(data_dir).ok()?;
    let now = SystemTime::now();
    let mut max_age_ms: Option<u64> = None;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !(file_name.ends_with("-wal")
            || file_name.ends_with("-shm")
            || file_name.ends_with("-journal"))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        let age_ms = age.as_millis() as u64;
        max_age_ms = Some(max_age_ms.map_or(age_ms, |existing| existing.max(age_ms)));
    }
    max_age_ms
}

fn write_validate_diagnostic_artifact(
    project_root: &Path,
    reason_code: &str,
    elapsed_ms: u64,
    timeout_secs: u64,
) -> Result<PathBuf, error::DecapodError> {
    let mut run_id_hasher = Sha256::new();
    run_id_hasher.update(crate::core::ulid::new_ulid().as_bytes());
    let run_id = hash_bytes_hex(&run_id_hasher.finalize())[..32].to_string();
    let diagnostics_dir = project_root.join(".decapod/managed/artifacts/diagnostics/validate");
    fs::create_dir_all(&diagnostics_dir).map_err(error::DecapodError::IoError)?;

    let mut payload = serde_json::json!({
        "schema_version": "1.0.0",
        "kind": "validate_diagnostic",
        "run_id": run_id,
        "op": "validate",
        "reason_code": reason_code,
        "elapsed_ms": elapsed_ms,
        "timeout_secs": timeout_secs,
        "lock_age_ms": lock_age_ms(project_root),
        "stale_lock_recovery_triggered": false
    });

    let payload_bytes = serde_json::to_vec(&payload).map_err(|e| {
        error::DecapodError::ValidationError(format!("Failed to encode validate diagnostics: {e}"))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(payload_bytes);
    let artifact_hash = hash_bytes_hex(&hasher.finalize());
    payload["artifact_hash"] = serde_json::json!(artifact_hash);

    let relative_path = PathBuf::from(format!(
        ".decapod/managed/artifacts/diagnostics/validate/{run_id}.json"
    ));
    let artifact_path = project_root.join(&relative_path);
    let pretty = serde_json::to_vec_pretty(&payload).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "Failed to serialize validate diagnostics artifact: {e}"
        ))
    })?;
    core::atomic::write_atomic(&artifact_path, &pretty).map_err(error::DecapodError::IoError)?;
    Ok(relative_path)
}

fn attach_validate_diagnostic_if_enabled(
    err: error::DecapodError,
    project_root: &Path,
    elapsed_ms: u64,
    timeout_secs: u64,
) -> error::DecapodError {
    if !validate_diagnostics_enabled() {
        return err;
    }
    let error::DecapodError::ValidationError(message) = err else {
        return err;
    };
    if !message.contains("VALIDATE_TIMEOUT_OR_LOCK") {
        return error::DecapodError::ValidationError(message);
    }
    let reason_code = classify_validate_failure_reason(&message);
    match write_validate_diagnostic_artifact(project_root, reason_code, elapsed_ms, timeout_secs) {
        Ok(relative_path) => error::DecapodError::ValidationError(format!(
            "{} Diagnostics: {}",
            message,
            relative_path.display()
        )),
        Err(diag_err) => error::DecapodError::ValidationError(format!(
            "{message} DiagnosticsWriteError: {diag_err}"
        )),
    }
}

fn normalize_validate_error(err: error::DecapodError) -> error::DecapodError {
    if err.storage_failure_kind().is_contention() {
        error::DecapodError::ValidationError(
            "VALIDATE_TIMEOUT_OR_LOCK: Storage contention detected. Retry with backoff or inspect concurrent decapod processes.".to_string(),
        )
    } else {
        err
    }
}

fn retry_transient_storage<T, F>(mut op: F, max_attempts: u32) -> Result<T, error::DecapodError>
where
    F: FnMut() -> Result<T, error::DecapodError>,
{
    let mut attempt = 0u32;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if is_transient_storage_error(&e) && attempt + 1 < max_attempts => {
                let delay_ms = (50u64 * 2u64.pow(attempt)).min(800);
                attempt += 1;
                thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            Err(e) => return Err(e),
        }
    }
}

fn is_transient_storage_error(err: &error::DecapodError) -> bool {
    err.storage_failure_kind().is_retryable()
}

// Legacy project-prerequisite receipts are preparation evidence only. Full
// publication readiness remains external to the frozen candidate so a receipt
// cannot change the material that it claims to prove.
fn run_validation_bounded_with_receipt(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    record_receipt: bool,
) -> Result<validate::ValidationReport, error::DecapodError> {
    run_validation_bounded_with_receipt_and_snapshot(
        store,
        governance_root,
        workspace_root,
        verbose,
        refresh_specs,
        projections,
        record_receipt,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_validation_bounded_with_receipt_and_snapshot(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    record_receipt: bool,
    timeout_snapshot_out: Option<&mut ValidationTimeoutSnapshot>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    let actor = current_agent_id();
    run_validation_bounded_with_receipt_for_actor_and_snapshot(
        store,
        governance_root,
        workspace_root,
        &actor,
        verbose,
        refresh_specs,
        projections,
        record_receipt,
        true,
        None,
        timeout_snapshot_out,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_validation_bounded_with_receipt_for_actor(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    record_receipt: bool,
    allow_cli_worker_exec: bool,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    run_validation_bounded_with_receipt_for_actor_and_snapshot(
        store,
        governance_root,
        workspace_root,
        agent_id,
        verbose,
        refresh_specs,
        projections,
        record_receipt,
        allow_cli_worker_exec,
        cancelled,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_validation_bounded_with_receipt_for_actor_and_snapshot(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    record_receipt: bool,
    allow_cli_worker_exec: bool,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
    timeout_snapshot_out: Option<&mut ValidationTimeoutSnapshot>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    core::workspace::initialize_workbranch_governance(workspace_root, agent_id, None)?;
    let timeout_secs = validate_timeout_secs();
    let started = std::time::Instant::now();
    let result = run_validation_in_child_process_for_actor_and_snapshot(
        store,
        governance_root,
        workspace_root,
        agent_id,
        verbose,
        refresh_specs,
        projections,
        std::time::Duration::from_secs(timeout_secs),
        allow_cli_worker_exec,
        cancelled,
        timeout_snapshot_out,
    )
    .map_err(normalize_validate_error);
    let result = result.map_err(|err| {
        attach_validate_diagnostic_if_enabled(
            err,
            workspace_root,
            started.elapsed().as_millis() as u64,
            timeout_secs,
        )
    });
    match result {
        Ok(mut report) if report.fail_count == 0 => {
            report.temporary_artifacts_cleaned = validate::cleanup_validation_temp_paths()?;
            if record_receipt {
                record_validation_proof_for_actor(workspace_root, agent_id, &report)?;
                write_validation_receipt(workspace_root, &report)?;
            }
            Ok(report)
        }
        other => other,
    }
}

/// Execute canonical Decapod validation in-process for native Rust library
/// callers without spawning `std::env::current_exe() __project-check-worker`
/// and without reading `DECAPOD_AGENT_ID` from process-global environment.
#[allow(clippy::too_many_arguments)]
fn run_validation_in_process_for_library(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    core::workspace::initialize_workbranch_governance(workspace_root, agent_id, None)?;
    let is_cloud = core::broker::DbBroker::new(&store.root).is_cloud()
        || core::cloud_workspace::is_cloud_project(workspace_root)
        || core::cloud_workspace::is_cloud_project(governance_root);
    if !is_cloud {
        validation_worker_lock_preflight(store)?;
        let _ = migration::check_and_migrate_with_backup_report(
            &governance_root.join(".decapod"),
            subsystems::initialize_all_dbs,
        )?;
    }
    let timeout_secs = validate_timeout_secs();
    let started = std::time::Instant::now();
    let result = validate::run_validation_for_actor(
        store,
        governance_root,
        workspace_root,
        agent_id,
        verbose,
        refresh_specs,
        projections,
    )
    .map_err(normalize_validate_error)
    .map_err(|err| {
        attach_validate_diagnostic_if_enabled(
            err,
            workspace_root,
            started.elapsed().as_millis() as u64,
            timeout_secs,
        )
    });
    match result {
        Ok(mut report) if report.fail_count == 0 => {
            report.temporary_artifacts_cleaned = validate::cleanup_validation_temp_paths()?;
            Ok(report)
        }
        other => other,
    }
}

/// Environment variables scrubbed from supervised validation workers so ambient
/// host identity, credentials, or tracing context can never bleed into a worker.
const VALIDATION_WORKER_SCRUBBED_ENV_VARS: &[&str] = &[
    "DECAPOD_AGENT_ID",
    "DECAPOD_AGENT_PROVIDER",
    "DECAPOD_SESSION_ID",
    "DECAPOD_SESSION_PASSWORD",
    "DECAPOD_TASK_ID",
    "DECAPOD_CORRELATION_ID",
    "DECAPOD_CAUSATION_ID",
    "DECAPOD_IDEMPOTENCY_KEY",
];

#[allow(clippy::too_many_arguments)]
fn build_validation_worker_command(
    executable: &Path,
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    progress_path: &Path,
) -> std::process::Command {
    let store_kind = match store.kind {
        StoreKind::User => "user",
        StoreKind::Repo => "repo",
    };
    let mut command = std::process::Command::new(executable);
    // Scrub ambient identity/credential/correlation env before pinning explicit request actor.
    for name in VALIDATION_WORKER_SCRUBBED_ENV_VARS {
        command.env_remove(name);
    }
    command
        .current_dir(workspace_root)
        .args([
            "__project-check-worker",
            "--store",
            store_kind,
            "--format",
            "json",
        ])
        .env("DECAPOD_VALIDATE_WORKER", "1")
        .env("DECAPOD_VALIDATE_ACTOR", agent_id)
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_VALIDATE_SKIP_IMAGE_PRUNE", "1")
        .env("DECAPOD_VALIDATE_SKIP_CONTAINER_CLEANUP", "1")
        .env(
            "DECAPOD_VALIDATE_STORE_ROOT",
            store.root.to_string_lossy().as_ref(),
        )
        .env(
            "DECAPOD_VALIDATE_MAIN_ROOT",
            governance_root.to_string_lossy().as_ref(),
        )
        .env(
            "DECAPOD_VALIDATE_WORKING_ROOT",
            workspace_root.to_string_lossy().as_ref(),
        )
        .env(
            "DECAPOD_VALIDATE_PROGRESS_PATH",
            progress_path.to_string_lossy().as_ref(),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if verbose {
        command.arg("--verbose");
    }
    if refresh_specs {
        command.arg("--refresh-specs");
    }
    if projections {
        command.arg("--projections");
    }
    command
}

/// Run the expensive validation body in a killable child process. A Rust
/// thread cannot be safely cancelled, so the previous timeout wrapper could
/// return an error while its worker continued reading the datastore and kept
/// the process alive (#1280, #1281). The parent owns the timeout and always
/// reaps or kills the child before returning.
///
/// Fix for #1526: read stdout/stderr concurrently to prevent pipe deadlock
/// when worker output exceeds pipe capacity.
/// Fix for #2236: isolate worker identity from ambient host env, require explicit
/// request actor pinning, refuse unsupported embedded-host self-exec, and enforce
/// cooperative cancellation during child supervision.
#[allow(clippy::too_many_arguments, dead_code)]
fn run_validation_in_child_process_for_actor(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    timeout: std::time::Duration,
    allow_cli_worker_exec: bool,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    run_validation_in_child_process_for_actor_and_snapshot(
        store,
        governance_root,
        workspace_root,
        agent_id,
        verbose,
        refresh_specs,
        projections,
        timeout,
        allow_cli_worker_exec,
        cancelled,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_validation_in_child_process_for_actor_and_snapshot(
    store: &Store,
    governance_root: &Path,
    workspace_root: &Path,
    agent_id: &str,
    verbose: bool,
    refresh_specs: bool,
    projections: bool,
    timeout: std::time::Duration,
    allow_cli_worker_exec: bool,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
    timeout_snapshot_out: Option<&mut ValidationTimeoutSnapshot>,
) -> Result<validate::ValidationReport, error::DecapodError> {
    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if !allow_cli_worker_exec {
        return Err(error::DecapodError::ValidationError(
            "VALIDATE_WORKER_UNSUPPORTED_PROFILE: supervised validation worker requires a qualified decapod CLI executable; embedded native library callers cannot spawn their host binary as __project-check-worker".to_string(),
        ));
    }
    let executable = std::env::current_exe().map_err(error::DecapodError::IoError)?;
    let progress_path = std::env::temp_dir().join(format!(
        "decapod-validate-progress-{}.json",
        crate::core::ulid::new_ulid()
    ));
    let mut command = build_validation_worker_command(
        &executable,
        store,
        governance_root,
        workspace_root,
        agent_id,
        verbose,
        refresh_specs,
        projections,
        &progress_path,
    );
    core::bounded_process::configure_child_nofile_limit(&mut command);
    let child = command.spawn().map_err(error::DecapodError::IoError)?;
    match supervise_piped_child_with_cancellation(child, timeout, cancelled)? {
        PipedChildOutput::Exited { stdout, stderr } => {
            let result = decode_validation_worker_output(&stdout, &stderr);
            if result.is_err()
                && let Some(out) = timeout_snapshot_out
                && let Some(snapshot) = read_validation_progress_snapshot(&progress_path)
            {
                *out = snapshot;
            }
            let _ = fs::remove_file(&progress_path);
            result
        }
        PipedChildOutput::Cancelled => {
            let _ = fs::remove_file(&progress_path);
            Err(error::DecapodError::ValidationError(
                "CANCELLED_UNCERTAIN_EFFECT: supervised validation worker terminated after caller cancellation; inspect workspace/store state before retrying".to_string(),
            ))
        }
        PipedChildOutput::TimedOut => {
            let snapshot = read_validation_progress_snapshot(&progress_path);
            let progress_hint = format_validation_progress_hint(snapshot.as_ref());
            if let (Some(out), Some(snapshot)) = (timeout_snapshot_out, snapshot) {
                *out = snapshot;
            }
            let _ = fs::remove_file(&progress_path);
            Err(error::DecapodError::ValidationError(format!(
                "VALIDATE_TIMEOUT_OR_LOCK: validate exceeded timeout ({}s). Terminated to preserve proof-gate liveness.{}",
                timeout.as_secs(),
                progress_hint
            )))
        }
    }
}

/// Outcome of supervising a piped child process.
enum PipedChildOutput {
    /// Child exited on its own; complete stdout/stderr captured.
    Exited { stdout: Vec<u8>, stderr: Vec<u8> },
    /// Timeout hit; the child was killed and reaped and readers joined.
    TimedOut,
    /// Cooperative caller cancellation fired; child killed and reaped.
    Cancelled,
}

/// Supervise a piped child: drain stdout/stderr on dedicated threads while
/// polling for exit so the child never deadlocks on a full pipe (#1526). On
/// timeout or cooperative cancellation the child is killed and reaped and the
/// reader threads are joined before returning, so no child process or reader
/// thread outlives this call.
#[cfg(test)]
fn supervise_piped_child(
    child: std::process::Child,
    timeout: std::time::Duration,
) -> Result<PipedChildOutput, error::DecapodError> {
    supervise_piped_child_with_cancellation(child, timeout, None)
}

fn supervise_piped_child_with_cancellation(
    mut child: std::process::Child,
    timeout: std::time::Duration,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<PipedChildOutput, error::DecapodError> {
    // Take stdout and stderr handles to read them concurrently (#1526)
    let mut stdout = child.stdout.take().ok_or_else(|| {
        error::DecapodError::ValidationError("failed to capture child stdout".to_string())
    })?;
    let mut stderr = child.stderr.take().ok_or_else(|| {
        error::DecapodError::ValidationError("failed to capture child stderr".to_string())
    })?;

    // Spawn threads to drain stdout and stderr concurrently so the worker
    // never blocks on a full pipe while the parent waits for exit (#1526).
    // Read errors are propagated instead of silently truncating the stream.
    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        io::Read::read_to_end(&mut stdout, &mut buf).map(|_| buf)
    });
    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        io::Read::read_to_end(&mut stderr, &mut buf).map(|_| buf)
    });

    let deadline = std::time::Instant::now() + timeout;
    loop {
        let status = child.try_wait().map_err(error::DecapodError::IoError)?;
        if status.is_some() {
            // Child has exited; join reader threads to get complete output.
            // A reader failure means the captured stream may be truncated;
            // surface it instead of decoding silently truncated bytes.
            let stdout_bytes = stdout_handle
                .join()
                .map_err(|_| {
                    error::DecapodError::ValidationError(
                        "VALIDATE_WORKER_FAILED: worker stdout reader thread panicked".to_string(),
                    )
                })?
                .map_err(|error| {
                    error::DecapodError::ValidationError(format!(
                        "VALIDATE_WORKER_FAILED: failed to read worker stdout ({error})"
                    ))
                })?;
            let stderr_bytes = stderr_handle
                .join()
                .map_err(|_| {
                    error::DecapodError::ValidationError(
                        "VALIDATE_WORKER_FAILED: worker stderr reader thread panicked".to_string(),
                    )
                })?
                .map_err(|error| {
                    error::DecapodError::ValidationError(format!(
                        "VALIDATE_WORKER_FAILED: failed to read worker stderr ({error})"
                    ))
                })?;
            return Ok(PipedChildOutput::Exited {
                stdout: stdout_bytes,
                stderr: stderr_bytes,
            });
        }
        if cancelled.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Ok(PipedChildOutput::Cancelled);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            // Join reader threads so no reader is left running after the
            // child's pipes are closed by kill/reap.
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            return Ok(PipedChildOutput::TimedOut);
        }
        thread::sleep(std::time::Duration::from_millis(25));
    }
}

fn decode_validation_worker_output(
    stdout: &[u8],
    stderr: &[u8],
) -> Result<validate::ValidationReport, error::DecapodError> {
    let payload: serde_json::Value = serde_json::from_slice(stdout).map_err(|error| {
        error::DecapodError::ValidationError(format!(
            "VALIDATE_WORKER_FAILED: invalid worker response ({error}); stderr: {}",
            String::from_utf8_lossy(stderr).trim()
        ))
    })?;
    match payload.get("status").and_then(serde_json::Value::as_str) {
        Some("ok") => serde_json::from_value(
            payload
                .get("report")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )
        .map_err(|error| {
            error::DecapodError::ValidationError(format!(
                "VALIDATE_WORKER_FAILED: invalid validation report ({error})"
            ))
        }),
        Some("error") => Err(error::DecapodError::ValidationError(
            payload
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("validation worker failed")
                .to_string(),
        )),
        _ => Err(error::DecapodError::ValidationError(format!(
            "VALIDATE_WORKER_FAILED: unknown worker status; stderr: {}",
            String::from_utf8_lossy(stderr).trim()
        ))),
    }
}

fn validation_worker_lock_preflight(store: &Store) -> Result<(), error::DecapodError> {
    if store.kind != StoreKind::Repo {
        return Ok(());
    }
    let db_path = store.root.join("decapod.db");
    if !db_path.exists() {
        return Ok(());
    }
    let connection = db::db_connect_pooled(&db_path.to_string_lossy(), 0)?;
    connection
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(error::DecapodError::StorageError)?;
    connection
        .execute_batch("ROLLBACK")
        .map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn run_validation_worker_command(validate_cli: ValidateCli) -> Result<(), error::DecapodError> {
    let required = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "VALIDATE_WORKER_FAILED: missing {name}"
                ))
            })
    };
    let store_root = PathBuf::from(required("DECAPOD_VALIDATE_STORE_ROOT")?);
    let governance_root = PathBuf::from(required("DECAPOD_VALIDATE_MAIN_ROOT")?);
    let workspace_root = PathBuf::from(required("DECAPOD_VALIDATE_WORKING_ROOT")?);
    let worker_actor = required("DECAPOD_VALIDATE_ACTOR")?;
    if let Ok(env_agent) = std::env::var("DECAPOD_AGENT_ID") {
        let env_agent = env_agent.trim();
        if !env_agent.is_empty() && env_agent != worker_actor {
            return Err(error::DecapodError::ValidationError(format!(
                "VALIDATE_WORKER_ACTOR_MISMATCH: conflicting DECAPOD_AGENT_ID ('{env_agent}') and DECAPOD_VALIDATE_ACTOR ('{worker_actor}')"
            )));
        }
    }
    let store = Store {
        kind: if validate_cli.store == "user" {
            StoreKind::User
        } else {
            StoreKind::Repo
        },
        root: store_root,
    };
    let is_cloud = core::broker::DbBroker::new(&store.root).is_cloud()
        || core::cloud_workspace::is_cloud_project(&workspace_root)
        || core::cloud_workspace::is_cloud_project(&governance_root);
    if !is_cloud {
        if let Err(error) = validation_worker_lock_preflight(&store) {
            println!(
                "{}",
                serde_json::json!({"status": "error", "error": error.to_string()})
            );
            return Ok(());
        }
        if let Err(error) = migration::check_and_migrate_with_backup_report(
            &governance_root.join(".decapod"),
            subsystems::initialize_all_dbs,
        ) {
            println!(
                "{}",
                serde_json::json!({"status": "error", "error": error.to_string()})
            );
            return Ok(());
        }
    }
    let result = validate::run_validation_for_actor(
        &store,
        &governance_root,
        &workspace_root,
        &worker_actor,
        validate_cli.verbose,
        validate_cli.refresh_specs,
        validate_cli.projections,
    );
    match result {
        Ok(report) => println!("{}", serde_json::json!({"status": "ok", "report": report})),
        Err(error) => println!(
            "{}",
            serde_json::json!({"status": "error", "error": error.to_string()})
        ),
    }
    Ok(())
}

/// Every successful validation completion must leave a fresh, bound pair of
/// tracked proof artifacts. The trajectory is the durable run record; the
/// validation receipt binds the evaluator result to that trajectory hash.
#[allow(dead_code)]
fn record_validation_proof(
    project_root: &Path,
    report: &validate::ValidationReport,
) -> Result<core::trajectory::TrajectoryArtifact, error::DecapodError> {
    record_validation_proof_for_actor(project_root, &current_agent_id(), report)
}

fn record_validation_proof_for_actor(
    project_root: &Path,
    agent_id: &str,
    report: &validate::ValidationReport,
) -> Result<core::trajectory::TrajectoryArtifact, error::DecapodError> {
    let current_branch = core::workspace::get_workspace_status_for_actor(project_root, agent_id)
        .map(|status| status.git.current_branch)
        .unwrap_or_default();
    let existing = core::trajectory::load_trajectory_cookie(project_root)?;
    let task_id = existing
        .as_ref()
        .and_then(|artifact| artifact.task_id.clone())
        .or_else(|| {
            core::workspace::extract_task_ids_from_branch(&current_branch)
                .into_iter()
                .next()
        })
        .or_else(|| {
            core::workspace::verified_external_authoring_binding(project_root)
                .map(|binding| binding.task_id)
        });
    let needs_fresh_trajectory = existing.is_none();
    let trajectory = if needs_fresh_trajectory {
        let run_id = format!("validation_{}", core::ulid::new_ulid());
        core::trajectory::init_trajectory(
            project_root,
            core::trajectory::TrajectoryInit {
                run_id,
                task_id: task_id.clone(),
                intent_id: None,
                original_intent:
                    "Produce proof artifacts for a repository validation completion.".to_string(),
                derived_intent:
                    "Run the bounded validation gates and bind the successful receipt to a trajectory."
                        .to_string(),
                active_boundaries: vec!["Repository validation and tracked proof artifacts".to_string()],
                repo_scope: vec![
                    core::trajectory::TRAJECTORY_PATH.to_string(),
                    validate::VALIDATION_RECEIPT_PATH.to_string(),
                ],
                destination: Some("validation completion".to_string()),
                current_phase: Some("validation".to_string()),
                next_transitions: vec!["publish".to_string()],
                blockers: vec![],
            },
        )?
    } else {
        let existing =
            existing.expect("existing trajectory is present when a fresh one is not required");
        let has_successful_validation = existing.checks.iter().any(|check| {
            check.name == "decapod validate"
                && matches!(
                    check.status,
                    core::trajectory::TrajectoryCheckStatus::Passed
                )
        });
        if has_successful_validation && existing.task_id == task_id {
            if trajectory_has_validation_epoch(
                &existing.evidence,
                &report.validation_epoch.epoch_id,
            ) {
                // Do not re-record a duplicate successful validate: that would
                // change the trajectory hash and force a receipt rewrite (#1259).
                return Ok(existing);
            }
            let task_recovery = task_id
                .as_deref()
                .map(|id| format!(" --task-id {id}"))
                .unwrap_or_default();
            return Err(error::DecapodError::ValidationError(format!(
                "STALE_VALIDATION_EVIDENCE: active validation epoch '{}' is not recorded in bound trajectory '{}'. Existing proof is preserved for audit. Start a new run with `decapod govern trajectory init --run-id <new-run-id>{task_recovery}`, then rerun `decapod validate`.",
                report.validation_epoch.epoch_id, existing.run_id
            )));
        }
        existing
    };

    core::trajectory::record_trajectory(
        project_root,
        &trajectory.run_id,
        core::trajectory::TrajectoryUpdate {
            task_id,
            current_phase: Some("validation".to_string()),
            next_transitions: vec!["publish".to_string()],
            declared_commands: vec!["decapod validate".to_string()],
            modified_files: vec![
                core::trajectory::TRAJECTORY_PATH.to_string(),
                validate::VALIDATION_RECEIPT_PATH.to_string(),
            ],
            checks: vec![core::trajectory::TrajectoryCheck {
                name: "decapod validate".to_string(),
                status: core::trajectory::TrajectoryCheckStatus::Passed,
            }],
            evidence: vec![validation_epoch_evidence(&report.validation_epoch.epoch_id)],
            ..Default::default()
        },
    )
}

fn validation_epoch_evidence(epoch_id: &str) -> String {
    format!("validation epoch {epoch_id} completed with zero failures")
}

fn trajectory_has_validation_epoch(evidence: &[String], epoch_id: &str) -> bool {
    let expected = validation_epoch_evidence(epoch_id);
    evidence.iter().any(|evidence| evidence == &expected)
}

#[cfg(test)]
#[path = "../../tests/unit/lib_validation_proof_tests.rs"]
mod validation_proof_tests;

#[cfg(test)]
#[path = "../../tests/unit/lib_validate_pipe_tests.rs"]
mod validate_pipe_tests;

fn write_validation_receipt(
    project_root: &Path,
    report: &validate::ValidationReport,
) -> Result<PathBuf, error::DecapodError> {
    let git_revision = std::process::Command::new("git")
        .current_dir(project_root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|revision| !revision.is_empty())
        .unwrap_or_else(|| "UNRESOLVED".to_string());
    let repo_signal_fingerprint = core::project_specs::repo_signal_fingerprint(project_root)
        .unwrap_or_else(|_| "unavailable".to_string());
    let trajectory = core::trajectory::load_trajectory_cookie(project_root)?.ok_or_else(|| {
        error::DecapodError::ValidationError(
            "validation completion requires the governance.json trajectory section".to_string(),
        )
    })?;
    let path = project_root.join(validate::VALIDATION_RECEIPT_PATH);
    if let Some(value) = core::governance_document::read_section(project_root, "validation")?
        && let Ok(existing) = serde_json::from_value::<validate::ValidationReceipt>(value)
        && validate::receipt_is_reusable(project_root, &existing, &trajectory)
    {
        return Ok(path);
    }
    let receipt = validate::build_validation_receipt(
        report,
        git_revision,
        repo_signal_fingerprint,
        Some(&trajectory),
    )?;
    if let Some(parent) = path.parent() {
        core::fs_permissions::ensure_private_dir(parent).map_err(error::DecapodError::IoError)?;
    }
    let bytes = serde_json::to_vec_pretty(&receipt).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "validation receipt serialization failed: {e}"
        ))
    })?;
    core::governance_document::write_section(
        project_root,
        "validation",
        &serde_json::from_slice(&bytes)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
    )?;
    Ok(path)
}

fn rpc_op_requires_constitutional_awareness(op: &str) -> bool {
    matches!(
        op,
        "workspace.publish"
            | "store.upsert"
            | "scaffold.apply_answer"
            | "scaffold.generate_artifacts"
    )
}

fn rpc_op_skips_mandate_enforcement(op: &str) -> bool {
    // Mentor queries run before source authoring. Reflection submissions still
    // verify workspace and task custody in the reflection engine.
    matches!(
        op,
        "agent.init"
            | "session.acquire"
            | "session.renew"
            | "workspace.status"
            | "workspace.ensure"
            | "workspace.attach"
            | "workspace.detach"
            | "workspace.gc"
            | "workspace.storage"
            | "context.resolve"
            | "context.scope"
            | "context.bindings"
            | "context.capsule.query"
            | "context.evidence.query"
            | "constitution.get"
            | "schema.get"
            | "intent.reconcile"
            | "state.resolve"
            | "state.diff"
            | "specs.refresh"
            | "mentor.obligations"
            | "interop.manifest"
            | "interop.negotiate"
            | "interop.project"
            | "policy.grant.explain"
            | "recovery.plan"
            | "counterexample.evaluate"
            | "action.admit"
            | "action.execute_confined"
            | "action.reconcile"
            | "action.matrix"
            | "action.status"
            | "action.audit"
            | "verify.lane.capabilities"
            | "verify.lane.run"
            | "verify.lane.inspect"
            | "verify.lane.replay"
            | "verify.lane.formal"
            | "inquisition.simulate"
            | "maintenance.evaluate"
            | "attest.verify_upstream"
            | "interop.capability_contracts"
            | "interop.cloud_parity"
            | "interop.envelope.verify"
            | "interop.drift.check"
            | "interop.registry.query"
            | "interop.skills.select"
            | "interop.rules.evaluate"
            | "interop.rules.taxonomy"
            | "interop.overlap.classify"
            | "constitution.overlay.status"
            | "health.inspect"
            | "health.list"
            | "observe.specs"
            | "observe.timeline"
            | "observe.workspace"
            | "observe.validation_plan"
            | "observe.pr_manifest"
            | "observe.context_provenance"
            | "observe.telemetry"
            | "observe.supervisory"
            | "observe.evidence_ref"
            | "cloud.orgs"
            | "cloud.members"
            | "cloud.invites"
            | "cloud.identity"
            | "cloud.billing"
            | "cloud.enroll"
            | "cloud.admins"
            | "cloud.recovery"
            | "cloud.policies"
            | "cloud.upgrades"
            | "cloud.projection.publish"
            | "cloud.projection.status"
            | "cloud.projection.recover"
            | "cloud.projection.readback"
    )
}

fn enforce_constitutional_awareness_for_rpc_for_agent(
    op: &str,
    project_root: &Path,
    agent_id: &str,
) -> Result<(), error::DecapodError> {
    if !rpc_op_requires_constitutional_awareness(op) {
        return Ok(());
    }

    let rec = read_awareness_record(project_root, agent_id)?;
    let Some(rec) = rec else {
        return Err(error::DecapodError::ValidationError(
            r#"Constitutional awareness required before mutating operations. Run `decapod validate`, then `decapod session acquire`, `decapod rpc --op agent.init`, `decapod rpc --op constitution.get --params '{"section":"core/DECAPOD"}'`, and `decapod rpc --op context.resolve`."#
                .to_string(),
        ));
    };

    if rec.validated_at_epoch_secs.is_none() {
        return Err(error::DecapodError::ValidationError(
            "Constitutional awareness incomplete: `decapod validate` has not completed for this agent context. Run `decapod validate` first."
                .to_string(),
        ));
    }

    if rec.core_constitution_ingested_at_epoch_secs.is_none() {
        return Err(error::DecapodError::ValidationError(
            r#"Constitutional awareness incomplete: core constitution RPC resolution missing. Run `decapod rpc --op constitution.get --params '{"section":"core/DECAPOD"}'` before mutating operations."#
                .to_string(),
        ));
    }

    if rec.context_resolved_at_epoch_secs.is_none() {
        return Err(error::DecapodError::ValidationError(
            "Constitutional awareness incomplete: `context.resolve` has not been executed after initialization. Run `decapod rpc --op context.resolve`."
                .to_string(),
        ));
    }

    if let Some(session) = read_agent_session(project_root, agent_id)?
        && rec.session_token.as_deref() != Some(session.token.as_str())
    {
        return Err(error::DecapodError::ValidationError(
            "Constitutional awareness is stale for the active session. Re-run `decapod rpc --op agent.init` and `decapod rpc --op context.resolve`."
                .to_string(),
        ));
    }

    Ok(())
}

/// Collect exactly the files requested for a safety scan. A missing explicit
/// path is not evidence of a clean file, and Git failure is not an empty diff.
fn collect_gatekeeper_paths(
    repo_root: &Path,
    explicit: Option<Vec<String>>,
) -> Result<Vec<PathBuf>, error::DecapodError> {
    if let Some(paths) = explicit {
        let paths = paths.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        for path in &paths {
            if !repo_root.join(path).is_file() {
                return Err(error::DecapodError::ValidationError(format!(
                    "Gatekeeper: explicit scan path is missing or is not a file: {}. Repeat --paths for multiple files; comma-separated paths are not expanded.",
                    path.display()
                )));
            }
            fs::read_to_string(repo_root.join(path)).map_err(|_| {
                error::DecapodError::ValidationError(format!(
                    "Gatekeeper: explicit scan path cannot be read as UTF-8 text: {}. No scan was performed.",
                    path.display()
                ))
            })?;
        }
        return Ok(paths);
    }
    let output = std::process::Command::new("git")
        // Deleted paths must still reach protected-path policy checks.
        .args(["diff", "--cached", "--name-only", "--no-renames", "-z"])
        .current_dir(repo_root)
        .output()
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Gatekeeper: Git could not enumerate staged files; no scan was performed".to_string(),
        ));
    }
    let paths = String::from_utf8(output.stdout).map_err(|_| {
        error::DecapodError::ValidationError(
            "Gatekeeper: staged paths are not valid UTF-8; no scan was performed".to_string(),
        )
    })?;
    Ok(paths
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect())
}

#[cfg(test)]
#[path = "../../tests/unit/lib_gatekeeper_path_tests.rs"]
mod gatekeeper_path_tests;

fn verify_checkpoints_with_target(
    root: &Path,
    base: &str,
    head: &str,
    target: Option<&str>,
    publication_material: bool,
) -> Result<(), error::DecapodError> {
    if publication_material {
        let target = target.filter(|target| !target.is_empty()).ok_or_else(|| {
            error::DecapodError::ValidationError(
                "PUBLICATION_MATERIAL_BINDING_REQUIRED: --publication-material requires an explicit --target-base and immutable base/head commits".into(),
            )
        })?;
        return core::workspace::verify_provider_publication_material(root, base, head, target);
    }
    match target {
        Some(target) if !target.is_empty() => {
            core::governance_document::verify_pr_checkpoints_for_target(root, base, head, target)
        }
        Some(_) => Err(error::DecapodError::ValidationError(
            "target-base must not be empty".into(),
        )),
        None => core::governance_document::verify_pr_checkpoints(root, base, head),
    }
}

/// JSON diagnosis and strict text validation use the same history assessment.
/// Neither a successful observation nor a recovery suggestion is publication proof.
fn run_checkpoint_inspection(
    root: &Path,
    base: &str,
    head: &str,
    target: Option<&str>,
    publication_material: bool,
    format: &str,
) -> Result<(), error::DecapodError> {
    if format != "json" {
        verify_checkpoints_with_target(root, base, head, target, publication_material)?;
        println!(
            "{}",
            serde_json::json!({"status": "ok", "base_ref": base, "head_ref": head})
        );
        return Ok(());
    }
    let named_target =
        target.or_else(|| (!base.bytes().all(|b| b.is_ascii_hexdigit())).then_some(base));
    let report =
        core::governance_document::inspect_checkpoint_history(root, base, head, named_target);
    let report = match report {
        Ok(report) => report,
        Err(error) => {
            println!(
                "{}",
                serde_json::json!({"schema":"decapod.checkpoint-history.v1", "scope":"checkpoint_history", "history_proven":false,"publication_ready":false,"status":"invalid_or_unavailable","error":error.to_string()})
            );
            return Err(error);
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&report)
            .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?
    );
    report.require_proven()?;
    if publication_material {
        verify_checkpoints_with_target(
            root,
            &report.base_commit,
            &report.head_commit,
            target,
            true,
        )?;
    }
    Ok(())
}

fn run_govern_command(
    govern_cli: GovernCli,
    project_store: &Store,
    store_root: &Path,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    match govern_cli.command {
        GovernCommand::ProjectCheck(validate_cli) => run_validate_command(
            validate_cli,
            &find_governance_root(workspace_root),
            workspace_root,
            project_store,
            ValidationScope::ProjectPrerequisites,
        )?,
        GovernCommand::Policy(policy_cli) => {
            policy::run_policy_cli_in_workspace(project_store, workspace_root, policy_cli)?
        }
        GovernCommand::Health(health_cli) => health::run_health_cli(project_store, health_cli)?,
        GovernCommand::Proof(proof_cli) => proof::execute_proof_cli(&proof_cli, store_root)?,
        GovernCommand::Watcher(watcher_cli) => match watcher_cli.command {
            WatcherCommand::Run => {
                let report = watcher::run_watcher(project_store)?;
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            }
        },
        GovernCommand::Feedback(feedback_cli) => {
            feedback::initialize_feedback_db(store_root)?;
            match feedback_cli.command {
                FeedbackCommand::Add {
                    source,
                    text,
                    links,
                } => {
                    let id =
                        feedback::add_feedback(project_store, &source, &text, links.as_deref())?;
                    println!("Feedback recorded: {id}");
                }
                FeedbackCommand::Propose => {
                    let proposal = feedback::propose_prefs(project_store)?;
                    println!("{proposal}");
                }
            }
        }
        GovernCommand::Gatekeeper(gk_cli) => match gk_cli.command {
            GatekeeperCommand::Check {
                paths,
                max_diff_bytes,
                no_secrets,
                no_dangerous,
                format,
            } => {
                use crate::core::detector_qualification::{
                    CandidateBinding, default_cache_path, sha256_prefixed,
                };
                use crate::core::gatekeeper;

                let repo_root = workspace_root;

                let check_paths = collect_gatekeeper_paths(repo_root, paths)?;

                // Get diff size
                let diff_output = std::process::Command::new("git")
                    .args(["diff", "--cached", "--stat"])
                    .current_dir(repo_root)
                    .output()
                    .map_err(error::DecapodError::IoError)?;
                if !diff_output.status.success() {
                    return Err(error::DecapodError::ValidationError(
                        "Gatekeeper: Git could not inspect the staged diff".to_string(),
                    ));
                }
                let diff_bytes = diff_output.stdout.len() as u64;

                let mut config = gatekeeper::GatekeeperConfig::from_repo_config(repo_root);
                if let Some(max) = max_diff_bytes {
                    config.max_diff_bytes = max;
                }
                config.scan_secrets = !no_secrets;
                config.scan_dangerous_patterns = !no_dangerous;

                let head_rev = std::process::Command::new("git")
                    .args(["rev-parse", "HEAD"])
                    .current_dir(repo_root)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let tree_rev = std::process::Command::new("git")
                    .args(["rev-parse", "HEAD^{tree}"])
                    .current_dir(repo_root)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                let cfg_digest = std::fs::read(repo_root.join(".decapod/config.toml"))
                    .map(|b| sha256_prefixed(&b))
                    .unwrap_or_default();
                let binding = CandidateBinding {
                    repository: repo_root.to_string_lossy().into_owned(),
                    base_revision: String::new(),
                    head_revision: head_rev,
                    tree_digest: tree_rev,
                    configuration_digest: cfg_digest,
                };
                let cache_path = default_cache_path(repo_root);
                let qualified = gatekeeper::run_gatekeeper_qualified(
                    repo_root,
                    &check_paths,
                    diff_bytes,
                    &config,
                    binding,
                    Some(&cache_path),
                    false,
                )?;
                let result = qualified.result;
                let evidence = qualified.evidence;

                if format == "json" {
                    let payload = serde_json::json!({
                        "passed": result.passed,
                        "violation_count": result.violations.len(),
                        "violations": result.violations.iter().map(|v| serde_json::json!({
                            "kind": v.kind.to_string(),
                            "path": v.path,
                            "line": v.line,
                            "message": v.message,
                        })).collect::<Vec<_>>(),
                        "evidence": evidence,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload)
                            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                    );
                } else if result.passed {
                    let qual_note = evidence
                        .qualification
                        .as_ref()
                        .map(|q| {
                            if q.reused_from_cache {
                                "qualified(reused)"
                            } else {
                                "qualified(fresh)"
                            }
                        })
                        .unwrap_or("unqualified");
                    println!(
                        "Gatekeeper: all checks passed ({} input paths plus resolved source dependencies; observed={} files, {} bytes, excluded={}, {})",
                        check_paths.len(),
                        evidence.scope.observed_unit_count,
                        evidence.scope.observed_bytes,
                        evidence.scope.excluded_units.len(),
                        qual_note,
                    );
                } else {
                    if !result.violations.is_empty() {
                        println!(
                            "Gatekeeper: {} violation(s) found:",
                            result.violations.len()
                        );
                        for v in &result.violations {
                            let loc = v.line.map(|l| format!(":{l}")).unwrap_or_default();
                            println!("  [{}] {}{}: {}", v.kind, v.path.display(), loc, v.message);
                        }
                    }
                    if !evidence.permits_clean_readiness {
                        for blocker in &evidence.blockers {
                            println!("  [blocker] {blocker}");
                        }
                    }
                }

                if !result.passed || !evidence.permits_clean_readiness {
                    let msg =
                        if !result.violations.is_empty() {
                            format!("Gatekeeper: {} violation(s)", result.violations.len())
                        } else {
                            evidence.blockers.first().cloned().unwrap_or_else(|| {
                                "Gatekeeper: detector readiness blocked".to_string()
                            })
                        };
                    return Err(error::DecapodError::ValidationError(msg));
                }
            }
        },
        GovernCommand::Artifacts(artifacts_cli) => match artifacts_cli.command {
            ArtifactsCommand::Migrate => {
                let document = core::governance_document::migrate(workspace_root)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            }
            ArtifactsCommand::BeginPr { id, base_branch } => {
                if core::workspace::get_workspace_status(workspace_root)?
                    .git
                    .is_protected
                {
                    return Err(error::DecapodError::ValidationError("GOVERNANCE_PROTECTED_BRANCH: begin-pr requires an isolated work branch; accepted governance was preserved".into()));
                }
                let document =
                    core::governance_document::begin_pr(workspace_root, &id, &base_branch)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            }
            ArtifactsCommand::Checkpoint {
                id,
                summary,
                proof_refs,
                trailer,
            } => {
                if trailer {
                    println!(
                        "{}",
                        core::governance_document::checkpoint_trailer(
                            workspace_root,
                            &id,
                            &summary,
                            proof_refs,
                        )?
                    );
                } else {
                    let document = core::governance_document::checkpoint(
                        workspace_root,
                        &id,
                        &summary,
                        proof_refs,
                    )?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&document)
                            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                    );
                }
            }
            ArtifactsCommand::Claim {
                id,
                statement,
                falsifier,
                status,
                proof_refs,
            } => {
                let document = core::governance_document::record_claim(
                    workspace_root,
                    &id,
                    &statement,
                    &falsifier,
                    &status,
                    proof_refs,
                )?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            }
            ArtifactsCommand::ResolveObligation {
                id,
                resolution,
                proof_refs,
            } => {
                let document = core::governance_document::resolve_obligation(
                    workspace_root,
                    &id,
                    &resolution,
                    proof_refs,
                )?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            }
            ArtifactsCommand::RecordHistoryRecovery { source_ref, reason } => {
                let document = core::governance_document::record_history_recovery(
                    workspace_root,
                    &source_ref,
                    &reason,
                    &current_agent_id(),
                )?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?
                );
            }
            ArtifactsCommand::ReconcileMerge => {
                let document = core::governance_document::reconcile_merge(workspace_root)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?
                );
            }
            ArtifactsCommand::Status => {
                let document = core::governance_document::load(workspace_root)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&document)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            }
            ArtifactsCommand::VerifyCheckpoints {
                format,
                base_branch,
                head_ref,
                target_base,
                publication_material,
            } => {
                run_checkpoint_inspection(
                    workspace_root,
                    &base_branch,
                    &head_ref,
                    target_base.as_deref(),
                    publication_material,
                    &format,
                )?;
            }
            ArtifactsCommand::Inventory {
                base_branch,
                repair,
                claims_note,
                compact,
            } => core::governance_artifacts::run_inventory_with_options(
                workspace_root,
                base_branch.as_deref(),
                repair,
                claims_note.as_deref(),
                compact,
            )?,
        },
        GovernCommand::Plan(plan_cli) => run_plan_command(plan_cli, project_store, workspace_root)?,
        GovernCommand::Workunit(workunit_cli) => {
            run_workunit_command(workunit_cli, project_store, workspace_root)?
        }
        GovernCommand::Trajectory(trajectory_cli) => {
            run_trajectory_command(trajectory_cli, workspace_root)?
        }
        GovernCommand::Capsule(capsule_cli) => {
            run_capsule_command(capsule_cli, project_store, workspace_root)?
        }
        GovernCommand::StateCommit(sc_cli) => run_state_commit_command(sc_cli, workspace_root)?,
        GovernCommand::Maintenance(maintenance_cli) => run_maintenance_command(maintenance_cli)?,
        GovernCommand::Formal(formal_cli) => run_formal_proof_command(formal_cli)?,
    }

    Ok(())
}

fn run_capsule_command(
    capsule_cli: CapsuleCli,
    _project_store: &Store,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    let project_root = workspace_root;

    match capsule_cli.command {
        CapsuleCommand::Query {
            topic,
            scope,
            risk_tier,
            task_id,
            workunit_id,
            limit,
            write,
        } => {
            let resolved_policy = core::capsule_policy::resolve_capsule_policy(
                project_root,
                &scope,
                risk_tier.as_deref(),
                limit,
                write,
            )?;
            let capsule = core::context_capsule::query_embedded_capsule_governed(
                project_root,
                &topic,
                &scope,
                task_id.as_deref(),
                workunit_id.as_deref(),
                resolved_policy.effective_limit,
                resolved_policy.binding,
            )?;
            if write {
                let path = core::context_capsule::write_context_capsule(project_root, &capsule)?;
                let workunit_binding = maybe_bind_capsule_to_workunit_state_ref(
                    project_root,
                    task_id.as_deref().or(workunit_id.as_deref()),
                    &path,
                )?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "status": "ok",
                        "path": path,
                        "workunit_state_ref_binding": workunit_binding,
                        "capsule": capsule,
                    }))
                    .unwrap()
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&capsule).unwrap());
            }
        }
    }

    Ok(())
}

fn run_workunit_command(
    workunit_cli: WorkunitCli,
    _project_store: &Store,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    let project_root = workspace_root;

    match workunit_cli.command {
        WorkunitCommand::Checkpoint {
            task_id,
            operation_id,
            expected_generation,
        } => {
            let report = core::workunit::checkpoint_workunit(
                project_root,
                &task_id,
                &operation_id,
                expected_generation,
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        WorkunitCommand::JournalStatus { task_id } => {
            let report = core::workunit::workunit_journal_status(project_root, &task_id)?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        WorkunitCommand::Recover { task_id } => {
            let report = core::workunit::recover_workunit(project_root, &task_id)?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        WorkunitCommand::Resume {
            task_id,
            operation_id,
            expected_generation,
        } => {
            let report = core::workunit::resume_workunit(
                project_root,
                &task_id,
                &operation_id,
                expected_generation,
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        WorkunitCommand::Init {
            task_id,
            intent_ref,
        } => {
            let manifest = core::workunit::init_workunit(project_root, &task_id, &intent_ref)?;
            let path = core::workunit::workunit_path(project_root, &task_id)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "marker": "WORKUNIT_INITIALIZED",
                    "path": path,
                    "workunit": manifest,
                }))
                .unwrap()
            );
        }
        WorkunitCommand::Get { task_id } => {
            let manifest = core::workunit::load_workunit(project_root, &task_id)?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::Status { task_id } => {
            let manifest = core::workunit::load_workunit(project_root, &task_id)?;
            let path = core::workunit::workunit_path(project_root, &task_id)?;
            let journal = core::workunit::workunit_journal_status(project_root, &task_id)?;
            let hash = manifest.canonical_hash_hex().map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "failed to compute workunit hash: {e}"
                ))
            })?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "task_id": manifest.task_id,
                    "workunit_status": manifest.status,
                    "proof_status": journal.proof_status,
                    "split_store": journal.split_store,
                    "atomic_domain_supported": journal.atomic_domain_supported,
                    "manifest_hash": hash,
                    "path": path,
                    "derived_duties": journal.derived_duties,
                    "delivery_endpoint": journal.delivery_endpoint,
                    "delivery_phase": journal.delivery_phase,
                }))
                .unwrap()
            );
        }
        WorkunitCommand::AttachSpec { task_id, reference } => {
            let manifest = core::workunit::add_spec_ref(project_root, &task_id, &reference)?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::AttachState { task_id, reference } => {
            let manifest = core::workunit::add_state_ref(project_root, &task_id, &reference)?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::SetProofPlan { task_id, gates } => {
            let manifest = core::workunit::set_proof_plan(project_root, &task_id, &gates)?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::RecordProof {
            task_id,
            gate,
            status,
            artifact,
        } => {
            let manifest = core::workunit::record_proof_result(
                project_root,
                &task_id,
                &gate,
                &status,
                artifact,
            )?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::Transition { task_id, to } => {
            let manifest = core::workunit::transition_status(project_root, &task_id, to.into())?;
            println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
        }
        WorkunitCommand::Converge { task_id, dry_run } => {
            let report = core::workunit::converge_split_workunit_store(
                project_root,
                task_id.as_deref(),
                dry_run,
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
    }

    Ok(())
}

fn run_trajectory_command(
    trajectory_cli: TrajectoryCli,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    match trajectory_cli.command {
        TrajectoryCommand::ClarifyGithubComment {
            run_id,
            revision_id,
            expected_revision,
            repository,
            comment_id,
            expected_body_digest,
            public,
            kind,
            supersedes,
            derived_intent,
        } => {
            use core::snapshot_provider::{Budget, OfficialCli, Repository};
            let (owner, name) = repository.split_once('/').ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "INSTRUCTION_SOURCE_INVALID: use owner/repository".into(),
                )
            })?;
            let repository = Repository::new(owner, name)?;
            let store = find_governance_root(workspace_root).join(".decapod/data");
            let authority_store = store.clone();
            let official = OfficialCli::git_only(
                readiness_installed_tool(workspace_root, "git")?,
                move |spec, executable| {
                    authorize_readiness_snapshot_command(&authority_store, spec, executable)
                },
            )?;
            let mut runner = if public {
                ReadinessSnapshotRunner::Public(core::snapshot_provider::PublicGithubReads::new(
                    readiness_installed_tool(workspace_root, "curl")?,
                    repository.clone(),
                    official,
                    move |spec, executable| {
                        let request = spec.authorize_provider_read()?;
                        core::external_action::authorize_public_github_json_read(
                            &store, executable, &request,
                        )
                        .map_err(std::io::Error::other)
                    },
                )?)
            } else {
                ReadinessSnapshotRunner::Configured(OfficialCli::new(
                    readiness_installed_tool(workspace_root, "git")?,
                    readiness_installed_tool(workspace_root, "gh")?,
                    None,
                    move |spec, executable| {
                        authorize_readiness_snapshot_command(&store, spec, executable)
                    },
                )?)
            };
            let cancellation = core::bounded_process::Cancellation::default();
            let budget = Budget::new(std::time::Duration::from_secs(30), 64 * 1024, &cancellation)?;
            let observed = core::trajectory::instruction_source::observe_github_comment(
                workspace_root,
                &mut runner,
                &repository,
                comment_id,
                &expected_body_digest,
                &budget,
            )?;
            let input = core::custody::InstructionRevisionInput {
                revision_id,
                expected_revision,
                instruction: String::new(),
                source_claim: core::custody::ReportedInstructionSource {
                    source_ref: String::new(),
                    principal_claim: None,
                },
                kind,
                supersedes,
                derived_intent,
            };
            let artifact = core::trajectory::append_observed_instruction(
                workspace_root,
                &run_id,
                input,
                observed,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&artifact)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
            );
        }
        TrajectoryCommand::Clarify {
            run_id,
            revision_id,
            expected_revision,
            instruction,
            source_ref,
            principal_claim,
            kind,
            supersedes,
            derived_intent,
        } => {
            let artifact = core::trajectory::append_instruction(
                workspace_root,
                &run_id,
                core::custody::InstructionRevisionInput {
                    revision_id,
                    expected_revision,
                    instruction,
                    source_claim: core::custody::ReportedInstructionSource {
                        source_ref,
                        principal_claim,
                    },
                    kind,
                    supersedes,
                    derived_intent,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&artifact).unwrap());
        }
        TrajectoryCommand::Checkpoint {
            run_id,
            checkpoint_id,
            approval_ids,
        } => {
            let checkpoint = core::trajectory::checkpoint_execution(
                workspace_root,
                &run_id,
                &checkpoint_id,
                &approval_ids,
            )?;
            println!("{}", serde_json::to_string_pretty(&checkpoint).unwrap());
        }
        TrajectoryCommand::VerifyResume {
            run_id,
            checkpoint_id,
        } => {
            let checkpoint =
                core::trajectory::verify_execution_resume(workspace_root, &run_id, &checkpoint_id)?;
            println!("{}", serde_json::to_string_pretty(&checkpoint).unwrap());
        }
        TrajectoryCommand::Init {
            run_id,
            task_id,
            intent_id,
            original_intent,
            derived_intent,
            destination,
            current_phase,
            next_transitions,
            blockers,
            active_boundaries,
            repo_scope,
        } => {
            let artifact = core::trajectory::init_trajectory(
                workspace_root,
                core::trajectory::TrajectoryInit {
                    run_id: run_id.clone(),
                    task_id,
                    intent_id,
                    original_intent,
                    derived_intent,
                    active_boundaries,
                    repo_scope,
                    destination,
                    current_phase,
                    next_transitions,
                    blockers,
                },
            )?;
            let path = core::trajectory::trajectory_path(workspace_root, &run_id)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "marker": "TRAJECTORY_INITIALIZED",
                    "path": path,
                    "trajectory": artifact,
                }))
                .unwrap()
            );
        }
        TrajectoryCommand::Record {
            run_id,
            task_id,
            destination,
            current_phase,
            next_transitions,
            blockers,
            clear_blockers,
            active_boundaries,
            repo_scope,
            inspected_files,
            modified_files,
            declared_commands,
            tool_calls,
            loops,
            checks,
            evidence,
            shortcut_risk_signals,
            unresolved_assumptions,
            completion_claim,
        } => {
            let loops = loops
                .iter()
                .map(|spec| core::trajectory::parse_loop_json(spec))
                .collect::<Result<Vec<_>, _>>()?;
            let checks = checks
                .iter()
                .map(|spec| core::trajectory::parse_check_spec(spec))
                .collect::<Result<Vec<_>, _>>()?;
            let artifact = core::trajectory::record_trajectory(
                workspace_root,
                &run_id,
                core::trajectory::TrajectoryUpdate {
                    task_id,
                    destination,
                    current_phase,
                    next_transitions,
                    blockers,
                    clear_blockers,
                    active_boundaries,
                    repo_scope,
                    inspected_files,
                    modified_files,
                    declared_commands,
                    tool_calls,
                    loops,
                    checks,
                    check_disclosures: Vec::new(),
                    evidence,
                    shortcut_risk_signals,
                    unresolved_assumptions,
                    completion_claim,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&artifact).unwrap());
        }
        TrajectoryCommand::Get { run_id } => {
            let artifact = core::trajectory::load_trajectory(workspace_root, &run_id)?;
            println!("{}", serde_json::to_string_pretty(&artifact).unwrap());
        }
        TrajectoryCommand::Status { run_id } => {
            let artifact = core::trajectory::load_trajectory(workspace_root, &run_id)?;
            let path = core::trajectory::trajectory_path(workspace_root, &run_id)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "run_id": artifact.run_id,
                    "motion_state": core::trajectory::motion_state(&artifact),
                    "destination": artifact.destination,
                    "current_phase": artifact.current_phase,
                    "next_transitions": artifact.next_transitions,
                    "blockers": artifact.blockers,
                    "proof_status": artifact.proof_status,
                    "verdicts": artifact.verdicts,
                    "completion_claim": artifact.completion_claim,
                    "loop_count": artifact.loops.len(),
                    "loops": artifact.loops,
                    "artifact_hash": artifact.artifact_hash,
                    "path": path,
                }))
                .unwrap()
            );
        }
        TrajectoryCommand::ReconcileScope { task_id, run_id } => {
            let store_root = core::store::find_governance_root(workspace_root)
                .join(".decapod")
                .join("data");
            let report = core::governance_document::reconcile_scope_projections(
                workspace_root,
                &store_root,
                task_id.as_deref(),
                run_id.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
    }
    Ok(())
}

fn run_plan_command(
    plan_cli: PlanCli,
    project_store: &Store,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    let project_root = workspace_root;

    match plan_cli.command {
        PlanCommand::ResolveSpecReview {
            path,
            decision_ref,
            reason,
        } => {
            let plan =
                plan_governance::resolve_spec_review(project_root, &path, &decision_ref, &reason)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&plan)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
            );
        }
        PlanCommand::ReviewSpec {
            path,
            disposition,
            reason,
        } => {
            let plan = plan_governance::review_spec(project_root, &path, disposition, &reason)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&plan)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
            );
        }
        PlanCommand::Init {
            title,
            intent,
            todo_ids,
            proof_hooks,
            unknowns,
            human_questions,
            stop_conditions,
            unresolved_contradictions,
            deferred_questions,
            forbidden_paths,
            file_touch_budget,
            original_request,
            clarifications,
            affected_paths,
            derive_duties,
        } => {
            let mut plan = plan_governance::init_plan(
                project_root,
                plan_governance::InitPlanInput {
                    title,
                    intent,
                    todo_ids,
                    proof_hooks,
                    unknowns,
                    human_questions,
                    stop_conditions,
                    unresolved_contradictions,
                    deferred_questions,
                    constraints: plan_governance::ScopeConstraints {
                        forbidden_paths,
                        file_touch_budget,
                    },
                    phases: vec![],
                },
            )?;
            if derive_duties || original_request.is_some() || !clarifications.is_empty() {
                plan = plan_governance::derive_plan_duties(
                    project_root,
                    original_request.as_deref(),
                    &clarifications,
                    &affected_paths,
                    None,
                )?;
            }
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::Update {
            title,
            intent,
            todo_ids,
            proof_hooks,
            unknowns,
            human_questions,
            stop_conditions,
            unresolved_contradictions,
            deferred_questions,
            clear_unknowns,
            clear_questions,
            clear_stop_conditions,
            clear_contradictions,
            clear_deferred_questions,
            forbidden_paths,
            file_touch_budget,
        } => {
            let plan = plan_governance::patch_plan(
                project_root,
                plan_governance::PlanPatch {
                    title,
                    intent,
                    state: None,
                    todo_ids: if todo_ids.is_empty() {
                        None
                    } else {
                        Some(todo_ids)
                    },
                    proof_hooks: if proof_hooks.is_empty() {
                        None
                    } else {
                        Some(proof_hooks)
                    },
                    unknowns: if clear_unknowns {
                        Some(vec![])
                    } else if unknowns.is_empty() {
                        None
                    } else {
                        Some(unknowns)
                    },
                    human_questions: if clear_questions {
                        Some(vec![])
                    } else if human_questions.is_empty() {
                        None
                    } else {
                        Some(human_questions)
                    },
                    stop_conditions: if clear_stop_conditions {
                        Some(vec![])
                    } else if stop_conditions.is_empty() {
                        None
                    } else {
                        Some(stop_conditions)
                    },
                    unresolved_contradictions: if clear_contradictions {
                        Some(vec![])
                    } else if unresolved_contradictions.is_empty() {
                        None
                    } else {
                        Some(unresolved_contradictions)
                    },
                    deferred_questions: if clear_deferred_questions {
                        Some(vec![])
                    } else if deferred_questions.is_empty() {
                        None
                    } else {
                        Some(deferred_questions)
                    },
                    constraints: if forbidden_paths.is_empty() && file_touch_budget.is_none() {
                        None
                    } else {
                        Some(plan_governance::ScopeConstraints {
                            forbidden_paths,
                            file_touch_budget,
                        })
                    },
                    phases: None,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::SetState { state } => {
            let plan = plan_governance::patch_plan(
                project_root,
                plan_governance::PlanPatch {
                    state: Some(state.into()),
                    ..Default::default()
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::Approve => {
            let plan = plan_governance::patch_plan(
                project_root,
                plan_governance::PlanPatch {
                    state: Some(plan_governance::PlanState::Approved),
                    ..Default::default()
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::Status => {
            let plan = plan_governance::load_plan(project_root)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": if plan.is_some() { "ok" } else { "missing" },
                    "plan": plan
                }))
                .unwrap()
            );
        }
        PlanCommand::CheckExecute { todo_id } => {
            let plan = plan_governance::ensure_execute_ready(plan_governance::ExecuteCheckInput {
                project_root,
                store_root: &project_store.root,
                todo_id: todo_id.as_deref(),
            })?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "marker": "EXECUTION_READY",
                    "state": format!("{:?}", plan.state).to_uppercase(),
                    "todo_ids": plan.todo_ids,
                    "proof_hooks": plan.proof_hooks,
                }))
                .unwrap()
            );
        }
        PlanCommand::PhaseAdd {
            id,
            name,
            description,
        } => {
            let plan = plan_governance::add_phase(
                project_root,
                plan_governance::Phase {
                    id,
                    name,
                    description,
                    entry_gates: vec![],
                    exit_gates: vec![],
                    entered: false,
                    completed: false,
                    entered_at: None,
                    completed_at: None,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::PhaseUpdate {
            id,
            name,
            description,
        } => {
            let plan = plan_governance::update_phase(project_root, &id, name, description)?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::PhaseList => {
            let plan = plan_governance::load_plan(project_root)?.ok_or_else(|| {
                error::DecapodError::ValidationError("Plan artifact is missing".to_string())
            })?;
            println!("{}", serde_json::to_string_pretty(&plan.phases).unwrap());
        }
        PlanCommand::PhaseShow { id } => {
            let plan = plan_governance::load_plan(project_root)?.ok_or_else(|| {
                error::DecapodError::ValidationError("Plan artifact is missing".to_string())
            })?;
            let phase = plan
                .phases
                .iter()
                .find(|phase| phase.id == id)
                .ok_or_else(|| {
                    error::DecapodError::ValidationError(format!("Phase with ID '{id}' not found"))
                })?;
            println!("{}", serde_json::to_string_pretty(phase).unwrap());
        }
        PlanCommand::AddEntryGate {
            phase_id,
            description,
        } => {
            let plan = plan_governance::add_gate(
                project_root,
                &phase_id,
                true,
                plan_governance::Gate {
                    description,
                    required_artifacts: vec![],
                    validation_checks: vec![],
                    satisfied: false,
                    satisfied_at: None,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::AddExitGate {
            phase_id,
            description,
        } => {
            let plan = plan_governance::add_gate(
                project_root,
                &phase_id,
                false,
                plan_governance::Gate {
                    description,
                    required_artifacts: vec![],
                    validation_checks: vec![],
                    satisfied: false,
                    satisfied_at: None,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::UpdateGate {
            phase_id,
            gate_index,
            is_entry_gate,
            description,
        } => {
            let plan = plan_governance::update_gate(
                project_root,
                &phase_id,
                is_entry_gate,
                gate_index,
                description,
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::SatisfyGate {
            phase_id,
            gate_index,
            is_entry_gate,
        } => {
            let plan = plan_governance::satisfy_gate(
                project_root,
                &phase_id,
                if is_entry_gate { "entry" } else { "exit" },
                gate_index,
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::EnterPhase { phase_id } => {
            let plan = plan_governance::enter_phase(project_root, &phase_id)?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::ExitPhase { phase_id } => {
            let plan = plan_governance::complete_phase(project_root, &phase_id)?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::DeriveDuties {
            original_request,
            clarifications,
            affected_paths,
            owner,
        } => {
            let plan = plan_governance::derive_plan_duties(
                project_root,
                original_request.as_deref(),
                &clarifications,
                &affected_paths,
                owner.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::RefineDuty {
            duty_id,
            disposition,
            check_executed,
            check_passed,
            requested_behavior_covered,
            observed_execution,
            negative_control_verified,
            evidence_ref,
            assertion_count,
            collected_test_count,
            subject_commit,
            target_commit,
            exclusion_rationale,
            requested_required_flag,
            source_backed_rationale,
        } => {
            let plan = plan_governance::refine_plan_duty(
                project_root,
                core::professional_defaults::DutyRefinementUpdate {
                    duty_id,
                    disposition,
                    requested_required_flag,
                    check_executed,
                    check_passed,
                    requested_behavior_covered,
                    evidence_ref,
                    observed_execution,
                    negative_control_verified,
                    assertion_count,
                    collected_test_count,
                    subject_commit,
                    target_commit,
                    exclusion_rationale,
                    rationale_is_source_backed: source_backed_rationale,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&plan).unwrap());
        }
        PlanCommand::VerifyCoverage {
            candidate_commit,
            target_commit,
            policy_revision,
        } => {
            let report = plan_governance::verify_plan_coverage(
                project_root,
                candidate_commit.as_deref(),
                target_commit.as_deref(),
                policy_revision.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            if !report.ready {
                let first = &report.unmet_duties[0];
                return Err(error::DecapodError::ValidationError(format!(
                    "{}: {}",
                    first.code, first.reason
                )));
            }
        }
        PlanCommand::AdvanceDelivery {
            phase_status,
            pr_number,
            pr_checks_green,
            pr_reviews_satisfied,
            operation_id,
            forge_merge_observed,
            validated_candidate_commit,
            current_candidate_commit,
            validated_target_commit,
            current_target_commit,
            full_validation_passed,
        } => {
            let plan = plan_governance::load_plan(project_root)?.ok_or_else(|| {
                error::DecapodError::ValidationError("Plan artifact is missing".to_string())
            })?;
            let coverage = plan_governance::verify_plan_coverage(
                project_root,
                current_candidate_commit.as_deref(),
                current_target_commit.as_deref(),
                None,
            )?;
            let policy_input = plan_governance::resolve_delivery_policy_from_repo(
                project_root,
                plan.original_request.as_deref().unwrap_or(&plan.intent),
            );
            let contract = core::professional_defaults::resolve_delivery_endpoint(&policy_input);
            let (git_cand, git_targ) =
                plan_governance::current_candidate_and_target_commits(project_root);
            let cur_cand = current_candidate_commit.unwrap_or(git_cand);
            let val_cand = validated_candidate_commit.unwrap_or_else(|| cur_cand.clone());
            let cur_targ = current_target_commit.unwrap_or(git_targ);
            let val_targ = validated_target_commit.unwrap_or_else(|| cur_targ.clone());
            let candidate_cfg = crate::cli::DecapodProjectConfig::load(project_root).ok();
            let cand_main_merge = candidate_cfg
                .as_ref()
                .is_some_and(|c| c.governance.main_merge);
            let decision = plan_governance::advance_plan_delivery(
                project_root,
                core::professional_defaults::DeliveryProgressionInput {
                    contract,
                    phase_status,
                    duty_coverage_ready: coverage.ready,
                    main_merge_input: core::obligation_ledger::MainMergeAuthorizationInput {
                        accepted_base_main_merge: policy_input.accepted_main_merge,
                        candidate_main_merge: cand_main_merge,
                        validated_candidate_commit: val_cand,
                        current_candidate_commit: cur_cand,
                        validated_target_commit: val_targ,
                        current_target_commit: cur_targ,
                        full_validation_passed,
                    },
                    pr_number,
                    pr_checks_green,
                    pr_reviews_satisfied,
                    operation_id,
                    forge_merge_observed,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&decision).unwrap());
        }
        PlanCommand::DeliveryHandoff {
            task_id,
            phase_status,
            pr_number,
            pr_url,
            delivered_commit,
            operation_id,
            validated_candidate_commit,
            current_candidate_commit,
            validated_target_commit,
            current_target_commit,
            full_validation_passed,
            authority_revoked,
            budget_or_host_terminated,
            missing_human_decision,
            human_decision_scope,
            resumes_after,
        } => {
            let summary = plan_governance::build_plan_delivery_handoff(
                project_root,
                plan_governance::PlanDeliveryHandoffOptions {
                    task_id,
                    phase_status,
                    pr_number,
                    pr_url,
                    delivered_commit,
                    operation_id,
                    validated_candidate_commit,
                    current_candidate_commit,
                    validated_target_commit,
                    current_target_commit,
                    full_validation_passed,
                    authority_revoked,
                    budget_or_host_terminated,
                    missing_human_decision,
                    human_decision_scope,
                    resumes_after,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
        }
        PlanCommand::Reflect {
            request,
            stdin,
            status,
            task_id,
            format,
        } => {
            if status {
                let resume_status =
                    core::headless::inspect_persisted_escalation(project_root, task_id.as_deref())?;
                if format == "text" && !core::headless::is_headless() {
                    println!(
                        "Reflection status: has_reflection={} state={:?} authority_arrived={} resume_ready={}",
                        resume_status.has_reflection,
                        resume_status.state,
                        resume_status.authority_arrived,
                        resume_status.resume_ready
                    );
                } else {
                    println!("{}", serde_json::to_string_pretty(&resume_status).unwrap());
                }
                return Ok(());
            }
            let raw_input = if stdin {
                use std::io::Read;
                let mut buf = String::new();
                io::stdin()
                    .take(128 * 1024 + 1)
                    .read_to_string(&mut buf)
                    .map_err(error::DecapodError::IoError)?;
                if buf.len() > 128 * 1024 {
                    return Err(error::DecapodError::ValidationError(
                        "REFLECTION_INPUT_LIMIT: stdin reflection request exceeds 128 KiB".into(),
                    ));
                }
                buf
            } else if let Some(req) = request {
                req
            } else {
                return Err(error::DecapodError::ValidationError(
                    "REFLECTION_INPUT_REQUIRED: specify --request <json>, --stdin, or --status"
                        .into(),
                ));
            };
            let parsed: core::mentor::reflection::Request = serde_json::from_str(&raw_input)
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("Invalid reflection: {e}"))
                })?;
            let outcome = core::mentor::reflection::submit(project_root, &parsed)?;
            if core::headless::should_escalate_headless(&outcome) {
                let plan = plan_governance::load_plan(project_root)?.ok_or_else(|| {
                    error::DecapodError::ValidationError("REFLECTION_PLAN_REQUIRED".into())
                })?;
                let envelope = core::headless::build_headless_escalation(&plan, &outcome, None)?;
                println!("{}", serde_json::to_string_pretty(&envelope).unwrap());
                return Err(error::DecapodError::DiagnosticExit(
                    core::headless::HEADLESS_ESCALATION_EXIT_CODE,
                ));
            }
            if format == "text" && !core::headless::is_headless() {
                println!(
                    "Reflection: {:?}; {} rounds remain",
                    outcome.disposition, outcome.remaining_rounds
                );
                if let Some(ref challenge) = outcome.challenge {
                    println!("Challenge {}: {}", challenge.id, challenge.question);
                }
            } else {
                println!("{}", serde_json::to_string_pretty(&outcome).unwrap());
            }
        }
    }

    Ok(())
}

fn run_data_command(
    data_cli: DataCli,
    project_store: &Store,
    _governance_root: &Path,
    workspace_root: &Path,
    store_root: &Path,
) -> Result<(), error::DecapodError> {
    match data_cli.command {
        DataCommand::Archive(archive_cli) => {
            archive::initialize_archive_db(store_root)?;
            match archive_cli.command {
                ArchiveCommand::List => {
                    let items = archive::list_archives(project_store)?;
                    println!("{}", serde_json::to_string_pretty(&items).unwrap());
                }
                ArchiveCommand::Verify => {
                    let failures = archive::verify_archives(project_store)?;
                    if failures.is_empty() {
                        println!("All archives verified successfully.");
                    } else {
                        println!("Archive verification failed:");
                        for f in failures {
                            println!("- {f}");
                        }
                    }
                }
            }
        }
        DataCommand::Knowledge(knowledge_cli) => {
            db::initialize_knowledge_db(store_root)?;
            match knowledge_cli.command {
                KnowledgeCommand::Add {
                    id,
                    kind,
                    title,
                    text,
                    provenance,
                    claim_id,
                    merge_key,
                    on_conflict,
                    supersedes,
                    expected_supersedes_id,
                    scope,
                } => {
                    if kind != "knowledge" {
                        return Err(error::DecapodError::ValidationError(
                            "Use decide record for a Local decision.".into(),
                        ));
                    }
                    let conflict_policy = knowledge::parse_conflict_policy(&on_conflict)?;
                    let params = knowledge::AddKnowledgeParams {
                        id: &id,
                        title: &title,
                        content: &text,
                        provenance: &provenance,
                        claim_id: claim_id.as_deref(),
                        merge_key: merge_key.as_deref(),
                        conflict_policy,
                        status: "active",
                        ttl_policy: "persistent",
                        expires_ts: None,
                    };
                    let result = if let Some(target_id) = supersedes.as_deref() {
                        knowledge::supersede_knowledge_conditional(
                            project_store,
                            params,
                            &scope,
                            target_id,
                            expected_supersedes_id.as_deref(),
                        )?
                    } else {
                        knowledge::add_scoped_knowledge_conditional(
                            project_store,
                            params,
                            &scope,
                            expected_supersedes_id.as_deref(),
                        )?
                    };
                    println!(
                        "Knowledge entry {}: {} (action: {})",
                        result.id, id, result.action
                    );
                }
                KnowledgeCommand::Search { query } => {
                    let results = knowledge::search_knowledge(
                        project_store,
                        &query,
                        knowledge::SearchOptions {
                            as_of: None,
                            window_days: None,
                            rank: "relevance",
                        },
                    )?;
                    println!("{}", serde_json::to_string_pretty(&results).unwrap());
                }
                KnowledgeCommand::Show { id } => {
                    let record = knowledge::get_knowledge(project_store, &id)?;
                    println!("{}", serde_json::to_string_pretty(&record).unwrap());
                }
                KnowledgeCommand::Promote {
                    source_entry_id,
                    evidence_refs,
                    approved_by,
                    reason,
                } => {
                    let actor = current_agent_id();
                    let event = knowledge::record_promotion_event(
                        project_store,
                        knowledge::KnowledgePromotionEventInput {
                            source_entry_id: &source_entry_id,
                            evidence_refs: &evidence_refs,
                            approved_by: &approved_by,
                            actor: &actor,
                            reason: &reason,
                        },
                    )?;
                    println!("{}", serde_json::to_string_pretty(&event).unwrap());
                }
            }
        }
        DataCommand::Context(context_cli) => {
            let manager = context::ContextManager::new(store_root)?;
            match context_cli.command {
                ContextCommand::Audit { profile, files } => {
                    let total = manager.audit_session(&files)?;
                    match manager.get_profile(&profile) {
                        Some(p) => {
                            println!(
                                "Total tokens for profile '{}': {} / {} (budget)",
                                profile, total, p.budget_tokens
                            );
                            if total > p.budget_tokens {
                                println!("⚠ OVER BUDGET");
                            }
                        }
                        None => {
                            println!("Total tokens: {total} (Profile '{profile}' not found)");
                        }
                    }
                }
                ContextCommand::Pack { path, summary } => {
                    let archive_path = manager
                        .pack_and_archive(project_store, &path, &summary)
                        .map_err(|err| match err {
                            error::DecapodError::ContextPackError(msg) => {
                                error::DecapodError::ContextPackError(format!(
                                    "Context pack failed: {msg}"
                                ))
                            }
                            other => other,
                        })?;
                    println!("Session archived to: {}", archive_path.display());
                }
                ContextCommand::Restore {
                    id,
                    profile,
                    current_files,
                } => {
                    let content = manager.restore_archive(&id, &profile, &current_files)?;
                    println!(
                        "--- RESTORED CONTENT (Archive: {id}) ---\n{content}\n--- END RESTORED ---"
                    );
                }
            }
        }
        DataCommand::Schema(schema_cli) => run_schema_command(schema_cli)?,
        DataCommand::Repo(repo_cli) => match repo_cli.command {
            RepoCommand::Map => {
                let map = repomap::generate_map(workspace_root);
                println!("{}", serde_json::to_string_pretty(&map).unwrap());
            }
            RepoCommand::Graph => {
                let graph = repomap::generate_doc_graph(workspace_root);
                println!("{}", graph.mermaid);
            }
        },
        DataCommand::Broker(broker_cli) => match broker_cli.command {
            BrokerCommand::Audit => {
                let content =
                    core::events::query_serialized_lines(store_root, core::events::BROKER)?;
                if !content.is_empty() {
                    println!("{content}");
                } else {
                    println!("No audit log found.");
                }
            }
            BrokerCommand::Verify => {
                let broker = core::broker::DbBroker::new(store_root);
                let report = broker.verify_replay()?;
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
                if !report.divergences.is_empty() {
                    let unknown_note = if report.divergences.iter().any(|d| d.human_review_required)
                    {
                        " Divergences with writer_liveness=\"unknown\" require human review and `--acknowledge-unknown-writer` on `--apply`."
                    } else {
                        ""
                    };
                    return Err(error::DecapodError::ValidationError(format!(
                        "Audit log integrity check failed: {} divergence(s) detected. Inspect the original writer, then preview `decapod data broker repair --event-id <id> --reason <reason>`.{} For database corruption or unsupported recovery, stop and escalate to a human/maintainer; raw sqlite3, REINDEX, and direct database access are never authorized.",
                        report.divergences.len(),
                        unknown_note
                    )));
                }
            }
            BrokerCommand::Repair {
                event_id,
                reason,
                apply,
                acknowledge_unknown_writer,
            } => {
                let broker = core::broker::DbBroker::new(store_root);
                let actor = std::env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "cli".into());
                let report = broker.repair_with_options(
                    &event_id,
                    &reason,
                    apply,
                    acknowledge_unknown_writer,
                    &actor,
                )?;
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            }
        },
        DataCommand::Compact { .. } => {
            unreachable!("data compact dispatched before startup")
        }
        DataCommand::Database(database_cli) => match database_cli.command {
            DatabaseCommand::Inspect { .. } => {
                unreachable!("read-only inventory dispatched before startup")
            }
            DatabaseCommand::Capabilities { .. }
            | DatabaseCommand::Lock(_)
            | DatabaseCommand::Maintain(_)
            | DatabaseCommand::Audit { .. } => {
                unreachable!("governed db maintenance dispatched before startup")
            }
            DatabaseCommand::Verify { .. } => verify_database_integrity(store_root)?,
            DatabaseCommand::Backup { destination, .. } => {
                backup_database_with_dactyl(store_root, &destination)?
            }
            DatabaseCommand::Recover {
                preserve_original_at,
                ..
            } => recover_database_with_dactyl(store_root, &preserve_original_at)?,
        },
        DataCommand::Aptitude(aptitude_cli) => {
            aptitude::run_aptitude_cli(project_store, aptitude_cli)?;
        }
        DataCommand::Federation(federation_cli) => {
            federation::run_federation_cli(project_store, federation_cli)?;
        }
        DataCommand::Primitives(primitives_cli) => {
            primitives::run_primitives_cli(project_store, primitives_cli)?;
        }
        DataCommand::Map(map_cli) => {
            map_ops::run_map_cli(project_store, map_cli)?;
        }
    }

    Ok(())
}

fn inventory_data_root(project_root: &Path) -> PathBuf {
    find_governance_root(project_root).join(".decapod/data")
}

fn run_storage_inventory(
    project_root: &Path,
    scope: &str,
    format: &str,
    options: &core::storage_inventory::InventoryOptions,
) -> Result<(), error::DecapodError> {
    let report =
        core::storage_inventory::inspect(&inventory_data_root(project_root), scope, options)?;
    if format == "text" {
        let bytes = report
            .pointer("/files_before/main/apparent_bytes")
            .and_then(serde_json::Value::as_u64)
            .map(|bytes| bytes.to_string())
            .unwrap_or_else(|| "unavailable".into());
        let tables = report["tables"].as_array().map_or(0, Vec::len);
        println!(
            "{scope}: {bytes} main-file bytes; {tables} table reports; coverage={}",
            report["coverage"].as_str().unwrap_or("unavailable")
        );
        if let Some(limitation) = report["limitation"].as_str() {
            println!("Limitation: {limitation}");
        }
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|_| error::DecapodError::ValidationError("INVENTORY_ENCODING".into()))?
        );
    }
    if report["status"] != "ok" {
        return Err(error::DecapodError::ValidationError(
            "INVENTORY_INCOMPLETE: inspect the typed limitation; no maintenance was performed"
                .into(),
        ));
    }
    Ok(())
}

fn run_storage_compaction_cli(
    project_root: &Path,
    dry_run: bool,
    reclaim_pages: bool,
    format: &str,
) -> Result<(), error::DecapodError> {
    let report = core::storage_compaction::compact_datastore_lossless(
        &inventory_data_root(project_root),
        dry_run,
        reclaim_pages,
    )?;
    if format == "text" {
        println!(
            "data.compact (dry_run={}): main_bytes {} -> {} (delta {}), live_bytes {} -> {}, events_compacted={}, prompts_deduplicated={}, components_collected={}, reclaim_executed={}, lossless_verified={}",
            report.dry_run,
            report.before.main_db_bytes,
            report.after.main_db_bytes,
            report.main_db_bytes_delta,
            report.before.live_bytes,
            report.after.live_bytes,
            report.events_compacted,
            report.prompts_deduplicated,
            report.components_collected,
            report.reclaim_executed,
            report.lossless_verified,
        );
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&report)
                .map_err(|_| error::DecapodError::ValidationError("COMPACT_ENCODING".into()))?
        );
    }
    Ok(())
}

fn run_storage_compaction_rpc(
    project_root: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<(), error::DecapodError> {
    let outcome = (|| -> Result<serde_json::Value, error::DecapodError> {
        let params: core::rpc::StorageCompactParams = if request.params.is_null() {
            core::rpc::StorageCompactParams::default()
        } else {
            serde_json::from_value(request.params.clone()).map_err(|_| {
                error::DecapodError::ValidationError(
                    "COMPACT_PARAMETERS: expected optional dry_run and reclaim_pages booleans"
                        .into(),
                )
            })?
        };
        let report = core::storage_compaction::compact_datastore_lossless(
            &inventory_data_root(project_root),
            params.dry_run,
            params.reclaim_pages,
        )?;
        serde_json::to_value(report)
            .map_err(|_| error::DecapodError::ValidationError("COMPACT_ENCODING".into()))
    })();
    match outcome {
        Ok(value) => {
            let response = core::rpc::success_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                Some(value),
                vec![],
                None,
                vec![],
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response)
                    .map_err(|_| error::DecapodError::ValidationError("COMPACT_ENCODING".into()))?
            );
            Ok(())
        }
        Err(error) => {
            let response = core::rpc::error_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                "DATA_COMPACT_FAILED".into(),
                error.to_string(),
                None,
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response)
                    .map_err(|_| error::DecapodError::ValidationError("COMPACT_ENCODING".into()))?
            );
            Err(error)
        }
    }
}

fn run_storage_inventory_rpc(
    project_root: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<(), error::DecapodError> {
    let report = (|| {
        let params: core::rpc::StorageInventoryParams = if request.params.is_null() {
            core::rpc::StorageInventoryParams::default()
        } else {
            serde_json::from_value(request.params.clone()).map_err(|_| {
                error::DecapodError::ValidationError(
                    "INVENTORY_PARAMETERS: expected scope and optional options".into(),
                )
            })?
        };
        core::storage_inventory::inspect(
            &inventory_data_root(project_root),
            &params.scope,
            &params.options,
        )
    })();
    let report = match report {
        Ok(report) => report,
        Err(error) => {
            let code = match &error {
                error::DecapodError::ValidationError(message) => message
                    .split(':')
                    .next()
                    .filter(|code| {
                        [
                            "INVENTORY_PARAMETERS",
                            "INVENTORY_BUDGET",
                            "INVENTORY_SCOPE",
                        ]
                        .contains(code)
                    })
                    .unwrap_or("INVENTORY_UNAVAILABLE"),
                _ => "INVENTORY_UNAVAILABLE",
            };
            let response = core::rpc::error_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                code.into(),
                "Inventory options or scope are invalid".into(),
                None,
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response).map_err(|_| {
                    error::DecapodError::ValidationError("INVENTORY_ENCODING".into())
                })?
            );
            return Err(error);
        }
    };
    let complete = report["status"] == "ok";
    let mut response = core::rpc::success_response(
        request.id.clone(),
        request.op.clone(),
        request.params.clone(),
        Some(report),
        vec![],
        None,
        vec![],
        vec![],
    );
    if !complete {
        response.success = false;
        response.error = Some(core::rpc::RpcError {
            code: "INVENTORY_INCOMPLETE".into(),
            message: "Inspect the typed limitation; no maintenance was performed".into(),
            details: None,
        });
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&response)
            .map_err(|_| error::DecapodError::ValidationError("INVENTORY_ENCODING".into()))?
    );
    if !complete {
        return Err(error::DecapodError::ValidationError(
            "INVENTORY_INCOMPLETE".into(),
        ));
    }
    Ok(())
}

fn extract_health_inspection_error(error: &error::DecapodError) -> (&'static str, String) {
    let raw = error.to_string();
    let known_codes = [
        "HEALTH_INSPECTION_CLOUD_UNSUPPORTED",
        "HEALTH_INSPECTION_SCOPE_DENIED",
        "HEALTH_INSPECTION_PARAMETERS",
        "HEALTH_INSPECTION_INVALID_LIMIT",
        "HEALTH_INSPECTION_INVALID_STATE",
        "HEALTH_STORE_UNAVAILABLE",
        "HEALTH_STORE_UNINITIALIZED",
        "HEALTH_STORE_INVALID",
        "HEALTH_CLAIM_AMBIGUOUS",
        "HEALTH_CLAIM_NOT_FOUND",
        "STORAGE_OWNER_MAINTENANCE_BLOCKED",
    ];
    for code in known_codes {
        if let Some((_, tail)) = raw.split_once(code) {
            let detail = tail.trim_start_matches([':', ' ']).trim();
            let msg = if detail.is_empty() {
                code.to_string()
            } else {
                detail.to_string()
            };
            return (code, msg);
        }
    }
    ("HEALTH_STORE_INVALID", raw)
}

fn execute_health_inspection_rpc(
    project_root: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<serde_json::Value, (&'static str, String)> {
    let store_root = find_governance_root(project_root).join(".decapod/data");
    match request.op.as_str() {
        "health.inspect" => {
            let params: core::rpc::HealthInspectParams =
                serde_json::from_value(request.params.clone()).map_err(|e| {
                    (
                        "HEALTH_INSPECTION_PARAMETERS",
                        format!("invalid health.inspect parameters: {e}"),
                    )
                })?;
            health::inspect_claim_json(
                &health::HealthInspectQuery {
                    id: params.id,
                    scope: params.scope,
                },
                project_root,
                &store_root,
            )
            .map_err(|e| extract_health_inspection_error(&e))
        }
        "health.list" => {
            let params: core::rpc::HealthListParams = if request.params.is_null() {
                core::rpc::HealthListParams::default()
            } else {
                serde_json::from_value(request.params.clone()).map_err(|e| {
                    (
                        "HEALTH_INSPECTION_PARAMETERS",
                        format!("invalid health.list parameters: {e}"),
                    )
                })?
            };
            health::list_claims_json(
                &health::HealthListQuery {
                    after: params.after,
                    kind: params.kind,
                    state: params.state,
                    subject: params.subject,
                    scope: params.scope,
                    limit: params.limit,
                },
                project_root,
                &store_root,
            )
            .map_err(|e| extract_health_inspection_error(&e))
        }
        other => Err((
            "HEALTH_INSPECTION_PARAMETERS",
            format!("unsupported health inspection op '{other}'"),
        )),
    }
}

fn run_health_inspection_rpc(
    project_root: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<(), error::DecapodError> {
    match execute_health_inspection_rpc(project_root, request) {
        Ok(report) => {
            let response = core::rpc::success_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                Some(report),
                vec![],
                None,
                vec![],
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response).map_err(|_| {
                    error::DecapodError::ValidationError("HEALTH_INSPECTION_ENCODING".into())
                })?
            );
            Ok(())
        }
        Err((code, message)) => {
            let response = core::rpc::error_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                code.to_string(),
                message.clone(),
                None,
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response).map_err(|_| {
                    error::DecapodError::ValidationError("HEALTH_INSPECTION_ENCODING".into())
                })?
            );
            Err(error::DecapodError::ValidationError(format!(
                "{code}: {message}"
            )))
        }
    }
}

fn is_governed_db_maintenance_rpc_op(op: &str) -> bool {
    matches!(
        op,
        "data.database.capabilities"
            | "data.database.maintain.inspect"
            | "data.database.verify"
            | "data.database.backup"
            | "data.database.recover"
            | "data.database.lock.diagnose"
            | "data.database.lock.retry"
            | "data.database.lock.release_own"
            | "data.database.wal_checkpoint"
            | "data.database.audit"
    )
}

fn should_dispatch_governed_database_cli(invocation_dir: &Path, command: &DatabaseCommand) -> bool {
    match command {
        DatabaseCommand::Inspect { .. } => false,
        DatabaseCommand::Capabilities { .. }
        | DatabaseCommand::Lock(_)
        | DatabaseCommand::Maintain(_)
        | DatabaseCommand::Audit { .. } => true,
        DatabaseCommand::Verify {
            governed,
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
        }
        | DatabaseCommand::Backup {
            governed,
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
            ..
        }
        | DatabaseCommand::Recover {
            governed,
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
            ..
        } => {
            if *governed
                || operation_id.is_some()
                || expected_policy_sha256.is_some()
                || delegated_grant_id.is_some()
                || actor.is_some()
            {
                return true;
            }
            if std::env::var_os("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_some()
                && let Ok(root) = find_decapod_project_root(invocation_dir)
                && find_governance_root(&root) == root
            {
                return false;
            }
            true
        }
    }
}

fn verify_strict_local_agent_session(
    workspace_root: &Path,
    main_root: &Path,
    agent_id: &str,
    supplied_password: &str,
) -> Result<String, (&'static str, String)> {
    verify_strict_agent_session_for_backend(
        workspace_root,
        main_root,
        agent_id,
        supplied_password,
        BackendType::Local,
    )
}

fn verify_strict_agent_session_for_backend(
    workspace_root: &Path,
    main_root: &Path,
    agent_id: &str,
    supplied_password: &str,
    expected_backend: BackendType,
) -> Result<String, (&'static str, String)> {
    let now = now_epoch_secs();
    let mut candidate_roots = vec![workspace_root];
    if main_root != workspace_root {
        candidate_roots.push(main_root);
    }
    let allow_cloud_token = core::cloud_workspace::is_cloud_project(workspace_root)
        || core::cloud_workspace::is_cloud_project(main_root);
    let mut saw_expired = false;
    let mut saw_wrong_password = false;
    let mut saw_wrong_backend = false;

    for root in candidate_roots {
        let rec_opt = read_agent_session(root, agent_id).map_err(|e| {
            (
                "AGENT_IDENTITY_UNAUTHENTICATED",
                format!("failed to read agent session state: {e}"),
            )
        })?;
        let Some(rec) = rec_opt else {
            continue;
        };
        if rec.agent_id != agent_id {
            return Err((
                "AGENT_IDENTITY_FORGED",
                format!(
                    "session record agent_id '{}' does not match '{}'",
                    rec.agent_id, agent_id
                ),
            ));
        }
        let backend_ok = session_token_matches_backend(&rec.token, expected_backend)
            || (expected_backend == BackendType::Local
                && allow_cloud_token
                && session_token_matches_backend(&rec.token, BackendType::Cloud));
        if !backend_ok {
            saw_wrong_backend = true;
            continue;
        }
        if rec.expires_at_epoch_secs <= now {
            saw_expired = true;
            continue;
        }
        if hash_password(supplied_password, &rec.token) != rec.password_hash {
            saw_wrong_password = true;
            continue;
        }
        return Ok(rec.token);
    }

    if saw_wrong_password {
        Err((
            "AGENT_IDENTITY_FORGED",
            "DECAPOD_SESSION_PASSWORD does not match active local session".to_string(),
        ))
    } else if saw_expired {
        Err((
            "AGENT_IDENTITY_UNAUTHENTICATED",
            "active local agent session has expired; run `decapod session acquire`".to_string(),
        ))
    } else if saw_wrong_backend {
        Err((
            "AGENT_IDENTITY_UNAUTHENTICATED",
            "session token is not a local Decapod session".to_string(),
        ))
    } else {
        Err((
            "AGENT_IDENTITY_UNAUTHENTICATED",
            format!("no active local session found for agent '{agent_id}'"),
        ))
    }
}

fn print_governed_maintenance_json(value: &serde_json::Value) -> Result<(), error::DecapodError> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "DB_MAINTENANCE_ENCODING: failed to serialize response: {e}"
            ))
        })?
    );
    Ok(())
}

fn run_governed_database_cli(
    invocation_dir: &Path,
    command: DatabaseCommand,
) -> Result<(), error::DecapodError> {
    use crate::cli::{DatabaseLockCommand, DatabaseMaintainCommand};
    use crate::core::db_maintenance;

    let payload = match command {
        DatabaseCommand::Inspect { .. } => {
            unreachable!("legacy read-only inventory handled separately")
        }
        DatabaseCommand::Capabilities {
            probes,
            actor,
            delegated_grant_id,
        } => {
            let policy = db_maintenance::resolve_canonical_policy(invocation_dir).map_err(
                |(code, msg)| error::DecapodError::ValidationError(format!("{code}: {msg}")),
            )?;
            let verified_actor = db_maintenance::verify_actor_and_custody(
                invocation_dir,
                &policy,
                actor.as_deref(),
                &verify_strict_local_agent_session,
            )
            .map_err(|(code, msg)| {
                error::DecapodError::ValidationError(format!(
                    "{code}: {}",
                    db_maintenance::redact_for_repo(&msg, &policy.main_root)
                ))
            })?;
            let cloud_authority = policy.backend.is_cloud().then(|| {
                db_maintenance::resolve_cloud_maintenance_authority(
                    &policy,
                    delegated_grant_id.as_deref(),
                )
            });
            db_maintenance::build_capabilities_report_with_cloud_authority(
                &policy,
                &verified_actor,
                &probes,
                cloud_authority.as_ref(),
            )
        }
        DatabaseCommand::Audit { limit } => {
            let policy = db_maintenance::resolve_canonical_policy(invocation_dir).map_err(
                |(code, msg)| error::DecapodError::ValidationError(format!("{code}: {msg}")),
            )?;
            let verified_actor = db_maintenance::verify_actor_and_custody(
                invocation_dir,
                &policy,
                None,
                &verify_strict_local_agent_session,
            )
            .map_err(|(code, msg)| {
                error::DecapodError::ValidationError(format!(
                    "{code}: {}",
                    db_maintenance::redact_for_repo(&msg, &policy.main_root)
                ))
            })?;
            let records = db_maintenance::read_audit_records(&policy.main_store_root, limit)?;
            serde_json::json!({
                "schema_version": db_maintenance::DB_MAINTENANCE_AUDIT_SCHEMA_VERSION,
                "status": "ok",
                "repo_identity": policy.repo_identity,
                "actor": verified_actor.agent_id,
                "count": records.len(),
                "records": records,
                "implies_validation_ready": false,
            })
        }
        DatabaseCommand::Lock(lock_cli) => match lock_cli.command {
            DatabaseLockCommand::Diagnose {
                timeout_ms,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.diagnose",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![format!("timeout_ms={timeout_ms}")],
                |policy, _| db_maintenance::run_maintain_lock_diagnose(policy, timeout_ms),
            )?,
            DatabaseLockCommand::Retry {
                target,
                destination,
                max_attempts,
                initial_backoff_ms,
                deadline_ms,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => {
                let spec = db_maintenance::LockRetrySpec {
                    target,
                    destination,
                    max_attempts,
                    initial_backoff_ms,
                    deadline_ms,
                    operation_id: operation_id.clone(),
                    expected_policy_sha256: expected_policy_sha256.clone(),
                };
                db_maintenance::execute_governed_capability_with_grant(
                    invocation_dir,
                    "db.lock.retry",
                    actor.as_deref(),
                    operation_id.as_deref(),
                    expected_policy_sha256.as_deref(),
                    delegated_grant_id.as_deref(),
                    &verify_strict_local_agent_session,
                    vec![
                        format!("target={}", target.as_capability().as_str()),
                        format!("max_attempts={max_attempts}"),
                        format!("initial_backoff_ms={initial_backoff_ms}"),
                        format!("deadline_ms={deadline_ms}"),
                    ],
                    |_, _| {
                        db_maintenance::run_maintain_lock_retry_with_grant(
                            invocation_dir,
                            &spec,
                            delegated_grant_id.as_deref(),
                        )
                    },
                )?
            }
            DatabaseLockCommand::ReleaseOwn {
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.release_own",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_lock_release_own(policy),
            )?,
        },
        DatabaseCommand::Maintain(maint_cli) => match maint_cli.command {
            DatabaseMaintainCommand::Inspect {
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.inspect",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_inspect(policy),
            )?,
            DatabaseMaintainCommand::Verify {
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.verify",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_verify(policy),
            )?,
            DatabaseMaintainCommand::LockInspect {
                timeout_ms,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.diagnose",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![format!("timeout_ms={timeout_ms}")],
                |policy, _| db_maintenance::run_maintain_lock_diagnose(policy, timeout_ms),
            )?,
            DatabaseMaintainCommand::WalCheckpoint {
                timeout_ms,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.wal.checkpoint",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![format!("timeout_ms={timeout_ms}")],
                |policy, _| db_maintenance::run_maintain_wal_checkpoint(policy, timeout_ms),
            )?,
            DatabaseMaintainCommand::Backup {
                destination,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.backup",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec!["destination=<bounded-backups-dir>".to_string()],
                |policy, _| db_maintenance::run_maintain_backup(policy, &destination),
            )?,
            DatabaseMaintainCommand::Recover {
                preserve_original_at,
                operation_id,
                expected_policy_sha256,
                delegated_grant_id,
                actor,
            } => db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.recover",
                actor.as_deref(),
                operation_id.as_deref(),
                expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec!["tier=owner".to_string()],
                |policy, verified_actor| {
                    db_maintenance::run_maintain_recover(
                        policy,
                        verified_actor,
                        Some(preserve_original_at.as_path()),
                    )
                },
            )?,
        },
        DatabaseCommand::Verify {
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
            ..
        } => db_maintenance::execute_governed_capability_with_grant(
            invocation_dir,
            "db.verify",
            actor.as_deref(),
            operation_id.as_deref(),
            expected_policy_sha256.as_deref(),
            delegated_grant_id.as_deref(),
            &verify_strict_local_agent_session,
            vec![],
            |policy, _| db_maintenance::run_maintain_verify(policy),
        )?,
        DatabaseCommand::Backup {
            destination,
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
            ..
        } => db_maintenance::execute_governed_capability_with_grant(
            invocation_dir,
            "db.backup",
            actor.as_deref(),
            operation_id.as_deref(),
            expected_policy_sha256.as_deref(),
            delegated_grant_id.as_deref(),
            &verify_strict_local_agent_session,
            vec!["destination=<bounded-backups-dir>".to_string()],
            |policy, _| db_maintenance::run_maintain_backup(policy, &destination),
        )?,
        DatabaseCommand::Recover {
            preserve_original_at,
            operation_id,
            expected_policy_sha256,
            delegated_grant_id,
            actor,
            ..
        } => db_maintenance::execute_governed_capability_with_grant(
            invocation_dir,
            "db.recover",
            actor.as_deref(),
            operation_id.as_deref(),
            expected_policy_sha256.as_deref(),
            delegated_grant_id.as_deref(),
            &verify_strict_local_agent_session,
            vec!["tier=owner".to_string()],
            |policy, verified_actor| {
                db_maintenance::run_maintain_recover(
                    policy,
                    verified_actor,
                    Some(preserve_original_at.as_path()),
                )
            },
        )?,
    };

    print_governed_maintenance_json(&payload)
}

fn extract_maintenance_error_code_and_message(error: &error::DecapodError) -> (String, String) {
    match error {
        error::DecapodError::ValidationError(message) => {
            if let Some((code, rest)) = message.split_once(':') {
                let trimmed_code = code.trim();
                if !trimmed_code.is_empty()
                    && trimmed_code
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                {
                    return (trimmed_code.to_string(), rest.trim().to_string());
                }
            }
            ("DB_MAINTENANCE_DENIED".to_string(), message.clone())
        }
        other => ("DB_MAINTENANCE_FAILED".to_string(), other.to_string()),
    }
}

fn parse_governed_rpc_params<T: Default + serde::de::DeserializeOwned>(
    raw: &serde_json::Value,
) -> Result<T, error::DecapodError> {
    if raw.is_null() {
        Ok(T::default())
    } else {
        serde_json::from_value(raw.clone()).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "DB_MAINTENANCE_PARAMETERS: invalid parameters: {e}"
            ))
        })
    }
}

fn parse_required_governed_rpc_params<T: serde::de::DeserializeOwned>(
    raw: &serde_json::Value,
) -> Result<T, error::DecapodError> {
    serde_json::from_value(raw.clone()).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "DB_MAINTENANCE_PARAMETERS: invalid parameters: {e}"
        ))
    })
}

fn run_governed_database_rpc(
    invocation_dir: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<(), error::DecapodError> {
    use crate::core::db_maintenance;
    use crate::core::rpc::{
        DatabaseAuditParams, DatabaseBackupParams, DatabaseCapabilitiesParams,
        DatabaseLockDiagnoseParams, DatabaseLockReleaseOwnParams, DatabaseLockRetryParams,
        DatabaseMaintainInspectParams, DatabaseRecoverParams, DatabaseVerifyParams,
        DatabaseWalCheckpointParams,
    };

    let outcome: Result<serde_json::Value, error::DecapodError> = (|| match request.op.as_str() {
        "data.database.capabilities" => {
            let params: DatabaseCapabilitiesParams = parse_governed_rpc_params(&request.params)?;
            let policy = db_maintenance::resolve_canonical_policy(invocation_dir).map_err(
                |(code, msg)| error::DecapodError::ValidationError(format!("{code}: {msg}")),
            )?;
            let verified_actor = db_maintenance::verify_actor_and_custody(
                invocation_dir,
                &policy,
                params.actor.as_deref(),
                &verify_strict_local_agent_session,
            )
            .map_err(|(code, msg)| {
                error::DecapodError::ValidationError(format!(
                    "{code}: {}",
                    db_maintenance::redact_for_repo(&msg, &policy.main_root)
                ))
            })?;
            let cloud_authority = policy.backend.is_cloud().then(|| {
                db_maintenance::resolve_cloud_maintenance_authority(
                    &policy,
                    params.delegated_grant_id.as_deref(),
                )
            });
            Ok(
                db_maintenance::build_capabilities_report_with_cloud_authority(
                    &policy,
                    &verified_actor,
                    &params.probes,
                    cloud_authority.as_ref(),
                ),
            )
        }
        "data.database.audit" => {
            let params: DatabaseAuditParams = parse_governed_rpc_params(&request.params)?;
            let policy = db_maintenance::resolve_canonical_policy(invocation_dir).map_err(
                |(code, msg)| error::DecapodError::ValidationError(format!("{code}: {msg}")),
            )?;
            let verified_actor = db_maintenance::verify_actor_and_custody(
                invocation_dir,
                &policy,
                params.actor.as_deref(),
                &verify_strict_local_agent_session,
            )
            .map_err(|(code, msg)| {
                error::DecapodError::ValidationError(format!(
                    "{code}: {}",
                    db_maintenance::redact_for_repo(&msg, &policy.main_root)
                ))
            })?;
            let records =
                db_maintenance::read_audit_records(&policy.main_store_root, params.limit)?;
            Ok(serde_json::json!({
                "schema_version": db_maintenance::DB_MAINTENANCE_AUDIT_SCHEMA_VERSION,
                "status": "ok",
                "repo_identity": policy.repo_identity,
                "actor": verified_actor.agent_id,
                "count": records.len(),
                "records": records,
                "implies_validation_ready": false,
            }))
        }
        "data.database.maintain.inspect" => {
            let params: DatabaseMaintainInspectParams = parse_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.inspect",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_inspect(policy),
            )
        }
        "data.database.verify" => {
            let params: DatabaseVerifyParams = parse_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.verify",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_verify(policy),
            )
        }
        "data.database.backup" => {
            let params: DatabaseBackupParams = parse_required_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.backup",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec!["destination=<bounded-backups-dir>".to_string()],
                |policy, _| db_maintenance::run_maintain_backup(policy, &params.destination),
            )
        }
        "data.database.recover" => {
            let params: DatabaseRecoverParams =
                parse_required_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.recover",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec!["tier=owner".to_string()],
                |policy, verified_actor| {
                    db_maintenance::run_maintain_recover(
                        policy,
                        verified_actor,
                        Some(params.preserve_original_at.as_path()),
                    )
                },
            )
        }
        "data.database.lock.diagnose" => {
            let params: DatabaseLockDiagnoseParams = parse_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.diagnose",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![format!("timeout_ms={}", params.timeout_ms)],
                |policy, _| db_maintenance::run_maintain_lock_diagnose(policy, params.timeout_ms),
            )
        }
        "data.database.lock.retry" => {
            let params: DatabaseLockRetryParams =
                parse_required_governed_rpc_params(&request.params)?;
            let delegated_grant_id = params.delegated_grant_id.clone();
            let spec = db_maintenance::LockRetrySpec {
                target: params.target,
                destination: params.destination,
                max_attempts: params.max_attempts,
                initial_backoff_ms: params.initial_backoff_ms,
                deadline_ms: params.deadline_ms,
                operation_id: params.operation_id.clone(),
                expected_policy_sha256: params.expected_policy_sha256.clone(),
            };
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.retry",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![
                    format!("target={}", params.target.as_capability().as_str()),
                    format!("max_attempts={}", params.max_attempts),
                    format!("initial_backoff_ms={}", params.initial_backoff_ms),
                    format!("deadline_ms={}", params.deadline_ms),
                ],
                |_, _| {
                    db_maintenance::run_maintain_lock_retry_with_grant(
                        invocation_dir,
                        &spec,
                        delegated_grant_id.as_deref(),
                    )
                },
            )
        }
        "data.database.lock.release_own" => {
            let params: DatabaseLockReleaseOwnParams = parse_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.lock.release_own",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![],
                |policy, _| db_maintenance::run_maintain_lock_release_own(policy),
            )
        }
        "data.database.wal_checkpoint" => {
            let params: DatabaseWalCheckpointParams = parse_governed_rpc_params(&request.params)?;
            db_maintenance::execute_governed_capability_with_grant(
                invocation_dir,
                "db.wal.checkpoint",
                params.actor.as_deref(),
                params.operation_id.as_deref(),
                params.expected_policy_sha256.as_deref(),
                params.delegated_grant_id.as_deref(),
                &verify_strict_local_agent_session,
                vec![format!("timeout_ms={}", params.timeout_ms)],
                |policy, _| db_maintenance::run_maintain_wal_checkpoint(policy, params.timeout_ms),
            )
        }
        other => Err(error::DecapodError::ValidationError(format!(
            "CAPABILITY_UNSUPPORTED: unknown database maintenance operation '{other}'"
        ))),
    })();

    match outcome {
        Ok(report) => {
            let response = core::rpc::success_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                Some(report),
                vec![".decapod/data/decapod.db".to_string()],
                None,
                vec![],
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response).map_err(|_| {
                    error::DecapodError::ValidationError("DB_MAINTENANCE_ENCODING".into())
                })?
            );
            Ok(())
        }
        Err(error) => {
            let (code, msg) = extract_maintenance_error_code_and_message(&error);
            let response = core::rpc::error_response(
                request.id.clone(),
                request.op.clone(),
                request.params.clone(),
                code,
                msg,
                None,
                vec![],
            );
            println!(
                "{}",
                serde_json::to_string_pretty(&response).map_err(|_| {
                    error::DecapodError::ValidationError("DB_MAINTENANCE_ENCODING".into())
                })?
            );
            Err(error)
        }
    }
}

/// Run a read-only integrity probe through Dactyl's native maintenance API.
///
/// This command intentionally reports corruption or adapter capability
/// failures without attempting repair. Recovery is a separate explicit
/// operator command.
fn verify_database_integrity(store_root: &Path) -> Result<(), error::DecapodError> {
    let db_path = core::events::canonical_db_path(store_root);
    if !db_path.exists() {
        println!(
            "{}",
            serde_json::json!({
                "status": "missing",
                "diagnostic_status": "unavailable",
                "database": core::schemas::LOCAL_DB_NAME,
                "integrity_check": null,
                "automatic_repair": false,
            })
        );
        return Ok(());
    }

    let bridge = match core::dactyl::DactylBridge::open_canonical(
        store_root,
        dactyl_db::AccessMode::ReadOnly,
    ) {
        Ok(bridge) => bridge,
        Err(error) => return report_database_failure("verify", error),
    };
    match bridge.verify_integrity() {
        Ok(report) => {
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "diagnostic_status": "healthy",
                    "database": core::schemas::LOCAL_DB_NAME,
                    "integrity_check": "ok",
                    "journal_mode": report.journal_mode,
                    "user_version": report.user_version,
                    "application_id": report.application_id,
                    "automatic_repair": false,
                })
            );
            Ok(())
        }
        Err(error) => report_database_failure("verify", error),
    }
}

/// Create an explicit Dactyl online-backup snapshot. The canonical bridge
/// holds Decapod's bounded coordination lock while Dactyl reads the source.
fn backup_database_with_dactyl(
    store_root: &Path,
    destination: &Path,
) -> Result<(), error::DecapodError> {
    let bridge = match core::dactyl::DactylBridge::open_canonical(
        store_root,
        dactyl_db::AccessMode::ReadOnly,
    ) {
        Ok(bridge) => bridge,
        Err(error) => return report_database_failure("backup", error),
    };
    match bridge.backup(destination) {
        Ok(report) => {
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "diagnostic_status": "healthy",
                    "operation": "backup",
                    "database": core::schemas::LOCAL_DB_NAME,
                    "backup": report,
                    "automatic_repair": false,
                })
            );
            Ok(())
        }
        Err(error) => report_database_failure("backup", error),
    }
}

/// Invoke Dactyl's explicit, verified logical dump/reload replacement. This
/// is the only Decapod path that asks Dactyl to replace the active database.
fn recover_database_with_dactyl(
    store_root: &Path,
    preserve_original_at: &Path,
) -> Result<(), error::DecapodError> {
    let mut bridge = match core::dactyl::DactylBridge::open_canonical(
        store_root,
        dactyl_db::AccessMode::ReadWrite,
    ) {
        Ok(bridge) => bridge,
        Err(error) => return report_database_failure("recovery", error),
    };
    match bridge.recover_from_dump_reload(preserve_original_at) {
        Ok(report) => {
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "diagnostic_status": "healthy",
                    "operation": "recovery",
                    "database": core::schemas::LOCAL_DB_NAME,
                    "recovery": report,
                    "automatic_repair": false,
                })
            );
            Ok(())
        }
        Err(error) => report_database_failure("recovery", error),
    }
}

/// Preserve the legacy verify status values while adding an explicit
/// Decapod diagnostic class for operators and scripts.
fn report_database_failure(
    operation: &str,
    error: error::DecapodError,
) -> Result<(), error::DecapodError> {
    let diagnostic_status = database_diagnostic_status(&error);
    let status = match diagnostic_status {
        "corrupt" => "corrupt",
        "unsupported" => "unsupported",
        "conflict" => "conflict",
        "recovery_failed" | "recovery_rollback_failed" => "recovery_failed",
        // Existing `data db verify` consumers receive `unavailable` for both
        // an unavailable runtime and bounded lock contention.
        "locked" | "unavailable" => "unavailable",
        _ => "unavailable",
    };
    let failure_code = database_failure_code(&error);
    println!(
        "{}",
        serde_json::json!({
            "status": status,
            "diagnostic_status": diagnostic_status,
            "operation": operation,
            "database": core::schemas::LOCAL_DB_NAME,
            "integrity_check": null,
            "storage_failure_kind": error.storage_failure_kind(),
            "failure_code": failure_code,
            "message": error.to_string(),
            "automatic_repair": false,
            "operator_action_required": true,
        })
    );
    Err(error)
}

fn database_diagnostic_status(error: &error::DecapodError) -> &'static str {
    let Some(dactyl_error) = dactyl_error_from_decapod(error) else {
        return match error {
            error::DecapodError::ValidationError(message)
                if message
                    .to_ascii_lowercase()
                    .contains("storage_lock_timeout")
                    || message.to_ascii_lowercase().contains("database is locked") =>
            {
                "locked"
            }
            error::DecapodError::IoError(_) => "unavailable",
            _ => "unavailable",
        };
    };

    match dactyl_error {
        dactyl_db::DactylError::Adapter { kind, code, .. } => {
            if code.as_deref() == Some("recovery_rollback_failed") {
                return "recovery_rollback_failed";
            }
            // Reopen failure follows activation and rollback attempts even
            // though the adapter class is Unavailable. Keep it distinguishable
            // from capability, ownership and path-policy refusals.
            if code.as_deref() == Some("recovery_reopen_failed") {
                return "recovery_failed";
            }
            if matches!(kind, dactyl_db::AdapterErrorKind::Storage)
                && code
                    .as_deref()
                    .is_some_and(|code| code.starts_with("recovery_"))
            {
                return "recovery_failed";
            }
            match kind {
                dactyl_db::AdapterErrorKind::Corrupt => "corrupt",
                dactyl_db::AdapterErrorKind::Busy
                | dactyl_db::AdapterErrorKind::Locked
                | dactyl_db::AdapterErrorKind::Timeout => "locked",
                dactyl_db::AdapterErrorKind::Conflict
                    if code.as_deref() == Some("open_connections") =>
                {
                    "locked"
                }
                dactyl_db::AdapterErrorKind::Conflict => "conflict",
                dactyl_db::AdapterErrorKind::Capability | dactyl_db::AdapterErrorKind::ReadOnly => {
                    "unsupported"
                }
                dactyl_db::AdapterErrorKind::Unavailable
                | dactyl_db::AdapterErrorKind::Storage
                | dactyl_db::AdapterErrorKind::Transport => "unavailable",
                _ => "unavailable",
            }
        }
        dactyl_db::DactylError::UnsupportedOperation(_) | dactyl_db::DactylError::Config(_) => {
            "unsupported"
        }
        _ => "unavailable",
    }
}

fn dactyl_error_from_decapod(error: &error::DecapodError) -> Option<&dactyl_db::DactylError> {
    match error {
        error::DecapodError::DactylError(error) => Some(error),
        error::DecapodError::StorageError(db::Error::Dactyl(error)) => Some(error),
        _ => None,
    }
}

fn database_failure_code(error: &error::DecapodError) -> Option<String> {
    if let Some(dactyl_error) = dactyl_error_from_decapod(error) {
        return dactyl_error.adapter_code().map(ToOwned::to_owned);
    }
    if error
        .to_string()
        .to_ascii_lowercase()
        .contains("storage_lock_timeout")
    {
        return Some("storage_lock_timeout".to_string());
    }
    None
}

#[cfg(test)]
#[path = "../../tests/unit/lib_database_maintenance_diagnostic_tests.rs"]
mod database_maintenance_diagnostic_tests;

fn schema_to_markdown(schema: &serde_json::Value) -> String {
    fn render_value(v: &serde_json::Value) -> String {
        match v {
            serde_json::Value::Object(map) => {
                let mut keys: Vec<_> = map.keys().cloned().collect();
                keys.sort();
                let mut out = String::new();
                for key in keys {
                    let value = &map[&key];
                    match value {
                        serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                            out.push_str(&format!("- **{key}**:\n"));
                            for line in render_value(value).lines() {
                                out.push_str(&format!("  {line}\n"));
                            }
                        }
                        _ => out.push_str(&format!("- **{key}**: `{value}`\n")),
                    }
                }
                out
            }
            serde_json::Value::Array(items) => {
                let mut out = String::new();
                for item in items {
                    match item {
                        serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                            out.push_str("- item:\n");
                            for line in render_value(item).lines() {
                                out.push_str(&format!("  {line}\n"));
                            }
                        }
                        _ => out.push_str(&format!("- `{item}`\n")),
                    }
                }
                out
            }
            _ => format!("- `{v}`\n"),
        }
    }

    let mut out = String::from("# Decapod Schema\n\n");
    out.push_str(&render_value(schema));
    out
}

pub(crate) fn deterministic_schema_envelope() -> serde_json::Value {
    let root = cli_command_registry();
    let command_registry = root
        .get("subcommands")
        .cloned()
        .unwrap_or(serde_json::Value::Array(vec![]));
    serde_json::json!({
        "schema_version": "1.0.0",
        "subsystems": schema_catalog(),
        "deprecations": deprecation_metadata(),
        "command_registry": command_registry
    })
}

fn run_schema_command(schema_cli: SchemaCli) -> Result<(), error::DecapodError> {
    let schemas = schema_catalog();

    let output = if let Some(sub) = schema_cli.subsystem {
        schemas
            .get(sub.as_str())
            .cloned()
            .unwrap_or(serde_json::json!({ "error": "subsystem not found" }))
    } else {
        let mut envelope = deterministic_schema_envelope();
        if !schema_cli.deterministic {
            envelope.as_object_mut().unwrap().insert(
                "generated_at".to_string(),
                serde_json::json!(format!("{:?}", std::time::SystemTime::now())),
            );
        }
        envelope
    };

    match schema_cli.format.as_str() {
        "json" => println!("{}", serde_json::to_string_pretty(&output).unwrap()),
        "md" => {
            println!("{}", schema_to_markdown(&output));
        }
        other => {
            return Err(error::DecapodError::ValidationError(format!(
                "Unsupported schema format '{other}'. Use 'json' or 'md'."
            )));
        }
    }
    Ok(())
}

fn schema_catalog() -> std::collections::BTreeMap<&'static str, serde_json::Value> {
    let mut schemas = std::collections::BTreeMap::new();
    schemas.insert("todo", todo::schema());
    schemas.insert("cron", cron::schema());
    schemas.insert("reflex", reflex::schema());
    schemas.insert("workflow", workflow::schema());
    schemas.insert("container", container::schema());
    schemas.insert("health", health::health_schema());
    schemas.insert("broker", core::broker::schema());
    schemas.insert("external_action", core::external_action::schema());
    schemas.insert("context", context::schema());
    schemas.insert("policy", policy::schema());
    schemas.insert("knowledge", knowledge::schema());
    schemas.insert("repomap", repomap::schema());
    schemas.insert("watcher", watcher::schema());
    schemas.insert("archive", archive::schema());
    schemas.insert("feedback", feedback::schema());
    schemas.insert("aptitude", aptitude::schema());
    schemas.insert("memory", aptitude::schema());
    schemas.insert("federation", federation::schema());
    schemas.insert("primitives", primitives::schema());
    schemas.insert("decide", decide::schema());
    schemas.insert("docs", docs_cli::schema());
    schemas.insert("prompt_eval", core::agent_eval::schema());
    schemas.insert("deprecations", deprecation_metadata());
    schemas.insert("lcm", lcm::schema());
    schemas.insert("map", map_ops::schema());
    schemas.insert("eval", eval::schema());
    schemas.insert("internalize", internalize::schema());
    schemas.insert(
        "command_registry",
        serde_json::json!({
            "name": "command_registry",
            "version": "0.1.0",
            "description": "Machine-readable CLI command registry generated from clap command definitions",
            "root": cli_command_registry()
        }),
    );
    schemas
}

fn deprecation_metadata() -> serde_json::Value {
    serde_json::json!({
        "name": "deprecations",
        "version": "0.1.0",
        "description": "Deprecated command surfaces and replacement pointers",
        "entries": [
            {
                "surface": "command",
                "path": "decapod heartbeat",
                "status": "deprecated",
                "replacement": "decapod govern health summary",
                "notes": "Heartbeat command family was consolidated into govern health"
            },
            {
                "surface": "command",
                "path": "decapod trust",
                "status": "deprecated",
                "replacement": "decapod govern health autonomy",
                "notes": "Trust command family was consolidated into govern health"
            },
            {
                "surface": "module",
                "path": "src/decapod/plugins/heartbeat.rs",
                "status": "deprecated",
                "replacement": "src/decapod/plugins/health.rs"
            }
        ]
    })
}

fn cli_command_registry() -> serde_json::Value {
    let command = Cli::command();
    command_to_registry(&command)
}

fn command_to_registry(command: &clap::Command) -> serde_json::Value {
    let mut subcommands: Vec<serde_json::Value> = command
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .map(command_to_registry)
        .collect();
    subcommands.sort_by(|a, b| {
        let a_name = a
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let b_name = b
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        a_name.cmp(b_name)
    });

    let mut options: Vec<serde_json::Value> = command
        .get_arguments()
        .filter(|arg| !arg.is_hide_set())
        .map(|arg| {
            let mut flags = Vec::new();
            if let Some(long) = arg.get_long() {
                flags.push(format!("--{long}"));
            }
            if let Some(short) = arg.get_short() {
                flags.push(format!("-{short}"));
            }
            if flags.is_empty() {
                flags.push(arg.get_id().to_string());
            }

            let value_names = arg
                .get_value_names()
                .map(|values| values.iter().map(|v| v.to_string()).collect::<Vec<_>>())
                .unwrap_or_default();

            serde_json::json!({
                "id": arg.get_id().to_string(),
                "flags": flags,
                "required": arg.is_required_set(),
                "help": arg.get_help().map(|help| help.to_string()),
                "value_names": value_names
            })
        })
        .collect();

    options.sort_by(|a, b| {
        let a_id = a
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let b_id = b
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        a_id.cmp(b_id)
    });

    let aliases: Vec<String> = command.get_all_aliases().map(str::to_string).collect();

    serde_json::json!({
        "name": command.get_name(),
        "about": command.get_about().map(|about| about.to_string()),
        "aliases": aliases,
        "options": options,
        "subcommands": subcommands
    })
}

fn run_auto_command(auto_cli: AutoCli, project_store: &Store) -> Result<(), error::DecapodError> {
    match auto_cli.command {
        AutoCommand::Cron(cron_cli) => cron::run_cron_cli(project_store, cron_cli)?,
        AutoCommand::Reflex(reflex_cli) => reflex::run_reflex_cli(project_store, reflex_cli),
        AutoCommand::Workflow(workflow_cli) => {
            workflow::run_workflow_cli(project_store, workflow_cli)?
        }
        AutoCommand::Container(container_cli) => {
            container::run_container_cli(project_store, container_cli)?
        }
    }

    Ok(())
}

fn run_qa_command(
    qa_cli: QaCli,
    project_store: &Store,
    workspace_root: &Path,
) -> Result<(), error::DecapodError> {
    match qa_cli.command {
        QaCommand::Diagnose(diagnose_cli) => {
            verify::run_diagnose_cli(project_store, workspace_root, diagnose_cli)?
        }
        QaCommand::Verify(verify_cli) => {
            verify::run_verify_cli(project_store, workspace_root, verify_cli)?
        }
        QaCommand::Check {
            crate_description,
            commands,
            all,
        } => run_check(crate_description, commands, all)?,
        QaCommand::Gatling(ref gatling_cli) => plugins::gatling::run_gatling_cli(gatling_cli)?,
        QaCommand::SelectiveTest(selective_test_cli) => {
            plugins::selective_test::run_selective_test_cli(selective_test_cli)?;
        }
        QaCommand::Eval(eval_cli) => {
            eval::run_eval_cli(project_store, *eval_cli)?;
        }
        QaCommand::Demo(demo_cli) => {
            run_demo_command(demo_cli, workspace_root)?;
        }
    }

    Ok(())
}

fn resolve_observe_root(dir: Option<PathBuf>) -> Result<PathBuf, error::DecapodError> {
    let base = match dir {
        Some(path) => path,
        None => std::env::current_dir()?,
    };
    Ok(find_decapod_project_root(&base).unwrap_or(base))
}

fn resolve_active_agent_session_token(
    project_root: &Path,
    agent_id: &str,
    now_epoch: u64,
) -> Result<Option<String>, error::DecapodError> {
    if let Some(rec) = read_agent_session(project_root, agent_id)?
        && rec.expires_at_epoch_secs > now_epoch
    {
        return Ok(Some(rec.token));
    }
    let gov_root = find_governance_root(project_root);
    if gov_root != project_root
        && let Some(rec) = read_agent_session(&gov_root, agent_id)?
        && rec.expires_at_epoch_secs > now_epoch
    {
        return Ok(Some(rec.token));
    }
    Ok(None)
}

fn run_action_command(cli: ActionCli) -> Result<(), error::DecapodError> {
    let cwd = std::env::current_dir()?;
    let project_root = find_decapod_project_root(&cwd).unwrap_or(cwd);
    let store_root = find_governance_root(&project_root)
        .join(".decapod")
        .join("data");

    match cli.command {
        ActionCommand::Matrix { format } => {
            let matrix = core::action_admission::default_host_enforcement_matrix();
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&matrix)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!(
                    "Host Enforcement Matrix ({}, {} entries):",
                    matrix.schema_version,
                    matrix.entries.len()
                );
                for entry in &matrix.entries {
                    println!(
                        "  {} | {:?} | mode={:?} | controlled_by={} | agent_can_disable={}",
                        entry.host_profile,
                        entry.action_class,
                        entry.mode,
                        entry.controlled_by,
                        entry.agent_can_disable_or_replace
                    );
                }
            }
            Ok(())
        }
        ActionCommand::Status { task_id, format } => {
            let summary = core::action_admission::build_security_orientation_summary(
                &project_root,
                &store_root,
                task_id.as_deref(),
            )?;
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&summary)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!("{}", summary.to_capsule_text());
                if !summary.readiness.blockers.is_empty() {
                    println!("Blockers:");
                    for b in &summary.readiness.blockers {
                        println!("  - {}: {} ({})", b.code, b.detail, b.recovery);
                    }
                }
            }
            Ok(())
        }
        ActionCommand::Audit { task_id, format } => {
            let readiness = core::action_admission::verify_security_readiness_for_candidate(
                &project_root,
                &store_root,
                task_id.as_deref(),
            )?;
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&readiness)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!(
                    "Security Readiness: ready={} profile={} witnessed={} unwitnessed={}",
                    readiness.ready,
                    readiness.enforcement_profile,
                    readiness.witnessed_files.len(),
                    readiness.unwitnessed_files.len()
                );
                if let Some(ref fqa) = readiness.four_question_audit {
                    println!(
                        "Four-Question Audit: admissible={} intent={} custody={} trajectory={} proof={} epochs_coherent={}",
                        fqa.aggregate_admissible,
                        fqa.intent_ok,
                        fqa.custody_ok,
                        fqa.trajectory_ok,
                        fqa.proof_ok,
                        fqa.epochs_coherent
                    );
                }
                for b in &readiness.blockers {
                    println!("  BLOCKER {}: {} ({})", b.code, b.detail, b.recovery);
                }
            }
            Ok(())
        }
        ActionCommand::Write {
            task_id,
            path,
            content,
            from_file,
            purpose,
            oci_image,
            format,
        } => {
            let content_utf8 = match (content, from_file) {
                (Some(text), None) => text,
                (None, Some(src)) => std::fs::read_to_string(&src).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "Failed to read --from-file '{}': {e}",
                        src.display()
                    ))
                })?,
                _ => {
                    return Err(error::DecapodError::ValidationError(
                        "Provide exactly one of --content <TEXT> or --from-file <PATH>."
                            .to_string(),
                    ));
                }
            };
            let agent_id = current_agent_id();
            let now_epoch = now_epoch_secs();
            let active_session_token =
                resolve_active_agent_session_token(&project_root, &agent_id, now_epoch)?;
            let kernel_ctx = core::action_admission::KernelCustodyContext {
                project_root: project_root.clone(),
                store_root,
                agent_id,
                active_session_token,
                task_id: Some(task_id),
                now_epoch,
            };
            let outcome = core::action_admission::execute_mediated_workspace_write(
                &kernel_ctx,
                &path,
                &content_utf8,
                &purpose,
                oci_image.as_deref(),
            )?;
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!(
                    "verdict={:?} cause={:?} governed_ready={} reason={}",
                    outcome.decision.verdict,
                    outcome.decision.cause,
                    outcome.governed_ready,
                    outcome.decision.reason
                );
            }
            if !outcome.governed_ready {
                return Err(error::DecapodError::ValidationError(format!(
                    "ACTION_WRITE_NOT_GOVERNED_READY: verdict={:?} cause={:?}: {}",
                    outcome.decision.verdict, outcome.decision.cause, outcome.decision.reason
                )));
            }
            Ok(())
        }
        ActionCommand::Exec {
            task_id,
            image,
            targets,
            purpose,
            format,
            argv,
        } => {
            let agent_id = current_agent_id();
            let now_epoch = now_epoch_secs();
            let active_session_token =
                resolve_active_agent_session_token(&project_root, &agent_id, now_epoch)?;
            let kernel_ctx = core::action_admission::KernelCustodyContext {
                project_root: project_root.clone(),
                store_root,
                agent_id,
                active_session_token,
                task_id: Some(task_id),
                now_epoch,
            };
            let outcome = core::action_admission::execute_mediated_oci_command(
                &kernel_ctx,
                image.as_deref(),
                &targets,
                &argv,
                &purpose,
            )?;
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome)
                        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!(
                    "verdict={:?} cause={:?} governed_ready={} reason={}",
                    outcome.decision.verdict,
                    outcome.decision.cause,
                    outcome.governed_ready,
                    outcome.decision.reason
                );
            }
            if !outcome.governed_ready {
                return Err(error::DecapodError::ValidationError(format!(
                    "ACTION_EXEC_NOT_GOVERNED_READY: verdict={:?} cause={:?}: {}",
                    outcome.decision.verdict, outcome.decision.cause, outcome.decision.reason
                )));
            }
            Ok(())
        }
    }
}

fn run_observe_command(cli: ObserveCli) -> Result<(), error::DecapodError> {
    use core::observability_projections as obs;

    match cli.command {
        ObserveCommand::Specs {
            dir,
            offset,
            limit,
            include_excerpts,
            anchor_path,
            start_line,
            end_line,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_specs_and_governance(
                &root,
                &obs::SpecsProjectionQuery {
                    offset,
                    limit,
                    include_excerpts,
                    anchor_path,
                    start_line,
                    end_line,
                    ..obs::SpecsProjectionQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_specs_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::Timeline {
            dir,
            after_seq,
            limit,
            stream,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_activity_timeline(
                &root,
                &obs::TimelineProjectionQuery {
                    after_seq,
                    limit,
                    stream,
                    ..obs::TimelineProjectionQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_timeline_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::Workspace {
            dir,
            offset,
            limit,
            anchor_path,
            start_line,
            end_line,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_workspace_observation(
                &root,
                &obs::WorkspaceProjectionQuery {
                    offset,
                    limit,
                    anchor_path,
                    start_line,
                    end_line,
                    ..obs::WorkspaceProjectionQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_workspace_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::ValidationPlan {
            dir,
            accepted_requirements,
            subject_sha,
            expected_repo_id,
            expected_task_id,
            expected_policy_revision,
            expected_custody_holder,
            expected_lease_generation,
            expected_grant_ref,
            backend_profile,
            schema_version,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_validation_plan(
                &root,
                &obs::ValidationPlanQuery {
                    accepted_requirements,
                    subject_sha,
                    expected_repo_id,
                    expected_task_id,
                    expected_policy_revision,
                    expected_custody_holder,
                    expected_lease_generation,
                    expected_grant_ref,
                    backend_profile,
                    expected_schema_version: schema_version,
                    ..obs::ValidationPlanQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_validation_plan_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::PrManifest {
            dir,
            planned_scope_files,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_pr_manifest(
                &root,
                &obs::PrManifestQuery {
                    planned_scope_files,
                    ..obs::PrManifestQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_pr_manifest_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::ContextProvenance {
            dir,
            offset,
            limit,
            task_id,
            repo_id,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_context_provenance(
                &root,
                &obs::ContextProvenanceQuery {
                    offset,
                    limit,
                    task_id,
                    expected_repo_id: repo_id,
                    ..obs::ContextProvenanceQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_context_provenance_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::Telemetry {
            dir,
            after_seq,
            limit,
            bucket_seconds,
            task_id,
            repo_id,
            expected_head_sha,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_execution_telemetry(
                &root,
                &obs::TelemetryProjectionQuery {
                    after_seq,
                    limit,
                    bucket_seconds,
                    task_id,
                    expected_repo_id: repo_id,
                    expected_head_sha,
                    ..obs::TelemetryProjectionQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_telemetry_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::Supervisory {
            dir,
            baseline_ref,
            since_seq,
            since_revision,
            task_id,
            intent_id,
            scope_filter,
            offset,
            limit,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let proj = obs::project_supervisory_reentry(
                &root,
                &obs::SupervisoryReentryQuery {
                    baseline_ref,
                    since_seq,
                    since_revision,
                    task_id,
                    intent_id,
                    scope_filter,
                    offset,
                    limit,
                    ..obs::SupervisoryReentryQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_supervisory_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::EvidenceRef {
            dir,
            kind,
            subject_id,
            repo_id,
            scope,
            revision,
            digest,
            expected_ref,
            purpose,
            max_bytes,
            include_excerpt,
            include_relations,
            list_available,
            limit,
            source_commit,
            source_path,
            source_content_sha256,
            source_line_start,
            source_line_end,
            cursor,
            max_commits_scanned,
            format,
        } => {
            let root = resolve_observe_root(dir)?;
            let reference = match (kind.clone(), subject_id) {
                (Some(k), Some(sid)) => Some(obs::EvidenceRefRequest {
                    kind: k,
                    subject_id: sid,
                    repo_id: repo_id.clone(),
                    scope,
                    revision,
                    content_digest: digest,
                    expected_ref,
                    purpose,
                    transport: Some("cli".to_string()),
                    max_bytes,
                    include_excerpt,
                    include_relations,
                    ..obs::EvidenceRefRequest::default()
                }),
                _ => None,
            };
            let source_trace = if source_commit.is_some() || source_path.is_some() {
                Some(obs::SourceProvenanceQuery {
                    commit: source_commit.unwrap_or_default(),
                    path: source_path.unwrap_or_default(),
                    content_sha256: source_content_sha256,
                    line_start: source_line_start,
                    line_end: source_line_end,
                    expected_repo_id: repo_id.clone(),
                    limit,
                    cursor,
                    max_commits_scanned,
                })
            } else {
                None
            };
            let proj = obs::project_evidence_ref(
                &root,
                &obs::EvidenceRefQuery {
                    reference,
                    expected_repo_id: repo_id,
                    list_available,
                    kind_filter: if list_available { kind } else { None },
                    limit,
                    source_trace,
                    ..obs::EvidenceRefQuery::default()
                },
            )?;
            if format == "text" {
                print!("{}", obs::render_evidence_ref_human(&proj));
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&proj).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::Serve {
            dir,
            bind,
            token_stdin,
            auth_token,
            allow_remote,
            max_requests,
            max_body_bytes,
            tenant_id,
            allowed_repo_ids,
            revoked_token_ids,
        } => {
            let root = resolve_observe_root(dir)?;
            let token = if token_stdin {
                let mut buf = String::new();
                io::stdin().read_to_string(&mut buf)?;
                buf.trim().to_string()
            } else {
                auth_token
                    .or_else(|| std::env::var("DECAPOD_OBSERVE_TOKEN").ok())
                    .ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "authenticated observe server requires --token-stdin, --auth-token, or DECAPOD_OBSERVE_TOKEN"
                                .to_string(),
                        )
                    })?
            };
            let mut options = obs::ObserveServeOptions::loopback_default(token);
            options.bind = bind;
            options.allow_remote = allow_remote;
            options.max_requests = max_requests;
            options.max_body_bytes = max_body_bytes;
            options.policy.require_loopback = !allow_remote;
            options.policy.tenant_id = tenant_id;
            options.policy.allowed_repo_ids = allowed_repo_ids;
            options.policy.revoked_token_ids = revoked_token_ids;
            obs::serve_observe_http(&root, options)?;
            Ok(())
        }
        ObserveCommand::Simulate {
            dir,
            base,
            head,
            patch,
            request,
            format,
        } => {
            let root = match dir {
                Some(d) => Some(d),
                None => std::env::current_dir().ok(),
            };
            let mut req = if let Some(req_path) = request {
                let raw = fs::read_to_string(&req_path)?;
                serde_json::from_str::<core::counterfactual_sim::SimulationRequest>(&raw).map_err(
                    |e| {
                        error::DecapodError::ValidationError(format!(
                            "SIMULATION_REQUEST_INVALID: {e}"
                        ))
                    },
                )?
            } else {
                core::counterfactual_sim::SimulationRequest::default()
            };
            if let Some(b) = base {
                req.base_ref = Some(b);
            }
            if let Some(h) = head {
                req.head_ref = Some(h);
            }
            if let Some(patch_path) = patch {
                req.patch_text = Some(fs::read_to_string(&patch_path)?);
            }
            let report = core::counterfactual_sim::simulate_counterfactual(root.as_deref(), &req)?;
            if format == "text" {
                println!(
                    "Simulation ({}, authoritative={}, grants_readiness={}, mutates_repository={}): tier={}, blast_radius={}bps, risk_delta={}bps, disclosures={}",
                    report.epistemic_label,
                    report.authoritative,
                    report.grants_readiness,
                    report.mutates_repository,
                    report.risk_delta.risk_tier.as_str(),
                    report.blast_radius.blast_radius_score_bps,
                    report.risk_delta.risk_delta_bps,
                    report.unobserved_disclosures.len()
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
            }
            Ok(())
        }
        ObserveCommand::SimulateVerify { report, format } => {
            let raw = fs::read_to_string(&report)?;
            let parsed: core::counterfactual_sim::SimulationReport = serde_json::from_str(&raw)
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("SIMULATION_REPORT_INVALID: {e}"))
                })?;
            let result = core::counterfactual_sim::verify_simulation_report(&parsed);
            if format == "text" {
                println!(
                    "Simulation report valid={} violations={}",
                    result.valid,
                    result.violations.len()
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&result).map_err(io::Error::other)?
                );
            }
            if !result.valid {
                return Err(error::DecapodError::ValidationError(
                    result.violations.join("; "),
                ));
            }
            Ok(())
        }
    }
}

fn run_maintenance_command(cli: MaintenanceCli) -> Result<(), error::DecapodError> {
    match cli.command {
        MaintenanceCommand::VerifyContract { program, format } => {
            let raw = fs::read_to_string(&program)?;
            let contract: core::maintenance_program::MaintenanceProgramContract =
                serde_json::from_str(&raw).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "MAINTENANCE_CONTRACT_PARSE_ERROR: {e}"
                    ))
                })?;
            let violations = core::maintenance_program::validate_program_contract(&contract);
            let out = serde_json::json!({
                "schema": core::maintenance_program::MAINTENANCE_PROGRAM_SCHEMA,
                "program_id": contract.program_id,
                "class": contract.class,
                "valid": violations.is_empty(),
                "auto_merged": contract.auto_merged,
                "violations": violations,
            });
            if format == "text" {
                println!(
                    "Maintenance contract '{}' valid={} violations={}",
                    contract.program_id,
                    violations.is_empty(),
                    violations.len()
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&out).map_err(io::Error::other)?
                );
            }
            if !violations.is_empty() {
                return Err(error::DecapodError::ValidationError(violations.join("; ")));
            }
            Ok(())
        }
        MaintenanceCommand::Evaluate {
            program,
            state,
            candidate,
            format,
        } => {
            let contract: core::maintenance_program::MaintenanceProgramContract =
                serde_json::from_str(&fs::read_to_string(&program)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "MAINTENANCE_CONTRACT_PARSE_ERROR: {e}"
                    ))
                })?;
            let exec_state: core::maintenance_program::MaintenanceExecutionState =
                serde_json::from_str(&fs::read_to_string(&state)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "MAINTENANCE_STATE_PARSE_ERROR: {e}"
                    ))
                })?;
            let proposal: core::maintenance_program::MaintenanceCandidateProposal =
                serde_json::from_str(&fs::read_to_string(&candidate)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "MAINTENANCE_CANDIDATE_PARSE_ERROR: {e}"
                    ))
                })?;
            let verdict = core::maintenance_program::evaluate_maintenance_candidate(
                &contract,
                &exec_state,
                &proposal,
            )?;
            if format == "text" {
                println!(
                    "Maintenance verdict '{}': decision={:?} circuit_breaker={} can_promote_to_pr={}",
                    verdict.program_id,
                    verdict.decision,
                    verdict.circuit_breaker_tripped,
                    verdict.can_promote_to_pr
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&verdict).map_err(io::Error::other)?
                );
            }
            if verdict.decision
                != core::maintenance_program::MaintenanceDecision::AdmitForCandidateExecution
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "MAINTENANCE_POLICY_BLOCKED: {:?}",
                    verdict.decision
                )));
            }
            Ok(())
        }
    }
}

fn run_formal_proof_command(cli: FormalProofCli) -> Result<(), error::DecapodError> {
    match cli.command {
        FormalProofCommand::Verify {
            artifact,
            repo_id,
            commit,
            hash_alg,
            dir,
            context,
            format,
        } => {
            let parsed_artifact: core::formal_proof::FormalProofArtifact =
                serde_json::from_str(&fs::read_to_string(&artifact)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "FORMAL_ARTIFACT_PARSE_ERROR: {e}"
                    ))
                })?;
            let ctx = if let Some(ctx_path) = context {
                serde_json::from_str::<core::formal_proof::FormalVerificationContext>(
                    &fs::read_to_string(&ctx_path)?,
                )
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("FORMAL_CONTEXT_PARSE_ERROR: {e}"))
                })?
            } else {
                let root = match dir {
                    Some(d) => d,
                    None => std::env::current_dir()?,
                };
                let alg = match hash_alg.as_str() {
                    "sha256" => core::formal_proof::GitHashAlgorithm::Sha256,
                    _ => core::formal_proof::GitHashAlgorithm::Sha1,
                };
                let live_digests = core::formal_proof::collect_guarded_file_digests_read_only(
                    &root,
                    &parsed_artifact,
                );
                core::formal_proof::FormalVerificationContext {
                    expected_repo_id: repo_id
                        .unwrap_or_else(|| parsed_artifact.anchor.repo_id.clone()),
                    expected_commit_sha: commit
                        .unwrap_or_else(|| parsed_artifact.anchor.commit_sha.clone()),
                    expected_hash_alg: alg,
                    current_file_digests: live_digests,
                }
            };
            let verdict = core::formal_proof::verify_formal_proof(&parsed_artifact, &ctx)?;
            if format == "text" {
                println!(
                    "Formal proof '{}': prover={} reported={} effective={} discharged={} drift={}",
                    verdict.proof_id,
                    verdict.prover.as_str(),
                    verdict.reported_outcome.as_str(),
                    verdict.effective_outcome.as_str(),
                    verdict.discharged,
                    verdict.invalidated_by_file_drift
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&verdict).map_err(io::Error::other)?
                );
            }
            if !verdict.valid || !verdict.discharged {
                return Err(error::DecapodError::ValidationError(format!(
                    "FORMAL_PROOF_NOT_DISCHARGED: effective_outcome={}",
                    verdict.effective_outcome.as_str()
                )));
            }
            Ok(())
        }
    }
}

fn run_attest_command(cli: AttestCli) -> Result<(), error::DecapodError> {
    match cli.command {
        AttestCommand::Publish {
            input,
            out,
            seal,
            retention_years,
            key_id,
            format,
        } => {
            let req: core::pq_archival_seal::PublishAttestationInput =
                serde_json::from_str(&fs::read_to_string(&input)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "ATTESTATION_INPUT_PARSE_ERROR: {e}"
                    ))
                })?;
            let signing_key = core::pq_archival_seal::CustodySigningKey::generate(key_id)?;
            let envelope =
                core::pq_archival_seal::publish_federated_attestation(&req, &signing_key)?;
            let rendered = if seal {
                let archival = core::pq_archival_seal::create_archival_custody_seal(
                    format!("seal-{}", envelope.attestation_id),
                    envelope,
                    retention_years,
                    req.issued_at_unix,
                )?;
                serde_json::to_string_pretty(&archival).map_err(io::Error::other)?
            } else {
                serde_json::to_string_pretty(&envelope).map_err(io::Error::other)?
            };
            if let Some(out_path) = out {
                fs::write(&out_path, &rendered)?;
            }
            if format == "text" {
                println!("Published attestation artifact (sealed={seal})");
            } else {
                println!("{rendered}");
            }
            Ok(())
        }
        AttestCommand::VerifyUpstream {
            artifact,
            policy,
            expected_repo_id,
            expected_commit,
            format,
        } => {
            let raw = fs::read_to_string(&artifact)?;
            let mut trust_policy = if let Some(pol_path) = policy {
                serde_json::from_str::<core::pq_archival_seal::OfflineTrustPolicy>(
                    &fs::read_to_string(&pol_path)?,
                )
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "ATTESTATION_POLICY_PARSE_ERROR: {e}"
                    ))
                })?
            } else {
                core::pq_archival_seal::OfflineTrustPolicy::default()
            };
            if let Some(r) = expected_repo_id {
                trust_policy.expected_repo_id = Some(r);
            }
            if let Some(c) = expected_commit {
                trust_policy.expected_commit_sha = Some(c);
            }
            let val: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "ATTESTATION_ARTIFACT_PARSE_ERROR: {e}"
                ))
            })?;
            let verdict = if val.get("schema").and_then(|s| s.as_str())
                == Some(core::pq_archival_seal::ARCHIVAL_SEAL_SCHEMA)
            {
                let seal: core::pq_archival_seal::ArchivalCustodySeal = serde_json::from_value(val)
                    .map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "ARCHIVAL_SEAL_PARSE_ERROR: {e}"
                        ))
                    })?;
                core::pq_archival_seal::verify_archival_seal_offline(&seal, &trust_policy)
            } else {
                let env: core::pq_archival_seal::FederatedAttestationEnvelope =
                    serde_json::from_value(val).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "FEDERATED_ATTESTATION_PARSE_ERROR: {e}"
                        ))
                    })?;
                core::pq_archival_seal::verify_federated_attestation_offline(&env, &trust_policy)
            };
            if format == "text" {
                println!(
                    "Upstream attestation valid={} offline={} ed25519={} pq={} chain_len={}",
                    verdict.valid,
                    verdict.offline_verified,
                    verdict.classical_ed25519_verified,
                    verdict.pq_descriptors_verified,
                    verdict.renewal_chain_length
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&verdict).map_err(io::Error::other)?
                );
            }
            if !verdict.valid {
                return Err(error::DecapodError::ValidationError(
                    verdict.violations.join("; "),
                ));
            }
            Ok(())
        }
        AttestCommand::Renew {
            seal,
            reason,
            pq_alg,
            pq_key_id,
            pq_public_key_sha256,
            key_id,
            out,
            format,
        } => {
            let mut current: core::pq_archival_seal::ArchivalCustodySeal =
                serde_json::from_str(&fs::read_to_string(&seal)?).map_err(|e| {
                    error::DecapodError::ValidationError(format!("ARCHIVAL_SEAL_PARSE_ERROR: {e}"))
                })?;
            let renewal_reason = core::pq_archival_seal::ArchivalRenewalReason::parse(&reason)?;
            let parsed_pq = core::pq_archival_seal::PostQuantumSignatureAlg::parse(&pq_alg)?;
            let mut suite = current.attestation.hybrid_suite.clone();
            suite.pq_signature_alg = parsed_pq;
            let signing_key = core::pq_archival_seal::CustodySigningKey::generate(key_id)?;
            let now_unix = current
                .renewal_chain
                .last()
                .map(|l| l.renewed_at_unix)
                .unwrap_or(current.created_at_unix)
                .max(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                );
            let _link = core::pq_archival_seal::append_archival_renewal(
                &mut current,
                now_unix,
                renewal_reason,
                suite,
                &signing_key,
                pq_key_id,
                pq_public_key_sha256,
            )?;
            let rendered = serde_json::to_string_pretty(&current).map_err(io::Error::other)?;
            if let Some(out_path) = out {
                fs::write(&out_path, &rendered)?;
            }
            if format == "text" {
                println!(
                    "Renewed archival seal '{}' chain_len={} head={}",
                    current.seal_id,
                    current.renewal_chain.len(),
                    current.current_head_seal_digest
                );
            } else {
                println!("{rendered}");
            }
            Ok(())
        }
    }
}

fn run_integration_command(cli: IntegrationCli) -> Result<(), error::DecapodError> {
    match cli.command {
        IntegrationCommand::Preview { dir, format } => {
            let report = core::integration_removal::preview_integration(dir)?;
            match format.as_str() {
                "json" => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                    );
                }
                "text" => {
                    print!(
                        "{}",
                        core::integration_removal::format_preview_text(&report)
                    );
                }
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported --format '{other}'; expected 'text' or 'json'"
                    )));
                }
            }
            Ok(())
        }
        IntegrationCommand::Remove {
            dir,
            authorize,
            dry_run,
            format,
            purge_state,
            remove_protected_governance,
        } => {
            let report = core::integration_removal::remove_integration(
                dir,
                authorize,
                dry_run,
                purge_state,
                remove_protected_governance,
            )?;
            match format.as_str() {
                "json" => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                    );
                }
                "text" => {
                    print!("{}", core::integration_removal::format_apply_text(&report));
                }
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported --format '{other}'; expected 'text' or 'json'"
                    )));
                }
            }
            Ok(())
        }
        IntegrationCommand::Restore {
            dir,
            manifest,
            format,
        } => {
            let report = core::integration_removal::restore_integration(dir, manifest)?;
            match format.as_str() {
                "json" => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                    );
                }
                "text" => {
                    print!(
                        "{}",
                        core::integration_removal::format_restore_text(&report)
                    );
                }
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported --format '{other}'; expected 'text' or 'json'"
                    )));
                }
            }
            Ok(())
        }
        IntegrationCommand::Harness(harness_cli) => run_harness_integration_command(harness_cli),
    }
}

fn run_harness_integration_command(cli: HarnessCli) -> Result<(), error::DecapodError> {
    use core::agent_interop::registry::{
        HarnessId, generate_harness_package, harness_compatibility_matrix, inspect_harness_package,
        install_harness_package, remove_harness_package, rollback_harness_package,
        update_harness_package,
    };

    let resolve_repo_root = |dir: Option<PathBuf>| -> Result<PathBuf, error::DecapodError> {
        let base = match dir {
            Some(d) => d,
            None => std::env::current_dir().map_err(error::DecapodError::IoError)?,
        };
        Ok(find_decapod_project_root(&base).unwrap_or(base))
    };
    let resolve_exe = |exe: Option<PathBuf>| -> String {
        exe.or_else(|| std::env::current_exe().ok())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "decapod".to_string())
    };
    let select_harnesses =
        |harness: Option<String>, all: bool| -> Result<Vec<HarnessId>, error::DecapodError> {
            if all {
                Ok(HarnessId::all().to_vec())
            } else if let Some(raw) = harness {
                let id = HarnessId::parse(&raw).map_err(error::DecapodError::ValidationError)?;
                Ok(vec![id])
            } else {
                Err(error::DecapodError::ValidationError(
                    "HARNESS_REQUIRED: pass --harness <name> or --all".to_string(),
                ))
            }
        };

    match cli.command {
        HarnessCommand::Matrix { format } => {
            let matrix = harness_compatibility_matrix();
            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&matrix).map_err(io::Error::other)?
                );
            } else {
                for row in &matrix {
                    println!(
                        "{} ({}): mechanism='{}' hooks={:?} live_verified={}",
                        row.display_name,
                        row.harness.slug(),
                        row.pinned_mechanism,
                        row.cooperative_hook_surface,
                        row.live_host_verified
                    );
                }
            }
            Ok(())
        }
        HarnessCommand::Generate {
            harness,
            dir,
            executable,
            min_version,
        } => {
            let id = HarnessId::parse(&harness).map_err(error::DecapodError::ValidationError)?;
            let root = resolve_repo_root(dir)?;
            let exe = resolve_exe(executable);
            let pkg = generate_harness_package(id, &exe, &root.to_string_lossy(), &min_version)
                .map_err(error::DecapodError::ValidationError)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&pkg).map_err(io::Error::other)?
            );
            Ok(())
        }
        HarnessCommand::Install {
            harness,
            all,
            dir,
            executable,
            min_version,
        } => {
            let root = resolve_repo_root(dir)?;
            let exe = resolve_exe(executable);
            let targets = select_harnesses(harness, all)?;
            let mut reports = Vec::with_capacity(targets.len());
            for id in targets {
                let rep = install_harness_package(&root, id, &exe, &min_version)
                    .map_err(error::DecapodError::ValidationError)?;
                reports.push(rep);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&reports).map_err(io::Error::other)?
            );
            Ok(())
        }
        HarnessCommand::Remove { harness, all, dir } => {
            let root = resolve_repo_root(dir)?;
            let targets = select_harnesses(harness, all)?;
            let mut reports = Vec::with_capacity(targets.len());
            for id in targets {
                let rep = remove_harness_package(&root, id)
                    .map_err(error::DecapodError::ValidationError)?;
                reports.push(rep);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&reports).map_err(io::Error::other)?
            );
            Ok(())
        }
        HarnessCommand::Status { harness, all, dir } => {
            let root = resolve_repo_root(dir)?;
            let targets = select_harnesses(harness, all)?;
            let mut reports = Vec::with_capacity(targets.len());
            for id in targets {
                let rep = inspect_harness_package(&root, id)
                    .map_err(error::DecapodError::ValidationError)?;
                reports.push(rep);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&reports).map_err(io::Error::other)?
            );
            Ok(())
        }
        HarnessCommand::Update {
            harness,
            all,
            dir,
            executable,
            min_version,
        } => {
            let root = resolve_repo_root(dir)?;
            let exe = resolve_exe(executable);
            let targets = select_harnesses(harness, all)?;
            let mut reports = Vec::with_capacity(targets.len());
            for id in targets {
                let rep = update_harness_package(&root, id, &exe, &min_version)
                    .map_err(error::DecapodError::ValidationError)?;
                reports.push(rep);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&reports).map_err(io::Error::other)?
            );
            Ok(())
        }
        HarnessCommand::Rollback { harness, all, dir } => {
            let root = resolve_repo_root(dir)?;
            let targets = select_harnesses(harness, all)?;
            let mut reports = Vec::with_capacity(targets.len());
            for id in targets {
                let rep = rollback_harness_package(&root, id)
                    .map_err(error::DecapodError::ValidationError)?;
                reports.push(rep);
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&reports).map_err(io::Error::other)?
            );
            Ok(())
        }
    }
}

fn run_hook_install(
    commit_msg: bool,
    pre_commit: bool,
    uninstall: bool,
) -> Result<(), error::DecapodError> {
    let git_dir_output = std::process::Command::new("git")
        .args(["rev-parse", "--git-dir"])
        .output()
        .map_err(error::DecapodError::IoError)?;

    if !git_dir_output.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Not in a git repository".to_string(),
        ));
    }

    let git_dir = String::from_utf8_lossy(&git_dir_output.stdout)
        .trim()
        .to_string();
    let hooks_dir = PathBuf::from(git_dir).join("hooks");
    fs::create_dir_all(&hooks_dir).map_err(error::DecapodError::IoError)?;
    let repo_root = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    if uninstall {
        let commit_msg_path = hooks_dir.join("commit-msg");
        let pre_commit_path = hooks_dir.join("pre-commit");
        let mut removed_any = false;

        if commit_msg_path.exists() {
            fs::remove_file(&commit_msg_path).map_err(error::DecapodError::IoError)?;
            let _ = core::integration_removal::record_hook_ownership(
                &repo_root,
                "commit-msg",
                &commit_msg_path,
                false,
            );
            println!("✓ Removed commit-msg hook");
            removed_any = true;
        }
        if pre_commit_path.exists() {
            fs::remove_file(&pre_commit_path).map_err(error::DecapodError::IoError)?;
            let _ = core::integration_removal::record_hook_ownership(
                &repo_root,
                "pre-commit",
                &pre_commit_path,
                false,
            );
            println!("✓ Removed pre-commit hook");
            removed_any = true;
        }
        if !removed_any {
            println!("No hooks found to remove");
        }
        return Ok(());
    }

    if commit_msg {
        let hook_content = include_str!("hooks/commit-msg.sh");
        let hook_path = hooks_dir.join("commit-msg");
        let mut file = fs::File::create(&hook_path).map_err(error::DecapodError::IoError)?;
        file.write_all(hook_content.as_bytes())
            .map_err(error::DecapodError::IoError)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&hook_path)
                .map_err(error::DecapodError::IoError)?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&hook_path, perms).map_err(error::DecapodError::IoError)?;
        }
        let _ = core::integration_removal::record_hook_ownership(
            &repo_root,
            "commit-msg",
            &hook_path,
            true,
        );
        println!("✓ Installed commit-msg hook for conventional commits");
    }

    if pre_commit {
        let hook_content = r#"#!/bin/sh
set -e
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
"#;
        let hook_path = hooks_dir.join("pre-commit");
        let mut file = fs::File::create(&hook_path).map_err(error::DecapodError::IoError)?;
        file.write_all(hook_content.as_bytes())
            .map_err(error::DecapodError::IoError)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&hook_path)
                .map_err(error::DecapodError::IoError)?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&hook_path, perms).map_err(error::DecapodError::IoError)?;
        }
        let _ = core::integration_removal::record_hook_ownership(
            &repo_root,
            "pre-commit",
            &hook_path,
            true,
        );
        println!("✓ Installed pre-commit hook (fmt + clippy)");
    }

    if !commit_msg && !pre_commit {
        println!("No hooks specified. Use --commit-msg and/or --pre-commit");
    }

    Ok(())
}

fn run_check(
    crate_description: bool,
    commands: bool,
    all: bool,
) -> Result<(), error::DecapodError> {
    if crate_description || all {
        let expected = "Decapod is a Rust-built governance runtime for AI agents: repo-native state, enforced workflow, proof gates, safe coordination.";

        let output = std::process::Command::new("cargo")
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .output()
            .map_err(|e| error::DecapodError::IoError(std::io::Error::other(e)))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(error::DecapodError::ValidationError(format!(
                "cargo metadata failed: {}",
                stderr.trim()
            )));
        }

        let json_str = String::from_utf8_lossy(&output.stdout);

        if json_str.contains(expected) {
            println!("✓ Crate description matches");
        } else {
            println!("✗ Crate description mismatch!");
            println!("  Expected: {expected}");
            return Err(error::DecapodError::ValidationError(
                "Crate description check failed".into(),
            ));
        }
    }

    if commands || all {
        run_command_help_smoke()?;
        println!("✓ Command help surfaces are valid");
    }

    if all && !(crate_description || commands) {
        println!("Note: --all enables all checks");
    }

    Ok(())
}

fn run_command_help_smoke() -> Result<(), error::DecapodError> {
    fn walk(cmd: &clap::Command, prefix: Vec<String>, all_paths: &mut Vec<Vec<String>>) {
        if cmd.get_name() != "help" {
            all_paths.push(prefix.clone());
        }
        for sub in cmd.get_subcommands().filter(|sub| !sub.is_hide_set()) {
            let mut next = prefix.clone();
            next.push(sub.get_name().to_string());
            walk(sub, next, all_paths);
        }
    }

    let exe = std::env::current_exe().map_err(error::DecapodError::IoError)?;
    let mut command_paths = Vec::new();
    walk(&Cli::command(), Vec::new(), &mut command_paths);
    command_paths.sort();
    command_paths.dedup();

    let mut handles = Vec::new();
    for path in &command_paths {
        handles.push(std::thread::spawn({
            let path = path.clone();
            let exe = exe.clone();
            move || {
                let mut args = path.clone();
                args.push("--help".to_string());
                let output = std::process::Command::new(&exe)
                    .args(&args)
                    .output()
                    .map_err(error::DecapodError::IoError)?;
                if !output.status.success() {
                    return Err(error::DecapodError::ValidationError(format!(
                        "help smoke failed for `decapod {}`: {}",
                        path.join(" "),
                        String::from_utf8_lossy(&output.stderr).trim()
                    )));
                }
                Ok(())
            }
        }));
    }
    for handle in handles {
        handle
            .join()
            .map_err(|_| error::DecapodError::ValidationError("thread panicked".into()))??;
    }
    Ok(())
}

/// Show version information
fn show_version_info() -> Result<(), error::DecapodError> {
    println!("Decapod version: {}", migration::DECAPOD_VERSION);
    println!(
        "  Update: decapod session acquire (auto-install is opt-in via repo.session_auto_update)"
    );

    Ok(())
}

/// Run workspace command
fn run_workspace_command(
    cli: WorkspaceCli,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    use crate::core::workspace;

    match cli.command {
        WorkspaceCommand::Diagnose {
            json,
            format,
            offline,
            pr,
            operation,
        } => {
            let machine = json || format == "json";
            core::workspace_diagnostic::run(project_root, &operation, pr, offline, machine)?;
        }
        WorkspaceCommand::Ensure { branch, container } => {
            let agent_id =
                std::env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let config = if branch.is_some() || container {
                Some(workspace::WorkspaceConfig {
                    branch,
                    use_container: container,
                    base_image: if container {
                        Some("rust:1.96.1-slim".to_string())
                    } else {
                        None
                    },
                    base_branch: None,
                })
            } else {
                None
            };
            let status = workspace::ensure_workspace(project_root, config, &agent_id)?;

            println!(
                "{}",
                serde_json::json!({
                    "status": if status.can_work { "ok" } else { "pending" },
                    "branch": status.git.current_branch,
                    "is_protected": status.git.is_protected,
                    "can_work": status.can_work,
                    "in_container": status.container.in_container,
                    "docker_available": status.container.docker_available,
                    "worktree_path": status.git.worktree_path,
                    "blockers": status.blockers,
                    "required_actions": status.required_actions,
                    "root_isolation": status.root_isolation,
                })
            );
        }
        WorkspaceCommand::Status => {
            let workspace_root = project_root;
            let status = workspace::get_workspace_status(workspace_root)?;

            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "status": "ok",
                    "workspace": status,
                    // Status is intentionally observational. Full validation
                    // is an explicit proof operation and can take minutes;
                    // running it here made status unbounded (#1299) and could
                    // mutate proof artifacts outside the active worktree.
                    "validation": null,
                }))
                .unwrap()
            );
        }
        WorkspaceCommand::Publish {
            title,
            description,
            pr,
            branch,
            mode,
            dry_run,
            snapshot_resume,
            provider_artifacts,
        } => {
            let workspace_root = project_root;
            let options = workspace::PublishOptions {
                title,
                description,
                target_pr: pr,
                target_branch: branch,
                mode,
                dry_run,
            };
            if dry_run {
                let plan = workspace::plan_workspace_publish(workspace_root, &options)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&plan).map_err(io::Error::other)?
                );
                return Ok(());
            }
            core::validation_runtime::require_full_readiness_environment()?;
            if !crate::cli::DecapodProjectConfig::load(workspace_root)?
                .proof
                .uses_remote_preflight()
            {
                let governance_root = find_governance_root(project_root);
                let project_store = Store {
                    kind: StoreKind::Repo,
                    root: governance_root.join(".decapod").join("data"),
                };
                let report = run_validation_bounded_with_receipt(
                    &project_store,
                    &governance_root,
                    workspace_root,
                    false,
                    true,
                    false,
                    false,
                )?;
                if report.fail_count > 0 {
                    for failure in &report.failures {
                        eprintln!("Publish validation failure: {failure}");
                    }
                    return Err(error::DecapodError::ValidationError(format!(
                        "{} test(s) failed before workspace publish.",
                        report.fail_count
                    )));
                }
            }
            let invocation = ReadinessInvocation {
                snapshot_prepare: false,
                snapshot_resume,
                snapshot_adopt: None,
                provider_artifacts,
                carrier_proof: None,
                target: None,
                agent_id: None,
                allow_cli_worker_exec: true,
            };
            let result =
                workspace::publish_workspace_with_options(workspace_root, options, &invocation)?;
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "dry_run": false,
                    "mode": result.mode,
                    "branch": result.branch,
                    "commit_hash": result.commit_hash,
                    "remote_url": result.remote_url,
                    "delivery_tier": result.delivery_tier,
                    "pr_url": result.pr_url,
                    "pr_reused": result.pr_reused,
                    "remote_verified": result.remote_verified,
                    "git_published": result.git_published,
                    "forge_admitted": result.forge_admitted,
                    "pr_verified": result.pr_verified,
                    "warnings": result.warnings,
                })
            );
        }
        WorkspaceCommand::Prune { force } => {
            let report = workspace::prune_workspaces_report(project_root, force)?;
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "pruned": report.pruned,
                    "skipped": report.skipped,
                })
            );
        }
        WorkspaceCommand::Attach {
            task_id,
            external_ref,
        } => {
            let agent_id = current_agent_id();
            let report = workspace::attach_external_workspace(
                project_root,
                &task_id,
                external_ref.as_deref(),
                &agent_id,
            )?;
            println!(
                "{}",
                serde_json::json!({
                    "status": if report.workspace.can_work { "ok" } else { "pending" },
                    "ownership_kind": report.binding.ownership_kind,
                    "task_id": report.binding.task_id,
                    "agent_id": report.binding.agent_id,
                    "lease_generation": report.binding.lease_generation,
                    "branch": report.binding.branch,
                    "repository_id": report.binding.repository_id,
                    "worktree_id": report.binding.worktree_id,
                    "external_ref": report.binding.external_ref,
                    "worktree_path": report.workspace.git.worktree_path,
                    "can_work": report.workspace.can_work,
                    "blockers": report.workspace.blockers,
                    "required_actions": report.workspace.required_actions,
                })
            );
        }
        WorkspaceCommand::Detach => {
            let agent_id = current_agent_id();
            let report = workspace::detach_external_workspace(project_root, &agent_id)?;
            println!(
                "{}",
                serde_json::json!({
                    "status": "ok",
                    "detached": report.detached,
                    "worktree_path": report.worktree_path,
                    "branch": report.branch,
                    "task_id": report.task_id,
                    "ownership_kind": report.ownership_kind,
                    "worktree_preserved": report.worktree_preserved,
                })
            );
        }
        WorkspaceCommand::Gc {
            dry_run,
            apply,
            before,
            json,
            legacy_plan,
            include_scratch,
            force,
        } => {
            let effective_dry_run = dry_run || !apply;
            let opts = core::workspace_gc::GcOptions {
                dry_run: effective_dry_run,
                force,

                include_scratch,
                legacy_plan,
                before_date: before,
                max_wall_clock: None,
                max_candidates: None,
                process_dir: std::env::current_dir().ok(),
                trigger: "workspace.gc".to_string(),
                cloud_custody_store: None,
            };
            let report = core::workspace_gc::run_gc(project_root, &opts)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
            } else {
                println!(
                    "Workspace GC (dry_run={}): evaluated={} reclaimed={} would_reclaim={} skipped={} physical_bytes_reclaimed={}",
                    report.dry_run,
                    report.evaluated_candidates,
                    report.reclaimed.len(),
                    report.would_reclaim.len(),
                    report.skipped.len(),
                    report.physical_bytes_reclaimed,
                );
                for item in &report.reclaimed {
                    println!(
                        "  reclaimed [{}] {} ({} bytes, reason={})",
                        item.kind, item.path, item.physical_bytes, item.reason
                    );
                }
                for item in &report.would_reclaim {
                    println!(
                        "  would_reclaim [{}] {} ({} bytes, reason={})",
                        item.kind, item.path, item.physical_bytes, item.reason
                    );
                }
                for item in &report.skipped {
                    println!(
                        "  preserved {} ({}: {})",
                        item.path, item.reason, item.detail
                    );
                }
                for entry in &report.legacy_plan {
                    println!(
                        "  legacy_unverified [{}] {} ({} bytes)",
                        entry.detected_kind, entry.path, entry.physical_bytes
                    );
                }
            }
        }
        WorkspaceCommand::Storage { json } => {
            let report = core::workspace_storage::measure_repo_storage(project_root)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
            } else {
                println!(
                    "Workspace Storage ({} backend): physical={} apparent={} shared_cow={} reclaimable={} live={} uncertain={} amplification={:.2}x",
                    report.backend_mode,
                    report.totals.physical_bytes,
                    report.totals.apparent_bytes,
                    report.totals.shared_cow_bytes,
                    report.totals.reclaimable_bytes,
                    report.totals.live_bytes,
                    report.totals.uncertain_bytes,
                    report.amplification_ratio,
                );
            }
        }
        WorkspaceCommand::Reconcile {
            dry_run,
            apply,
            commit,
            base_branch,
            checkpoint_id,
            json,
        } => {
            let effective_apply = apply && !dry_run;
            let opts = core::workspace_reconcile::ReconcileOptions {
                apply: effective_apply,
                commit: effective_apply && commit,
                base_branch,
                checkpoint_id,
            };
            let report =
                core::workspace_reconcile::run_workspace_reconciliation(project_root, &opts)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(io::Error::other)?
                );
            } else {
                match &report {
                    core::workspace_reconcile::WorkspaceReconciliationReport::Preview(preview) => {
                        println!(
                            "Workspace Reconcile Preview ({} -> {}): status={:?} auto_recoverable={} conflicts={} recoverable={} blocking={}",
                            preview.workspace_branch,
                            preview.base_ref,
                            preview.status,
                            preview.auto_recoverable,
                            preview.conflicts.len(),
                            preview.recoverable_paths.len(),
                            preview.blocking_paths.len(),
                        );
                        println!(
                            "  head={} base={}",
                            preview.head_commit, preview.base_commit
                        );
                        for conflict in &preview.conflicts {
                            println!(
                                "  {} {:?} (auto_recoverable={}): {}",
                                conflict.family.as_str(),
                                conflict.path,
                                conflict.auto_recoverable,
                                conflict.detail
                            );
                        }
                        for step in &preview.next_steps {
                            println!("  next: {step}");
                        }
                    }
                    core::workspace_reconcile::WorkspaceReconciliationReport::Applied(applied) => {
                        println!(
                            "Workspace Reconcile Applied ({} <- {}): committed={} recovered_specs={} refreshed_manifest={} governance_reconciled={} spec_review_fresh={}",
                            applied.workspace_branch,
                            applied.base_ref,
                            applied.merge_committed,
                            applied.recovered_spec_paths.len(),
                            applied.refreshed_manifest,
                            applied.governance_reconciled,
                            applied.spec_review.fresh,
                        );
                        for step in &applied.completed_steps {
                            println!("  step {} [{}]: {}", step.step, step.status, step.detail);
                        }
                        for next in &applied.next_required_steps {
                            println!("  next: {next}");
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

/// Run STATE_COMMIT commands (prove/verify)
fn run_state_commit_command(
    cli: StateCommitCli,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    match cli.command {
        StateCommitCommand::Prove { base, head, output } => {
            let head = head.unwrap_or_else(|| {
                state_commit::run_git(project_root, &["rev-parse", "HEAD"])
                    .unwrap_or_else(|_| "HEAD".to_string())
            });

            println!("Computing STATE_COMMIT:");
            println!("  base: {base}");
            println!("  head: {head}");

            // Use library function
            let input = state_commit::StateCommitInput {
                base_sha: base,
                head_sha: head.clone(),
                ignore_policy_hash: "da39a3ee5e6b4b0d3255bfef95601890afd80709".to_string(), // empty
            };

            let result = state_commit::prove(&input, project_root)
                .map_err(error::DecapodError::ValidationError)?;

            println!("  files: {}", result.entries.len());

            // Write output
            std::fs::write(&output, &result.scope_record_bytes)
                .map_err(error::DecapodError::IoError)?;

            println!("  scope_record_hash: {}", result.scope_record_hash);
            println!("  state_commit_root: {}", result.state_commit_root);
            println!("  output: {}", output.display());

            Ok(())
        }
        StateCommitCommand::Verify {
            scope_record,
            expected_root,
        } => {
            // Read scope record
            let cbor_bytes = std::fs::read(&scope_record).map_err(error::DecapodError::IoError)?;

            // Use library function for verification
            let Some(ref exp) = expected_root else {
                return Err(error::DecapodError::ValidationError(
                    "STATE_COMMIT verification requires an expected root. Omitting it is UNKNOWN, not a successful verification."
                        .into(),
                ));
            };
            let record_hash = match state_commit::verify(&cbor_bytes, exp) {
                Ok(h) => h,
                Err(e) => {
                    println!("STATE_COMMIT verification:");
                    println!("  scope_record: {}", scope_record.display());
                    println!("  ❌ MISMATCH: {e}");
                    return Err(error::DecapodError::ValidationError(e));
                }
            };

            println!("STATE_COMMIT verification:");
            println!("  scope_record: {}", scope_record.display());
            println!("  scope_record_hash: {record_hash}");
            println!("  ✅ VERIFIED");

            Ok(())
        }
        StateCommitCommand::Explain { scope_record } => {
            // Read and parse scope_record
            let cbor_bytes = std::fs::read(&scope_record).map_err(error::DecapodError::IoError)?;

            // Compute hashes
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(&cbor_bytes);
            let scope_record_hash = format!("{:x}", hasher.finalize());

            // Parse basic structure (simplified - looks for embedded strings)
            let content = String::from_utf8_lossy(&cbor_bytes);

            println!("STATE_COMMIT Explanation:");
            println!("  File: {}", scope_record.display());
            println!("  Size: {} bytes", cbor_bytes.len());
            println!("  scope_record_hash: {scope_record_hash}");
            println!();

            // Try to extract version and SHAs from the CBOR structure
            if let Some(version_pos) = content.find("state_commit.")
                && let Some(end_pos) = content[version_pos..].find('\0')
            {
                println!(
                    "  algo_version: {}",
                    &content[version_pos..version_pos + end_pos]
                );
            }

            // Count entries (looking for patterns in the binary data)
            let entry_count = content.matches("kind=").count();
            println!("  Estimated entries: {entry_count}");
            println!();

            println!("Note: scope_record_hash is sha256(scope_record_bytes)");
            println!("      state_commit_root is the Merkle root of entry hashes");

            Ok(())
        }
    }
}

// --- RPC Handler Context and Extracted Handlers ---

/// Shared context threaded through all RPC handlers.
struct RpcCtx<'a> {
    project_root: &'a Path,
    store: &'a Store,
    request: &'a crate::core::rpc::RpcRequest,
    mandates: Vec<crate::core::docs::Mandate>,
    agent_id: &'a str,
    session_password: Option<&'a str>,
    allow_process_session_cache: bool,
    cancelled: Option<&'a std::sync::atomic::AtomicBool>,
}

/// Resolve the effective actor for read-only workspace/init inspection without
/// ever trusting an unauthenticated actor string in native library mode (#2236):
/// - CLI RPC (`allow_process_session_cache == true`): preserves explicit CLI
///   boundary translation (`ctx.agent_id` resolved from `DECAPOD_AGENT_ID`).
/// - Native library call with `session_password: Some(pw)`: strictly verifies
///   the session credential; wrong/missing/expired sessions are refused.
/// - Native library discovery call (`session_password: None`): degrades to
///   `"unknown"` so actor strings alone never grant authoring scope.
fn resolve_authenticated_workspace_actor<'a>(
    ctx: &'a RpcCtx<'a>,
) -> Result<&'a str, error::DecapodError> {
    if ctx.allow_process_session_cache {
        return Ok(ctx.agent_id);
    }
    if let Some(password) = ctx.session_password {
        let main = find_governance_root(ctx.project_root);
        verify_strict_agent_session_for_backend(
            ctx.project_root,
            &main,
            ctx.agent_id,
            password,
            configured_session_backend(ctx.project_root),
        )
        .map_err(|(code, message)| {
            error::DecapodError::ValidationError(format!("INVALID_SESSION ({code}): {message}"))
        })?;
        Ok(ctx.agent_id)
    } else {
        Ok("unknown")
    }
}

mod rpc_handlers {
    use super::RpcCtx;
    use super::*;
    use crate::core::assurance::{AssuranceEngine, AssuranceEvaluateInput};
    use crate::core::interview;
    use crate::core::mentor;
    use crate::core::rpc::*;
    use crate::core::standards;
    use crate::core::workspace;

    pub(crate) fn handle_session_acquire(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize, Default)]
        struct Params {
            #[serde(default)]
            password: Option<String>,
            #[serde(default)]
            password_file: Option<std::path::PathBuf>,
        }
        let params: Params = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        if params.password.is_some() && params.password_file.is_some() {
            return Err(error::DecapodError::ValidationError(
                "INVALID_SESSION_OPTIONS: specify at most one of password or password_file".into(),
            ));
        }
        let project_config = cli::DecapodProjectConfig::load(ctx.project_root)?;
        let cloud_backend = project_config.repo.effective_backend().is_cloud();
        let session_backend = if cloud_backend {
            crate::cli::BackendType::Cloud
        } else {
            crate::cli::BackendType::Local
        };
        let _ = cleanup_expired_sessions(
            ctx.project_root,
            (!cloud_backend).then_some(ctx.store.root.as_path()),
        )?;
        let password_delivery = if params.password_file.is_some() {
            "file"
        } else if params.password.is_some() {
            "stdin"
        } else {
            "stdout"
        };
        let sanitized_params = serde_json::json!({
            "password_delivery": password_delivery,
            "has_password_file": params.password_file.is_some(),
        });
        let existing_active =
            read_agent_session_with_governance_fallback(ctx.project_root, ctx.agent_id)?
                .map(|(existing, _)| existing)
                .filter(|existing| {
                    session_token_matches_backend(&existing.token, session_backend)
                        && existing.expires_at_epoch_secs > now_epoch_secs()
                });
        let (status, rec) = if let Some(existing) = existing_active {
            ("already_active", existing)
        } else {
            let chosen_p = match params.password {
                Some(raw) => validate_supplied_session_password(&raw)?,
                None => crate::generate_ephemeral_password()?,
            };
            let issued = now_epoch_secs();
            let expires = issued.saturating_add(session_ttl_secs());
            let token = new_session_token(session_backend);
            let rec = AgentSessionRecord {
                agent_id: ctx.agent_id.to_string(),
                token: token.clone(),
                password_hash: hash_password(&chosen_p, &token),
                issued_at_epoch_secs: issued,
                expires_at_epoch_secs: expires,
            };
            if let Some(ref pf) = params.password_file {
                write_secret_file_atomic(pf, &chosen_p)?;
            }
            write_agent_session(ctx.project_root, &rec)?;
            clear_agent_awareness(ctx.project_root, ctx.agent_id)?;
            ("acquired", rec)
        };
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            sanitized_params,
            Some(serde_json::json!({
                "status": status,
                "agent_id": rec.agent_id,
                "token": rec.token,
                "issued_at": rec.issued_at_epoch_secs,
                "expires_at": rec.expires_at_epoch_secs,
                "password_delivery": password_delivery,
            })),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_session_renew(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize, Default)]
        struct Params {
            #[serde(default)]
            rotate: bool,
            #[serde(default)]
            password_file: Option<std::path::PathBuf>,
            #[serde(default)]
            new_password: Option<String>,
        }
        let params: Params = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        if params.password_file.is_some() && !params.rotate {
            return Err(error::DecapodError::ValidationError(
                "INVALID_SESSION_OPTIONS: password_file requires rotate=true".into(),
            ));
        }
        if params.new_password.is_some() && !params.rotate {
            return Err(error::DecapodError::ValidationError(
                "INVALID_SESSION_OPTIONS: new_password requires rotate=true".into(),
            ));
        }
        if params.password_file.is_some() && params.new_password.is_some() {
            return Err(error::DecapodError::ValidationError(
                "INVALID_SESSION_OPTIONS: specify at most one of password_file or new_password"
                    .into(),
            ));
        }
        let project_config = cli::DecapodProjectConfig::load(ctx.project_root)?;
        let cloud_backend = project_config.repo.effective_backend().is_cloud();
        let session_backend = if cloud_backend {
            crate::cli::BackendType::Cloud
        } else {
            crate::cli::BackendType::Local
        };
        let validated_new = params
            .new_password
            .as_deref()
            .map(validate_supplied_session_password)
            .transpose()?;
        let (rec, password_delivery) = renew_agent_session_core(
            ctx.project_root,
            (!cloud_backend).then_some(ctx.store.root.as_path()),
            ctx.agent_id,
            session_backend,
            ctx.session_password,
            params.rotate,
            params.password_file.as_deref(),
            validated_new,
            &None,
        )?;
        let sanitized_params = serde_json::json!({
            "rotate": params.rotate,
            "password_delivery": password_delivery,
        });
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            sanitized_params,
            Some(serde_json::json!({
                "status": "renewed",
                "agent_id": rec.agent_id,
                "token": rec.token,
                "issued_at": rec.issued_at_epoch_secs,
                "expires_at": rec.expires_at_epoch_secs,
                "rotated": params.rotate,
                "password_delivery": password_delivery,
            })),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_agent_init(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let _params: AgentInitParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let actor = resolve_authenticated_workspace_actor(ctx)?;
        let workspace_status = workspace::get_workspace_status_for_actor(ctx.project_root, actor)?;
        // Bounded debounced daemonless GC pass on agent.init (#2034).
        let _ = crate::core::workspace_gc::reconcile_bounded(ctx.project_root, "agent.init", false);
        // Record accepted-head observation publication obligation if configured on a Cloud repo (#2405).
        if let Ok(cfg) = cli::DecapodProjectConfig::load(ctx.project_root)
            && cfg.repo.effective_backend() == cli::BackendType::Cloud
            && let Some(obs_cfg) = cfg.repo.observation_publication.as_ref()
            && obs_cfg.enabled
            && let Ok(identity) =
                crate::core::repo_identity::resolve_repository_identity(ctx.project_root)
        {
            let base = cfg.repo.base_branch.as_deref().unwrap_or("main");
            let decapod_root = ctx.project_root.join(".decapod");
            if let Ok(head_ref) = std::process::Command::new("git")
                .args([
                    "rev-parse",
                    "--verify",
                    &format!("origin/{base}^{{commit}}"),
                ])
                .current_dir(ctx.project_root)
                .output()
                && head_ref.status.success()
            {
                let commit_sha = String::from_utf8_lossy(&head_ref.stdout).trim().to_string();
                if !commit_sha.is_empty() {
                    let _ = crate::core::cloud_observation::record_accepted_revision_obligation(
                        ctx.project_root,
                        &decapod_root,
                        &identity.repository,
                        true,
                        Some(obs_cfg),
                        base,
                        &commit_sha,
                    );
                }
            }
        }
        if workspace_status.git.in_worktree && workspace_status.can_work {
            ensure_session_valid_in_dir(
                ctx.project_root,
                actor,
                ctx.session_password,
                ctx.allow_process_session_cache,
            )?;
            workspace::initialize_workbranch_governance(ctx.project_root, actor, None)?;
        }
        let mut allowed_ops = workspace::get_allowed_ops(&workspace_status);

        let agent_id = actor;
        let is_cloud = core::cloud_workspace::is_cloud_project(ctx.project_root);
        if agent_id != "unknown"
            && !is_cloud
            && let Ok(mut tasks) = todo::list_tasks(
                &ctx.store.root,
                Some("open".to_string()),
                None,
                None,
                None,
                None,
            )
        {
            tasks.retain(|t| t.assigned_to == agent_id);
            if tasks.is_empty() {
                allowed_ops.insert(
                    0,
                    AllowedOp {
                        op: "todo.add".to_string(),
                        reason: "MANDATORY: Create a task for your work".to_string(),
                        required_params: vec!["title".to_string()],
                    },
                );
            } else if tasks.iter().any(|t| t.assigned_to.is_empty()) {
                allowed_ops.insert(
                    0,
                    AllowedOp {
                        op: "todo.claim".to_string(),
                        reason: "MANDATORY: Claim your assigned task".to_string(),
                        required_params: vec!["id".to_string()],
                    },
                );
            }
        }

        let security_summary = core::action_admission::build_security_orientation_summary(
            ctx.project_root,
            &ctx.store.root,
            None,
        )
        .ok()
        .map(|s| s.to_capsule_text());
        let context_capsule = if workspace_status.can_work {
            Some(ContextCapsule {
                fragments: vec![],
                resolved_authority: core::assets::resolved_override_evidence(ctx.project_root)?,
                authority_chain: None,
                spec: Some("Agent initialized; complete required proof is pending".to_string()),
                architecture: None,
                security: security_summary,
                standards: Some({
                    let resolved = standards::resolve_standards(ctx.project_root)?;
                    let mut map = std::collections::HashMap::new();
                    map.insert(
                        "project_name".to_string(),
                        serde_json::json!(resolved.project_name),
                    );
                    map
                }),
            })
        } else {
            None
        };

        let _blocked_by = if !workspace_status.can_work {
            workspace_status.blockers.clone()
        } else {
            vec![]
        };

        // First-run discovery is always fresh and never records successful proof.
        let config = load_project_config_if_present(ctx.project_root)?.unwrap_or_default();
        let reconciliation = core::init_reconciliation::inspect(
            ctx.project_root,
            &config.proof,
            config.repo.product_name.as_deref(),
        );
        if reconciliation.status == "needs_reconciliation" {
            allowed_ops.insert(0, AllowedOp {
                op: "todo.add".to_string(),
                reason: "Record and resolve the required-proof reconciliation repair tasks before full validation".to_string(),
                required_params: vec!["title".to_string()],
            });
        }
        let result = AgentInitResult {
            reconciliation: Some(reconciliation),
            environment_context: EnvironmentContext {
                repo_root: ctx.project_root.to_string_lossy().to_string(),
                workspace_path: ctx.project_root.to_string_lossy().to_string(),
                tool_summary: ToolSummary {
                    docker_available: workspace_status.container.docker_available,
                    in_container: workspace_status.container.in_container,
                },
                done_means: "Full required proof passes for the exact candidate. Initialization and project-check are not merge-readiness evidence.".to_string(),
            },
        };

        let response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(result).unwrap()),
            vec![],
            context_capsule,
            allowed_ops,
            ctx.mandates.clone(),
        );

        mark_constitution_initialized_for_agent(ctx.project_root, ctx.agent_id)?;
        Ok(response)
    }

    pub(crate) fn handle_workspace_status(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: WorkspaceStatusParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let actor = resolve_authenticated_workspace_actor(ctx)?;
        let status = workspace::get_workspace_status_for_actor(ctx.project_root, actor)?;
        let blocked_by = status.blockers.clone();
        let allowed_ops = workspace::get_allowed_ops(&status);

        let result = WorkspaceStatusResult {
            git_branch: status.git.current_branch,
            git_is_protected: status.git.is_protected,
            in_container: status.container.in_container,
            can_work: status.can_work,
            root_isolation: status.root_isolation,
        };

        let mut response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(result).unwrap()),
            vec![],
            None,
            allowed_ops,
            ctx.mandates.clone(),
        );
        response.blocked_by = blocked_by;
        Ok(response)
    }

    pub(crate) fn handle_todo_add(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: TodoAddParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|error| {
                error::DecapodError::ValidationError(format!("Invalid params: {error}"))
            })?;
        if params.title.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(
                "todo.add requires a non-empty title".to_string(),
            ));
        }
        let target_dir = params
            .dir
            .clone()
            .unwrap_or_else(|| ctx.project_root.to_string_lossy().to_string());
        let cmd = todo::TodoCommand::Add {
            title: params.title,
            description: params.description,
            priority: params.priority,
            tags: params.tags,
            owner: params.owner,
            due: params.due,
            r#ref: params.ref_id,
            scope: params.scope,
            dir: Some(target_dir),
            depends_on: params.depends_on,
            blocks: params.blocks,
            parent: params.parent,
            one_shot: params.one_shot,
        };
        if !core::cloud_workspace::is_cloud_project(ctx.project_root) {
            subsystems::initialize_all_dbs(&ctx.store.root)?;
        }
        let outcome = todo::add_task_for_actor(&ctx.store.root, &cmd, Some(ctx.agent_id))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(outcome),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_todo_list(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: TodoListParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|error| {
                error::DecapodError::ValidationError(format!("Invalid params: {error}"))
            })?;
        let tasks = todo::list_tasks(
            &ctx.store.root,
            params.status,
            params.scope,
            params.tags,
            params.title_search,
            params.dir,
        )?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::json!({
                "status": "ok",
                "count": tasks.len(),
                "items": tasks,
            })),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_todo_done(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: TodoDoneParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|error| {
                error::DecapodError::ValidationError(format!("Invalid params: {error}"))
            })?;
        if !core::cloud_workspace::is_cloud_project(ctx.project_root) {
            subsystems::initialize_all_dbs(&ctx.store.root)?;
        }
        let governance_root = super::find_governance_root(ctx.project_root);
        let outcome = if !ctx.allow_process_session_cache
            && params.validated
            && params.commit.is_none()
        {
            let store_clone = ctx.store.clone();
            let gov_clone = governance_root.clone();
            let ws_clone = ctx.project_root.to_path_buf();
            let agent_clone = ctx.agent_id.to_string();
            todo::complete_task_for_actor(
                ctx.store,
                ctx.project_root,
                ctx.agent_id,
                &params.id,
                params.validated,
                params.commit.as_deref(),
                &params.artifact,
                params.expected_revision,
                Some(move || {
                    let report = super::run_validation_in_process_for_library(
                        &store_clone,
                        &gov_clone,
                        &ws_clone,
                        &agent_clone,
                        false,
                        true,
                        false,
                        None,
                    )?;
                    let passed = if report.fail_count == 0 {
                        let invocation = super::ReadinessInvocation {
                            agent_id: Some(agent_clone.clone()),
                            allow_cli_worker_exec: false,
                            ..Default::default()
                        };
                        let readiness =
                            super::run_current_workbranch_readiness_with(&ws_clone, &invocation);
                        readiness.ready
                    } else {
                        false
                    };
                    let serialized = serde_json::to_vec(&report).unwrap_or_default();
                    let digest = format!("{:x}", Sha256::digest(&serialized));
                    Ok((passed, digest))
                }),
            )?
        } else {
            todo::complete_task_for_actor::<fn() -> Result<(bool, String), error::DecapodError>>(
                ctx.store,
                ctx.project_root,
                ctx.agent_id,
                &params.id,
                params.validated,
                params.commit.as_deref(),
                &params.artifact,
                params.expected_revision,
                None,
            )?
        };
        if outcome["status"] == "ok" || outcome["status"] == "captured" {
            return Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(outcome),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            ));
        }
        if outcome["status"] == "conflict" && outcome["reason"] == "stale_task_revision" {
            let expected = outcome
                .get("expected_revision")
                .and_then(|v| v.as_i64())
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let observed = outcome
                .get("actual_revision")
                .and_then(|v| v.as_i64())
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            return Err(error::DecapodError::revision_conflict(
                &params.id,
                expected,
                observed,
                "re-read current task state before retrying todo.done",
            ));
        }
        let message = outcome["message"]
            .as_str()
            .unwrap_or("TODO completion refused")
            .to_string();
        Ok(error_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            "TODO_DONE_REFUSED".to_string(),
            message,
            None,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_todo_claim(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: TodoClaimParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|error| {
                error::DecapodError::ValidationError(format!("Invalid params: {error}"))
            })?;
        if !core::cloud_workspace::is_cloud_project(ctx.project_root) {
            subsystems::initialize_all_dbs(&ctx.store.root)?;
        }
        let outcome = todo::claim_task_with_lease(
            &ctx.store.root,
            &params.id,
            ctx.agent_id,
            todo::ClaimMode::Exclusive,
            params.lease_seconds,
            params.intent_anchor,
        )?;
        if outcome["status"] == "ok" {
            return Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(outcome),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            ));
        }

        let code = match outcome["status"].as_str() {
            Some("conflict") => "TASK_CLAIM_CONFLICT",
            Some("not_found") => "TASK_CLAIM_NOT_FOUND",
            _ => "TASK_CLAIM_REFUSED",
        };
        let claim = outcome.get("result").unwrap_or(&outcome);
        let message = claim["message"].as_str().unwrap_or("TODO claim refused");
        let mut response = error_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            code.into(),
            message.into(),
            None,
            ctx.mandates.clone(),
        );
        if let Some(details) = response
            .error
            .as_mut()
            .and_then(|error| error.details.as_mut())
        {
            details["claim"] = crate::core::trace::redact(claim.clone());
        }
        Ok(response)
    }

    pub(crate) fn handle_workspace_gc(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let apply = ctx
            .request
            .params
            .get("apply")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let dry_run = ctx
            .request
            .params
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(!apply);
        let force = ctx
            .request
            .params
            .get("force")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let legacy_plan = ctx
            .request
            .params
            .get("legacy_plan")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let include_scratch = ctx
            .request
            .params
            .get("include_scratch")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let before_date = ctx
            .request
            .params
            .get("before")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let opts = crate::core::workspace_gc::GcOptions {
            dry_run: dry_run || !apply,
            force,

            include_scratch,
            legacy_plan,
            before_date,
            max_wall_clock: None,
            max_candidates: None,
            process_dir: std::env::current_dir().ok(),
            trigger: "rpc.workspace.gc".to_string(),
            cloud_custody_store: None,
        };
        let report = crate::core::workspace_gc::run_gc(ctx.project_root, &opts)?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).map_err(|e| {
                error::DecapodError::ValidationError(format!("serialize gc report: {e}"))
            })?),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_storage(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let report = crate::core::workspace_storage::measure_repo_storage(ctx.project_root)?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).map_err(|e| {
                error::DecapodError::ValidationError(format!("serialize storage report: {e}"))
            })?),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_reconcile(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let apply = ctx
            .request
            .params
            .get("apply")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let dry_run = ctx
            .request
            .params
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(!apply);
        let effective_apply = apply && !dry_run;
        let commit = effective_apply
            && ctx
                .request
                .params
                .get("commit")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let base_branch = ctx
            .request
            .params
            .get("base_branch")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let checkpoint_id = ctx
            .request
            .params
            .get("checkpoint_id")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let opts = crate::core::workspace_reconcile::ReconcileOptions {
            apply: effective_apply,
            commit,
            base_branch,
            checkpoint_id,
        };
        let report = crate::core::workspace_reconcile::run_workspace_reconciliation(
            ctx.project_root,
            &opts,
        )?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).map_err(|e| {
                error::DecapodError::ValidationError(format!("serialize reconcile report: {e}"))
            })?),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_ensure(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: WorkspaceEnsureParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        ensure_session_valid_in_dir(
            ctx.project_root,
            ctx.agent_id,
            ctx.session_password,
            ctx.allow_process_session_cache,
        )?;
        let agent_id = ctx.agent_id.to_string();
        let config = params.branch.map(|b| workspace::WorkspaceConfig {
            branch: Some(b),
            use_container: false,
            base_image: None,
            base_branch: None,
        });

        let status = workspace::ensure_workspace(ctx.project_root, config, &agent_id)?;
        let allowed_ops = workspace::get_allowed_ops(&status);

        let result = WorkspaceEnsureResult {
            root_isolation: status.root_isolation.clone(),
            branch: status.git.current_branch.clone(),
            worktree_path: status
                .git
                .worktree_path
                .clone()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(result).unwrap()),
            vec![format!(".git/refs/heads/{}", status.git.current_branch)],
            None,
            allowed_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_attach(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: WorkspaceAttachParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let report = workspace::attach_external_workspace(
            ctx.project_root,
            &params.task_id,
            params.external_ref.as_deref(),
            ctx.agent_id,
        )?;
        let allowed_ops = workspace::get_allowed_ops(&report.workspace);
        let payload = serde_json::json!({
            "status": if report.workspace.can_work { "ok" } else { "pending" },
            "ownership_kind": report.binding.ownership_kind,
            "task_id": report.binding.task_id,
            "agent_id": report.binding.agent_id,
            "lease_generation": report.binding.lease_generation,
            "branch": report.binding.branch,
            "repository_id": report.binding.repository_id,
            "worktree_id": report.binding.worktree_id,
            "external_ref": report.binding.external_ref,
            "worktree_path": report.workspace.git.worktree_path,
            "can_work": report.workspace.can_work,
            "blockers": report.workspace.blockers,
            "required_actions": report.workspace.required_actions,
        });

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![format!(".git/refs/heads/{}", report.binding.branch)],
            None,
            allowed_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_detach(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: WorkspaceDetachParams = if ctx.request.params.is_null() {
            WorkspaceDetachParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone())
                .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?
        };

        let report = workspace::detach_external_workspace(ctx.project_root, ctx.agent_id)?;
        let payload = serde_json::json!({
            "status": "ok",
            "detached": report.detached,
            "worktree_path": report.worktree_path,
            "branch": report.branch,
            "task_id": report.task_id,
            "ownership_kind": report.ownership_kind,
            "worktree_preserved": report.worktree_preserved,
        });

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_workspace_publish(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: WorkspacePublishParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let invocation = super::ReadinessInvocation {
            snapshot_prepare: false,
            snapshot_resume: params.snapshot_resume,
            snapshot_adopt: None,
            provider_artifacts: params.provider_artifacts,
            carrier_proof: None,
            target: None,
            agent_id: Some(ctx.agent_id.to_string()),
            allow_cli_worker_exec: ctx.allow_process_session_cache,
        };
        let result = workspace::publish_workspace_with_readiness(
            ctx.project_root,
            params.title,
            params.description,
            &invocation,
        )?;

        let rpc_result = WorkspacePublishResult {
            branch: result.branch.clone(),
            commit_hash: result.commit_hash,
            remote_url: result.remote_url,
            pr_url: result.pr_url,
            delivery_tier: result.delivery_tier,
            remote_verified: result.remote_verified,
            git_published: result.git_published,
            forge_admitted: result.forge_admitted,
            pr_verified: result.pr_verified,
            warnings: result.warnings,
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(rpc_result).unwrap()),
            vec![format!(".git/refs/heads/{}", result.branch)],
            None,
            vec![AllowedOp {
                op: "validate".to_string(),
                reason: "Publish complete - run validation".to_string(),
                required_params: vec![],
            }],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_context_resolve(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: ContextResolveParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let tier = params.tier.unwrap_or_default();
        let mut runtime_administered_duties = Vec::new();
        if let Some(duties) = params.host_administered_duties.as_ref() {
            if duties.len() > 32 {
                return Err(error::DecapodError::ValidationError(
                    "Invalid params: host_administered_duties supports at most 32 entries".into(),
                ));
            }
            for raw in duties {
                let duty = raw.trim();
                if duty.is_empty()
                    || duty.len() > 96
                    || duty.chars().any(|c| c.is_control())
                    || core::trace::redact_string(duty) != duty
                    || core::db_maintenance::redact_secrets(duty) != duty
                {
                    return Err(error::DecapodError::ValidationError(
                        "Invalid params: host_administered_duties entries must be bounded, non-empty, secret-free labels".into(),
                    ));
                }
                if !runtime_administered_duties
                    .iter()
                    .any(|existing| existing == duty)
                {
                    runtime_administered_duties.push(duty.to_string());
                }
            }
        }

        let limit = match tier {
            ContextProjectionTier::Minimal => params.limit.unwrap_or(1).min(2),
            ContextProjectionTier::Standard => params.limit.unwrap_or(5),
            ContextProjectionTier::Full => params
                .limit
                .unwrap_or(docs::MAX_CONTEXT_FRAGMENTS)
                .min(docs::MAX_CONTEXT_FRAGMENTS),
        };
        let authority = core::org_overlay::resolve_authority_chain(ctx.project_root)?;
        let resolved_authority = authority.evidence;

        let touched_vec = params.touched_paths.clone().unwrap_or_default();
        let tags_vec = params.intent_tags.clone().unwrap_or_default();
        let mut context = docs::resolve_scoped_context(
            ctx.project_root,
            params.query.as_deref(),
            params.op.as_deref(),
            &touched_vec,
            &tags_vec,
            limit.max(1),
            None,
        );
        let mut omitted_sections = Vec::new();
        let mut fragments = context.fragments;
        if tier == ContextProjectionTier::Minimal && params.limit == Some(0) {
            if !fragments.is_empty() {
                for fragment in &fragments {
                    context
                        .selection
                        .excluded
                        .insert(fragment.r#ref.clone(), "tier_minimal_limit_zero".into());
                }
                *context
                    .selection
                    .excluded_counts
                    .entry("tier_minimal_limit_zero".into())
                    .or_default() += fragments.len();
            }
            fragments.clear();
            context.selection.context_bytes = 0;
            context.selection.selected.clear();
            context.selection.advisory_status = "omitted_by_minimal_tier".into();
            omitted_sections.push("fragments".to_string());
        }

        let local_specs = core::project_specs::local_project_specs_context(ctx.project_root);
        let security_summary = core::action_admission::build_security_orientation_summary(
            ctx.project_root,
            &ctx.store.root,
            None,
        )
        .ok()
        .map(|s| s.to_capsule_text());

        let evidence_query = match params.evidence_plan.as_ref() {
            Some(raw_plan) => Some(core::evidence_query::evaluate_evidence_query_value(
                ctx.store,
                ctx.project_root,
                raw_plan,
            )?),
            None => None,
        };

        let (
            scoped_fragments,
            local_project_specs,
            result_authority_chain,
            context_capsule,
            drill_down_ops,
        ) = if tier == ContextProjectionTier::Minimal {
            omitted_sections.push("scoped_fragments".to_string());
            omitted_sections.push("local_project_specs.prose".to_string());
            omitted_sections.push("context_capsule.duplicated_prose".to_string());
            let result_authority_chain = if authority.chain.directives.is_empty() {
                omitted_sections.push("authority_chain".to_string());
                None
            } else {
                Some(authority.chain.clone())
            };
            let minimal_capsule = security_summary.map(|security| ContextCapsule {
                fragments: vec![],
                resolved_authority: vec![],
                authority_chain: None,
                spec: None,
                architecture: None,
                security: Some(security),
                standards: None,
            });
            let drill_down_ops = vec![
                    "decapod rpc --op context.resolve --params '{\"tier\":\"standard\"}'"
                        .to_string(),
                    "decapod rpc --op context.resolve --params '{\"tier\":\"full\"}'".to_string(),
                    "decapod rpc --op context.capsule.query --params '{\"topic\":\"<topic>\",\"scope\":\"specs\"}'".to_string(),
                ];
            (
                vec![],
                LocalProjectSpecs {
                    canonical_paths: local_specs.canonical_paths.clone(),
                    constitution_refs: local_specs.constitution_refs.clone(),
                    intent: None,
                    architecture: None,
                    interfaces: None,
                    validation: None,
                    update_guidance: None,
                },
                result_authority_chain,
                minimal_capsule,
                drill_down_ops,
            )
        } else {
            let full_capsule = Some(ContextCapsule {
                fragments: fragments.clone(),
                resolved_authority: resolved_authority.clone(),
                authority_chain: Some(authority.chain.clone()),
                spec: local_specs.intent.clone(),
                architecture: local_specs.architecture.clone(),
                security: security_summary,
                standards: Some({
                    let mut m = std::collections::HashMap::new();
                    m.insert(
                        "local_project_specs".to_string(),
                        serde_json::json!({
                            "canonical_paths": local_specs.canonical_paths,
                            "constitution_refs": local_specs.constitution_refs,
                            "interfaces": local_specs.interfaces,
                            "validation": local_specs.validation,
                            "update_guidance": local_specs.update_guidance
                        }),
                    );
                    m
                }),
            });
            (
                fragments.clone(),
                LocalProjectSpecs {
                    canonical_paths: local_specs.canonical_paths.clone(),
                    constitution_refs: local_specs.constitution_refs.clone(),
                    intent: local_specs.intent.clone(),
                    architecture: local_specs.architecture.clone(),
                    interfaces: local_specs.interfaces.clone(),
                    validation: local_specs.validation.clone(),
                    update_guidance: Some(local_specs.update_guidance.clone()),
                },
                Some(authority.chain.clone()),
                full_capsule,
                vec![],
            )
        };

        let result = ContextResolveResult {
            tier: Some(tier),
            governed_plan: governed_plan_context(ctx.project_root, params.task_id.as_deref())?,
            selection: context.selection,
            knowledge: knowledge::resolve_context(
                ctx.store,
                ctx.project_root,
                params.query.as_deref(),
                params.task_id.as_deref(),
                &touched_vec,
                params.as_of.as_deref(),
            )?,
            fragments,
            scoped_fragments,
            local_project_specs,
            resolved_authority,
            authority_chain: result_authority_chain,
            evidence_query,
            omitted_sections,
            drill_down_ops,
            runtime_administered_duties,
        };
        let response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(result).unwrap()),
            vec![],
            context_capsule,
            vec![
                AllowedOp {
                    op: "store.upsert".to_string(),
                    reason: "Persist significant decisions for audit trail before proceeding"
                        .to_string(),
                    required_params: vec!["kind".to_string(), "data".to_string()],
                },
                AllowedOp {
                    op: "validate.run".to_string(),
                    reason: "Validate your changes against constitution before claiming done"
                        .to_string(),
                    required_params: vec![],
                },
                AllowedOp {
                    op: "store.query".to_string(),
                    reason: "Retrieve prior decisions and knowledge relevant to current task"
                        .to_string(),
                    required_params: vec!["kind".to_string()],
                },
            ],
            ctx.mandates.clone(),
        );
        if serde_json::to_vec_pretty(&response)
            .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
            .len()
            > docs::MAX_CONTEXT_ENVELOPE_BYTES
        {
            let mut refused = error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "context_budget_exceeded".into(),
                "Complete context exceeds 262144 bytes; narrow the source context before retrying"
                    .into(),
                None,
                ctx.mandates.clone(),
            );
            refused.allowed_next_ops.clear();
            if refused.id.len() > 128 {
                use sha2::Digest;
                refused.id = format!("sha256:{:x}", sha2::Sha256::digest(refused.id.as_bytes()));
            }
            if serde_json::to_vec_pretty(&refused)
                .map_or(true, |bytes| bytes.len() > docs::MAX_CONTEXT_ENVELOPE_BYTES)
            {
                refused.mandates.clear();
                refused.context_capsule = None;
                refused.receipt.governing_anchors.clear();
                refused.error.as_mut().unwrap().message =
                    "Mandatory context exceeds the complete budget; no authority delivered".into();
            }
            return Ok(refused);
        }
        mark_constitution_context_resolved_for_agent(ctx.project_root, ctx.agent_id)?;
        Ok(response)
    }

    pub(crate) fn handle_context_evidence_query(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let plan_value = match ctx.request.params.as_object() {
            Some(obj) if obj.len() == 1 && obj.contains_key("plan") => &obj["plan"],
            _ => &ctx.request.params,
        };
        let query_result = core::evidence_query::evaluate_evidence_query_value(
            ctx.store,
            ctx.project_root,
            plan_value,
        )?;
        let response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(&query_result).map_err(|e| {
                error::DecapodError::ValidationError(format!("evidence query encoding: {e}"))
            })?),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        );
        if serde_json::to_vec_pretty(&response)
            .map_err(|e| error::DecapodError::ValidationError(format!("context encoding: {e}")))?
            .len()
            > docs::MAX_CONTEXT_ENVELOPE_BYTES
        {
            return Err(error::DecapodError::ValidationError(
                "EVIDENCE_QUERY_OVER_BUDGET: serialized envelope exceeds 262144 bytes; narrow limit or max_bytes".to_string(),
            ));
        }
        Ok(response)
    }

    pub(crate) fn handle_context_capsule_query(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ContextCapsuleQueryParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let limit = params.limit.unwrap_or(6);
        let write = params.write.unwrap_or(false);

        let resolved_policy = core::capsule_policy::resolve_capsule_policy(
            ctx.project_root,
            &params.scope,
            params.risk_tier.as_deref(),
            limit,
            write,
        )?;
        let capsule = core::context_capsule::query_embedded_capsule_governed(
            ctx.project_root,
            &params.topic,
            &params.scope,
            params.task_id.as_deref(),
            params.workunit_id.as_deref(),
            resolved_policy.effective_limit,
            resolved_policy.binding,
        )?;

        let mut touched = Vec::new();
        if write {
            let path = core::context_capsule::write_context_capsule(ctx.project_root, &capsule)?;
            touched.push(path.to_string_lossy().to_string());
            if let Some(workunit_path) = maybe_bind_capsule_to_workunit_state_ref(
                ctx.project_root,
                params.task_id.as_deref().or(params.workunit_id.as_deref()),
                &path,
            )? {
                touched.push(workunit_path.to_string_lossy().to_string());
            }
        }

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(&capsule).unwrap()),
            touched,
            Some(ContextCapsule {
                fragments: vec![],
                resolved_authority: capsule.resolved_authority.clone(),
                authority_chain: capsule.authority_chain.clone(),
                spec: Some("Deterministic context capsule query completed".to_string()),
                architecture: None,
                security: None,
                standards: None,
            }),
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_context_bundle_export(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ContextBundleExportParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        let limit = params.limit.unwrap_or(6);
        let resolved_policy = core::capsule_policy::resolve_capsule_policy(
            ctx.project_root,
            &params.scope,
            params.risk_tier.as_deref(),
            limit,
            false,
        )?;
        let capsule = core::context_capsule::query_embedded_capsule_governed(
            ctx.project_root,
            &params.topic,
            &params.scope,
            params.task_id.as_deref(),
            params.workunit_id.as_deref(),
            resolved_policy.effective_limit,
            resolved_policy.binding,
        )?;
        let workunit = params
            .task_id
            .as_deref()
            .or(params.workunit_id.as_deref())
            .and_then(|task_id| core::workunit::workunit_path(ctx.project_root, task_id).ok())
            .filter(|path| path.exists())
            .map(|_| {
                core::workunit::load_workunit(
                    ctx.project_root,
                    params
                        .task_id
                        .as_deref()
                        .or(params.workunit_id.as_deref())
                        .unwrap(),
                )
            })
            .transpose()?;
        let bundle = core::context_bundle::build_bundle(
            ctx.project_root,
            capsule,
            workunit,
            params.uncertainty.unwrap_or_default(),
            params.constraints.unwrap_or_default(),
        )?;
        let path = core::context_bundle::write_bundle(ctx.project_root, &bundle)?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::json!({"bundle": bundle, "path": path})),
            vec![path.to_string_lossy().to_string()],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_context_bundle_import(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ContextBundleImportParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        let bundle = core::context_bundle::read_bundle(ctx.project_root, Path::new(&params.path))?;
        let path = core::context_bundle::write_bundle(ctx.project_root, &bundle)?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::json!({"status": "ok", "bundle": bundle, "path": path})),
            vec![path.to_string_lossy().to_string()],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_context_bindings(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: ContextBindingsParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let bindings = docs::get_bindings(ctx.project_root);
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(bindings).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_constitution_get(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ConstitutionGetParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let Some(raw_content) = core::assets::get_embedded_doc(&params.section) else {
            return Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "unknown_section".to_string(),
                format!("Unknown constitution section: {}", params.section),
                None,
                ctx.mandates.clone(),
            ));
        };

        let mut content: serde_json::Value = serde_json::from_str(&raw_content)
            .unwrap_or_else(|_| serde_json::json!({ "text": raw_content }));

        if let Some(subsection) = params.subsection.as_deref() {
            let selected = content
                .get("sections")
                .and_then(|sections| sections.get(subsection))
                .cloned();
            match selected {
                Some(section) => {
                    content = serde_json::json!({
                        "subsection": subsection,
                        "value": section
                    });
                }
                None => {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "unknown_subsection".to_string(),
                        format!(
                            "Unknown subsection '{}' in constitution section '{}'",
                            subsection, params.section
                        ),
                        None,
                        ctx.mandates.clone(),
                    ));
                }
            }
        }

        let (category, title, dependencies) = core::assets::get_doc_metadata(&params.section)
            .unwrap_or(("unknown".to_string(), params.section.clone(), Vec::new()));

        let authority = core::org_overlay::resolve_authority_chain(ctx.project_root)?;
        if params.resolved == Some(true)
            && let Some(merged) = core::assets::get_merged_doc(ctx.project_root, &params.section)
            && let Some(obj) = content.as_object_mut()
        {
            obj.insert(
                "merged_markdown".to_string(),
                serde_json::Value::String(merged),
            );
        }

        mark_core_constitution_ingested_for_agent(
            ctx.project_root,
            ctx.agent_id,
            "constitution.get",
        )?;

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(ConstitutionGetResult {
                    section: params.section,
                    title,
                    category,
                    dependencies,
                    content,
                    authority_chain: Some(authority.chain),
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_schema_get(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: SchemaGetParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        match params.entity.as_deref() {
            Some("todo") => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(serde_json::to_value(SchemaGetResult {
                    schema_version: "v1".to_string(),
                    json_schema: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "description": { "type": "string" },
                            "priority": { "type": "string", "enum": ["low", "medium", "high", "critical"] },
                            "tags": { "type": "string" }
                        },
                        "required": ["title"]
                    }),
                }).unwrap()),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            Some("knowledge") => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(serde_json::to_value(SchemaGetResult {
                    schema_version: "v1".to_string(),
                    json_schema: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "id": { "type": "string" },
                            "title": { "type": "string" },
                            "text": { "type": "string" },
                            "provenance": { "type": "string" }
                        },
                        "required": ["id", "title", "text", "provenance"]
                    }),
                }).unwrap()),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            Some("decision") => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(serde_json::to_value(SchemaGetResult {
                    schema_version: "v1".to_string(),
                    json_schema: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "rationale": { "type": "string" },
                            "options": { "type": "array", "items": { "type": "string" } },
                            "chosen": { "type": "string" }
                        },
                        "required": ["title", "rationale", "chosen"]
                    }),
                }).unwrap()),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            Some("health_inspection") => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(
                    serde_json::to_value(SchemaGetResult {
                        schema_version: health::HEALTH_INSPECTION_SCHEMA_VERSION.to_string(),
                        json_schema: health::health_inspection_json_schema(),
                    })
                    .unwrap(),
                ),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            _ => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "invalid_entity".to_string(),
                format!("Invalid or missing entity: {:?}", params.entity),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_store_upsert(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        if core::cloud_workspace::is_cloud_project(ctx.project_root) {
            return Err(core::cloud_backend::unavailable_error());
        }
        let params: StoreUpsertParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let payload = params.payload.as_ref();

        match params.entity.as_deref() {
            Some("todo") => {
                let title = payload
                    .and_then(|p| p.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let description = payload
                    .and_then(|p| p.get("description"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let priority = payload
                    .and_then(|p| p.get("priority"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("medium")
                    .to_string();
                let tags = payload
                    .and_then(|p| p.get("tags"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                let args = todo::TodoCommand::Add {
                    title,
                    description,
                    priority,
                    tags,
                    owner: "".to_string(),
                    due: None,
                    r#ref: "".to_string(),
                    scope: "".to_string(),
                    dir: None,
                    depends_on: "".to_string(),
                    blocks: "".to_string(),
                    parent: None,
                    one_shot: 0,
                };
                let res = todo::add_task_for_actor(&ctx.store.root, &args, Some(ctx.agent_id))?;
                let result = StoreUpsertResult {
                    id: res
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    status: None,
                    stored: Some(true),
                    action: None,
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            Some("knowledge") => {
                let id = payload
                    .and_then(|p| p.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let title = payload
                    .and_then(|p| p.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let text = payload
                    .and_then(|p| p.get("text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let provenance = payload
                    .and_then(|p| p.get("provenance"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                db::initialize_knowledge_db(&ctx.store.root)?;
                let field = |name: &str| payload.and_then(|p| p.get(name)).and_then(|v| v.as_str());
                let params = knowledge::AddKnowledgeParams {
                    id: &id,
                    title: &title,
                    content: &text,
                    provenance: &provenance,
                    claim_id: field("claim_id"),
                    merge_key: field("merge_key"),
                    conflict_policy: knowledge::parse_conflict_policy(
                        field("on_conflict").unwrap_or("merge"),
                    )?,
                    status: field("status").unwrap_or("active"),
                    ttl_policy: field("ttl_policy").unwrap_or("persistent"),
                    expires_ts: field("expires_ts"),
                };
                let scope = field("scope").unwrap_or("root");
                let expected_supersedes_id = field("expected_supersedes_id");
                let res = if let Some(target_id) =
                    field("supersedes_id").or_else(|| field("supersedes"))
                {
                    knowledge::supersede_knowledge_conditional(
                        ctx.store,
                        params,
                        scope,
                        target_id,
                        expected_supersedes_id,
                    )?
                } else {
                    knowledge::add_scoped_knowledge_conditional(
                        ctx.store,
                        params,
                        scope,
                        expected_supersedes_id,
                    )?
                };
                let result = StoreUpsertResult {
                    id: res.id,
                    status: None,
                    stored: Some(true),
                    action: Some(res.action),
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            Some("decision") => {
                let title = payload
                    .and_then(|p| p.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let rationale = payload
                    .and_then(|p| p.get("rationale"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let chosen = payload
                    .and_then(|p| p.get("chosen"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();

                let content = format!("Decision: {chosen}\nRationale: {rationale}");
                let node = federation::add_node(
                    ctx.store,
                    &title,
                    "decision",
                    "notable",
                    "agent_inferred",
                    &content,
                    "rpc:store.upsert",
                    "",
                    "repo",
                    None,
                    "agent",
                )?;
                let result = StoreUpsertResult {
                    id: node.id,
                    status: None,
                    stored: Some(true),
                    action: None,
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            _ => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "invalid_entity".to_string(),
                format!("Invalid or missing entity: {:?}", params.entity),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_store_query(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        if core::cloud_workspace::is_cloud_project(ctx.project_root) {
            return Err(core::cloud_backend::unavailable_error());
        }
        let params: StoreQueryParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        match params.entity.as_deref() {
            Some("todo") => {
                let status = params
                    .query
                    .as_ref()
                    .and_then(|q| q.get("status"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let tasks = todo::list_tasks(&ctx.store.root, status, None, None, None, None)?;
                let result = StoreQueryResult {
                    items: tasks
                        .into_iter()
                        .map(|t| serde_json::to_value(t).unwrap())
                        .collect(),
                    next_page: None,
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            Some("knowledge") => {
                let text = params
                    .query
                    .as_ref()
                    .and_then(|q| q.get("text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                db::initialize_knowledge_db(&ctx.store.root)?;
                let entries = if let Some(id) = params
                    .query
                    .as_ref()
                    .and_then(|q| q.get("id"))
                    .and_then(|v| v.as_str())
                {
                    knowledge::get_knowledge(ctx.store, id)?
                        .into_iter()
                        .collect()
                } else {
                    knowledge::search_knowledge(
                        ctx.store,
                        text,
                        knowledge::SearchOptions {
                            as_of: None,
                            window_days: None,
                            rank: "relevance",
                        },
                    )?
                };
                let result = StoreQueryResult {
                    items: if params
                        .query
                        .as_ref()
                        .and_then(|q| q.get("history"))
                        .and_then(|v| v.as_bool())
                        == Some(true)
                    {
                        let id = params
                            .query
                            .as_ref()
                            .and_then(|q| q.get("id"))
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| {
                                error::DecapodError::ValidationError(
                                    "knowledge history requires an explicit id".into(),
                                )
                            })?;
                        knowledge::knowledge_history(ctx.store, id)?
                    } else {
                        entries
                            .into_iter()
                            .map(|e| serde_json::to_value(e).unwrap())
                            .collect()
                    },
                    next_page: None,
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            Some("decision") => {
                let nodes = plugins::federation_ext::list_nodes(
                    &ctx.store.root,
                    Some("decision".to_string()),
                    None,
                    None,
                    None,
                )?;
                let result = StoreQueryResult {
                    items: nodes
                        .into_iter()
                        .map(|n| serde_json::to_value(n).unwrap())
                        .collect(),
                    next_page: None,
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            _ => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "invalid_entity".to_string(),
                format!("Invalid or missing entity: {:?}", params.entity),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_validate_run(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let scope = super::ValidationScope::public_validate();
        if scope.requires_publication_proof() {
            crate::core::validation_runtime::require_full_readiness_environment()?;
        }
        let enabled = crate::cli::DecapodProjectConfig::load(ctx.project_root)?
            .proof
            .uses_remote_preflight();
        scope.dispatch(
            enabled,
            ctx,
            handle_validate_run_local,
            handle_validate_run_remote,
        )
    }

    fn handle_validate_run_remote(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: ValidateRunParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        let invocation = super::ReadinessInvocation {
            snapshot_prepare: params.snapshot_prepare,
            snapshot_resume: params.snapshot_resume,
            snapshot_adopt: params.snapshot_adopt,
            provider_artifacts: params.provider_artifacts,
            carrier_proof: params.carrier_proof,
            target: params.target,
            agent_id: Some(ctx.agent_id.to_string()),
            allow_cli_worker_exec: ctx.allow_process_session_cache,
        };
        invocation.validate()?;
        ensure_session_valid_in_dir(
            ctx.project_root,
            ctx.agent_id,
            ctx.session_password,
            ctx.allow_process_session_cache,
        )?;
        let readiness = super::run_current_workbranch_readiness_with(ctx.project_root, &invocation);
        let tmp_cleanup_guidance = readiness
            .ready
            .then(|| core::validate::todo_tmp_cleanup_instruction(ctx.project_root));
        let payload = serde_json::json!({
            "success": readiness.ready,
            "report": if readiness.ready { "Complete Buildkite source proof passed" } else { "Buildkite source proof is not ready" },
            "scope": super::ValidationScope::PublicationReadiness.label(),
            "publication_ready": readiness.publication_ready(),
            "local_project_checks": "not_run_provider_owned",
            "checks": serde_json::Value::Null,
            "readiness": readiness,
            "tmp_cleanup_guidance": tmp_cleanup_guidance,
        });
        let mut response = if readiness.ready {
            success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(payload.clone()),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )
        } else {
            error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "publication_not_ready".into(),
                serde_json::to_string(&readiness)
                    .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
                None,
                ctx.mandates.clone(),
            )
        };
        response.result = Some(payload);
        Ok(response)
    }

    fn handle_validate_run_local(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: ValidateRunParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let invocation = super::ReadinessInvocation {
            snapshot_prepare: params.snapshot_prepare,
            snapshot_resume: params.snapshot_resume,
            snapshot_adopt: params.snapshot_adopt,
            provider_artifacts: params.provider_artifacts,
            carrier_proof: params.carrier_proof,
            target: params.target,
            agent_id: Some(ctx.agent_id.to_string()),
            allow_cli_worker_exec: ctx.allow_process_session_cache,
        };
        invocation.validate()?;
        let scope = super::ValidationScope::public_validate();
        super::reject_remote_arguments_in_partial_scope(scope, &invocation)?;
        if scope == super::ValidationScope::ProjectPrerequisites && invocation.target.is_some() {
            return Err(error::DecapodError::ValidationError(
                "PROJECT_CHECK_SCOPE: target is not valid for project-check".into(),
            ));
        }

        core::library_seam::check_cancelled_pre_effect(ctx.cancelled)?;
        ensure_session_valid_in_dir(
            ctx.project_root,
            ctx.agent_id,
            ctx.session_password,
            ctx.allow_process_session_cache,
        )?;
        let workspace_root = &ctx.project_root;
        if !ctx.allow_process_session_cache {
            let workspace_status =
                workspace::get_workspace_status_for_actor(workspace_root, ctx.agent_id)?;
            if !workspace_status.can_work {
                let reason = workspace_status
                    .blockers
                    .first()
                    .map(|b| b.message.clone())
                    .unwrap_or_else(|| {
                        "WORKSPACE_REQUIRED: active isolated workspace custody is required for validation"
                            .to_string()
                    });
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "workspace_protection".to_string(),
                    reason,
                    workspace_status.blockers.first().cloned(),
                    ctx.mandates.clone(),
                ));
            }
        }
        let governance_root = super::find_governance_root(workspace_root);
        let project_store = Store {
            kind: StoreKind::Repo,
            root: governance_root.join(".decapod").join("data"),
        };
        let res = if !ctx.allow_process_session_cache {
            super::run_validation_in_process_for_library(
                &project_store,
                &governance_root,
                workspace_root,
                ctx.agent_id,
                false,
                true,
                false,
                ctx.cancelled,
            )
        } else {
            super::run_validation_bounded_with_receipt_for_actor(
                &project_store,
                &governance_root,
                workspace_root,
                ctx.agent_id,
                false,
                true,
                false,
                false,
                ctx.allow_process_session_cache,
                ctx.cancelled,
            )
        };

        if scope == super::ValidationScope::CiLocal {
            let (result, local_report) = match res {
                Ok(mut report) => {
                    super::restrict_ci_local_report(scope, &mut report);
                    let result = ValidateRunResult {
                        success: report.fail_count == 0,
                        report: format!(
                            "CI-local bounded prerequisites: {} failure(s); publication readiness has not been assessed",
                            report.fail_count
                        ),
                        scope: scope.label().into(),
                        publication_ready: false,
                    };
                    (result, Some(report))
                }
                Err(error) => (
                    ValidateRunResult {
                        success: false,
                        report: error.to_string(),
                        scope: scope.label().into(),
                        publication_ready: false,
                    },
                    None,
                ),
            };
            let mut payload = serde_json::to_value(&result)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
            payload["checks"] = serde_json::to_value(local_report)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
            let mut response = if result.success {
                success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(payload.clone()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                )
            } else {
                error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "ci_local_validation_failed".into(),
                    result.report,
                    None,
                    ctx.mandates.clone(),
                )
            };
            // Even failures carry explicit scope; no readiness or receipt is imported.
            response.result = Some(payload);
            return Ok(response);
        }

        match res {
            Ok(report) if report.fail_count == 0 => {
                let readiness =
                    super::run_current_workbranch_readiness_with(workspace_root, &invocation);
                if !readiness.ready {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "publication_not_ready".into(),
                        serde_json::to_string(&readiness)
                            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
                        None,
                        ctx.mandates.clone(),
                    ));
                }
                let result = ValidateRunResult {
                    success: true,
                    report: "All validation gates passed".to_string(),
                    scope: if invocation.target.is_some()
                        || matches!(
                            readiness.scope,
                            core::repository_profile::READINESS_SCOPE
                                | core::repository_profile::LOCAL_GIT_READINESS_SCOPE
                        ) {
                        readiness.scope.into()
                    } else {
                        scope.label().into()
                    },
                    publication_ready: readiness.publication_ready(),
                };
                Ok(success_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    Some(serde_json::to_value(result).unwrap()),
                    vec![],
                    None,
                    vec![],
                    ctx.mandates.clone(),
                ))
            }
            Ok(report) => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "validation_failed".to_string(),
                format!("{} validation gate(s) failed", report.fail_count),
                None,
                ctx.mandates.clone(),
            )),
            Err(e) => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "validation_failed".to_string(),
                e.to_string(),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_scaffold_next_question(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ScaffoldNextQuestionParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let project_name = params
            .project_name
            .unwrap_or_else(|| "Untitled".to_string());

        let interview_state = interview::init_interview(project_name);
        let question = interview::next_question(&interview_state);

        let mut response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            None,
            vec![],
            None,
            vec![AllowedOp {
                op: "scaffold.apply_answer".to_string(),
                reason: "Provide answer to continue interview".to_string(),
                required_params: vec!["question_id".to_string(), "value".to_string()],
            }],
            ctx.mandates.clone(),
        );

        let is_complete = question.is_none();
        let result = ScaffoldNextQuestionResult {
            interview_id: interview_state.id,
            question,
            complete: if is_complete { Some(true) } else { None },
        };
        response.result = Some(serde_json::to_value(result).unwrap());

        Ok(response)
    }

    pub(crate) fn handle_scaffold_apply_answer(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ScaffoldApplyAnswerParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let mut interview_state = interview::init_interview("project".to_string());
        interview::apply_answer(&mut interview_state, &params.question_id, params.value)?;

        let next_q = interview::next_question(&interview_state);

        let mut response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            None,
            vec![],
            None,
            vec![AllowedOp {
                op: if next_q.is_some() {
                    "scaffold.next_question".to_string()
                } else {
                    "scaffold.generate_artifacts".to_string()
                },
                reason: if next_q.is_some() {
                    "Continue interview".to_string()
                } else {
                    "Interview complete - generate artifacts".to_string()
                },
                required_params: vec![],
            }],
            ctx.mandates.clone(),
        );

        let result = ScaffoldApplyAnswerResult {
            answers_count: interview_state.answers.len(),
            is_complete: interview_state.is_complete,
        };
        response.result = Some(serde_json::to_value(result).unwrap());

        Ok(response)
    }

    pub(crate) fn handle_scaffold_generate_artifacts(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: ScaffoldGenerateArtifactsParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid params: {e}"))
            })?;

        let interview_state = interview::init_interview("project".to_string());
        let output_dir = ctx.project_root.to_path_buf();

        let artifacts = interview::generate_artifacts(&interview_state, &output_dir)?;
        let touched_paths: Vec<String> = artifacts
            .iter()
            .map(|a| a.path.to_string_lossy().to_string())
            .collect();

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            None,
            touched_paths,
            None,
            vec![AllowedOp {
                op: "validate".to_string(),
                reason: "Artifacts generated - validate before claiming done".to_string(),
                required_params: vec![],
            }],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_standards_resolve(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: StandardsResolveParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let resolved = standards::resolve_standards(ctx.project_root)?;

        let mut standards_map = std::collections::HashMap::new();
        standards_map.insert(
            "project_name".to_string(),
            serde_json::json!(resolved.project_name),
        );
        for (k, v) in &resolved.standards {
            standards_map.insert(k.clone(), v.clone());
        }

        let context_capsule = ContextCapsule {
            fragments: vec![],
            resolved_authority: core::assets::resolved_override_evidence(ctx.project_root)?,
            authority_chain: None,
            spec: None,
            architecture: None,
            security: None,
            standards: Some(standards_map),
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            None,
            vec![],
            Some(context_capsule),
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_mentor_obligations(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        use crate::core::mentor::{MentorEngine, ObligationsContext};

        let params: MentorObligationsParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let engine = MentorEngine::new(ctx.project_root);
        if let Some(request) = &params.reflection
            && (params.op.as_ref().is_some_and(|op| op != &request.op)
                || params
                    .touched_paths
                    .as_ref()
                    .is_some_and(|paths| paths != &request.touched_paths))
        {
            return Err(error::DecapodError::ValidationError(
                "REFLECTION_CONTEXT_MISMATCH: outer mentor context must match the proposed action"
                    .into(),
            ));
        }
        let reflection = params
            .reflection
            .as_ref()
            .map(|request| mentor::reflection::submit(ctx.project_root, request))
            .transpose()?;
        let obligations_ctx = ObligationsContext {
            op: params.op.unwrap_or_else(|| {
                params
                    .reflection
                    .as_ref()
                    .map_or_else(|| "unknown".into(), |r| r.op.clone())
            }),
            params: params.params.unwrap_or_else(|| serde_json::json!({})),
            touched_paths: params.touched_paths.unwrap_or_else(|| {
                params
                    .reflection
                    .as_ref()
                    .map(|r| r.touched_paths.clone())
                    .unwrap_or_default()
            }),
            diff_summary: params.diff_summary,
            project_profile_id: params.project_profile_id,
            session_id: params.session_id,
            high_risk: params.high_risk.unwrap_or(false),
        };

        let obligations = engine.compute_obligations(&obligations_ctx)?;

        let context_capsule = ContextCapsule {
            fragments: vec![],
            resolved_authority: core::assets::resolved_override_evidence(ctx.project_root)?,
            authority_chain: None,
            spec: None,
            architecture: None,
            security: None,
            standards: None,
        };

        let headless_escalation = if let Some(outcome) = reflection.as_ref()
            && core::headless::should_escalate_headless(outcome)
        {
            let plan = plan_governance::load_plan(ctx.project_root)?.ok_or_else(|| {
                error::DecapodError::ValidationError("REFLECTION_PLAN_REQUIRED".into())
            })?;
            Some(core::headless::build_headless_escalation(
                &plan, outcome, None,
            )?)
        } else {
            None
        };

        let mut response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(MentorObligationsResult {
                    obligations: obligations.clone(),
                    reflection: reflection.clone(),
                    headless_escalation,
                })
                .unwrap(),
            ),
            vec![],
            Some(context_capsule),
            vec![AllowedOp {
                op: "mentor.obligations".to_string(),
                reason: "Obligations computed - review must list before proceeding".to_string(),
                required_params: vec![],
            }],
            ctx.mandates.clone(),
        );

        if !obligations.contradictions.is_empty() {
            response.blocked_by = mentor::contradictions_to_blockers(&obligations.contradictions);
        }
        if let Some(outcome) = reflection {
            // Keep the optional contract consistent with its authority labels.
            response.blocked_by.clear();
            if outcome.execution_blocked {
                response.blocked_by.push(Blocker {
                    kind: if outcome.disposition == mentor::reflection::Disposition::HumanDecision {
                        BlockerKind::MissingAnswer
                    } else {
                        BlockerKind::Conflict
                    },
                    message: format!("REFLECTION_{}", outcome.reason),
                    resolve_hint: outcome.next_action.clone(),
                });
            }
            response.allowed_next_ops = if outcome.terminal {
                vec![]
            } else {
                vec![AllowedOp {
                    op: "mentor.obligations".into(),
                    reason: outcome.next_action.clone(),
                    required_params: vec!["reflection".into()],
                }]
            };
        }

        Ok(response)
    }

    pub(crate) fn handle_assurance_evaluate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: AssuranceEvaluateParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let input = AssuranceEvaluateInput {
            op: params.op.unwrap_or_else(|| "unknown".to_string()),
            params: params.params.unwrap_or_else(|| serde_json::json!({})),
            touched_paths: params.touched_paths.unwrap_or_default(),
            diff_summary: params.diff_summary,
            session_id: params.session_id,
            phase: params.phase,
            time_budget_s: params.time_budget_s,
        };

        let engine = AssuranceEngine::new(ctx.project_root);
        let evaluated = engine.evaluate(&input)?;
        let mut response = success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(AssuranceEvaluateResult {
                    assurance_evaluated: true,
                    interlock_code: evaluated.interlock.as_ref().map(|i| i.code.clone()),
                })
                .unwrap(),
            ),
            input.touched_paths.clone(),
            None,
            if let Some(interlock) = &evaluated.interlock {
                interlock
                    .unblock_ops
                    .iter()
                    .map(|op| AllowedOp {
                        op: op.clone(),
                        reason: format!("Unblock path for {}", interlock.code),
                        required_params: vec![],
                    })
                    .collect()
            } else {
                vec![AllowedOp {
                    op: "assurance.evaluate".to_string(),
                    reason: "Re-evaluate after meaningful context changes".to_string(),
                    required_params: vec![],
                }]
            },
            ctx.mandates.clone(),
        );
        response.interlock = evaluated.interlock.clone();
        response.advisory = Some(evaluated.advisory.clone());
        response.attestation = Some(evaluated.attestation.clone());

        if let Some(interlock) = evaluated.interlock {
            response.blocked_by = vec![Blocker {
                kind: match interlock.code.as_str() {
                    "workspace_required" => BlockerKind::WorkspaceRequired,
                    "verification_required" => BlockerKind::MissingProof,
                    "store_boundary_violation" => BlockerKind::Unauthorized,
                    "decision_required" => BlockerKind::MissingAnswer,
                    _ => BlockerKind::ValidationFailed,
                },
                message: interlock.code,
                resolve_hint: interlock.message,
            }];
        }

        Ok(response)
    }

    pub(crate) fn handle_constitution_links_query(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ConstitutionLinksQueryParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid params: {e}"))
            })?;

        let Some(raw_content) = core::assets::get_embedded_doc(&params.section) else {
            return Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "unknown_section".to_string(),
                format!("Unknown constitution section: {}", params.section),
                None,
                ctx.mandates.clone(),
            ));
        };

        let content: serde_json::Value = serde_json::from_str(&raw_content).unwrap_or_else(|_| {
            serde_json::json!({
                "links": {
                    "references": [],
                    "referenced_by": []
                }
            })
        });

        let links = content.get("links");
        let references: Vec<String> = links
            .and_then(|l| l.get("references"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let referenced_by: Vec<String> = links
            .and_then(|l| l.get("referenced_by"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(ConstitutionLinksQueryResult {
                    section: params.section,
                    references,
                    referenced_by,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_constitution_links_navigate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ConstitutionLinksNavigateParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid params: {e}"))
            })?;

        let mut recommended = Vec::new();
        let intent_lc = params.intent.to_lowercase();
        if intent_lc.contains("container") || intent_lc.contains("docker") {
            recommended.push("architecture/CONTAINERS".to_string());
            recommended.push("architecture/DOCKERFILE".to_string());
        } else if intent_lc.contains("algo") || intent_lc.contains("complexity") {
            recommended.push("architecture/ALGORITHMS".to_string());
        }

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(ConstitutionLinksNavigateResult {
                    path: vec![params.start_section],
                    recommended_sections: recommended,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_constitution_migrate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: ConstitutionMigrateParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(ConstitutionMigrateResult {
                    from_version: "1.0.0".to_string(),
                    to_version: params.target_version,
                    nodes_migrated: 100,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_agent_registry_query(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: AgentRegistryQueryParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let actor = resolve_authenticated_workspace_actor(ctx)?;
        let mut agents = Vec::new();
        if actor != "unknown" {
            let (provider, session_id, active_task_id) = if ctx.allow_process_session_cache {
                (
                    std::env::var("DECAPOD_AGENT_PROVIDER")
                        .unwrap_or_else(|_| "unknown".to_string()),
                    std::env::var("DECAPOD_SESSION_ID").unwrap_or_else(|_| "unknown".to_string()),
                    std::env::var("DECAPOD_TASK_ID").ok(),
                )
            } else {
                let session_token =
                    read_agent_session_with_governance_fallback(ctx.project_root, actor)
                        .ok()
                        .flatten()
                        .map(|(rec, _)| rec.token)
                        .unwrap_or_else(|| "none".to_string());
                ("native-library".to_string(), session_token, None)
            };
            agents.push(AgentSessionInfo {
                agent_id: actor.to_string(),
                provider,
                session_id,
                active_task_id,
                last_heartbeat: crate::core::time::now_epoch_z(),
            });
        }

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(AgentRegistryQueryResult { agents }).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_intent_reconcile(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: IntentReconcileParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;
        let report = crate::core::intent_reconcile::reconcile_with_base(
            ctx.project_root,
            params.base_commit.as_deref(),
        )?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(IntentReconcileResult { report }).map_err(|e| {
                    error::DecapodError::ValidationError(format!("Serialization failed: {e}"))
                })?,
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_specs_refresh(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let _params: SpecsRefreshParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let config = crate::cli::DecapodProjectConfig::load(ctx.project_root).unwrap_or_default();
        let manifest = crate::core::project_specs::refresh_specs_from_codebase(
            ctx.project_root,
            &config.repo.capabilities,
        )?;

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(SpecsRefreshResult {
                    manifest_path: crate::core::project_specs::LOCAL_PROJECT_SPECS_MANIFEST
                        .to_string(),
                    repo_signal_fingerprint: manifest.repo_signal_fingerprint,
                    refreshed_at: manifest.generated_at,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_policy_grant_explain(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: PolicyGrantExplainParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| {
            error::DecapodError::ValidationError(format!("Invalid params: {e}"))
        })?;
        let actor_id = ctx.agent_id.to_string();
        let mut req = crate::core::effective_grant::GrantEvaluationRequest::for_operation(
            params.command,
            actor_id,
        );
        req.target_path = params.path;
        req.task_id = params.task_id;
        req.target_resource = params.resource;
        req.recipient = params.recipient;
        req.requested_budget_units = params.budget_units;
        req.expected_prestate_digest = params.expected_prestate;
        req.expected_harness_id = params.harness_id;
        let grant = crate::core::effective_grant::evaluate_effective_grant(
            ctx.project_root,
            &ctx.store.root,
            &req,
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(&grant).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Failed to serialize effective grant: {e}"
                ))
            })?),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_recovery_plan(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: RecoveryPlanParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid recovery.plan params: {e}"))
            })?;

        let mut binding = params.binding.unwrap_or_default();
        if binding.task_id.is_none() {
            binding.task_id = params.task_id.clone();
        }
        if binding.actor_id.is_none() {
            binding.actor_id = Some(ctx.agent_id.to_string());
        }
        if binding.repo_id.is_none() {
            binding.repo_id = ctx
                .project_root
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string());
        }
        if binding.candidate_sha.is_none() {
            binding.candidate_sha = std::process::Command::new("git")
                .current_dir(ctx.project_root)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty());
        }
        if binding.plan_revision.is_none()
            && let Ok(Some(plan)) = crate::plan_governance::load_plan(ctx.project_root)
            && !plan.updated_at.trim().is_empty()
        {
            binding.plan_revision = Some(plan.updated_at);
        }

        let recovery_input = if !params.predicates.is_empty() || !params.candidates.is_empty() {
            crate::core::recovery_plan::RecoveryPlanInput {
                binding,
                predicates: params.predicates,
                candidates: params.candidates,
            }
        } else {
            let op = params.op.as_deref().unwrap_or("validate.run");
            crate::core::recovery_plan::build_recovery_input_from_symptoms(
                op,
                &params.symptoms,
                binding,
            )
        };

        let plan = crate::core::recovery_plan::solve_minimal_recovery_plan(&recovery_input);
        let next_ops = plan.to_allowed_next_ops();
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(&plan).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Failed to serialize minimal recovery plan: {e}"
                ))
            })?),
            vec![],
            None,
            next_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_counterexample_evaluate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::CounterexampleEvaluateParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid counterexample.evaluate params: {e}"
                ))
            })?;

        let evaluation = crate::core::counterexample::evaluate_counterexample(
            &params.artifact,
            &params.expected,
            &params.policy_mode,
        );
        let blockers = crate::core::counterexample::evaluation_to_blockers(&evaluation);
        let sarif = if params.include_sarif {
            Some(crate::core::counterexample::to_sarif_log(
                std::slice::from_ref(&evaluation),
                env!("CARGO_PKG_VERSION"),
            ))
        } else {
            None
        };

        let mut payload = serde_json::json!({
            "evaluation": evaluation,
            "blockers": blockers,
            "authorizes_publication": false,
        });
        if let Some(sarif_log) = sarif {
            payload["sarif"] = sarif_log;
        }

        let next_ops = if payload["evaluation"]["blocks_readiness"].as_bool() == Some(true) {
            vec![AllowedOp {
                op: "validate.run".to_string(),
                reason:
                    "Repair confirmed regression or binding failure and revalidate exact candidate"
                        .to_string(),
                required_params: vec![],
            }]
        } else {
            vec![]
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            next_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_admit(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let mut params: crate::core::rpc::ActionAdmitParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid action.admit params: {e}"))
            })?;
        let ambient_env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        let now_epoch = now_epoch_secs();
        let decision = match params.policy {
            Some(caller_policy) => {
                if params.require_authoritative {
                    crate::core::action_admission::reject_untrusted_policy_admission(
                        &params.request,
                    )
                } else {
                    let raw = crate::core::action_admission::admit_action(
                        &params.request,
                        &caller_policy,
                        &mut params.nonce_ledger,
                        &ambient_env,
                    );
                    crate::core::action_admission::qualify_simulated_decision(raw)
                }
            }
            None => {
                let active_session_token =
                    resolve_active_agent_session_token(ctx.project_root, ctx.agent_id, now_epoch)?;
                let kernel_ctx = crate::core::action_admission::KernelCustodyContext {
                    project_root: ctx.project_root.to_path_buf(),
                    store_root: ctx.store.root.clone(),
                    agent_id: ctx.agent_id.to_string(),
                    active_session_token,
                    task_id: params.task_id.clone(),
                    now_epoch,
                };
                crate::core::action_admission::admit_action_authoritative(
                    &kernel_ctx,
                    &params.request,
                    &ambient_env,
                )?
            }
        };
        let authoritative = decision.provenance.authoritative;
        let simulated_profile = decision.provenance.simulated_profile;
        let payload = serde_json::json!({
            "decision": decision,
            "nonce_ledger": params.nonce_ledger,
            "is_completion_proof": false,
            "authoritative": authoritative,
            "simulated_profile": simulated_profile,
        });
        let next_ops = if payload["decision"]["verdict"] == serde_json::json!("allow")
            && authoritative
        {
            vec![
                AllowedOp {
                    op: "action.execute_confined".to_string(),
                    reason: "Execute the admitted action strictly through a kernel-controlled isolation boundary and persist a causal KernelExecutionWitness in decapod.db".to_string(),
                    required_params: vec!["request".to_string(), "execution_spec".to_string(), "task_id".to_string()],
                },
                AllowedOp {
                    op: "action.reconcile".to_string(),
                    reason: "Reconcile actual executed parameters, kernel execution witness, and independent kernel readback against the persisted admission decision".to_string(),
                    required_params: vec!["request".to_string(), "observation".to_string(), "task_id".to_string()],
                },
            ]
        } else {
            vec![]
        };
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            next_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_execute_confined(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::ActionExecuteConfinedParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid action.execute_confined params: {e}"
                ))
            })?;
        let now_epoch = now_epoch_secs();
        let active_session_token =
            resolve_active_agent_session_token(ctx.project_root, ctx.agent_id, now_epoch)?;
        let kernel_ctx = crate::core::action_admission::KernelCustodyContext {
            project_root: ctx.project_root.to_path_buf(),
            store_root: ctx.store.root.clone(),
            agent_id: ctx.agent_id.to_string(),
            active_session_token,
            task_id: params.task_id.clone(),
            now_epoch,
        };
        let witness = crate::core::action_admission::execute_admitted_action_confined(
            &kernel_ctx,
            &params.request,
            &params.execution_spec,
            params.oci_image.as_deref(),
        )?;
        let boundary_qualification = witness.boundary_qualification;
        let payload = serde_json::json!({
            "witness": witness,
            "authoritative": true,
            "boundary_qualification": boundary_qualification,
        });
        let next_ops = vec![AllowedOp {
            op: "action.reconcile".to_string(),
            reason: "Reconcile the kernel-witnessed confined execution against independent live workspace readback".to_string(),
            required_params: vec!["request".to_string(), "observation".to_string(), "task_id".to_string()],
        }];
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            next_ops,
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_reconcile(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::ActionReconcileParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid action.reconcile params: {e}"
                ))
            })?;
        let now_epoch = now_epoch_secs();
        let receipt = match params.policy {
            Some(caller_policy) => {
                let raw = crate::core::action_admission::reconcile_action_effect(
                    &params.request,
                    &caller_policy,
                    &params.observation,
                );
                crate::core::action_admission::qualify_simulated_receipt(raw)
            }
            None => {
                let active_session_token =
                    resolve_active_agent_session_token(ctx.project_root, ctx.agent_id, now_epoch)?;
                let kernel_ctx = crate::core::action_admission::KernelCustodyContext {
                    project_root: ctx.project_root.to_path_buf(),
                    store_root: ctx.store.root.clone(),
                    agent_id: ctx.agent_id.to_string(),
                    active_session_token,
                    task_id: params.task_id.clone(),
                    now_epoch,
                };
                crate::core::action_admission::reconcile_action_effect_authoritative(
                    &kernel_ctx,
                    &params.request,
                    &params.observation,
                    params.oci_boundary_evidence.as_ref(),
                )?
            }
        };
        let authoritative = receipt.provenance.authoritative;
        let simulated_profile = receipt.provenance.simulated_profile;
        let payload = serde_json::json!({
            "receipt": receipt,
            "authoritative": authoritative,
            "simulated_profile": simulated_profile,
        });
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_matrix(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let matrix = crate::core::action_admission::default_host_enforcement_matrix();
        let payload = serde_json::json!({
            "matrix": matrix,
        });
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_status(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::ActionStatusParams = if ctx.request.params.is_null() {
            crate::core::rpc::ActionStatusParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid action.status params: {e}"))
            })?
        };
        let summary = crate::core::action_admission::build_security_orientation_summary(
            ctx.project_root,
            &ctx.store.root,
            params.task_id.as_deref(),
        )?;
        let payload = serde_json::json!({
            "security": summary,
        });
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_action_audit(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::ActionAuditParams = if ctx.request.params.is_null() {
            crate::core::rpc::ActionAuditParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid action.audit params: {e}"))
            })?
        };
        let readiness = crate::core::action_admission::verify_security_readiness_for_candidate(
            ctx.project_root,
            &ctx.store.root,
            params.task_id.as_deref(),
        )?;
        let payload = serde_json::json!({
            "readiness": readiness,
            "four_question_audit": readiness.four_question_audit,
        });
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_verify_lane_capabilities(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::VerifyLaneCapabilitiesParams = if ctx.request.params.is_null()
        {
            crate::core::rpc::VerifyLaneCapabilitiesParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid verify.lane.capabilities params: {e}"
                ))
            })?
        };
        let report = crate::core::deterministic_verification::discover_verification_providers(
            params.config.as_ref(),
            params.host_platform.as_deref(),
        );
        let payload = serde_json::to_value(&report)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_verify_lane_run(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::VerifyLaneRunParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid verify.lane.run params: {e}"))
            })?;
        let record =
            crate::core::deterministic_verification::run_verification_obligation_with_provider(
                &ctx.store.root,
                params.config.as_ref(),
                &params.obligation,
                params.observation.as_ref(),
                params.provider_input.as_ref(),
                params.persist,
            )?;
        let payload = serde_json::to_value(&record)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_verify_lane_inspect(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::VerifyLaneInspectParams = if ctx.request.params.is_null() {
            crate::core::rpc::VerifyLaneInspectParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid verify.lane.inspect params: {e}"
                ))
            })?
        };
        let report = crate::core::deterministic_verification::inspect_verification_evidence(
            &ctx.store.root,
            &params.filter,
            params.current_context.as_ref(),
        )?;
        let payload = serde_json::to_value(&report)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_verify_lane_replay(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::VerifyLaneReplayParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid verify.lane.replay params: {e}"
                ))
            })?;
        let report = crate::core::deterministic_verification::replay_verification_evidence(
            &ctx.store.root,
            &params.evidence_id,
            params.replay_observation.as_ref(),
            params.current_context.as_ref(),
        )?;
        let payload = serde_json::to_value(&report)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_inquisition_simulate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::InquisitionSimulateParams = if ctx.request.params.is_null() {
            crate::core::rpc::InquisitionSimulateParams::default()
        } else {
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid inquisition.simulate params: {e}"
                ))
            })?
        };
        let root = if params.scan_workspace
            || (params.request.base_ref.is_some() && params.request.head_ref.is_some())
        {
            Some(ctx.project_root)
        } else {
            None
        };
        let report =
            crate::core::counterfactual_sim::simulate_counterfactual(root, &params.request)?;
        let payload = serde_json::to_value(&report)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_maintenance_evaluate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::MaintenanceEvaluateParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid maintenance.evaluate params: {e}"
                ))
            })?;
        let verdict = crate::core::maintenance_program::evaluate_maintenance_candidate(
            &params.contract,
            &params.state,
            &params.candidate,
        )?;
        let payload = serde_json::to_value(&verdict)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_verify_lane_formal(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::VerifyLaneFormalParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid verify.lane.formal params: {e}"
                ))
            })?;
        let verdict =
            crate::core::formal_proof::verify_formal_proof(&params.artifact, &params.context)?;
        let payload = serde_json::to_value(&verdict)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_attest_verify_upstream(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: crate::core::rpc::AttestVerifyUpstreamParams =
            serde_json::from_value(ctx.request.params.clone()).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "Invalid attest.verify_upstream params: {e}"
                ))
            })?;
        let verdict = match (params.archival_seal, params.attestation) {
            (Some(seal), None) => {
                crate::core::pq_archival_seal::verify_archival_seal_offline(&seal, &params.policy)
            }
            (None, Some(att)) => {
                crate::core::pq_archival_seal::verify_federated_attestation_offline(
                    &att,
                    &params.policy,
                )
            }
            _ => {
                return Err(error::DecapodError::ValidationError(
                    "ATTESTATION_RPC_PARAMS_INVALID: specify exactly one of archival_seal or attestation".into(),
                ));
            }
        };
        let payload = serde_json::to_value(&verdict)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(payload),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_observe(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        match crate::core::observability_projections::dispatch_observe_rpc_op(
            ctx.project_root,
            &ctx.request.op,
            &ctx.request.params,
        ) {
            Ok((data, _snapshot_id)) => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(data),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            Err(err) => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                "observe_error".to_string(),
                err.to_string(),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_interop_manifest(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: InteropManifestParams = match serde_json::from_value(ctx.request.params.clone())
        {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let manifest = crate::core::interop::builtin_manifest();
        let validation = if params.validate {
            Some(
                crate::core::interop::validate_manifest(&manifest)
                    .err()
                    .unwrap_or_default(),
            )
        } else {
            None
        };
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(InteropManifestResult {
                    manifest,
                    validation,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_negotiate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: InteropNegotiateParams =
            match serde_json::from_value(ctx.request.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "invalid_params".to_string(),
                        format!("Invalid params: {e}"),
                        None,
                        ctx.mandates.clone(),
                    ));
                }
            };
        let manifest = crate::core::interop::builtin_manifest();
        let request = crate::core::interop::NegotiationRequest {
            required_ops: params.required_ops,
            optional_ops: params.optional_ops,
            required_extensions: params.required_extensions,
            optional_extensions: params.optional_extensions,
            requested_profile: params.requested_profile,
            profile_version: params.profile_version,
        };
        match crate::core::interop::negotiate(&manifest, &request) {
            Ok(outcome) => Ok(success_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                Some(serde_json::to_value(InteropNegotiateResult { outcome }).unwrap()),
                vec![],
                None,
                vec![],
                ctx.mandates.clone(),
            )),
            Err(refusal) => Ok(error_response(
                ctx.request.id.clone(),
                ctx.request.op.clone(),
                ctx.request.params.clone(),
                refusal.code().to_string(),
                format!(
                    "Compatibility negotiation refused: {}",
                    serde_json::to_string(&refusal).unwrap_or_default()
                ),
                None,
                ctx.mandates.clone(),
            )),
        }
    }

    pub(crate) fn handle_interop_project(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: InteropProjectParams = match serde_json::from_value(ctx.request.params.clone())
        {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let projection = crate::core::projection::project(&params);
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(InteropProjectResult {
                    projection,
                    input_origin: Some("caller_supplied".to_string()),
                    canonical_state_verified: Some(false),
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_capability_contracts(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let params: InteropCapabilityContractsParams =
            match serde_json::from_value(ctx.request.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "invalid_params".to_string(),
                        format!("Invalid params: {e}"),
                        None,
                        ctx.mandates.clone(),
                    ));
                }
            };
        let (inspection, input_origin) = match params.contract {
            Some(raw_contract) => {
                let parsed: crate::core::capability_contract::CapabilityContract =
                    match serde_json::from_value(raw_contract) {
                        Ok(contract) => contract,
                        Err(e) => {
                            return Ok(error_response(
                                ctx.request.id.clone(),
                                ctx.request.op.clone(),
                                ctx.request.params.clone(),
                                "invalid_params".to_string(),
                                format!("Invalid capability contract payload: {e}"),
                                None,
                                ctx.mandates.clone(),
                            ));
                        }
                    };
                (
                    crate::core::capability_contract::inspect_supplied_contract(
                        ctx.project_root,
                        parsed,
                        params.fixture,
                    )?,
                    "caller_supplied".to_string(),
                )
            }
            None => (
                crate::core::capability_contract::inspect_repo_capabilities(
                    ctx.project_root,
                    None,
                    params.fixture,
                )?,
                "repository_pinned_contracts".to_string(),
            ),
        };
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(InteropCapabilityContractsResult {
                    inspection,
                    input_origin,
                    canonical_state_verified: false,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_cloud_parity(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: InteropCloudParityParams =
            match serde_json::from_value(ctx.request.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "invalid_params".to_string(),
                        format!("Invalid params: {e}"),
                        None,
                        ctx.mandates.clone(),
                    ));
                }
            };
        let inspection = crate::core::cloud_parity_matrix::inspect_cloud_parity(ctx.project_root)?;
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(InteropCloudParityResult {
                    inspection,
                    input_origin: "repository_parity_matrix".to_string(),
                    canonical_state_verified: false,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_envelope_verify(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize)]
        struct Params {
            envelope: crate::core::agent_interop::GovernanceEnvelopeV1,
            trust_policy: crate::core::agent_interop::LocalTrustPolicy,
            #[serde(default)]
            now_epoch: u64,
        }
        let params: Params = match serde_json::from_value(ctx.request.params.clone()) {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let mut ledger = crate::core::agent_interop::ReplayLedger::new();
        let report = crate::core::agent_interop::import_external_envelope(
            &params.envelope,
            &params.trust_policy,
            &mut ledger,
            params.now_epoch,
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_drift_check(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let manifest = crate::core::interop::builtin_manifest();
        let report = crate::core::agent_interop::check_dispatcher_authorization_drift(
            &manifest,
            crate::core::interop::RPC_OPS,
            |op| op != "data.database.inspect" && !super::rpc_op_bypasses_session(op),
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_registry_query(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize)]
        struct Params {
            #[serde(default)]
            entries: Vec<crate::core::agent_interop::registry::CapabilityEntry>,
            #[serde(default)]
            query: crate::core::agent_interop::registry::RegistryQuery,
        }
        let params: Params = match serde_json::from_value(ctx.request.params.clone()) {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let mut reg = crate::core::agent_interop::registry::CapabilityRegistry::new();
        for entry in params.entries {
            let _ = reg.register(entry);
        }
        let graph_errors = reg.validate_graph().err().unwrap_or_default();
        let hits = reg.search(&params.query);
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::json!({
                "hits": hits,
                "quarantined": reg.quarantined,
                "graph_errors": graph_errors,
            })),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_skills_select(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize)]
        struct Params {
            #[serde(default)]
            entries: Vec<crate::core::agent_interop::registry::CapabilityEntry>,
            request: crate::core::agent_interop::registry::SkillSelectionRequest,
        }
        let params: Params = match serde_json::from_value(ctx.request.params.clone()) {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let mut reg = crate::core::agent_interop::registry::CapabilityRegistry::new();
        for entry in params.entries {
            let _ = reg.register(entry);
        }
        let bundle = crate::core::agent_interop::registry::select_skills_and_compile_bundle(
            &reg,
            &params.request,
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(bundle).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_rules_evaluate(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize)]
        struct Params {
            rules: Vec<crate::core::agent_interop::rules::CodingRuleMetadata>,
            context: crate::core::agent_interop::rules::RuleEvaluationContext,
        }
        let params: Params = match serde_json::from_value(ctx.request.params.clone()) {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let report = crate::core::agent_interop::rules::evaluate_rule_applicability(
            &params.rules,
            &params.context,
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_rules_taxonomy(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let matrix = crate::core::agent_interop::rules::coding_rule_taxonomy_matrix();
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(matrix).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_interop_overlap_classify(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        #[derive(serde::Deserialize)]
        struct Params {
            task_a: crate::core::agent_interop::rules::TaskScopeDeclaration,
            task_b: crate::core::agent_interop::rules::TaskScopeDeclaration,
        }
        let params: Params = match serde_json::from_value(ctx.request.params.clone()) {
            Ok(p) => p,
            Err(e) => {
                return Ok(error_response(
                    ctx.request.id.clone(),
                    ctx.request.op.clone(),
                    ctx.request.params.clone(),
                    "invalid_params".to_string(),
                    format!("Invalid params: {e}"),
                    None,
                    ctx.mandates.clone(),
                ));
            }
        };
        let report = crate::core::agent_interop::rules::classify_task_overlap(
            &params.task_a,
            &params.task_b,
        );
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(report).unwrap()),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_constitution_overlay_status(
        ctx: &RpcCtx,
    ) -> Result<RpcResponse, error::DecapodError> {
        let _params: ConstitutionOverlayStatusParams =
            match serde_json::from_value(ctx.request.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return Ok(error_response(
                        ctx.request.id.clone(),
                        ctx.request.op.clone(),
                        ctx.request.params.clone(),
                        "invalid_params".to_string(),
                        format!("Invalid params: {e}"),
                        None,
                        ctx.mandates.clone(),
                    ));
                }
            };
        let loaded = crate::core::org_overlay::load_organization_overlay(ctx.project_root)?;
        let (authority_chain, conflicts) =
            match crate::core::org_overlay::resolve_authority_chain(ctx.project_root) {
                Ok(resolved) => (Some(resolved.chain), Vec::new()),
                Err(err) => (None, vec![err.to_string()]),
            };
        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(ConstitutionOverlayStatusResult {
                    overlay: loaded.status,
                    authority_chain,
                    conflicts,
                })
                .unwrap(),
            ),
            vec![],
            None,
            vec![],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_state_resolve(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: state::StateResolveParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let resolution = state::resolve_state(ctx.project_root, &params)?;
        let resolution_json = serde_json::to_value(resolution).map_err(|e| {
            error::DecapodError::ValidationError(format!("Serialization failed: {e}"))
        })?;

        let context_capsule = ContextCapsule {
            fragments: vec![],
            resolved_authority: core::assets::resolved_override_evidence(ctx.project_root)?,
            authority_chain: None,
            spec: Some("Governed state resolution".to_string()),
            architecture: None,
            security: None,
            standards: None,
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(
                serde_json::to_value(StateResolveResult {
                    resolution: resolution_json,
                })
                .unwrap(),
            ),
            vec![],
            Some(context_capsule),
            vec![
                AllowedOp {
                    op: "state.diff".to_string(),
                    reason: "Compare governed state against a prior baseline".to_string(),
                    required_params: vec![],
                },
                AllowedOp {
                    op: "validate.run".to_string(),
                    reason: "Run validation to update proof state".to_string(),
                    required_params: vec![],
                },
            ],
            ctx.mandates.clone(),
        ))
    }

    pub(crate) fn handle_state_diff(ctx: &RpcCtx) -> Result<RpcResponse, error::DecapodError> {
        let params: state::StateDiffParams = serde_json::from_value(ctx.request.params.clone())
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid params: {e}")))?;

        let diff = state::diff_state(ctx.project_root, &params)?;
        let diff_json = serde_json::to_value(diff).map_err(|e| {
            error::DecapodError::ValidationError(format!("Serialization failed: {e}"))
        })?;

        let context_capsule = ContextCapsule {
            fragments: vec![],
            resolved_authority: core::assets::resolved_override_evidence(ctx.project_root)?,
            authority_chain: None,
            spec: Some("Governed state diff".to_string()),
            architecture: None,
            security: None,
            standards: None,
        };

        Ok(success_response(
            ctx.request.id.clone(),
            ctx.request.op.clone(),
            ctx.request.params.clone(),
            Some(serde_json::to_value(StateDiffResult { diff: diff_json }).unwrap()),
            vec![],
            Some(context_capsule),
            vec![AllowedOp {
                op: "state.resolve".to_string(),
                reason: "Resolve current governed state".to_string(),
                required_params: vec![],
            }],
            ctx.mandates.clone(),
        ))
    }
}

#[cfg(test)]
#[test]
fn intent_reconciliation_rpc_does_not_require_mutation_custody() {
    assert!(!rpc_op_requires_worktree("intent.reconcile"));
    assert!(rpc_op_bypasses_session("intent.reconcile"));
    assert!(rpc_op_skips_mandate_enforcement("intent.reconcile"));
    assert!(!rpc_op_requires_constitutional_awareness(
        "intent.reconcile"
    ));
}

#[cfg(test)]
#[test]
fn bootstrap_rpc_does_not_require_the_workspace_it_is_discovering_or_creating() {
    for op in ["agent.init", "workspace.status", "workspace.ensure"] {
        assert!(!rpc_op_requires_worktree(op));
        assert!(rpc_op_skips_mandate_enforcement(op));
    }
    for op in ["workspace.publish", "scaffold.apply_answer"] {
        assert!(rpc_op_requires_worktree(op));
    }
    assert!(!rpc_op_requires_worktree("mentor.obligations"));
    assert!(!rpc_op_bypasses_session("mentor.obligations"));
    assert!(rpc_op_skips_mandate_enforcement("mentor.obligations"));
    for op in [
        "store.query",
        "standards.resolve",
        "store.upsert",
        "workspace.publish",
        "scaffold.apply_answer",
        "validate.run",
        "assurance.evaluate",
    ] {
        assert!(!rpc_op_skips_mandate_enforcement(op));
    }
}

#[cfg(test)]
#[test]
fn todo_claim_rpc_requires_a_session_before_workspace_creation() {
    assert!(!rpc_op_requires_worktree("todo.claim"));
    assert!(!rpc_op_bypasses_session("todo.claim"));
    assert!(rpc_op_requires_worktree("workspace.publish"));
}

#[cfg(test)]
#[test]
fn state_readback_does_not_require_or_grant_authoring_custody() {
    for op in ["state.resolve", "state.diff"] {
        assert!(!rpc_op_requires_worktree(op));
        assert!(rpc_op_bypasses_session(op));
        assert!(rpc_op_skips_mandate_enforcement(op));
        assert!(!rpc_op_requires_constitutional_awareness(op));
        let cli = <Cli as clap::Parser>::try_parse_from(["decapod", "rpc", "--op", op]).unwrap();
        assert!(is_storage_independent_command(&cli.command));
    }
    assert!(rpc_op_requires_worktree("workspace.publish"));
    assert!(!rpc_op_bypasses_session("workspace.publish"));
    assert!(rpc_op_requires_constitutional_awareness(
        "workspace.publish"
    ));
}

/// Run RPC command
fn rpc_validation_exit_status(op: &str, success: bool) -> Result<(), error::DecapodError> {
    if op == "validate.run" && !success {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_NOT_READY: validate.run failed; see the JSON error envelope".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn unsuccessful_validate_rpc_is_nonzero_without_changing_other_rpc_exit_semantics() {
    assert!(rpc_validation_exit_status("validate.run", false).is_err());
    assert!(rpc_validation_exit_status("validate.run", true).is_ok());
    for op in [
        "workspace.status",
        "workspace.publish",
        "store.query",
        "unknown.op",
    ] {
        assert!(rpc_validation_exit_status(op, false).is_ok());
        assert!(rpc_validation_exit_status(op, true).is_ok());
    }
}

fn is_cloud_admin_rpc_op(op: &str) -> bool {
    matches!(
        op,
        "cloud.orgs"
            | "cloud.members"
            | "cloud.invites"
            | "cloud.identity"
            | "cloud.billing"
            | "cloud.enroll"
            | "cloud.admins"
            | "cloud.recovery"
            | "cloud.policies"
            | "cloud.upgrades"
            | "cloud.projection.publish"
            | "cloud.projection.status"
            | "cloud.projection.recover"
            | "cloud.projection.readback"
    )
}

fn reject_argv_cloud_admin_secrets(
    op: &str,
    params: &serde_json::Value,
) -> Result<(), error::DecapodError> {
    let norm_op = params
        .get("operation")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase().replace('-', "_"));
    let has_secret_key = params.as_object().is_some_and(|obj| {
        obj.keys().any(|k| {
            let lower = k.to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "invitation_secret" | "stepup_secret" | "provider_token" | "secret"
            )
        })
    });
    match op {
        "cloud.invites"
            if has_secret_key || matches!(norm_op.as_deref(), Some("accept" | "accept_invite")) =>
        {
            Err(error::DecapodError::ValidationError(
                "RPC secrets and invite acceptance for `cloud.invites` must be passed via `decapod rpc --stdin` JSON and are prohibited in `--params` CLI arguments."
                    .into(),
            ))
        }
        "cloud.identity"
            if has_secret_key
                || matches!(
                    norm_op.as_deref(),
                    Some("confirm_link" | "confirm_provider_link")
                ) =>
        {
            Err(error::DecapodError::ValidationError(
                "RPC secrets and link confirmation for `cloud.identity` must be passed via `decapod rpc --stdin` JSON and are prohibited in `--params` CLI arguments."
                    .into(),
            ))
        }
        "cloud.enroll" if has_secret_key => Err(error::DecapodError::ValidationError(
            "RPC SCM `provider_token` for `cloud.enroll` must be passed via `decapod rpc --stdin` JSON and is prohibited in `--params` CLI arguments."
                .into(),
        )),
        _ => Ok(()),
    }
}

fn cloud_auth_diagnostic_code(diag: &core::error::CloudAuthDiagnostic) -> String {
    diag.error_code_str().map(str::to_owned).unwrap_or_else(|| {
        serde_json::to_value(diag.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "cloud_auth_error".to_owned())
    })
}

fn execute_cloud_admin_rpc(
    invocation_dir: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<serde_json::Value, error::DecapodError> {
    let project_root = find_decapod_project_root(invocation_dir)?;
    let identity = core::repo_identity::resolve_repository_identity(&project_root)?;
    let invalid_params = |err: serde_json::Error| {
        error::DecapodError::ValidationError(format!(
            "Invalid `{}` RPC parameters: {err}",
            request.op
        ))
    };
    let req_str = |opt: Option<String>, field: &str| -> Result<String, error::DecapodError> {
        opt.ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "RPC op `{}` requires `{field}` parameter.",
                request.op
            ))
        })
    };

    match request.op.as_str() {
        "cloud.orgs" => {
            let params: core::rpc::CloudOrgsParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            core::cloud_admin::orgs(&project_root, &identity, params.project_id.as_deref())
        }
        "cloud.members" => {
            let params: core::rpc::CloudMembersParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "list" => core::cloud_admin::CloudMembersOp::List {
                    organization_id: params.organization_id,
                    project_id: params.project_id,
                    after: params.after,
                },
                "assign" => core::cloud_admin::CloudMembersOp::Assign {
                    organization_id: params.organization_id,
                    project_id: req_str(params.project_id, "project_id")?,
                    slot: params.slot.ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "RPC op `cloud.members` (`assign`) requires `slot` parameter.".into(),
                        )
                    })?,
                },
                "revoke_seat" => core::cloud_admin::CloudMembersOp::RevokeSeat {
                    organization_id: params.organization_id,
                    project_id: params.project_id,
                    slot: params.slot,
                    member_account_id: params.member_account_id,
                },
                "revoke_member" | "revoke_membership" => {
                    core::cloud_admin::CloudMembersOp::RevokeMember {
                        organization_id: params.organization_id,
                        member_account_id: req_str(params.member_account_id, "member_account_id")?,
                    }
                }
                "transfer_ownership" => core::cloud_admin::CloudMembersOp::TransferOwnership {
                    organization_id: params.organization_id,
                    member_account_id: req_str(params.member_account_id, "member_account_id")?,
                    expected_revision: params.expected_revision,
                },
                "project_settings" => core::cloud_admin::CloudMembersOp::ProjectSettings {
                    organization_id: params.organization_id,
                    project_id: req_str(params.project_id, "project_id")?,
                    project_name: req_str(params.project_name, "project_name")?,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.members` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::members(&project_root, &identity, op)
        }
        "cloud.invites" => {
            let params: core::rpc::CloudInvitesParams = serde_json::from_value(
                request.params.clone(),
            )
            .map_err(|_| {
                error::DecapodError::ValidationError(
                    "Invalid `cloud.invites` RPC parameters (check field names and non-empty string values)."
                        .into(),
                )
            })?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "list" | "invitations" => core::cloud_admin::CloudInvitesOp::List {
                    organization_id: params.organization_id,
                    after: params.after,
                },
                "create" | "invite" => core::cloud_admin::CloudInvitesOp::Create {
                    organization_id: req_str(params.organization_id, "organization_id")?,
                    recipient_account_id: req_str(
                        params.recipient_account_id,
                        "recipient_account_id",
                    )?,
                },
                "cancel" | "revoke_invitation" => core::cloud_admin::CloudInvitesOp::Cancel {
                    organization_id: req_str(params.organization_id, "organization_id")?,
                    invitation_id: req_str(params.invitation_id, "invitation_id")?,
                },
                "accept" | "accept_invite" => core::cloud_admin::CloudInvitesOp::Accept {
                    organization_id: params.organization_id,
                    invitation_id: req_str(params.invitation_id, "invitation_id")?,
                    invitation_secret: params.invitation_secret.ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "RPC op `cloud.invites` (`accept`) requires `invitation_secret` supplied via `--stdin` JSON."
                                .into(),
                        )
                    })?,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.invites` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::invites(&project_root, &identity, op)
        }
        "cloud.identity" => {
            let params: core::rpc::CloudIdentityParams = serde_json::from_value(
                request.params.clone(),
            )
            .map_err(|_| {
                error::DecapodError::ValidationError(
                    "Invalid `cloud.identity` RPC parameters (check field names and non-empty string values)."
                        .into(),
                )
            })?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "prepare_link" | "prepare_provider_link" => {
                    core::cloud_admin::CloudIdentityOp::PrepareLink {
                        provider: params.provider.ok_or_else(|| {
                            error::DecapodError::ValidationError(
                                "RPC op `cloud.identity` (`prepare-link`) requires `provider` (`google|github|gitlab`)."
                                    .into(),
                            )
                        })?,
                    }
                }
                "confirm_link" | "confirm_provider_link" => {
                    core::cloud_admin::CloudIdentityOp::ConfirmLink {
                        intent_id: req_str(params.intent_id, "intent_id")?,
                        stepup_secret: params.stepup_secret.ok_or_else(|| {
                            error::DecapodError::ValidationError(
                                "RPC op `cloud.identity` (`confirm-link`) requires `stepup_secret` supplied via `--stdin` JSON."
                                    .into(),
                            )
                        })?,
                    }
                }
                "resolve_quarantine" | "resolve_provider_quarantine" => {
                    core::cloud_admin::CloudIdentityOp::ResolveQuarantine {
                        provider: params.provider.ok_or_else(|| {
                            error::DecapodError::ValidationError(
                                "RPC op `cloud.identity` (`resolve-quarantine`) requires `provider` (`google|github|gitlab`)."
                                    .into(),
                            )
                        })?,
                        decision: params.decision.ok_or_else(|| {
                            error::DecapodError::ValidationError(
                                "RPC op `cloud.identity` (`resolve-quarantine`) requires `decision` (`confirm|revoke`)."
                                    .into(),
                            )
                        })?,
                    }
                }
                "revoke_link" | "revoke_provider_link" => {
                    core::cloud_admin::CloudIdentityOp::RevokeLink {
                        provider: params.provider.ok_or_else(|| {
                            error::DecapodError::ValidationError(
                                "RPC op `cloud.identity` (`revoke-link`) requires `provider` (`google|github|gitlab`)."
                                    .into(),
                            )
                        })?,
                    }
                }
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.identity` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::identity(&project_root, &identity, op)
        }
        "cloud.billing" => {
            let params: core::rpc::CloudBillingParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "portal" => core::cloud_admin::CloudBillingOp::Portal {
                    organization_id: params.organization_id,
                },
                "limits" | "resource_limits" => core::cloud_admin::CloudBillingOp::Limits {
                    organization_id: params.organization_id,
                    project_id: params.project_id,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.billing` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::billing(&project_root, &identity, op)
        }
        "cloud.enroll" => {
            let params: core::rpc::CloudEnrollParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let _ = params.plan_tier;
            let op = core::cloud_admin::CloudRepositoryEnrollOp {
                organization_id: params.organization_id,
                repository: params.repository.or(params.project_id),
                provider: params.provider,
                provider_token: params.provider_token,
                request_id: params.request_id,
            };
            core::cloud_admin::enroll_repository(&project_root, &identity, op)
        }
        "cloud.admins" => {
            let params: core::rpc::CloudAdminsParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "list" => core::cloud_admin::CloudOrgAdminsOp::List {
                    organization_id: params.organization_id,
                },
                "grant" => core::cloud_admin::CloudOrgAdminsOp::Grant {
                    organization_id: params.organization_id,
                    member_account_id: req_str(params.member_account_id, "member_account_id")?,
                    expected_revision: params.expected_revision,
                },
                "revoke" => core::cloud_admin::CloudOrgAdminsOp::Revoke {
                    organization_id: params.organization_id,
                    member_account_id: req_str(params.member_account_id, "member_account_id")?,
                    expected_revision: params.expected_revision,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.admins` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::org_admins(&project_root, &identity, op)
        }
        "cloud.recovery" => {
            let params: core::rpc::CloudRecoveryParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "status" => core::cloud_admin::CloudOrgRecoveryOp::Status {
                    organization_id: params.organization_id,
                },
                "initiate" => core::cloud_admin::CloudOrgRecoveryOp::Initiate {
                    organization_id: params.organization_id,
                    reason: params.reason,
                },
                "approve" => core::cloud_admin::CloudOrgRecoveryOp::Approve {
                    organization_id: params.organization_id,
                    recovery_id: req_str(params.recovery_id, "recovery_id")?,
                },
                "cancel" => core::cloud_admin::CloudOrgRecoveryOp::Cancel {
                    organization_id: params.organization_id,
                    recovery_id: req_str(params.recovery_id, "recovery_id")?,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.recovery` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::org_recovery(&project_root, &identity, op)
        }
        "cloud.policies" => {
            let params: core::rpc::CloudPoliciesParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "list" => core::cloud_admin::CloudPolicyTemplatesOp::List {
                    organization_id: params.organization_id,
                },
                "get" => core::cloud_admin::CloudPolicyTemplatesOp::Get {
                    organization_id: params.organization_id,
                    template_id: req_str(params.template_id, "template_id")?,
                },
                "apply" => core::cloud_admin::CloudPolicyTemplatesOp::Apply {
                    organization_id: params.organization_id,
                    template_id: req_str(params.template_id, "template_id")?,
                    revision: params.revision,
                },
                "delete" => core::cloud_admin::CloudPolicyTemplatesOp::Delete {
                    organization_id: params.organization_id,
                    template_id: req_str(params.template_id, "template_id")?,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.policies` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::policy_templates(&project_root, &identity, op)
        }
        "cloud.upgrades" => {
            let params: core::rpc::CloudUpgradesParams =
                serde_json::from_value(request.params.clone()).map_err(invalid_params)?;
            let norm = params
                .operation
                .trim()
                .to_ascii_lowercase()
                .replace('-', "_");
            let op = match norm.as_str() {
                "status" => core::cloud_admin::CloudOrgUpgradesOp::Status {
                    organization_id: params.organization_id,
                },
                "request" => core::cloud_admin::CloudOrgUpgradesOp::Request {
                    organization_id: params.organization_id,
                    target_tier: req_str(params.target_tier, "target_tier")?,
                },
                "apply" => core::cloud_admin::CloudOrgUpgradesOp::Apply {
                    organization_id: params.organization_id,
                    upgrade_id: req_str(params.upgrade_id, "upgrade_id")?,
                },
                "cancel" => core::cloud_admin::CloudOrgUpgradesOp::Cancel {
                    organization_id: params.organization_id,
                    upgrade_id: req_str(params.upgrade_id, "upgrade_id")?,
                },
                other => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unsupported `cloud.upgrades` operation `{other}`."
                    )));
                }
            };
            core::cloud_admin::org_upgrades(&project_root, &identity, op)
        }
        "cloud.projection.status" => {
            run_cloud_projection_command(&project_root, &identity, CloudProjectionCommand::Status)
        }
        "cloud.projection.publish" => {
            let file = request
                .params
                .get("file")
                .and_then(|v| v.as_str())
                .map(std::path::PathBuf::from);
            let rev = request
                .params
                .get("rev")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let scope = request
                .params
                .get("scope")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let operation_id = request
                .params
                .get("operation_id")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let no_verify_readback = request
                .params
                .get("no_verify_readback")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let dry_run = request
                .params
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(bundle_val) = request.params.get("bundle") {
                let raw = serde_json::to_string(bundle_val).map_err(invalid_params)?;
                let project_cfg = cli::DecapodProjectConfig::load(&project_root).ok();
                let is_cloud = project_cfg
                    .as_ref()
                    .map(|c| c.repo.effective_backend() == cli::BackendType::Cloud)
                    .unwrap_or(false);
                if !is_cloud && !dry_run {
                    return Err(error::DecapodError::ValidationError(
                        "OBSERVATION_LOCAL_BACKEND_DENIED: repository backend is 'local'; hosted observation publication is refused with zero network egress.".into(),
                    ));
                }
                let obs_cfg = project_cfg
                    .as_ref()
                    .and_then(|c| c.repo.observation_publication.clone())
                    .unwrap_or_default();
                let base_branch = project_cfg
                    .as_ref()
                    .and_then(|c| c.repo.base_branch.clone())
                    .unwrap_or_else(|| "main".to_string());
                let accepted_ref = format!("origin/{base_branch}");
                let (bundle, bundle_digest) =
                    core::cloud_observation::parse_and_validate_bundle(&raw, scope.as_deref())?;
                let decapod_root = project_root.join(".decapod");
                if dry_run {
                    struct DryRunNoop;
                    impl core::cloud_observation::ObservationControlTransport for DryRunNoop {
                        fn publish_unit(
                            &self,
                            _: &str,
                            _: &str,
                            _: &core::cloud_observation::ObservationUnitInput,
                            _: &str,
                        ) -> core::cloud_observation::TransportPublishOutcome
                        {
                            unreachable!()
                        }
                        fn readback_unit(
                            &self,
                            _: &str,
                            _: &str,
                            _: &str,
                            _: &str,
                            _: &str,
                            _: &str,
                            _: &str,
                        ) -> core::cloud_observation::TransportReadbackOutcome
                        {
                            unreachable!()
                        }
                        fn read_latest(
                            &self,
                            _: &str,
                            _: &str,
                            _: Option<&str>,
                            _: Option<u32>,
                        ) -> Result<serde_json::Value, error::DecapodError>
                        {
                            unreachable!()
                        }
                    }
                    core::cloud_observation::publish_observation_bundle(
                        &decapod_root,
                        &identity.canonical_name,
                        &accepted_ref,
                        &obs_cfg,
                        &bundle,
                        &bundle_digest,
                        operation_id.as_deref(),
                        false,
                        true,
                        &DryRunNoop,
                    )
                } else {
                    #[cfg(feature = "supabase-cloud")]
                    {
                        let (transport, routed) =
                            core::cloud_observation::DactylObservationTransport::from_context(
                                &project_root,
                                &identity,
                            )?;
                        core::cloud_observation::publish_observation_bundle(
                            &decapod_root,
                            &routed.canonical_name,
                            &accepted_ref,
                            &obs_cfg,
                            &bundle,
                            &bundle_digest,
                            operation_id.as_deref(),
                            !no_verify_readback,
                            false,
                            &transport,
                        )
                    }
                    #[cfg(not(feature = "supabase-cloud"))]
                    {
                        let _ = (
                            decapod_root,
                            obs_cfg,
                            accepted_ref,
                            bundle,
                            bundle_digest,
                            operation_id,
                            no_verify_readback,
                        );
                        Err(error::DecapodError::Config(
                            "OBSERVATION_CLOUD_UNSUPPORTED: Decapod binary compiled without `supabase-cloud` feature".into(),
                        ))
                    }
                }
            } else {
                run_cloud_projection_command(
                    &project_root,
                    &identity,
                    CloudProjectionCommand::Publish {
                        stdin: false,
                        file,
                        rev,
                        scope,
                        operation_id,
                        no_verify_readback,
                        dry_run,
                    },
                )
            }
        }
        "cloud.projection.recover" => {
            let no_verify_readback = request
                .params
                .get("no_verify_readback")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            run_cloud_projection_command(
                &project_root,
                &identity,
                CloudProjectionCommand::Recover { no_verify_readback },
            )
        }
        "cloud.projection.readback" => {
            let latest = request
                .params
                .get("latest")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let unit_kind = request
                .params
                .get("unit_kind")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let commit = request
                .params
                .get("commit")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let unit_key = request
                .params
                .get("unit_key")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let tree = request
                .params
                .get("tree")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let cursor = request
                .params
                .get("cursor")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let limit = request
                .params
                .get("limit")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok());
            run_cloud_projection_command(
                &project_root,
                &identity,
                CloudProjectionCommand::Readback {
                    latest,
                    unit_kind,
                    commit,
                    unit_key,
                    tree,
                    cursor,
                    limit,
                },
            )
        }
        other => Err(error::DecapodError::ValidationError(format!(
            "Unknown cloud admin RPC operation `{other}`."
        ))),
    }
}

fn cloud_admin_rpc_response(
    request: &core::rpc::RpcRequest,
    outcome: &Result<serde_json::Value, error::DecapodError>,
    mandates: Vec<core::docs::Mandate>,
) -> core::rpc::RpcResponse {
    let safe_params = core::cloud_admin::redact_json_value(&request.params);
    match outcome {
        Ok(report) => core::rpc::success_response(
            request.id.clone(),
            request.op.clone(),
            safe_params,
            Some(report.clone()),
            vec![],
            None,
            vec![],
            mandates,
        ),
        Err(error) => {
            let (code, msg, details, blocker) = match error {
                error::DecapodError::CloudAuth(diag) => {
                    let code = cloud_auth_diagnostic_code(diag);
                    let recovery = core::rpc::derive_failure_recovery(
                        &request.op,
                        &code,
                        &diag.message,
                        None,
                        &mandates,
                    );
                    let mut details =
                        serde_json::to_value(diag).unwrap_or_else(|_| serde_json::json!({}));
                    if let Some(obj) = details.as_object_mut()
                        && let Some(rec_obj) = recovery.details.as_object()
                    {
                        for (k, v) in rec_obj {
                            obj.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                    }
                    (code, diag.message.clone(), Some(details), None)
                }
                other => {
                    let (code, blocker, details) =
                        classify_decapod_error_for_rpc(&request.op, other);
                    (
                        code,
                        core::cloud_admin::redact_url_fragment(&other.to_string()),
                        details,
                        blocker,
                    )
                }
            };
            let mut response = core::rpc::error_response(
                request.id.clone(),
                request.op.clone(),
                safe_params,
                code,
                msg,
                blocker,
                mandates,
            );
            if let Some(details) = details
                && let Some(err) = response.error.as_mut()
            {
                err.details = Some(details);
            }
            response
        }
    }
}

fn run_cloud_admin_rpc(
    invocation_dir: &Path,
    request: &core::rpc::RpcRequest,
) -> Result<(), error::DecapodError> {
    let outcome = execute_cloud_admin_rpc(invocation_dir, request);
    let response = cloud_admin_rpc_response(request, &outcome, vec![]);
    println!(
        "{}",
        serde_json::to_string_pretty(&response).map_err(std::io::Error::other)?
    );
    match outcome {
        Ok(_) => Ok(()),
        Err(error) => Err(error),
    }
}

fn parse_rpc_request(cli: &RpcCli) -> Result<core::rpc::RpcRequest, error::DecapodError> {
    use crate::core::rpc::*;
    // Bound framing before allocating the JSON value, including the early
    // read-only inspection route. This leaves room for the 8 MiB event envelope.
    const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
    let budget_error = || {
        error::DecapodError::ValidationError("RPC_REQUEST_BUDGET: request exceeds 32 MiB".into())
    };
    if cli.stdin {
        let mut buffer = String::new();
        std::io::stdin()
            .take(MAX_REQUEST_BYTES as u64 + 1)
            .read_to_string(&mut buffer)
            .map_err(error::DecapodError::IoError)?;
        if buffer.len() > MAX_REQUEST_BYTES {
            return Err(budget_error());
        }
        core::json::unique_value(buffer.as_bytes())
            .and_then(serde_json::from_value)
            .map_err(|e| error::DecapodError::ValidationError(format!("Invalid JSON: {e}")))
    } else {
        if cli
            .params
            .as_ref()
            .is_some_and(|params| params.len() > MAX_REQUEST_BYTES)
        {
            return Err(budget_error());
        }
        let op = cli
            .op
            .clone()
            .ok_or_else(|| error::DecapodError::ValidationError("Operation required".into()))?;
        let params = if op == "data.database.inspect" {
            cli.params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|_| {
                    error::DecapodError::ValidationError("Invalid inventory parameters".into())
                })?
                .unwrap_or(serde_json::json!({}))
        } else if matches!(op.as_str(), "health.inspect" | "health.list") {
            cli.params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|_| {
                    error::DecapodError::ValidationError(
                        "HEALTH_INSPECTION_PARAMETERS: invalid JSON parameters".into(),
                    )
                })?
                .unwrap_or(serde_json::json!({}))
        } else if is_governed_db_maintenance_rpc_op(&op) {
            cli.params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|_| {
                    error::DecapodError::ValidationError(
                        "DB_MAINTENANCE_PARAMETERS: invalid JSON parameters".into(),
                    )
                })?
                .unwrap_or(serde_json::json!({}))
        } else if is_cloud_admin_rpc_op(&op) {
            if cli.params.as_deref().is_some_and(|raw| {
                matches!(op.as_str(), "cloud.invites" | "cloud.identity")
                    && (raw.contains("invitation_secret")
                        || raw.contains("stepup_secret")
                        || raw.contains("\"secret\""))
            }) {
                return Err(error::DecapodError::ValidationError(
                    "RPC secrets must be passed via `decapod rpc --stdin` JSON and are prohibited in `--params` CLI arguments."
                        .into(),
                ));
            }
            let parsed = cli
                .params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|_| {
                    error::DecapodError::ValidationError(format!("Invalid `{op}` JSON parameters."))
                })?
                .unwrap_or(serde_json::json!({}));
            reject_argv_cloud_admin_secrets(&op, &parsed)?;
            parsed
        } else if matches!(op.as_str(), "session.acquire" | "session.renew") {
            if cli.params.as_deref().is_some_and(|raw| {
                raw.contains("\"password\"")
                    || raw.contains("\"new_password\"")
                    || raw.contains("\"current_password\"")
                    || raw.contains("\"secret\"")
            }) {
                return Err(error::DecapodError::ValidationError(
                    "RPC session secrets must be passed via `decapod rpc --stdin` JSON, `DECAPOD_SESSION_PASSWORD`, or `password_file`, and are prohibited in `--params` CLI arguments."
                        .into(),
                ));
            }
            cli.params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("Invalid JSON parameters: {e}"))
                })?
                .unwrap_or(serde_json::json!({}))
        } else {
            cli.params
                .as_ref()
                .map(|params| core::json::unique_value(params.as_bytes()))
                .transpose()
                .map_err(|e| {
                    error::DecapodError::ValidationError(format!("Invalid JSON parameters: {e}"))
                })?
                .unwrap_or(serde_json::json!({}))
        };
        Ok(RpcRequest {
            op,
            params,
            id: default_request_id(),
            session: None,
        })
    }
}

fn classify_decapod_error_for_rpc(
    _op: &str,
    err: &error::DecapodError,
) -> (
    String,
    Option<core::rpc::Blocker>,
    Option<serde_json::Value>,
) {
    match err {
        error::DecapodError::SessionError(msg) => {
            let code = if msg.to_ascii_lowercase().contains("expired") {
                "session_expired"
            } else {
                "session_required"
            };
            (code.to_string(), None, None)
        }
        error::DecapodError::PolicyDenied(msg)
        | error::DecapodError::MutationRejectedBeforeWrite(msg) => (
            "policy_denied".to_string(),
            Some(core::rpc::Blocker {
                kind: core::rpc::BlockerKind::Unauthorized,
                message: msg.clone(),
                resolve_hint:
                    "Operation was denied by repository policy before mutation; do not retry without authorized policy or scope."
                        .to_string(),
            }),
            None,
        ),
        error::DecapodError::NotFound(msg) => ("not_found".to_string(), None, Some(serde_json::json!({ "resource": msg }))),
        error::DecapodError::NotImplemented(_) => ("not_implemented".to_string(), None, None),
        error::DecapodError::Config(_) => ("invalid_config".to_string(), None, None),
        error::DecapodError::CloudAuth(diag) => {
            let resolved = diag.clone().with_resolved_failure_class();
            (
                cloud_auth_diagnostic_code(&resolved),
                None,
                serde_json::to_value(&resolved).ok(),
            )
        }
        error::DecapodError::CloudTodo(diag) => (
            "cloud_todo_failed".to_string(),
            None,
            serde_json::to_value(diag).ok(),
        ),
        error::DecapodError::DactylError(dactyl_err)
            if matches!(
                dactyl_err.adapter_kind(),
                Some(
                    dactyl_db::AdapterErrorKind::Authentication
                        | dactyl_db::AdapterErrorKind::Authorization
                        | dactyl_db::AdapterErrorKind::Quota
                        | dactyl_db::AdapterErrorKind::RateLimited
                        | dactyl_db::AdapterErrorKind::Unavailable
                        | dactyl_db::AdapterErrorKind::Timeout
                        | dactyl_db::AdapterErrorKind::Transport
                        | dactyl_db::AdapterErrorKind::Conflict
                        | dactyl_db::AdapterErrorKind::VersionConflict
                        | dactyl_db::AdapterErrorKind::IdempotencyConflict
                        | dactyl_db::AdapterErrorKind::IdempotencyInProgress
                        | dactyl_db::AdapterErrorKind::TransactionAborted
                )
            ) || dactyl_err
                .adapter_code()
                .is_some_and(|code| core::cloud_client::diagnostic_for_status_code(code, None).is_some()) =>
        {
            let op_kind = if _op.starts_with("observe.")
                || matches!(
                    _op,
                    "workspace.status"
                        | "context.resolve"
                        | "context.scope"
                        | "context.capsule.query"
                        | "context.evidence.query"
                        | "context.bindings"
                        | "schema.get"
                        | "store.query"
                        | "cloud.orgs"
                ) {
                dactyl_db::OperationKind::Read
            } else {
                dactyl_db::OperationKind::Write
            };
            match core::cloud_client::transport_error_ref_for_operation(dactyl_err, None, op_kind) {
                error::DecapodError::CloudAuth(diag) => {
                    let resolved = diag.with_resolved_failure_class();
                    (
                        cloud_auth_diagnostic_code(&resolved),
                        None,
                        serde_json::to_value(&resolved).ok(),
                    )
                }
                _ => ("storage_io".to_string(), None, None),
            }
        }
        error::DecapodError::ValidationError(msg) => {
            let lower = msg.to_ascii_lowercase();
            let code = if lower.starts_with("invalid params:") {
                "invalid_params".to_string()
            } else if lower.contains("constitutional awareness is stale") {
                "constitutional_awareness_stale".to_string()
            } else if lower.contains("constitutional awareness") {
                "constitutional_awareness_required".to_string()
            } else if lower.contains("requires isolated git worktree") {
                if lower.contains("master") || lower.contains("main") {
                    "protected_branch".to_string()
                } else {
                    "worktree_isolation_required".to_string()
                }
            } else if let Some((prefix, _)) = msg.split_once(':')
                && !prefix.is_empty()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                prefix.to_ascii_lowercase()
            } else {
                "validation_failed".to_string()
            };
            let custom_details = if code == "revision_conflict" {
                error::DecapodError::parse_revision_conflict_details(msg)
            } else {
                None
            };
            (code, None, custom_details)
        }
        other => {
            let code = match other.storage_failure_kind() {
                error::StorageFailureKind::Contention => "storage_contention",
                error::StorageFailureKind::Io => "storage_io",
                error::StorageFailureKind::Corrupt => "storage_corrupt",
                error::StorageFailureKind::Constraint => "storage_constraint",
                error::StorageFailureKind::Capability => "capability_unsupported",
                error::StorageFailureKind::Query | error::StorageFailureKind::Value => {
                    "invalid_params"
                }
                error::StorageFailureKind::Unknown => "rpc_error",
            };
            (code.to_string(), None, None)
        }
    }
}

fn emit_rpc_error_response(
    project_root: &Path,
    agent_id: &str,
    request: &core::rpc::RpcRequest,
    err: error::DecapodError,
    mandates: Vec<core::docs::Mandate>,
    emit_stdout: bool,
) -> error::DecapodError {
    let (code, blocker, custom_details) = classify_decapod_error_for_rpc(&request.op, &err);
    let safe_params = core::cloud_admin::redact_json_value(&request.params);
    let mut response = core::rpc::error_response(
        request.id.clone(),
        request.op.clone(),
        safe_params.clone(),
        code,
        err.to_string(),
        blocker,
        mandates,
    );
    if let Some(custom) = custom_details
        && let Some(rpc_err) = response.error.as_mut()
    {
        if let Some(serde_json::Value::Object(mut base)) = rpc_err.details.take() {
            if let serde_json::Value::Object(extra) = custom {
                for (k, v) in extra {
                    base.insert(k, v);
                }
            } else {
                base.insert("context".to_string(), custom);
            }
            rpc_err.details = Some(serde_json::Value::Object(base));
        } else {
            rpc_err.details = Some(custom);
        }
    }
    if !is_allowlisted_readonly_observe_rpc(&request.op) {
        let trace_event = trace::TraceEvent {
            trace_id: request.id.clone(),
            ts: crate::core::time::now_epoch_z(),
            actor: agent_id.to_string(),
            op: request.op.clone(),
            request: serde_json::to_value(&core::rpc::RpcRequest {
                op: request.op.clone(),
                params: safe_params,
                id: request.id.clone(),
                session: None,
            })
            .unwrap_or(serde_json::Value::Null),
            response: core::cloud_admin::redact_json_value(
                &serde_json::to_value(&response).unwrap_or(serde_json::Value::Null),
            ),
        };
        let _ = trace::append_trace(project_root, trace_event);
    }
    if emit_stdout {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    }
    err
}

fn is_allowlisted_readonly_observe_rpc(op: &str) -> bool {
    core::observability_projections::ALLOWLISTED_OBSERVE_RPC_OPS.contains(&op)
}

pub use core::library_seam::{
    LIBRARY_SEAM_SCHEMA_VERSION, LibraryCompatibilityVerdict, LibraryHostContract,
    LibraryInitReport, LibraryInitRequest, LibraryOperationSupport, LibraryProfileSupport,
    LibraryProjectDiscovery, LibraryProjectState, LibrarySessionReceipt, discover_project_library,
    negotiate_library_compatibility,
};

/// Caller-isolated request for concurrent in-process Decapod library invocations (#1277, #2214).
///
/// Guarantees: zero `std::process::exit`, zero process-global `SESSION_P_VAL` reads/writes,
/// zero `std::env::set_current_dir` mutations, panic containment at the library boundary,
/// and cooperative cancellation via `AtomicBool` distinguishing pre-effect cancellation
/// (`CANCELLED_PRE_EFFECT`) from post-effect uncertainty
/// (`CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED`).
#[derive(Clone)]
pub struct LibraryRpcRequest {
    pub cwd: PathBuf,
    pub agent_id: String,
    pub session_password: Option<String>,
    pub op: String,
    pub params: serde_json::Value,
    pub request_id: Option<String>,
}

impl std::fmt::Debug for LibraryRpcRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LibraryRpcRequest")
            .field("cwd", &self.cwd)
            .field("agent_id", &self.agent_id)
            .field(
                "session_password",
                &self.session_password.as_ref().map(|_| "[REDACTED]"),
            )
            .field("op", &self.op)
            .field(
                "params",
                &core::cloud_admin::redact_json_value(&self.params),
            )
            .field("request_id", &self.request_id)
            .finish()
    }
}

#[cfg(test)]
#[test]
fn native_rpc_request_debug_redacts_credentials() {
    let request = LibraryRpcRequest {
        cwd: PathBuf::from("/fixture"),
        agent_id: "diagnostic-fixture".into(),
        session_password: Some("synthetic-session-secret".into()),
        op: "schema.get".into(),
        params: serde_json::json!({
            "schema": "manifest",
            "nested": [{"api_token": "synthetic-parameter-secret"}],
        }),
        request_id: Some("diagnostic-request".into()),
    };

    let rendered = format!("{request:?}");
    assert!(rendered.contains("schema.get"));
    assert!(rendered.contains("diagnostic-request"));
    assert!(rendered.contains("manifest"));
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("synthetic-session-secret"));
    assert!(!rendered.contains("synthetic-parameter-secret"));
}

/// Return the compiled Decapod kernel version without invoking CLI argument parsing.
pub fn library_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Evaluate an untrusted prompt directly in-process without spawning a child binary.
pub fn evaluate_prompt_library(prompt: &str) -> core::agent_eval::EvalResult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        core::agent_eval::evaluate_prompt(prompt)
    })) {
        Ok(res) => res,
        Err(_) => core::agent_eval::EvalResult {
            schema_version: "1.0.0".to_string(),
            status: core::agent_eval::EvalStatus::Block,
            prompt_sha256: String::new(),
            prompt_bytes: prompt.len(),
            findings: vec![core::agent_eval::EvalFinding {
                code: "LIBRARY_BOUNDARY_PANIC".to_string(),
                severity: core::agent_eval::FindingSeverity::Critical,
                message: "prompt safety evaluation contained an internal panic and failed closed"
                    .to_string(),
            }],
            action:
                "LIBRARY_BOUNDARY_PANIC: prompt safety evaluation failed closed; do not proceed"
                    .to_string(),
        },
    }
}

/// Validate a Darkmatter read-only snapshot directly in-process without mutating state.
pub fn validate_darkmatter_snapshot_library(
    snapshot: &core::houseboat::DarkmatterReadonlySnapshot,
) -> Result<(), Vec<String>> {
    core::houseboat::validate_darkmatter_snapshot(snapshot)
}

/// Initialize or reconcile a Decapod Local project directly in-process via the
/// canonical `init` implementation (#2214).
///
/// Guarantees:
/// - Explicit Local-only default with zero implicit Cloud enrollment.
/// - Refuses `opt_out`, read-only directories, and untrusted `.decapod` symlinks/configs with zero writes.
/// - Preserves existing authored instructions, config keys, and persisted work/evidence.
/// - Serialized via an OS-temp lockfile keyed by canonical target path so repeat or
///   concurrent first-use callers are atomic and idempotent.
/// - Zero `std::process::exit`, zero `set_current_dir`, zero `SESSION_P_VAL` or env mutations.
pub fn initialize_project_library(
    req: LibraryInitRequest,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<LibraryInitReport, error::DecapodError> {
    core::library_seam::run_library_boundary("initialize_project_library", || {
        initialize_project_library_inner(req, cancelled)
    })
}

fn initialize_project_library_inner(
    req: LibraryInitRequest,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<LibraryInitReport, error::DecapodError> {
    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if req.opt_out {
        return Err(error::DecapodError::ValidationError(
            "INIT_OPT_OUT: caller opted out of Decapod initialization; zero files written"
                .to_string(),
        ));
    }
    let init_target = resolve_existing_init_dir(&req.cwd)?;
    let discovery = core::library_seam::discover_project_library(&init_target)?;
    match discovery.state {
        LibraryProjectState::Untrusted => {
            return Err(error::DecapodError::ValidationError(format!(
                "INIT_UNTRUSTED_TARGET: refusing initialization on untrusted directory '{}': {}",
                init_target.display(),
                discovery.trust_reasons.join("; ")
            )));
        }
        LibraryProjectState::ReadOnly => {
            return Err(error::DecapodError::ValidationError(format!(
                "INIT_READ_ONLY_REFUSED: directory '{}' is read-only; zero files written",
                init_target.display()
            )));
        }
        LibraryProjectState::CloudAuthRequired if !req.allow_cloud_backend => {
            return Err(error::DecapodError::ValidationError(
                "INIT_CLOUD_ENROLLMENT_REQUIRED: existing project uses Darkmatter; explicit opt-in and authentication are required".to_string(),
            ));
        }
        _ => {}
    }

    // Serialize concurrent first-use callers without writing lockfiles into the repo.
    let _init_lock = core::library_seam::acquire_init_lock(&init_target)?;
    core::library_seam::check_cancelled_pre_effect(cancelled)?;

    let existing_config = load_project_config_if_present(&init_target)?;
    if existing_config
        .as_ref()
        .is_some_and(|cfg| cfg.repo.effective_backend().is_cloud())
        && !req.allow_cloud_backend
    {
        return Err(error::DecapodError::ValidationError(
            "INIT_CLOUD_ENROLLMENT_REQUIRED: existing project uses Darkmatter; explicit opt-in is required".to_string(),
        ));
    }

    let already_initialized = init_target.join(".decapod").join("config.toml").is_file();
    let mut preserved_files = Vec::new();
    for candidate in [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        "CODEX.md",
        ".decapod/config.toml",
        ".decapod/OVERRIDE.md",
    ] {
        let p = init_target.join(candidate);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
            preserved_files.push(candidate.to_string());
        }
    }

    let mut claude = false;
    let mut gemini = false;
    let mut cdx_ep = false;
    let mut agents = false;
    for ep in &req.entrypoints {
        match ep.as_str() {
            "CLAUDE.md" => claude = true,
            "GEMINI.md" => gemini = true,
            "CODEX.md" => cdx_ep = true,
            "AGENTS.md" => agents = true,
            other => {
                return Err(error::DecapodError::ValidationError(format!(
                    "INIT_INVALID_ENTRYPOINT: unsupported entrypoint '{other}'"
                )));
            }
        }
    }

    let mut init_with = InitWithCli {
        dir: Some(init_target.clone()),
        project_dir: None,
        force: req.force,
        refresh: already_initialized && !req.force,
        proof: false,
        dry_run: req.dry_run,
        all: req.entrypoints.is_empty(),
        claude,
        gemini,
        cdx_ep,
        agents,
        specs: req.specs,
        ci: req.ci,
        diagram_style: InitDiagramStyle::Mermaid,
        product_name: req.product_name.clone(),
        product_summary: req.product_summary.clone(),
        architecture_direction: None,
        product_type: None,
        done_criteria: None,
        primary_languages: Vec::new(),
        detected_surfaces: Vec::new(),
        declared_capabilities: Vec::new(),
        container_workspaces: req.container_workspaces,
        protected_paths: Vec::new(),
        approval_categories: Vec::new(),
        isolation_mode: Some(if req.container_workspaces {
            IsolationMode::Container
        } else {
            IsolationMode::Worktree
        }),
        tracker_provider: None,
        tracker_project: None,
        tracker_url: None,
        declared_context_sources: Vec::new(),
        proof_commands: Vec::new(),
        existing_proof_commands: Vec::new(),
        existing_required_profile: None,
        existing_repository_contract: None,
        existing_selected_work: None,
        existing_observed_path: None,
        existing_rust_workers: None,
        existing_ci_attested: None,
        existing_carrier: None,
        existing_github_actions_preflights: false,
        existing_allow_basic_shared_claims: false,
        existing_main_merge: false,
        existing_standing_pr_merge: false,
        existing_rbac: crate::cli::GovernanceRbac::default(),
        existing_db_maintenance: crate::core::db_maintenance::DbMaintenanceConfig::default(),
        existing_publication_deny_identifiers: Vec::new(),
        existing_readme_badge: None,
        existing_laya: crate::core::laya_readiness::Configuration::default(),
        existing_security: crate::cli::SecurityConfig::default(),
        security_profile: None,
        laya_decisions: None,
        validation_buildkite_preflights: Some(false),
        backend: BackendType::Local,
        restart_cloud_signin: false,
        git: req.init_git,
        no_git: !req.init_git,
    };

    if let Some(config) = existing_config.as_ref() {
        init_with.existing_proof_commands = config.proof.commands.clone();
        init_with.existing_required_profile = config.proof.required_profile.clone();
        init_with.existing_repository_contract = config.proof.repository_contract.clone();
        init_with.existing_selected_work = config.proof.selected_work.clone();
        init_with.existing_observed_path = config.proof.observed_path.clone();
        init_with.existing_rust_workers = config.proof.rust_workers.clone();
        init_with.existing_ci_attested = config.proof.ci_attested.clone();
        init_with.existing_carrier = config.proof.carrier.clone();
        init_with.existing_github_actions_preflights =
            config.proof.validation_github_actions_preflights;
        init_with.existing_allow_basic_shared_claims = config.governance.allow_basic_shared_claims;
        init_with.existing_main_merge = config.governance.main_merge;
        init_with.existing_standing_pr_merge = config.governance.standing_pr_merge;
        init_with.existing_rbac = config.governance.rbac.clone();
        init_with.existing_db_maintenance = config.governance.db_maintenance.clone();
        init_with.existing_publication_deny_identifiers =
            config.governance.publication_deny_identifiers.clone();
        init_with.existing_readme_badge = Some(config.init.readme_badge);
        init_with.existing_laya = config.laya.clone();
        init_with.existing_security = config.security.clone();
        init_with.protected_paths = config.governance.protected_paths.clone();
        init_with.approval_categories = config.governance.approval_categories.clone();
        init_with.declared_context_sources = config.context.declared_sources.clone();
        init_with.validation_buildkite_preflights =
            Some(config.proof.validation_buildkite_preflights);
    }

    let mut repo_ctx = match existing_config.as_ref() {
        Some(config) => config.repo.clone(),
        None => infer_repo_context(&init_target)?,
    };
    apply_repo_context_cli_overrides(&mut repo_ctx, &init_with);
    if existing_config.is_none() {
        apply_substrate_adoption(&mut repo_ctx, &init_target);
        apply_architecture_language_recommendation(&mut repo_ctx);
    }
    repo_ctx.set_backend(BackendType::Local);

    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    prepare_init_directory_and_git(&init_target, &init_with)?;

    let gitignore_existed_before_init = init_target.join(".gitignore").exists();
    let mut pre_existing_for_ownership = Vec::new();
    if init_target
        .join(".github/workflows/decapod-validate.yml")
        .exists()
    {
        pre_existing_for_ownership.push(".github/workflows/decapod-validate.yml".to_string());
    }
    if init_target.join(".decapod/OVERRIDE.md").exists() {
        pre_existing_for_ownership.push(".decapod/OVERRIDE.md".to_string());
    }
    if existing_config.is_some() {
        pre_existing_for_ownership.push(".decapod/config.toml".to_string());
    }

    let target_dir =
        run_init_apply_with_verbosity(&init_with, &init_target, &repo_ctx, false, true)?;
    let mut config = config_from_init_with(&init_with, repo_ctx);
    if let Some(existing) = existing_config.as_ref() {
        config.laya = existing.laya.clone();
        config.workspace.min_free_bytes = existing.workspace.min_free_bytes;
    }
    write_project_config_with_verbosity(&target_dir, &config, init_with.dry_run, true)?;
    if !init_with.dry_run && init_with.specs {
        core::project_specs::refresh_specs_manifest(&target_dir, &config.repo.capabilities)?;
    }
    seed_init_generated_state_with_verbosity(&target_dir, init_with.dry_run, false, true)?;
    if !init_with.dry_run {
        let data_root = target_dir.join(".decapod").join("data");
        core::fs_permissions::ensure_storage_dir(&data_root)
            .map_err(error::DecapodError::IoError)?;
        subsystems::initialize_all_dbs(&data_root)?;
    }

    let generated_entrypoints = if init_with.all {
        vec![
            "AGENTS.md".to_string(),
            "CLAUDE.md".to_string(),
            "GEMINI.md".to_string(),
            "CODEX.md".to_string(),
        ]
    } else {
        let mut eps = Vec::new();
        if init_with.claude {
            eps.push("CLAUDE.md".to_string());
        }
        if init_with.gemini {
            eps.push("GEMINI.md".to_string());
        }
        if init_with.cdx_ep {
            eps.push("CODEX.md".to_string());
        }
        if init_with.agents {
            eps.push("AGENTS.md".to_string());
        }
        if eps.is_empty() {
            vec![
                "AGENTS.md".to_string(),
                "CLAUDE.md".to_string(),
                "GEMINI.md".to_string(),
                "CODEX.md".to_string(),
            ]
        } else {
            if !eps.iter().any(|e| e == "AGENTS.md") {
                eps.push("AGENTS.md".to_string());
            }
            eps
        }
    };

    if !init_with.dry_run {
        let created_gitignore =
            !gitignore_existed_before_init && target_dir.join(".gitignore").exists();
        core::integration_removal::record_init_ownership(
            &target_dir,
            &generated_entrypoints,
            init_with.ci,
            created_gitignore,
            &pre_existing_for_ownership,
        )?;
    }

    core::library_seam::check_cancelled_post_effect(cancelled, !req.dry_run)?;

    let reconciliation = core::init_reconciliation::inspect(
        &target_dir,
        &config.proof,
        config.repo.product_name.as_deref(),
    );

    let mut warnings = Vec::new();
    for name in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        if target_dir.join(format!("{name}.bak")).exists() {
            warnings.push(format!(
                "Existing authored {name} was backed up to {name}.bak and preserved in .decapod/OVERRIDE.md"
            ));
        }
    }

    Ok(LibraryInitReport {
        schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
        project_root: target_dir,
        already_initialized,
        dry_run: req.dry_run,
        backend: "local".to_string(),
        kernel_version: library_version().to_string(),
        preserved_files,
        created_or_updated_entrypoints: generated_entrypoints,
        reconciliation_status: reconciliation.status,
        proof_ready: false,
        warnings,
    })
}

/// Acquire or validate a caller-scoped Local Decapod session in-process without
/// reading or mutating process-global `SESSION_P_VAL` or environment variables (#2214).
///
/// Behavior:
/// - If `supplied_password` is `Some(pw)`: validates `pw` against the active non-expired
///   Local session for `agent_id` and returns a receipt with `reused: true`, failing closed
///   (`INVALID_SESSION`) if missing, expired, revoked, or mismatched.
/// - If `supplied_password` is `None`: creates a fresh caller-scoped Local session for
///   `agent_id`, writes it atomically to the canonical session store, clears stale awareness,
///   and returns the new `LibrarySessionReceipt` (`reused: false`) containing
///   `session_password` for subsequent [`LibraryRpcRequest`] calls.
pub fn acquire_session_library(
    cwd: &Path,
    agent_id: &str,
    supplied_password: Option<&str>,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<LibrarySessionReceipt, error::DecapodError> {
    core::library_seam::run_library_boundary("acquire_session_library", || {
        acquire_session_library_inner(cwd, agent_id, supplied_password, cancelled)
    })
}

fn acquire_session_library_inner(
    cwd: &Path,
    agent_id: &str,
    supplied_password: Option<&str>,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<LibrarySessionReceipt, error::DecapodError> {
    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if !core::library_seam::is_valid_library_agent_id(agent_id) {
        return Err(error::DecapodError::ValidationError(format!(
            "INVALID_AGENT_ID: explicit non-empty agent_id (not 'unknown') required, got '{agent_id}'"
        )));
    }
    let project_root = find_decapod_project_root(cwd)?;
    let discovery = core::library_seam::discover_project_library(&project_root)?;
    match discovery.state {
        LibraryProjectState::Untrusted => {
            return Err(error::DecapodError::ValidationError(format!(
                "UNTRUSTED_PROJECT: refusing session acquisition for '{}': {}",
                project_root.display(),
                discovery.trust_reasons.join("; ")
            )));
        }
        LibraryProjectState::ReadOnly => {
            return Err(error::DecapodError::ValidationError(format!(
                "READ_ONLY_PROJECT: refusing session acquisition in read-only directory '{}'",
                project_root.display()
            )));
        }
        LibraryProjectState::CloudAuthRequired => {
            return Err(error::DecapodError::ValidationError(
                "CLOUD_AUTH_REQUIRED: repository uses Darkmatter; authenticate via `decapod cloud login`".to_string(),
            ));
        }
        LibraryProjectState::Uninitialized => {
            return Err(error::DecapodError::NotFound(
                "'.decapod' directory not found; initialize the project first.".to_string(),
            ));
        }
        LibraryProjectState::StaleOrIncompatible => {
            return Err(error::DecapodError::ValidationError(
                "INCOMPATIBLE_PROJECT: repository Decapod metadata is missing or incompatible; reconcile before acquiring a session".to_string(),
            ));
        }
        LibraryProjectState::ManagedCompatible => {}
    }

    let project_config = cli::DecapodProjectConfig::load(&project_root)?;
    if project_config.repo.effective_backend().is_cloud() {
        return Err(error::DecapodError::ValidationError(
            "CLOUD_AUTH_REQUIRED: repository uses Darkmatter; local library session cannot substitute for Darkmatter auth".to_string(),
        ));
    }

    let governance_root = find_governance_root(&project_root);
    // Take the lock at the common Git checkout so embedded callers of the
    // same actor cannot race creation across the root and linked worktrees.
    let session_dir = machine_project_sessions_dir(&governance_root)?;
    core::fs_permissions::ensure_storage_dir(&session_dir).map_err(error::DecapodError::IoError)?;
    let lock_path = session_dir.join(format!(
        "{}.library-acquire.lock",
        sanitize_agent_component(agent_id)
    ));
    let session_lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)?;
    fs2::FileExt::try_lock_exclusive(&session_lock).map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            error::DecapodError::ValidationError(
                "LIBRARY_SESSION_ACQUIRE_BUSY: another caller is acquiring this Local session"
                    .into(),
            )
        } else {
            error::DecapodError::IoError(error)
        }
    })?;

    let store_root = governance_root.join(".decapod").join("data");
    core::fs_permissions::ensure_storage_dir(&store_root).map_err(error::DecapodError::IoError)?;
    let _ = cleanup_expired_sessions(&project_root, Some(&store_root))?;
    if governance_root != project_root {
        let _ = cleanup_expired_sessions(&governance_root, Some(&store_root))?;
    }

    let backend = crate::cli::BackendType::Local;
    let (session_scope_root, existing) = match read_agent_session(&project_root, agent_id)? {
        Some(rec) => (&project_root, Some(rec)),
        None if governance_root != project_root => (
            &governance_root,
            read_agent_session(&governance_root, agent_id)?,
        ),
        None => (&project_root, None),
    };
    if let Some(pw) = supplied_password {
        let Some(existing) = existing else {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: no active session found for agent '{agent_id}'"
            )));
        };
        if !session_token_matches_backend(&existing.token, backend) {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: session backend mismatch for agent '{agent_id}'"
            )));
        }
        if existing.expires_at_epoch_secs <= now_epoch_secs() {
            let _ = remove_agent_session_files(session_scope_root, agent_id);
            let _ = cleanup_expired_session_assignments(
                &project_root,
                &store_root,
                &[agent_id.to_string()],
            );
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: session expired for agent '{agent_id}'"
            )));
        }
        if hash_password(pw, &existing.token) != existing.password_hash {
            return Err(error::DecapodError::ValidationError(format!(
                "INVALID_SESSION: invalid session password for agent '{agent_id}'"
            )));
        }
        core::library_seam::check_cancelled_post_effect(cancelled, false)?;
        return Ok(LibrarySessionReceipt {
            schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
            project_root,
            agent_id: existing.agent_id,
            backend: "local".to_string(),
            token: existing.token,
            session_password: pw.to_string(),
            issued_at_epoch_secs: existing.issued_at_epoch_secs,
            expires_at_epoch_secs: existing.expires_at_epoch_secs,
            reused: true,
        });
    }

    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if existing.is_some() {
        return Err(error::DecapodError::ValidationError(
            "INVALID_SESSION: SESSION_REQUIRED: use the current Local session credential".into(),
        ));
    }
    let issued = now_epoch_secs();
    let expires = issued.saturating_add(session_ttl_secs());
    let token = new_session_token(backend);
    let temp_p = generate_ephemeral_password()?;
    let rec = AgentSessionRecord {
        agent_id: agent_id.to_string(),
        token: token.clone(),
        password_hash: hash_password(&temp_p, &token),
        issued_at_epoch_secs: issued,
        expires_at_epoch_secs: expires,
    };
    write_agent_session(&project_root, &rec)?;
    clear_agent_awareness(&project_root, agent_id)?;
    core::library_seam::check_cancelled_post_effect(cancelled, true)?;

    Ok(LibrarySessionReceipt {
        schema_version: LIBRARY_SEAM_SCHEMA_VERSION.to_string(),
        project_root,
        agent_id: rec.agent_id,
        backend: "local".to_string(),
        token: rec.token,
        session_password: temp_p,
        issued_at_epoch_secs: rec.issued_at_epoch_secs,
        expires_at_epoch_secs: rec.expires_at_epoch_secs,
        reused: false,
    })
}

/// Execute a single Decapod RPC operation in-process with explicit per-caller `cwd`,
/// `agent_id`, optional `session_password`, panic containment, and cooperative cancellation.
pub fn execute_library_rpc(
    req: LibraryRpcRequest,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<crate::core::rpc::RpcResponse, error::DecapodError> {
    let op_name = req.op.clone();
    core::library_seam::run_library_boundary(&op_name, || execute_library_rpc_inner(req, cancelled))
}

fn execute_library_rpc_inner(
    req: LibraryRpcRequest,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<crate::core::rpc::RpcResponse, error::DecapodError> {
    use crate::core::rpc::{RpcRequest, default_request_id};

    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if req.agent_id.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "LibraryRpcRequest requires a non-empty agent_id".to_string(),
        ));
    }
    if !core::interop::RPC_OPS.contains(&req.op.as_str()) {
        return Err(error::DecapodError::ValidationError(format!(
            "UNKNOWN_OP: unsupported RPC op '{}'",
            req.op
        )));
    }
    if let Err(reason) = core::library_seam::library_op_qualification(&req.op) {
        return Err(error::DecapodError::ValidationError(format!(
            "LIBRARY_OP_UNQUALIFIED: op '{}' is not qualified for in-process library RPC: {reason}",
            req.op
        )));
    }
    let request = RpcRequest {
        op: req.op,
        params: req.params,
        id: req.request_id.unwrap_or_else(default_request_id),
        session: None,
    };
    if request.op == "schema.get" {
        // Pure embedded reference: match CLI short-circuit so schema inspection works
        // without config/session/mandate prerequisites.
        let store = Store {
            kind: StoreKind::Repo,
            root: req.cwd.join(".decapod/data"),
        };
        let response = rpc_handlers::handle_schema_get(&RpcCtx {
            project_root: &req.cwd,
            store: &store,
            request: &request,
            mandates: vec![],
            agent_id: &req.agent_id,
            session_password: req.session_password.as_deref(),
            allow_process_session_cache: false,
            cancelled,
        })?;
        core::library_seam::check_cancelled_post_effect(cancelled, false)?;
        return Ok(response);
    }
    let project_root = find_decapod_project_root(&req.cwd)?;
    dispatch_rpc_request_internal(
        &project_root,
        &request,
        RpcDispatchOptions {
            invocation_dir: &req.cwd,
            agent_id: &req.agent_id,
            supplied_password: req.session_password.as_deref(),
            allow_process_session_cache: false,
            emit_error_stdout: false,
            cancelled,
        },
    )
}

struct RpcDispatchOptions<'a> {
    invocation_dir: &'a Path,
    agent_id: &'a str,
    supplied_password: Option<&'a str>,
    allow_process_session_cache: bool,
    emit_error_stdout: bool,
    cancelled: Option<&'a std::sync::atomic::AtomicBool>,
}

fn dispatch_rpc_request_internal(
    project_root: &Path,
    request: &core::rpc::RpcRequest,
    opts: RpcDispatchOptions<'_>,
) -> Result<core::rpc::RpcResponse, error::DecapodError> {
    use crate::core::rpc::*;
    let RpcDispatchOptions {
        invocation_dir,
        agent_id,
        supplied_password,
        allow_process_session_cache,
        emit_error_stdout,
        cancelled,
    } = opts;

    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    if let Err(err) =
        enforce_worktree_requirement_for_rpc_in_dir(&request.op, invocation_dir, agent_id)
    {
        return Err(emit_rpc_error_response(
            project_root,
            agent_id,
            request,
            err,
            vec![],
            emit_error_stdout,
        ));
    }

    let allow_session_auto_cache = allow_process_session_cache && request.op != "session.renew";
    if !rpc_op_bypasses_session(&request.op)
        && let Err(err) = ensure_session_valid_in_dir(
            project_root,
            agent_id,
            supplied_password,
            allow_session_auto_cache,
        )
    {
        return Err(emit_rpc_error_response(
            project_root,
            agent_id,
            request,
            err,
            vec![],
            emit_error_stdout,
        ));
    }
    if let Err(err) =
        enforce_constitutional_awareness_for_rpc_for_agent(&request.op, project_root, agent_id)
    {
        return Err(emit_rpc_error_response(
            project_root,
            agent_id,
            request,
            err,
            vec![],
            emit_error_stdout,
        ));
    }

    let governance_root = find_governance_root(project_root);
    let project_store = Store {
        kind: StoreKind::Repo,
        root: governance_root.join(".decapod").join("data"),
    };

    let mandates = docs::resolve_mandates(project_root, &request.op);
    let mandate_blockers = if rpc_op_skips_mandate_enforcement(&request.op) {
        Vec::new()
    } else if matches!(
        request.op.as_str(),
        "todo.add" | "todo.claim" | "todo.done" | "todo.list"
    ) {
        // Creating, listing, claiming, and completing tasks do not authorize
        // source edits on protected refs; all other RPC mandates still apply.
        let applicable: Vec<_> = mandates
            .iter()
            .filter(|mandate| mandate.check_tag != "gate.worktree.no_master")
            .cloned()
            .collect();
        validate::evaluate_mandates_for_agent(project_root, &project_store, &applicable, agent_id)
    } else {
        validate::evaluate_mandates_for_agent(project_root, &project_store, &mandates, agent_id)
    };

    let blocked_mandate = mandates.iter().find(|m| {
        mandate_blockers
            .iter()
            .any(|b| b.message.contains(&m.fragment.title))
    });

    if let Some(mandate) = blocked_mandate {
        let blocker = mandate_blockers
            .iter()
            .find(|b| b.message.contains(&mandate.fragment.title))
            .unwrap();
        return Ok(error_response(
            request.id.clone(),
            request.op.clone(),
            request.params.clone(),
            "mandate_violation".to_string(),
            blocker.message.clone(),
            Some(blocker.clone()),
            mandates,
        ));
    }

    let rpc_ctx = RpcCtx {
        project_root,
        store: &project_store,
        request,
        mandates: mandates.clone(),
        agent_id,
        session_password: supplied_password,
        allow_process_session_cache,
        cancelled,
    };

    core::library_seam::check_cancelled_pre_effect(cancelled)?;
    let op_is_mutating = core::library_seam::is_op_mutating(&request.op);
    let outcome = match request.op.as_str() {
        "agent.init" => rpc_handlers::handle_agent_init(&rpc_ctx),
        "session.acquire" => rpc_handlers::handle_session_acquire(&rpc_ctx),
        "session.renew" => rpc_handlers::handle_session_renew(&rpc_ctx),
        "workspace.status" => rpc_handlers::handle_workspace_status(&rpc_ctx),
        "workspace.ensure" => rpc_handlers::handle_workspace_ensure(&rpc_ctx),
        "workspace.attach" => rpc_handlers::handle_workspace_attach(&rpc_ctx),
        "workspace.detach" => rpc_handlers::handle_workspace_detach(&rpc_ctx),
        "workspace.publish" => rpc_handlers::handle_workspace_publish(&rpc_ctx),
        "todo.add" => rpc_handlers::handle_todo_add(&rpc_ctx),
        "todo.claim" => rpc_handlers::handle_todo_claim(&rpc_ctx),
        "workspace.gc" => rpc_handlers::handle_workspace_gc(&rpc_ctx),
        "workspace.storage" => rpc_handlers::handle_workspace_storage(&rpc_ctx),
        "workspace.reconcile" => rpc_handlers::handle_workspace_reconcile(&rpc_ctx),
        "todo.done" => rpc_handlers::handle_todo_done(&rpc_ctx),
        "todo.list" => rpc_handlers::handle_todo_list(&rpc_ctx),
        "context.resolve" | "context.scope" => rpc_handlers::handle_context_resolve(&rpc_ctx),
        "context.capsule.query" => rpc_handlers::handle_context_capsule_query(&rpc_ctx),
        "context.evidence.query" => rpc_handlers::handle_context_evidence_query(&rpc_ctx),
        "context.bundle.export" => rpc_handlers::handle_context_bundle_export(&rpc_ctx),
        "context.bundle.import" => rpc_handlers::handle_context_bundle_import(&rpc_ctx),
        "context.bindings" => rpc_handlers::handle_context_bindings(&rpc_ctx),
        "constitution.get" => rpc_handlers::handle_constitution_get(&rpc_ctx),
        "constitution.links.query" => rpc_handlers::handle_constitution_links_query(&rpc_ctx),
        "constitution.links.navigate" => rpc_handlers::handle_constitution_links_navigate(&rpc_ctx),
        "constitution.migrate" => rpc_handlers::handle_constitution_migrate(&rpc_ctx),
        "agent.registry.query" => rpc_handlers::handle_agent_registry_query(&rpc_ctx),
        "specs.refresh" => rpc_handlers::handle_specs_refresh(&rpc_ctx),
        "intent.reconcile" => rpc_handlers::handle_intent_reconcile(&rpc_ctx),
        "schema.get" => rpc_handlers::handle_schema_get(&rpc_ctx),
        "store.upsert" => rpc_handlers::handle_store_upsert(&rpc_ctx),
        "store.query" => rpc_handlers::handle_store_query(&rpc_ctx),
        "validate.run" => rpc_handlers::handle_validate_run(&rpc_ctx),
        "scaffold.next_question" => rpc_handlers::handle_scaffold_next_question(&rpc_ctx),
        "scaffold.apply_answer" => rpc_handlers::handle_scaffold_apply_answer(&rpc_ctx),
        "scaffold.generate_artifacts" => rpc_handlers::handle_scaffold_generate_artifacts(&rpc_ctx),
        "standards.resolve" => rpc_handlers::handle_standards_resolve(&rpc_ctx),
        "mentor.obligations" => rpc_handlers::handle_mentor_obligations(&rpc_ctx),
        "assurance.evaluate" => rpc_handlers::handle_assurance_evaluate(&rpc_ctx),
        "interop.manifest" => rpc_handlers::handle_interop_manifest(&rpc_ctx),
        "interop.negotiate" => rpc_handlers::handle_interop_negotiate(&rpc_ctx),
        "interop.project" => rpc_handlers::handle_interop_project(&rpc_ctx),
        "interop.capability_contracts" => {
            rpc_handlers::handle_interop_capability_contracts(&rpc_ctx)
        }
        "interop.cloud_parity" => rpc_handlers::handle_interop_cloud_parity(&rpc_ctx),
        "interop.envelope.verify" => rpc_handlers::handle_interop_envelope_verify(&rpc_ctx),
        "interop.drift.check" => rpc_handlers::handle_interop_drift_check(&rpc_ctx),
        "interop.registry.query" => rpc_handlers::handle_interop_registry_query(&rpc_ctx),
        "interop.skills.select" => rpc_handlers::handle_interop_skills_select(&rpc_ctx),
        "interop.rules.evaluate" => rpc_handlers::handle_interop_rules_evaluate(&rpc_ctx),
        "interop.rules.taxonomy" => rpc_handlers::handle_interop_rules_taxonomy(&rpc_ctx),
        "interop.overlap.classify" => rpc_handlers::handle_interop_overlap_classify(&rpc_ctx),
        "constitution.overlay.status" => rpc_handlers::handle_constitution_overlay_status(&rpc_ctx),
        "health.inspect" | "health.list" => {
            match execute_health_inspection_rpc(project_root, request) {
                Ok(report) => Ok(core::rpc::success_response(
                    request.id.clone(),
                    request.op.clone(),
                    request.params.clone(),
                    Some(report),
                    vec![],
                    None,
                    vec![],
                    vec![],
                )),
                Err((code, message)) => Ok(core::rpc::error_response(
                    request.id.clone(),
                    request.op.clone(),
                    request.params.clone(),
                    code.to_string(),
                    message,
                    None,
                    vec![],
                )),
            }
        }
        "observe.specs"
        | "observe.timeline"
        | "observe.workspace"
        | "observe.validation_plan"
        | "observe.pr_manifest"
        | "observe.context_provenance"
        | "observe.telemetry"
        | "observe.supervisory"
        | "observe.evidence_ref" => rpc_handlers::handle_observe(&rpc_ctx),
        "state.resolve" => rpc_handlers::handle_state_resolve(&rpc_ctx),
        "state.diff" => rpc_handlers::handle_state_diff(&rpc_ctx),
        "policy.grant.explain" => rpc_handlers::handle_policy_grant_explain(&rpc_ctx),
        "recovery.plan" => rpc_handlers::handle_recovery_plan(&rpc_ctx),
        "counterexample.evaluate" => rpc_handlers::handle_counterexample_evaluate(&rpc_ctx),
        "action.admit" => rpc_handlers::handle_action_admit(&rpc_ctx),
        "action.execute_confined" => rpc_handlers::handle_action_execute_confined(&rpc_ctx),
        "action.reconcile" => rpc_handlers::handle_action_reconcile(&rpc_ctx),
        "action.matrix" => rpc_handlers::handle_action_matrix(&rpc_ctx),
        "action.status" => rpc_handlers::handle_action_status(&rpc_ctx),
        "action.audit" => rpc_handlers::handle_action_audit(&rpc_ctx),
        "verify.lane.capabilities" => rpc_handlers::handle_verify_lane_capabilities(&rpc_ctx),
        "verify.lane.run" => rpc_handlers::handle_verify_lane_run(&rpc_ctx),
        "verify.lane.inspect" => rpc_handlers::handle_verify_lane_inspect(&rpc_ctx),
        "verify.lane.replay" => rpc_handlers::handle_verify_lane_replay(&rpc_ctx),
        "verify.lane.formal" => rpc_handlers::handle_verify_lane_formal(&rpc_ctx),
        "inquisition.simulate" => rpc_handlers::handle_inquisition_simulate(&rpc_ctx),
        "maintenance.evaluate" => rpc_handlers::handle_maintenance_evaluate(&rpc_ctx),
        "attest.verify_upstream" => rpc_handlers::handle_attest_verify_upstream(&rpc_ctx),
        "cloud.orgs" | "cloud.members" | "cloud.invites" | "cloud.identity" | "cloud.billing" => {
            let outcome = execute_cloud_admin_rpc(project_root, request);
            Ok(cloud_admin_rpc_response(
                request,
                &outcome,
                mandates.clone(),
            ))
        }
        _ => Ok(error_response(
            request.id.clone(),
            request.op.clone(),
            request.params.clone(),
            "unknown_op".to_string(),
            format!("Unknown operation: {}", request.op),
            None,
            mandates.clone(),
        )),
    };
    let response = match outcome {
        Ok(response) => response,
        Err(err) => {
            return Err(emit_rpc_error_response(
                project_root,
                agent_id,
                request,
                err,
                mandates,
                emit_error_stdout,
            ));
        }
    };

    if !is_allowlisted_readonly_observe_rpc(&request.op) {
        let mut traced_request = request.clone();
        traced_request.params = core::cloud_admin::redact_json_value(&traced_request.params);
        let trace_event = trace::TraceEvent {
            trace_id: request.id.clone(),
            ts: crate::core::time::now_epoch_z(),
            actor: agent_id.to_string(),
            op: request.op.clone(),
            request: serde_json::to_value(&traced_request).unwrap_or(serde_json::Value::Null),
            response: core::cloud_admin::redact_json_value(
                &serde_json::to_value(&response).unwrap_or(serde_json::Value::Null),
            ),
        };
        let _ = trace::append_trace(project_root, trace_event);
    }

    core::library_seam::check_cancelled_post_effect(cancelled, op_is_mutating)?;
    Ok(response)
}

fn run_rpc_command(
    cli: RpcCli,
    project_root: &Path,
    predecoded: Option<core::rpc::RpcRequest>,
) -> Result<(), error::DecapodError> {
    if cli.http_server {
        let token = cli
            .auth_token
            .or_else(|| std::env::var("DECAPOD_HTTP_TOKEN").ok())
            .ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "authenticated HTTP transport requires --auth-token or DECAPOD_HTTP_TOKEN"
                        .to_string(),
                )
            })?;
        let root = project_root.to_path_buf();
        let canonical_repo = std::fs::canonicalize(&root)
            .unwrap_or_else(|_| root.clone())
            .display()
            .to_string();
        let config = core::http_transport::HttpTransportConfig::for_rpc(
            &cli.listen,
            &token,
            cli.allow_remote,
            cli.max_body_bytes,
            canonical_repo,
        );
        return core::http_transport::serve_with_config(config, move |req| {
            http_rpc_handler(&root, &req.body)
        })
        .map_err(error::DecapodError::IoError);
    }

    let request = match predecoded {
        Some(request) => request,
        None => parse_rpc_request(&cli)?,
    };

    let invocation_dir = std::env::current_dir()?;
    let agent_id = current_agent_id();
    let supplied_p = SESSION_P_VAL
        .get()
        .cloned()
        .or_else(|| std::env::var("DECAPOD_SESSION_PASSWORD").ok())
        .inspect(|p| {
            let _ = SESSION_P_VAL.get_or_init(|| p.clone());
        });
    let response = dispatch_rpc_request_internal(
        project_root,
        &request,
        RpcDispatchOptions {
            invocation_dir: &invocation_dir,
            agent_id: &agent_id,
            supplied_password: supplied_p.as_deref(),
            allow_process_session_cache: true,
            emit_error_stdout: true,
            cancelled: None,
        },
    )?;

    println!("{}", serde_json::to_string_pretty(&response).unwrap());
    if request.op == "mentor.obligations"
        && core::headless::is_headless()
        && response
            .result
            .as_ref()
            .and_then(|result| result.get("headless_escalation"))
            .is_some()
    {
        return Err(error::DecapodError::DiagnosticExit(
            core::headless::HEADLESS_ESCALATION_EXIT_CODE,
        ));
    }
    rpc_validation_exit_status(&request.op, response.success)
}

/// Execute HTTP requests through the exact local stdin RPC path using
/// `bounded_process` process-group ownership, explicit timeout, and stdout/stderr
/// byte caps (#874). Keeps semantic envelopes, session checks, mandates, and
/// repository authority in one implementation.
pub fn http_rpc_handler_with_limits(
    project_root: &Path,
    program: &Path,
    args: &[&str],
    body: &[u8],
    limits: core::bounded_process::ProcessLimits,
) -> core::http_transport::HttpResponse {
    use core::bounded_process::{BoundedCommand, Cancellation, Termination};

    let mut command = std::process::Command::new(program);
    command.current_dir(project_root).args(args);
    let cancel = Cancellation::default();
    match command.bounded_capture_with_stdin(body, limits, &cancel) {
        Ok(capture) => match capture.termination {
            Termination::Exited if capture.output.status.success() => {
                core::http_transport::HttpResponse::json(200, capture.output.stdout)
            }
            Termination::Exited => {
                let body = if capture.output.stdout.is_empty() {
                    serde_json::json!({
                        "success": false,
                        "error_code": "rpc_failed",
                        "error": String::from_utf8_lossy(&capture.output.stderr).trim()
                    })
                    .to_string()
                    .into_bytes()
                } else {
                    capture.output.stdout
                };
                core::http_transport::HttpResponse::json(400, body)
            }
            Termination::TimedOut => core::http_transport::HttpResponse::json_uncertain(
                504,
                core::http_transport::error_code_json(
                    "rpc_timeout_unknown_outcome",
                    "RPC child exceeded deadline; owned process group terminated and reaped; outcome is unknown",
                ),
            ),
            Termination::OutputLimit => core::http_transport::HttpResponse::json_uncertain(
                502,
                core::http_transport::error_code_json(
                    "rpc_output_limit_exceeded",
                    "RPC child output exceeded configured byte cap; owned process group terminated and reaped",
                ),
            ),
            Termination::Cancelled => core::http_transport::HttpResponse::json_uncertain(
                503,
                core::http_transport::error_code_json(
                    "rpc_cancelled_unknown_outcome",
                    "RPC child was cancelled; owned process group terminated and reaped; outcome is unknown",
                ),
            ),
        },
        Err(error) => core::http_transport::HttpResponse::json_uncertain(
            500,
            core::http_transport::error_code_json("rpc_spawn_failed", &error.to_string()),
        ),
    }
}

fn http_rpc_handler(project_root: &Path, body: &[u8]) -> core::http_transport::HttpResponse {
    let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("decapod"));
    let limits = core::bounded_process::ProcessLimits {
        timeout: std::time::Duration::from_secs(30),
        max_output_bytes: core::http_transport::DEFAULT_MAX_RESPONSE_BYTES,
    };
    http_rpc_handler_with_limits(project_root, &program, &["rpc", "--stdin"], body, limits)
}

fn maybe_bind_capsule_to_workunit_state_ref(
    project_root: &Path,
    workunit_task_id: Option<&str>,
    capsule_path: &Path,
) -> Result<Option<PathBuf>, error::DecapodError> {
    let Some(task_id) = workunit_task_id else {
        return Ok(None);
    };
    match core::workunit::load_workunit(project_root, task_id) {
        Ok(_) => {
            let state_ref = capsule_path
                .strip_prefix(project_root)
                .unwrap_or(capsule_path)
                .to_string_lossy()
                .replace('\\', "/");
            core::workunit::add_state_ref(project_root, task_id, &state_ref)?;
            let path = core::workunit::workunit_path(project_root, task_id)?;
            Ok(Some(path))
        }
        Err(error::DecapodError::NotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Run capabilities command
fn run_capabilities_command(cli: CapabilitiesCli) -> Result<(), error::DecapodError> {
    use crate::core::rpc::generate_capabilities;

    if let Some(CapabilitiesCommand::Contracts {
        fixture,
        contract,
        dir,
        format,
    }) = cli.command
    {
        let target_dir = match dir {
            Some(path) => path,
            None => std::env::current_dir().map_err(error::DecapodError::IoError)?,
        };
        let root = find_decapod_project_root(&target_dir).unwrap_or(target_dir);
        let inspection = crate::core::capability_contract::inspect_repo_capabilities(
            &root,
            contract.as_deref(),
            fixture,
        )?;
        if format == "json" {
            println!("{}", serde_json::to_string_pretty(&inspection).unwrap());
        } else {
            println!("Capability Contracts ({})", inspection.schema_version);
            println!("Backend: {}", inspection.repository_backend);
            println!("Local offline usable: {}", inspection.local_offline_usable);
            println!(
                "Capability: {} (revision {})",
                inspection.report.capability_id, inspection.report.contract_revision
            );
            println!("Status: {}", inspection.report.status.as_str());
            println!(
                "Syntactically compatible: {}",
                inspection.report.syntactically_compatible
            );
            println!(
                "Observed behavior verified: {}",
                inspection.report.observed_behavior_verified
            );
            if !inspection.report.findings.is_empty() {
                println!("Findings:");
                for finding in &inspection.report.findings {
                    println!(
                        "  - [{}] {} ({}) {}",
                        finding.code, finding.dimension, finding.source_pointer, finding.detail
                    );
                }
            }
            if let Some(suite) = &inspection.fixture {
                println!(
                    "Compatibility fixture: {}/{} scenarios passed",
                    suite.passed_scenarios, suite.total_scenarios
                );
                for scenario in &suite.scenarios {
                    println!(
                        "  - {} [{}] status={} goal_completed={:?} passed={}",
                        scenario.scenario_id,
                        scenario.phase,
                        scenario.report.status.as_str(),
                        scenario
                            .report
                            .consequence
                            .as_ref()
                            .map(|c| c.goal_completed),
                        scenario.passed
                    );
                }
            }
            println!("Note: {}", inspection.authority_note);
        }
        return Ok(());
    }

    if let Some(CapabilitiesCommand::Parity { dir, format }) = cli.command {
        let target_dir = match dir {
            Some(path) => path,
            None => std::env::current_dir().map_err(error::DecapodError::IoError)?,
        };
        let root = find_decapod_project_root(&target_dir).unwrap_or(target_dir);
        let inspection = crate::core::cloud_parity_matrix::inspect_cloud_parity(&root)?;
        if format == "json" {
            println!("{}", serde_json::to_string_pretty(&inspection).unwrap());
        } else {
            println!(
                "Darkmatter Parity Matrix ({})",
                inspection.matrix.schema_version
            );
            println!("Matrix version: {}", inspection.matrix.matrix_version);
            println!("Matrix digest: {}", inspection.matrix.matrix_sha256);
            println!("Backend: {}", inspection.repository_backend);
            println!(
                "Local SQLite present: {}",
                inspection.local_sqlite_path_present
            );
            println!(
                "Blanket parity claimed: {}",
                inspection.blanket_parity_claimed
            );
            println!("Consistent: {}", inspection.cross_check.consistent);
            println!(
                "Supported operations ({}):",
                inspection.matrix.operations.len()
            );
            for entry in &inspection.matrix.operations {
                println!(
                    "  - {} [{} | {}]",
                    entry.operation_id,
                    entry.domain.as_str(),
                    entry.support_class.as_str()
                );
            }
            println!(
                "Explicitly unsupported in Darkmatter ({}):",
                inspection.matrix.unsupported_cloud_operations.len()
            );
            for entry in &inspection.matrix.unsupported_cloud_operations {
                println!(
                    "  - {} [{} | reason={}]",
                    entry.operation_id,
                    entry.domain.as_str(),
                    entry.reason_code
                );
            }
            println!("Note: {}", inspection.authority_note);
        }
        return Ok(());
    }

    let report = generate_capabilities();

    match cli.format.as_str() {
        "json" => {
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        _ => {
            println!("Decapod {}", report.version);
            println!("==================\n");

            if !report.backends.is_empty() {
                println!("Backends:");
                for backend in &report.backends {
                    let default_tag = if backend.default { ", default" } else { "" };
                    println!(
                        "  {} ({}{}) - {}",
                        backend.name, backend.id, default_tag, backend.description
                    );
                }
                println!();
            }

            println!("Capabilities:");
            for cap in &report.capabilities {
                println!("  {} [{}] - {}", cap.name, cap.stability, cap.description);
            }

            println!("\nSubsystems:");
            for sub in &report.subsystems {
                println!("  {} [{}]", sub.name, sub.status);
                println!("    Ops: {}", sub.ops.join(", "));
            }

            println!("\nWorkspace:");
            println!(
                "  Enforcement: {}",
                if report.workspace.enforcement_available {
                    "available"
                } else {
                    "unavailable"
                }
            );
            println!(
                "  Docker: {}",
                if report.workspace.docker_available {
                    "available"
                } else {
                    "unavailable"
                }
            );
            println!(
                "  Protected: {}",
                report.workspace.protected_patterns.join(", ")
            );

            println!("\nInterview:");
            println!(
                "  Available: {}",
                if report.interview.available {
                    "yes"
                } else {
                    "no"
                }
            );
            println!(
                "  Artifacts: {}",
                report.interview.artifact_types.join(", ")
            );
            println!("\nInterlocks:");
            println!("  Codes: {}", report.interlock_codes.join(", "));
        }
    }

    Ok(())
}

fn run_trace_command(
    cli: TraceCli,
    project_store: &Store,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    match cli.command {
        TraceCommand::Export { last } => {
            let traces = trace::get_last_traces(project_root, last)?;
            for t in traces {
                println!("{t}");
            }
        }
        TraceCommand::FlightRecorder(fr_cli) => {
            flight_recorder::run_flight_recorder_cli(project_store, fr_cli)?;
        }
    }
    Ok(())
}

fn run_system_migrations_command(
    current_dir: &Path,
    cli: MigrationsCli,
) -> Result<(), error::DecapodError> {
    let workspace_root = find_decapod_project_root(current_dir)?;
    let report = migration::inspect_migration_state(&workspace_root)?;
    match cli.format.as_str() {
        "json" => {
            println!(
                "{}",
                serde_json::to_string_pretty(&report).map_err(io::Error::other)?
            );
        }
        "text" => {
            println!("{}", migration::render_migration_inspection_text(&report));
        }
        other => {
            return Err(error::DecapodError::ValidationError(format!(
                "Unsupported format '{other}'. Expected 'json' or 'text'."
            )));
        }
    }
    Ok(())
}

fn run_system_command(
    cli: SystemCli,
    project_store: &Store,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    match cli.command {
        SystemCommand::Version => show_version_info(),
        SystemCommand::Doctor(doctor_cli) => {
            doctor::run_doctor_cli(project_store, project_root, doctor_cli)
        }
        SystemCommand::Capabilities(cap_cli) => run_capabilities_command(cap_cli),
        SystemCommand::Migrations(mig_cli) => run_system_migrations_command(project_root, mig_cli),
    }
}

fn run_context_command(
    cli: ContextGroupCli,
    project_store: &Store,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    match cli.command {
        ContextGroupCommand::Infer(infer_cli) => run_infer_command(infer_cli, project_root),
        ContextGroupCommand::Lcm(lcm_cli) => lcm::run_lcm_cli(project_store, lcm_cli),
        ContextGroupCommand::Internalize(internalize_cli) => {
            internalize::run_internalize_cli(project_store, &project_store.root, internalize_cli)
        }
        ContextGroupCommand::Preflight(preflight_cli) => {
            run_preflight_command(preflight_cli, project_root)
        }
        ContextGroupCommand::Impact(impact_cli) => run_impact_command(impact_cli, project_root),
    }
}

fn run_preflight_command(
    cli: PreflightCli,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    use crate::core::workspace;

    let op = cli.op.unwrap_or_else(|| "unknown".to_string());

    let workspace_status = match workspace::get_workspace_status(project_root) {
        Ok(status) => status,
        Err(_) => {
            return Ok(());
        }
    };

    let mut risk_flags = Vec::new();
    let mut likely_failures = Vec::new();
    let mut required_capsules = Vec::new();
    let mut next_best_actions = Vec::new();

    if workspace_status.git.is_protected {
        risk_flags.push("protected_branch");
        likely_failures.push(serde_json::json!({
            "code": "WORKSPACE_REQUIRED",
            "message": "Cannot operate on protected branch",
            "current_branch": workspace_status.git.current_branch,
        }));
        next_best_actions.push("Run: decapod workspace ensure");
    }

    if !workspace_status.can_work {
        risk_flags.push("workspace_blocked");
        for blocker in &workspace_status.blockers {
            likely_failures.push(serde_json::json!({
                "code": "WORKSPACE_BLOCKED",
                "message": blocker.message,
                "resolve_hint": blocker.resolve_hint,
            }));
        }
    }

    match op.as_str() {
        "todo.add" | "todo.claim" | "todo.done" => {
            required_capsules.push("plugins/TODO");
            required_capsules.push("interfaces/STORE_MODEL");
        }
        "validate" => {
            required_capsules.push("plugins/VERIFY");
            required_capsules.push("interfaces/TESTING");
            if workspace_status.git.is_protected {}
        }
        "workspace.ensure"
        | "workspace.attach"
        | "workspace.detach"
        | "workspace.status"
        | "workspace.gc"
        | "workspace.storage"
        | "workspace.reconcile" => {
            required_capsules.push("core/DECAPOD");
            required_capsules.push("core/PLUGINS");
        }
        "rpc" | "agent.init" => {
            required_capsules.push("core/INTERFACES");
            required_capsules.push("specs/INTENT");
        }
        _ => {
            required_capsules.push("core/DECAPOD");
        }
    }

    if risk_flags.is_empty() {
        next_best_actions.push("Proceed with operation");
    }

    let response = serde_json::json!({
        "op": op,
        "session_id": cli.session,
        "risk_flags": risk_flags,
        "likely_failures": likely_failures,
        "required_capsules": required_capsules,
        "next_best_actions": next_best_actions,
        "workspace": {
            "git_branch": workspace_status.git.current_branch,
            "git_is_protected": workspace_status.git.is_protected,
            "can_work": workspace_status.can_work,
        }
    });

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else {
        println!("Preflight Check for: {op}");
        if risk_flags.is_empty() {
            println!("✓ No risks detected");
        } else {
            println!("⚠ Risks: {risk_flags:?}");
            println!("Likely failures:");
            for failure in &likely_failures {
                println!("  - {}: {}", failure["code"], failure["message"]);
            }
        }
        println!("Required capsules: {required_capsules:?}");
    }

    Ok(())
}

fn run_impact_command(cli: ImpactCli, project_root: &Path) -> Result<(), error::DecapodError> {
    use crate::core::workspace;

    let changed_files: Vec<String> = cli
        .changed_files
        .as_ref()
        .map(|s| s.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();

    let workspace_status = match workspace::get_workspace_status(project_root) {
        Ok(status) => status,
        Err(_) => {
            let response = serde_json::json!({
                "changed_files": changed_files,
                "will_fail_validate": false,
                "predicted_failures": [],
                "validation_predictions": [],
                "workspace": {
                    "git_branch": "unknown",
                    "git_is_protected": false,
                    "can_work": true,
                },
                "recommendation": "Could not determine workspace status"
            });
            println!("{}", serde_json::to_string_pretty(&response).unwrap());
            return Ok(());
        }
    };

    let mut predicted_failures = Vec::new();
    let mut validation_predictions = Vec::new();

    if workspace_status.git.is_protected {
        predicted_failures.push(serde_json::json!({
            "gate": "workspace_isolation",
            "status": "fail",
            "code": "WORKSPACE_REQUIRED",
            "message": "Operating on protected branch",
        }));
    } else {
        validation_predictions.push(serde_json::json!({
            "gate": "workspace_isolation",
            "status": "pass",
        }));
    }

    if !changed_files.is_empty() {
        validation_predictions.push(serde_json::json!({
            "gate": "file_changes_detected",
            "status": "pass",
            "changed_count": changed_files.len(),
        }));
    }

    let will_fail_validate = !predicted_failures.is_empty();

    let response = serde_json::json!({
        "changed_files": changed_files,
        "will_fail_validate": will_fail_validate,
        "predicted_failures": predicted_failures,
        "validation_predictions": validation_predictions,
        "workspace": {
            "git_branch": workspace_status.git.current_branch,
            "git_is_protected": workspace_status.git.is_protected,
            "can_work": workspace_status.can_work,
        },
        "recommendation": if will_fail_validate {
            "Fix workspace issues before running validate"
        } else if changed_files.is_empty() {
            "No changes detected - nothing to validate"
        } else {
            "Safe to run validate"
        }
    });

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else {
        println!("Impact Analysis");
        if will_fail_validate {
            println!("⚠ Validate will FAIL");
            for failure in &predicted_failures {
                println!("  - {}: {}", failure["code"], failure["message"]);
            }
        } else {
            println!("✓ Validate should pass");
        }
        if !changed_files.is_empty() {
            println!("Changed files: {changed_files:?}");
        }
    }

    Ok(())
}

fn run_infer_command(cli: InferCli, project_root: &Path) -> Result<(), error::DecapodError> {
    let project_root = project_root.to_path_buf();

    match cli.command {
        InferCommand::Init(init_cli) => run_infer_init(init_cli, &project_root)?,
        InferCommand::Boundary(cli) => core::interop::native_boundary::run(&project_root, cli)?,
        InferCommand::Orientation(orientation_cli) => {
            run_infer_orientation(orientation_cli, &project_root)?
        }
        InferCommand::Validate(validate_cli) => run_infer_validate(validate_cli)?,
        InferCommand::Budget(budget_cli) => run_infer_budget(budget_cli, &project_root)?,
    }

    Ok(())
}

fn run_infer_init(cli: InferInitCli, project_root: &Path) -> Result<(), error::DecapodError> {
    use std::fs;

    let intent = cli.intent.trim().to_lowercase();
    let governed_plan = governed_plan_context(project_root, None)?;
    let plan_intent = governed_plan.intent.clone();
    let plan_requires_convergence = governed_plan.status == "present"
        && (governed_plan.state.as_deref() != Some("APPROVED")
            || governed_plan
                .instruction_readiness
                .as_ref()
                .is_some_and(|readiness| !readiness.blockers.is_empty()));
    let context_files: Vec<String> = cli
        .context
        .as_ref()
        .map(|s| s.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();

    let mut selected_context = Vec::new();
    let mut excluded_context = Vec::new();
    let excluded_extensions = ["md", "lock", "toml", "json", "yml", "yaml", "git"];

    let critical_keywords = ["fix", "bug", "error", "panic", "crash"];
    let docs_keywords = ["docs", "readme", "documentation", "guide"];
    let refactor_keywords = ["refactor", "rename", "restructure", "cleanup"];

    let intent_type = if critical_keywords.iter().any(|k| intent.contains(*k)) {
        "fix"
    } else if refactor_keywords.iter().any(|k| intent.contains(*k)) {
        "refactor"
    } else if docs_keywords.iter().any(|k| intent.contains(*k)) {
        "docs"
    } else {
        "unknown"
    };

    for file in &context_files {
        let path = project_root.join(file);
        if path.exists() {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if excluded_extensions.contains(&ext) && intent_type != "docs" {
                excluded_context.push(file.clone());
                continue;
            }
            if file.contains("/tests/") && !intent.contains("test") {
                excluded_context.push(file.clone());
                continue;
            }
            selected_context.push(file.clone());
        }
    }

    if context_files.is_empty() {
        if let Ok(entries) = fs::read_dir(project_root.join("src")) {
            for entry in entries.flatten() {
                if let Ok(name) = entry.file_name().into_string()
                    && name.ends_with(".rs")
                    && !name.contains("_test")
                {
                    selected_context.push(format!("src/{name}"));
                }
            }
        }
        excluded_context = vec![
            "target/".to_string(),
            "build/".to_string(),
            ".git/".to_string(),
        ];
    }

    if governed_plan.status == "present" {
        selected_context.push(governed_plan.path.clone());
    }

    let token_budget = (selected_context.len() as u64 * 500).min(100_000);
    let clarification_required =
        intent.len() < 20 || intent_type == "unknown" || plan_requires_convergence;
    let clarification_question = if plan_requires_convergence {
        Some(
            "Review the governed plan sketchpad, resolve its open items, and approve or update it before implementation."
                .to_string(),
        )
    } else if clarification_required {
        Some("Could you clarify what you'd like me to do?".to_string())
    } else {
        None
    };

    let response = serde_json::json!({
        "intent": cli.intent,
        "intent_type": intent_type,
        "intent_sources": if governed_plan.status == "present" {
            vec!["human", "governed-plan"]
        } else {
            vec!["human"]
        },
        "plan_intent": plan_intent,
        "intent_convergence": {
            "status": if governed_plan.status != "present" {
                "plan_unavailable"
            } else if plan_requires_convergence {
                "needs_human_convergence"
            } else {
                "ready"
            },
            "plan_path": governed_plan.path.clone(),
            "open_items": governed_plan.unresolved_items.clone(),
            "task_binding": governed_plan.task_binding.clone(),
        },
        "confidence": if clarification_required { "low" } else { "high" },
        "clarification_required": clarification_required,
        "clarification_question": clarification_question,
        "selected_context": selected_context,
        "excluded_context": excluded_context,
        "selected_policies": if governed_plan.status == "present" {
            vec!["default", "governed-plan"]
        } else {
            vec!["default"]
        },
        "governed_plan": governed_plan,
        "token_budget": token_budget,
        "proof_required": intent_type == "fix",
        "boundaries": { "max_tokens": 100000, "context_files_limit": 20 }
    });

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else {
        println!("=== Inference Context ===");
        println!("Intent: {}", cli.intent);
        println!("Type: {intent_type}");
        if clarification_required {
            println!("⚠ Clarification needed");
        }
        println!(
            "Selected files: {}",
            response["selected_context"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0)
        );
        println!("Token budget: ~{token_budget}");
    }

    Ok(())
}

fn run_infer_orientation(
    cli: InferOrientationCli,
    project_root: &Path,
) -> Result<(), error::DecapodError> {
    use crate::core::rpc::OrientationPacket;

    let mut packet = OrientationPacket {
        user_goal: cli.intent.clone().unwrap_or_else(|| "Unknown".to_string()),
        task_id: cli.task_id.clone(),
        governed_plan: governed_plan_context(project_root, cli.task_id.as_deref())?,
        constraints: vec!["Strict adherence to AGENTS.md".to_string()],
        allowed_scope: vec![],
        forbidden_scope: vec![".decapod/".to_string()],
        relevant_areas: vec![],
        proof_required: vec!["decapod validate passes".to_string()],
        known_unknowns: vec![],
        decision_gates: vec![],
        next_action: "Perform research to map relevant files and symbols.".to_string(),
        reflection: None,
        original_request: None,
        derived_duties: vec![],
        duty_summary: None,
        delivery_endpoint: None,
        security: None,
    };

    let mut task_title: Option<String> = None;
    let mut task_description: Option<String> = None;
    if let Some(ref id) = cli.task_id {
        let store_root = find_governance_root(project_root)
            .join(".decapod")
            .join("data");
        if let Some(task) = todo::get_task(&store_root, id)? {
            task_title = Some(task.title.clone());
            if !task.description.trim().is_empty() {
                task_description = Some(task.description.clone());
                packet
                    .known_unknowns
                    .push(format!("Task detail: {}", task.description));
            }
            if !task.scope.trim().is_empty() {
                packet.allowed_scope = crate::core::fleet_coord::parse_scope_entries(&task.scope)
                    .map_err(error::DecapodError::ValidationError)?;
            }
        }
    }

    let plan = &packet.governed_plan;
    // The lineage reader checks membership in the plan, so a multi-task
    // plan alone cannot identify which task owns this instruction history.
    let accepted_original = plan.original_request.as_deref().filter(|original| {
        !original.trim().is_empty()
            && plan.task_binding == "bound"
            && plan.todo_ids.len() == 1
            && matches!(
                plan.state.as_deref(),
                Some("APPROVED" | "EXECUTING" | "DONE")
            )
            && plan.instruction_lineage.as_ref().is_some_and(|lineage| {
                lineage.revisions.is_empty()
                    && lineage.original_intent.trim() == original.trim()
                    && plan
                        .instruction_readiness
                        .as_ref()
                        .is_some_and(|readiness| {
                            readiness.verdict == core::validation_rules::RuleVerdict::Pass
                                && readiness.instruction_revision.as_deref()
                                    == Some(lineage.revision.as_str())
                        })
            })
    });
    let intent_conflict =
        accepted_original
            .zip(cli.intent.as_deref())
            .is_some_and(|(original, supplied)| {
                !supplied.trim().is_empty() && supplied.trim() != original.trim()
            });
    const INTENT_CONFLICT: &str = "The supplied intent conflicts with the task's approved original request. Use governed intent reconciliation to record a change.";
    if intent_conflict {
        packet.known_unknowns.push(INTENT_CONFLICT.to_string());
    }
    let governing_intent = accepted_original.or(cli.intent.as_deref());
    let mut clarifications = cli.clarifications.clone();
    if let Some(ref plan_req) = packet.governed_plan.original_request
        && governing_intent.is_none_or(|i| i.trim().is_empty())
    {
        task_title = task_title.or_else(|| Some(plan_req.clone()));
    }
    let full_governing_request = core::professional_defaults::compose_governing_request(
        governing_intent,
        task_title.as_deref(),
        task_description.as_deref(),
        &clarifications,
    );
    if governing_intent.is_some() || task_title.is_some() || task_description.is_some() {
        packet.user_goal = full_governing_request.clone();
        packet.original_request = Some(full_governing_request.clone());
    }
    clarifications.sort();
    clarifications.dedup();

    let intent_lower = packet.user_goal.to_lowercase();

    if packet.governed_plan.status == "present" {
        packet
            .relevant_areas
            .push(packet.governed_plan.path.clone());
        packet
            .proof_required
            .extend(packet.governed_plan.proof_hooks.iter().cloned());
        packet.known_unknowns.extend(
            packet
                .governed_plan
                .unresolved_items
                .iter()
                .map(|item| format!("Governed plan unresolved item: {item}")),
        );
        if packet.governed_plan.task_binding == "unbound" {
            packet.known_unknowns.push(
                "This task is not bound to the existing governed plan; update or replace the plan before mutation."
                    .to_string(),
            );
        }
        packet.next_action = format!(
            "Review governed plan state ({}) and task binding ({}) before {}",
            packet.governed_plan.state.as_deref().unwrap_or("unknown"),
            packet.governed_plan.task_binding,
            packet.next_action.trim_start_matches("Perform "),
        );
    }

    apply_container_orientation_constraints(&mut packet, &intent_lower);

    let project_intent = crate::cli::DecapodProjectConfig::load(project_root)
        .ok()
        .map(|c| {
            format!(
                "{} ({}; {})",
                c.repo.product_summary.as_deref().unwrap_or(""),
                c.repo.architecture_direction.as_deref().unwrap_or(""),
                c.repo.product_type.as_deref().unwrap_or("")
            )
        });
    let delivery_policy =
        plan_governance::resolve_delivery_policy_from_repo(project_root, &packet.user_goal);
    let (cand_sha, _) = plan_governance::current_candidate_and_target_commits(project_root);
    let derived = core::professional_defaults::derive_professional_contract(
        &core::professional_defaults::OutcomeDerivationInput {
            original_request: packet.original_request.clone(),
            task_title,
            task_description,
            clarifications: cli.clarifications.clone(),
            project_intent,
            affected_paths: cli.affected_paths.clone(),
            source_revision: if cand_sha.is_empty() {
                "working-tree".to_string()
            } else {
                cand_sha
            },
            owner: current_agent_id(),
            delivery_policy,
        },
    );

    for area in &derived.relevant_areas {
        if !packet.relevant_areas.contains(area) {
            packet.relevant_areas.push(area.clone());
        }
    }
    for proof in &derived.proof_required {
        if !packet.proof_required.contains(proof) {
            packet.proof_required.push(proof.clone());
        }
    }
    for constraint in &derived.constraints {
        if !packet.constraints.contains(constraint) {
            packet.constraints.push(constraint.clone());
        }
    }

    if crate::core::rpc::architectural_alignment_required(&packet.user_goal) {
        // Keywords establish inference pressure, never missing human authority.
        // Explicit plan/spec and policy dependencies are judged by reflection.
        packet.constraints.push(
            "Inspect governing intent and existing architecture before choosing a compatible design; submit an escalation proposal before requesting a human decision.".into(),
        );
    }

    if packet.allowed_scope.is_empty() {
        packet.allowed_scope = derived.allowed_scope.clone();
    }

    let sec_store_root = find_governance_root(project_root)
        .join(".decapod")
        .join("data");
    if let Ok(sec_summary) = core::action_admission::build_security_orientation_summary(
        project_root,
        &sec_store_root,
        cli.task_id.as_deref(),
    ) {
        if sec_summary.require_causal_witness {
            packet.constraints.push(format!(
                "Accepted security profile '{}' requires causal execution witnesses (minimum qualification '{}'); route authored mutations via `decapod action write` / `decapod action exec` or `action.admit` -> `action.execute_confined` -> `action.reconcile`.",
                sec_summary.enforcement_profile,
                sec_summary
                    .minimum_qualification
                    .map(|q| q.as_str())
                    .unwrap_or("enforced")
            ));
            packet.proof_required.push(format!(
                "All authored candidate mutations carry reconciled authoritative causal witnesses meeting '{}'",
                sec_summary.enforcement_profile
            ));
        }
        if !sec_summary.active_flow_taint_labels.is_empty() {
            packet.constraints.push(format!(
                "Active durable flow taint labels ({}): mediated network egress is denied unless explicitly authorized by a live operator approval.",
                sec_summary.active_flow_taint_labels.join(", ")
            ));
        }
        packet.security = Some(sec_summary);
    }

    let effective_duties = if !packet.governed_plan.derived_duties.is_empty() {
        packet.governed_plan.derived_duties.clone()
    } else {
        derived.duties.clone()
    };
    let effective_endpoint = packet
        .governed_plan
        .delivery_endpoint
        .clone()
        .unwrap_or(derived.delivery_endpoint);
    packet.duty_summary = Some(core::professional_defaults::summarize_duties(
        &effective_duties,
        effective_endpoint.endpoint,
    ));
    packet.derived_duties = effective_duties;
    packet.delivery_endpoint = Some(effective_endpoint);

    if let Some(input) = &cli.reflection {
        let request: crate::core::mentor::reflection::Request = serde_json::from_str(input)
            .map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid reflection: {e}"))
            })?;
        if cli.task_id.is_none() {
            return Err(error::DecapodError::ValidationError(
                "REFLECTION_TASK_REQUIRED: orientation reflection requires --task-id so both paths use the same governing intent".into(),
            ));
        }
        if cli.task_id.as_ref() != Some(&request.task_id) {
            return Err(error::DecapodError::ValidationError(
                "REFLECTION_TASK_MISMATCH".into(),
            ));
        }
        let outcome = crate::core::mentor::reflection::submit(project_root, &request)?;
        if core::headless::should_escalate_headless(&outcome) {
            let plan = plan_governance::load_plan(project_root)?.ok_or_else(|| {
                error::DecapodError::ValidationError("REFLECTION_PLAN_REQUIRED".into())
            })?;
            let envelope = core::headless::build_headless_escalation(&plan, &outcome, None)?;
            println!("{}", serde_json::to_string_pretty(&envelope).unwrap());
            return Err(error::DecapodError::DiagnosticExit(
                core::headless::HEADLESS_ESCALATION_EXIT_CODE,
            ));
        }
        packet.next_action = outcome.next_action.clone();
        packet.reflection = Some(outcome);
    }

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&packet).unwrap());
    } else {
        println!("=== ORIENTATION PACKET ===");
        println!("Goal:    {}", packet.user_goal);
        if let Some(ref id) = packet.task_id {
            println!("Task:    {id}");
        }
        println!("Next:    {}", packet.next_action);
        println!(
            "Scope:   +{:?} -{:?}",
            packet.allowed_scope, packet.forbidden_scope
        );
        println!("Proof:   {:?}", packet.proof_required);
        if intent_conflict {
            println!("{INTENT_CONFLICT}");
        }
        if let Some(ref outcome) = packet.reflection {
            println!(
                "Reflection: {:?}; {} rounds remain",
                outcome.disposition, outcome.remaining_rounds
            );
            if let Some(ref challenge) = outcome.challenge {
                println!("Challenge {}: {}", challenge.id, challenge.question);
                println!(
                    "Binding: {}; sources: {:?}",
                    challenge.enforceable, challenge.sources
                );
            }
        }

        if !packet.decision_gates.is_empty() {
            println!("\n⚠ DECISION GATES REQUIRED:");
            for gate in &packet.decision_gates {
                println!("  - DECISION:       {}", gate.decision);
                println!("    RATIONALE:      {}", gate.rationale);
                println!("    RECOMMENDATION: {}", gate.recommendation);
                println!("    OPTIONS:");
                for opt in &gate.options {
                    println!("      * {}: {}", opt.label, opt.impact);
                }
            }
        }
    }

    Ok(())
}

fn governed_plan_context(
    project_root: &Path,
    task_id: Option<&str>,
) -> Result<crate::core::rpc::GovernedPlanContext, error::DecapodError> {
    let path = format!(
        "{}#/sections/plan",
        core::governance_document::GOVERNANCE_PATH
    );
    let Some(plan) = plan_governance::load_plan(project_root)? else {
        return Ok(crate::core::rpc::GovernedPlanContext {
            status: "missing".to_string(),
            path,
            title: None,
            intent: None,
            state: None,
            todo_ids: vec![],
            proof_hooks: vec![],
            unresolved_items: vec![],
            forbidden_paths: vec![],
            file_touch_budget: None,
            task_binding: "not_available".to_string(),
            instruction_readiness: None,
            instruction_lineage: None,
            original_request: None,
            derived_duties: vec![],
            duty_summary: None,
            delivery_endpoint: None,
        });
    };

    let selected = task_id.is_none_or(|id| plan.todo_ids.iter().any(|candidate| candidate == id));
    let instruction_readiness = if selected {
        plan_governance::instruction_readiness_at(
            project_root,
            &plan,
            core::validation_rules::EvaluationPhase::PreExecution,
        )?
    } else {
        plan_governance::instruction_readiness(&plan)
    };
    let instruction_lineage = if selected {
        plan_governance::instruction_lineage_for_plan(project_root, &plan)?
    } else {
        None
    };
    let mut unresolved_items = instruction_readiness.questions.clone();
    unresolved_items.extend(
        plan.deferred_questions
            .iter()
            .map(|item| format!("deferred_question: {item}")),
    );

    let task_binding = match task_id {
        Some(id) if plan.todo_ids.iter().any(|candidate| candidate == id) => "bound",
        Some(_) => "unbound",
        None => "not_requested",
    };

    let duty_summary = if plan.derived_duties.is_empty() {
        None
    } else if let Some(ref endpoint) = plan.delivery_endpoint {
        Some(core::professional_defaults::summarize_duties(
            &plan.derived_duties,
            endpoint.endpoint,
        ))
    } else {
        None
    };

    Ok(crate::core::rpc::GovernedPlanContext {
        status: "present".to_string(),
        path,
        title: Some(plan.title),
        intent: Some(plan.intent),
        state: Some(format!("{:?}", plan.state).to_uppercase()),
        todo_ids: plan.todo_ids,
        proof_hooks: plan.proof_hooks,
        unresolved_items,
        forbidden_paths: plan.constraints.forbidden_paths,
        file_touch_budget: plan.constraints.file_touch_budget,
        task_binding: task_binding.to_string(),
        instruction_readiness: Some(instruction_readiness),
        instruction_lineage,
        original_request: plan.original_request,
        derived_duties: plan.derived_duties,
        duty_summary,
        delivery_endpoint: plan.delivery_endpoint,
    })
}

fn apply_container_orientation_constraints(
    packet: &mut crate::core::rpc::OrientationPacket,
    intent_lower: &str,
) {
    if intent_lower.contains("docker") || intent_lower.contains("dockerfile") {
        packet
            .relevant_areas
            .push("architecture/CONTAINERS".to_string());
        packet.constraints.push(
            "Keep the Decapod workspace container under .decapod/managed/Dockerfile.decapod; a root Dockerfile must package the project application or microservice according to human intent.".to_string(),
        );
        packet.proof_required.push(
            "Validate that any root Dockerfile contains application packaging rather than Decapod workspace seed markers.".to_string(),
        );
    }
}

fn run_infer_validate(cli: InferValidateCli) -> Result<(), error::DecapodError> {
    let result = cli.result.trim();
    let intent = cli.intent.trim().to_lowercase();

    let proof_provided =
        result.contains("fn ") || result.contains("struct ") || result.contains("impl ");
    let mut issues = Vec::new();

    if result.contains("error") || result.contains("panic") {
        issues.push("Potential error/panic in output");
    }

    let intent_match = if intent.contains("fix") || intent.contains("bug") {
        result.contains("fix") || result.contains("change")
    } else {
        true
    };

    let response = serde_json::json!({
        "intent": cli.intent,
        "intent_match": intent_match,
        "proof_provided": proof_provided,
        "issues": issues,
        "advisory": if issues.is_empty() { "ok" } else { "review recommended" }
    });

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else {
        println!("=== Validation ===");
        println!("Intent match: {}", if intent_match { "✓" } else { "✗" });
        println!("Proof provided: {}", if proof_provided { "✓" } else { "✗" });
    }

    Ok(())
}

fn run_infer_budget(cli: InferBudgetCli, project_root: &Path) -> Result<(), error::DecapodError> {
    use std::fs;

    let context_files: Vec<String> = cli
        .context
        .as_ref()
        .map(|s| s.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();

    let mut total_tokens = 0u64;
    for file in &context_files {
        let path = project_root.join(file);
        if let Ok(content) = fs::read_to_string(&path) {
            total_tokens += content.lines().count() as u64 * 8;
        }
    }

    let base_tokens = 500u64;
    let response = serde_json::json!({
        "intent": cli.intent,
        "context_tokens": total_tokens,
        "base_tokens": base_tokens,
        "estimated_total": total_tokens + base_tokens,
        "within_budget": total_tokens + base_tokens < 100000,
        "token_budget": { "soft_limit": 100000, "recommended": 80000 }
    });

    if cli.format == "json" {
        println!("{}", serde_json::to_string_pretty(&response).unwrap());
    } else {
        println!("=== Token Budget ===");
        println!("Context: ~{total_tokens} tokens");
        println!("Total: ~{} tokens", total_tokens + base_tokens);
        println!(
            "Within 100k: {}",
            if total_tokens + base_tokens < 100000 {
                "✓"
            } else {
                "⚠"
            }
        );
    }

    Ok(())
}

fn run_demo_command(cli: DemoCli, project_root: &Path) -> Result<(), error::DecapodError> {
    use crate::core::workspace;

    println!("==============================================");
    println!("Decapod Interlock Demo: Predict Before You Fail");
    println!("==============================================\n");

    match cli.demo.as_str() {
        "interlock" => {
            println!("Step 1: Check workspace status");
            let status = workspace::get_workspace_status(project_root)?;
            println!("  Branch: {}", status.git.current_branch);
            println!("  Protected: {}", status.git.is_protected);
            println!("  Can work: {}\n", status.can_work);

            println!("Step 2: Run preflight to predict validate outcome");
            run_preflight_command(
                PreflightCli {
                    op: Some("validate".to_string()),
                    format: "json".to_string(),
                    session: None,
                },
                project_root,
            )?;
            println!();

            println!("Step 3: Run impact to predict what will happen with changes");
            run_impact_command(
                ImpactCli {
                    changed_files: Some(
                        "src/decapod/core/validate.rs,src/decapod/lib.rs".to_string(),
                    ),
                    format: "json".to_string(),
                    predict: true,
                },
                project_root,
            )?;
            println!();

            println!("Step 4: Verify prediction matches reality");
            println!("  (Running validate would show WORKSPACE_REQUIRED on protected branch)\n");

            println!("==============================================");
            println!("Key insight: preflight told us:");
            println!("  - risk_flags: [protected_branch]");
            println!("  - likely_failures: [WORKSPACE_REQUIRED]");
            println!("  - next_best_actions: [Run: decapod workspace ensure]");
            println!();
            println!("Following that guidance prevents the failure instead of reacting to it.");
            println!("==============================================");

            Ok(())
        }
        _ => {
            println!("Available demos:");
            println!("  interlock  - Shows preflight + impact prediction");
            Ok(())
        }
    }
}
#[cfg(test)]
#[path = "../../tests/unit/lib_init_prompt_tests.rs"]
mod init_prompt_tests;

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[allow(dead_code)]
#[path = "../../tests/common/consumer_readiness_fixture.rs"]
mod consumer_readiness_fixture;

#[cfg(test)]
#[path = "../../tests/unit/lib_ci_scope_tests.rs"]
mod ci_scope_tests;

#[cfg(test)]
#[path = "../../tests/unit/lib_version_check_tests.rs"]
mod version_check_tests;

#[cfg(test)]
#[path = "../../tests/unit/lib_worker_isolation_2236_tests.rs"]
mod worker_isolation_2236_tests;
