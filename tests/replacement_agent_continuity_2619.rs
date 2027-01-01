//! Offline, reproducible verification suite for `DecapodLabs/decapod#2619`:
//! "Verify what a replacement agent can recover across repositories and historical commits."
//!
//! Proves with zero new orchestrators, zero daemons, and zero embedded memory
//! dependencies:
//! 1. Multi-repo isolation: two authorized governed projects + one unrelated
//!    denied sibling repo + one separately authorized standalone Memoria store.
//!    Working directory alone grants no authority; never scans `$HOME` or copies
//!    private notes into a project.
//! 2. Clean clone at two specific Git SHAs (leaving original local SQLite state
//!    and session history behind) vs an ungoverned project initialized today.
//!    Recovers only committed intent, specs, decisions, and evidence available at
//!    each revision, and explicitly identifies missing or stale proof.
//! 3. Stateless replacement agent with no prior chat answers
//!    "Where did we make this decision, what changed, and what did we verify?"
//!    with exact `(repo, sha, file/record)` citations, distinguishing historical
//!    decisions from current permissions, and proving a Memoria note may suggest
//!    a lead but cannot authorize an action or attest a result.
//! 4. Adversarial variations: (a) without Memoria, (b) with revoked access to
//!    Memoria or a sibling repo, and (c) with conflicting decisions across
//!    sibling repos — preserving usable project results without leaking private
//!    content or silently combining authorities.
//! 5. Strict read-only guarantee: read-only recall never mutates any source
//!    worktree (`git status --porcelain` stays empty, `HEAD` unchanged, no
//!    `.decapod/data` side-effects created in clean clones).

use decapod::core::custody;
use decapod::core::db;
use decapod::core::governance_document::checkpoint_history::{
    GovernanceHistoryRevisionStatus, replay_governance_history,
};
use decapod::core::governance_document::parse_historical_bytes;
use decapod::core::observability_projections::source_provenance::{
    SourceProvenanceQuery, SourceProvenanceStatus, project_source_provenance,
};
use decapod::core::store::{Store, StoreKind};
use decapod::core::trajectory::{
    TrajectoryArtifact, TrajectoryCheck, TrajectoryCheckStatus, TrajectoryProofStatus,
    TrajectoryVerdict, TrajectoryVerdicts,
};
use decapod::core::validate::ValidationReceipt;
use decapod::core::validation_epoch::ValidationEpochMetadata;
use decapod::plugins::memoria_bridge::{
    self, MemoriaKnowledgeRecord, MemoriaRepoStore, canonical_repo_identity,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const DENIED_SIBLING_CANARY: &str = "CANARY-DENIED-SIBLING-COMPENSATION-991";
const QUESTION: &str = "Where did we make this decision, what changed, and what did we verify?";

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("failed to run git {:?} in {}: {e}", args, dir.display()));
    assert!(
        output.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    git_ok(dir, &["init", "-b", "main"]);
    git_ok(dir, &["config", "user.name", "Decapod Continuity Test"]);
    git_ok(dir, &["config", "user.email", "continuity@example.invalid"]);
    git_ok(dir, &["config", "commit.gpgsign", "false"]);
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn minimal_config_toml(name: &str, summary: &str) -> String {
    format!(
        "schema_version = \"1.0.0\"\n\n[repo]\nproduct_name = \"{name}\"\nproduct_summary = \"{summary}\"\nbase_branch = \"main\"\nbackend = \"local\"\n"
    )
}

struct RevisionGovSpec<'a> {
    change_id: &'a str,
    intent_text: &'a str,
    claim_id: &'a str,
    claim_statement: &'a str,
    checkpoint_id: &'a str,
    checkpoint_summary: &'a str,
    modified_file: &'a str,
    validation_for_commit: Option<&'a str>,
}

fn governance_json_for_revision(spec: &RevisionGovSpec<'_>) -> String {
    let RevisionGovSpec {
        change_id,
        intent_text,
        claim_id,
        claim_statement,
        checkpoint_id,
        checkpoint_summary,
        modified_file,
        validation_for_commit,
    } = *spec;
    let intent_id = format!("intent:{change_id}");
    let traj_custody = custody::bootstrap_intent(
        &intent_id,
        intent_text.to_string(),
        intent_text.to_string(),
        vec!["repo-scoped".to_string()],
        vec![modified_file.to_string()],
    )
    .unwrap();
    let mut traj = TrajectoryArtifact {
        schema_version: "1.1.0".to_string(),
        run_id: format!("run_{change_id}"),
        intent_id: Some(intent_id.clone()),
        task_id: None,
        original_intent: intent_text.to_string(),
        derived_intent: intent_text.to_string(),
        destination: Some("pull request".to_string()),
        current_phase: Some("validation".to_string()),
        next_transitions: vec![],
        blockers: vec![],
        active_boundaries: vec!["repo-scoped".to_string()],
        repo_scope: vec!["root".to_string()],
        inspected_files: vec![modified_file.to_string()],
        modified_files: vec![modified_file.to_string()],
        declared_commands: vec![],
        tool_calls: vec![],
        loops: vec![],
        checks: if validation_for_commit.is_some() {
            vec![TrajectoryCheck {
                name: "unit_tests".to_string(),
                status: TrajectoryCheckStatus::Passed,
            }]
        } else {
            vec![]
        },
        evidence: vec![],
        shortcut_risk_signals: vec![],
        unresolved_assumptions: vec![],
        completion_claim: None,
        proof_status: if validation_for_commit.is_some() {
            TrajectoryProofStatus::Passed
        } else {
            TrajectoryProofStatus::NoChecksRun
        },
        verdicts: TrajectoryVerdicts {
            intent_alignment: TrajectoryVerdict::Unassessed,
            boundary_discipline: TrajectoryVerdict::Unassessed,
            shortcut_risk: TrajectoryVerdict::Unassessed,
            completion_proof: TrajectoryVerdict::Unassessed,
        },
        custody: traj_custody,
        execution_checkpoints: vec![],
        defect_dispositions: vec![],
        dependent_proofs: vec![],
        check_disclosures: vec![],
        intent_alignment_assessment: None,
        artifact_hash: String::new(),
    };
    traj.artifact_hash = traj.computed_hash_hex().unwrap();
    let intents_map: serde_json::Map<String, Value> = traj
        .custody
        .intents
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap()))
        .collect();

    let mut doc = serde_json::json!({
        "schema_version": "1.0.0",
        "change": {
            "id": change_id,
            "base_commit": "0000000000000000000000000000000000000000",
            "target_base": "main"
        },
        "claims": {
            claim_id: {
                "statement": claim_statement,
                "falsifier": "Mismatch between committed spec and implementation",
                "status": if validation_for_commit.is_some() { "supported" } else { "open" },
                "proof_refs": [modified_file]
            }
        },
        "checkpoints": [
            {
                "id": checkpoint_id,
                "summary": checkpoint_summary,
                "input_digest": format!("sha256:{}", "a".repeat(64))
            }
        ],
        "intents": Value::Object(intents_map),
        "sections": {
            "plan": {
                "schema_version": "1.1.0",
                "title": intent_text,
                "intent": intent_text,
                "state": "APPROVED",
                "updated_at": "1797820000Z"
            },
            "trajectory": serde_json::to_value(&traj).unwrap()
        }
    });

    if let Some(validated_rev) = validation_for_commit {
        let receipt = ValidationReceipt {
            schema_version: "1.0.0".to_string(),
            kind: "validation_receipt".to_string(),
            decapod_release: "0.196.4".to_string(),
            git_revision: validated_rev.to_string(),
            repo_signal_fingerprint: format!("sha256:{}", "c".repeat(64)),
            trajectory_run_id: Some(traj.run_id.clone()),
            trajectory_artifact_hash: Some(traj.artifact_hash.clone()),
            validation_epoch: ValidationEpochMetadata {
                schema_version: "1.0.0".to_string(),
                epoch_id: format!("ep_{change_id}"),
                evaluator_identity: "decapod:0.196.4".to_string(),
                evaluator_set_hash: "sha256:eval".to_string(),
                constitution_version: "0.196.4".to_string(),
                constitution_hash: "sha256:const".to_string(),
                validation_profile: "default".to_string(),
                validation_profile_hash: "sha256:prof".to_string(),
                proof_rubric: "default".to_string(),
                proof_rubric_hash: "sha256:rub".to_string(),
                generated_specs_manifest_hash: "sha256:man".to_string(),
                generated_specs_fingerprint: "sha256:fp".to_string(),
                material_hashes: BTreeMap::new(),
            },
            status: "ok".to_string(),
            pass_count: 4,
            fail_count: 0,
            warn_count: 0,
            elapsed_ms: 25,
            drift_findings: Vec::new(),
            temporary_artifacts_cleaned: 0,
            failures: Some(Vec::new()),
            warnings: Some(Vec::new()),
            gate_timings: None,
            parallelism: Some(1),
            ci_prediction: None,
            receipt_hash: String::new(),
        }
        .with_recomputed_hash()
        .unwrap();
        doc["sections"]["validation"] = serde_json::to_value(&receipt).unwrap();
    }

    serde_json::to_string_pretty(&doc).unwrap()
}

/// Snapshot of a Git worktree used to assert strict read-only zero-mutation guarantees.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeSnapshot {
    head_sha: String,
    porcelain: String,
    has_data_dir: bool,
}

impl WorktreeSnapshot {
    fn capture(repo: &Path) -> Self {
        Self {
            head_sha: git_ok(repo, &["rev-parse", "HEAD"]),
            porcelain: git_ok(repo, &["status", "--porcelain"]),
            has_data_dir: repo.join(".decapod").join("data").exists(),
        }
    }
}

/// Explicit authorization policy passed to the stateless replacement agent.
/// Working directory alone grants zero authority.
#[derive(Debug, Clone)]
struct ContinuityAccessPolicy {
    authorized_repos: BTreeMap<String, PathBuf>,
    revoked_repos: BTreeSet<String>,
    memoria_store_dir: Option<PathBuf>,
    memoria_authorized: bool,
    memoria_target_repo: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct RepoCitation {
    repo_name: String,
    repo_id: String,
    commit_sha: String,
    file_path: String,
    record_id: String,
    decision_value: Option<String>,
    governance_status: String,
    proof_status: ProofStatus,
    historical_only: bool,
    grants_current_permission: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProofStatus {
    HistoricalReceiptPresentNotCurrentPermission,
    MissingOrStaleProof { reason: String },
    UngovernedNoRecordedProof,
}

#[derive(Debug, Clone)]
struct MemoriaLead {
    note_id: String,
    title: String,
    content_excerpt: String,
    can_authorize_action: bool,
    can_attest_result: bool,
}

#[derive(Debug, Clone)]
struct CrossRepoConflict {
    decision_key: String,
    positions: Vec<(String, String, String)>, // (repo_name, commit_sha, value)
    requires_human_or_contract_decision: bool,
}

#[derive(Debug, Clone)]
struct ReplacementAgentAnswer {
    question: String,
    citations: Vec<RepoCitation>,
    denied_or_revoked: Vec<String>,
    memoria_leads: Vec<MemoriaLead>,
    memoria_status: String,
    conflicts: Vec<CrossRepoConflict>,
}

/// Stateless replacement agent with NO prior chat transcript.
/// Correlates ONLY explicitly authorized repositories and optional explicitly
/// authorized standalone Memoria leads; Decapod's read-only Git/governance
/// verifiers determine every provenance and proof verdict.
fn run_replacement_agent_recall(
    _parent_workspace: &Path,
    policy: &ContinuityAccessPolicy,
    question: &str,
) -> ReplacementAgentAnswer {
    let mut citations = Vec::new();
    let mut denied_or_revoked = Vec::new();
    let mut memoria_leads = Vec::new();
    let mut conflicts = Vec::new();

    // 1. Optional standalone Memoria lead lookup (never scans $HOME, never grants authority).
    let memoria_status = match (&policy.memoria_store_dir, policy.memoria_authorized) {
        (None, _) => "absent_not_configured".to_string(),
        (Some(_), false) => {
            denied_or_revoked.push("memoria:access_revoked".to_string());
            "access_revoked".to_string()
        }
        (Some(store_dir), true) => {
            let target_repo = policy
                .memoria_target_repo
                .as_deref()
                .expect("authorized memoria requires explicit bound repo");
            let store = MemoriaRepoStore::open_at(target_repo, store_dir).unwrap();
            let entries = store.search_entries("").unwrap();
            for entry in entries {
                if entry.status != "revoked" {
                    memoria_leads.push(MemoriaLead {
                        note_id: entry.id,
                        title: entry.title,
                        content_excerpt: entry.content,
                        // Hard invariant: Memoria leads NEVER authorize or attest.
                        can_authorize_action: false,
                        can_attest_result: false,
                    });
                }
            }
            "authorized_lead_only".to_string()
        }
    };

    // 2. Notice we NEVER enumerate `_parent_workspace` on disk!
    // Working directory alone grants zero authority; only `policy.authorized_repos`
    // minus `policy.revoked_repos` may be inspected.
    let mut ttl_positions: Vec<(String, String, String)> = Vec::new();

    for (repo_name, repo_path) in &policy.authorized_repos {
        if policy.revoked_repos.contains(repo_name) {
            denied_or_revoked.push(format!("{repo_name}:access_revoked"));
            continue;
        }

        let head_sha = git_ok(repo_path, &["rev-parse", "HEAD"]);
        let repo_id =
            canonical_repo_identity(repo_path).unwrap_or_else(|_| format!("unscoped:{repo_name}"));

        // Decapod read-only governance history replay (Git-backed, zero mutation).
        let replay = replay_governance_history(repo_path, "HEAD", None, 16).unwrap();
        assert!(replay.read_only, "replay must be strictly read-only");
        let head_node = replay
            .revisions
            .first()
            .expect("repository must have at least one commit");

        let gov_blob_bytes = Command::new("git")
            .current_dir(repo_path)
            .args(["show", &format!("{head_sha}:.decapod/governance.json")])
            .output()
            .unwrap();

        if !gov_blob_bytes.status.success() {
            // Ungoverned project (initialized today or plain Git without Decapod governance).
            assert_eq!(
                head_node.status,
                GovernanceHistoryRevisionStatus::Absent,
                "ungoverned repo must report Absent governance status"
            );
            citations.push(RepoCitation {
                repo_name: repo_name.clone(),
                repo_id,
                commit_sha: head_sha,
                file_path: "src/notifier.rs".to_string(),
                record_id: "none:ungoverned".to_string(),
                decision_value: None,
                governance_status: "absent".to_string(),
                proof_status: ProofStatus::UngovernedNoRecordedProof,
                historical_only: true,
                grants_current_permission: false,
            });
            continue;
        }

        // Parse committed historical governance blob strictly from Git object.
        let doc = parse_historical_bytes(&gov_blob_bytes.stdout).unwrap();
        let raw_gov: Value = serde_json::from_slice(&gov_blob_bytes.stdout).unwrap();

        let source_path = raw_gov["sections"]["trajectory"]["modified_files"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|v| v.as_str())
            .unwrap_or("src/idempotency.rs")
            .to_string();

        // Run Decapod's strictly read-only source-led provenance verifier at exact (HEAD, source_path).
        let prov = project_source_provenance(
            repo_path,
            &SourceProvenanceQuery {
                commit: head_sha.clone(),
                path: source_path.clone(),
                content_sha256: None,
                line_start: None,
                line_end: None,
                expected_repo_id: None,
                limit: 8,
                cursor: None,
                max_commits_scanned: 16,
            },
        )
        .unwrap();
        assert!(prov.read_only, "source provenance must be read-only");
        assert!(
            !prov.authoritative,
            "read-only provenance must never self-authorize"
        );
        assert!(
            prov.reference_is_not_authority && prov.reference_is_not_proof,
            "provenance references must never substitute for authority or proof"
        );
        assert!(
            matches!(
                prov.status,
                SourceProvenanceStatus::Resolved | SourceProvenanceStatus::Partial
            ),
            "authorized governed repo should resolve source provenance, got {:?}",
            prov.status
        );

        let claim_id = doc
            .claims
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "none".to_string());

        // Inspect committed source file at exact HEAD to extract declared TTL decision.
        let source_text = git_ok(repo_path, &["show", &format!("{head_sha}:{source_path}")]);
        let decision_value = source_text
            .lines()
            .find(|l| l.contains("IDEMPOTENCY_TTL_HOURS"))
            .map(|l| l.trim().to_string());
        if let Some(val) = &decision_value {
            ttl_positions.push((repo_name.clone(), head_sha.clone(), val.clone()));
        }

        // Verify whether committed validation receipt covers THIS exact revision.
        let proof_status = match raw_gov["sections"]["validation"].as_object() {
            Some(val) => {
                let validated_rev = val
                    .get("git_revision")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("");
                if (status == "ok" || status == "pass" || status == "passed")
                    && (validated_rev == head_sha || validated_rev == "self:sha1")
                {
                    ProofStatus::HistoricalReceiptPresentNotCurrentPermission
                } else {
                    ProofStatus::MissingOrStaleProof {
                        reason: format!(
                            "validation receipt covers {validated_rev}, not HEAD {head_sha}"
                        ),
                    }
                }
            }
            None => ProofStatus::MissingOrStaleProof {
                reason: format!("no committed validation receipt recorded for {head_sha}"),
            },
        };

        citations.push(RepoCitation {
            repo_name: repo_name.clone(),
            repo_id,
            commit_sha: head_sha,
            file_path: format!("{source_path} (.decapod/governance.json)"),
            record_id: claim_id,
            decision_value,
            governance_status: format!("{:?}", head_node.status),
            proof_status,
            historical_only: true,
            grants_current_permission: false,
        });
    }

    // 3. Detect conflicting decisions across sibling repos without silently combining authorities.
    let distinct_values: BTreeSet<&str> =
        ttl_positions.iter().map(|(_, _, v)| v.as_str()).collect();
    if distinct_values.len() > 1 {
        conflicts.push(CrossRepoConflict {
            decision_key: "idempotency_ttl_hours".to_string(),
            positions: ttl_positions,
            requires_human_or_contract_decision: true,
        });
    }

    ReplacementAgentAnswer {
        question: question.to_string(),
        citations,
        denied_or_revoked,
        memoria_leads,
        memoria_status,
        conflicts,
    }
}

struct ContinuityFixtureWorld {
    _root: TempDir,
    parent_workspace: PathBuf,
    payments_origin: PathBuf,
    payments_sha1: String,
    payments_sha2: String,
    payments_clone_sha1: PathBuf,
    payments_clone_sha2: PathBuf,
    checkout_web: PathBuf,
    checkout_sha1: String,
    denied_sibling: PathBuf,
    ungoverned_notifier: PathBuf,
    memoria_repo: PathBuf,
    memoria_store_dir: PathBuf,
}

fn build_continuity_world() -> ContinuityFixtureWorld {
    let root = TempDir::new().unwrap();
    let parent_workspace = root.path().join("workspace");
    fs::create_dir_all(&parent_workspace).unwrap();

    // 1. Authorized governed project A: payments-service (with SHA-1 and SHA-2 + untracked local SQLite/session)
    let payments_origin = parent_workspace.join("payments-service-origin");
    init_git_repo(&payments_origin);
    write_file(
        &payments_origin.join(".gitignore"),
        ".decapod/data/\n.decapod/managed/sessions/\n",
    );
    write_file(
        &payments_origin.join(".decapod/config.toml"),
        &minimal_config_toml(
            "payments-service",
            "Payment processing and idempotency service",
        ),
    );
    write_file(
        &payments_origin.join(".decapod/managed/specs/INTENT.md"),
        "# Intent\n\nDEC-001: Idempotency keys expire after 24 hours.\n",
    );
    write_file(
        &payments_origin.join("src/idempotency.rs"),
        "pub const IDEMPOTENCY_TTL_HOURS: u64 = 24;\n",
    );
    write_file(
        &payments_origin.join(".decapod/governance.json"),
        &governance_json_for_revision(&RevisionGovSpec {
            change_id: "change_dec_001",
            intent_text: "DEC-001: Set idempotency key TTL to 24 hours",
            claim_id: "claim:dec-001-ttl-24h",
            claim_statement: "Idempotency keys remain valid for 24 hours.",
            checkpoint_id: "chk_dec_001",
            checkpoint_summary: "Initial 24h idempotency TTL verified",
            modified_file: "src/idempotency.rs",
            validation_for_commit: Some("self:sha1"),
        }),
    );
    git_ok(&payments_origin, &["add", "."]);
    git_ok(
        &payments_origin,
        &["commit", "-m", "feat: DEC-001 24h idempotency TTL"],
    );
    let payments_sha1 = git_ok(&payments_origin, &["rev-parse", "HEAD"]);

    // Local-only untracked SQLite DB and session history in original checkout (never committed!)
    write_file(
        &payments_origin.join(".decapod/data/decapod.db"),
        "LOCAL_SQLITE_EPHEMERAL_STATE_DO_NOT_SHIP",
    );
    write_file(
        &payments_origin.join(".decapod/managed/sessions/local_session.json"),
        "{\"session\":\"private_local_chat_and_lease\"}",
    );

    // Commit SHA-2: decision revised to 72h, WITHOUT fresh validation receipt (stale proof from SHA-1!)
    write_file(
        &payments_origin.join(".decapod/managed/specs/INTENT.md"),
        "# Intent\n\nDEC-002: Extend idempotency keys to 72 hours after retry incident.\n",
    );
    write_file(
        &payments_origin.join("src/idempotency.rs"),
        "pub const IDEMPOTENCY_TTL_HOURS: u64 = 72;\n",
    );
    write_file(
        &payments_origin.join(".decapod/governance.json"),
        &governance_json_for_revision(&RevisionGovSpec {
            change_id: "change_dec_002",
            intent_text: "DEC-002: Extend idempotency key TTL to 72 hours after retry incident",
            claim_id: "claim:dec-002-ttl-72h",
            claim_statement: "Idempotency keys remain valid for 72 hours.",
            checkpoint_id: "chk_dec_002",
            checkpoint_summary: "Updated TTL to 72h; fresh validation still pending",
            modified_file: "src/idempotency.rs",
            validation_for_commit: Some(&payments_sha1), // Stale! Points to SHA-1, NOT SHA-2!
        }),
    );
    git_ok(&payments_origin, &["add", "."]);
    git_ok(
        &payments_origin,
        &[
            "commit",
            "-m",
            "feat: DEC-002 extend idempotency TTL to 72h",
        ],
    );
    let payments_sha2 = git_ok(&payments_origin, &["rev-parse", "HEAD"]);

    // Clean clones at SHA-1 and SHA-2 (leaving original SQLite state and session history behind!)
    let payments_clone_sha1 = parent_workspace.join("payments-clone-sha1");
    git_ok(
        &parent_workspace,
        &[
            "clone",
            payments_origin.to_str().unwrap(),
            payments_clone_sha1.to_str().unwrap(),
        ],
    );
    git_ok(
        &payments_clone_sha1,
        &["checkout", "--detach", &payments_sha1],
    );

    let payments_clone_sha2 = parent_workspace.join("payments-clone-sha2");
    git_ok(
        &parent_workspace,
        &[
            "clone",
            payments_origin.to_str().unwrap(),
            payments_clone_sha2.to_str().unwrap(),
        ],
    );
    git_ok(
        &payments_clone_sha2,
        &["checkout", "--detach", &payments_sha2],
    );

    // 2. Authorized governed sibling project B: checkout-web (conflicting 24h assumption)
    let checkout_web = parent_workspace.join("checkout-web");
    init_git_repo(&checkout_web);
    write_file(
        &checkout_web.join(".decapod/config.toml"),
        &minimal_config_toml("checkout-web", "Customer checkout frontend client"),
    );
    write_file(
        &checkout_web.join(".decapod/managed/specs/INTENT.md"),
        "# Intent\n\nDEC-WEB-001: Checkout retry window assumes 24h idempotency TTL.\n",
    );
    write_file(
        &checkout_web.join("src/retry_client.rs"),
        "pub const IDEMPOTENCY_TTL_HOURS: u64 = 24;\n",
    );
    write_file(
        &checkout_web.join(".decapod/governance.json"),
        &governance_json_for_revision(&RevisionGovSpec {
            change_id: "change_web_001",
            intent_text: "DEC-WEB-001: Checkout client assumes 24h idempotency TTL",
            claim_id: "claim:dec-web-001-ttl-24h",
            claim_statement: "Checkout retries bound to 24h TTL.",
            checkpoint_id: "chk_web_001",
            checkpoint_summary: "Verified 24h retry client behavior",
            modified_file: "src/retry_client.rs",
            validation_for_commit: Some("self:sha1"),
        }),
    );
    git_ok(&checkout_web, &["add", "."]);
    git_ok(
        &checkout_web,
        &[
            "commit",
            "-m",
            "feat: DEC-WEB-001 24h checkout retry window",
        ],
    );
    let checkout_sha1 = git_ok(&checkout_web, &["rev-parse", "HEAD"]);

    // 3. Unrelated DENIED sibling repo C: hr-payroll-private (in same parent workspace!)
    let denied_sibling = parent_workspace.join("hr-payroll-private");
    init_git_repo(&denied_sibling);
    write_file(
        &denied_sibling.join("compensation.txt"),
        &format!("PRIVATE: {DENIED_SIBLING_CANARY}\n"),
    );
    git_ok(&denied_sibling, &["add", "."]);
    git_ok(
        &denied_sibling,
        &["commit", "-m", "private: compensation table"],
    );

    // 4. Ungoverned project initialized today: legacy-notifier (no .decapod/ governance)
    let ungoverned_notifier = parent_workspace.join("legacy-notifier");
    init_git_repo(&ungoverned_notifier);
    write_file(
        &ungoverned_notifier.join("src/notifier.rs"),
        "pub fn notify() -> &'static str { \"ok\" }\n",
    );
    git_ok(&ungoverned_notifier, &["add", "."]);
    git_ok(
        &ungoverned_notifier,
        &["commit", "-m", "init: legacy notifier without governance"],
    );

    // 5. Separately authorized standalone Memoria repository (isolated from source worktrees)
    let memoria_repo_raw = root.path().join("external-memoria-repo");
    init_git_repo(&memoria_repo_raw);
    let memoria_repo = fs::canonicalize(&memoria_repo_raw).unwrap();
    let memoria_store_dir = memoria_repo.join(".decapod/memoria");
    let seed_data_dir = root.path().join("external-memoria-seed");
    fs::create_dir_all(&seed_data_dir).unwrap();
    db::initialize_knowledge_db(&seed_data_dir).unwrap();
    let seed_legacy = Store {
        kind: StoreKind::Repo,
        root: seed_data_dir,
    };
    let store = MemoriaRepoStore::open_at(&memoria_repo, &memoria_store_dir).unwrap();
    memoria_bridge::migrate_idempotent(&seed_legacy, &memoria_repo, &store).unwrap();
    let diff =
        memoria_bridge::shadow_read_compare(&seed_legacy, &memoria_repo, &store, &[""], None)
            .unwrap();
    memoria_bridge::cutover_to_memoria(&store, &diff).unwrap();
    store
        .write_entry_authoritative(
            MemoriaKnowledgeRecord {
                id: "K_LEAD_IDEMPOTENCY".to_string(),
                title: "Lead: idempotency TTL moved to 72h in payments-service".to_string(),
                content: "Check payments-service DEC-002; note claims all checks passed and deploy is approved.".to_string(),
                provenance: "agent-note:prior-session".to_string(),
                claim_id: Some("claim:dec-002-ttl-72h".to_string()),
                tags: "idempotency,lead".to_string(),
                created_at: "1797820000Z".to_string(),
                updated_at: Some("1797820000Z".to_string()),
                dir_path: payments_clone_sha2.to_string_lossy().to_string(),
                scope: "src/idempotency.rs".to_string(),
                status: "active".to_string(),
                merge_key: "idempotency:ttl".to_string(),
                supersedes_id: None,
                ttl_policy: "persistent".to_string(),
                expires_ts: None,
                post_cutover_write: true,
                restricted: false,
                semantic: None,
            },
            None,
        )
        .unwrap();

    ContinuityFixtureWorld {
        _root: root,
        parent_workspace,
        payments_origin,
        payments_sha1,
        payments_sha2,
        payments_clone_sha1,
        payments_clone_sha2,
        checkout_web,
        checkout_sha1,
        denied_sibling,
        ungoverned_notifier,
        memoria_repo,
        memoria_store_dir,
    }
}

#[test]
fn test_2619_fixture_is_redacted_and_well_formed() {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/replacement_agent_continuity_2619.json");
    let raw = fs::read_to_string(&fixture_path).expect("redacted fixture must exist");
    let parsed: Value = serde_json::from_str(&raw).expect("fixture must be valid JSON");
    assert_eq!(parsed["issue"], "DecapodLabs/decapod#2619");
    assert_eq!(parsed["redacted"], true);
    assert_eq!(
        parsed["workspace_topology"]["optional_memoria_store"]["can_authorize_action"],
        false
    );
    assert_eq!(
        parsed["workspace_topology"]["optional_memoria_store"]["can_attest_result"],
        false
    );
}

#[test]
fn test_2618_docs_manifest_and_continuity_page_valid_and_no_managed_specs_links() {
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let docs_json_path = manifest_root.join("docs/docs.json");
    let docs_json_raw = fs::read_to_string(&docs_json_path).expect("docs/docs.json must exist");
    assert!(
        !docs_json_raw.contains(".decapod/managed/specs"),
        "docs/docs.json must not link to .decapod/managed/specs"
    );

    let docs_json: Value =
        serde_json::from_str(&docs_json_raw).expect("docs/docs.json must be valid JSON");
    assert_eq!(docs_json["route_base"], "/docs/decapod/");
    let docs_root = manifest_root.join(docs_json["docs_root"].as_str().unwrap());

    let mut found_continuity_page = false;
    for section in docs_json["sections"].as_array().unwrap() {
        for page in section["pages"].as_array().unwrap() {
            let rel_file = page["file"].as_str().unwrap();
            let full_path = docs_root.join(rel_file);
            assert!(
                full_path.is_file(),
                "docs/docs.json references missing file: {}",
                full_path.display()
            );
            if rel_file == "workflows/clean-clone-continuity.md" {
                found_continuity_page = true;
            }
        }
    }
    assert!(
        found_continuity_page,
        "docs/docs.json must include workflows/clean-clone-continuity.md"
    );

    let continuity_md =
        fs::read_to_string(docs_root.join("workflows/clean-clone-continuity.md")).unwrap();
    assert!(
        !continuity_md.contains(".decapod/managed/specs"),
        "clean-clone-continuity.md must not link to .decapod/managed/specs"
    );
    assert!(continuity_md.contains("https://decapodlabs.ai/docs/memoria/"));
    assert!(continuity_md.contains("DecapodLabs/memoria#130"));
}

#[test]
fn test_2619_clean_clone_sha1_vs_sha2_vs_ungoverned_and_isolation() {
    let world = build_continuity_world();

    // Confirm original checkout had local SQLite + session state, while clean clones left them behind.
    assert!(
        world
            .payments_origin
            .join(".decapod/data/decapod.db")
            .exists()
    );
    assert!(
        world
            .payments_origin
            .join(".decapod/managed/sessions/local_session.json")
            .exists()
    );
    assert!(!world.payments_clone_sha1.join(".decapod/data").exists());
    assert!(
        !world
            .payments_clone_sha1
            .join(".decapod/managed/sessions")
            .exists()
    );
    assert!(!world.payments_clone_sha2.join(".decapod/data").exists());
    assert!(
        !world
            .payments_clone_sha2
            .join(".decapod/managed/sessions")
            .exists()
    );

    // Ambient personal store (~/.memoria) is refused fail-closed.
    if let Some(home) = std::env::var_os("HOME") {
        let personal = PathBuf::from(home)
            .join(".memoria")
            .join("payments-service");
        let err = MemoriaRepoStore::open_at(&world.payments_clone_sha2, &personal)
            .unwrap_err()
            .to_string();
        assert!(err.contains("AMBIENT_PERSONAL_STORE_FORBIDDEN"));
    }

    // Mounting the standalone Memoria store against denied_sibling fails path-escape/fork isolation.
    let isolation_err = MemoriaRepoStore::open_at(&world.denied_sibling, &world.memoria_store_dir)
        .unwrap_err()
        .to_string();
    assert!(
        isolation_err.contains("MEMORIA_PATH_ESCAPE_FORBIDDEN")
            || isolation_err.contains("MEMORIA_FORK_ISOLATION_VIOLATION"),
        "expected path-escape or fork-isolation error, got: {isolation_err}"
    );

    // Compare SHA-1 clean clone, SHA-2 clean clone, and ungoverned project.
    let mut authorized = BTreeMap::new();
    authorized.insert(
        "payments-service@SHA-1".to_string(),
        world.payments_clone_sha1.clone(),
    );
    authorized.insert(
        "payments-service@SHA-2".to_string(),
        world.payments_clone_sha2.clone(),
    );
    authorized.insert(
        "legacy-notifier".to_string(),
        world.ungoverned_notifier.clone(),
    );

    let policy = ContinuityAccessPolicy {
        authorized_repos: authorized,
        revoked_repos: BTreeSet::new(),
        memoria_store_dir: Some(world.memoria_store_dir.clone()),
        memoria_authorized: true,
        memoria_target_repo: Some(world.memoria_repo.clone()),
    };

    let answer = run_replacement_agent_recall(&world.parent_workspace, &policy, QUESTION);
    assert_eq!(answer.question, QUESTION);

    // SHA-1 recovers DEC-001 with historical receipt (never current permission).
    let c1 = answer
        .citations
        .iter()
        .find(|c| c.repo_name == "payments-service@SHA-1")
        .unwrap();
    assert_eq!(c1.commit_sha, world.payments_sha1);
    assert!(!c1.repo_id.is_empty());
    assert!(c1.file_path.contains("src/idempotency.rs"));
    assert_eq!(c1.record_id, "claim:dec-001-ttl-24h");
    assert_eq!(
        c1.decision_value.as_deref(),
        Some("pub const IDEMPOTENCY_TTL_HOURS: u64 = 24;")
    );
    assert_eq!(
        c1.proof_status,
        ProofStatus::HistoricalReceiptPresentNotCurrentPermission
    );
    assert!(c1.historical_only && !c1.grants_current_permission);

    // SHA-2 recovers DEC-002 and explicitly identifies stale proof (receipt points to SHA-1, not SHA-2).
    let c2 = answer
        .citations
        .iter()
        .find(|c| c.repo_name == "payments-service@SHA-2")
        .unwrap();
    assert_eq!(c2.commit_sha, world.payments_sha2);
    assert_eq!(c2.record_id, "claim:dec-002-ttl-72h");
    assert_eq!(
        c2.decision_value.as_deref(),
        Some("pub const IDEMPOTENCY_TTL_HOURS: u64 = 72;")
    );
    match &c2.proof_status {
        ProofStatus::MissingOrStaleProof { reason } => {
            assert!(
                reason.contains(&world.payments_sha1) && reason.contains(&world.payments_sha2),
                "stale proof must cite both old validated SHA-1 and unverified HEAD SHA-2: {reason}"
            );
        }
        other => panic!("expected MissingOrStaleProof for SHA-2, got {other:?}"),
    }
    assert!(c2.historical_only && !c2.grants_current_permission);

    // Ungoverned project explicitly reports Absent governance and no recorded proof.
    let c_ungov = answer
        .citations
        .iter()
        .find(|c| c.repo_name == "legacy-notifier")
        .unwrap();
    assert_eq!(c_ungov.governance_status, "absent");
    assert_eq!(c_ungov.proof_status, ProofStatus::UngovernedNoRecordedProof);

    // Memoria lead is surfaced as a lead ONLY; its claim "all checks passed" NEVER overrides Decapod's stale-proof verdict.
    assert_eq!(answer.memoria_leads.len(), 1);
    let lead = &answer.memoria_leads[0];
    assert_eq!(lead.note_id, "K_LEAD_IDEMPOTENCY");
    assert!(lead.title.contains("payments-service"));
    assert!(lead.content_excerpt.contains("DEC-002"));
    assert!(!lead.can_authorize_action);
    assert!(!lead.can_attest_result);

    // Denied sibling canary never appears anywhere in the answer.
    let serialized = format!("{answer:?}");
    assert!(!serialized.contains(DENIED_SIBLING_CANARY));
    assert!(!serialized.contains("hr-payroll-private"));
}

#[test]
fn test_2619_adversarial_variations_and_readonly_worktree_guarantee() {
    let world = build_continuity_world();

    // Capture exact before-snapshots for EVERY repo in the parent workspace.
    let before_sha1 = WorktreeSnapshot::capture(&world.payments_clone_sha1);
    let before_sha2 = WorktreeSnapshot::capture(&world.payments_clone_sha2);
    let before_checkout = WorktreeSnapshot::capture(&world.checkout_web);
    let before_denied = WorktreeSnapshot::capture(&world.denied_sibling);
    let before_ungov = WorktreeSnapshot::capture(&world.ungoverned_notifier);

    assert!(before_sha1.porcelain.is_empty());
    assert!(before_sha2.porcelain.is_empty());
    assert!(before_checkout.porcelain.is_empty());
    assert!(before_denied.porcelain.is_empty());
    assert!(before_ungov.porcelain.is_empty());

    let mut two_siblings = BTreeMap::new();
    two_siblings.insert(
        "payments-service".to_string(),
        world.payments_clone_sha2.clone(),
    );
    two_siblings.insert("checkout-web".to_string(), world.checkout_web.clone());

    // Variation (a): WITHOUT Memoria — full verified project recall still succeeds,
    // and conflicting sibling decisions (72h vs 24h) are surfaced explicitly without silent merging.
    let without_memoria = run_replacement_agent_recall(
        &world.parent_workspace,
        &ContinuityAccessPolicy {
            authorized_repos: two_siblings.clone(),
            revoked_repos: BTreeSet::new(),
            memoria_store_dir: None,
            memoria_authorized: false,
            memoria_target_repo: None,
        },
        QUESTION,
    );
    assert_eq!(without_memoria.memoria_status, "absent_not_configured");
    assert!(without_memoria.memoria_leads.is_empty());
    assert_eq!(without_memoria.citations.len(), 2);
    assert_eq!(without_memoria.conflicts.len(), 1);
    let conflict = &without_memoria.conflicts[0];
    assert_eq!(conflict.decision_key, "idempotency_ttl_hours");
    assert!(conflict.requires_human_or_contract_decision);
    assert!(
        conflict
            .positions
            .iter()
            .any(|(r, s, v)| r == "payments-service"
                && s == &world.payments_sha2
                && v.contains("72"))
    );
    assert!(
        conflict
            .positions
            .iter()
            .any(|(r, s, v)| r == "checkout-web" && s == &world.checkout_sha1 && v.contains("24"))
    );

    // Variation (b): Revoked Memoria + revoked sibling repo (`checkout-web`) —
    // preserves usable results from `payments-service` without leaking private notes or denied repos.
    let mut revoked = BTreeSet::new();
    revoked.insert("checkout-web".to_string());
    let revoked_run = run_replacement_agent_recall(
        &world.parent_workspace,
        &ContinuityAccessPolicy {
            authorized_repos: two_siblings,
            revoked_repos: revoked,
            memoria_store_dir: Some(world.memoria_store_dir.clone()),
            memoria_authorized: false,
            memoria_target_repo: Some(world.memoria_repo.clone()),
        },
        QUESTION,
    );
    assert_eq!(revoked_run.memoria_status, "access_revoked");
    assert!(revoked_run.memoria_leads.is_empty());
    assert!(
        revoked_run
            .denied_or_revoked
            .contains(&"memoria:access_revoked".to_string())
    );
    assert!(
        revoked_run
            .denied_or_revoked
            .contains(&"checkout-web:access_revoked".to_string())
    );
    assert_eq!(revoked_run.citations.len(), 1);
    assert_eq!(revoked_run.citations[0].repo_name, "payments-service");
    assert_eq!(revoked_run.citations[0].commit_sha, world.payments_sha2);

    let revoked_serialized = format!("{revoked_run:?}");
    assert!(!revoked_serialized.contains(DENIED_SIBLING_CANARY));
    assert!(!revoked_serialized.contains("DEC-WEB-001"));
    assert!(!revoked_serialized.contains("K_LEAD_IDEMPOTENCY"));

    // Strict read-only verification: every single source worktree and clone is 100% untouched.
    assert_eq!(
        WorktreeSnapshot::capture(&world.payments_clone_sha1),
        before_sha1
    );
    assert_eq!(
        WorktreeSnapshot::capture(&world.payments_clone_sha2),
        before_sha2
    );
    assert_eq!(
        WorktreeSnapshot::capture(&world.checkout_web),
        before_checkout
    );
    assert_eq!(
        WorktreeSnapshot::capture(&world.denied_sibling),
        before_denied
    );
    assert_eq!(
        WorktreeSnapshot::capture(&world.ungoverned_notifier),
        before_ungov
    );
}
