use crate::core::error;
use crate::core::events;
use crate::core::store::{Store, StoreKind};
use crate::plugins::policy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Output};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalCapability {
    VcsRead,
    VcsWrite,
    ProofExec,
    RepositoryProofExec,
    VerificationExec,
    SystemInspect,
    PreflightProbe,
    PreflightRead,
    PreflightRetry,
}

impl ExternalCapability {
    fn as_str(self) -> &'static str {
        match self {
            ExternalCapability::VcsRead => "vcs_read",
            ExternalCapability::VcsWrite => "vcs_write",
            ExternalCapability::ProofExec => "proof_exec",
            ExternalCapability::RepositoryProofExec => "repository_proof_exec",
            ExternalCapability::VerificationExec => "verification_exec",
            ExternalCapability::SystemInspect => "system_inspect",
            ExternalCapability::PreflightProbe => "preflight_probe",
            ExternalCapability::PreflightRead => "preflight_read",
            ExternalCapability::PreflightRetry => "preflight_retry",
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ExternalActionRule {
    capability: String,
    allowed_bins: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ExternalActionConfig {
    rules: Vec<ExternalActionRule>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ExternalActionEvent {
    ts: String,
    event_id: String,
    capability: String,
    scope: String,
    command: String,
    args: Vec<String>,
    cwd: String,
    status: String,
    exit_code: Option<i32>,
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

fn default_config() -> ExternalActionConfig {
    ExternalActionConfig {
        rules: vec![
            ExternalActionRule {
                capability: "vcs_read".to_string(),
                allowed_bins: vec!["git".to_string()],
            },
            ExternalActionRule {
                capability: "vcs_write".to_string(),
                allowed_bins: vec!["git".to_string()],
            },
            ExternalActionRule {
                capability: "proof_exec".to_string(),
                allowed_bins: vec![
                    "cargo".to_string(),
                    "decapod".to_string(),
                    "git".to_string(),
                    "bash".to_string(),
                    "sh".to_string(),
                ],
            },
            ExternalActionRule {
                capability: "verification_exec".to_string(),
                allowed_bins: vec!["decapod".to_string()],
            },
            ExternalActionRule {
                capability: "system_inspect".to_string(),
                allowed_bins: vec!["lsof".to_string()],
            },
        ],
    }
}

fn maybe_load_config(store_root: &Path) -> ExternalActionConfig {
    let repo_root = store_root.parent().and_then(|p| p.parent());
    let Some(repo_root) = repo_root else {
        return default_config();
    };
    let path = repo_root.join(".decapod").join("EXTERNAL_ACTIONS.json");
    if !path.exists() {
        return default_config();
    }
    let Ok(content) = std::fs::read_to_string(path) else {
        return default_config();
    };
    serde_json::from_str(&content).unwrap_or_else(|_| default_config())
}

fn allowed_for_capability(
    config: &ExternalActionConfig,
    capability: ExternalCapability,
) -> Vec<String> {
    config
        .rules
        .iter()
        .find(|r| r.capability == capability.as_str())
        .map(|r| r.allowed_bins.clone())
        .unwrap_or_default()
}

fn command_bin(command: &str) -> String {
    Path::new(command)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| command.to_string())
}

fn require_external_approval(
    store_root: &Path,
    capability: ExternalCapability,
    scope: &str,
) -> Result<(), error::DecapodError> {
    // Only write-like external capabilities require approval.
    if capability != ExternalCapability::VcsWrite {
        return Ok(());
    }
    // Scoped low-risk internal reconciliation path.
    if scope == "todo.handoff.reconcile" {
        return Ok(());
    }
    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.to_path_buf(),
    };
    let approval_scope = format!("external:{}:{}", capability.as_str(), scope);
    let risk = policy::RiskLevel::HIGH;
    let requires_human = policy::human_in_loop_required(&store, &approval_scope, risk, true);
    if !requires_human {
        return Ok(());
    }
    policy::initialize_policy_db(store_root)?;
    if !policy::check_approval(&store, &approval_scope, Some(&approval_scope), "global")? {
        return Err(error::DecapodError::ValidationError(format!(
            "External action denied: capability '{}' scope '{}' requires approval. Run `decapod govern policy eval --command '{}' --path '{}'` to get the approval command.",
            capability.as_str(),
            scope,
            approval_scope,
            approval_scope
        )));
    }
    Ok(())
}

fn log_event(store_root: &Path, event: &ExternalActionEvent) -> Result<(), error::DecapodError> {
    events::append(
        store_root,
        events::EXTERNAL_ACTIONS,
        &serde_json::to_value(event)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
    )?;
    Ok(())
}

/// Check the existing external-action policy before a separately bounded runner
/// starts an already reviewed invocation. This does not execute, grant approval,
/// change configuration, or accept arbitrary imported command definitions.
pub fn authorize(
    store_root: &Path,
    capability: ExternalCapability,
    scope: &str,
    command: &str,
) -> Result<(), error::DecapodError> {
    if capability == ExternalCapability::RepositoryProofExec {
        return Err(error::DecapodError::ValidationError(
            "Repository proof requires a sealed, exact validated invocation".into(),
        ));
    }
    if matches!(
        capability,
        ExternalCapability::PreflightProbe
            | ExternalCapability::PreflightRead
            | ExternalCapability::PreflightRetry
    ) {
        return Err(error::DecapodError::ValidationError(
            "Preflight operations require the sealed argument-aware authorization path".into(),
        ));
    }
    authorize_checked(store_root, capability, scope, command)
}

/// A repository proof can use its reviewed installed program without broadening
/// the generic ProofExec default. Only the validating repository host can mint
/// this seal. Authored allowlists remain authoritative: every explicit legacy
/// proof_exec or repository_proof_exec rule must allow the actual binary.
pub fn authorize_repository_proof(
    store_root: &Path,
    invocation: &crate::core::native_proof::Invocation,
    seal: &crate::core::validation_runtime::repository_host::AuthorizedRepositoryProof,
) -> Result<(), error::DecapodError> {
    seal.verify(invocation).map_err(|error| {
        error::DecapodError::ValidationError(format!("REPOSITORY_PROOF_REJECTED: {error}"))
    })?;
    repository_proof_policy(store_root, &invocation.program.to_string_lossy())
}

fn repository_proof_policy(store_root: &Path, command: &str) -> Result<(), error::DecapodError> {
    use std::io::Read;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct AuthoredRule {
        capability: String,
        allowed_bins: Vec<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct AuthoredConfig {
        rules: Vec<AuthoredRule>,
    }
    let denied = |detail: &str| {
        error::DecapodError::ValidationError(format!(
            "REPOSITORY_PROOF_POLICY_DENIED: {detail}; preserve the authored external-action policy"
        ))
    };
    let root = store_root
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| denied("invalid policy store location"))?;
    let path = root.join(".decapod/EXTERNAL_ACTIONS.json");
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(denied("authored policy is unreadable")),
    };
    const MAX_POLICY_BYTES: u64 = 1024 * 1024;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > MAX_POLICY_BYTES
    {
        return Err(denied("authored policy is not a bounded regular file"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut bytes = Vec::new();
    options
        .open(&path)
        .map_err(|_| denied("authored policy cannot be opened"))?
        .take(MAX_POLICY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| denied("authored policy cannot be read"))?;
    if bytes.len() as u64 > MAX_POLICY_BYTES {
        return Err(denied("authored policy exceeded its byte limit"));
    }
    let config: AuthoredConfig =
        serde_json::from_slice(&bytes).map_err(|_| denied("authored policy is malformed"))?;
    let bin = command_bin(command);
    let mut proof_rule_present = false;
    for rule in &config.rules {
        if matches!(
            rule.capability.as_str(),
            "proof_exec" | "repository_proof_exec"
        ) {
            proof_rule_present = true;
            if !rule.allowed_bins.iter().any(|allowed| allowed == &bin) {
                return Err(denied(&format!(
                    "{} does not allow binary {bin}",
                    rule.capability
                )));
            }
        }
    }
    if !proof_rule_present {
        return Err(denied(
            "authored policy does not grant repository proof execution",
        ));
    }
    Ok(())
}

fn authorize_checked(
    store_root: &Path,
    capability: ExternalCapability,
    scope: &str,
    command: &str,
) -> Result<(), error::DecapodError> {
    authorize_binary(store_root, capability, command)?;
    require_external_approval(store_root, capability, scope)
}

fn authorize_binary(
    store_root: &Path,
    capability: ExternalCapability,
    command: &str,
) -> Result<(), error::DecapodError> {
    let config = maybe_load_config(store_root);
    let allowed_bins = allowed_for_capability(&config, capability);
    let bin = command_bin(command);
    let explicitly_configured = config
        .rules
        .iter()
        .any(|r| r.capability == capability.as_str());
    let sealed_default = !explicitly_configured
        && matches!(
            capability,
            ExternalCapability::PreflightProbe
                | ExternalCapability::PreflightRead
                | ExternalCapability::PreflightRetry
        );
    // Nix's makeWrapper executes bin/.decapod-wrapped. Permit exactly the
    // running Decapod executable for self-verification, irrespective of its
    // installed filename. Canonical identity prevents a similarly named
    // arbitrary executable from receiving this exception (#1582).
    let is_self_verification = capability == ExternalCapability::VerificationExec
        && Path::new(command).is_absolute()
        && std::env::current_exe()
            .ok()
            .and_then(|exe| std::fs::canonicalize(exe).ok())
            .zip(std::fs::canonicalize(command).ok())
            .is_some_and(|(current, requested)| current == requested);
    let is_allowed =
        sealed_default || allowed_bins.iter().any(|b| b == &bin) || is_self_verification;
    if !is_allowed {
        return Err(error::DecapodError::ValidationError(format!(
            "External action denied: capability '{}' does not allow binary '{}'",
            capability.as_str(),
            bin
        )));
    }

    Ok(())
}

/// Configured validation owns its exact workspace-branch submission. Only the
/// publisher can mint this seal, after source, target, tags and ancestry checks.
/// Keep the existing write executable policy; no operator approval receipt is
/// needed for this bounded validation step. Generic writes retain their policy.
pub fn authorize_workspace_branch_push(
    store_root: &Path,
    program: &Path,
    _request: &crate::core::snapshot_provider::snapshot::AuthorizedWorkspaceBranchPush,
) -> Result<(), error::DecapodError> {
    if !program.is_absolute() || program.file_name().and_then(|p| p.to_str()) != Some("git") {
        return Err(error::DecapodError::ValidationError(
            "WORKSPACE_PUSH_REJECTED: installed absolute Git required".into(),
        ));
    }
    authorize_binary(
        store_root,
        ExternalCapability::VcsWrite,
        &program.to_string_lossy(),
    )
}

/// Authorize only a fixed read-only installed-tool probe. This cannot execute
/// commands, install tools, evaluate shell text, or authorize provider writes.
/// Generic `authorize`/`execute` reject this capability; the typed caller still
/// owns the bounded process and installed-file identity checks.
pub fn authorize_preflight_probe(
    store_root: &Path,
    program: &Path,
    arguments: &[&str],
) -> Result<(), error::DecapodError> {
    let name = program.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let versioned = |prefix: &str| {
        name == prefix
            || name
                .strip_prefix(&format!("{prefix}-"))
                .is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                })
    };
    let compiler = [
        "cc",
        "gcc",
        "clang",
        "x86_64-linux-gnu-gcc",
        "aarch64-linux-gnu-gcc",
    ]
    .iter()
    .any(|prefix| versioned(prefix));
    let allowed = program.is_absolute()
        && ((name == "rustc"
            && matches!(
                arguments,
                ["--version", "--verbose"] | ["--print", "sysroot"]
            ))
            || (name == "cargo" && arguments == ["--version", "--verbose"])
            || (compiler && arguments == ["--version"])
            || (name == "xcode-select" && arguments == ["--print-path"])
            || (name == "xcrun"
                && matches!(
                    arguments,
                    ["--find", "metal" | "metallib"]
                        | ["--sdk", "macosx" | "iphoneos", "--show-sdk-path"]
                )));
    if !allowed {
        return Err(error::DecapodError::ValidationError(
            "PREFLIGHT_PROBE_REJECTED: unsupported executable or probe arguments".into(),
        ));
    }
    authorize_checked(
        store_root,
        ExternalCapability::PreflightProbe,
        "readiness.toolchain",
        &program.to_string_lossy(),
    )
}

/// Only the public-site reader may mint this route seal. Its bounded HTTP
/// engine validates each artifact redirect before following it. No auth token,
/// arbitrary URL, POST, cookie jar or shell command is accepted here.
pub fn authorize_public_buildkite_read(
    store_root: &Path,
    program: &Path,
    request: &crate::core::snapshot_provider::public_buildkite::AuthorizedPublicRead,
) -> Result<(), error::DecapodError> {
    if !program.is_absolute()
        || program.file_name().and_then(|p| p.to_str()) != Some("curl")
        || request.method() != "GET"
        || !request.url().starts_with("https://buildkite.com/")
        || request.max_https_redirects() > 3
    {
        return Err(error::DecapodError::ValidationError(
            "PREFLIGHT_READ_REJECTED".into(),
        ));
    }
    authorize_checked(
        store_root,
        ExternalCapability::PreflightRead,
        request.scope(),
        &program.to_string_lossy(),
    )
}

/// Authorize the explicit zero-redirect anonymous GitHub JSON reader. Protected
/// raw logs require a supported authenticated host; this route never upgrades
/// to an official CLI or follows an unvalidated storage redirect.
pub fn authorize_public_github_json_read(
    store_root: &Path,
    program: &Path,
    request: &crate::core::snapshot_provider::read_authorization::AuthorizedProviderRead,
) -> Result<(), error::DecapodError> {
    if !program.is_absolute()
        || program.file_name().and_then(|p| p.to_str()) != Some("curl")
        || request.method() != "GET"
        || !request
            .initial_url()
            .starts_with("https://api.github.com/repos/")
        || request
            .initial_url()
            .split('?')
            .next()
            .is_some_and(|p| p.ends_with("/logs") || p.ends_with("/zip"))
    {
        return Err(error::DecapodError::ValidationError(
            "PREFLIGHT_READ_REJECTED".into(),
        ));
    }
    authorize_checked(
        store_root,
        ExternalCapability::PreflightRead,
        request.scope(),
        &program.to_string_lossy(),
    )
}

/// Authorize only a sealed fixed GET through an already configured official gh.
/// The seal checks exact argv, repository, endpoint and archive-size bounds.
/// gh owns authenticated redirects; this does not grant arbitrary URLs, methods,
/// login, token access, or permission to change persistent authentication.
pub fn authorize_official_github_read(
    store_root: &Path,
    program: &Path,
    request: &crate::core::snapshot_provider::read_authorization::AuthorizedProviderRead,
) -> Result<(), error::DecapodError> {
    use crate::core::snapshot_provider::read_authorization::ProviderReadKind;
    if !program.is_absolute()
        || program.file_name().and_then(|p| p.to_str()) != Some("gh")
        || request.method() != "GET"
        || !request
            .initial_url()
            .starts_with("https://api.github.com/repos/")
        || !matches!(
            request.kind(),
            ProviderReadKind::GithubObjects
                | ProviderReadKind::GithubInstructionComment
                | ProviderReadKind::GithubArtifactMetadata
                | ProviderReadKind::GithubArtifactZip
                | ProviderReadKind::GithubCommitChecks
                | ProviderReadKind::GithubRuns
                | ProviderReadKind::GithubJobs
                | ProviderReadKind::GithubJobLog
        )
    {
        return Err(error::DecapodError::ValidationError(
            "PREFLIGHT_READ_REJECTED".into(),
        ));
    }
    authorize_checked(
        store_root,
        ExternalCapability::PreflightRead,
        request.scope(),
        &program.to_string_lossy(),
    )
}

/// Authorize only a sealed bounded GitHub Actions workflow rerun through an
/// already configured installed official `gh` CLI when a terminal attempt failed
/// exclusively due to unacquired hosted-runner capacity cancellations.
/// Generic `authorize`/`execute` reject `PreflightRetry`; this never grants
/// arbitrary POST endpoints, cancels, or credential extraction.
pub fn authorize_github_workflow_rerun(
    store_root: &Path,
    program: &Path,
    request: &crate::core::snapshot_provider::read_authorization::AuthorizedGithubWorkflowRerun,
) -> Result<(), error::DecapodError> {
    if !program.is_absolute()
        || program.file_name().and_then(|p| p.to_str()) != Some("gh")
        || request.method() != "POST"
        || !request
            .initial_url()
            .starts_with("https://api.github.com/repos/")
        || !request.initial_url().ends_with("/rerun")
    {
        return Err(error::DecapodError::ValidationError(
            "PREFLIGHT_RETRY_REJECTED".into(),
        ));
    }
    authorize_checked(
        store_root,
        ExternalCapability::PreflightRetry,
        request.scope(),
        &program.to_string_lossy(),
    )
}

pub fn execute(
    store_root: &Path,
    capability: ExternalCapability,
    scope: &str,
    command: &str,
    args: &[&str],
    cwd: &Path,
) -> Result<Output, error::DecapodError> {
    authorize(store_root, capability, scope, command)?;

    let mut cmd = Command::new(command);
    cmd.args(args).current_dir(cwd);
    #[cfg(unix)]
    let output = if capability == ExternalCapability::ProofExec {
        use crate::core::bounded_process::{
            Cancellation, ProcessLimits, bounded_capture_with_group_grace,
        };
        use std::time::Duration;
        let capture = bounded_capture_with_group_grace(
            &mut cmd,
            ProcessLimits {
                timeout: Duration::from_secs(3600),
                max_output_bytes: 64 * 1024 * 1024,
            },
            &Cancellation::default(),
            Duration::from_millis(200),
            None,
        )
        .map_err(error::DecapodError::IoError)?;
        capture.output
    } else {
        cmd.output().map_err(error::DecapodError::IoError)?
    };
    #[cfg(not(unix))]
    let output = cmd.output().map_err(error::DecapodError::IoError)?;

    let event = ExternalActionEvent {
        ts: now_iso(),
        event_id: crate::core::ulid::new_ulid(),
        capability: capability.as_str().to_string(),
        scope: scope.to_string(),
        command: command.to_string(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: cwd.to_string_lossy().to_string(),
        status: if output.status.success() {
            "success".to_string()
        } else {
            "error".to_string()
        },
        exit_code: output.status.code(),
    };
    let _ = log_event(store_root, &event);

    Ok(output)
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "external_action",
        "version": "0.1.0",
        "description": "Capability-scoped broker for external commands with default-deny allowlists",
        "capabilities": [
            "vcs_read",
            "vcs_write",
            "proof_exec",
            "repository_proof_exec",
            "verification_exec",
            "system_inspect"
        ],
        "config": ".decapod/EXTERNAL_ACTIONS.json",
        "storage": ["decapod.db:external_actions_events"]
    })
}

#[cfg(test)]
mod preflight_authorization_tests {
    use super::*;
    #[test]
    fn official_github_read_requires_exact_sealed_get_and_installed_cli() {
        use crate::core::snapshot_provider::{CommandSpec, Program, ProviderRequest, Repository};
        let root = tempfile::tempdir().unwrap();
        let repository = Repository::new("owner", "repo").unwrap();
        let path = "repos/owner/repo/actions/artifacts/42/zip";
        let mut spec = CommandSpec {
            program: Program::Github,
            args: [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--header",
                "Accept: application/vnd.github+json",
                path,
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            cwd: root.path().into(),
            organization: None,
            provider_request: Some(ProviderRequest::GithubArtifactZip {
                repository,
                artifact_id: 42,
                expected_bytes: 1024,
            }),
        };
        let sealed = spec.authorize_provider_read().unwrap();
        authorize_official_github_read(root.path(), Path::new("/usr/bin/gh"), &sealed).unwrap();
        for program in ["gh", "/usr/bin/curl", "/usr/bin/sh"] {
            assert!(
                authorize_official_github_read(root.path(), Path::new(program), &sealed).is_err()
            );
        }
        assert!(
            authorize_public_github_json_read(root.path(), Path::new("/usr/bin/curl"), &sealed)
                .is_err()
        );
        spec.args[4] = "POST".into();
        assert!(spec.authorize_provider_read().is_err());
        assert!(
            authorize(
                root.path(),
                ExternalCapability::PreflightRead,
                "github:owner/repo",
                "/usr/bin/gh"
            )
            .is_err()
        );
    }
    #[test]
    fn probes_are_finite_and_do_not_grant_generic_execution() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (program, args) in [
            ("/usr/bin/rustc", vec!["--version", "--verbose"]),
            ("/usr/bin/rustc", vec!["--print", "sysroot"]),
            ("/usr/bin/cargo", vec!["--version", "--verbose"]),
            ("/usr/bin/x86_64-linux-gnu-gcc-12", vec!["--version"]),
            ("/usr/bin/xcode-select", vec!["--print-path"]),
            ("/usr/bin/xcrun", vec!["--find", "metal"]),
            ("/usr/bin/xcrun", vec!["--sdk", "macosx", "--show-sdk-path"]),
        ] {
            authorize_preflight_probe(root, Path::new(program), &args).unwrap();
        }
        for (program, args) in [
            ("rustc", vec!["--version", "--verbose"]),
            ("/usr/bin/rustc", vec!["--print", "sysroot", "source.rs"]),
            ("/usr/bin/cargo", vec!["install", "unknown"]),
            ("/usr/bin/sh", vec!["--version"]),
            ("/usr/bin/gcc-shell", vec!["--version"]),
            ("/usr/bin/cc", vec!["--version", "@args"]),
            ("/usr/bin/xcode-select", vec!["--switch", "/other"]),
            ("/usr/bin/xcrun", vec!["metal", "shader.metal"]),
            ("/usr/bin/xcrun", vec!["--find", "sh"]),
            (
                "/usr/bin/xcrun",
                vec!["--sdk", "macosx", "--show-sdk-path", "extra"],
            ),
        ] {
            assert!(authorize_preflight_probe(root, Path::new(program), &args).is_err());
        }
        for capability in [
            ExternalCapability::PreflightProbe,
            ExternalCapability::PreflightRead,
            ExternalCapability::PreflightRetry,
        ] {
            assert!(authorize(root, capability, "readiness", "cargo").is_err());
            assert!(execute(root, capability, "readiness", "cargo", &["--version"], root).is_err());
        }
    }
    #[test]
    fn github_workflow_rerun_requires_sealed_post_and_installed_gh() {
        use crate::core::snapshot_provider::Repository;
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        let auth =
            crate::core::snapshot_provider::read_authorization::AuthorizedGithubWorkflowRerun::new(
                tmp.path().to_path_buf(),
                Repository::new("owner", "repo").unwrap(),
                ".github/workflows/ci.yml".into(),
                77,
                1,
                "a".repeat(40),
                "refs/heads/work".into(),
                "b".repeat(40),
            )
            .unwrap();
        authorize_github_workflow_rerun(&store, Path::new("/usr/bin/gh"), &auth).unwrap();
        for program in ["gh", "/usr/bin/curl", "/usr/bin/git", "/usr/bin/sh"] {
            assert!(authorize_github_workflow_rerun(&store, Path::new(program), &auth).is_err());
        }
        assert!(
            authorize(
                &store,
                ExternalCapability::PreflightRetry,
                "github:owner/repo",
                "/usr/bin/gh"
            )
            .is_err()
        );
        // Explicit authored EXTERNAL_ACTIONS.json deny policy remains authoritative.
        std::fs::write(
            tmp.path().join(".decapod/EXTERNAL_ACTIONS.json"),
            r#"{"rules":[{"capability":"preflight_retry","allowed_bins":[]}]}"#,
        )
        .unwrap();
        assert!(authorize_github_workflow_rerun(&store, Path::new("/usr/bin/gh"), &auth).is_err());
    }
}

#[cfg(test)]
mod repository_proof_authorization_tests {
    use super::*;

    #[test]
    fn only_absent_policy_gets_the_sealed_default() {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        let policy = root.path().join(".decapod/EXTERNAL_ACTIONS.json");
        assert!(repository_proof_policy(&store, "/installed/python3").is_ok());
        // The old generic default remains unchanged, and a scope string cannot
        // grant the new sealed capability through either generic entry point.
        assert!(
            authorize(
                &store,
                ExternalCapability::ProofExec,
                "readiness",
                "/installed/python3"
            )
            .is_err()
        );
        assert!(
            authorize(
                &store,
                ExternalCapability::RepositoryProofExec,
                "readiness",
                "/installed/python3"
            )
            .is_err()
        );
        assert!(
            execute(
                &store,
                ExternalCapability::RepositoryProofExec,
                "readiness",
                "/installed/python3",
                &[],
                root.path()
            )
            .is_err()
        );
        for rules in [
            serde_json::json!([]),
            serde_json::json!([{"capability":"vcs_read","allowed_bins":["git"]}]),
            serde_json::json!([{"capability":"proof_exec","allowed_bins":[]}]),
            serde_json::json!([{"capability":"repository_proof_exec","allowed_bins":[]}]),
            serde_json::json!([
                {"capability":"proof_exec","allowed_bins":[]},
                {"capability":"repository_proof_exec","allowed_bins":["python3"]}
            ]),
            serde_json::json!([
                {"capability":"proof_exec","allowed_bins":["python3"]},
                {"capability":"repository_proof_exec","allowed_bins":[]}
            ]),
            serde_json::json!([
                {"capability":"proof_exec","allowed_bins":["python3"]},
                {"capability":"proof_exec","allowed_bins":[]}
            ]),
        ] {
            std::fs::write(
                &policy,
                serde_json::to_vec(&serde_json::json!({"rules":rules})).unwrap(),
            )
            .unwrap();
            assert!(repository_proof_policy(&store, "/installed/python3").is_err());
        }
        for rules in [
            serde_json::json!([{"capability":"proof_exec","allowed_bins":["python3"]}]),
            serde_json::json!([{"capability":"repository_proof_exec","allowed_bins":["python3"]}]),
            serde_json::json!([
                {"capability":"proof_exec","allowed_bins":["python3"]},
                {"capability":"repository_proof_exec","allowed_bins":["python3"]}
            ]),
        ] {
            std::fs::write(
                &policy,
                serde_json::to_vec(&serde_json::json!({"rules":rules})).unwrap(),
            )
            .unwrap();
            assert!(repository_proof_policy(&store, "/installed/python3").is_ok());
        }
    }

    #[test]
    fn malformed_or_unbounded_authored_policy_never_falls_back_to_defaults() {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        let policy = root.path().join(".decapod/EXTERNAL_ACTIONS.json");
        for bytes in [b"not JSON".to_vec(), vec![b' '; 1024 * 1024 + 1]] {
            std::fs::write(&policy, bytes).unwrap();
            assert!(repository_proof_policy(&store, "/installed/python3").is_err());
        }
        std::fs::remove_file(&policy).unwrap();
        std::fs::create_dir(&policy).unwrap();
        assert!(repository_proof_policy(&store, "/installed/python3").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_authored_policy_is_rejected() {
        let root = tempfile::tempdir().unwrap();
        let store = root.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        let target = root.path().join("allow.json");
        std::fs::write(
            &target,
            br#"{"rules":[{"capability":"repository_proof_exec","allowed_bins":["python3"]}]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(target, root.path().join(".decapod/EXTERNAL_ACTIONS.json"))
            .unwrap();
        assert!(repository_proof_policy(&store, "/installed/python3").is_err());
    }
}

#[cfg(all(test, unix))]
mod verification_self_execution_tests {
    use super::*;

    #[test]
    fn nix_wrapped_self_binary_is_allowed_but_arbitrary_wrapped_binary_is_not() {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        let current = std::env::current_exe().unwrap();
        let wrapped = temp.path().join(".decapod-wrapped");
        std::os::unix::fs::symlink(&current, &wrapped).unwrap();
        assert!(
            authorize_binary(
                &store,
                ExternalCapability::VerificationExec,
                wrapped.to_str().unwrap()
            )
            .is_ok()
        );
        std::fs::remove_file(&wrapped).unwrap();
        std::fs::write(&wrapped, b"not decapod").unwrap();
        assert!(
            authorize_binary(
                &store,
                ExternalCapability::VerificationExec,
                wrapped.to_str().unwrap()
            )
            .is_err()
        );
        let arbitrary = temp.path().join("decapod-malicious");
        std::fs::write(&arbitrary, b"not decapod").unwrap();
        assert!(
            authorize_binary(
                &store,
                ExternalCapability::VerificationExec,
                arbitrary.to_str().unwrap()
            )
            .is_err()
        );
    }
}
