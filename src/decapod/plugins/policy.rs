use crate::core::assets;
use crate::core::broker::DbBroker;
use crate::core::db::{Connection, OptionalExtension, params};
use crate::core::error;
use crate::core::schemas;
use crate::core::store::Store;
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[clap(name = "policy", about = "Manage policy and risk mapping")]
pub struct PolicyCli {
    #[clap(subcommand)]
    pub command: PolicyCommand,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum GrantOutputFormat {
    Text,
    Json,
}

#[derive(Subcommand, Debug)]
pub enum PolicyCommand {
    /// Evaluate risk for a command and optional path.
    Eval {
        #[clap(long)]
        command: String,
        #[clap(long)]
        path: Option<String>,
    },
    /// Explain the effective operation grant (inputs, scope, decision, and reasons).
    Grant {
        #[clap(long)]
        command: String,
        #[clap(long)]
        path: Option<String>,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long)]
        resource: Option<String>,
        #[clap(long)]
        recipient: Option<String>,
        #[clap(long)]
        budget_units: Option<u64>,
        #[clap(long)]
        expected_prestate: Option<String>,
        #[clap(long)]
        harness_id: Option<String>,
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Approve a specific high-risk action.
    Approve {
        #[clap(long)]
        id: String,
        /// Human approver attribution recorded on the approval entry (never elevates executing authority).
        #[clap(long, default_value = "operator")]
        actor: String,
        #[clap(long, default_value = "global")]
        scope: String,
        /// Approval lifetime in seconds (defaults to 900 seconds).
        #[clap(long, default_value_t = 900)]
        expires_in_seconds: u64,
    },
    /// Revoke a previously granted approval by its approval ID.
    Revoke {
        #[clap(long)]
        id: String,
    },
    /// Initiate a sender-bound DPoP Cloud consent request for an exact policy transition (carries no grant; Decapod Cloud repositories only; #2322). Executable by basic-trust agents.
    Request {
        /// Exact 64-hex-character transition ID (inferred from current base/HEAD for repo.pr-readiness.v1 when omitted).
        #[clap(long)]
        transition_id: Option<String>,
        /// Policy scope (defaults to repo.pr-readiness.v1).
        #[clap(long, default_value = "repo.pr-readiness.v1")]
        scope: String,
        /// Stable operation identifier UUID for idempotent lost-response reconciliation on Cloud repositories (auto-generated when omitted).
        #[clap(long, visible_alias = "operation-id")]
        request_id: Option<String>,
        /// Bounded rationale (1..=512 bytes for Cloud) describing why human authorization is requested.
        #[clap(
            long,
            default_value = "Agent-initiated consent request for the exact repository policy transition; carries no grant."
        )]
        rationale: String,
        /// Bounded consequences (1..=1024 bytes for Cloud) explaining the transition impact; required proof still executes.
        #[clap(
            long,
            default_value = "Admits the exact base/head/tree policy transition if an authorized human maintainer approves out of band; required proof checks still run."
        )]
        consequences: String,
        /// Consent / approval lifetime in seconds (60..=86400; defaults to 3600).
        #[clap(long, default_value_t = 3600)]
        expires_in_seconds: u64,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Poll a sender-bound Cloud consent request through the authenticated requesting scope (#2322).
    Poll {
        /// Stable operation/request UUID returned by `decapod govern policy request`.
        #[clap(long, visible_alias = "operation-id")]
        request_id: String,
        /// Exact 64-hex-character transition ID (inferred from current base/HEAD for repo.pr-readiness.v1 when omitted).
        #[clap(long)]
        transition_id: Option<String>,
        /// Policy scope (defaults to repo.pr-readiness.v1).
        #[clap(long, default_value = "repo.pr-readiness.v1")]
        scope: String,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Consume an independently authenticated human decision receipt (executable by basic-trust agents).
    Consume {
        /// Exact 64-hex-character transition ID (inferred from current base/HEAD for repo.pr-readiness.v1 when omitted).
        #[clap(long)]
        transition_id: Option<String>,
        /// Policy scope (defaults to repo.pr-readiness.v1).
        #[clap(long, default_value = "repo.pr-readiness.v1")]
        scope: String,
        /// Maintainer-signed Ed25519 receipt: path to a regular JSON file or inline JSON envelope.
        #[clap(long)]
        receipt: Option<String>,
        /// GitHub PR number carrying a live maintainer APPROVED review bound to exact base/head/transition_id.
        #[clap(long)]
        github_pr: Option<u64>,
        /// Query Darkmatter governance service (`propodus_governance_agent_v1` / `propodus_governance_v1`) to resolve a live exact-subject decision.
        #[clap(long, default_value_t = false)]
        cloud_lookup: bool,
        /// Explicit Darkmatter governance decision UUID to verify and consume.
        #[clap(long)]
        cloud_decision_id: Option<String>,
        /// Sender-bound Decapod Cloud consent request/operation UUID to poll, independently validate, and consume (#2322).
        #[clap(long, visible_alias = "operation-id")]
        cloud_request_id: Option<String>,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Manage auditable owner-authorized Layer B dual-root contract transitions / verifier retirements (#2818).
    ContractTransition {
        #[clap(subcommand)]
        command: ContractTransitionSubcommand,
    },
    /// Maintainer-only Ed25519 signing key enrollment and signer trust-store inspection (#2867).
    MaintainerSigner {
        #[clap(subcommand)]
        command: MaintainerSignerSubcommand,
    },
    /// Manage the risk map (blast-radius zones).
    Riskmap {
        #[clap(subcommand)]
        command: RiskmapSubcommand,
    },
}

#[derive(Subcommand, Debug)]
pub enum ContractTransitionSubcommand {
    /// Prepare the read-only exact-tuple subject (`accepted_base_sha`, replacement SHA-256 digests, `transition_id`) for owner review (grants no authority).
    Prepare {
        /// Exact repo-relative retired verifier file path(s) (repeatable; never package.json or .decapod/*).
        #[clap(long = "path", required = true)]
        paths: Vec<String>,
        /// Non-empty rationale explaining the intentional breaking behavioral contract transition.
        #[clap(long)]
        reason: String,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Sign a Layer B contract-transition approval using an external trusted maintainer Ed25519 PKCS#8 private key (strictly rejects agent self-approval and in-repo keys).
    Sign {
        /// Maintainer signer key_id registered in accepted-base `.decapod/repository-policy-signers.json` or `~/.config/decapod/maintainer-signers.json`.
        #[clap(long)]
        key_id: String,
        /// Path to the owner's Ed25519 PKCS#8 DER private key file (must reside strictly outside the repository).
        #[clap(long)]
        private_key: PathBuf,
        /// Exact repo-relative retired verifier file path(s) (repeatable).
        #[clap(long = "path", required = true)]
        paths: Vec<String>,
        /// Non-empty rationale explaining the intentional breaking behavioral contract transition.
        #[clap(long)]
        reason: String,
        /// Bounded approval TTL in seconds (60..=86400; defaults to 3600).
        #[clap(long, default_value_t = 3600)]
        expires_in_seconds: u64,
        /// Optional output file path for the signed JSON receipt (prints to stdout when omitted).
        #[clap(long)]
        output: Option<PathBuf>,
        /// Output format when printing to stdout (json or text).
        #[clap(long, value_enum, default_value = "json")]
        format: GrantOutputFormat,
    },
    /// Consume an independently authenticated owner contract-transition receipt (pre-PR GitHub Issue maintainer approval, GitHub PR review, Darkmatter Cloud governance decision, or legacy Ed25519 signed receipt).
    Consume {
        /// Maintainer-signed Ed25519 contract-transition receipt (file path or inline JSON; legacy Channel A).
        #[clap(long)]
        receipt: Option<String>,
        /// Pre-PR GitHub Issue number carrying a live maintainer (ADMIN/MAINTAIN/WRITE) approval comment referencing the exact transition_id with explicit approve/approved intent (#2882).
        #[clap(long)]
        github_issue: Option<u64>,
        /// GitHub PR number carrying a live maintainer APPROVED review referencing the exact contract transition_id.
        #[clap(long)]
        github_pr: Option<u64>,
        /// Query Darkmatter governance service for a live exact-subject contract-transition decision.
        #[clap(long, default_value_t = false)]
        cloud_lookup: bool,
        /// Explicit Darkmatter governance decision UUID to verify and consume.
        #[clap(long)]
        cloud_decision_id: Option<String>,
        /// Retired verifier path(s) (required for --github-issue / --github-pr / --cloud-decision-id / --cloud-lookup; derived from --receipt when using Ed25519 receipts).
        #[clap(long = "path")]
        paths: Vec<String>,
        /// Non-empty contract transition rationale (required for --github-issue / --github-pr / --cloud-decision-id / --cloud-lookup).
        #[clap(long)]
        reason: Option<String>,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Read-only inspection of verified/rejected Layer B contract transitions for the current checkout.
    Status {
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
}

#[derive(Subcommand, Debug)]
pub enum MaintainerSignerSubcommand {
    /// Generate a 0600 Ed25519 PKCS#8 private key strictly outside the repository and enroll its 64-hex public key (maintainer-only; explicitly rejects DECAPOD_AGENT_ID / agent callers).
    Init {
        /// Human maintainer signer key_id (alphanumeric, `-`, `_`, <= 64 chars; agent prefixes rejected).
        #[clap(long)]
        key_id: String,
        /// Optional external path for the 0600 PKCS#8 DER private key (defaults to ~/.config/decapod/keys/<key_id>.pk8.der; must reside strictly outside the repo).
        #[clap(long)]
        private_key_out: Option<PathBuf>,
        /// Optional explicit signer trust-store JSON file (defaults to ~/.config/decapod/maintainer-signers.json).
        #[clap(long)]
        signers_file: Option<PathBuf>,
        /// Enroll into the repository's `.decapod/repository-policy-signers.json` instead of the machine-local trust store.
        #[clap(long, default_value_t = false)]
        repo_signers: bool,
        /// Rotate/overwrite an existing key file or key_id entry.
        #[clap(long, default_value_t = false)]
        force: bool,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
    /// Read-only inspection of enrolled Ed25519 and WebAuthn maintainer signer keys.
    Status {
        /// Optional explicit local signer trust-store JSON file.
        #[clap(long)]
        signers_file: Option<PathBuf>,
        /// Output format (text or json).
        #[clap(long, value_enum, default_value = "text")]
        format: GrantOutputFormat,
    },
}

/// Canonical CLI command path for initializing the blast-radius risk map.
pub const RISKMAP_INIT_COMMAND: &str = "decapod govern policy riskmap init";

/// Canonical diagnostic text emitted when `RISKMAP.json` is absent.
pub fn missing_riskmap_warning() -> String {
    format!("Risk map missing (run `{RISKMAP_INIT_COMMAND}`)")
}

#[derive(Subcommand, Debug)]
pub enum RiskmapSubcommand {
    /// Initialize a default risk map.
    Init,
    /// Verify the risk map integrity.
    Verify,
}

pub fn run_policy_cli(store: &Store, cli: PolicyCli) -> Result<(), error::DecapodError> {
    run_policy_cli_as(store, cli, &crate::current_agent_id())
}

/// Dispatch `decapod govern policy maintainer-signer {init, status}` without requiring
/// a Decapod agent session or repository bootstrap (#2867).
pub fn run_maintainer_signer_cli(
    repo_root: Option<&Path>,
    command: MaintainerSignerSubcommand,
) -> Result<(), error::DecapodError> {
    use crate::core::repository_profile::transition_approval::{
        init_maintainer_ed25519_signer, inspect_maintainer_signers_status,
    };
    match command {
        MaintainerSignerSubcommand::Init {
            key_id,
            private_key_out,
            signers_file,
            repo_signers,
            force,
            format,
        } => {
            let res = init_maintainer_ed25519_signer(
                repo_root,
                &key_id,
                private_key_out.as_deref(),
                signers_file.as_deref(),
                repo_signers,
                force,
            )?;
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&res).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing maintainer signer init result: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    println!("Enrolled Maintainer Ed25519 Signer: {}", res.key_id);
                    println!("Public Key (64-hex): {}", res.public_key_hex);
                    println!("Private Key (0600): {}", res.private_key_path.display());
                    println!("Signers Store: {}", res.signers_file_path.display());
                    if !res.preserved_webauthn_key_ids.is_empty() {
                        println!(
                            "Preserved WebAuthn Keys: {}",
                            res.preserved_webauthn_key_ids.join(", ")
                        );
                    }
                    for step in &res.next_steps {
                        println!("Next: {step}");
                    }
                }
            }
            Ok(())
        }
        MaintainerSignerSubcommand::Status {
            signers_file,
            format,
        } => {
            let report = inspect_maintainer_signers_status(repo_root, signers_file.as_deref())?;
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&report).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing maintainer signer status: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    println!(
                        "Ed25519 Signing Ready: {}",
                        if report.ed25519_signing_ready {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    if let Some(p) = &report.repo_signers_path {
                        println!(
                            "Repo Signers ({}): {:?}",
                            p.display(),
                            report.repo_ed25519_key_ids
                        );
                    }
                    if let Some(p) = &report.local_signers_path {
                        println!(
                            "Local Signers ({}): ed25519={:?} webauthn={:?}",
                            p.display(),
                            report.local_ed25519_key_ids,
                            report.local_webauthn_key_ids
                        );
                    }
                    println!("Guidance: {}", report.guidance);
                }
            }
            Ok(())
        }
    }
}

pub(crate) fn run_policy_cli_in_workspace(
    store: &Store,
    workspace: &Path,
    cli: PolicyCli,
) -> Result<(), error::DecapodError> {
    let caller = crate::current_agent_id();
    if let PolicyCommand::Request {
        transition_id,
        scope,
        request_id,
        rationale,
        consequences,
        expires_in_seconds,
        format,
    } = cli.command
    {
        let is_cloud = DbBroker::new(&store.root).is_cloud()
            || crate::cli::DecapodProjectConfig::load(workspace)
                .map(|cfg| cfg.repo.effective_backend().is_cloud())
                .unwrap_or(false);
        if !is_cloud {
            return Err(error::DecapodError::ValidationError(
                "CLOUD_CONSENT_BACKEND_REQUIRED: `decapod govern policy request` is only valid for Decapod Cloud repositories; local WebAuthn approval ceremonies were removed (#2294, #1949)".into(),
            ));
        }
        let subject =
            crate::core::repository_profile::transition_approval::resolve_current_transition_subject(
                workspace,
                &scope,
                transition_id.as_deref(),
            )?;
        let requested =
            crate::core::repository_profile::transition_approval::request_cloud_consent(
                workspace,
                &subject,
                &scope,
                request_id.as_deref(),
                &rationale,
                &consequences,
                expires_in_seconds,
            )?;
        match format {
            GrantOutputFormat::Json => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&requested).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "failed serializing cloud consent request: {e}"
                        ))
                    })?
                );
            }
            GrantOutputFormat::Text => {
                println!(
                    "Cloud Consent Request (status: {}, request_id: {}, operation_id: {})",
                    requested.status.as_str(),
                    requested.request_id,
                    requested.operation_id
                );
                println!("Project: {}", requested.project_id);
                println!(
                    "Subject: scope={} obligation={} base={} head={} tree={}",
                    requested.scope,
                    requested.obligation_id,
                    requested.base_commit,
                    requested.candidate_commit,
                    requested.tree_oid
                );
                println!("Grant Carried: {}", requested.grant_carried);
                if let Some(url) = &requested.consent_url {
                    println!("Confirmation Link: {url}");
                }
                if let Some(exp) = &requested.expires_at {
                    println!("ExpiresAt: {exp}");
                }
                if let Some(detail) = &requested.detail {
                    println!("Detail: {detail}");
                }
                println!("Next: {}", requested.next_action);
            }
        }
        return Ok(());
    }
    if let PolicyCommand::Poll {
        request_id,
        transition_id,
        scope,
        format,
    } = cli.command
    {
        let subject = crate::core::repository_profile::transition_approval::resolve_current_transition_subject(
            workspace,
            &scope,
            transition_id.as_deref(),
        )?;
        let polled = crate::core::repository_profile::transition_approval::poll_cloud_consent(
            workspace,
            &subject,
            &scope,
            &request_id,
        )?;
        match format {
            GrantOutputFormat::Json => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&polled).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "failed serializing cloud consent poll result: {e}"
                        ))
                    })?
                );
            }
            GrantOutputFormat::Text => {
                println!(
                    "Cloud Consent Status (status: {}, live_valid: {}, request_id: {})",
                    polled.status.as_str(),
                    polled.live_valid,
                    polled.request_id
                );
                println!("Project: {}", polled.project_id);
                println!("Grant Carried: {}", polled.grant_carried);
                if let Some(dec) = &polled.decision_id {
                    println!("Decision ID: {dec}");
                }
                if let Some(maker) = &polled.human_decision_maker {
                    println!("Human Decision Maker: {maker}");
                }
                if let Some(url) = &polled.consent_url {
                    println!("Confirmation Link: {url}");
                }
                if let Some(reason) = &polled.denial_reason {
                    println!("Denial Reason: {reason}");
                }
                if let Some(detail) = &polled.detail {
                    println!("Detail: {detail}");
                }
                println!("Next: {}", polled.next_action);
            }
        }
        return Ok(());
    }
    if let PolicyCommand::Consume {
        transition_id,
        scope,
        receipt,
        github_pr,
        cloud_lookup,
        cloud_decision_id,
        cloud_request_id,
        format,
    } = cli.command
    {
        let consumed = consume_transition_receipt_in_workspace(
            store,
            workspace,
            &caller,
            transition_id.as_deref(),
            &scope,
            receipt.as_deref(),
            github_pr,
            cloud_lookup,
            cloud_decision_id.as_deref(),
            cloud_request_id.as_deref(),
        )?;
        match format {
            GrantOutputFormat::Json => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&consumed).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "failed serializing consumed transition receipt: {e}"
                        ))
                    })?
                );
            }
            GrantOutputFormat::Text => {
                println!("Transition Receipt Consumed (ID: {})", consumed.approval_id);
                println!("Requesting Agent: {}", consumed.requesting_agent);
                println!("Executing Principal: {}", consumed.executing_principal);
                println!("Human Decision Maker: {}", consumed.human_decision_maker);
                println!("Authority Basis: {}", consumed.authority_basis);
                println!(
                    "Decision Subject: scope={} repo={} base={} head={} tree={} transition_id={}",
                    consumed.decision_subject.scope,
                    consumed.decision_subject.repo,
                    consumed.decision_subject.base_sha,
                    consumed.decision_subject.head_sha,
                    consumed.decision_subject.tree_oid,
                    consumed.decision_subject.transition_id
                );
                println!("Resulting Effect: {}", consumed.resulting_effect);
                println!("ExpiresAt: {}", consumed.expires_at);
            }
        }
        return Ok(());
    }
    if let PolicyCommand::ContractTransition { command } = cli.command {
        return run_contract_transition_cli_in_workspace(store, workspace, &caller, command);
    }
    if let PolicyCommand::MaintainerSigner { command } = cli.command {
        return run_maintainer_signer_cli(Some(workspace), command);
    }
    if let PolicyCommand::Approve {
        id,
        scope,
        expires_in_seconds,
        ..
    } = &cli.command
        && scope == crate::core::repository_profile::POLICY_TRANSITION_SCOPE
        && crate::cli::DecapodProjectConfig::load(workspace)?
            .repo
            .effective_backend()
            .is_cloud()
    {
        let approval = crate::core::repository_profile::transition_approval::approve_cloud(
            workspace,
            id,
            *expires_in_seconds,
        )?;
        println!(
            "Cloud policy transition approved (decision_id: {approval}, transition_id: {id}, scope: {scope}). The requesting agent can now rerun `decapod validate` or run `decapod govern policy consume --cloud-decision-id {approval}`."
        );
        return Ok(());
    }
    run_policy_cli(store, cli)
}

/// Trusted in-process caller form. CLI labels never select this identity.
pub fn run_policy_cli_as(
    store: &Store,
    cli: PolicyCli,
    caller: &str,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let is_state = broker.is_memoria_backed();
    let observing = matches!(
        &cli.command,
        PolicyCommand::Eval { .. }
            | PolicyCommand::Grant { .. }
            | PolicyCommand::Riskmap {
                command: RiskmapSubcommand::Verify
            }
    );
    if !observing {
        if !is_state {
            crate::core::todo::initialize_todo_db(&store.root)?;
            initialize_policy_db(&store.root)?;
        }
        // --actor records the approving decision, never the executing identity.
        // In particular its default 'operator' must not promote a basic caller.
        enforce_broker_mutation_policy(&store.root, caller, "policy.control")?;
    }
    match cli.command {
        PolicyCommand::Eval { command, path } => {
            let risk_map_path = store.root.join("RISKMAP.json");
            let risk_map = if risk_map_path.exists() {
                let content = std::fs::read_to_string(risk_map_path)?;
                serde_json::from_str(&content).unwrap_or(RiskMap { zones: vec![] })
            } else {
                RiskMap { zones: vec![] }
            };
            let (level, requirements, hitl_required) =
                eval_effective_policy(store, &command, path.as_deref(), &risk_map)?;
            let fingerprint = derive_fingerprint(&command, path.as_deref(), "global");
            println!("Risk Level: {level:?}");
            println!("Fingerprint: {fingerprint}");
            println!("Decision Subject: fingerprint={fingerprint} scope=global");
            println!(
                "Required Authority: independently authenticated maintainer decision receipt (signed Ed25519 receipt, live maintainer GitHub PR approval, or Darkmatter decision); consume via `decapod govern policy consume`"
            );
            println!("Requirements: {requirements:?}");
            println!("Human-in-the-loop Required: {hitl_required}");
        }
        PolicyCommand::Grant {
            command,
            path,
            task_id,
            resource,
            recipient,
            budget_units,
            expected_prestate,
            harness_id,
            format,
        } => {
            let project_root = store
                .root
                .ancestors()
                .find(|p| p.join(".decapod").is_dir())
                .or_else(|| store.root.parent().and_then(Path::parent))
                .unwrap_or(&store.root);
            let mut req = crate::core::effective_grant::GrantEvaluationRequest::for_operation(
                command, caller,
            );
            req.task_id = task_id;
            req.target_path = path;
            req.target_resource = resource;
            req.recipient = recipient;
            req.requested_budget_units = budget_units;
            req.expected_prestate_digest = expected_prestate;
            req.expected_harness_id = harness_id;
            let grant = crate::core::effective_grant::evaluate_effective_grant(
                project_root,
                &store.root,
                &req,
            );
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&grant).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing effective grant: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    print!("{}", grant.render_text());
                }
            }
        }
        PolicyCommand::Approve {
            id,
            actor,
            scope,
            expires_in_seconds,
        } => {
            if actor.trim().is_empty() || actor.trim().eq_ignore_ascii_case("unknown") {
                return Err(error::DecapodError::ValidationError(
                    "POLICY_APPROVAL_ACTOR_INVALID: --actor must identify the approving maintainer, never 'unknown'".into(),
                ));
            }
            if scope == crate::core::repository_profile::POLICY_TRANSITION_SCOPE
                && (id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
            {
                return Err(error::DecapodError::ValidationError(
                    "POLICY_TRANSITION_ID_INVALID: repo.pr-readiness.v1 approvals require the exact 64-hex-character transition ID".into(),
                ));
            }
            let expires_at = expiry_after_seconds(expires_in_seconds)?;
            let approval_id = approve_action_as_with_expiry(
                store,
                &id,
                None,
                caller,
                &actor,
                &scope,
                Some(&expires_at),
            )?;
            println!("Action Approved (ID: {approval_id})");
            println!("ExpiresAt: {expires_at}");
        }
        PolicyCommand::Revoke { id } => {
            if revoke_approval_as(store, &id, caller)? {
                println!("Approval Revoked (ID: {id})");
            } else {
                return Err(error::DecapodError::ValidationError(format!(
                    "Approval '{id}' was not found"
                )));
            }
        }
        PolicyCommand::Request { .. } | PolicyCommand::Poll { .. } => {
            return Err(error::DecapodError::ValidationError(
                "POLICY_CONSENT_WORKSPACE_REQUIRED: run `decapod govern policy request|poll` inside a governed Git repository workspace".into(),
            ));
        }
        PolicyCommand::Consume { .. } => {
            return Err(error::DecapodError::ValidationError(
                "POLICY_CONSUME_WORKSPACE_REQUIRED: run `decapod govern policy consume` inside a governed Git repository workspace".into(),
            ));
        }
        PolicyCommand::ContractTransition { .. } => {
            return Err(error::DecapodError::ValidationError(
                "CONTRACT_TRANSITION_WORKSPACE_REQUIRED: run `decapod govern policy contract-transition` inside a governed Git repository workspace".into(),
            ));
        }
        PolicyCommand::MaintainerSigner { command } => {
            return run_maintainer_signer_cli(None, command);
        }
        PolicyCommand::Riskmap { command } => {
            let risk_map_path = store.root.join("RISKMAP.json");
            match command {
                RiskmapSubcommand::Init => {
                    let default_map = RiskMap {
                        zones: vec![
                            RiskZone {
                                path: ".decapod/".to_string(),
                                level: RiskLevel::CRITICAL,
                                rules: vec!["NO_AGENT_WRITE".to_string()],
                            },
                            RiskZone {
                                path: "docs/specs/".to_string(),
                                level: RiskLevel::HIGH,
                                rules: vec!["OPERATOR_REVIEW_REQUIRED".to_string()],
                            },
                        ],
                    };
                    if let Some(parent) = risk_map_path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(
                        &risk_map_path,
                        serde_json::to_string_pretty(&default_map).unwrap(),
                    )?;
                    println!("Risk map initialized at {}", risk_map_path.display());
                }
                RiskmapSubcommand::Verify => {
                    if risk_map_path.exists() {
                        println!("Risk map present and readable.");
                    } else {
                        println!("{}.", missing_riskmap_warning());
                    }
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    LOW = 0,      // Reversible, safe zones
    MEDIUM = 1,   // Reversible, sensitive zones
    HIGH = 2,     // Irreversible, requires approval
    CRITICAL = 3, // Irreversible, protected zones, requires explicit override
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitlRuleAction {
    Enable,
    Disable,
}

#[derive(Debug, Clone)]
struct HitlRule {
    action: HitlRuleAction,
    scope: Option<String>,
    risk_exact: Option<RiskLevel>,
    min_risk: Option<RiskLevel>,
    max_risk: Option<RiskLevel>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TransitionDecisionSubject {
    pub scope: String,
    pub repo: String,
    pub base_sha: String,
    pub head_sha: String,
    pub tree_oid: String,
    pub transition_id: String,
}

/// Strictly 5-way separated policy transition receipt persisted after fail-closed
/// verification of an independently authenticated human decision (#2294).
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ConsumedTransitionReceipt {
    pub schema: String,
    pub approval_id: String,
    pub requesting_agent: String,
    pub executing_principal: String,
    pub human_decision_maker: String,
    pub authority_basis: String,
    pub decision_subject: TransitionDecisionSubject,
    pub resulting_effect: String,
    pub issued_at: String,
    pub expires_at: String,
    pub receipt_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_envelope_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_review_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_issue_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_comment_id: Option<u64>,
    /// Exact-tuple Layer B contract-transition payload when `decision_subject.scope`
    /// is `repo.pr-readiness.v1.contract-transition` (#2818).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_transition:
        Option<crate::core::repository_profile::DualRootContractTransitionPayload>,
}

pub const CONSUMED_RECEIPT_SCHEMA: &str = "decapod.transition-approval-receipt.v1";

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Approval {
    pub approval_id: String,
    pub action_id: String,
    pub actor: String,
    pub ts: String,
    pub scope: String,
    pub expires_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RiskZone {
    pub path: String,
    pub level: RiskLevel,
    pub rules: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RiskMap {
    pub zones: Vec<RiskZone>,
}

pub fn policy_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

pub fn initialize_policy_db(root: &Path) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_memoria_backed() {
        return Ok(());
    }
    let db_path = policy_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "policy.init", |conn| {
        conn.execute(schemas::POLICY_DB_SCHEMA_APPROVALS, [])?;
        conn.execute(schemas::POLICY_DB_SCHEMA_INDEX, [])?;
        // Policy is a shared broker boundary in the canonical local
        // datastore. Its checks read the TODO-owned trust and risk tables,
        // so bootstrap those tables when policy is initialized first.
        conn.execute_batch(schemas::AGENTS_TABLE_SCHEMA)?;
        conn.execute(schemas::TODO_DB_SCHEMA_RISK_ZONES, [])?;
        Ok(())
    })
}

pub fn derive_fingerprint(command: &str, target_path: Option<&str>, scope: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(command);
    hasher.update(target_path.unwrap_or(""));
    hasher.update(scope);
    format!("{:x}", hasher.finalize())
}

fn approval_fingerprint(command: &str, target_path: Option<&str>, scope: &str) -> String {
    if target_path.is_none()
        && command.len() == 64
        && command.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return command.to_ascii_lowercase();
    }
    derive_fingerprint(command, target_path, scope)
}

/// Describe the same TODO risk-zone requirements enforced by mutations.
/// The diagnostic does not grant trust, approval, or ownership.
pub fn eval_effective_policy(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    risk_map: &RiskMap,
) -> Result<(RiskLevel, Vec<String>, bool), error::DecapodError> {
    // Keep the same early boundary as broker mutation enforcement. A read
    // diagnostic must neither seed mutation state nor imply mutation authority.
    if is_read_only_operation(command) {
        return Ok((RiskLevel::LOW, Vec::new(), false));
    }
    if command.starts_with("todo.") {
        // Match mutation bootstrap so a fresh store cannot report no policy
        // merely because the first TODO command has not seeded its zones yet.
        crate::core::todo::initialize_todo_db(&store.root)?;
    }
    let (mut level, mut requirements) = eval_risk(command, target_path, risk_map);
    let configured_categories = configured_approval_categories(&store.root)?;
    let configured = configured_approval_required(&configured_categories, command);
    let mut hitl = human_in_loop_required(store, "global", level, configured);
    if configured {
        requirements.push("Configured approval category requires human approval".to_string());
    }
    let zone = risk_zone_for_operation(command);
    if let Some((trust, approval)) = zone_policy_from_todo(&store.root, zone)? {
        requirements.push(format!("Operation zone '{zone}' requires trust '{trust}'"));
        let operation_risk = risk_level_for_operation(command);
        if (operation_risk as u8) > (level as u8) {
            level = operation_risk;
        }
        if approval {
            requirements.push(format!("Operation zone '{zone}' requires approval"));
            hitl |=
                human_in_loop_required(store, zone, operation_risk, is_high_risk(operation_risk));
        }
    }
    if command == "todo.handoff" {
        requirements.push("Recovery by a different caller requires --from and a one-use exact task-bound approval".to_string());
    }
    Ok((level, requirements, hitl))
}

pub fn eval_risk(
    command: &str,
    target_path: Option<&str>,
    risk_map: &RiskMap,
) -> (RiskLevel, Vec<String>) {
    // Linter config files that are always protected (CRITICAL)
    const LINTER_CONFIG_PATTERNS: &[&str] = &[
        ".ruff.toml",
        "ty.toml",
        "biome.json",
        ".oxlintrc.json",
        ".semgrep.yml",
        "knip.json",
        ".flake8",
        ".yamllint",
        ".shellcheckrc",
        ".hadolint.yaml",
        "taplo.toml",
        ".markdownlint.jsonc",
        ".markdownlint-cli2.jsonc",
        ".jscpd.json",
    ];

    // Basic heuristic-based risk evaluation for Epoch 2
    let mut level = RiskLevel::LOW;
    let mut requirements = Vec::new();

    // Command-based risk
    if [
        "delete",
        "archive",
        "purge",
        "rebuild",
        "supersede",
        "dispute",
        "deprecate",
    ]
    .iter()
    .any(|term| command.contains(term))
    {
        level = RiskLevel::HIGH;
        requirements.push("Operator Approval Required (Irreversible)".to_string());
    }

    // Linter config protection (highest priority)
    if let Some(path) = target_path {
        for pattern in LINTER_CONFIG_PATTERNS {
            if path.contains(pattern) {
                level = RiskLevel::CRITICAL;
                requirements
                    .push("Linter config modification forbidden - fix code, not rules".to_string());
                break;
            }
        }
    }

    // Zone-based risk (only if not already CRITICAL from linter config)
    if level != RiskLevel::CRITICAL
        && let Some(path) = target_path
    {
        for zone in &risk_map.zones {
            if path.contains(&zone.path) {
                if zone.level as u8 > level as u8 {
                    level = zone.level;
                }
                for rule in &zone.rules {
                    requirements.push(format!("Zone Rule: {rule}"));
                }
            }
        }
    }

    if level == RiskLevel::HIGH || level == RiskLevel::CRITICAL {
        requirements.push("Requires matching entry in approval ledger".to_string());
    }

    (level, requirements)
}

pub fn is_high_risk(level: RiskLevel) -> bool {
    matches!(level, RiskLevel::HIGH | RiskLevel::CRITICAL)
}

fn parse_risk_level(raw: &str) -> Option<RiskLevel> {
    match raw.trim().to_lowercase().as_str() {
        "low" => Some(RiskLevel::LOW),
        "medium" => Some(RiskLevel::MEDIUM),
        "high" => Some(RiskLevel::HIGH),
        "critical" => Some(RiskLevel::CRITICAL),
        _ => None,
    }
}

fn trim_markdown_prefix(line: &str) -> &str {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("- ") {
        return rest.trim();
    }
    if let Some(rest) = trimmed.strip_prefix("* ") {
        return rest.trim();
    }
    trimmed
}

fn parse_hitl_directive(line: &str) -> Option<HitlRule> {
    let normalized = trim_markdown_prefix(line).replace('`', "");
    let mut parts = normalized.split_whitespace();
    let head = parts.next()?.to_uppercase();
    let action = match head.as_str() {
        "HITL_DISABLE" => HitlRuleAction::Disable,
        "HITL_ENABLE" => HitlRuleAction::Enable,
        _ => return None,
    };

    let mut scope = None;
    let mut risk_exact = None;
    let mut min_risk = None;
    let mut max_risk = None;

    for token in parts {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value.trim();
        match key.as_str() {
            "scope" => {
                if !value.is_empty() {
                    scope = Some(value.to_string());
                }
            }
            "risk" | "risk_level" => risk_exact = parse_risk_level(value),
            "min_risk" => min_risk = parse_risk_level(value),
            "max_risk" => max_risk = parse_risk_level(value),
            _ => {}
        }
    }

    Some(HitlRule {
        action,
        scope,
        risk_exact,
        min_risk,
        max_risk,
    })
}

fn parse_hitl_override_rules(override_section: &str) -> Vec<HitlRule> {
    let mut rules = Vec::new();

    for line in override_section.lines() {
        let normalized = trim_markdown_prefix(line).to_lowercase();
        if normalized.is_empty() {
            continue;
        }

        // Natural-language fast path for operators: `HITL: I don't want human in the loop`.
        if normalized.starts_with("hitl:")
            && (normalized.contains("don't want human in the loop")
                || normalized.contains("do not want human in the loop")
                || normalized.contains("no human in the loop"))
        {
            rules.push(HitlRule {
                action: HitlRuleAction::Disable,
                scope: None,
                risk_exact: None,
                min_risk: None,
                max_risk: None,
            });
        }

        if let Some(rule) = parse_hitl_directive(line) {
            rules.push(rule);
        }
    }

    rules
}

fn rule_matches(rule: &HitlRule, scope: &str, level: RiskLevel) -> bool {
    if let Some(required_scope) = &rule.scope
        && required_scope != scope
    {
        return false;
    }
    if let Some(exact) = rule.risk_exact
        && exact != level
    {
        return false;
    }
    if let Some(min) = rule.min_risk
        && (level as u8) < (min as u8)
    {
        return false;
    }
    if let Some(max) = rule.max_risk
        && (level as u8) > (max as u8)
    {
        return false;
    }
    true
}

fn rule_specificity(rule: &HitlRule) -> usize {
    let mut score = 0;
    if rule.scope.is_some() {
        score += 8;
    }
    if rule.risk_exact.is_some() {
        score += 4;
    }
    if rule.min_risk.is_some() {
        score += 2;
    }
    if rule.max_risk.is_some() {
        score += 2;
    }
    score
}

fn find_repo_root_from_store(store: &Store) -> Option<PathBuf> {
    let mut current = Some(store.root.as_path());
    while let Some(path) = current {
        if path.join(".decapod").join("OVERRIDE.md").exists() {
            return Some(path.to_path_buf());
        }
        current = path.parent();
    }
    None
}

pub fn is_hitl_disabled_by_override(store: &Store, scope: &str, level: RiskLevel) -> bool {
    let Some(repo_root) = find_repo_root_from_store(store) else {
        return false;
    };
    let policy_override = match crate::core::db_maintenance::resolve_repository_override(&repo_root)
    {
        Ok(Some(text)) => assets::override_doc_from_text(&text, "plugins/POLICY")
            .ok()
            .flatten(),
        Ok(None) => None,
        Err(("CANONICAL_GIT_BOUNDARY_REQUIRED", _)) => {
            assets::get_override_doc(&repo_root, "plugins/POLICY")
        }
        Err(_) => None,
    };
    let Some(policy_override) = policy_override else {
        return false;
    };

    hitl_disabled_in_policy(&policy_override, scope, level)
}

fn hitl_disabled_in_policy(policy_override: &str, scope: &str, level: RiskLevel) -> bool {
    let rules = parse_hitl_override_rules(policy_override);
    if rules.is_empty() {
        return false;
    }

    let mut best_match: Option<(usize, usize, HitlRuleAction)> = None;
    for (idx, rule) in rules.iter().enumerate() {
        if !rule_matches(rule, scope, level) {
            continue;
        }
        let specificity = rule_specificity(rule);
        let candidate = (specificity, idx, rule.action);
        match best_match {
            None => best_match = Some(candidate),
            Some((best_specificity, best_idx, _)) => {
                if specificity > best_specificity
                    || (specificity == best_specificity && idx > best_idx)
                {
                    best_match = Some(candidate);
                }
            }
        }
    }

    matches!(best_match, Some((_, _, HitlRuleAction::Disable)))
}

pub fn human_in_loop_required(
    store: &Store,
    scope: &str,
    level: RiskLevel,
    approval_required_by_policy: bool,
) -> bool {
    if !approval_required_by_policy {
        return false;
    }
    !is_hitl_disabled_by_override(store, scope, level)
}

pub(crate) fn trust_level_to_int(level: &str) -> i32 {
    match level {
        "untrusted" => 0,
        "basic" => 1,
        "verified" => 2,
        "core" => 3,
        _ => 1,
    }
}

pub fn is_read_only_operation(op_name: &str) -> bool {
    let read_suffixes = [
        ".get",
        ".list",
        ".search",
        ".graph",
        ".schema",
        ".map",
        ".check",
        ".status",
        ".summary",
        ".targets",
        ".presence",
        ".ownerships",
        ".categories",
        ".expertise",
    ];
    read_suffixes.iter().any(|s| op_name.ends_with(s))
        || op_name.ends_with(".init")
        || op_name.ends_with(".explain")
        || op_name == "policy.check"
        || op_name == "policy.list"
        || op_name == "policy.grant"
}

pub(crate) fn required_trust_for_operation(op_name: &str) -> &'static str {
    if op_name == "policy.control" {
        return "core";
    }
    if op_name.starts_with("federation.")
        && (op_name.contains("edit")
            || op_name.contains("supersede")
            || op_name.contains("deprecate")
            || op_name.contains("dispute")
            || op_name.contains("unlink")
            || op_name.contains("rebuild"))
    {
        return "verified";
    }
    if op_name.contains("archive")
        || op_name.contains("delete")
        || op_name.contains("purge")
        || op_name.contains("rebuild")
    {
        return "verified";
    }
    "basic"
}

fn risk_level_for_operation(op_name: &str) -> RiskLevel {
    if op_name == "todo.handoff"
        || op_name.contains("archive")
        || op_name.contains("delete")
        || op_name.contains("purge")
        || op_name.contains("rebuild")
        || op_name.contains("supersede")
        || op_name.contains("dispute")
        || op_name.contains("deprecate")
    {
        return RiskLevel::HIGH;
    }
    RiskLevel::LOW
}

fn risk_zone_for_operation(op_name: &str) -> &'static str {
    if op_name == "todo.handoff" {
        return "todo.handoff";
    }
    if op_name.starts_with("todo.") {
        return "todo.claim.exclusive";
    }
    if op_name.starts_with("federation.") {
        return "federation.mutate";
    }
    if op_name.starts_with("decide.") {
        return "decisioning.mutate";
    }
    if op_name == "policy.transition.consume_receipt" {
        return "control.mutate";
    }
    if op_name.starts_with("policy.") {
        return "policy.control";
    }
    if op_name.starts_with("aptitude.") {
        return "aptitude.mutate";
    }
    if op_name.starts_with("workspace.authoring.") {
        return "workspace.authoring";
    }
    "control.mutate"
}

fn configured_policy_project_root(root: &Path) -> PathBuf {
    // The shared datastore identifies its project policy even when a
    // container mounts the host config without the host Git metadata. Do not
    // substitute the workspace clone's config or search arbitrary ancestors.
    let project_root = root
        .parent()
        .filter(|parent| {
            root.file_name().is_some_and(|name| name == "data")
                && parent.file_name().is_some_and(|name| name == ".decapod")
        })
        .and_then(Path::parent)
        .unwrap_or(root);
    crate::core::workspace::get_main_repo_root(project_root)
        .unwrap_or_else(|_| project_root.to_path_buf())
}

fn configured_approval_categories(root: &Path) -> Result<Vec<String>, error::DecapodError> {
    configured_approval_categories_at_project(&configured_policy_project_root(root))
}

/// Resolve only the shared datastore's main-repository config. The digest is
/// evidence of the bytes used, not evidence of who edited them.
pub(crate) fn basic_shared_claim_policy_digest(
    root: &Path,
) -> Result<Option<String>, error::DecapodError> {
    use sha2::{Digest, Sha256};

    // Unlike the legacy approval-category lookup, this opt-in must never fall
    // back to a candidate workspace when the main repository cannot be located.
    let project_root = root
        .parent()
        .filter(|parent| {
            root.file_name().is_some_and(|name| name == "data")
                && parent.file_name().is_some_and(|name| name == ".decapod")
        })
        .and_then(Path::parent)
        .unwrap_or(root);
    let main_root = crate::core::workspace::get_main_repo_root(project_root).map_err(|_| {
        error::DecapodError::Config(
            "SHARED_CLAIM_POLICY_ROOT_UNAVAILABLE: cannot resolve the main repository".into(),
        )
    })?;
    // The workspace-path shortcut alone is not enough: verify the identified
    // host itself resolves to a main Git root rather than a guessed ancestor.
    let verified_root = crate::core::workspace::get_main_repo_root(&main_root).map_err(|_| {
        error::DecapodError::Config(
            "SHARED_CLAIM_POLICY_ROOT_UNAVAILABLE: cannot verify the main repository".into(),
        )
    })?;
    if main_root.canonicalize()? != verified_root.canonicalize()? {
        return Err(error::DecapodError::Config(
            "SHARED_CLAIM_POLICY_ROOT_UNAVAILABLE: inconsistent main repository".into(),
        ));
    }
    let path = main_root.join(".decapod/config.toml");
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error::DecapodError::IoError(error)),
        Ok(_) => {}
    }
    let (bytes, config, _revision, _proposal) =
        crate::core::db_maintenance::resolve_repository_policy(&main_root).map_err(
            |(code, message)| {
                error::DecapodError::Config(format!(
                    "SHARED_CLAIM_POLICY_INVALID: {code}: {message}"
                ))
            },
        )?;
    Ok(config
        .governance
        .allow_basic_shared_claims
        .then(|| format!("sha256:{:x}", Sha256::digest(&bytes))))
}

/// Resolve a human-authored exceptional permission from the main repository's
/// bounded, regular configuration. This is cooperative actor-label RBAC; it is
/// not cryptographic authentication and never establishes proof readiness.
pub(crate) fn authorize_rbac_exception(
    root: &Path,
    actor: &str,
    permission: &str,
) -> Result<String, error::DecapodError> {
    use sha2::{Digest, Sha256};

    if !matches!(
        permission,
        "todo.journal.repair" | "todo.legacy.reconcile" | "validate.bypass"
    ) {
        return Err(error::DecapodError::ValidationError(
            "RBAC_PERMISSION_UNKNOWN: no exceptional grant exists".into(),
        ));
    }
    let project_root = root
        .parent()
        .filter(|parent| {
            root.file_name().is_some_and(|name| name == "data")
                && parent.file_name().is_some_and(|name| name == ".decapod")
        })
        .and_then(Path::parent)
        .unwrap_or(root);
    let main_root = crate::core::workspace::get_main_repo_root(project_root).map_err(|_| {
        error::DecapodError::Config(
            "RBAC_POLICY_ROOT_UNAVAILABLE: cannot resolve main repository".into(),
        )
    })?;
    let verified_root = crate::core::workspace::get_main_repo_root(&main_root).map_err(|_| {
        error::DecapodError::Config(
            "RBAC_POLICY_ROOT_UNAVAILABLE: cannot verify main repository".into(),
        )
    })?;
    if main_root.canonicalize()? != verified_root.canonicalize()? {
        return Err(error::DecapodError::Config(
            "RBAC_POLICY_ROOT_UNAVAILABLE: inconsistent main repository".into(),
        ));
    }
    let (bytes, config, _revision, _proposal) =
        crate::core::db_maintenance::resolve_repository_policy(&main_root).map_err(
            |(code, message)| {
                error::DecapodError::Config(format!("RBAC_POLICY_INVALID: {code}: {message}"))
            },
        )?;
    if !config.governance.rbac.allows(actor, permission) {
        return Err(error::DecapodError::ValidationError(format!(
            "RBAC_PERMISSION_DENIED: actor '{actor}' lacks '{permission}' in the main repository .decapod/config.toml"
        )));
    }
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

pub(crate) fn configured_approval_categories_at_project(
    main_root: &Path,
) -> Result<Vec<String>, error::DecapodError> {
    let config_path = main_root.join(".decapod").join("config.toml");
    if !config_path.exists() {
        return Ok(Vec::new());
    }
    let config = if main_root.join(".git").exists() {
        crate::core::db_maintenance::resolve_repository_policy(main_root)
            .map(|(_, config, _, _)| config)
            .or_else(|(code, message)| {
                if code == "ACCEPTED_POLICY_ABSENT" {
                    // Verified first adoption has no accepted project-specific
                    // approval additions. Immutable kernel trust/risk/approval
                    // requirements still apply; candidate RBAC grants do not.
                    Ok(crate::cli::DecapodProjectConfig::default())
                } else {
                    Err((code, message))
                }
            })
            .map_err(|(code, message)| {
                error::DecapodError::Config(format!(
                    "Unable to load approval policy: {code}: {message}"
                ))
            })?
    } else {
        // Existing explicitly mounted host-policy profile: Git provenance is
        // supplied by its host boundary, not inferred from a candidate clone.
        crate::cli::DecapodProjectConfig::load(main_root).map_err(|e| {
            error::DecapodError::Config(format!("Unable to load approval policy: {e}"))
        })?
    };
    Ok(config.governance.approval_categories)
}

pub(crate) fn configured_approval_required(categories: &[String], op_name: &str) -> bool {
    categories.iter().any(|category| match category.as_str() {
        "destructive_operations" => {
            !op_name.contains("_internal")
                && !op_name.ends_with(".register")
                && (op_name.contains("archive")
                    || op_name.contains("delete")
                    || op_name.contains("purge")
                    || op_name.contains("rebuild")
                    || op_name.contains("supersede")
                    || op_name.contains("dispute")
                    || op_name.contains("deprecate"))
        }
        "policy_changes" => {
            op_name.starts_with("policy.") && op_name != "policy.transition.consume_receipt"
        }
        _ => false,
    })
}

fn zone_policy_from_todo(
    root: &Path,
    zone_name: &str,
) -> Result<Option<(String, bool)>, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_memoria_backed() {
        return Ok(None);
    }
    let todo_db = root.join(schemas::LOCAL_DB_NAME);
    if !todo_db.exists() {
        return Ok(None);
    }
    broker.with_conn(&todo_db, "policy", None, "policy.zone.get", |conn| {
        let has_risk_zones: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='risk_zones')",
                [],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if !has_risk_zones {
            return Ok(None);
        }
        let res = conn
            .query_row(
                "SELECT required_trust_level, requires_approval FROM risk_zones WHERE zone_name = ?1",
                params![zone_name],
                |row| {
                    let trust: String = row.get(0)?;
                    let requires_approval: i64 = row.get(1)?;
                    Ok((trust, requires_approval != 0))
                },
            )
            .optional()
            .map_err(error::DecapodError::StorageError)?;
        Ok(res)
    })
}

/// Existing local cooperative identity policy, shared with transactional handoff.
/// Reserved operator identities are not operating-system authentication.
pub(crate) fn actor_trust_level_on_conn(
    conn: &Connection,
    actor: &str,
) -> Result<String, error::DecapodError> {
    if matches!(actor, "decapod" | "cli" | "operator") {
        return Ok("core".to_string());
    }
    let level: Option<String> = conn
        .query_row(
            "SELECT trust_level FROM agents WHERE agent_id = ?1",
            [actor],
            |row| row.get(0),
        )
        .optional()?;
    Ok(level.unwrap_or_else(|| "basic".to_string()))
}

fn actor_trust_level_raw(root: &Path, actor: &str) -> Result<String, error::DecapodError> {
    if matches!(actor, "decapod" | "cli" | "operator") {
        return Ok("core".to_string());
    }
    let broker = DbBroker::new(root);
    if broker.is_memoria_backed() {
        return Ok("basic".to_string());
    }
    let todo_db = root.join(schemas::LOCAL_DB_NAME);
    if !todo_db.exists() {
        return Ok("basic".to_string());
    }
    broker.with_conn(&todo_db, "policy", None, "policy.trust.get", |conn| {
        actor_trust_level_on_conn(conn, actor)
    })
}

/// Find only live approvals bound to this exact target, without the legacy
/// command-wide fallback. The caller consumes these IDs in its transaction.
pub(crate) fn exact_target_approval_ids_on_conn(
    conn: &Connection,
    command: &str,
    target: &str,
) -> Result<Vec<String>, error::DecapodError> {
    let fingerprint = derive_fingerprint(command, Some(target), "global");
    let mut stmt = conn.prepare(
        "SELECT approval_id, expires_at FROM approvals WHERE scope='global' AND action_fingerprint=?1 ORDER BY approval_id LIMIT 65",
    )?;
    let rows = stmt.query_map([fingerprint], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let mut ids = Vec::new();
    let mut count = 0;
    for row in rows {
        let (id, expiry) = row?;
        count += 1;
        if count > 64 {
            return Err(error::DecapodError::ValidationError(
                "HANDOFF_APPROVAL_LIMIT: too many target approvals".into(),
            ));
        }
        let bounded = expiry.as_deref().and_then(parse_expiry).is_some_and(|end| {
            let now = now_iso()
                .trim_end_matches('Z')
                .parse::<i64>()
                .unwrap_or_default();
            end > now && end <= now.saturating_add(86_400)
        });
        if bounded && approval_expiry_is_live(expiry.as_deref()) {
            ids.push(id);
        }
    }
    Ok(ids)
}

pub fn enforce_broker_mutation_policy(
    root: &Path,
    actor: &str,
    op_name: &str,
) -> Result<(), error::DecapodError> {
    enforce_broker_mutation_policy_for_target(root, actor, op_name, None)
}

/// Enforce broker policy using the most specific resource target available.
/// Compatibility fallbacks apply only when the caller has no resource target.
pub fn enforce_broker_mutation_policy_for_target(
    root: &Path,
    actor: &str,
    op_name: &str,
    target: Option<&str>,
) -> Result<(), error::DecapodError> {
    if is_read_only_operation(op_name) {
        return Ok(());
    }

    let required_trust = required_trust_for_operation(op_name);
    let actor_trust = actor_trust_level_raw(root, actor)?;
    if trust_level_to_int(&actor_trust) < trust_level_to_int(required_trust) {
        if op_name == "policy.control" {
            return Err(error::DecapodError::PolicyDenied(format!(
                "Policy gate denied for '{op_name}': zone 'policy.control' requires trust '{required_trust}' (actor '{actor}' trust '{actor_trust}' < required '{required_trust}'). Agents cannot self-authorize policy transitions; present the bounded decision subject to a human maintainer and consume the resulting independently authenticated receipt via `decapod govern policy consume`."
            )));
        }
        return Err(error::DecapodError::PolicyDenied(format!(
            "Policy gate denied for '{op_name}': actor '{actor}' trust '{actor_trust}' < required '{required_trust}'"
        )));
    }

    let risk = risk_level_for_operation(op_name);
    let zone_name = risk_zone_for_operation(op_name);
    let configured_categories = configured_approval_categories(root)?;
    let approval_required = !configured_categories.is_empty()
        && configured_approval_required(&configured_categories, op_name);
    if approval_required {
        initialize_policy_db(root)?;
        let store = Store {
            kind: crate::core::store::StoreKind::Repo,
            root: root.to_path_buf(),
        };
        if !check_approval(&store, op_name, target.or(Some(op_name)), "global")? {
            return Err(error::DecapodError::PolicyDenied(format!(
                "Policy gate denied for '{op_name}': configured approval category requires human approval"
            )));
        }
    }
    if let Some((zone_trust, zone_requires_approval)) = zone_policy_from_todo(root, zone_name)? {
        if trust_level_to_int(&actor_trust) < trust_level_to_int(&zone_trust) {
            if zone_name == "policy.control" {
                return Err(error::DecapodError::PolicyDenied(format!(
                    "Policy gate denied for '{op_name}': zone '{zone_name}' requires trust '{zone_trust}' (actor '{actor}' trust '{actor_trust}' < required '{zone_trust}'). Agents cannot self-authorize policy transitions; present the bounded decision subject to a human maintainer and consume the resulting independently authenticated receipt via `decapod govern policy consume`."
                )));
            }
            return Err(error::DecapodError::PolicyDenied(format!(
                "Policy gate denied for '{op_name}': zone '{zone_name}' requires trust '{zone_trust}' (actor '{actor_trust}')"
            )));
        }
        if zone_requires_approval {
            let store = Store {
                kind: crate::core::store::StoreKind::Repo,
                root: root.to_path_buf(),
            };
            let high = matches!(risk, RiskLevel::HIGH | RiskLevel::CRITICAL);
            if human_in_loop_required(&store, zone_name, risk, high)
                && !check_approval(&store, zone_name, target.or(Some(zone_name)), "global")?
            {
                return Err(error::DecapodError::PolicyDenied(format!(
                    "Policy gate denied for '{op_name}': zone '{zone_name}' requires approval"
                )));
            }
        }
    }

    Ok(())
}

pub fn approve_action(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    actor: &str,
    scope: &str,
) -> Result<String, error::DecapodError> {
    approve_action_with_expiry(store, command, target_path, actor, scope, None)
}

pub fn approve_action_as(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    executing_principal: &str,
    approved_by: &str,
    scope: &str,
) -> Result<String, error::DecapodError> {
    approve_action_as_with_expiry(
        store,
        command,
        target_path,
        executing_principal,
        approved_by,
        scope,
        None,
    )
}

pub fn approve_action_with_expiry(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    actor: &str,
    scope: &str,
    expires_at: Option<&str>,
) -> Result<String, error::DecapodError> {
    approve_action_as_with_expiry(store, command, target_path, actor, actor, scope, expires_at)
}

/// Persist an explicit policy approval while keeping the authenticated
/// executing principal (`executing_principal`) strictly separate from the human
/// approval attribution (`approved_by`, supplied via `--actor`).
///
/// The broker authorizes and audits the write under `executing_principal`;
/// `approvals.actor` records `approved_by`.
pub fn approve_action_as_with_expiry(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    executing_principal: &str,
    approved_by: &str,
    scope: &str,
    expires_at: Option<&str>,
) -> Result<String, error::DecapodError> {
    let executing_principal = executing_principal.trim();
    if executing_principal.is_empty() {
        return Err(error::DecapodError::PolicyDenied(
            "Policy gate denied for 'policy.approve': authenticated executing principal is empty. Present the bounded decision subject to a human maintainer and consume the resulting independently authenticated receipt via `decapod govern policy consume`.".to_string(),
        ));
    }
    let approved_by = approved_by.trim();
    if approved_by.is_empty() || approved_by.eq_ignore_ascii_case("unknown") {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_ACTOR_INVALID: --actor must identify the approving maintainer, never 'unknown'".to_string(),
        ));
    }

    let broker = DbBroker::new(&store.root);
    let db_path = policy_db_path(&store.root);
    let approval_id = crate::core::ulid::new_ulid();
    let fingerprint = approval_fingerprint(command, target_path, scope);
    let now = now_iso();

    if let Some(expires_at) = expires_at {
        let expiry = parse_expiry(expires_at).ok_or_else(|| {
            error::DecapodError::ValidationError(
                "Approval expiry must be RFC3339 or epoch seconds with a trailing Z".to_string(),
            )
        })?;
        let now_secs = now.trim_end_matches('Z').parse::<i64>().unwrap_or_default();
        if expiry <= now_secs {
            return Err(error::DecapodError::ValidationError(
                "Approval expiry must be in the future".to_string(),
            ));
        }
    }

    if broker.is_memoria_backed() {
        use crate::core::state_backend::{PolicyApprovalRecord, PolicyGrantStore};
        enforce_broker_mutation_policy(&store.root, executing_principal, "policy.approve")?;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let rec = PolicyApprovalRecord {
            approval_id: approval_id.clone(),
            action_fingerprint: fingerprint,
            actor: approved_by.to_string(),
            ts: now,
            scope: scope.to_string(),
            expires_at: expires_at.map(str::to_string),
        };
        sidecar.record_approval(&rec)?;
        return Ok(approval_id);
    }

    broker.with_conn(
        &db_path,
        executing_principal,
        None,
        "policy.approve",
        |conn| {
            conn.execute(
                "INSERT INTO approvals(approval_id, action_fingerprint, actor, ts, scope, expires_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![approval_id, fingerprint, approved_by, now, scope, expires_at],
            )?;
            Ok(())
        },
    )?;

    Ok(approval_id)
}

fn expiry_after_seconds(seconds: u64) -> Result<String, error::DecapodError> {
    if seconds == 0 {
        return Err(error::DecapodError::ValidationError(
            "Approval lifetime must be greater than zero seconds".to_string(),
        ));
    }
    let now_secs = now_iso()
        .trim_end_matches('Z')
        .parse::<u64>()
        .unwrap_or_default();
    let expires_at = now_secs
        .checked_add(seconds)
        .filter(|expires_at| i64::try_from(*expires_at).is_ok())
        .ok_or_else(|| {
            error::DecapodError::ValidationError("Approval lifetime is too large".to_string())
        })?;
    Ok(format!("{expires_at}Z"))
}

fn parse_expiry(value: &str) -> Option<i64> {
    if let Some(epoch) = value.strip_suffix('Z')
        && let Ok(seconds) = epoch.parse()
    {
        return Some(seconds);
    }
    crate::core::time::parse_rfc3339(value)
        .ok()
        .map(|timestamp| timestamp.unix_timestamp())
}

pub(crate) fn approval_expiry_is_live(expiry: Option<&str>) -> bool {
    expiry.is_none_or(|expiry| {
        parse_expiry(expiry)
            .is_some_and(|seconds| seconds > time::OffsetDateTime::now_utc().unix_timestamp())
    })
}

pub fn revoke_approval(store: &Store, approval_id: &str) -> Result<bool, error::DecapodError> {
    revoke_approval_as(store, approval_id, "operator")
}

pub fn revoke_approval_as(
    store: &Store,
    approval_id: &str,
    executing_principal: &str,
) -> Result<bool, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    if broker.is_memoria_backed() {
        use crate::core::state_backend::PolicyGrantStore;
        enforce_broker_mutation_policy(&store.root, executing_principal, "policy.revoke")?;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        return sidecar.revoke_approval(approval_id);
    }
    let db_path = policy_db_path(&store.root);
    broker.with_conn(
        &db_path,
        executing_principal,
        None,
        "policy.revoke",
        |conn| {
            let changed = conn.execute(
                "DELETE FROM approvals WHERE approval_id = ?1",
                params![approval_id],
            )?;
            Ok(changed > 0)
        },
    )
}

pub fn check_approval(
    store: &Store,
    command: &str,
    target_path: Option<&str>,
    scope: &str,
) -> Result<bool, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    let fingerprint = approval_fingerprint(command, target_path, scope);
    if broker.is_memoria_backed() {
        use crate::core::state_backend::PolicyGrantStore;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let approvals = sidecar.list_approvals()?;
        let general_fingerprint = derive_fingerprint(command, None, scope);
        let now_secs = now_iso()
            .trim_end_matches('Z')
            .parse::<i64>()
            .unwrap_or_default();
        for rec in approvals {
            if rec.scope != scope {
                continue;
            }
            let fp_matches = rec.action_fingerprint == fingerprint
                || (target_path.is_some() && rec.action_fingerprint == general_fingerprint);
            if !fp_matches {
                continue;
            }
            match rec.expires_at.as_deref() {
                None => return Ok(true),
                Some(expiry) if parse_expiry(expiry).is_some_and(|exp| exp > now_secs) => {
                    return Ok(true);
                }
                Some(_) => {}
            }
        }
        return Ok(false);
    }
    let db_path = policy_db_path(&store.root);

    broker.with_conn(&db_path, "decapod", None, "policy.check", |conn| {
        approval_matches(conn, &fingerprint, command, target_path, scope)
    })
}

/// Check an approval using a caller-owned connection.
///
/// Transactional domain mutations must not open a second broker connection to
/// the canonical datastore while holding their write transaction. This helper
/// keeps the approval lookup on the same connection so the policy read remains
/// composable with Decapod's atomic state-plus-event mutation boundary.
pub fn check_approval_on_conn(
    conn: &Connection,
    command: &str,
    target_path: Option<&str>,
    scope: &str,
) -> Result<bool, error::DecapodError> {
    let fingerprint = approval_fingerprint(command, target_path, scope);
    approval_matches(conn, &fingerprint, command, target_path, scope)
}

/// Read-only continuation check using the same trust/category/zone rules as
/// broker mutation. The caller owns the canonical shared-store connection;
/// absent schema is never initialized and this function never issues a grant.
/// Returned IDs are the concrete live records on which this observation relied.
pub(crate) fn continuation_policy_on_conn(
    conn: &Connection,
    actor: &str,
    operation: &str,
    target: &str,
    config_text: Option<&str>,
    override_text: Option<&str>,
) -> Result<Vec<String>, error::DecapodError> {
    let exists = |table: &str| -> Result<bool, error::DecapodError> {
        Ok(conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .is_some())
    };
    let actor_trust = if matches!(actor, "decapod" | "cli" | "operator") {
        "core".to_string()
    } else if exists("agents")? {
        conn.query_row(
            "SELECT substr(trust_level,1,513) FROM agents WHERE agent_id=?1",
            [actor],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_else(|| "basic".into())
    } else {
        "basic".into()
    };
    let deny = || {
        error::DecapodError::ValidationError(
            "EXECUTION_POLICY_DENIED: current actor does not meet continuation policy".into(),
        )
    };
    if actor.trim().is_empty()
        || actor_trust.len() > 512
        || trust_level_to_int(&actor_trust)
            < trust_level_to_int(required_trust_for_operation(operation))
    {
        return Err(deny());
    }
    let categories = config_text
        .map(|text| {
            toml::from_str::<crate::cli::DecapodProjectConfig>(text)
                .map(|config| config.governance.approval_categories)
                .map_err(|_| {
                    error::DecapodError::Config(
                        "EXECUTION_POLICY_INVALID: captured policy configuration is invalid".into(),
                    )
                })
        })
        .transpose()?
        .unwrap_or_default();
    let policy_override = override_text
        .map(|text| assets::override_doc_from_text(text, "plugins/POLICY"))
        .transpose()
        .map_err(|_| {
            error::DecapodError::Config(
                "EXECUTION_POLICY_INVALID: captured override structure is invalid".into(),
            )
        })?
        .flatten();
    let mut requirements = Vec::new();
    if configured_approval_required(&categories, operation) {
        requirements.push(operation.to_string());
    }
    let zone = risk_zone_for_operation(operation);
    if exists("risk_zones")? {
        let policy = conn.query_row("SELECT substr(required_trust_level,1,513), requires_approval FROM risk_zones WHERE zone_name=?1", [zone], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))).optional()?;
        if let Some((trust, requires_approval)) = policy {
            if trust.len() > 512 || trust_level_to_int(&actor_trust) < trust_level_to_int(&trust) {
                return Err(deny());
            }
            let risk = risk_level_for_operation(operation);
            let high = matches!(risk, RiskLevel::HIGH | RiskLevel::CRITICAL);
            let hitl = high
                && !policy_override
                    .as_deref()
                    .is_some_and(|text| hitl_disabled_in_policy(text, zone, risk));
            if requires_approval != 0 && hitl {
                requirements.push(zone.to_string());
            }
        }
    }
    if requirements.is_empty() {
        return Ok(Vec::new());
    }
    if !exists("approvals")? {
        return Err(error::DecapodError::ValidationError(
            "EXECUTION_APPROVAL_MISSING: policy requires unavailable approval authority".into(),
        ));
    }
    let mut required_ids = Vec::new();
    for action in requirements {
        let exact = approval_fingerprint(&action, Some(target), "global");
        let general = derive_fingerprint(&action, None, "global");
        // Limit before materialization; unsupported oversized authority fails.
        let mut statement = conn.prepare("SELECT substr(approval_id,1,129), substr(expires_at,1,129) FROM approvals WHERE scope='global' AND (action_fingerprint=?1 OR action_fingerprint=?2) ORDER BY approval_id LIMIT 65")?;
        let records = statement
            .query_map(params![exact, general], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if records.len() > 64 {
            return Err(error::DecapodError::ValidationError(
                "EXECUTION_APPROVAL_LIMIT: applicable approval inventory exceeds bound".into(),
            ));
        }
        if records.iter().any(|(id, expiry)| {
            id.len() > 128 || expiry.as_ref().is_some_and(|value| value.len() > 128)
        }) {
            return Err(error::DecapodError::ValidationError(
                "EXECUTION_APPROVAL_LIMIT: approval field exceeds bound".into(),
            ));
        }
        let id = records.into_iter().find(|(_, expiry)| approval_expiry_is_live(expiry.as_deref()))
            .map(|(id, _)| id).ok_or_else(|| error::DecapodError::ValidationError("EXECUTION_APPROVAL_MISSING: current policy requires a live applicable approval".into()))?;
        required_ids.push(id);
    }
    required_ids.sort();
    required_ids.dedup();
    Ok(required_ids)
}

/// Return the existing policy action whose grant can cover this continuation.
/// A zone grant is applicable only to operations mapped to that same zone.
pub(crate) fn continuation_approval_action<'a>(
    operation: &'a str,
    target: &str,
    scope: &str,
    fingerprint: &str,
) -> Option<&'a str> {
    if scope != "global" {
        return None;
    }
    [operation, risk_zone_for_operation(operation)]
        .into_iter()
        .find(|action| {
            fingerprint == approval_fingerprint(action, Some(target), scope)
                || fingerprint == derive_fingerprint(action, None, scope)
        })
}

fn approval_matches(
    conn: &Connection,
    fingerprint: &str,
    command: &str,
    target_path: Option<&str>,
    scope: &str,
) -> Result<bool, error::DecapodError> {
    let general_fingerprint = derive_fingerprint(command, None, scope);
    let now = now_iso();
    let now_secs = now.trim_end_matches('Z').parse::<i64>().unwrap_or_default();
    let mut stmt = conn.prepare(
        "SELECT expires_at FROM approvals WHERE scope = ?3 AND (action_fingerprint = ?1 OR (?2 IS NOT NULL AND action_fingerprint = ?2))",
    )?;
    let rows = stmt.query_map(
        params![
            fingerprint,
            target_path.map(|_| general_fingerprint.as_str()),
            scope
        ],
        |row| row.get::<_, Option<String>>(0),
    )?;
    for row in rows {
        match row? {
            None => return Ok(true),
            Some(expiry) if parse_expiry(&expiry).is_some_and(|expiry| expiry > now_secs) => {
                return Ok(true);
            }
            Some(_) => {}
        }
    }
    Ok(false)
}

/// Verify an independently authenticated human decision receipt fail-closed BEFORE
/// persisting, then record the 5-way separated approval receipt in `.decapod/data/decapod.db`.
///
/// Executable by any `basic`-trust agent because authority comes exclusively from
/// cryptographic / GitHub PR / Darkmatter verification of the human decision,
/// never from the requesting or executing agent identity (#2294).
#[allow(clippy::too_many_arguments)]
pub fn consume_transition_receipt_in_workspace(
    store: &Store,
    workspace: &Path,
    requesting_agent: &str,
    explicit_transition_id: Option<&str>,
    scope: &str,
    receipt: Option<&str>,
    github_pr: Option<u64>,
    cloud_lookup: bool,
    cloud_decision_id: Option<&str>,
    cloud_request_id: Option<&str>,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    use crate::core::repository_profile::transition_approval;

    let caller = requesting_agent.trim();
    if caller.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "POLICY_CONSUME_CALLER_INVALID: requesting agent identity must not be empty".into(),
        ));
    }
    let carrier_count = usize::from(receipt.is_some())
        + usize::from(github_pr.is_some())
        + usize::from(cloud_lookup)
        + usize::from(cloud_decision_id.is_some())
        + usize::from(cloud_request_id.is_some());
    if carrier_count != 1 {
        return Err(error::DecapodError::ValidationError(
            "POLICY_CONSUME_CARRIER_REQUIRED: specify exactly one receipt carrier: --receipt <path-or-json>, --github-pr <number>, --cloud-lookup, --cloud-decision-id <uuid>, or --cloud-request-id <uuid>".into(),
        ));
    }

    let subject = transition_approval::resolve_current_transition_subject(
        workspace,
        scope,
        explicit_transition_id,
    )?;

    // Fail-closed verification BEFORE opening or mutating canonical DB state.
    let verified = if let Some(receipt_arg) = receipt {
        transition_approval::verify_signed_receipt_input(
            workspace,
            &subject,
            scope,
            receipt_arg,
            false,
        )?
    } else if let Some(pr_number) = github_pr {
        transition_approval::verify_github_pr_review(workspace, &subject, scope, pr_number, None)?
    } else if let Some(request_id) = cloud_request_id {
        transition_approval::verify_cloud_consent_request_receipt(
            workspace, &subject, scope, request_id,
        )?
    } else if let Some(decision_id) = cloud_decision_id {
        transition_approval::verify_cloud_receipt(workspace, &subject, scope, Some(decision_id))?
    } else {
        transition_approval::verify_cloud_receipt(workspace, &subject, scope, None)?
    };

    // Cloud-backend repositories verify Cloud governance decisions directly against
    // the remote control plane on every validation run and must not create or rely
    // on local SQLite state for Cloud decisions (#2322).
    if DbBroker::new(&store.root).is_cloud()
        && verified.authority_basis == "cloud_governance_decision"
    {
        return build_cloud_consumed_receipt(caller, caller, &verified);
    }
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{
            PolicyApprovalRecord, PolicyGrantStore, PolicyTransitionReceiptState,
        };
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let mut receipt = build_cloud_consumed_receipt(caller, caller, &verified)?;
        receipt.signed_envelope_json = verified.signed_envelope_json.clone();
        receipt.github_pr_number = verified.github_pr_number;
        receipt.github_review_id = verified.github_review_id;
        let normalized_tid = verified.transition_id.trim().to_ascii_lowercase();
        let rec = PolicyApprovalRecord {
            approval_id: receipt.approval_id.clone(),
            action_fingerprint: normalized_tid.clone(),
            actor: verified.human_decision_maker.clone(),
            ts: now_iso(),
            scope: scope.to_string(),
            expires_at: Some(format!("{}Z", verified.expires_at_epoch)),
        };
        let receipt_json = serde_json::to_string(&receipt)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let receipt_state = PolicyTransitionReceiptState {
            receipt_digest: receipt.receipt_digest.clone(),
            transition_id: normalized_tid,
            approval_id: receipt.approval_id.clone(),
            scope: scope.to_string(),
            single_use: false,
            consumed_at: now_iso(),
            revoked_at: None,
            receipt_json,
        };
        sidecar.consume_transition_receipt_cas(&receipt_state, Some(&rec))?;
        return Ok(receipt);
    }

    persist_verified_transition_receipt_with_payload(store, caller, caller, &verified, None)
}

#[allow(clippy::too_many_arguments)]
fn run_contract_transition_cli_in_workspace(
    store: &Store,
    workspace: &Path,
    caller: &str,
    command: ContractTransitionSubcommand,
) -> Result<(), error::DecapodError> {
    use crate::core::repository_profile::transition_approval;

    match command {
        ContractTransitionSubcommand::Prepare {
            paths,
            reason,
            format,
        } => {
            let subject = transition_approval::prepare_contract_transition_subject(
                workspace, &paths, &reason,
            )?;
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&subject).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing contract transition subject: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    println!(
                        "Layer B Contract Transition Subject (read-only; grants no authority)"
                    );
                    println!("Scope: {}", subject.scope);
                    println!("Repository: {}", subject.repo);
                    println!("Transition ID: {}", subject.transition_id);
                    println!("Accepted Base SHA: {}", subject.accepted_base_sha);
                    println!("Candidate Head SHA: {}", subject.candidate_head_sha);
                    println!("Reason: {}", subject.reason);
                    println!("Retired Verifiers:");
                    for entry in &subject.retired_verifiers {
                        println!("  - {} ({})", entry.path, entry.candidate_sha256);
                    }
                    println!(
                        "Zero-CLI Pre-PR Approval: ask a repo maintainer (ADMIN/MAINTAIN/WRITE) to post an explicit approval comment referencing Transition ID {} on the tracked GitHub issue, then consume with `decapod govern policy contract-transition consume --github-issue <ISSUE_NUMBER> --path <PATH>... --reason \"<REASON>\"`.",
                        subject.transition_id
                    );
                }
            }
            Ok(())
        }
        ContractTransitionSubcommand::Sign {
            key_id,
            private_key,
            paths,
            reason,
            expires_in_seconds,
            output,
            format,
        } => {
            let caller_opt = (!caller.trim().is_empty()
                && !caller.trim().eq_ignore_ascii_case("unknown"))
            .then_some(caller);
            let envelope = transition_approval::sign_contract_transition_envelope(
                workspace,
                &key_id,
                &private_key,
                &paths,
                &reason,
                expires_in_seconds,
                caller_opt,
            )?;
            let serialized = serde_json::to_string_pretty(&envelope).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "failed serializing signed contract transition receipt: {e}"
                ))
            })?;
            if let Some(out_path) = output {
                if let Some(parent) = out_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&out_path, format!("{serialized}\n"))?;
                println!(
                    "Signed contract transition receipt written to {} (transition_id: {})",
                    out_path.display(),
                    envelope.transition_id
                );
            } else {
                match format {
                    GrantOutputFormat::Json => println!("{serialized}"),
                    GrantOutputFormat::Text => {
                        println!("Signed Contract Transition Receipt");
                        println!("Key ID: {}", envelope.key_id);
                        println!("Transition ID: {}", envelope.transition_id);
                        println!("Accepted Base SHA: {}", envelope.accepted_base_sha);
                        println!("Reason: {}", envelope.reason);
                        println!("{serialized}");
                    }
                }
            }
            Ok(())
        }
        ContractTransitionSubcommand::Consume {
            receipt,
            github_issue,
            github_pr,
            cloud_lookup,
            cloud_decision_id,
            paths,
            reason,
            format,
        } => {
            let consumed = consume_contract_transition_receipt_with_carriers(
                store,
                workspace,
                caller,
                ContractTransitionConsumeCarriers {
                    receipt: receipt.as_deref(),
                    github_pr,
                    github_issue,
                    cloud_lookup,
                    cloud_decision_id: cloud_decision_id.as_deref(),
                },
                &paths,
                reason.as_deref(),
            )?;
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&consumed).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing consumed contract transition receipt: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    println!(
                        "Contract Transition Receipt Consumed (ID: {})",
                        consumed.approval_id
                    );
                    println!("Requesting Agent: {}", consumed.requesting_agent);
                    println!("Authorizing Principal: {}", consumed.human_decision_maker);
                    println!("Authority Basis: {}", consumed.authority_basis);
                    println!("Transition ID: {}", consumed.decision_subject.transition_id);
                    println!("Accepted Base SHA: {}", consumed.decision_subject.base_sha);
                    if let Some(payload) = &consumed.contract_transition {
                        println!("Reason: {}", payload.reason);
                        for entry in &payload.retired_verifiers {
                            println!("  Retired: {} ({})", entry.path, entry.candidate_sha256);
                        }
                    }
                    println!("ExpiresAt: {}", consumed.expires_at);
                }
            }
            Ok(())
        }
        ContractTransitionSubcommand::Status { format } => {
            let branch = crate::core::workspace::resolve_base_branch(workspace, None);
            let base_ref =
                crate::core::workspace::base_ref_for_branch(workspace, &branch).ok_or_else(
                    || {
                        error::DecapodError::ValidationError(format!(
                            "POLICY_APPROVAL_BASE_UNAVAILABLE: could not resolve accepted base ref for branch '{branch}'"
                        ))
                    },
                )?;
            let base_sha = transition_approval::git_rev_text(
                workspace,
                &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
            )?
            .to_ascii_lowercase();
            let head_sha = transition_approval::git_rev_text(
                workspace,
                &["rev-parse", "--verify", "HEAD^{commit}"],
            )?
            .to_ascii_lowercase();
            let (applied, rejected) =
                crate::core::repository_profile::inspect_persisted_contract_transitions(
                    workspace, &base_sha, &head_sha,
                );
            let summary = serde_json::json!({
                "schema": "decapod.contract-transition-status.v1",
                "scope": transition_approval::CONTRACT_TRANSITION_SCOPE,
                "accepted_base_sha": base_sha,
                "candidate_head_sha": head_sha,
                "active_transitions": applied,
                "rejected_transitions": rejected,
            });
            match format {
                GrantOutputFormat::Json => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&summary).map_err(|e| {
                            error::DecapodError::ValidationError(format!(
                                "failed serializing contract transition status: {e}"
                            ))
                        })?
                    );
                }
                GrantOutputFormat::Text => {
                    println!("Layer B Contract Transitions (base={base_sha}, head={head_sha})");
                    println!("Active verified transitions: {}", applied.len());
                    for t in &applied {
                        println!(
                            "  - {} by {} ({}) reason='{}'",
                            t.transition_id, t.authorizing_principal, t.authority_basis, t.reason
                        );
                        for entry in &t.retired_verifiers {
                            println!("      {} ({})", entry.path, entry.candidate_sha256);
                        }
                    }
                    if !rejected.is_empty() {
                        println!("Rejected/stale persisted transitions: {}", rejected.len());
                        for note in &rejected {
                            println!("  - {note}");
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

/// Receipt carriers supported by `decapod govern policy contract-transition consume` (#2818, #2882).
#[derive(Debug, Default, Clone, Copy)]
pub struct ContractTransitionConsumeCarriers<'a> {
    pub receipt: Option<&'a str>,
    pub github_pr: Option<u64>,
    pub github_issue: Option<u64>,
    pub cloud_lookup: bool,
    pub cloud_decision_id: Option<&'a str>,
}

/// Fail-closed verification & persistence of an independently authenticated owner
/// Layer B contract-transition decision receipt (#2818).
#[allow(clippy::too_many_arguments)]
pub fn consume_contract_transition_receipt_in_workspace(
    store: &Store,
    workspace: &Path,
    requesting_agent: &str,
    receipt: Option<&str>,
    github_pr: Option<u64>,
    cloud_lookup: bool,
    cloud_decision_id: Option<&str>,
    paths: &[String],
    reason: Option<&str>,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    consume_contract_transition_receipt_with_carriers(
        store,
        workspace,
        requesting_agent,
        ContractTransitionConsumeCarriers {
            receipt,
            github_pr,
            github_issue: None,
            cloud_lookup,
            cloud_decision_id,
        },
        paths,
        reason,
    )
}

/// Fail-closed verification & persistence of an independently authenticated owner
/// Layer B contract-transition decision receipt across all supported carriers
/// (`--github-issue`, `--github-pr`, `--cloud-decision-id`, `--cloud-lookup`,
/// and legacy Ed25519 `--receipt`) (#2818, #2882).
pub fn consume_contract_transition_receipt_with_carriers(
    store: &Store,
    workspace: &Path,
    requesting_agent: &str,
    carriers: ContractTransitionConsumeCarriers<'_>,
    paths: &[String],
    reason: Option<&str>,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    use crate::core::repository_profile::transition_approval;

    let caller = requesting_agent.trim();
    if caller.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "POLICY_CONSUME_CALLER_INVALID: requesting agent identity must not be empty".into(),
        ));
    }
    let carrier_count = usize::from(carriers.receipt.is_some())
        + usize::from(carriers.github_issue.is_some())
        + usize::from(carriers.github_pr.is_some())
        + usize::from(carriers.cloud_lookup)
        + usize::from(carriers.cloud_decision_id.is_some());
    if carrier_count != 1 {
        return Err(error::DecapodError::ValidationError(
            "CONTRACT_TRANSITION_CARRIER_REQUIRED: specify exactly one receipt carrier: --github-issue <number>, --github-pr <number>, --cloud-lookup, --cloud-decision-id <uuid>, or --receipt <path-or-json>".into(),
        ));
    }

    let (verified, payload) = if let Some(receipt_arg) = carriers.receipt {
        let branch = crate::core::workspace::resolve_base_branch(workspace, None);
        let base_ref =
            crate::core::workspace::base_ref_for_branch(workspace, &branch).ok_or_else(|| {
                error::DecapodError::ValidationError(format!(
                    "POLICY_APPROVAL_BASE_UNAVAILABLE: could not resolve accepted base ref for branch '{branch}'"
                ))
            })?;
        let base_sha = transition_approval::git_rev_text(
            workspace,
            &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
        )?
        .to_ascii_lowercase();
        let head_sha = transition_approval::git_rev_text(
            workspace,
            &["rev-parse", "--verify", "HEAD^{commit}"],
        )?
        .to_ascii_lowercase();
        transition_approval::verify_signed_contract_transition_input(
            workspace,
            &base_sha,
            &head_sha,
            receipt_arg,
            Some(caller),
            false,
        )?
    } else {
        let why = reason.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "CONTRACT_TRANSITION_REASON_REQUIRED: --reason and --path are required with --github-issue / --github-pr / --cloud-decision-id / --cloud-lookup".into(),
            )
        })?;
        let prepared =
            transition_approval::prepare_contract_transition_subject(workspace, paths, why)?;
        let subject = transition_approval::ResolvedTransitionSubject {
            repo: prepared.repo.clone(),
            base_sha: prepared.accepted_base_sha.clone(),
            head_sha: prepared.candidate_head_sha.clone(),
            tree_oid: prepared.tree_oid.clone(),
            transition_id: prepared.transition_id.clone(),
        };
        let verified = if let Some(issue_number) = carriers.github_issue {
            transition_approval::verify_github_issue_comment(
                workspace,
                &subject,
                transition_approval::CONTRACT_TRANSITION_SCOPE,
                issue_number,
                None,
                Some(caller),
            )?
        } else if let Some(pr_number) = carriers.github_pr {
            transition_approval::verify_github_pr_review(
                workspace,
                &subject,
                transition_approval::CONTRACT_TRANSITION_SCOPE,
                pr_number,
                None,
            )?
        } else if let Some(decision_id) = carriers.cloud_decision_id {
            transition_approval::verify_cloud_receipt(
                workspace,
                &subject,
                transition_approval::CONTRACT_TRANSITION_SCOPE,
                Some(decision_id),
            )?
        } else {
            transition_approval::verify_cloud_receipt(
                workspace,
                &subject,
                transition_approval::CONTRACT_TRANSITION_SCOPE,
                None,
            )?
        };
        transition_approval::validate_human_authorizing_principal(
            &verified.human_decision_maker,
            &verified.authority_basis,
            Some(caller),
        )?;
        let payload = transition_approval::DualRootContractTransitionPayload {
            schema: transition_approval::CONTRACT_TRANSITION_SCHEMA.to_string(),
            accepted_base_sha: prepared.accepted_base_sha,
            retired_verifiers: prepared.retired_verifiers,
            reason: prepared.reason,
        };
        (verified, payload)
    };

    if DbBroker::new(&store.root).is_cloud()
        && verified.authority_basis == "cloud_governance_decision"
    {
        return build_cloud_consumed_receipt_with_payload(caller, caller, &verified, Some(payload));
    }
    if DbBroker::new(&store.root).is_memoria_backed() {
        use crate::core::state_backend::{
            PolicyApprovalRecord, PolicyGrantStore, PolicyTransitionReceiptState,
        };
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let mut receipt =
            build_cloud_consumed_receipt_with_payload(caller, caller, &verified, Some(payload))?;
        receipt.signed_envelope_json = verified.signed_envelope_json.clone();
        receipt.github_pr_number = verified.github_pr_number;
        receipt.github_review_id = verified.github_review_id;
        receipt.github_issue_number = verified.github_issue_number;
        receipt.github_comment_id = verified.github_comment_id;
        let normalized_tid = verified.transition_id.trim().to_ascii_lowercase();
        let rec = PolicyApprovalRecord {
            approval_id: receipt.approval_id.clone(),
            action_fingerprint: normalized_tid.clone(),
            actor: verified.human_decision_maker.clone(),
            ts: now_iso(),
            scope: verified.scope.clone(),
            expires_at: Some(format!("{}Z", verified.expires_at_epoch)),
        };
        let receipt_json = serde_json::to_string(&receipt)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
        let receipt_state = PolicyTransitionReceiptState {
            receipt_digest: receipt.receipt_digest.clone(),
            transition_id: normalized_tid,
            approval_id: receipt.approval_id.clone(),
            scope: verified.scope.clone(),
            single_use: false,
            consumed_at: now_iso(),
            revoked_at: None,
            receipt_json,
        };
        sidecar.consume_transition_receipt_cas(&receipt_state, Some(&rec))?;
        return Ok(receipt);
    }

    persist_verified_transition_receipt_with_payload(
        store,
        caller,
        caller,
        &verified,
        Some(payload),
    )
}

fn build_cloud_consumed_receipt(
    requesting_agent: &str,
    executing_principal: &str,
    verified: &crate::core::repository_profile::transition_approval::VerifiedReceiptDetails,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    build_cloud_consumed_receipt_with_payload(requesting_agent, executing_principal, verified, None)
}

fn build_cloud_consumed_receipt_with_payload(
    requesting_agent: &str,
    executing_principal: &str,
    verified: &crate::core::repository_profile::transition_approval::VerifiedReceiptDetails,
    contract_transition: Option<
        crate::core::repository_profile::transition_approval::DualRootContractTransitionPayload,
    >,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();
    if verified.expires_at_epoch <= now_secs {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_RECEIPT_EXPIRED: verified decision receipt has already expired".into(),
        ));
    }
    if verified.human_decision_maker.trim().is_empty()
        || verified
            .human_decision_maker
            .trim()
            .eq_ignore_ascii_case("unknown")
    {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_HUMAN_MAKER_INVALID: receipt lacks an authenticated human decision maker".into(),
        ));
    }
    let approval_id = verified
        .cloud_decision_id
        .as_deref()
        .map(|id| format!("cloud:{id}"))
        .unwrap_or_else(crate::core::ulid::new_ulid);
    let resulting_effect = if contract_transition.is_some() {
        "dual_root_contract_transition_admitted".to_string()
    } else {
        "policy_transition_admitted".to_string()
    };
    Ok(ConsumedTransitionReceipt {
        schema: CONSUMED_RECEIPT_SCHEMA.to_string(),
        approval_id,
        requesting_agent: requesting_agent.to_string(),
        executing_principal: executing_principal.to_string(),
        human_decision_maker: verified.human_decision_maker.clone(),
        authority_basis: verified.authority_basis.clone(),
        decision_subject: TransitionDecisionSubject {
            scope: verified.scope.clone(),
            repo: verified.repo.clone(),
            base_sha: verified.base_sha.clone(),
            head_sha: verified.head_sha.clone(),
            tree_oid: verified.tree_oid.clone(),
            transition_id: verified.transition_id.trim().to_ascii_lowercase(),
        },
        resulting_effect,
        issued_at: format!("{}Z", verified.issued_at_epoch),
        expires_at: format!("{}Z", verified.expires_at_epoch),
        receipt_digest: verified.receipt_digest.clone(),
        signed_envelope_json: None,
        cloud_decision_id: verified.cloud_decision_id.clone(),
        github_pr_number: None,
        github_review_id: None,
        github_issue_number: None,
        github_comment_id: None,
        contract_transition,
    })
}
/// Persist an already-verified transition decision receipt into `.decapod/data/decapod.db`
/// with strict 5-way separation (`requesting_agent`, `executing_principal`,
/// `human_decision_maker`, `decision_subject`, `resulting_effect`), rejecting
/// replay of previously revoked receipts fail-closed.
fn persist_verified_transition_receipt_with_payload(
    store: &Store,
    requesting_agent: &str,
    executing_principal: &str,
    verified: &crate::core::repository_profile::transition_approval::VerifiedReceiptDetails,
    contract_transition: Option<
        crate::core::repository_profile::transition_approval::DualRootContractTransitionPayload,
    >,
) -> Result<ConsumedTransitionReceipt, error::DecapodError> {
    let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();
    if verified.expires_at_epoch <= now_secs {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_RECEIPT_EXPIRED: verified decision receipt has already expired".into(),
        ));
    }
    if verified.human_decision_maker.trim().is_empty()
        || verified
            .human_decision_maker
            .trim()
            .eq_ignore_ascii_case("unknown")
    {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_HUMAN_MAKER_INVALID: receipt lacks an authenticated human decision maker".into(),
        ));
    }

    crate::core::todo::initialize_todo_db(&store.root)?;
    initialize_policy_db(&store.root)?;

    let broker = DbBroker::new(&store.root);
    let db_path = policy_db_path(&store.root);
    let now = now_iso();
    let issued_at = format!("{}Z", verified.issued_at_epoch);
    let expires_at = format!("{}Z", verified.expires_at_epoch);
    let normalized_tid = verified.transition_id.trim().to_ascii_lowercase();

    broker.with_conn(
        &db_path,
        executing_principal,
        None,
        "policy.transition.consume_receipt",
        |conn| {
            // Check prior consumption of this exact receipt digest:
            // - If previously consumed and still present in `approvals`, return idempotently.
            // - If previously consumed and deleted from `approvals` (revoked), reject replay fail-closed!
            let prior = consumed_transition_receipts_on_conn(conn, &normalized_tid)?;
            for existing in prior {
                if existing.receipt_digest == verified.receipt_digest {
                    let still_active: bool = conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM approvals WHERE approval_id = ?1)",
                            params![existing.approval_id],
                            |row| row.get(0),
                        )
                        .unwrap_or(false);
                    if !still_active {
                        return Err(error::DecapodError::ValidationError(format!(
                            "POLICY_APPROVAL_RECEIPT_REVOKED: decision receipt '{}' was previously revoked and cannot be replayed",
                            verified.receipt_digest
                        )));
                    }
                    return Ok(existing);
                }
            }

            let approval_id = crate::core::ulid::new_ulid();
            let resulting_effect = if contract_transition.is_some() {
                "dual_root_contract_transition_admitted".to_string()
            } else {
                "policy_transition_admitted".to_string()
            };
            let consumed = ConsumedTransitionReceipt {
                schema: CONSUMED_RECEIPT_SCHEMA.to_string(),
                approval_id: approval_id.clone(),
                requesting_agent: requesting_agent.to_string(),
                executing_principal: executing_principal.to_string(),
                human_decision_maker: verified.human_decision_maker.clone(),
                authority_basis: verified.authority_basis.clone(),
                decision_subject: TransitionDecisionSubject {
                    scope: verified.scope.clone(),
                    repo: verified.repo.clone(),
                    base_sha: verified.base_sha.clone(),
                    head_sha: verified.head_sha.clone(),
                    tree_oid: verified.tree_oid.clone(),
                    transition_id: normalized_tid.clone(),
                },
                resulting_effect,
                issued_at,
                expires_at: expires_at.clone(),
                receipt_digest: verified.receipt_digest.clone(),
                signed_envelope_json: verified.signed_envelope_json.clone(),
                cloud_decision_id: verified.cloud_decision_id.clone(),
                github_pr_number: verified.github_pr_number,
                github_review_id: verified.github_review_id,
                github_issue_number: verified.github_issue_number,
                github_comment_id: verified.github_comment_id,
                contract_transition,
            };

            conn.execute(
                "INSERT INTO approvals(approval_id, action_fingerprint, actor, ts, scope, expires_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    approval_id,
                    normalized_tid,
                    consumed.human_decision_maker,
                    now,
                    verified.scope,
                    expires_at
                ],
            )?;

            let event_val = serde_json::json!({
                "event_type": "policy.transition.receipt_consumed",
                "actor": executing_principal,
                "ts": now,
                "transition_id": normalized_tid,
                "receipt": &consumed,
            });
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::ASSURANCE,
                &event_val,
            )?;

            Ok(consumed)
        },
    )
}

/// Return active, non-expired, non-revoked `(approval_id, action_fingerprint)` pairs
/// for `scope` on a caller-owned read-only connection (bounded to 64 rows).
pub fn live_approvals_for_scope_on_conn(
    conn: &Connection,
    scope: &str,
) -> Result<Vec<(String, String)>, error::DecapodError> {
    let table_exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approvals'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if !table_exists {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT approval_id, action_fingerprint, actor, expires_at FROM approvals WHERE scope = ?1 ORDER BY ts DESC, approval_id DESC LIMIT 65",
    )?;
    let rows = stmt
        .query_map(params![scope], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.len() > 64 {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_LIMIT: scoped approval inventory exceeds bound".into(),
        ));
    }
    Ok(rows
        .into_iter()
        .filter(|(_, fp, actor, expires_at)| {
            let actor = actor.trim();
            fp.len() == 64
                && fp.bytes().all(|b| b.is_ascii_hexdigit())
                && !actor.is_empty()
                && !actor.eq_ignore_ascii_case("unknown")
                && expires_at
                    .as_deref()
                    .is_some_and(|exp| approval_expiry_is_live(Some(exp)))
        })
        .map(|(id, fp, _, _)| (id, fp.to_ascii_lowercase()))
        .collect())
}

/// Return active, non-expired, non-revoked `(approval_id, action_fingerprint)` pairs
/// for `scope` from `<repo>.decapod` Plane 3 policy grants (zero SQLite access).
pub fn live_approvals_for_scope_state(
    store_root: &Path,
    scope: &str,
) -> Result<Vec<(String, String)>, error::DecapodError> {
    use crate::core::state_backend::PolicyGrantStore;
    let sidecar = crate::core::state_runtime::open_sidecar_for_store(store_root)?;
    let approvals = sidecar.list_approvals()?;
    Ok(approvals
        .into_iter()
        .filter(|rec| {
            let actor = rec.actor.trim();
            rec.scope == scope
                && rec.action_fingerprint.len() == 64
                && rec
                    .action_fingerprint
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
                && !actor.is_empty()
                && !actor.eq_ignore_ascii_case("unknown")
                && rec
                    .expires_at
                    .as_deref()
                    .is_some_and(|exp| approval_expiry_is_live(Some(exp)))
        })
        .take(64)
        .map(|rec| (rec.approval_id, rec.action_fingerprint.to_ascii_lowercase()))
        .collect())
}

/// Return active, non-expired, non-revoked approval IDs matching exact
/// 64-hex-character `fingerprint` and `scope` on a caller-owned read-only connection.
pub fn live_scoped_approval_ids_on_conn(
    conn: &Connection,
    fingerprint: &str,
    scope: &str,
) -> Result<Vec<String>, error::DecapodError> {
    let table_exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'approvals'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    if !table_exists {
        return Ok(Vec::new());
    }
    let normalized = fingerprint.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT approval_id, actor, expires_at FROM approvals WHERE scope = ?1 AND action_fingerprint = ?2 ORDER BY ts DESC, approval_id DESC LIMIT 65",
    )?;
    let rows = stmt
        .query_map(params![scope, normalized], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.len() > 64 {
        return Err(error::DecapodError::ValidationError(
            "POLICY_APPROVAL_LIMIT: scoped approval inventory exceeds bound".into(),
        ));
    }
    Ok(rows
        .into_iter()
        .filter(|(_, actor, expires_at)| {
            let actor = actor.trim();
            !actor.is_empty()
                && !actor.eq_ignore_ascii_case("unknown")
                && expires_at
                    .as_deref()
                    .is_some_and(|exp| approval_expiry_is_live(Some(exp)))
        })
        .map(|(id, _, _)| id)
        .collect())
}

/// Read consumed 5-way separated transition approval receipts for `transition_id`
/// from the canonical `events` table on a caller-owned connection.
pub fn consumed_transition_receipts_on_conn(
    conn: &Connection,
    transition_id: &str,
) -> Result<Vec<ConsumedTransitionReceipt>, error::DecapodError> {
    let normalized = transition_id.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(Vec::new());
    }
    let stored = crate::core::events::query_subject_on_conn(
        conn,
        crate::core::events::ASSURANCE,
        "policy_transition",
        &normalized,
        64,
    )?;
    let mut receipts = Vec::new();
    for ev in stored.into_iter().rev() {
        if ev.event_type != "policy.transition.receipt_consumed" {
            continue;
        }
        if let Some(raw_receipt) = ev.payload.get("receipt")
            && let Ok(receipt) =
                serde_json::from_value::<ConsumedTransitionReceipt>(raw_receipt.clone())
        {
            receipts.push(receipt);
        }
    }
    Ok(receipts)
}

/// Check on a caller-owned read-only connection whether `approvals` contains an
/// active, non-expired, non-revoked, bounded-lifetime grant matching exact
/// 64-hex-character `fingerprint` and `scope`, recorded by a valid non-`"unknown"` actor.
/// Never initializes or mutates database state.
pub fn has_live_scoped_approval_on_conn(
    conn: &Connection,
    fingerprint: &str,
    scope: &str,
) -> Result<bool, error::DecapodError> {
    Ok(!live_scoped_approval_ids_on_conn(conn, fingerprint, scope)?.is_empty())
}

/// Return active, non-expired, non-revoked approval IDs matching exact
/// 64-hex-character `fingerprint` and `scope` from `<repo>.decapod` Plane 3
/// policy grants (zero SQLite access).
pub fn live_scoped_approval_ids_state(
    store_root: &Path,
    fingerprint: &str,
    scope: &str,
) -> Result<Vec<String>, error::DecapodError> {
    use crate::core::state_backend::PolicyGrantStore;
    let normalized = fingerprint.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(Vec::new());
    }
    let sidecar = crate::core::state_runtime::open_sidecar_for_store(store_root)?;
    let approvals = sidecar.list_approvals()?;
    Ok(approvals
        .into_iter()
        .filter(|rec| {
            let actor = rec.actor.trim();
            rec.scope == scope
                && rec.action_fingerprint.eq_ignore_ascii_case(&normalized)
                && !actor.is_empty()
                && !actor.eq_ignore_ascii_case("unknown")
                && rec
                    .expires_at
                    .as_deref()
                    .is_some_and(|exp| approval_expiry_is_live(Some(exp)))
        })
        .map(|rec| rec.approval_id)
        .collect())
}

/// Read consumed 5-way separated transition receipts for `transition_id` from
/// `<repo>.decapod` Plane 3 policy grants (zero SQLite access).
pub fn consumed_transition_receipts_state(
    store_root: &Path,
    transition_id: &str,
) -> Result<Vec<ConsumedTransitionReceipt>, error::DecapodError> {
    use crate::core::state_backend::PolicyGrantStore;
    let normalized = transition_id.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(Vec::new());
    }
    let sidecar = crate::core::state_runtime::open_sidecar_for_store(store_root)?;
    let states = sidecar.list_consumed_transition_receipts(&normalized)?;
    Ok(states
        .into_iter()
        .filter(|s| s.revoked_at.is_none())
        .filter_map(|s| serde_json::from_str::<ConsumedTransitionReceipt>(&s.receipt_json).ok())
        .collect())
}

pub fn list_approvals(store: &Store) -> Result<Vec<Approval>, error::DecapodError> {
    let broker = DbBroker::new(&store.root);
    if broker.is_memoria_backed() {
        use crate::core::state_backend::PolicyGrantStore;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store.root)?;
        let records = sidecar.list_approvals()?;
        return Ok(records
            .into_iter()
            .map(|r| Approval {
                approval_id: r.approval_id,
                action_id: r.action_fingerprint,
                actor: r.actor,
                ts: r.ts,
                scope: r.scope,
                expires_at: r.expires_at,
            })
            .collect());
    }
    let db_path = policy_db_path(&store.root);

    broker.with_conn(&db_path, "decapod", None, "policy.list", |conn| {
        let mut stmt = conn.prepare(
            "SELECT approval_id, action_fingerprint, actor, ts, scope, expires_at FROM approvals",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Approval {
                approval_id: row.get(0)?,
                action_id: row.get(1)?,
                actor: row.get(2)?,
                ts: row.get(3)?,
                scope: row.get(4)?,
                expires_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "policy",
        "version": "0.1.0",
        "description": "Risk classification and approval engine",
        "commands": [
            { "name": "eval", "parameters": ["command", "path"] },
            { "name": "approve", "parameters": ["id", "actor", "scope", "expires_in_seconds"] },
            { "name": "revoke", "parameters": ["id"] }
        ],
        "storage": ["decapod.db", "RISKMAP.json"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_approval_config(root: &Path, categories: &[&str]) {
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            format!(
                "schema_version = \"1.0.0\"\n\
                 [init]\n\
                 specs = true\n\
                 ci = true\n\
                 diagram_style = \"mermaid\"\n\
                 entrypoints = []\n\
                 [repo]\n\
                 product_name = \"policy-test\"\n\
                 [governance]\n\
                 approval_categories = {}\n",
                serde_json::to_string(categories).unwrap()
            ),
        )
        .unwrap();
    }

    #[test]
    fn configured_approvals_resolve_exact_shared_store_without_host_git() {
        let host = tempfile::tempdir().unwrap();
        write_approval_config(host.path(), &["destructive_operations", "policy_changes"]);
        let store = host.path().join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        assert!(!host.path().join(".git").exists());
        let before = fs::read(host.path().join(".decapod/config.toml")).unwrap();
        let categories = configured_approval_categories(&store).unwrap();
        assert_eq!(categories, vec!["destructive_operations", "policy_changes"]);
        assert!(configured_approval_required(&categories, "todo.delete"));
        assert!(configured_approval_required(&categories, "policy.approve"));
        assert_eq!(
            fs::read(host.path().join(".decapod/config.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn workspace_clone_config_cannot_supersede_shared_host_store_policy() {
        let host = tempfile::tempdir().unwrap();
        write_approval_config(host.path(), &["destructive_operations"]);
        let store = host.path().join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        let workspace = host.path().join(".decapod/workspaces/policy-test");
        write_approval_config(&workspace, &["policy_changes"]);
        let git = std::process::Command::new("git")
            .current_dir(&workspace)
            .args(["init", "-b", "workbranch"])
            .output()
            .unwrap();
        assert!(
            git.status.success(),
            "{}",
            String::from_utf8_lossy(&git.stderr)
        );
        assert!(workspace.join(".git").is_dir());
        assert!(!host.path().join(".git").exists());
        let categories = configured_approval_categories(&store).unwrap();
        assert_eq!(categories, vec!["destructive_operations"]);
        assert!(configured_approval_required(&categories, "todo.delete"));
        assert!(!configured_approval_required(&categories, "policy.approve"));
        let workspace_store = workspace.join(".decapod/data");
        fs::create_dir_all(&workspace_store).unwrap();
        assert_eq!(
            configured_approval_categories(&workspace_store).unwrap(),
            categories
        );
        write_approval_config(&workspace, &[]);
        assert_eq!(configured_approval_categories(&store).unwrap(), categories);
        assert_eq!(
            configured_approval_categories(&workspace_store).unwrap(),
            categories
        );
    }

    #[test]
    fn configured_approvals_do_not_infer_policy_from_arbitrary_store_ancestors() {
        let host = tempfile::tempdir().unwrap();
        write_approval_config(host.path(), &["destructive_operations"]);
        for relative in [
            "data",
            "other/data",
            ".decapod/cache",
            ".decapod/data/nested",
        ] {
            let store = host.path().join(relative);
            fs::create_dir_all(&store).unwrap();
            assert!(
                configured_approval_categories(&store).unwrap().is_empty(),
                "{relative}"
            );
        }
    }

    #[test]
    fn configured_approvals_without_host_git_fail_on_invalid_host_config() {
        let host = tempfile::tempdir().unwrap();
        let store = host.path().join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        let path = host.path().join(".decapod/config.toml");
        let malformed = b"[governance\napproval_categories = []\n";
        fs::write(&path, malformed).unwrap();
        let error = configured_approval_categories(&store).unwrap_err();
        assert!(
            error.to_string().contains("Unable to load approval policy"),
            "{error}"
        );
        assert_eq!(fs::read(path).unwrap(), malformed);
    }

    fn write_shared_policy(root: &Path, enabled: bool) {
        fs::create_dir_all(root.join(".decapod")).unwrap();
        let mut config = crate::cli::DecapodProjectConfig::default();
        config.governance.allow_basic_shared_claims = enabled;
        fs::write(
            root.join(".decapod/config.toml"),
            toml::to_string(&config).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn verified_first_adoption_uses_global_defaults_without_candidate_grants() {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(repo.path())
                .env("GIT_AUTHOR_NAME", "Policy fixture")
                .env("GIT_COMMITTER_NAME", "Policy fixture")
                .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
                .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        std::fs::write(
            repo.path().join("README.md"),
            "Accepted source predates Decapod\n",
        )
        .unwrap();
        git(&["add", "README.md"]);
        git(&[
            "commit",
            "-m",
            "fixture: accept source before policy adoption",
        ]);
        git(&["checkout", "-b", "candidate-policy"]);
        write_shared_policy(repo.path(), true);
        let path = repo.path().join(".decapod/config.toml");
        let mut config = crate::cli::DecapodProjectConfig::load(repo.path()).unwrap();
        config
            .governance
            .rbac
            .actor_roles
            .insert("candidate".into(), vec!["owner".into()]);
        config.governance.rbac.validation_bypass_roles = vec!["owner".into()];
        std::fs::write(path, toml::to_string(&config).unwrap()).unwrap();
        let store = repo.path().join(".decapod/data");
        std::fs::create_dir_all(&store).unwrap();
        assert!(configured_approval_categories(&store).unwrap().is_empty());
        assert!(
            authorize_rbac_exception(&store, "candidate", "validate.bypass")
                .unwrap_err()
                .to_string()
                .contains("ACCEPTED_POLICY_ABSENT")
        );
        assert!(
            basic_shared_claim_policy_digest(&store)
                .unwrap_err()
                .to_string()
                .contains("ACCEPTED_POLICY_ABSENT")
        );
    }

    #[test]
    fn basic_shared_policy_reads_main_config_not_candidate() {
        let host = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(host.path())
                .status()
                .unwrap()
                .success()
        );
        write_shared_policy(host.path(), false);
        let workspace = host.path().join(".decapod/workspaces/candidate");
        fs::create_dir_all(&workspace).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&workspace)
                .status()
                .unwrap()
                .success()
        );
        write_shared_policy(&workspace, true);
        let store = workspace.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        assert!(basic_shared_claim_policy_digest(&store).unwrap().is_none());
        write_shared_policy(host.path(), true);
        write_shared_policy(&workspace, false);
        assert!(basic_shared_claim_policy_digest(&store).unwrap().is_some());
    }

    #[test]
    fn basic_shared_policy_fails_closed_for_unresolved_and_bad_config() {
        let host = tempfile::tempdir().unwrap();
        let store = host.path().join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        write_shared_policy(host.path(), true);
        assert!(basic_shared_claim_policy_digest(&store).is_err());
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(host.path())
                .status()
                .unwrap()
                .success()
        );
        let path = host.path().join(".decapod/config.toml");
        fs::remove_file(&path).unwrap();
        assert!(basic_shared_claim_policy_digest(&store).unwrap().is_none());
        fs::write(&path, "[governance\n").unwrap();
        assert!(basic_shared_claim_policy_digest(&store).is_err());
        fs::write(&path, vec![b'x'; 1024 * 1024 + 1]).unwrap();
        assert!(basic_shared_claim_policy_digest(&store).is_err());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(basic_shared_claim_policy_digest(&store).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn basic_shared_policy_rejects_symlink() {
        use std::os::unix::fs::symlink;
        let host = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(host.path())
                .status()
                .unwrap()
                .success()
        );
        let store = host.path().join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        let target = host.path().join("policy.toml");
        fs::write(&target, "not read").unwrap();
        symlink(&target, host.path().join(".decapod/config.toml")).unwrap();
        assert!(basic_shared_claim_policy_digest(&store).is_err());
    }
}
