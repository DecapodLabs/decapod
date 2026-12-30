//! Executable acceptance, adversarial, and scale qualification suite for:
//! - DecapodLabs/decapod#2811: Resolve an archived task by exact identity beyond the recent history window
//! - DecapodLabs/decapod#2652 & #2725: Distinguish seeded counts from actual closures and bound active frontier cost

use decapod::core::sidecar_state::{
    ArchivedTaskDisposition, ArchivedTaskReadScope, ExactArchivedTaskOutcome,
    REF_GOVERNANCE_PREFIX, SidecarStateRepo, TASK_ARCHIVE_INDEX_MANIFEST_PATH,
};
use decapod::core::state_backend::{
    FrontierTask, FrontierTodoStore, TaskCompletionReceipt, TaskDecisionBinding,
};
use memoria_core::scale_store::GlacierV2Record;
use memoria_core::{DatagramPlane, Metadata, NodeKind, RecordId, Sensitivity};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

fn make_task(id: &str, title: &str, now: u64) -> FrontierTask {
    FrontierTask {
        id: id.to_string(),
        hash: id.to_string(),
        title: title.to_string(),
        description: String::new(),
        status: "open".to_string(),
        priority: "medium".to_string(),
        category: "arch".to_string(),
        component: "core".to_string(),
        scope: "repo".to_string(),
        dir_path: ".".to_string(),
        owner: "engineer".to_string(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: Vec::new(),
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: format!("intent:{id}"),
        created_at: now,
        updated_at: now,
        completed_at: None,
    }
}

fn make_unrelated_receipts(
    count: usize,
    offset: usize,
    base_ts: u64,
) -> Vec<TaskCompletionReceipt> {
    let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
    (0..count)
        .map(|i| {
            let n = offset + i;
            // Deliberate tied timestamps in buckets of 50 to test boundary tie-breaking!
            let ts = base_ts + 100 + (n / 50) as u64;
            TaskCompletionReceipt {
                task_id: format!("T-UNRELATED-{n:05}"),
                hash: format!("hash-{n:05}"),
                title: format!("Unrelated closed task {n}"),
                description: String::new(),
                status: "done".to_string(),
                priority: "low".to_string(),
                category: "chore".to_string(),
                component: "core".to_string(),
                scope: "repo".to_string(),
                dir_path: ".".to_string(),
                owner: "engineer".to_string(),
                r#ref: String::new(),
                parent_task_id: None,
                due: None,
                one_shot: 0,
                tags: Vec::new(),
                created_at: ts.saturating_sub(5),
                completed_by: "agent-batch".to_string(),
                lease_generation: 1,
                final_revision: 2,
                proof_digest: format!("sha256:proof_{n:05}"),
                completed_at: ts,
                archive_ref: archive_ref.clone(),
                migrated_no_proof: false,
                decision_binding: None,
                verification_status: None,
                validated_commit_sha: None,
                validation_record_id: None,
                validation_record_digest: None,
                repository_identity: None,
                requirement_rule_id: None,
                requirement_version_id: None,
                proof_revision: 0,
            }
        })
        .collect()
}

fn git_cmd(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Remove `note-data/index/tasks` from `refs/decapod/governance/tasks` to simulate a
/// legacy pre-index store or deleted/stale acceleration structure (#2811).
fn wipe_task_archive_index(state_repo: &Path) {
    let target_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
    let parent = git_cmd(state_repo, &["rev-parse", "--verify", &target_ref]);
    let msg = "test: wipe task archive acceleration index";
    let stream = format!(
        "commit {target_ref}\ncommitter Decapod Test <test@decapod.local> 1798491000 +0000\ndata {}\n{msg}\nfrom {parent}\nD note-data/index/tasks\ndone\n",
        msg.len()
    );
    let mut child = Command::new("git")
        .current_dir(state_repo)
        .args(["fast-import", "--quiet", "--done"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git fast-import");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "wipe index failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn percentile_ms(samples_ms: &[f64], p: f64) -> f64 {
    if samples_ms.is_empty() {
        return 0.0;
    }
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[test]
fn exact_archived_task_lookup_beyond_10000_window_with_compaction_rebuild_cli_and_decision_binding_2811()
 {
    let tmp = tempfile::tempdir().unwrap();
    let project_dir = tmp.path().join("project");
    let state_dir = tmp.path().join("project.decapod");
    std::fs::create_dir_all(project_dir.join(".decapod")).unwrap();
    git_cmd(&project_dir, &["init", "-q"]);
    git_cmd(&project_dir, &["config", "user.name", "Fixture"]);
    git_cmd(
        &project_dir,
        &["config", "user.email", "fixture@example.invalid"],
    );
    std::fs::write(
        project_dir.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\n\n[state]\nbackend = \"sidecar\"\nsuffix = \".decapod\"\n",
    )
    .unwrap();
    git_cmd(&project_dir, &["add", ".decapod/config.toml"]);
    git_cmd(&project_dir, &["commit", "-qm", "init project"]);

    let sidecar = SidecarStateRepo::init_or_open(&state_dir, "project", true)
        .unwrap()
        .local_only();
    let base_ts = 1_798_400_000u64;

    // 1. Seed oldest actual completed task (bound explicitly to D1!), oldest archived unfinished task,
    //    a restricted completed task, and a migrated terminal record lacking proof.
    let d1_binding = TaskDecisionBinding {
        decision_record_id: "DD_01D1RECORD".to_string(),
        decision_id: "eligibility.paid_active_window".to_string(),
        decision_version: "D1".to_string(),
        decision_digest: "sha256:d1_30day_digest".to_string(),
        scope: "billing.eligibility".to_string(),
        result_summary: Some("passed_under_D1_30d".to_string()),
    };
    sidecar
        .add_task(make_task("T-OLDEST-DONE", "Oldest completed task", base_ts))
        .unwrap();
    let lease = sidecar
        .claim_task("T-OLDEST-DONE", "agent-a", 300, &[], base_ts + 1)
        .unwrap();
    sidecar
        .complete_task_with_decision_binding(
            "T-OLDEST-DONE",
            "agent-a",
            lease.lease_generation,
            lease.revision,
            "sha256:oldest_verified_proof",
            base_ts + 2,
            Some(d1_binding.clone()),
        )
        .unwrap();

    sidecar
        .add_task(make_task(
            "T-OLDEST-ARCHIVED",
            "Oldest archived unfinished task",
            base_ts + 3,
        ))
        .unwrap();
    sidecar
        .archive_task("T-OLDEST-ARCHIVED", "agent-a", Some(1), base_ts + 4)
        .unwrap();

    let mut restricted_task = make_task("T-RESTRICTED", "Restricted completed task", base_ts + 5);
    restricted_task.tags = vec!["restricted".to_string()];
    sidecar.add_task(restricted_task).unwrap();
    let r_lease = sidecar
        .claim_task("T-RESTRICTED", "agent-a", 300, &[], base_ts + 6)
        .unwrap();
    sidecar
        .complete_task(
            "T-RESTRICTED",
            "agent-a",
            r_lease.lease_generation,
            r_lease.revision,
            "sha256:restricted_proof",
            base_ts + 7,
        )
        .unwrap();

    // Migrated terminal record lacking proof.
    assert_eq!(
        sidecar
            .seed_migrated_completed_ids(&["T-MIGRATED-NOPROOF".to_string()])
            .unwrap(),
        1
    );

    // 2. Cross the exact 9,999, 10,000, and 10,001 window boundaries with tied timestamps!
    sidecar
        .record_completed_tasks_batch(&make_unrelated_receipts(9_999, 0, base_ts))
        .unwrap();
    assert!(
        sidecar
            .get_completed_task("T-OLDEST-DONE")
            .unwrap()
            .is_some(),
        "must resolve at 9,999 newer receipts"
    );

    sidecar
        .record_completed_tasks_batch(&make_unrelated_receipts(1, 9_999, base_ts))
        .unwrap();
    assert!(
        sidecar
            .get_completed_task("T-OLDEST-DONE")
            .unwrap()
            .is_some(),
        "must resolve at 10,000 newer receipts"
    );

    sidecar
        .record_completed_tasks_batch(&make_unrelated_receipts(1, 10_000, base_ts))
        .unwrap();

    // Real post-boundary task transition on top of 10,001+ history.
    sidecar
        .add_task(make_task(
            "T-MOST-RECENT",
            "Most recent task",
            base_ts + 50_000,
        ))
        .unwrap();
    let recent_lease = sidecar
        .claim_task("T-MOST-RECENT", "agent-b", 300, &[], base_ts + 50_001)
        .unwrap();
    sidecar
        .complete_task(
            "T-MOST-RECENT",
            "agent-b",
            recent_lease.lease_generation,
            recent_lease.revision,
            "sha256:most_recent_proof",
            base_ts + 50_002,
        )
        .unwrap();

    // Record exact archive ref OID before read-only queries to assert zero mutation.
    let archive_ref = format!("{REF_GOVERNANCE_PREFIX}/tasks");
    let archive_oid_before = git_cmd(&state_dir, &["rev-parse", "--verify", &archive_ref]);
    let frontier_oid_before = git_cmd(
        &state_dir,
        &["rev-parse", "--verify", "refs/decapod/frontier/active"],
    );

    // 3. Query oldest, boundary (9,999 / 10,000), most recent, migrated, and absent IDs in O(1)!
    let auth_scope = ArchivedTaskReadScope {
        expected_repo_name: Some("project".to_string()),
        allow_restricted: true,
        max_unindexed_scan_segments: None,
    };
    let unpriv_scope = ArchivedTaskReadScope {
        expected_repo_name: Some("project".to_string()),
        allow_restricted: false,
        max_unindexed_scan_segments: None,
    };

    let res_oldest = sidecar
        .resolve_archived_task_exact("T-OLDEST-DONE", &auth_scope)
        .unwrap();
    assert_eq!(res_oldest.metrics.lookup_path, "indexed_exact");
    assert_eq!(
        res_oldest.metrics.objects_read, 2,
        "exact indexed lookup must read strictly 2 Git objects (index + aux blob)"
    );
    assert_eq!(res_oldest.metrics.segments_scanned, 0);
    match &res_oldest.outcome {
        ExactArchivedTaskOutcome::Found {
            receipt,
            disposition,
            ..
        } => {
            assert_eq!(receipt.task_id, "T-OLDEST-DONE");
            assert_eq!(receipt.status, "done");
            assert_eq!(receipt.proof_digest, "sha256:oldest_verified_proof");
            assert_eq!(*disposition, ArchivedTaskDisposition::CompletedWithProof);
            assert_eq!(receipt.decision_binding.as_ref(), Some(&d1_binding));
        }
        other => panic!("expected Found for T-OLDEST-DONE, got {other:?}"),
    }

    let res_arch = sidecar
        .resolve_archived_task_exact("T-OLDEST-ARCHIVED", &auth_scope)
        .unwrap();
    assert_eq!(res_arch.metrics.objects_read, 2);
    match &res_arch.outcome {
        ExactArchivedTaskOutcome::Found {
            receipt,
            disposition,
            ..
        } => {
            assert_eq!(receipt.status, "archived");
            assert_eq!(*disposition, ArchivedTaskDisposition::ArchivedUnfinished);
            assert!(
                receipt.decision_binding.is_none(),
                "missing decision binding must stay None (unknown), never backfilled"
            );
        }
        other => panic!("expected Found for T-OLDEST-ARCHIVED, got {other:?}"),
    }

    let res_migrated = sidecar
        .resolve_archived_task_exact("T-MIGRATED-NOPROOF", &auth_scope)
        .unwrap();
    assert_eq!(res_migrated.metrics.objects_read, 2);
    match &res_migrated.outcome {
        ExactArchivedTaskOutcome::Found {
            receipt,
            disposition,
            ..
        } => {
            assert!(receipt.migrated_no_proof);
            assert!(receipt.proof_digest.is_empty());
            assert_eq!(
                *disposition,
                ArchivedTaskDisposition::MigratedTerminalNoProof
            );
        }
        other => panic!("expected Found for T-MIGRATED-NOPROOF, got {other:?}"),
    }

    for boundary_id in [
        "T-UNRELATED-09998",
        "T-UNRELATED-09999",
        "T-UNRELATED-10000",
        "T-MOST-RECENT",
    ] {
        let b = sidecar
            .resolve_archived_task_exact(boundary_id, &auth_scope)
            .unwrap();
        assert_eq!(b.metrics.objects_read, 2);
        assert!(matches!(b.outcome, ExactArchivedTaskOutcome::Found { .. }));
    }

    // Absent ID returns AuthoritativeMiss in strictly 2 object reads!
    let res_absent = sidecar
        .resolve_archived_task_exact("T-DOES-NOT-EXIST", &unpriv_scope)
        .unwrap();
    assert_eq!(res_absent.metrics.objects_read, 2);
    assert!(matches!(
        res_absent.outcome,
        ExactArchivedTaskOutcome::AuthoritativeMiss { .. }
    ));

    // Restricted record MUST NOT be discoverable by probing IDs when allow_restricted == false!
    let res_restricted_unpriv = sidecar
        .resolve_archived_task_exact("T-RESTRICTED", &unpriv_scope)
        .unwrap();
    assert_eq!(
        res_restricted_unpriv.outcome, res_absent.outcome,
        "restricted task must be indistinguishable from authoritative miss to unauthorized callers"
    );
    assert_eq!(
        res_restricted_unpriv.metrics.objects_read,
        res_absent.metrics.objects_read
    );
    // Authorized caller resolves T-RESTRICTED cleanly.
    let res_restricted_auth = sidecar
        .resolve_archived_task_exact("T-RESTRICTED", &auth_scope)
        .unwrap();
    assert!(matches!(
        res_restricted_auth.outcome,
        ExactArchivedTaskOutcome::Found { .. }
    ));

    // Cross-repo colliding ID isolation: wrong repo scope fails closed, and a second repo reusing
    // T-OLDEST-DONE never substitutes its receipt into project's view!
    let wrong_repo = sidecar
        .resolve_archived_task_exact(
            "T-OLDEST-DONE",
            &ArchivedTaskReadScope {
                expected_repo_name: Some("other-project".to_string()),
                allow_restricted: true,
                max_unindexed_scan_segments: None,
            },
        )
        .unwrap();
    assert!(matches!(
        wrong_repo.outcome,
        ExactArchivedTaskOutcome::UnavailableOrRestricted { .. }
    ));

    let other_state_dir = tmp.path().join("other-project.decapod");
    let other_sidecar = SidecarStateRepo::init_or_open(&other_state_dir, "other-project", true)
        .unwrap()
        .local_only();
    other_sidecar
        .add_task(make_task(
            "T-OLDEST-DONE",
            "Foreign colliding task",
            base_ts,
        ))
        .unwrap();
    other_sidecar
        .archive_task("T-OLDEST-DONE", "other-agent", Some(1), base_ts + 5)
        .unwrap();
    let other_res = other_sidecar
        .get_completed_task("T-OLDEST-DONE")
        .unwrap()
        .unwrap();
    assert_eq!(other_res.status, "archived");
    assert_eq!(
        sidecar
            .get_completed_task("T-OLDEST-DONE")
            .unwrap()
            .unwrap()
            .status,
        "done"
    );

    // 4. Verify CLI `decapod todo get --id T-OLDEST-DONE --format json` resolves past 10,001 receipts!
    let cli_out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(&project_dir)
        .env("DECAPOD_AGENT_ID", "test-reader-2811")
        .args(["todo", "get", "--id", "T-OLDEST-DONE", "--format", "json"])
        .output()
        .expect("run decapod todo get");
    assert!(
        cli_out.status.success(),
        "CLI todo get failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_json: serde_json::Value =
        serde_json::from_slice(&cli_out.stdout).expect("parse todo get json");
    assert_eq!(cli_json["status"], "ok");
    assert_eq!(cli_json["item"]["id"], "T-OLDEST-DONE");
    assert_eq!(cli_json["item"]["status"], "done");

    // Verify independent list pagination (limit=25) returns 25 newest without affecting exact lookup.
    let recent_page = sidecar.list_completed_tasks(25).unwrap();
    assert_eq!(recent_page.len(), 25);
    assert_eq!(recent_page[0].task_id, "T-MOST-RECENT");

    // Verify read-only purity: no refs changed during all lookups.
    assert_eq!(
        git_cmd(&state_dir, &["rev-parse", "--verify", &archive_ref]),
        archive_oid_before
    );
    assert_eq!(
        git_cmd(
            &state_dir,
            &["rev-parse", "--verify", "refs/decapod/frontier/active"]
        ),
        frontier_oid_before
    );

    // 5. Rollover / compaction into sealed MMBA0002 archives, fresh clone, restart, index wipe + rebuild!
    let compact = sidecar.compact_completed_task_history(4).unwrap();
    assert!(compact.records_sealed >= 9_000);
    assert_eq!(compact.segments_retained_active, 4);
    assert!(compact.archives_created >= 3);

    // Fresh open (restart) after compaction still resolves T-OLDEST-DONE in 2 object reads!
    let restarted = SidecarStateRepo::open(&state_dir).unwrap().local_only();
    let after_compact = restarted
        .resolve_archived_task_exact("T-OLDEST-DONE", &auth_scope)
        .unwrap();
    assert_eq!(after_compact.metrics.objects_read, 2);
    match &after_compact.outcome {
        ExactArchivedTaskOutcome::Found {
            receipt,
            disposition,
            ..
        } => {
            assert_eq!(receipt.proof_digest, "sha256:oldest_verified_proof");
            assert_eq!(*disposition, ArchivedTaskDisposition::CompletedWithProof);
            assert_eq!(receipt.decision_binding.as_ref(), Some(&d1_binding));
        }
        other => panic!("expected Found after compaction, got {other:?}"),
    }

    // Fresh bare clone preserves identical identity, disposition, revision, and D1 binding.
    let cloned_dir = tmp.path().join("cloned.decapod");
    git_cmd(
        tmp.path(),
        &[
            "clone",
            "--bare",
            "--mirror",
            state_dir.to_str().unwrap(),
            cloned_dir.to_str().unwrap(),
        ],
    );
    let cloned = SidecarStateRepo::open(&cloned_dir).unwrap().local_only();
    let from_clone = cloned
        .resolve_archived_task_exact("T-OLDEST-DONE", &auth_scope)
        .unwrap();
    assert_eq!(from_clone.metrics.objects_read, 2);
    assert!(matches!(
        from_clone.outcome,
        ExactArchivedTaskOutcome::Found { .. }
    ));

    // Missing / stale acceleration index: tight scan budget returns IncompleteHistory (never false miss!),
    // full bounded fallback scan finds T-OLDEST-DONE inside compacted MMBA0002 archive, and
    // rebuild_task_archive_index restores complete O(1) index!
    wipe_task_archive_index(&cloned_dir);
    let cloned_no_idx = SidecarStateRepo::open(&cloned_dir).unwrap().local_only();
    let tight_budget = cloned_no_idx
        .resolve_archived_task_exact(
            "T-OLDEST-DONE",
            &ArchivedTaskReadScope {
                expected_repo_name: Some("project".to_string()),
                allow_restricted: true,
                max_unindexed_scan_segments: Some(2),
            },
        )
        .unwrap();
    assert!(
        matches!(
            tight_budget.outcome,
            ExactArchivedTaskOutcome::IncompleteHistory { ref reason_code, .. }
                if reason_code == "TASK_ARCHIVE_INDEX_MISSING_SCAN_BOUND_EXCEEDED"
        ),
        "truncated unindexed scan must return IncompleteHistory, never AuthoritativeMiss: {tight_budget:?}"
    );
    let fallback_found = cloned_no_idx
        .resolve_archived_task_exact("T-OLDEST-DONE", &auth_scope)
        .unwrap();
    assert_eq!(fallback_found.metrics.lookup_path, "bounded_fallback_scan");
    assert!(!fallback_found.metrics.index_complete);
    assert!(matches!(
        fallback_found.outcome,
        ExactArchivedTaskOutcome::Found { .. }
    ));

    let rebuild = cloned_no_idx.rebuild_task_archive_index().unwrap();
    assert!(rebuild.complete);
    assert!(rebuild.indexed_tasks >= 10_005);
    assert_eq!(rebuild.corrupt_entries_skipped, 0);

    let after_rebuild = cloned_no_idx
        .resolve_archived_task_exact("T-OLDEST-DONE", &auth_scope)
        .unwrap();
    assert_eq!(after_rebuild.metrics.lookup_path, "indexed_exact");
    assert_eq!(after_rebuild.metrics.objects_read, 2);
    assert!(after_rebuild.metrics.index_complete);
    // Ensure `_manifest.json` exists in rebuilt commit.
    let rebuilt_commit = git_cmd(&cloned_dir, &["rev-parse", "--verify", &archive_ref]);
    let manifest_raw = git_cmd(
        &cloned_dir,
        &[
            "show",
            &format!("{rebuilt_commit}:{TASK_ARCHIVE_INDEX_MANIFEST_PATH}"),
        ],
    );
    assert!(manifest_raw.contains("\"complete\":true"));
}

#[test]
fn active_frontier_bounded_cost_and_seeded_vs_actual_closures_2652_2725() {
    let tmp = tempfile::tempdir().unwrap();
    let state_dir = tmp.path().join("scale.decapod");
    let sidecar = SidecarStateRepo::init_or_open(&state_dir, "scale", true)
        .unwrap()
        .local_only();
    let base_ts = 1_798_450_000u64;

    // 1. Keep active frontier fixed at 5 active tasks (with 1 live prerequisite edge).
    for i in 0..5 {
        sidecar
            .add_task(make_task(
                &format!("T-ACTIVE-{i:02}"),
                &format!("Active task {i}"),
                base_ts + i as u64,
            ))
            .unwrap();
    }
    sidecar
        .add_dependency("T-ACTIVE-01", "T-ACTIVE-00")
        .unwrap();
    let baseline_status = sidecar.status().unwrap();
    let baseline_frontier_bytes = baseline_status.frontier_serialized_bytes;
    assert_eq!(baseline_status.active_tasks, 5);
    assert_eq!(baseline_status.actual_closed_task_count, 0);
    assert_eq!(baseline_status.seeded_archive_count, 0);

    // 2. Real end-to-end task closures (25 completed + 5 archived unfinished).
    let mut real_write_ms = Vec::new();
    for i in 0..25 {
        let tid = format!("T-REAL-DONE-{i:03}");
        let t0 = Instant::now();
        sidecar
            .add_task(make_task(&tid, "Real transition task", base_ts + 100 + i))
            .unwrap();
        let lease = sidecar
            .claim_task(&tid, "agent-real", 300, &[], base_ts + 200 + i)
            .unwrap();
        sidecar
            .complete_task(
                &tid,
                "agent-real",
                lease.lease_generation,
                lease.revision,
                &format!("sha256:real_proof_{i:03}"),
                base_ts + 300 + i,
            )
            .unwrap();
        real_write_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    for i in 0..5 {
        let tid = format!("T-REAL-ARCH-{i:03}");
        sidecar
            .add_task(make_task(&tid, "Real archived task", base_ts + 400 + i))
            .unwrap();
        sidecar
            .archive_task(&tid, "agent-real", Some(1), base_ts + 500 + i)
            .unwrap();
    }

    let status_after_real = sidecar.status().unwrap();
    assert_eq!(status_after_real.active_tasks, 5);
    assert_eq!(status_after_real.actual_closed_task_count, 30);
    assert_eq!(status_after_real.seeded_archive_count, 0);
    assert_eq!(status_after_real.archived_task_count, 30);
    assert_eq!(
        status_after_real.completed_tasks_tracked, 0,
        "unreferenced real closures must not accumulate inside hot frontier completed_ids"
    );

    // 3. Faithful replay crossing 10,001 actual closures.
    sidecar
        .record_completed_tasks_batch(&make_unrelated_receipts(10_005, 0, base_ts))
        .unwrap();
    let status_after_10k_real = sidecar.status().unwrap();
    assert_eq!(status_after_10k_real.active_tasks, 5);
    assert_eq!(status_after_10k_real.actual_closed_task_count, 10_035);
    assert_eq!(status_after_10k_real.seeded_archive_count, 0);
    assert_eq!(status_after_10k_real.completed_tasks_tracked, 0);
    assert!(
        status_after_10k_real.frontier_serialized_bytes <= baseline_frontier_bytes + 128,
        "hot frontier serialized bytes must stay O(|active|) across 10,035 closures: before={baseline_frontier_bytes}, after={}",
        status_after_10k_real.frontier_serialized_bytes
    );

    // 4. Bulk-seeded Glacier archives MUST increment `seeded_archive_count` ONLY, NOT `actual_closed_task_count`!
    let mut meta = Metadata::default();
    meta.set(NodeKind::Task);
    meta.set(Sensitivity::Internal);
    let seeded_batch: Vec<GlacierV2Record> = (0..10_000usize)
        .map(|i| GlacierV2Record {
            record_id: RecordId::from_u32((i + 1) as u32),
            legacy_id: Some((i + 1) as u32),
            plane: DatagramPlane::ControlPlane,
            metadata_bits: meta.bits(),
            metadata_present: meta.presence(),
            time_unix: base_ts,
            source_id: 1,
            labels: vec![1],
            payload: format!("done:T-SEEDED-{i:06}:gen=1:proof=sha256:seed{i:06x}"),
            provenance: "decapod:control:todo.done:seed".to_string(),
            bitemporal: None,
            overflow_sha256: None,
            overflow_len: 0,
            redacted: false,
        })
        .collect();
    let (sealed, _) = sidecar.seed_sealed_glacier_archives(&seeded_batch).unwrap();
    assert!(sealed >= 3);
    let status_after_seed = sidecar.status().unwrap();
    assert_eq!(
        status_after_seed.actual_closed_task_count, 10_035,
        "seed_sealed_glacier_archives must NEVER inflate actual_closed_task_count"
    );
    assert_eq!(status_after_seed.seeded_archive_count, 10_000);
    assert_eq!(status_after_seed.archived_task_count, 20_035);

    // 5. Cold exact identity check & on-demand prerequisite recovery!
    //    Re-adding an unreferenced closed ID is rejected even though it is not in hot `completed_ids`.
    assert!(
        sidecar
            .add_task(make_task("T-REAL-DONE-000", "Duplicate old ID", base_ts))
            .is_err()
    );
    //    Recover a previously unreferenced completed task when a new dependency cites it!
    sidecar
        .add_dependency("T-ACTIVE-02", "T-REAL-DONE-000")
        .unwrap();
    assert_eq!(
        sidecar.status().unwrap().completed_tasks_tracked,
        1,
        "only the newly referenced prerequisite enters hot completed_ids"
    );
    //    Complete T-ACTIVE-02 -> succeeds and prunes T-REAL-DONE-000 back out of hot completed_ids!
    let l2 = sidecar
        .claim_task("T-ACTIVE-02", "agent-c", 300, &[], base_ts + 900)
        .unwrap();
    sidecar
        .complete_task(
            "T-ACTIVE-02",
            "agent-c",
            l2.lease_generation,
            l2.revision,
            "sha256:active_02_proof",
            base_ts + 901,
        )
        .unwrap();
    assert_eq!(
        sidecar.status().unwrap().completed_tasks_tracked,
        0,
        "pruned unreferenced prerequisite returns hot completed_ids to 0"
    );

    //    Citing a previously ARCHIVED UNFINISHED task MUST NOT satisfy completion!
    sidecar
        .add_dependency("T-ACTIVE-03", "T-REAL-ARCH-000")
        .unwrap();
    let l3 = sidecar
        .claim_task("T-ACTIVE-03", "agent-c", 300, &[], base_ts + 910)
        .unwrap();
    let err_arch = sidecar
        .complete_task(
            "T-ACTIVE-03",
            "agent-c",
            l3.lease_generation,
            l3.revision,
            "sha256:active_03_proof",
            base_ts + 911,
        )
        .unwrap_err();
    assert!(
        err_arch.to_string().contains("UNRESOLVED_DEPENDENCY"),
        "archived unfinished prerequisite must block completion: {err_arch}"
    );

    // 6. Measure cold vs warm exact lookup & active list latency after 10,035 closures + 10,000 seeded.
    let cold_reader = SidecarStateRepo::open(&state_dir).unwrap().local_only();
    let t_cold = Instant::now();
    let cold_res = cold_reader
        .resolve_archived_task_exact(
            "T-REAL-DONE-000",
            &ArchivedTaskReadScope {
                expected_repo_name: Some("scale".to_string()),
                allow_restricted: true,
                max_unindexed_scan_segments: None,
            },
        )
        .unwrap();
    let cold_lookup_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cold_res.metrics.objects_read, 2);

    let mut warm_lookup_ms = Vec::with_capacity(50);
    let mut warm_list_ms = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let _ = cold_reader.get_completed_task("T-REAL-DONE-000").unwrap();
        warm_lookup_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

        let t1 = Instant::now();
        let active = cold_reader.list_active().unwrap();
        assert_eq!(active.len(), 4);
        warm_list_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
    }

    println!(
        "SCALE_2811_2652_REPORT={}",
        serde_json::json!({
            "baseline_frontier_bytes": baseline_frontier_bytes,
            "frontier_bytes_at_10k_closures": status_after_10k_real.frontier_serialized_bytes,
            "actual_closed_task_count": status_after_seed.actual_closed_task_count,
            "seeded_archive_count": status_after_seed.seeded_archive_count,
            "cold_lookup_ms": cold_lookup_ms,
            "cold_lookup_objects_read": cold_res.metrics.objects_read,
            "cold_lookup_bytes_read": cold_res.metrics.bytes_read,
            "warm_lookup_p50_ms": percentile_ms(&warm_lookup_ms, 0.50),
            "warm_lookup_p95_ms": percentile_ms(&warm_lookup_ms, 0.95),
            "warm_list_active_p50_ms": percentile_ms(&warm_list_ms, 0.50),
            "warm_list_active_p95_ms": percentile_ms(&warm_list_ms, 0.95),
            "real_transition_write_p50_ms": percentile_ms(&real_write_ms, 0.50),
            "real_transition_write_p95_ms": percentile_ms(&real_write_ms, 0.95),
        })
    );
}

#[test]
fn prerequisite_read_and_completion_reject_archived_claimed_migrated_and_absent_receipts() {
    use decapod::core::todo;
    for state in ["archived", "claimed", "migrated", "absent", "completed"] {
        for claimed in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let project = tmp.path().join("example");
            let store = project.join(".decapod/data");
            std::fs::create_dir_all(&store).unwrap();
            git_cmd(&project, &["init", "-q", "-b", "main"]);
            std::fs::write(
                project.join(".decapod/config.toml"),
                "[repo]\nbackend = \"local\"\n[state]\nbackend = \"sidecar\"\n",
            )
            .unwrap();
            let path = tmp.path().join("example.decapod");
            let repo = SidecarStateRepo::init_or_open(&path, "example", true).unwrap();
            let mut task = make_task("B", "Dependent", 100);
            task.depends_on = vec!["A".to_string()];
            if state == "migrated" {
                repo.seed_migrated_completed_ids(&["A".to_string()])
                    .unwrap();
            } else {
                repo.add_task(make_task("A", "Required", 100)).unwrap();
            }
            repo.add_task(task).unwrap();
            if claimed {
                repo.claim_task("B", "worker", 3600, &[], 101).unwrap();
            }
            match state {
                "archived" => {
                    repo.archive_task("A", "author", Some(1), 102).unwrap();
                }
                "claimed" => {
                    repo.complete_task_for_cli("A", "author", "cli:claimed:A:102", Some(1), 102)
                        .unwrap();
                }
                "migrated" => (),
                _ => {
                    repo.complete_task_for_cli("A", "author", "sha256:recorded", Some(1), 102)
                        .unwrap();
                }
            }
            drop(repo);
            // Older frontiers can retain a completion ID without any
            // corresponding receipt in the restored archive.
            if state == "absent" {
                git_cmd(
                    &path,
                    &[
                        "update-ref",
                        "-d",
                        &format!("{REF_GOVERNANCE_PREFIX}/tasks"),
                    ],
                );
            }
            let repo = SidecarStateRepo::open(&path).unwrap();
            let refs_before = git_cmd(&path, &["show-ref"]);
            let read = todo::get_work_claim(&store, "B").unwrap().unwrap();
            assert_eq!(git_cmd(&path, &["show-ref"]), refs_before);
            // Only canonical commit-bound proof renders work-claim readiness true;
            // archived, claimed-only, migrated-without-proof, and absent-receipt
            // states must NEVER appear ready.
            assert!(
                !read.dependency_readiness.is_ready(),
                "read {state} leased={claimed} must not be ready without canonical verification proof"
            );
            let result = repo.complete_task_for_cli("B", "worker", "sha256:dependent", None, 104);
            let expected_complete = state == "completed";
            assert_eq!(
                result.is_ok(),
                expected_complete,
                "complete {state} leased={claimed}: {result:?}"
            );
            if !expected_complete {
                assert_eq!(git_cmd(&path, &["show-ref"]), refs_before);
                assert!(repo.get_task("B").unwrap().is_some());
            }
        }
    }
}
