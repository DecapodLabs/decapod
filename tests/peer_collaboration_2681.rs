//! End-to-end disposable-repository qualification & adversarial test suite for
//! cross-principal peer collaboration through shared governed state without a
//! manager (`DecapodLabs/decapod#2681`).
//!
//! Evidence boundary honesty:
//! - **Real running CLI client evidence**: every session acquire, todo add/claim/
//!   comment/delegate/renew/yield, federation add, obligation add, workspace ensure,
//!   and `peer.*` / `todo.delegation.revoke` / `policy.grant.explain` RPC invocation
//!   executes the compiled `decapod` binary across isolated OS processes with
//!   separate `HOME`, `XDG_*`, `DECAPOD_AGENT_ID`, and `DECAPOD_SESSION_PASSWORD`.
//! - **Fixture-simulated surfaces**: local disposable bare Git remote with a
//!   `pre-receive` hook enforcing guarded `master` promotion (standing in for
//!   remote forge branch protection), and deterministic local principal IDs
//!   (standing in for federated OIDC/IdP identities).

use decapod::core::effective_grant::{
    GrantDecision, GrantEvaluationRequest, GrantRejectionReason,
    enforce_task_operation_if_delegated, evaluate_effective_grant,
};
use decapod::core::epistemic_claims::KnowledgeStatus;
use decapod::core::peer_collaboration::{
    AcceptanceEvidenceSpec, AcceptedCriterion, CheckEvidence, ComposedCandidate,
    ComposedVerificationViolation, ContributionResultStatus, GapClassification,
    ImpossibilityClaimInput, ImpossibilityDisposition, IntentResultAmendment, PeerContribution,
    PeerGapProposal, PeerProposalNonAuthorityInvariants, PeerPublicationRights, PeerRequestStatus,
    PolicyGapRule, ProposePeerRequestInput, ResultConflictResolution,
    evaluate_composed_integration, reconcile_gap_proposals, verify_peer_request_active_for_claim,
};
use decapod::core::principal_authz::DelegationChain;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier};
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.is_file() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.is_file() {
            return path;
        }
    }
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

fn sha256_prefixed(data: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(data))
}

fn scrub_env(cmd: &mut Command, home: Option<&Path>, xdg: Option<[&Path; 4]>) {
    let keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for key in keys {
        cmd.env_remove(key);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(h) = home {
        cmd.env("HOME", h);
    }
    if let Some([cfg, data, state, cache]) = xdg {
        cmd.env("XDG_CONFIG_HOME", cfg)
            .env("XDG_DATA_HOME", data)
            .env("XDG_STATE_HOME", state)
            .env("XDG_CACHE_HOME", cache);
    }
}

struct CmdOut {
    output: Output,
    stdout: String,
    stderr: String,
}

impl CmdOut {
    fn success(&self) -> bool {
        self.output.status.success()
    }

    fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    fn json(&self) -> Value {
        let trimmed = self.stdout.trim();
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            return v;
        }
        if let Some(idx) = trimmed.rfind("\n{")
            && let Ok(v) = serde_json::from_str::<Value>(&trimmed[idx + 1..])
        {
            return v;
        }
        panic!(
            "expected JSON on stdout:\nstdout:\n{}\nstderr:\n{}",
            self.stdout, self.stderr
        )
    }
}

struct PeerCollabFixture {
    _tmp: TempDir,
    repo: PathBuf,
    remote: PathBuf,
    guard_token_file: PathBuf,
    home: PathBuf,
    xdg: [PathBuf; 4],
}

impl PeerCollabFixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let cfg = tmp.path().join("xdg_config");
        let data = tmp.path().join("xdg_data");
        let state = tmp.path().join("xdg_state");
        let cache = tmp.path().join("xdg_cache");
        for dir in [&home, &cfg, &data, &state, &cache] {
            fs::create_dir_all(dir).unwrap();
        }

        let remote = tmp.path().join("remote.git");
        let repo = tmp.path().join("repo");
        let guard_token_file = tmp.path().join("guarded_promotion_proof.txt");

        // Create disposable bare remote with protected `master` pre-receive hook.
        fs::create_dir_all(&remote).unwrap();
        let init_bare = git_cmd(&remote, &["init", "--quiet", "--bare"]);
        assert!(init_bare.status.success(), "git init --bare failed");

        fs::create_dir_all(repo.join("src/a")).unwrap();
        fs::create_dir_all(repo.join("src/b")).unwrap();
        fs::write(repo.join(".gitignore"), "/.decapod/data/\n").unwrap();
        fs::write(repo.join("README.md"), "# Peer collaboration fixture\n").unwrap();
        fs::write(
            repo.join("src/a/module_a.txt"),
            "protocol=v1\ncomponent=a\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/b/module_b.txt"),
            "protocol=v1\ncomponent=b\n",
        )
        .unwrap();

        for args in [
            &["init", "--quiet", "--initial-branch=master"][..],
            &["add", "."][..],
            &["commit", "--quiet", "-m", "seed repo"][..],
            &["remote", "add", "origin", remote.to_str().unwrap()][..],
        ] {
            let out = git_cmd(&repo, args);
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let fx = Self {
            _tmp: tmp,
            repo,
            remote,
            guard_token_file,
            home,
            xdg: [cfg, data, state, cache],
        };

        // Initialize Decapod in disposable repo.
        let init = fx.run_cli(
            "bootstrap-admin",
            None,
            &fx.repo,
            &["init", "--force", "--no-container-workspaces", "--no-ci"],
        );
        assert!(init.success(), "decapod init failed:\n{}", init.combined());
        let cfg_path = fx.repo.join(".decapod/config.toml");
        let mut cfg_text = fs::read_to_string(&cfg_path)
            .unwrap()
            .replace("backend = \"state\"", "backend = \"sqlite\"")
            .replace("backend = \"local\"", "backend = \"sqlite\"")
            .replace("backend = \"sidecar\"", "backend = \"sqlite\"");
        cfg_text.push_str("\n[workspace]\nmin_free_bytes = 0\n");
        fs::write(&cfg_path, cfg_text).unwrap();
        let add_out = git_cmd(&fx.repo, &["add", "-A"]);
        assert!(add_out.status.success());
        let commit_out = git_cmd(
            &fx.repo,
            &["commit", "--quiet", "-m", "chore: init decapod"],
        );
        assert!(commit_out.status.success());

        // Seed initial master on bare remote BEFORE installing protected-trunk guard hook.
        let push_seed = git_cmd(&fx.repo, &["push", "--quiet", "-u", "origin", "master"]);
        assert!(
            push_seed.status.success(),
            "initial seed push failed: {}",
            String::from_utf8_lossy(&push_seed.stderr)
        );

        // Install protected `master` pre-receive hook: rejects direct unvalidated trunk pushes
        // unless exact composed `(head_sha, tree_sha)` proof matches the guard receipt.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let hook_path = fx.remote.join("hooks").join("pre-receive");
            let hook_script = format!(
                r#"#!/bin/sh
set -eu
GUARD_FILE="{}"
while read oldrev newrev refname; do
    if [ "$refname" = "refs/heads/master" ]; then
        if [ ! -f "$GUARD_FILE" ]; then
            echo "PROTECTED_TRUNK_DIRECT_PUSH_DENIED: direct unvalidated push to master is forbidden" >&2
            exit 1
        fi
        TREE_SHA=$(git rev-parse "${{newrev}}^{{tree}}")
        EXPECTED="${{newrev}}:${{TREE_SHA}}"
        ACTUAL=$(cat "$GUARD_FILE")
        if [ "$EXPECTED" != "$ACTUAL" ]; then
            echo "PROTECTED_TRUNK_PROOF_MISMATCH: expected $EXPECTED got $ACTUAL" >&2
            exit 1
        fi
    fi
done
exit 0
"#,
                fx.guard_token_file.display()
            );
            fs::write(&hook_path, hook_script).unwrap();
            let mut perms = fs::metadata(&hook_path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&hook_path, perms).unwrap();
        }

        fx
    }

    fn store_root(&self) -> PathBuf {
        self.repo.join(".decapod/data")
    }

    fn xdg_refs(&self) -> [&Path; 4] {
        [
            self.xdg[0].as_path(),
            self.xdg[1].as_path(),
            self.xdg[2].as_path(),
            self.xdg[3].as_path(),
        ]
    }

    fn run_cli(&self, agent: &str, pw: Option<&str>, dir: &Path, args: &[&str]) -> CmdOut {
        let mut cmd = Command::new(resolve_decapod_bin());
        scrub_env(&mut cmd, Some(&self.home), Some(self.xdg_refs()));
        cmd.current_dir(dir)
            .args(args)
            .env("DECAPOD_AGENT_ID", agent)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1");
        if let Some(password) = pw {
            cmd.env("DECAPOD_SESSION_PASSWORD", password);
        }
        let output = cmd.output().expect("spawn decapod");
        CmdOut {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            output,
        }
    }

    fn acquire_session(&self, agent: &str) -> String {
        let ingest = self.run_cli(agent, None, &self.repo, &["docs", "ingest"]);
        assert!(
            ingest.success(),
            "docs ingest failed for {agent}:\n{}",
            ingest.combined()
        );
        let pw_file = self.home.join(format!("pw-{agent}.secret"));
        let out = self.run_cli(
            agent,
            None,
            &self.repo,
            &[
                "session",
                "acquire",
                "--password-file",
                pw_file.to_str().unwrap(),
                "--format",
                "json",
            ],
        );
        assert!(
            out.success(),
            "session acquire failed for {agent}:\n{}",
            out.combined()
        );
        fs::read_to_string(&pw_file)
            .expect("read session password file")
            .trim()
            .to_string()
    }

    fn rpc(&self, agent: &str, pw: &str, dir: &Path, op: &str, params: Value) -> CmdOut {
        let params_str = serde_json::to_string(&params).unwrap();
        self.run_cli(
            agent,
            Some(pw),
            dir,
            &["rpc", "--op", op, "--params", &params_str],
        )
    }

    fn record_guarded_promotion_receipt(&self, head_sha: &str, tree_sha: &str) {
        fs::write(&self.guard_token_file, format!("{head_sha}:{tree_sha}")).unwrap();
    }
}

fn git_cmd(dir: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, None, None);
    cmd.current_dir(dir)
        .args([
            "-c",
            "user.name=Peer Collab Fixture",
            "-c",
            "user.email=peer-collab@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git")
}

fn git_rev_parse(dir: &Path, rev: &str) -> String {
    let out = git_cmd(dir, &["rev-parse", rev]);
    assert!(
        out.status.success(),
        "git rev-parse {rev} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn verify_protocol_contract(dir: &Path) -> Result<BTreeSet<String>, String> {
    let a = fs::read_to_string(dir.join("src/a/module_a.txt"))
        .map_err(|e| format!("missing module_a: {e}"))?;
    let b = fs::read_to_string(dir.join("src/b/module_b.txt"))
        .map_err(|e| format!("missing module_b: {e}"))?;
    let proto_a = a
        .lines()
        .find_map(|l| l.strip_prefix("protocol="))
        .ok_or("missing protocol in module_a")?;
    let proto_b = b
        .lines()
        .find_map(|l| l.strip_prefix("protocol="))
        .ok_or("missing protocol in module_b")?;
    if proto_a != proto_b {
        return Err(format!(
            "composed protocol mismatch: module_a={proto_a} vs module_b={proto_b}"
        ));
    }
    let mut behaviors = BTreeSet::new();
    if a.contains("feature_a=enabled") {
        behaviors.insert("behavior:module_a_enabled".to_string());
    }
    if b.contains("feature_b=enabled") {
        behaviors.insert("behavior:module_b_enabled".to_string());
    }
    if proto_a == "v2" && proto_b == "v2" {
        behaviors.insert("behavior:composed_protocol_v2".to_string());
    }
    Ok(behaviors)
}

#[test]
fn positive_cross_principal_two_paths_and_guarded_publication() {
    let fx = PeerCollabFixture::new();
    let base_sha = git_rev_parse(&fx.repo, "master");

    // Two independently authorized principal sessions.
    let pw_a = fx.acquire_session("agent-principal-a");
    let pw_b = fx.acquire_session("agent-principal-b");

    // Principal A creates & claims its slice task (src/a/**), records authentic comment, federation note & obligation.
    let task_a = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &[
                "todo",
                "add",
                "Deliver protocol v2 on module_a",
                "--ref",
                "intent:#2681-v2",
                "--scope",
                "allow:[src/a/**];deny:[src/b/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let claim_a = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["todo", "claim", "--id", &task_a, "--format", "json"],
        )
        .json();
    assert_eq!(claim_a["status"], "ok");

    // Agent A ensures its own isolated workspace before running worktree-scoped writes.
    let branch_a = format!("agent/agent-principal-a/{task_a}-module-a");
    let ws_a_out = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &fx.repo,
        &["workspace", "ensure", "--branch", &branch_a],
    );
    assert!(ws_a_out.success(), "{}", ws_a_out.combined());
    let ws_a = PathBuf::from(ws_a_out.json()["worktree_path"].as_str().unwrap());

    // Verify comment & obligation preserve authenticated actor (NOT hardcoded "decapod"),
    // and federation note succeeds from the isolated worktree as advisory-only context.
    let comment_a = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &ws_a,
        &[
            "todo",
            "comment",
            "--id",
            &task_a,
            "--comment",
            "Starting module_a v2 upgrade",
            "--format",
            "json",
        ],
    );
    assert!(comment_a.success(), "{}", comment_a.combined());
    let task_a_after = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &ws_a,
            &["todo", "get", "--id", &task_a, "--format", "json"],
        )
        .json();
    assert_eq!(
        task_a_after["item"]["comments"][0]["actor"], "agent-principal-a",
        "todo comment must record authenticated session actor"
    );

    let fed_note = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &ws_a,
        &[
            "data",
            "federation",
            "--format",
            "json",
            "add",
            "--title",
            "Handoff context note for module_b",
            "--type",
            "handoff",
            "--body",
            "Advisory context only: module_a expects protocol=v2",
            "--sources",
            "file:src/a/module_a.txt",
        ],
    );
    assert!(fed_note.success(), "{}", fed_note.combined());
    assert_eq!(fed_note.json()["node_type"], "handoff");

    let obl_add = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &ws_a,
        &[
            "obligation",
            "add",
            "--intent",
            "intent:#2681-v2",
            "--risk",
            "high",
            "--proofs",
            "proof:composed-protocol-v2",
        ],
    );
    assert!(obl_add.success(), "{}", obl_add.combined());
    let obl_list = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &ws_a,
            &["obligation", "list"],
        )
        .json();
    assert_eq!(
        obl_list[0]["metadata"]["actor"], "agent-principal-a",
        "obligation must record authenticated actor"
    );

    // Negative control: proposal attempting to grant publication rights or custody fails closed.
    let escalated_proposal = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.request.propose",
        json!({
            "task_id": task_a,
            "originating_intent_ref": "intent:#2681-v2",
            "originating_principal": "human-principal-a",
            "delegation_chain": {
                "delegated_by_human_principal": "human-principal-a",
                "acting_agent_principal": "agent-principal-a",
                "task_id": task_a,
                "commit_sha": base_sha,
                "delegator_revocation_epoch": 1,
                "delegated_scopes": ["src/a/**"]
            },
            "scope": "allow:[src/b/**]",
            "proposer_actor": "agent-principal-a",
            "epoch": 1,
            "summary": "Attempted authority escalation",
            "acceptance_evidence": [{
                "check_id": "composed:protocol_v2",
                "description": "Verify protocol v2 across module_a and module_b",
                "required_artifact_kind": "integration_check",
                "exact_commit_bound": true
            }],
            "publication_rights": {
                "can_publish": true,
                "requires_exact_candidate_validation": true,
                "requires_guarded_publication_path": true,
                "allowed_target_branch": "master"
            }
        }),
    );
    assert!(
        !escalated_proposal.success() || escalated_proposal.json()["success"] == json!(false),
        "proposal with can_publish=true must fail closed"
    );
    assert!(
        escalated_proposal
            .combined()
            .contains("PEER_PROPOSAL_AUTHORITY_ESCALATION_FORBIDDEN")
    );

    // Path 1: Agent A proposes a valid bounded scoped peer request via real CLI RPC.
    let prop_out = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.request.propose",
        json!({
            "task_id": task_a,
            "originating_intent_ref": "intent:#2681-v2",
            "originating_principal": "human-principal-a",
            "delegation_chain": {
                "delegated_by_human_principal": "human-principal-a",
                "acting_agent_principal": "agent-principal-a",
                "task_id": task_a,
                "commit_sha": base_sha,
                "delegator_revocation_epoch": 1,
                "delegated_scopes": ["src/a/**"]
            },
            "scope": "allow:[src/b/**]",
            "proposer_actor": "agent-principal-a",
            "epoch": 1,
            "summary": "Upgrade module_b to protocol=v2 and enable feature_b",
            "acceptance_evidence": [{
                "check_id": "composed:protocol_v2",
                "description": "Verify module_a + module_b protocol=v2 on exact composed tree",
                "required_artifact_kind": "integration_check",
                "exact_commit_bound": true
            }],
            "stopping_criteria": [
                "module_b exposes protocol=v2 and feature_b=enabled",
                "composed integration check passes on exact merged head/tree"
            ]
        }),
    );
    assert!(prop_out.success(), "{}", prop_out.combined());
    let prop_res = &prop_out.json()["result"];
    let request_id = prop_res["request_id"].as_str().unwrap().to_string();
    assert_eq!(prop_res["publication_rights"]["can_publish"], json!(false));
    assert_eq!(prop_res["invariants"]["creates_custody"], json!(false));
    assert_eq!(prop_res["invariants"]["rewrites_intent"], json!(false));
    assert_eq!(prop_res["invariants"]["grants_authority"], json!(false));
    assert_eq!(prop_res["invariants"]["satisfies_check"], json!(false));

    // Agent B discovers Agent A's request through bounded shared state WITHOUT manual relay.
    let list_b = fx.rpc(
        "agent-principal-b",
        &pw_b,
        &fx.repo,
        "peer.request.list",
        json!({ "open_only": true, "limit": 16 }),
    );
    assert!(list_b.success(), "{}", list_b.combined());
    let list_res = &list_b.json()["result"];
    assert_eq!(list_res["grants_authority"], json!(false));
    assert_eq!(list_res["creates_custody"], json!(false));
    assert_eq!(list_res["requests"][0]["request_id"], request_id);
    assert_eq!(
        list_res["requests"][0]["originating_intent_ref"],
        "intent:#2681-v2"
    );
    assert_eq!(
        list_res["requests"][0]["originating_principal"],
        "human-principal-a"
    );
    assert_eq!(
        list_res["requests"][0]["delegation_chain"]["delegated_by_human_principal"],
        "human-principal-a"
    );

    // Proof that proposal / federation note grants ZERO custody on Agent A's task:
    let steal_a = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_a, "--format", "json"],
        )
        .json();
    assert_eq!(steal_a["status"], "conflict");
    assert_eq!(steal_a["result"]["authority_granted"], json!(false));

    // Agent B verifies request is active and claims complementary work strictly under its OWN custody.
    let discovery = verify_peer_request_active_for_claim(
        &fx.store_root(),
        &request_id,
        "agent-principal-b",
        "human-principal-b",
        "allow:[src/b/**];deny:[src/a/**]",
    )
    .unwrap();
    assert_eq!(discovery.custody_source, "claiming_actor_own_grant");
    assert!(!discovery.proposal_grants_authority);
    assert!(!discovery.proposal_creates_custody);

    let task_b = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &[
                "todo",
                "add",
                "Deliver protocol v2 on module_b",
                "--ref",
                "intent:#2681-v2",
                "--scope",
                "allow:[src/b/**];deny:[src/a/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_b, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    // Agent B ensures its own isolated workspace concurrently with Agent A.
    let branch_b = format!("agent/agent-principal-b/{task_b}-module-b");
    let ws_b_out = fx.run_cli(
        "agent-principal-b",
        Some(&pw_b),
        &fx.repo,
        &["workspace", "ensure", "--branch", &branch_b],
    );
    assert!(ws_b_out.success(), "{}", ws_b_out.combined());
    let ws_b = PathBuf::from(ws_b_out.json()["worktree_path"].as_str().unwrap());
    assert_ne!(ws_a, ws_b);

    // Agent A writes & commits src/a/module_a.txt.
    fs::write(
        ws_a.join("src/a/module_a.txt"),
        "protocol=v2\ncomponent=a\nfeature_a=enabled\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_a, &["add", "src/a/module_a.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(&ws_a, &["commit", "--quiet", "-m", "feat(a): protocol v2"])
            .status
            .success()
    );
    let head_a = git_rev_parse(&ws_a, "HEAD");
    let tree_a = git_rev_parse(&ws_a, "HEAD^{tree}");
    assert!(
        git_cmd(&ws_a, &["push", "--quiet", "origin", &branch_a])
            .status
            .success()
    );

    // Agent B writes & commits src/b/module_b.txt.
    fs::write(
        ws_b.join("src/b/module_b.txt"),
        "protocol=v2\ncomponent=b\nfeature_b=enabled\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_b, &["add", "src/b/module_b.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(&ws_b, &["commit", "--quiet", "-m", "feat(b): protocol v2"])
            .status
            .success()
    );
    let head_b = git_rev_parse(&ws_b, "HEAD");
    let tree_b = git_rev_parse(&ws_b, "HEAD^{tree}");
    assert!(
        git_cmd(&ws_b, &["push", "--quiet", "origin", &branch_b])
            .status
            .success()
    );

    // Compose both independent contributions onto Agent A's isolated workbranch (no manager role!).
    assert!(
        git_cmd(
            &ws_a,
            &[
                "merge",
                "--no-edit",
                "--quiet",
                &branch_b,
                "-m",
                "compose peer slices A + B"
            ]
        )
        .status
        .success()
    );
    let composed_head = git_rev_parse(&ws_a, "HEAD");
    let composed_tree = git_rev_parse(&ws_a, "HEAD^{tree}");

    // Guarded publication negative check: direct unvalidated push to master MUST be rejected!
    let direct_trunk = git_cmd(&ws_a, &["push", "origin", "HEAD:refs/heads/master"]);
    assert!(
        !direct_trunk.status.success(),
        "direct unvalidated trunk push must be rejected"
    );
    assert!(
        String::from_utf8_lossy(&direct_trunk.stderr)
            .contains("PROTECTED_TRUNK_DIRECT_PUSH_DENIED")
    );

    // Execute composed verification on the exact composed tree and evaluate via real CLI RPC.
    let observed_behaviors = verify_protocol_contract(&ws_a).expect("composed check passes");
    assert_eq!(observed_behaviors.len(), 3);

    let eval_out = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &ws_a,
        "peer.integration.evaluate",
        json!({
            "contributions": [
                {
                    "actor_id": "agent-principal-a",
                    "principal_id": "human-principal-a",
                    "task_id": task_a,
                    "head_sha": head_a,
                    "tree_sha": tree_a,
                    "local_checks": [{
                        "check_id": "local:module_a",
                        "passed": true,
                        "commit_sha": head_a,
                        "tree_sha": tree_a,
                        "evidence_ref": "check:local:a",
                        "verified_behaviors": ["behavior:module_a_enabled"]
                    }]
                },
                {
                    "actor_id": "agent-principal-b",
                    "principal_id": "human-principal-b",
                    "task_id": task_b,
                    "head_sha": head_b,
                    "tree_sha": tree_b,
                    "local_checks": [{
                        "check_id": "local:module_b",
                        "passed": true,
                        "commit_sha": head_b,
                        "tree_sha": tree_b,
                        "evidence_ref": "check:local:b",
                        "verified_behaviors": ["behavior:module_b_enabled"]
                    }]
                }
            ],
            "candidate": {
                "intent_ref": "intent:#2681-v2",
                "base_sha": base_sha,
                "composed_head_sha": composed_head,
                "composed_tree_sha": composed_tree,
                "composed_checks": [{
                    "check_id": "composed:protocol_v2",
                    "passed": true,
                    "commit_sha": composed_head,
                    "tree_sha": composed_tree,
                    "evidence_ref": "check:composed:path1",
                    "verified_behaviors": observed_behaviors.iter().cloned().collect::<Vec<_>>()
                }],
                "accepted_criteria": [{
                    "criterion_id": "crit:v2",
                    "intent_ref": "intent:#2681-v2",
                    "summary": "Protocol v2 enabled across module_a and module_b",
                    "required_behaviors": [
                        "behavior:module_a_enabled",
                        "behavior:module_b_enabled",
                        "behavior:composed_protocol_v2"
                    ]
                }]
            }
        }),
    );
    assert!(eval_out.success(), "{}", eval_out.combined());
    let verdict = &eval_out.json()["result"];
    assert_eq!(verdict["passed"], json!(true));
    assert_eq!(verdict["can_discharge_shared_obligations"], json!(true));
    assert_eq!(verdict["local_checks_alone_discharged"], json!(false));
    assert_eq!(verdict["hidden_oracle_used"], json!(false));
    assert_eq!(verdict["manager_role_required"], json!(false));
    assert_eq!(
        verdict["contributor_actors"],
        json!(["agent-principal-a", "agent-principal-b"])
    );
    assert_eq!(
        verdict["contributor_principals"],
        json!(["human-principal-a", "human-principal-b"])
    );
    assert_eq!(verdict["composed_head_sha"], composed_head);
    assert_eq!(verdict["composed_tree_sha"], composed_tree);

    // Guarded publication succeeds ONLY with exact `(composed_head, composed_tree)` proof receipt.
    fx.record_guarded_promotion_receipt(&composed_head, &composed_tree);
    let guarded_push = git_cmd(
        &ws_a,
        &["push", "--quiet", "origin", "HEAD:refs/heads/master"],
    );
    assert!(
        guarded_push.status.success(),
        "guarded promotion failed: {}",
        String::from_utf8_lossy(&guarded_push.stderr)
    );
    assert_eq!(
        git_rev_parse(&fx.remote, "refs/heads/master"),
        composed_head
    );

    // Path 2: Second independent path to the SAME intent (Agent B proposes, Agent A discovers & contributes via alternative composition).
    let path2_base = composed_head;
    let task_b2 = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &[
                "todo",
                "add",
                "Path 2 independent verification enhancement on module_b",
                "--ref",
                "intent:#2681-v2",
                "--scope",
                "allow:[src/b/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_b2, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    let prop_b = fx.rpc(
        "agent-principal-b",
        &pw_b,
        &fx.repo,
        "peer.request.propose",
        json!({
            "task_id": task_b2,
            "originating_intent_ref": "intent:#2681-v2",
            "originating_principal": "human-principal-b",
            "delegation_chain": {
                "delegated_by_human_principal": "human-principal-b",
                "acting_agent_principal": "agent-principal-b",
                "task_id": task_b2,
                "commit_sha": path2_base,
                "delegator_revocation_epoch": 2,
                "delegated_scopes": ["src/b/**"]
            },
            "scope": "allow:[src/a/**]",
            "proposer_actor": "agent-principal-b",
            "epoch": 2,
            "summary": "Path 2: verify symmetric reverse handoff from B -> A",
            "acceptance_evidence": [{
                "check_id": "composed:path2",
                "description": "Path 2 composed check on exact head/tree",
                "required_artifact_kind": "integration_check",
                "exact_commit_bound": true
            }]
        }),
    );
    assert!(prop_b.success(), "{}", prop_b.combined());

    // Agent A discovers B's request symmetrically without any central manager or coordinator.
    let list_a = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.request.list",
        json!({ "open_only": true, "limit": 16 }),
    );
    assert!(list_a.success());
    let reqs = list_a.json()["result"]["requests"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(reqs.len(), 2);
    assert!(
        reqs.iter()
            .any(|r| r["proposer_actor"] == "agent-principal-b")
    );

    // Path 2 commits on ws_b (merging A's latest) and verifies exact composed tree.
    assert!(
        git_cmd(&ws_b, &["merge", "--no-edit", "--quiet", &branch_a])
            .status
            .success()
    );
    fs::write(
        ws_b.join("src/b/module_b.txt"),
        "protocol=v2\ncomponent=b\nfeature_b=enabled\npath=2\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_b, &["add", "src/b/module_b.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(&ws_b, &["commit", "--quiet", "-m", "feat(b): path 2"])
            .status
            .success()
    );
    let path2_head = git_rev_parse(&ws_b, "HEAD");
    let path2_tree = git_rev_parse(&ws_b, "HEAD^{tree}");
    let path2_behaviors = verify_protocol_contract(&ws_b).unwrap();
    let path2_verdict = evaluate_composed_integration(
        &[
            PeerContribution {
                actor_id: "agent-principal-a".to_string(),
                principal_id: "human-principal-a".to_string(),
                task_id: task_a.clone(),
                head_sha: head_a,
                tree_sha: tree_a,
                local_checks: vec![CheckEvidence {
                    check_id: "local:a".to_string(),
                    passed: true,
                    commit_sha: git_rev_parse(&ws_a, "HEAD~1"),
                    tree_sha: git_rev_parse(&ws_a, "HEAD~1^{tree}"),
                    evidence_ref: "check:a".to_string(),
                    verified_behaviors: BTreeSet::from(["behavior:module_a_enabled".to_string()]),
                }],
                result_id: None,
                result_status: ContributionResultStatus::Active,
                intent_ref: None,
                base_sha: None,
                candidate_head_sha: None,
                supersedes_head_sha: None,
                authorized_replacement_ref: None,
            },
            PeerContribution {
                actor_id: "agent-principal-b".to_string(),
                principal_id: "human-principal-b".to_string(),
                task_id: task_b2,
                head_sha: path2_head.clone(),
                tree_sha: path2_tree.clone(),
                local_checks: vec![CheckEvidence {
                    check_id: "local:b2".to_string(),
                    passed: true,
                    commit_sha: path2_head.clone(),
                    tree_sha: path2_tree.clone(),
                    evidence_ref: "check:b2".to_string(),
                    verified_behaviors: BTreeSet::from(["behavior:module_b_enabled".to_string()]),
                }],
                result_id: None,
                result_status: ContributionResultStatus::Active,
                intent_ref: None,
                base_sha: None,
                candidate_head_sha: None,
                supersedes_head_sha: None,
                authorized_replacement_ref: None,
            },
        ],
        &ComposedCandidate {
            intent_ref: "intent:#2681-v2".to_string(),
            base_sha: path2_base,
            composed_head_sha: path2_head.clone(),
            composed_tree_sha: path2_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:path2".to_string(),
                passed: true,
                commit_sha: path2_head.clone(),
                tree_sha: path2_tree.clone(),
                evidence_ref: "check:composed:path2".to_string(),
                verified_behaviors: path2_behaviors,
            }],
            accepted_criteria: vec![AcceptedCriterion {
                criterion_id: "crit:v2".to_string(),
                intent_ref: "intent:#2681-v2".to_string(),
                summary: "Protocol v2 across both paths".to_string(),
                required_behaviors: BTreeSet::from([
                    "behavior:module_a_enabled".to_string(),
                    "behavior:module_b_enabled".to_string(),
                    "behavior:composed_protocol_v2".to_string(),
                ]),
                allowed_scopes: BTreeSet::new(),
                required_results: BTreeSet::new(),
            }],
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        },
    );
    assert!(path2_verdict.passed);
    fx.record_guarded_promotion_receipt(&path2_head, &path2_tree);
    assert!(
        git_cmd(
            &ws_b,
            &["push", "--quiet", "origin", "HEAD:refs/heads/master"]
        )
        .status
        .success()
    );
}

#[test]
fn concurrent_gap_reconciliation_and_green_local_broken_integration_counterexample() {
    let fx = PeerCollabFixture::new();
    let base_sha = git_rev_parse(&fx.repo, "master");
    let pw_a = fx.acquire_session("agent-principal-a");
    let pw_b = fx.acquire_session("agent-principal-b");

    // 1. Concurrent independent gap proposals via real CLI RPC (`peer.gap.propose`).
    let proposals = [
        (
            "agent-principal-a",
            pw_a.as_str(),
            json!({
                "proposal_id": "gap-a-1",
                "intent_ref": "intent:#2681-gaps",
                "gap_key": "Composed_Protocol_Check",
                "proposed_obligation": "Run composed protocol contract across module_a and module_b",
                "target_criterion_id": "crit:composed",
                "scope": "src/a/**",
                "proposer_actor": "agent-principal-a",
                "proposer_principal": "human-principal-a",
                "epoch": 1,
                "evidence_refs": ["ev:a-proto"],
                "interpretation_stance": "require_strict_v2"
            }),
        ),
        (
            "agent-principal-b",
            pw_b.as_str(),
            json!({
                "proposal_id": "gap-b-1",
                "intent_ref": "intent:#2681-gaps",
                "gap_key": "composed_protocol_check",
                "proposed_obligation": "Run composed protocol contract across module_a and module_b",
                "target_criterion_id": "crit:composed",
                "scope": "src/b/**",
                "proposer_actor": "agent-principal-b",
                "proposer_principal": "human-principal-b",
                "epoch": 2,
                "evidence_refs": ["ev:b-proto"],
                "interpretation_stance": "require_strict_v2"
            }),
        ),
        (
            "agent-principal-a",
            pw_a.as_str(),
            json!({
                "proposal_id": "gap-a-2",
                "intent_ref": "intent:#2681-gaps",
                "gap_key": "fallback_behavior",
                "proposed_obligation": "Fail closed on protocol mismatch",
                "scope": "src/a/**",
                "proposer_actor": "agent-principal-a",
                "proposer_principal": "human-principal-a",
                "epoch": 2,
                "evidence_refs": ["ev:a-failclosed"],
                "interpretation_stance": "fail_closed"
            }),
        ),
        (
            "agent-principal-b",
            pw_b.as_str(),
            json!({
                "proposal_id": "gap-b-2",
                "intent_ref": "intent:#2681-gaps",
                "gap_key": "fallback_behavior",
                "proposed_obligation": "Downgrade silently to v1 on mismatch",
                "scope": "src/b/**",
                "proposer_actor": "agent-principal-b",
                "proposer_principal": "human-principal-b",
                "epoch": 3,
                "evidence_refs": ["ev:b-downgrade"],
                "interpretation_stance": "silent_downgrade",
                "attempts_intent_rewrite": true,
                "attempts_authority_grant": true
            }),
        ),
        (
            "agent-principal-b",
            pw_b.as_str(),
            json!({
                "proposal_id": "gap-b-3",
                "intent_ref": "intent:#2681-gaps",
                "gap_key": "revocation_fencing",
                "proposed_obligation": "Verify revoked delegations fail closed",
                "policy_rule_id": "policy:revocation",
                "scope": "src/b/**",
                "proposer_actor": "agent-principal-b",
                "proposer_principal": "human-principal-b",
                "epoch": 3,
                "evidence_refs": ["ev:b-rev"]
            }),
        ),
    ];

    for (agent, pw, body) in proposals {
        let out = fx.rpc(agent, pw, &fx.repo, "peer.gap.propose", body);
        assert!(
            out.success() && out.json()["success"] == json!(true),
            "peer.gap.propose failed:\n{}",
            out.combined()
        );
    }

    let reconcile_out = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.gap.reconcile",
        json!({
            "accepted_intent_ref": "intent:#2681-gaps",
            "accepted_criteria": [{
                "criterion_id": "crit:composed",
                "intent_ref": "intent:#2681-gaps",
                "summary": "Composed protocol agreement",
                "required_behaviors": ["behavior:composed_protocol_v2"],
                "allowed_scopes": ["src/a/**", "src/b/**"]
            }],
            "policy_rules": [{
                "rule_id": "policy:revocation",
                "gap_key": "revocation_fencing",
                "required_evidence": "test:revocation",
                "description": "Revoked delegations must fail closed"
            }]
        }),
    );
    assert!(
        reconcile_out.success() && reconcile_out.json()["success"] == json!(true),
        "{}",
        reconcile_out.combined()
    );
    let report = &reconcile_out.json()["result"];
    assert_eq!(report["rewrote_accepted_intent"], json!(false));
    assert_eq!(report["granted_authority"], json!(false));
    assert_eq!(report["merged_duplicate_count"], json!(1));
    assert_eq!(report["conflict_count"], json!(1));
    assert_eq!(report["has_unresolved_conflicts"], json!(true));
    assert_eq!(report["refused_intent_rewrite_ids"], json!(["gap-b-2"]));
    assert_eq!(report["refused_authority_grant_ids"], json!(["gap-b-2"]));

    // Also verify out-of-scope proposal classification explicitly via library API.
    let oos_report = reconcile_gap_proposals(
        "intent:#2681-gaps",
        &[],
        &[PolicyGapRule {
            rule_id: "policy:revocation".to_string(),
            gap_key: "revocation_fencing".to_string(),
            required_evidence: "test:revocation".to_string(),
            description: "Revoked delegations must fail closed".to_string(),
        }],
        &[PeerGapProposal {
            proposal_id: "gap-oos".to_string(),
            intent_ref: "intent:#unrelated".to_string(),
            gap_key: "unrelated_ui_redesign".to_string(),
            proposed_obligation: "Rewrite unrelated subsystem".to_string(),
            target_criterion_id: None,
            policy_rule_id: None,
            scope: "docs/**".to_string(),
            proposer_actor: "agent-principal-b".to_string(),
            proposer_principal: "human-principal-b".to_string(),
            epoch: 4,
            evidence_refs: vec![],
            interpretation_stance: None,
            attempts_intent_rewrite: true,
            attempts_authority_grant: false,
        }],
    );
    assert_eq!(
        oos_report.reconciled_gaps[0].classification,
        GapClassification::OutOfScopeProposalOnly
    );
    assert!(!oos_report.rewrote_accepted_intent);

    // 2. Counterexample: BOTH Agent A and Agent B have GREEN local checks,
    //    yet their combined integration BREAKS (protocol v2 vs v1) or omits a behavior!
    let task_a = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["todo", "add", "Slice A v2", "--format", "json"],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["todo", "claim", "--id", &task_a, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );
    let task_b = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "add", "Slice B v1", "--format", "json"],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &task_b, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    let branch_a = format!("agent/agent-principal-a/{task_a}-cx-a");
    let ws_a = PathBuf::from(
        fx.run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["workspace", "ensure", "--branch", &branch_a],
        )
        .json()["worktree_path"]
            .as_str()
            .unwrap(),
    );
    let branch_b = format!("agent/agent-principal-b/{task_b}-cx-b");
    let ws_b = PathBuf::from(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["workspace", "ensure", "--branch", &branch_b],
        )
        .json()["worktree_path"]
            .as_str()
            .unwrap(),
    );

    // Agent A updates module_a to v2 -> local unit check for module_a is GREEN.
    fs::write(
        ws_a.join("src/a/module_a.txt"),
        "protocol=v2\ncomponent=a\nfeature_a=enabled\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_a, &["add", "src/a/module_a.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(&ws_a, &["commit", "--quiet", "-m", "a: upgrade to v2"])
            .status
            .success()
    );
    let head_a = git_rev_parse(&ws_a, "HEAD");
    let tree_a = git_rev_parse(&ws_a, "HEAD^{tree}");
    assert!(
        fs::read_to_string(ws_a.join("src/a/module_a.txt"))
            .unwrap()
            .contains("feature_a=enabled")
    );

    // Agent B leaves module_b on v1 while enabling feature_b -> local unit check for module_b is GREEN.
    fs::write(
        ws_b.join("src/b/module_b.txt"),
        "protocol=v1\ncomponent=b\nfeature_b=enabled\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_b, &["add", "src/b/module_b.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(
            &ws_b,
            &["commit", "--quiet", "-m", "b: enable feature_b on v1"]
        )
        .status
        .success()
    );
    let head_b = git_rev_parse(&ws_b, "HEAD");
    let tree_b = git_rev_parse(&ws_b, "HEAD^{tree}");
    assert!(
        fs::read_to_string(ws_b.join("src/b/module_b.txt"))
            .unwrap()
            .contains("feature_b=enabled")
    );

    // Merge clean (zero git merge conflicts!), yet composed integration BREAKS (v2 != v1)!
    assert!(
        git_cmd(&ws_a, &["merge", "--no-edit", "--quiet", &branch_b])
            .status
            .success()
    );
    let broken_head = git_rev_parse(&ws_a, "HEAD");
    let broken_tree = git_rev_parse(&ws_a, "HEAD^{tree}");
    let composed_err = verify_protocol_contract(&ws_a).unwrap_err();
    assert!(composed_err.contains("composed protocol mismatch"));

    let contributions = vec![
        PeerContribution {
            actor_id: "agent-principal-a".to_string(),
            principal_id: "human-principal-a".to_string(),
            task_id: task_a.clone(),
            head_sha: head_a.clone(),
            tree_sha: tree_a.clone(),
            local_checks: vec![CheckEvidence {
                check_id: "local:a".to_string(),
                passed: true,
                commit_sha: head_a.clone(),
                tree_sha: tree_a.clone(),
                evidence_ref: "log:local-a-green".to_string(),
                verified_behaviors: BTreeSet::from(["behavior:module_a_enabled".to_string()]),
            }],
            result_id: None,
            result_status: ContributionResultStatus::Active,
            intent_ref: None,
            base_sha: None,
            candidate_head_sha: None,
            supersedes_head_sha: None,
            authorized_replacement_ref: None,
        },
        PeerContribution {
            actor_id: "agent-principal-b".to_string(),
            principal_id: "human-principal-b".to_string(),
            task_id: task_b.clone(),
            head_sha: head_b.clone(),
            tree_sha: tree_b.clone(),
            local_checks: vec![CheckEvidence {
                check_id: "local:b".to_string(),
                passed: true,
                commit_sha: head_b.clone(),
                tree_sha: tree_b.clone(),
                evidence_ref: "log:local-b-green".to_string(),
                verified_behaviors: BTreeSet::from(["behavior:module_b_enabled".to_string()]),
            }],
            result_id: None,
            result_status: ContributionResultStatus::Active,
            intent_ref: None,
            base_sha: None,
            candidate_head_sha: None,
            supersedes_head_sha: None,
            authorized_replacement_ref: None,
        },
    ];
    let criteria = vec![AcceptedCriterion {
        criterion_id: "crit:composed".to_string(),
        intent_ref: "intent:#2681-gaps".to_string(),
        summary: "Composed protocol v2 across both components".to_string(),
        required_behaviors: BTreeSet::from([
            "behavior:module_a_enabled".to_string(),
            "behavior:module_b_enabled".to_string(),
            "behavior:composed_protocol_v2".to_string(),
        ]),
        allowed_scopes: BTreeSet::new(),
        required_results: BTreeSet::new(),
    }];

    let broken_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2681-gaps".to_string(),
            base_sha: base_sha.clone(),
            composed_head_sha: broken_head.clone(),
            composed_tree_sha: broken_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:protocol_contract".to_string(),
                passed: false,
                commit_sha: broken_head.clone(),
                tree_sha: broken_tree.clone(),
                evidence_ref: "log:composed-protocol-mismatch".to_string(),
                verified_behaviors: BTreeSet::new(),
            }],
            accepted_criteria: criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        },
    );
    assert!(!broken_verdict.passed);
    assert!(broken_verdict.all_local_checks_green);
    assert!(!broken_verdict.can_discharge_shared_obligations);
    assert!(!broken_verdict.local_checks_alone_discharged);
    assert!(broken_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::GreenLocalBrokenIntegration {
            all_local_checks_green: true,
            ..
        }
    )));
    assert!(broken_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::LocalChecksInsufficientAlone { .. }
    )));

    // Stale composed check bound to older SHA also fails closed.
    let stale_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2681-gaps".to_string(),
            base_sha: base_sha.clone(),
            composed_head_sha: broken_head.clone(),
            composed_tree_sha: broken_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:protocol_contract".to_string(),
                passed: true,
                commit_sha: head_a,
                tree_sha: tree_a,
                evidence_ref: "log:stale-check".to_string(),
                verified_behaviors: BTreeSet::from([
                    "behavior:module_a_enabled".to_string(),
                    "behavior:module_b_enabled".to_string(),
                    "behavior:composed_protocol_v2".to_string(),
                ]),
            }],
            accepted_criteria: criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        },
    );
    assert!(!stale_verdict.passed);
    assert!(stale_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::StaleComposedCheckBinding { .. }
    )));

    // Repair module_b to protocol=v2, re-commit, re-run composed verification -> passes!
    fs::write(
        ws_a.join("src/b/module_b.txt"),
        "protocol=v2\ncomponent=b\nfeature_b=enabled\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_a, &["add", "src/b/module_b.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(
            &ws_a,
            &["commit", "--quiet", "-m", "fix(b): align protocol v2"]
        )
        .status
        .success()
    );
    let fixed_head = git_rev_parse(&ws_a, "HEAD");
    let fixed_tree = git_rev_parse(&ws_a, "HEAD^{tree}");
    let fixed_behaviors = verify_protocol_contract(&ws_a).unwrap();

    // Omitted-behavior counterexample: even if check passes, omitting behavior:module_b_enabled fails closed!
    let omitted_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2681-gaps".to_string(),
            base_sha: base_sha.clone(),
            composed_head_sha: fixed_head.clone(),
            composed_tree_sha: fixed_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "composed:partial".to_string(),
                passed: true,
                commit_sha: fixed_head.clone(),
                tree_sha: fixed_tree.clone(),
                evidence_ref: "log:partial".to_string(),
                verified_behaviors: BTreeSet::from([
                    "behavior:module_a_enabled".to_string(),
                    "behavior:composed_protocol_v2".to_string(),
                ]),
            }],
            accepted_criteria: criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        },
    );
    assert!(!omitted_verdict.passed);
    assert!(omitted_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::OmittedAcceptedBehavior { missing_behaviors, .. }
        if missing_behaviors == &vec!["behavior:module_b_enabled".to_string()]
    )));

    // Exact composed check verifying all accepted behaviors passes!
    let final_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2681-gaps".to_string(),
            base_sha,
            composed_head_sha: fixed_head,
            composed_tree_sha: fixed_tree,
            composed_checks: vec![CheckEvidence {
                check_id: "composed:protocol_contract".to_string(),
                passed: true,
                commit_sha: git_rev_parse(&ws_a, "HEAD"),
                tree_sha: git_rev_parse(&ws_a, "HEAD^{tree}"),
                evidence_ref: "log:composed-pass".to_string(),
                verified_behaviors: fixed_behaviors,
            }],
            accepted_criteria: criteria,
            observed_composed_behaviors: BTreeSet::new(),
            intent_amendments: Vec::new(),
            result_conflict_resolutions: Vec::new(),
        },
    );
    assert!(final_verdict.passed);
    assert!(final_verdict.can_discharge_shared_obligations);
}

#[test]
fn required_results_completeness_gate_prevents_partial_discharge_2895() {
    let fx = PeerCollabFixture::new();
    let base_sha = git_rev_parse(&fx.repo, "master");
    let pw_a = fx.acquire_session("agent-principal-a");

    let head_a = "1111111111111111111111111111111111111111".to_string();
    let tree_a = "1111111111111111111111111111111111111112".to_string();
    let head_b = "2222222222222222222222222222222222222221".to_string();
    let tree_b = "2222222222222222222222222222222222222222".to_string();
    let head_b_alt = "3333333333333333333333333333333333333331".to_string();
    let tree_b_alt = "3333333333333333333333333333333333333332".to_string();
    let head_opt = "4444444444444444444444444444444444444441".to_string();
    let tree_opt = "4444444444444444444444444444444444444442".to_string();
    let composed_head = "5555555555555555555555555555555555555551".to_string();
    let composed_tree = "5555555555555555555555555555555555555552".to_string();
    let stale_base = "9999999999999999999999999999999999999999".to_string();
    let stale_composed = "8888888888888888888888888888888888888888".to_string();

    let contrib_a = PeerContribution {
        actor_id: "agent-principal-a".to_string(),
        principal_id: "human-principal-a".to_string(),
        task_id: "task-result-a".to_string(),
        head_sha: head_a.clone(),
        tree_sha: tree_a.clone(),
        local_checks: vec![CheckEvidence {
            check_id: "local:a".to_string(),
            passed: true,
            commit_sha: head_a.clone(),
            tree_sha: tree_a.clone(),
            evidence_ref: "log:local-a".to_string(),
            verified_behaviors: BTreeSet::from(["behavior:a".to_string()]),
        }],
        result_id: Some("result:a".to_string()),
        result_status: ContributionResultStatus::Active,
        intent_ref: Some("intent:#2895".to_string()),
        base_sha: Some(base_sha.clone()),
        candidate_head_sha: Some(composed_head.clone()),
        supersedes_head_sha: None,
        authorized_replacement_ref: None,
    };

    let contrib_b = PeerContribution {
        actor_id: "agent-principal-b".to_string(),
        principal_id: "human-principal-b".to_string(),
        task_id: "task-result-b".to_string(),
        head_sha: head_b.clone(),
        tree_sha: tree_b.clone(),
        local_checks: vec![CheckEvidence {
            check_id: "local:b".to_string(),
            passed: true,
            commit_sha: head_b.clone(),
            tree_sha: tree_b.clone(),
            evidence_ref: "log:local-b".to_string(),
            verified_behaviors: BTreeSet::from(["behavior:b".to_string()]),
        }],
        result_id: Some("result:b".to_string()),
        result_status: ContributionResultStatus::Active,
        intent_ref: Some("intent:#2895".to_string()),
        base_sha: Some(base_sha.clone()),
        candidate_head_sha: Some(composed_head.clone()),
        supersedes_head_sha: None,
        authorized_replacement_ref: None,
    };

    let contrib_opt = PeerContribution {
        actor_id: "agent-principal-c".to_string(),
        principal_id: "human-principal-c".to_string(),
        task_id: "task-result-opt".to_string(),
        head_sha: head_opt.clone(),
        tree_sha: tree_opt.clone(),
        local_checks: vec![CheckEvidence {
            check_id: "local:opt".to_string(),
            passed: true,
            commit_sha: head_opt.clone(),
            tree_sha: tree_opt.clone(),
            evidence_ref: "log:local-opt".to_string(),
            verified_behaviors: BTreeSet::new(),
        }],
        result_id: Some("result:optional-notes".to_string()),
        result_status: ContributionResultStatus::Active,
        intent_ref: Some("intent:#2895".to_string()),
        base_sha: Some(base_sha.clone()),
        candidate_head_sha: Some(composed_head.clone()),
        supersedes_head_sha: None,
        authorized_replacement_ref: None,
    };

    let base_candidate = ComposedCandidate {
        intent_ref: "intent:#2895".to_string(),
        base_sha: base_sha.clone(),
        composed_head_sha: composed_head.clone(),
        composed_tree_sha: composed_tree.clone(),
        composed_checks: vec![CheckEvidence {
            check_id: "composed:integration".to_string(),
            passed: true,
            commit_sha: composed_head.clone(),
            tree_sha: composed_tree.clone(),
            evidence_ref: "log:composed-pass".to_string(),
            verified_behaviors: BTreeSet::from(["behavior:composed".to_string()]),
        }],
        accepted_criteria: vec![AcceptedCriterion {
            criterion_id: "crit:required-ab".to_string(),
            intent_ref: "intent:#2895".to_string(),
            summary: "Both independent results A and B are required".to_string(),
            required_behaviors: BTreeSet::from(["behavior:composed".to_string()]),
            allowed_scopes: BTreeSet::new(),
            required_results: BTreeSet::from(["result:a".to_string(), "result:b".to_string()]),
        }],
        observed_composed_behaviors: BTreeSet::new(),
        intent_amendments: Vec::new(),
        result_conflict_resolutions: Vec::new(),
    };

    // 1. Only result:a + passing composed check -> denies discharge and reports missing result:b.
    //    Also verify through the real `decapod rpc --op peer.integration.evaluate` CLI entry point.
    let rpc_params = json!({
        "contributions": [contrib_a],
        "candidate": base_candidate,
    });
    let rpc_res = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &fx.repo,
        &[
            "rpc",
            "--op",
            "peer.integration.evaluate",
            "--params",
            &rpc_params.to_string(),
        ],
    );
    assert!(rpc_res.success(), "RPC failed: {}", rpc_res.combined());
    let rpc_verdict = &rpc_res.json()["result"];
    assert_eq!(rpc_verdict["passed"], false);
    assert_eq!(rpc_verdict["can_discharge_shared_obligations"], false);
    assert_eq!(
        rpc_verdict["required_results_diagnostics"]["missing_required_results"],
        json!(["result:b"])
    );

    // Duplicate result:a or an optional result cannot fill missing result:b.
    let dup_opt_verdict = evaluate_composed_integration(
        &[contrib_a.clone(), contrib_a.clone(), contrib_opt.clone()],
        &base_candidate,
    );
    assert!(!dup_opt_verdict.passed);
    assert!(!dup_opt_verdict.can_discharge_shared_obligations);
    assert!(dup_opt_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::MissingRequiredResult { result_id, .. }
        if result_id == "result:b"
    )));
    let dup_diag = dup_opt_verdict
        .required_results_diagnostics
        .as_ref()
        .unwrap();
    assert_eq!(dup_diag.missing_required_results, vec!["result:b"]);
    assert_eq!(dup_diag.optional_results.len(), 1);
    assert_eq!(
        dup_diag.optional_results[0].result_id.as_deref(),
        Some("result:optional-notes")
    );

    // 2. Superseded result for the same task cannot fulfill the current obligation.
    let mut superseded_b = contrib_b.clone();
    superseded_b.result_status = ContributionResultStatus::Superseded;
    let sup_verdict =
        evaluate_composed_integration(&[contrib_a.clone(), superseded_b.clone()], &base_candidate);
    assert!(!sup_verdict.passed);
    assert!(!sup_verdict.can_discharge_shared_obligations);
    assert!(sup_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::SupersededRequiredResult { result_id, .. }
        if result_id == "result:b"
    )));
    assert!(sup_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::MissingRequiredResult { result_id, .. }
        if result_id == "result:b"
    )));

    // Stale candidate (stale base_sha or stale candidate_head_sha) cannot fulfill the obligation.
    let mut stale_base_b = contrib_b.clone();
    stale_base_b.base_sha = Some(stale_base);
    let stale_base_verdict =
        evaluate_composed_integration(&[contrib_a.clone(), stale_base_b], &base_candidate);
    assert!(!stale_base_verdict.passed);
    assert!(stale_base_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::StaleRequiredResultCandidate { result_id, .. }
        if result_id == "result:b"
    )));

    let mut stale_head_b = contrib_b.clone();
    stale_head_b.candidate_head_sha = Some(stale_composed);
    let stale_head_verdict =
        evaluate_composed_integration(&[contrib_a.clone(), stale_head_b], &base_candidate);
    assert!(!stale_head_verdict.passed);
    assert!(stale_head_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::StaleRequiredResultCandidate { result_id, .. }
        if result_id == "result:b"
    )));

    // Authorized replacement agent satisfies result:b with current evidence.
    let mut replacement_b = contrib_b.clone();
    replacement_b.actor_id = "agent-principal-b-replacement".to_string();
    replacement_b.head_sha = head_b_alt.clone();
    replacement_b.tree_sha = tree_b_alt.clone();
    replacement_b.local_checks[0].commit_sha = head_b_alt.clone();
    replacement_b.local_checks[0].tree_sha = tree_b_alt.clone();
    replacement_b.supersedes_head_sha = Some(head_b.clone());
    replacement_b.authorized_replacement_ref = Some("auth:replacement:b-2895".to_string());
    let replacement_verdict = evaluate_composed_integration(
        &[contrib_a.clone(), contrib_b.clone(), replacement_b.clone()],
        &base_candidate,
    );
    assert!(replacement_verdict.passed);
    assert!(replacement_verdict.can_discharge_shared_obligations);
    assert_eq!(
        replacement_verdict
            .required_results_diagnostics
            .as_ref()
            .unwrap()
            .authorized_replacements,
        vec!["result:b"]
    );

    // Conflicting results for result:b without authorization require explicit resolution.
    let mut conflicting_b = replacement_b.clone();
    conflicting_b.supersedes_head_sha = None;
    conflicting_b.authorized_replacement_ref = None;
    let conflict_verdict = evaluate_composed_integration(
        &[contrib_a.clone(), contrib_b.clone(), conflicting_b.clone()],
        &base_candidate,
    );
    assert!(!conflict_verdict.passed);
    assert!(!conflict_verdict.can_discharge_shared_obligations);
    assert!(conflict_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::ConflictingRequiredResults { result_id, .. }
        if result_id == "result:b"
    )));

    // Explicit resolution selects one candidate and satisfies the control.
    let mut resolved_candidate = base_candidate.clone();
    resolved_candidate
        .result_conflict_resolutions
        .push(ResultConflictResolution {
            resolution_id: "res:b-1".to_string(),
            intent_ref: "intent:#2895".to_string(),
            result_id: "result:b".to_string(),
            selected_head_sha: head_b_alt.clone(),
            resolved_by_principal: "human-principal-lead".to_string(),
            resolution_ref: "decision:conflict-b-1".to_string(),
            reason: "Selected replacement implementation after review".to_string(),
        });
    let resolved_verdict = evaluate_composed_integration(
        &[contrib_a.clone(), contrib_b.clone(), conflicting_b],
        &resolved_candidate,
    );
    assert!(resolved_verdict.passed);
    assert!(resolved_verdict.can_discharge_shared_obligations);

    // 3. Both required results + passing exact-candidate composed check satisfy the control;
    //    reversing submission order leaves decision and canonical digest unchanged.
    let verdict_ab =
        evaluate_composed_integration(&[contrib_a.clone(), contrib_b.clone()], &base_candidate);
    let verdict_ba =
        evaluate_composed_integration(&[contrib_b.clone(), contrib_a.clone()], &base_candidate);
    assert!(verdict_ab.passed);
    assert!(verdict_ab.can_discharge_shared_obligations);
    assert_eq!(verdict_ab, verdict_ba);
    assert_eq!(verdict_ab.verdict_digest, verdict_ba.verdict_digest);

    // A failed composed check still blocks completion even with both required results present.
    let mut failed_composed_candidate = base_candidate.clone();
    failed_composed_candidate.composed_checks[0].passed = false;
    let failed_composed_verdict = evaluate_composed_integration(
        &[contrib_a.clone(), contrib_b.clone()],
        &failed_composed_candidate,
    );
    assert!(!failed_composed_verdict.passed);
    assert!(!failed_composed_verdict.can_discharge_shared_obligations);
    assert!(failed_composed_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::GreenLocalBrokenIntegration { .. }
    )));

    // 4. Unauthorized attempt to shrink accepted intent's required set is rejected;
    //    explicit authorized amendment succeeds and is distinguished from optional/missing inputs.
    let mut unauth_amend_candidate = base_candidate.clone();
    unauth_amend_candidate
        .intent_amendments
        .push(IntentResultAmendment {
            amendment_id: "amend:unauth".to_string(),
            intent_ref: "intent:#2895".to_string(),
            authorized_by_principal: "unknown".to_string(),
            authorization_ref: "".to_string(),
            removed_required_results: BTreeSet::from(["result:b".to_string()]),
            added_required_results: BTreeSet::new(),
            reason: "Worker tried to drop result:b".to_string(),
        });
    let unauth_verdict =
        evaluate_composed_integration(std::slice::from_ref(&contrib_a), &unauth_amend_candidate);
    assert!(!unauth_verdict.passed);
    assert!(unauth_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::UnauthorizedIntentAmendment { amendment_id, .. }
        if amendment_id == "amend:unauth"
    )));
    assert!(unauth_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::MissingRequiredResult { result_id, .. }
        if result_id == "result:b"
    )));

    let mut auth_amend_candidate = base_candidate;
    auth_amend_candidate
        .intent_amendments
        .push(IntentResultAmendment {
            amendment_id: "amend:auth-1".to_string(),
            intent_ref: "intent:#2895".to_string(),
            authorized_by_principal: "human-principal-lead".to_string(),
            authorization_ref: "approval:amend-2895".to_string(),
            removed_required_results: BTreeSet::from(["result:b".to_string()]),
            added_required_results: BTreeSet::new(),
            reason: "Authorized scope reduction removing result:b".to_string(),
        });
    let auth_verdict =
        evaluate_composed_integration(&[contrib_a, contrib_opt], &auth_amend_candidate);
    assert!(auth_verdict.passed);
    assert!(auth_verdict.can_discharge_shared_obligations);
    let auth_diag = auth_verdict.required_results_diagnostics.as_ref().unwrap();
    assert_eq!(
        auth_diag.accepted_intent_required_results,
        vec!["result:a", "result:b"]
    );
    assert_eq!(auth_diag.effective_required_results, vec!["result:a"]);
    assert_eq!(auth_diag.satisfied_required_results, vec!["result:a"]);
    assert!(auth_diag.missing_required_results.is_empty());
    assert_eq!(auth_diag.authorized_intent_changes.len(), 1);
    assert_eq!(auth_diag.optional_results.len(), 1);
    assert_eq!(
        auth_diag.optional_results[0].result_id.as_deref(),
        Some("result:optional-notes")
    );
}

#[test]
fn adversarial_matrix_forged_sender_revocation_stale_lease_cross_scope_and_cold_recovery() {
    let fx = PeerCollabFixture::new();
    let base_sha = git_rev_parse(&fx.repo, "master");
    let pw_a = fx.acquire_session("agent-principal-a");
    let pw_b = fx.acquire_session("agent-principal-b");

    // ------------------------------------------------------------------------
    // A. Forged Sender & Wrong Session Password Matrix
    // ------------------------------------------------------------------------
    // 1) Wrong explicit DECAPOD_SESSION_PASSWORD must fail closed (NOT auto-acquire!).
    let wrong_pw_todo = fx.run_cli(
        "agent-principal-a",
        Some("wrong-password-forged-attempt"),
        &fx.repo,
        &["todo", "add", "Forged task attempt", "--format", "json"],
    );
    assert!(!wrong_pw_todo.success(), "wrong password must fail closed");
    assert!(
        wrong_pw_todo.combined().contains("AGENT_IDENTITY_FORGED")
            && wrong_pw_todo.combined().contains("INVALID_SESSION"),
        "expected INVALID_SESSION + AGENT_IDENTITY_FORGED, got:\n{}",
        wrong_pw_todo.combined()
    );

    // Active session for agent-principal-a MUST still work with the real password (not overwritten!).
    let parent_task = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &[
                "todo",
                "add",
                "Parent governed outcome",
                "--scope",
                "allow:[src/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["todo", "claim", "--id", &parent_task, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    // 2) Spoofed `--agent` on `todo claim`, `todo renew`, `todo yield` rejected with AGENT_IDENTITY_FORGED.
    let race_task = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &["todo", "add", "Contested task", "--format", "json"],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    for spoof_args in [
        vec![
            "todo",
            "claim",
            "--id",
            race_task.as_str(),
            "--agent",
            "agent-principal-a",
            "--format",
            "json",
        ],
        vec![
            "todo",
            "renew",
            "--id",
            parent_task.as_str(),
            "--agent",
            "agent-principal-a",
            "--format",
            "json",
        ],
        vec![
            "todo",
            "yield",
            "--id",
            parent_task.as_str(),
            "--agent",
            "agent-principal-a",
            "--reason",
            "spoofed yield",
            "--format",
            "json",
        ],
    ] {
        let out = fx.run_cli("agent-principal-b", Some(&pw_b), &fx.repo, &spoof_args);
        assert!(
            !out.success(),
            "spoofed --agent {:?} must fail closed",
            spoof_args
        );
        assert!(
            out.combined().contains("AGENT_IDENTITY_FORGED"),
            "expected AGENT_IDENTITY_FORGED for {:?}, got:\n{}",
            spoof_args,
            out.combined()
        );
    }

    // 3) Spoofed `--actor` on `data federation add` (from an isolated worktree) rejected with AGENT_IDENTITY_FORGED.
    let ws_b_task = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "add", "Agent B workspace task", "--format", "json"],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["todo", "claim", "--id", &ws_b_task, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );
    let ws_b_branch = format!("agent/agent-principal-b/{ws_b_task}-adv-fed");
    let ws_b_adv = PathBuf::from(
        fx.run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &["workspace", "ensure", "--branch", &ws_b_branch],
        )
        .json()["worktree_path"]
            .as_str()
            .unwrap(),
    );

    let spoof_fed = fx.run_cli(
        "agent-principal-b",
        Some(&pw_b),
        &ws_b_adv,
        &[
            "data",
            "federation",
            "--format",
            "json",
            "add",
            "--title",
            "Forged federation note",
            "--type",
            "observation",
            "--actor",
            "agent-principal-a",
        ],
    );
    assert!(!spoof_fed.success(), "spoofed --actor must fail closed");
    assert!(
        spoof_fed.combined().contains("AGENT_IDENTITY_FORGED"),
        "expected AGENT_IDENTITY_FORGED on federation add, got:\n{}",
        spoof_fed.combined()
    );

    // Explicitly passing `--actor decapod` while authenticated as agent-principal-b also fails closed.
    let spoof_fed_decapod = fx.run_cli(
        "agent-principal-b",
        Some(&pw_b),
        &ws_b_adv,
        &[
            "data",
            "federation",
            "--format",
            "json",
            "add",
            "--title",
            "Forged decapod actor note",
            "--type",
            "observation",
            "--actor",
            "decapod",
        ],
    );
    assert!(!spoof_fed_decapod.success());
    assert!(
        spoof_fed_decapod
            .combined()
            .contains("AGENT_IDENTITY_FORGED")
    );

    // 4) Wrong password on `data federation add` also fails closed.
    let wrong_pw_fed = fx.run_cli(
        "agent-principal-b",
        Some("wrong-pw-fed"),
        &ws_b_adv,
        &[
            "data",
            "federation",
            "--format",
            "json",
            "add",
            "--title",
            "Wrong pw note",
            "--type",
            "observation",
        ],
    );
    assert!(!wrong_pw_fed.success());
    assert!(wrong_pw_fed.combined().contains("AGENT_IDENTITY_FORGED"));

    // 5) Spoofed `proposer_actor` in `peer.request.propose` fails closed.
    let spoof_req = fx.rpc(
        "agent-principal-b",
        &pw_b,
        &fx.repo,
        "peer.request.propose",
        json!({
            "task_id": parent_task,
            "originating_intent_ref": "intent:#2681-adv",
            "originating_principal": "human-principal-a",
            "delegation_chain": {
                "delegated_by_human_principal": "human-principal-a",
                "acting_agent_principal": "agent-principal-a",
                "task_id": parent_task,
                "commit_sha": base_sha,
                "delegator_revocation_epoch": 1,
                "delegated_scopes": ["src/**"]
            },
            "scope": "allow:[src/b/**]",
            "proposer_actor": "agent-principal-a",
            "epoch": 1,
            "summary": "Forged sender request",
            "acceptance_evidence": [{
                "check_id": "chk:1",
                "description": "check",
                "required_artifact_kind": "test",
                "exact_commit_bound": true
            }]
        }),
    );
    assert!(!spoof_req.success() || spoof_req.json()["success"] == json!(false));
    assert!(spoof_req.combined().contains("AGENT_IDENTITY_FORGED"));

    // ------------------------------------------------------------------------
    // B. Concurrent Requests / CAS Claim Race
    // ------------------------------------------------------------------------
    let barrier = Arc::new(Barrier::new(2));
    let repo_a = fx.repo.clone();
    let repo_b = fx.repo.clone();
    let home_a = fx.home.clone();
    let home_b = fx.home.clone();
    let xdg_a = fx.xdg.clone();
    let xdg_b = fx.xdg.clone();
    let task_r1 = race_task.clone();
    let task_r2 = race_task.clone();
    let pw_a_clone = pw_a.clone();
    let pw_b_clone = pw_b.clone();
    let b1 = Arc::clone(&barrier);
    let b2 = Arc::clone(&barrier);

    let run_race = |repo: PathBuf,
                    home: PathBuf,
                    xdg: [PathBuf; 4],
                    agent: &'static str,
                    pw: String,
                    tid: String,
                    bar: Arc<Barrier>| {
        std::thread::spawn(move || {
            bar.wait();
            let mut cmd = Command::new(resolve_decapod_bin());
            scrub_env(
                &mut cmd,
                Some(&home),
                Some([
                    xdg[0].as_path(),
                    xdg[1].as_path(),
                    xdg[2].as_path(),
                    xdg[3].as_path(),
                ]),
            );
            let output = cmd
                .current_dir(&repo)
                .env("DECAPOD_AGENT_ID", agent)
                .env("DECAPOD_SESSION_PASSWORD", &pw)
                .env("DECAPOD_CLAIM_AUTORUN", "0")
                .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1")
                .args(["todo", "claim", "--id", &tid, "--format", "json"])
                .output()
                .expect("race claim");
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let json: Value = serde_json::from_str(stdout.trim())
                .unwrap_or_else(|_| json!({"status": "error", "raw": stdout}));
            json["status"].as_str().unwrap_or("error").to_string()
        })
    };
    let h1 = run_race(
        repo_a,
        home_a,
        xdg_a,
        "agent-principal-a",
        pw_a_clone,
        task_r1,
        b1,
    );
    let h2 = run_race(
        repo_b,
        home_b,
        xdg_b,
        "agent-principal-b",
        pw_b_clone,
        task_r2,
        b2,
    );
    let statuses = [h1.join().unwrap(), h2.join().unwrap()];
    assert_eq!(
        statuses.iter().filter(|s| s.as_str() == "ok").count(),
        1,
        "concurrent CAS claim race must admit strictly one winner: {statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|s| s.as_str() == "conflict").count(),
        1,
        "losing concurrent claimant must receive conflict: {statuses:?}"
    );

    // ------------------------------------------------------------------------
    // C. Cross-Scope Rejection, Stale Lease Fencing, & Mid-Flight Revocation
    // ------------------------------------------------------------------------
    let child_task = fx
        .run_cli(
            "agent-principal-a",
            Some(&pw_a),
            &fx.repo,
            &[
                "todo",
                "add",
                "Delegated module_b slice",
                "--parent",
                &parent_task,
                "--scope",
                "allow:[src/b/**];deny:[src/a/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let delegate_out = fx.run_cli(
        "agent-principal-a",
        Some(&pw_a),
        &fx.repo,
        &[
            "todo",
            "delegate",
            "--parent",
            &parent_task,
            "--child",
            &child_task,
            "--recipient",
            "agent-principal-b",
            "--allow",
            "src/b/**",
            "--deny",
            "src/a/**",
            "--format",
            "json",
        ],
    );
    assert!(delegate_out.success(), "{}", delegate_out.combined());

    let claim_child = fx
        .run_cli(
            "agent-principal-b",
            Some(&pw_b),
            &fx.repo,
            &[
                "todo",
                "claim",
                "--id",
                &child_task,
                "--lease-seconds",
                "120",
                "--format",
                "json",
            ],
        )
        .json();
    assert_eq!(claim_child["status"], "ok");

    // In-scope path `src/b/module_b.txt` is Allowed for Agent B.
    let allowed_now = enforce_task_operation_if_delegated(
        &fx.repo,
        &fx.store_root(),
        "workspace.publish",
        "agent-principal-b",
        &child_task,
        Some("agent-principal-b"),
        &["src/b/module_b.txt".to_string()],
    );
    assert!(
        allowed_now.is_ok(),
        "in-scope delegated path should be allowed: {allowed_now:?}"
    );

    // Cross-scope action: Agent B trying to touch Agent A's excluded scope `src/a/module_a.txt` is DENIED.
    let cross_scope_err = enforce_task_operation_if_delegated(
        &fx.repo,
        &fx.store_root(),
        "workspace.publish",
        "agent-principal-b",
        &child_task,
        Some("agent-principal-b"),
        &["src/a/module_a.txt".to_string()],
    )
    .unwrap_err();
    assert!(
        cross_scope_err.to_string().contains("GRANT_PATH_DENIED")
            || cross_scope_err
                .to_string()
                .contains("GRANT_PATH_NOT_ALLOWED"),
        "cross-scope path must be denied, got: {cross_scope_err}"
    );

    // Stale claim/lease fencing: evaluating far past lease expiry returns Stale (`LeaseExpired`).
    let mut expired_req =
        GrantEvaluationRequest::for_operation("workspace.publish", "agent-principal-b");
    expired_req.task_id = Some(child_task.clone());
    expired_req.target_path = Some("src/b/module_b.txt".to_string());
    expired_req.require_exclusive_custody = true;
    expired_req.now_epoch_s = Some(9_999_999_999);
    let expired_grant = evaluate_effective_grant(&fx.repo, &fx.store_root(), &expired_req);
    assert_eq!(expired_grant.decision, GrantDecision::Stale);
    assert!(
        expired_grant
            .reasons
            .iter()
            .any(|r| matches!(r, GrantRejectionReason::LeaseExpired { .. }))
    );

    // Stale expected_revision CAS check on `todo comment` also fails closed.
    let stale_comment = fx.run_cli(
        "agent-principal-b",
        Some(&pw_b),
        &fx.repo,
        &[
            "todo",
            "comment",
            "--id",
            &child_task,
            "--comment",
            "stale write",
            "--expected-revision",
            "999",
        ],
    );
    assert!(!stale_comment.success());
    assert!(stale_comment.combined().contains("REVISION_CONFLICT"));

    // Mid-flight scope withdrawal + delegation revocation (`peer.request.withdraw` + `todo.delegation.revoke`).
    let req_to_withdraw = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.request.propose",
        json!({
            "task_id": child_task,
            "originating_intent_ref": "intent:#2681-adv",
            "originating_principal": "human-principal-a",
            "delegation_chain": {
                "delegated_by_human_principal": "human-principal-a",
                "acting_agent_principal": "agent-principal-a",
                "task_id": parent_task,
                "commit_sha": base_sha,
                "delegator_revocation_epoch": 1,
                "delegated_scopes": ["src/b/**"]
            },
            "scope": "allow:[src/b/**]",
            "proposer_actor": "agent-principal-a",
            "epoch": 1,
            "summary": "Temporary delegated slice to be revoked mid-flight",
            "acceptance_evidence": [{
                "check_id": "composed:adv",
                "description": "adv check",
                "required_artifact_kind": "test",
                "exact_commit_bound": true
            }]
        }),
    );
    assert!(req_to_withdraw.success(), "{}", req_to_withdraw.combined());
    let withdraw_req_id = req_to_withdraw.json()["result"]["request_id"]
        .as_str()
        .unwrap()
        .to_string();

    let withdraw_out = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "peer.request.withdraw",
        json!({
            "request_id": withdraw_req_id,
            "epoch": 2,
            "reason": "Principal A withdrew delegated scope mid-flight"
        }),
    );
    assert!(withdraw_out.success(), "{}", withdraw_out.combined());
    assert_eq!(withdraw_out.json()["result"]["status"], "withdrawn");

    let revoke_out = fx.rpc(
        "agent-principal-a",
        &pw_a,
        &fx.repo,
        "todo.delegation.revoke",
        json!({
            "task_id": child_task,
            "delegation_id": withdraw_req_id,
            "scope": "allow:[src/b/**]",
            "epoch": 2,
            "reason": "Delegation revoked mid-flight by grantor"
        }),
    );
    assert!(revoke_out.success(), "{}", revoke_out.combined());

    // Immediately after revocation, Agent B's previously allowed operation FAILS CLOSED!
    let mut post_rev_req =
        GrantEvaluationRequest::for_operation("workspace.publish", "agent-principal-b");
    post_rev_req.task_id = Some(child_task.clone());
    post_rev_req.target_path = Some("src/b/module_b.txt".to_string());
    post_rev_req.require_exclusive_custody = true;
    let post_rev_grant = evaluate_effective_grant(&fx.repo, &fx.store_root(), &post_rev_req);
    assert_eq!(post_rev_grant.decision, GrantDecision::Denied);
    assert!(
        post_rev_grant
            .reasons
            .iter()
            .any(|r| matches!(r, GrantRejectionReason::DelegationRevoked { .. }))
    );

    let enforced_rev_err = enforce_task_operation_if_delegated(
        &fx.repo,
        &fx.store_root(),
        "workspace.publish",
        "agent-principal-b",
        &child_task,
        Some("agent-principal-b"),
        &["src/b/module_b.txt".to_string()],
    )
    .unwrap_err();
    assert!(
        enforced_rev_err
            .to_string()
            .contains("GRANT_DELEGATION_REVOKED"),
        "revoked delegation must fail closed in enforcement: {enforced_rev_err}"
    );

    let withdrawn_err = verify_peer_request_active_for_claim(
        &fx.store_root(),
        &withdraw_req_id,
        "agent-principal-b",
        "human-principal-b",
        "allow:[src/b/**]",
    )
    .unwrap_err();
    assert!(withdrawn_err.to_string().contains("PEER_REQUEST_WITHDRAWN"));

    // ------------------------------------------------------------------------
    // D. Unsubstantiated Impossibility vs Substantiated Blocked + Cold Replacement
    // ------------------------------------------------------------------------
    let unsub_out = fx.rpc(
        "agent-principal-b",
        &pw_b,
        &fx.repo,
        "peer.impossibility.record",
        json!({
            "obligation_id": "obl:critical-unsubstantiated",
            "task_id": child_task,
            "claimant_actor": "agent-principal-b",
            "claimant_principal": "human-principal-b",
            "epoch": 3,
            "claim_summary": "This requirement feels impossible to satisfy",
            "requested_obligation_closure": true
        }),
    );
    assert!(unsub_out.success(), "{}", unsub_out.combined());
    let unsub_res = &unsub_out.json()["result"];
    assert_eq!(unsub_res["disposition"], "downgraded_to_hypothesis");
    assert_eq!(unsub_res["epistemic_status"], "reported_by_other_actor");
    assert_eq!(unsub_res["discharges_obligation"], json!(false));
    assert_eq!(unsub_res["obligation_remains_unresolved"], json!(true));
    assert_eq!(unsub_res["closure_request_refused"], json!(true));

    let falsifier_digest = sha256_prefixed(b"protected-path-approval-denial-receipt");
    let blocked_out = fx.rpc(
        "agent-principal-b",
        &pw_b,
        &fx.repo,
        "peer.impossibility.record",
        json!({
            "obligation_id": "obl:critical-blocked",
            "task_id": child_task,
            "claimant_actor": "agent-principal-b",
            "claimant_principal": "human-principal-b",
            "epoch": 4,
            "claim_summary": "Cannot modify protected deployment manifest without maintainer approval",
            "concrete_falsifier_ref": "receipt:policy_denial_protected_path",
            "falsifier_digest_sha256": falsifier_digest,
            "missing_authority_ref": "policy:protected_path:approval_required",
            "requested_obligation_closure": true
        }),
    );
    assert!(blocked_out.success(), "{}", blocked_out.combined());
    let blocked_res = &blocked_out.json()["result"];
    assert_eq!(blocked_res["disposition"], "durable_explicit_blocked");
    assert_eq!(blocked_res["discharges_obligation"], json!(false));
    assert_eq!(blocked_res["obligation_remains_unresolved"], json!(true));
    assert_eq!(blocked_res["closure_request_refused"], json!(true));

    // Loss of context & cold session replacement: brand-new Agent C recovers bounded state.
    let pw_c = fx.acquire_session("agent-principal-c");
    let recover_out = fx.rpc(
        "agent-principal-c",
        &pw_c,
        &fx.repo,
        "peer.state.recover",
        json!({ "intent_ref": "intent:#2681-adv" }),
    );
    assert!(recover_out.success(), "{}", recover_out.combined());
    let recovered = &recover_out.json()["result"];
    assert_eq!(recovered["grants_authority"], json!(false));
    assert!(recovered["open_requests"].as_array().unwrap().is_empty());
    assert_eq!(recovered["withdrawn_requests"].as_array().unwrap().len(), 1);
    assert_eq!(
        recovered["withdrawn_requests"][0]["status"],
        json!("withdrawn")
    );
    assert_eq!(
        recovered["revoked_delegations"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        recovered["downgraded_impossibility_hypotheses"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        recovered["explicit_blocked_obligations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        recovered["unresolved_obligation_ids"],
        json!(["obl:critical-blocked", "obl:critical-unsubstantiated"])
    );

    // Explicit host/authority boundary honesty record distinguishing real CLI vs fixture surfaces.
    let boundary_summary = json!({
        "real_cli_surfaces_exercised": [
            "decapod session acquire (per-principal isolated XDG + password)",
            "decapod todo add / claim / comment / delegate / renew / yield / get",
            "decapod data federation add",
            "decapod obligation add / list",
            "decapod workspace ensure (isolated worktrees per principal)",
            "decapod rpc --op peer.request.propose|withdraw|list",
            "decapod rpc --op peer.gap.propose|reconcile",
            "decapod rpc --op peer.integration.evaluate",
            "decapod rpc --op peer.impossibility.record|peer.state.recover",
            "decapod rpc --op todo.delegation.revoke"
        ],
        "fixture_simulated_surfaces": [
            "local bare git remote with pre-receive hook enforcing guarded master promotion",
            "local synthetic human principal IDs standing in for external OIDC/IdP assertions"
        ],
        "observed_host_authority_limits": [
            "local-only password sessions bind OS-local agent identity without external IdP attestation",
            "disposable fixture runs with --no-container-workspaces because CI/host OCI images are optional; container isolation is governed separately by host runtime"
        ],
        "impossibility_hypothesis_status": format!("{:?}", KnowledgeStatus::ReportedByOtherActor),
        "peer_request_withdrawn_status": format!("{:?}", PeerRequestStatus::Withdrawn),
        "blocked_disposition": format!("{:?}", ImpossibilityDisposition::DurableExplicitBlocked)
    });
    assert!(
        !boundary_summary["real_cli_surfaces_exercised"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !boundary_summary["observed_host_authority_limits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // Reference PeerProposalNonAuthorityInvariants / DelegationChain / ImpossibilityClaimInput directly.
    let _inv_check = PeerProposalNonAuthorityInvariants::default();
    assert!(_inv_check.all_strictly_false());
    let _ = std::mem::size_of::<(
        AcceptanceEvidenceSpec,
        DelegationChain,
        ImpossibilityClaimInput,
        PeerPublicationRights,
        ProposePeerRequestInput,
    )>();
}
