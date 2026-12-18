//! End-to-end coordination conformance suite for DecapodLabs/decapod#2523:
//! Exercise bounded shared context, complementary task claims under contention,
//! dependency-bound proof credit, and composed shared-invariant qualification
//! together using existing contracts (#2048, #2492, #2493, #2495, #2050, #1935).

use decapod::core::evidence_query::evaluate_evidence_query_value;
use decapod::core::obligation_ledger::{
    CurrentDependencyRevision, DefectBoundaryKind, DefectDispositionRecord, DefectHandoffState,
    DefectImpactAssessment, DefectScopeDisposition, DependencyProofBinding, DependentProofRecord,
    InvalidationReason, evaluate_dependent_proof_invalidation,
};
use decapod::core::observability_projections::{
    ConstraintRelation, ConstraintRelationKind, JointCheckSpec, OverallReadinessVerdict,
    ValidationPlanQuery, evaluate_constraint_relations, project_validation_plan,
};
use decapod::core::store::{Store, StoreKind};
use decapod::core::todo::{ClaimMode, claim_task_with_lease, update_status};
use decapod::core::trajectory::{TrajectoryCheckStatus, TrajectoryInit, init_trajectory};
use decapod::plugins::knowledge::{
    AddKnowledgeParams, EngineeringLessonRecord, KnowledgeConflictPolicy, LESSON_SCHEMA_VERSION,
    LessonProvenanceClass, LessonQuery, add_attested_knowledge, add_attested_superseding_knowledge,
    add_engineering_lesson, add_knowledge, add_scoped_knowledge, log_retrieval_feedback,
    resolve_applicable_lessons, resolve_context, revoke_knowledge_decision,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn scrub_env(cmd: &mut Command, home: &Path, xdg: &Path) {
    let remove_keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for k in remove_keys {
        cmd.env_remove(k);
    }
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg.join("config"))
        .env("XDG_DATA_HOME", xdg.join("data"))
        .env("XDG_STATE_HOME", xdg.join("state"))
        .env("XDG_CACHE_HOME", xdg.join("cache"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .env("DECAPOD_VALIDATE_SKIP_TOOLING_GATES", "1");
}

fn git(dir: &Path, home: &Path, xdg: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, home, xdg);
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Coord Fixture",
            "-c",
            "user.email=coord@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn decapod_cmd(
    cwd: &Path,
    home: &Path,
    xdg: &Path,
    agent: &str,
    password: Option<&str>,
    args: &[&str],
) -> Output {
    let bin = fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).expect("resolve decapod binary");
    let mut cmd = Command::new(bin);
    scrub_env(&mut cmd, home, xdg);
    cmd.current_dir(cwd)
        .env("DECAPOD_AGENT_ID", agent)
        .args(args);
    if let Some(pw) = password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.output().expect("run decapod")
}

fn ok_json(out: Output, label: &str) -> Value {
    assert!(
        out.status.success(),
        "{label} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{label} invalid json ({e}):\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn acquire_session(cwd: &Path, home: &Path, xdg: &Path, agent: &str) -> String {
    let out = decapod_cmd(cwd, home, xdg, agent, None, &["session", "acquire"]);
    assert!(
        out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output")
}

struct CoordFixture {
    _temp: TempDir,
    home: PathBuf,
    xdg: PathBuf,
    repo: PathBuf,
}

impl CoordFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let xdg = temp.path().join("xdg");
        let repo = temp.path().join("repo");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg).unwrap();
        fs::create_dir_all(&repo).unwrap();

        git(&repo, &home, &xdg, &["init", "-b", "master"]);
        fs::create_dir_all(repo.join("src/billing")).unwrap();
        fs::create_dir_all(repo.join("src/reporting")).unwrap();
        fs::create_dir_all(repo.join("docs")).unwrap();
        fs::write(
            repo.join("src/billing/quota.rs"),
            "pub const A: u32 = 50;\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/reporting/quota.rs"),
            "pub const B: u32 = 50;\n",
        )
        .unwrap();
        fs::write(
            repo.join("docs/shared-budget.md"),
            "Shared budget invariant: A + B <= 100.\n",
        )
        .unwrap();
        git(&repo, &home, &xdg, &["add", "-A"]);
        git(&repo, &home, &xdg, &["commit", "-m", "initial coord repo"]);

        let init = decapod_cmd(
            &repo,
            &home,
            &xdg,
            "agent-init",
            None,
            &["init", "--force", "--no-container-workspaces"],
        );
        assert!(
            init.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        git(&repo, &home, &xdg, &["add", "-A"]);
        git(&repo, &home, &xdg, &["commit", "-m", "decapod init"]);

        decapod::core::db::initialize_knowledge_db(&repo.join(".decapod/data")).unwrap();

        Self {
            _temp: temp,
            home,
            xdg,
            repo,
        }
    }

    fn data_root(&self) -> PathBuf {
        self.repo.join(".decapod/data")
    }

    fn store(&self) -> Store {
        Store {
            kind: StoreKind::Repo,
            root: self.data_root(),
        }
    }

    fn add_task(
        &self,
        agent: &str,
        pw: &str,
        title: &str,
        scope: &str,
        depends_on: Option<&str>,
    ) -> String {
        let mut args = vec!["todo", "--format", "json", "add", title, "--scope", scope];
        if let Some(dep) = depends_on {
            args.push("--depends-on");
            args.push(dep);
        }
        let added = ok_json(
            decapod_cmd(&self.repo, &self.home, &self.xdg, agent, Some(pw), &args),
            "todo add",
        );
        added["id"].as_str().expect("todo id").to_string()
    }
}

#[test]
fn issue_2523_complementary_claims_contention_scopes_expiry_and_bounded_recovery() {
    let fx = CoordFixture::new();
    let started = Instant::now();
    let pw_a = acquire_session(&fx.repo, &fx.home, &fx.xdg, "agent-coord-a");
    let pw_b = acquire_session(&fx.repo, &fx.home, &fx.xdg, "agent-coord-b");
    let pw_c = acquire_session(&fx.repo, &fx.home, &fx.xdg, "agent-coord-c");

    // Seed: primary task T1, disjoint complementary task T2, blocked dependent T3 (depends on T1),
    // overlapping path task T_OVERLAP, shared-resource pair T_RES_1/T_RES_2, and expiring task T_EXP.
    let t1 = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Billing module slice",
        r#"paths:["src/billing"]"#,
        None,
    );
    let t2 = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Reporting module complementary slice",
        r#"paths:["src/reporting"]"#,
        None,
    );
    let t3_blocked = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Final integration blocked on T1",
        r#"paths:["docs"]"#,
        Some(&t1),
    );
    let t_overlap = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Billing nested overlap slice",
        r#"paths:["src/billing/quota.rs"]"#,
        None,
    );
    let t_res1 = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Schema migration primary",
        "resource:db-migration",
        None,
    );
    let t_res2 = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Schema migration conflicting",
        "resource:db-migration",
        None,
    );
    let t_exp = fx.add_task(
        "agent-coord-a",
        &pw_a,
        "Expiring work slice",
        r#"paths:["docs/shared-budget.md"]"#,
        None,
    );

    // 1. Agent A claims T1 exclusively.
    let claim_a = claim_task_with_lease(
        &fx.data_root(),
        &t1,
        "agent-coord-a",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("agent A claims T1");
    assert_eq!(claim_a["status"], "ok");
    assert_eq!(claim_a["result"]["assigned_to"], "agent-coord-a");

    // 2. Agent B attempts conflicting claim on T1 -> MUST return typed conflict +
    //    independently claimable `complementary_candidates` (containing T2, NEVER T3_blocked)
    //    with `is_reservation = false`, leaving Agent A's ownership untouched!
    let conflict_b = claim_task_with_lease(
        &fx.data_root(),
        &t1,
        "agent-coord-b",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("agent B conflict on T1");
    assert_eq!(conflict_b["status"], "conflict");
    assert_eq!(conflict_b["result"]["conflict_class"], "exclusive_task");
    assert_eq!(conflict_b["result"]["assigned_to"], "agent-coord-a");
    assert_eq!(
        conflict_b["result"]["remediation"]["action"],
        "find_complementary_work"
    );
    let candidates = conflict_b["result"]["complementary_candidates"]
        .as_array()
        .expect("conflict must return bounded complementary_candidates");
    assert!(
        !candidates.is_empty() && candidates.len() <= 5,
        "expected 1..=5 complementary candidates, got {candidates:?}"
    );
    assert!(
        candidates
            .iter()
            .any(|c| c["id"] == t2 && c["is_reservation"] == false),
        "disjoint unclaimed T2 must appear as non-reservation complementary candidate: {candidates:?}"
    );
    assert!(
        !candidates.iter().any(|c| c["id"] == t3_blocked),
        "dependency-blocked T3 must not be offered as immediately claimable: {candidates:?}"
    );
    // Verify Agent A still owns T1 untouched.
    let t1_after = ok_json(
        decapod_cmd(
            &fx.repo,
            &fx.home,
            &fx.xdg,
            "agent-coord-a",
            Some(&pw_a),
            &["todo", "--format", "json", "get", "--id", &t1],
        ),
        "todo get T1",
    );
    assert_eq!(t1_after["item"]["assigned_to"], "agent-coord-a");

    // 3. Disjoint scope claim (T2) succeeds with zero enforced conflicts;
    //    overlapping path scope (T_OVERLAP) surfaces advisory overlap without stealing T1;
    //    shared resource scope (`resource:db-migration`) enforces conflict and offers complementary work.
    let claim_b = claim_task_with_lease(
        &fx.data_root(),
        &t2,
        "agent-coord-b",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("agent B claims T2");
    assert_eq!(claim_b["status"], "ok");

    let claim_overlap = claim_task_with_lease(
        &fx.data_root(),
        &t_overlap,
        "agent-coord-c",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("agent C claims overlapping path slice");
    assert_eq!(claim_overlap["status"], "ok");
    let adv = claim_overlap["result"]["advisory_overlaps"]
        .as_array()
        .expect("advisory_overlaps array");
    assert!(
        adv.iter()
            .any(|o| o["task_id"] == t1 && o["enforced"] == false),
        "overlapping path must surface non-enforced advisory overlap against T1: {adv:?}"
    );

    let res1_ok = claim_task_with_lease(
        &fx.data_root(),
        &t_res1,
        "agent-coord-a",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("claim resource 1");
    assert_eq!(res1_ok["status"], "ok");
    let res2_conflict = claim_task_with_lease(
        &fx.data_root(),
        &t_res2,
        "agent-coord-b",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("conflicting resource 2");
    assert_eq!(res2_conflict["status"], "conflict");
    assert_eq!(res2_conflict["result"]["conflict_class"], "shared_resource");
    assert!(
        res2_conflict["result"]["complementary_candidates"].is_array(),
        "shared_resource conflict should also disclose bounded complementary_candidates"
    );

    // 4. Stale revision CAS protection on task status mutation fails closed.
    let stale_err = update_status(
        &fx.store(),
        &t1,
        0, // stale revision 0 != actual revision
        "open",
        "done",
        "todo.done",
        json!({}),
    );
    assert!(
        stale_err.is_err() || stale_err.as_ref().is_ok_and(|v| v["status"] == "conflict"),
        "stale task revision must fail closed: {stale_err:?}"
    );

    // 5. Abandoned/expired lease reclaim + monotonic generation fencing.
    let exp_claim = claim_task_with_lease(
        &fx.data_root(),
        &t_exp,
        "agent-coord-a",
        ClaimMode::Exclusive,
        Some(1),
        None,
    )
    .expect("short lease claim");
    assert_eq!(exp_claim["status"], "ok");
    assert_eq!(exp_claim["result"]["lease_generation"], 1);
    thread::sleep(Duration::from_secs(2));
    let reclaimed = claim_task_with_lease(
        &fx.data_root(),
        &t_exp,
        "agent-coord-b",
        ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .expect("reclaim expired lease");
    assert_eq!(reclaimed["status"], "ok");
    assert_eq!(reclaimed["result"]["assigned_to"], "agent-coord-b");
    assert_eq!(reclaimed["result"]["lease_lifecycle"], "reclaimed");
    assert!(
        reclaimed["result"]["lease_generation"]
            .as_u64()
            .unwrap_or(0)
            >= 2,
        "reclaimed lease must advance generation: {reclaimed}"
    );

    // 6. Deterministic multi-agent contention without starvation + bounded retry stop.
    let mut pool_ids = Vec::new();
    for idx in 0..3 {
        pool_ids.push(fx.add_task(
            "agent-coord-a",
            &pw_a,
            &format!("Concurrent complementary slice {idx}"),
            &format!(r#"paths:["src/slice_{idx}"]"#),
            None,
        ));
    }
    let data_root = Arc::new(fx.data_root());
    let first_target = Arc::new(pool_ids[0].clone());
    let pool_set: Arc<BTreeSet<String>> = Arc::new(pool_ids.iter().cloned().collect());
    let barrier = Arc::new(Barrier::new(4));

    let race_started = Instant::now();
    let mut handles = Vec::new();
    for worker_idx in 0..4 {
        let root = Arc::clone(&data_root);
        let target = Arc::clone(&first_target);
        let allowed = Arc::clone(&pool_set);
        let gate = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            let agent = format!("agent-race-{worker_idx}");
            gate.wait();
            let mut candidate = (*target).clone();
            let mut attempts = 0usize;
            let mut won: Option<String> = None;
            while attempts < 5 {
                attempts += 1;
                let res = claim_task_with_lease(
                    &root,
                    &candidate,
                    &agent,
                    ClaimMode::Exclusive,
                    Some(3600),
                    None,
                )
                .expect("atomic claim attempt");
                if res["status"] == "ok" {
                    won = Some(candidate);
                    break;
                }
                // Follow bounded complementary candidates within our pool; yield when none left.
                let next = res["result"]["complementary_candidates"]
                    .as_array()
                    .and_then(|arr| {
                        arr.iter()
                            .filter_map(|c| c["id"].as_str())
                            .find(|id| allowed.contains(*id))
                            .map(str::to_string)
                    });
                match next {
                    Some(id) => candidate = id,
                    None => break,
                }
            }
            (agent, won, attempts)
        }));
    }

    let outcomes: Vec<(String, Option<String>, usize)> = handles
        .into_iter()
        .map(|h| h.join().expect("join worker"))
        .collect();
    let won_tasks: Vec<String> = outcomes.iter().filter_map(|(_, w, _)| w.clone()).collect();
    let unique_won: BTreeSet<String> = won_tasks.iter().cloned().collect();
    assert_eq!(
        won_tasks.len(),
        3,
        "all 3 available tasks must be claimed without starvation across 4 competing agents: {outcomes:?}"
    );
    assert_eq!(
        unique_won.len(),
        3,
        "each task must have at most one exclusive winner: {outcomes:?}"
    );
    assert!(
        outcomes.iter().all(|(_, _, attempts)| *attempts <= 5),
        "all workers (including yielded 4th worker) must terminate within bounded retries: {outcomes:?}"
    );
    let _ = (&pw_b, &pw_c, started);
    assert!(
        race_started.elapsed() < Duration::from_secs(30),
        "concurrent contention resolution must complete within bounded time budget"
    );
}

#[test]
fn issue_2523_bounded_shared_context_dedups_repetition_preserves_conflicts_and_late_corrections() {
    let fx = CoordFixture::new();
    let store = fx.store();

    // 1. Flood store with 10 alphabetically-first repetitious entries (K_AAA_REPEAT_00..09)
    //    plus a relevant conflict pair (K_CONF_A vs K_CONF_B) plus a distinct applicable
    //    entry (K_DISTINCT_BUDGET) plus an entry with missing file provenance (K_MISSING_PREREQ).
    for i in 0..10 {
        let id = format!("K_AAA_REPEAT_{i:02}");
        let title = format!("Repeated advisory note {i}");
        add_scoped_knowledge(
            &store,
            AddKnowledgeParams {
                id: &id,
                title: &title,
                content: "Shared budget tip: inspect retry headers before retrying requests.",
                provenance: "file:docs/shared-budget.md",
                claim_id: None,
                merge_key: None,
                conflict_policy: KnowledgeConflictPolicy::Merge,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "repo",
        )
        .unwrap();
    }
    add_attested_knowledge(
        &store,
        &fx.repo,
        AddKnowledgeParams {
            id: "K_DISTINCT_BUDGET",
            title: "Distinct budget ledger rule",
            content: "Shared budget distinct invariant: billing + reporting <= 100 units.",
            provenance: "file:docs/shared-budget.md",
            claim_id: None,
            merge_key: Some("distinct-budget-invariant"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    add_attested_knowledge(
        &store,
        &fx.repo,
        AddKnowledgeParams {
            id: "K_CONF_A",
            title: "Shared budget cap split",
            content: "Shared budget conflict: cap billing at 60 units.",
            provenance: "file:docs/shared-budget.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();
    add_attested_knowledge(
        &store,
        &fx.repo,
        AddKnowledgeParams {
            id: "K_CONF_B",
            title: "Shared budget cap split",
            content: "Shared budget conflict: cap billing at 40 units.",
            provenance: "file:docs/shared-budget.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_MISSING_PREREQ",
            title: "Shared budget missing prerequisite source",
            content: "Shared budget note citing a prerequisite document not present in checkout.",
            provenance: "file:docs/missing-prereq.md",
            claim_id: None,
            merge_key: Some("missing-prereq"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();

    let ctx = resolve_context(&store, &fx.repo, Some("shared budget"), None, &[], None).unwrap();
    assert_eq!(
        ctx.status, "unresolved_conflict",
        "repetitious entries must not hide a relevant conflict"
    );
    assert!(
        ctx.conflicts.iter().any(|g| {
            g.contains(&"K_CONF_A".to_string()) && g.contains(&"K_CONF_B".to_string())
        }),
        "expected K_CONF_A vs K_CONF_B conflict: {:?}",
        ctx.conflicts
    );
    assert!(
        ctx.records.iter().any(|r| r.id == "K_DISTINCT_BUDGET"),
        "10 alphabetically-first repetitious entries must not crowd out K_DISTINCT_BUDGET from the 8-record budget: {:?}",
        ctx.records.iter().map(|r| &r.id).collect::<Vec<_>>()
    );
    assert!(
        ctx.records
            .iter()
            .filter(|r| r.id.starts_with("K_AAA_REPEAT_") && r.id != "K_AAA_REPEAT_00")
            .all(|r| r
                .reasons
                .iter()
                .any(|reason| reason == "repetitious_guidance_deprioritized")),
        "repetitious copies must be explicitly tagged repetitious_guidance_deprioritized"
    );
    assert!(
        ctx.excluded
            .get("output_budget_exceeded")
            .copied()
            .unwrap_or(0)
            >= 4,
        "incomplete output due to budget must be explicitly disclosed in excluded: {:?}",
        ctx.excluded
    );
    let prereq = ctx
        .records
        .iter()
        .find(|r| r.id == "K_MISSING_PREREQ")
        .expect("missing prerequisite record retained with explicit incomplete freshness");
    assert_eq!(prereq.freshness, "source_unavailable");

    // 2. Contribution disappearance (revocation removes contribution while preserving history)
    //    + late correction (authorized supersession resolves conflict deterministically).
    revoke_knowledge_decision(
        &store,
        "K_DISTINCT_BUDGET",
        Some("1797580000Z"),
        "maintainer",
        "Contributor withdrew guidance",
    )
    .unwrap();
    let after_revoke =
        resolve_context(&store, &fx.repo, Some("shared budget"), None, &[], None).unwrap();
    assert!(
        !after_revoke
            .records
            .iter()
            .any(|r| r.id == "K_DISTINCT_BUDGET"),
        "revoked contribution must disappear from active records"
    );
    assert!(
        after_revoke
            .historical_references
            .iter()
            .any(|h| h.id == "K_DISTINCT_BUDGET"),
        "revoked contribution must remain inspectable in historical_references"
    );

    // Late correction supersedes K_CONF_A and revokes K_CONF_B to resolve the conflict cleanly.
    revoke_knowledge_decision(
        &store,
        "K_CONF_B",
        Some("1797580000Z"),
        "maintainer",
        "Superseded by resolved budget split",
    )
    .unwrap();
    add_attested_superseding_knowledge(
        &store,
        &fx.repo,
        AddKnowledgeParams {
            id: "K_CONF_RESOLVED",
            title: "Shared budget cap split",
            content: "Shared budget resolved: billing 50 units, reporting 50 units.",
            provenance: "file:docs/shared-budget.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
        "K_CONF_A",
    )
    .unwrap();
    let after_late_fix =
        resolve_context(&store, &fx.repo, Some("shared budget"), None, &[], None).unwrap();
    assert_eq!(after_late_fix.status, "advisory_knowledge_selected");
    assert!(
        after_late_fix
            .records
            .iter()
            .any(|r| r.id == "K_CONF_RESOLVED")
    );

    // 3. Reordered lesson insertion & tight retrieval budgets (max_results=1) must produce
    //    identical conflicts and never allow unattributed feedback to demote unused entries.
    let make_store = |reverse: bool| {
        let tmp = tempfile::tempdir().unwrap();
        let st = Store {
            kind: StoreKind::Repo,
            root: tmp.path().join(".decapod/data"),
        };
        decapod::core::db::initialize_knowledge_db(&st.root).unwrap();
        let l1 = EngineeringLessonRecord {
            schema_version: LESSON_SCHEMA_VERSION.to_string(),
            provenance_class: LessonProvenanceClass::MeasuredOutcome,
            symptom_or_requirement: "Shared budget allocation split".to_string(),
            applicability_scope: vec!["src/billing".to_string(), "src/billing".to_string()],
            negative_scope: vec![],
            failed_alternatives: vec![],
            accepted_resolution: "Split 50/50 between billing and reporting".to_string(),
            verification_recipe: None,
            source_revision: "rev-1".to_string(),
            claim_or_evidence_refs: vec!["docs/shared-budget.md".to_string()],
            limits: vec![],
            advisory_only: true,
            old_proof_applies_to_new_candidate: false,
        };
        let l2 = EngineeringLessonRecord {
            schema_version: LESSON_SCHEMA_VERSION.to_string(),
            provenance_class: LessonProvenanceClass::PriorTaskCorrection,
            symptom_or_requirement: "Shared budget allocation split".to_string(),
            applicability_scope: vec!["src/billing".to_string()],
            negative_scope: vec![],
            failed_alternatives: vec![],
            accepted_resolution: "Allocate 60 to billing first".to_string(),
            verification_recipe: None,
            source_revision: "rev-1".to_string(),
            claim_or_evidence_refs: vec!["docs/shared-budget.md".to_string()],
            limits: vec![],
            advisory_only: true,
            old_proof_applies_to_new_candidate: false,
        };
        let pairs: Vec<(&str, &str, &EngineeringLessonRecord)> = if reverse {
            vec![("L_TWO", "Split B", &l2), ("L_ONE", "Split A", &l1)]
        } else {
            vec![("L_ONE", "Split A", &l1), ("L_TWO", "Split B", &l2)]
        };
        for (id, title, rec) in pairs {
            add_engineering_lesson(
                &st,
                id,
                title,
                "file:docs/shared-budget.md",
                None,
                None,
                "repo",
                "persistent",
                None,
                KnowledgeConflictPolicy::Merge,
                rec,
            )
            .unwrap();
        }
        // Unattributed feedback must not affect unused entries.
        log_retrieval_feedback(
            &st,
            "budget",
            &["L_ONE".to_string(), "L_TWO".to_string()],
            &[],
            "hurt",
            "invocation",
        )
        .unwrap();
        let res = resolve_applicable_lessons(
            &st,
            &LessonQuery {
                symptom_or_query: "shared budget allocation".to_string(),
                target_scopes: vec!["src/billing/quota.rs".to_string()],
                current_revision: Some("rev-1".to_string()),
                max_results: 1,
                max_capsule_bytes: 4096,
                ..Default::default()
            },
        )
        .unwrap();
        let _ = tmp;
        res
    };
    let forward = make_store(false);
    let reversed = make_store(true);
    assert_eq!(forward.selected.len(), 1);
    assert_eq!(forward.selected[0].entry_id, reversed.selected[0].entry_id);
    assert_eq!(forward.conflicts, reversed.conflicts);
    assert_eq!(forward.conflicts.len(), 1);
    assert_eq!(forward.selected[0].feedback.hurt, 0);
    assert!(
        forward
            .excluded_or_omitted
            .iter()
            .any(|o| o.reason_code == "CAPSULE_BUDGET_EXCEEDED"),
        "incomplete retrieval due to small budget must be explicitly distinguished from negative evidence"
    );

    // 4. Exercise #2050 typed read-only evidence query plan deterministically.
    let plan = json!({
        "schema_version": "decapod.evidence-query-plan.v1",
        "target": "knowledge",
        "topic": "shared budget",
        "limit": 4,
        "max_bytes": 4096,
        "touched_paths": ["src/billing/quota.rs"]
    });
    let eq1 = evaluate_evidence_query_value(&store, &fx.repo, &plan).expect("evidence query 1");
    let eq2 = evaluate_evidence_query_value(&store, &fx.repo, &plan).expect("evidence query 2");
    assert_eq!(eq1.plan_digest, eq2.plan_digest);
    assert_eq!(eq1.results, eq2.results);
    assert_eq!(eq1.coverage, eq2.coverage);
    assert_eq!(eq1.dispositions, eq2.dispositions);
    assert!(eq1.read_only);
    assert!(!eq1.authoritative);
    let _ = add_knowledge;
}

#[test]
fn issue_2523_dependency_binding_proof_credit_and_composed_shared_invariant_failure() {
    let fx = CoordFixture::new();

    // -----------------------------------------------------------------------
    // 1. #2492 exact counterexamples: missing coverage, conflicting bindings
    //    under input permutation, cross-obligation open blocking defect, and
    //    non-lossy TrajectoryArtifact::canonicalized().
    // -----------------------------------------------------------------------
    let mut deps = BTreeMap::new();
    deps.insert("ob-service".to_string(), vec!["ob-contract".to_string()]);
    deps.insert("ob-e2e".to_string(), vec!["ob-service".to_string()]);

    let proofs_v1 = vec![
        DependentProofRecord {
            proof_id: "proof-contract".into(),
            obligation_id: "ob-contract".into(),
            task_id: "task-2523".into(),
            candidate_revision: "cand-v1".into(),
            passed: true,
            evidence_ref: "receipt://cand-v1/contract".into(),
            dependency_bindings: vec![DependencyProofBinding {
                dependency_id: "spec:INTERFACES.md".into(),
                bound_revision: "spec-rev-1".into(),
                bound_digest: "sha256:spec-v1".into(),
            }],
            historical_preserved: true,
        },
        DependentProofRecord {
            proof_id: "proof-service".into(),
            obligation_id: "ob-service".into(),
            task_id: "task-2523".into(),
            candidate_revision: "cand-v1".into(),
            passed: true,
            evidence_ref: "receipt://cand-v1/service".into(),
            dependency_bindings: vec![DependencyProofBinding {
                dependency_id: "ob-contract".into(),
                bound_revision: "contract-rev-1".into(),
                bound_digest: "sha256:contract-v1".into(),
            }],
            historical_preserved: true,
        },
        DependentProofRecord {
            proof_id: "proof-unrelated".into(),
            obligation_id: "ob-unrelated".into(),
            task_id: "task-unrelated".into(),
            candidate_revision: "cand-v1".into(),
            passed: true,
            evidence_ref: "receipt://cand-v1/unrelated".into(),
            dependency_bindings: vec![DependencyProofBinding {
                dependency_id: "spec:UNRELATED.md".into(),
                bound_revision: "unrel-1".into(),
                bound_digest: "sha256:unrel-1".into(),
            }],
            historical_preserved: true,
        },
    ];

    let v1 = CurrentDependencyRevision {
        dependency_id: "spec:INTERFACES.md".into(),
        current_revision: "spec-rev-1".into(),
        current_digest: "sha256:spec-v1".into(),
        change_reason: None,
        upstream_satisfied: true,
    };
    let v2 = CurrentDependencyRevision {
        dependency_id: "spec:INTERFACES.md".into(),
        current_revision: "spec-rev-2".into(),
        current_digest: "sha256:spec-v2".into(),
        change_reason: Some(InvalidationReason::ContractOrSpecRevised),
        upstream_satisfied: true,
    };
    let ob_c_ok = CurrentDependencyRevision {
        dependency_id: "ob-contract".into(),
        current_revision: "contract-rev-1".into(),
        current_digest: "sha256:contract-v1".into(),
        change_reason: None,
        upstream_satisfied: true,
    };
    let unrel_ok = CurrentDependencyRevision {
        dependency_id: "spec:UNRELATED.md".into(),
        current_revision: "unrel-1".into(),
        current_digest: "sha256:unrel-1".into(),
        change_reason: None,
        upstream_satisfied: true,
    };

    // Single valid binding and exact duplicate binding are idempotent.
    let ok_single = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &BTreeMap::new(),
        std::slice::from_ref(&v1),
        &[],
        &proofs_v1[..1],
    );
    assert_eq!(ok_single.still_applicable_proofs, vec!["proof-contract"]);
    let ok_dup = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &BTreeMap::new(),
        &[v1.clone(), v1.clone()],
        &[],
        &proofs_v1[..1],
    );
    assert_eq!(ok_dup.still_applicable_proofs, vec!["proof-contract"]);

    // Missing coverage [] and conflicting rows [v1, v2] / [v2, v1] MUST withhold credit
    // identically regardless of input order!
    let missing = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &BTreeMap::new(),
        &[],
        &[],
        &proofs_v1[..1],
    );
    assert!(missing.readiness_blocked);
    assert!(missing.still_applicable_proofs.is_empty());

    let conflict_12 = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &BTreeMap::new(),
        &[v1.clone(), v2.clone()],
        &[],
        &proofs_v1[..1],
    );
    let conflict_21 = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &BTreeMap::new(),
        &[v2.clone(), v1.clone()],
        &[],
        &proofs_v1[..1],
    );
    assert!(conflict_12.readiness_blocked);
    assert!(conflict_12.still_applicable_proofs.is_empty());
    assert_eq!(
        conflict_12, conflict_21,
        "conflicting dependency observations must be strictly permutation-invariant"
    );

    // Cross-obligation open blocking defect on `spec:INTERFACES.md` while v1 still matches
    // MUST invalidate BOTH direct `proof-contract` AND transitive `proof-service`, while
    // preserving `proof-unrelated` and original historical receipt refs!
    let cross_defect = DefectDispositionRecord {
        defect_id: "defect-2523-cross".into(),
        originating_obligation_id: "ob-other-audit".into(),
        originating_task_id: "task-audit".into(),
        diagnosing_actor: "independent-auditor".into(),
        disposition: DefectScopeDisposition::StructuralBoundary,
        boundary_kind: DefectBoundaryKind::InterfaceContract,
        violated_requirement: "Spec ambiguity found by independent audit".into(),
        affected_dependency: "spec:INTERFACES.md".into(),
        owning_boundary: "spec:INTERFACES.md".into(),
        authorized_owner: "maintainer".into(),
        supporting_evidence: vec!["audit://spec-ambiguity".into()],
        proposed_correction: "Clarify spec boundary before releasing".into(),
        unresolved_authority: None,
        impact: DefectImpactAssessment::default(),
        handoff_state: DefectHandoffState::RoutedToBoundaryOwner,
        supersedes_accepted_policy: false,
        model_rating_only: false,
    };
    let defect_rep = evaluate_dependent_proof_invalidation(
        "cand-v1",
        &deps,
        &[v1.clone(), ob_c_ok.clone(), unrel_ok.clone()],
        &[cross_defect],
        &proofs_v1,
    );
    assert!(defect_rep.readiness_blocked);
    assert_eq!(defect_rep.still_applicable_proofs, vec!["proof-unrelated"]);
    assert!(
        defect_rep
            .falsely_green_refused
            .contains(&"proof-contract".to_string()),
        "direct proof on defect-impacted dependency must be refused: {defect_rep:?}"
    );
    assert!(
        defect_rep
            .falsely_green_refused
            .contains(&"proof-service".to_string()),
        "transitive dependent must also be refused: {defect_rep:?}"
    );
    assert!(
        defect_rep
            .invalidated_proofs
            .iter()
            .any(|p| p.preserved_historical_evidence_ref == "receipt://cand-v1/contract")
    );

    // Non-lossy canonicalization: distinct same-ID proof records must NOT be silently dropped.
    let traj_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(traj_dir.path().join(".decapod")).unwrap();
    let mut traj = init_trajectory(
        traj_dir.path(),
        TrajectoryInit {
            run_id: "run-2523".into(),
            task_id: Some("task-2523".into()),
            intent_id: Some("intent-2523".into()),
            original_intent: "Verify non-lossy trajectory canonicalization".into(),
            derived_intent: "Verify non-lossy trajectory canonicalization".into(),
            active_boundaries: vec!["root".into()],
            repo_scope: vec!["src".into()],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .expect("init trajectory");
    let mut dup_conflict_proof = proofs_v1[0].clone();
    dup_conflict_proof.evidence_ref = "receipt://cand-v1/contract-conflicting-report".into();
    traj.dependent_proofs = vec![proofs_v1[0].clone(), dup_conflict_proof];
    let canon = traj.canonicalized();
    assert_eq!(
        canon.dependent_proofs.len(),
        2,
        "distinct same-ID dependent_proofs must be preserved instead of silently discarded"
    );
    let _ = TrajectoryCheckStatus::Passed;

    // -----------------------------------------------------------------------
    // 2. Two locally correct effects violating a shared invariant:
    //    A sets billing quota = 60 (locally <= 100 -> PASS)
    //    B sets reporting quota = 60 (locally <= 100 -> PASS)
    //    Composed shared invariant: billing + reporting <= 100 (120 > 100 -> FAIL)
    // -----------------------------------------------------------------------
    fs::write(
        fx.repo.join("src/billing/quota.rs"),
        "pub const A: u32 = 60;\n",
    )
    .unwrap();
    fs::write(
        fx.repo.join("src/reporting/quota.rs"),
        "pub const B: u32 = 60;\n",
    )
    .unwrap();
    let parse_const = |path: &Path| -> u32 {
        let text = fs::read_to_string(path).unwrap();
        text.split('=')
            .nth(1)
            .unwrap()
            .trim()
            .trim_end_matches(';')
            .parse::<u32>()
            .unwrap()
    };
    let val_a = parse_const(&fx.repo.join("src/billing/quota.rs"));
    let val_b = parse_const(&fx.repo.join("src/reporting/quota.rs"));
    assert!(val_a <= 100, "local effect A passes local check");
    assert!(val_b <= 100, "local effect B passes local check");
    assert!(
        val_a + val_b > 100,
        "composed state violates shared budget invariant (60 + 60 = 120 > 100)"
    );

    // Qualify composed state via Decapod's constraint relation evaluator & validation plan projection:
    // pairwise feasible (A==budget_slot, B==budget_slot) yet globally contradictory (A!=B under cap).
    let relations = vec![
        ConstraintRelation {
            lhs: "slice-billing".into(),
            rhs: "shared-budget-cap".into(),
            kind: ConstraintRelationKind::Equal,
            source_ref: "src/billing/quota.rs".into(),
        },
        ConstraintRelation {
            lhs: "slice-reporting".into(),
            rhs: "shared-budget-cap".into(),
            kind: ConstraintRelationKind::Equal,
            source_ref: "src/reporting/quota.rs".into(),
        },
        ConstraintRelation {
            lhs: "slice-billing".into(),
            rhs: "slice-reporting".into(),
            kind: ConstraintRelationKind::NotEqual,
            source_ref: format!(
                "joint-budget:{} + {} = {} > 100",
                val_a,
                val_b,
                val_a + val_b
            ),
        },
    ];
    let consistency = evaluate_constraint_relations(&relations);
    assert_eq!(
        consistency.status, "failed",
        "contradictory composed constraints must fail global consistency check: {consistency:?}"
    );
    assert!(consistency.pairwise_feasible_does_not_imply_global);
    assert!(!consistency.contradictions.is_empty());

    let plan_query = ValidationPlanQuery {
        joint_checks: vec![JointCheckSpec {
            check_id: "joint-shared-budget-cap".into(),
            participating_tasks: vec!["task-a".into(), "task-b".into()],
            producer: Some("independent-budget-verifier".into()),
            observed_status: Some("fail".into()),
            observed_head: None,
            observed_base: None,
        }],
        constraint_relations: relations,
        ..Default::default()
    };
    let proj = project_validation_plan(&fx.repo, &plan_query).expect("project validation plan");
    assert_ne!(
        proj.overall_readiness,
        OverallReadinessVerdict::Ready,
        "composed result violating shared invariant MUST stay unqualified: {:?}",
        proj.overall_readiness
    );
    assert!(
        !proj.blockers.is_empty(),
        "blockers must record failed joint invariant check"
    );
}
