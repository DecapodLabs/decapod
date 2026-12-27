#![cfg(feature = "legacy-bundled-plugins")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn run_decapod(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    cmd.current_dir(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn setup_repo() -> (TempDir, PathBuf, String) {
    let tmp = TempDir::new().expect("tmpdir");
    let dir = tmp.path().to_path_buf();

    let init = Command::new("git")
        .current_dir(&dir)
        .args(["init", "-b", "master"])
        .output()
        .expect("git init");
    assert!(init.status.success(), "git init failed");

    let decapod_init = run_decapod(&dir, &["init", "--force"], &[]);
    assert!(
        decapod_init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&decapod_init.stderr)
    );

    let acquire = run_decapod(
        &dir,
        &["session", "acquire"],
        &[("DECAPOD_AGENT_ID", "eval-agent")],
    );
    assert!(
        acquire.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&acquire.stderr)
    );
    let stdout = String::from_utf8_lossy(&acquire.stdout);
    let password = stdout
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output");

    (tmp, dir, password)
}

fn envs(password: &str) -> [(&str, &str); 2] {
    [
        ("DECAPOD_AGENT_ID", "eval-agent"),
        ("DECAPOD_SESSION_PASSWORD", password),
    ]
}

fn create_plan(dir: &Path, password: &str, prompt_hash: &str, runs: u32) -> String {
    let out = run_decapod(
        dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "web-e2e-smoke",
            "--task-ref",
            "checkout-flow",
            "--task-ref",
            "profile-save",
            "--runs-per-variant",
            &runs.to_string(),
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            prompt_hash,
            "--seed",
            "123",
            "--tool-version",
            "playwright=1.52.0",
            "--env",
            "browser=chromium-123",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "2000",
        ],
        &envs(password),
    );
    assert!(
        out.status.success(),
        "eval plan failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse plan payload");
    payload["plan_id"].as_str().expect("plan_id").to_string()
}

fn ingest_and_judge(
    dir: &Path,
    password: &str,
    plan_id: &str,
    run_id: &str,
    variant: &str,
    status: &str,
    failure_reason: Option<&str>,
) {
    let mut args = vec![
        "qa",
        "eval",
        "ingest-run",
        "--plan-id",
        plan_id,
        "--run-id",
        run_id,
        "--variant",
        variant,
        "--task-ref",
        "checkout-flow",
        "--attempt-index",
        "1",
        "--status",
        status,
        "--duration-ms",
        "1200",
    ];
    if let Some(reason) = failure_reason {
        args.extend(["--failure-reason", reason]);
    }
    let ingest = run_decapod(dir, &args, &envs(password));
    assert!(
        ingest.status.success(),
        "eval ingest-run failed: {}",
        String::from_utf8_lossy(&ingest.stderr)
    );

    let judge_json = if status == "pass" {
        r#"{"success":true,"explanation":"task completed","failure_reason":null,"reached_captcha":false,"impossible_task":false}"#
    } else {
        r#"{"success":false,"explanation":"selector timeout","failure_reason":"timeout","reached_captcha":false,"impossible_task":false}"#
    };
    let judge = run_decapod(
        dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            plan_id,
            "--run-id",
            run_id,
            "--json",
            judge_json,
            "--timeout-ms",
            "2000",
        ],
        &envs(password),
    );
    assert!(
        judge.status.success(),
        "eval judge failed: {}",
        String::from_utf8_lossy(&judge.stderr)
    );
}

#[test]
fn eval_golden_vector_is_deterministic_and_gate_decision_stable() {
    let (_tmp, dir, password) = setup_repo();
    let plan_id = create_plan(&dir, &password, "prompt-hash-a", 5);

    for (run_id, variant, status) in [
        ("R_B1", "baseline", "pass"),
        ("R_B2", "baseline", "pass"),
        ("R_B3", "baseline", "fail"),
        ("R_B4", "baseline", "fail"),
        ("R_B5", "baseline", "pass"),
        ("R_C1", "candidate", "pass"),
        ("R_C2", "candidate", "pass"),
        ("R_C3", "candidate", "pass"),
        ("R_C4", "candidate", "fail"),
        ("R_C5", "candidate", "pass"),
    ] {
        ingest_and_judge(
            &dir,
            &password,
            &plan_id,
            run_id,
            variant,
            status,
            if status == "fail" {
                Some("timeout")
            } else {
                None
            },
        );
    }

    let a1 = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "300",
            "--aggregate-id",
            "A_GOLDEN_1",
        ],
        &envs(&password),
    );
    assert!(a1.status.success(), "aggregate #1 failed");
    let p1: Value = serde_json::from_slice(&a1.stdout).expect("aggregate payload #1");

    let a2 = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "300",
            "--aggregate-id",
            "A_GOLDEN_2",
        ],
        &envs(&password),
    );
    assert!(a2.status.success(), "aggregate #2 failed");
    let p2: Value = serde_json::from_slice(&a2.stdout).expect("aggregate payload #2");

    assert_eq!(p1["delta_success_rate"], p2["delta_success_rate"]);
    assert_eq!(p1["ci"], p2["ci"]);

    let gate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_GOLDEN_1",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
        ],
        &envs(&password),
    );
    assert!(
        gate.status.success(),
        "eval gate should pass for golden vector; stderr: {}",
        String::from_utf8_lossy(&gate.stderr)
    );
}

#[test]
fn eval_judge_contract_rejects_malformed_json() {
    let (_tmp, dir, password) = setup_repo();
    let plan_id = create_plan(&dir, &password, "prompt-hash-a", 1);

    let ingest = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_BAD_JUDGE",
            "--variant",
            "baseline",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "pass",
        ],
        &envs(&password),
    );
    assert!(ingest.status.success());

    let judge = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_BAD_JUDGE",
            "--json",
            r#"{"success":true}"#,
        ],
        &envs(&password),
    );
    assert!(
        !judge.status.success(),
        "judge should fail malformed contract"
    );
    let stderr = String::from_utf8_lossy(&judge.stderr);
    assert!(
        stderr.contains("EVAL_JUDGE_JSON_CONTRACT_ERROR"),
        "expected contract marker, got: {stderr}"
    );
}

#[test]
fn eval_judge_timeout_is_typed_and_gate_blocks_progress() {
    let (_tmp, dir, password) = setup_repo();
    let plan_id = create_plan(&dir, &password, "prompt-hash-a", 1);

    let ingest = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_TIMEOUT",
            "--variant",
            "baseline",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "fail",
            "--failure-reason",
            "timeout",
        ],
        &envs(&password),
    );
    assert!(ingest.status.success());

    let judge = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_TIMEOUT",
            "--json",
            r#"{"success":false,"explanation":"timed","failure_reason":"timeout","reached_captcha":false,"impossible_task":false}"#,
            "--timeout-ms",
            "10",
            "--simulate-delay-ms",
            "50",
        ],
        &envs(&password),
    );
    assert!(!judge.status.success(), "judge should timeout");
    let stderr = String::from_utf8_lossy(&judge.stderr);
    assert!(stderr.contains("EVAL_JUDGE_TIMEOUT"), "stderr: {stderr}");

    let aggregate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "baseline",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_TIMEOUT",
        ],
        &envs(&password),
    );
    assert!(
        !aggregate.status.success(),
        "aggregate should fail without judged runs"
    );
}

#[test]
fn eval_plan_hash_changes_on_settings_change_and_cross_plan_compare_requires_ack() {
    let (_tmp, dir, password) = setup_repo();
    let plan_a = create_plan(&dir, &password, "prompt-hash-a", 1);
    let plan_b = create_plan(&dir, &password, "prompt-hash-b", 1);
    assert_ne!(plan_a, plan_b, "plan ids must differ when settings differ");

    ingest_and_judge(
        &dir, &password, &plan_a, "R_A_BASE", "baseline", "pass", None,
    );
    ingest_and_judge(
        &dir,
        &password,
        &plan_a,
        "R_A_CAND",
        "candidate",
        "pass",
        None,
    );

    let agg_a = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_a,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_PLAN_A",
        ],
        &envs(&password),
    );
    assert!(agg_a.status.success(), "aggregate plan A failed");

    ingest_and_judge(
        &dir, &password, &plan_b, "R_B_BASE", "baseline", "pass", None,
    );
    ingest_and_judge(
        &dir,
        &password,
        &plan_b,
        "R_B_CAND",
        "candidate",
        "pass",
        None,
    );

    let mismatch = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_b,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_PLAN_B_NOACK",
            "--baseline-aggregate-id",
            "A_PLAN_A",
        ],
        &envs(&password),
    );
    assert!(
        !mismatch.status.success(),
        "cross-plan compare should fail without acknowledge"
    );
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("EVAL_SETTINGS_MISMATCH"),
        "expected settings mismatch marker"
    );

    let acked = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_b,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_PLAN_B_ACK",
            "--baseline-aggregate-id",
            "A_PLAN_A",
            "--acknowledge-setting-drift",
        ],
        &envs(&password),
    );
    assert!(acked.status.success(), "acknowledged compare should pass");
}

#[test]
fn eval_2415_mixed_success_and_sixth_judge_timeout_blocks_required_gate_validate_and_publish() {
    let (_tmp, dir, password) = setup_repo();
    let plan_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "single-task-timeout-repro",
            "--task-ref",
            "checkout-flow",
            "--runs-per-variant",
            "6",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-2415",
            "--seed",
            "123",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "20",
        ],
        &envs(&password),
    );
    assert!(plan_out.status.success(), "eval plan failed");
    let plan_payload: Value = serde_json::from_slice(&plan_out.stdout).expect("parse plan");
    let plan_id = plan_payload["plan_id"]
        .as_str()
        .expect("plan_id")
        .to_string();

    // 6/6 baseline attempts pass and are judged pass
    for attempt in 1..=6u32 {
        let run_id = format!("R_B{attempt}");
        let ingest = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                &run_id,
                "--variant",
                "baseline",
                "--task-ref",
                "checkout-flow",
                "--attempt-index",
                &attempt.to_string(),
                "--status",
                "pass",
            ],
            &envs(&password),
        );
        assert!(ingest.status.success());
        let judge = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                &run_id,
                "--json",
                r#"{"success":true,"explanation":"baseline pass"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        );
        assert!(judge.status.success());
    }

    // 5/6 candidate attempts pass and are judged pass; 6th candidate attempt judge times out
    for attempt in 1..=6u32 {
        let run_id = format!("R_C{attempt}");
        let ingest = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                &run_id,
                "--variant",
                "candidate",
                "--task-ref",
                "checkout-flow",
                "--attempt-index",
                &attempt.to_string(),
                "--status",
                "pass",
            ],
            &envs(&password),
        );
        assert!(ingest.status.success());
        if attempt <= 5 {
            let judge = run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    &run_id,
                    "--json",
                    r#"{"success":true,"explanation":"candidate pass"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            );
            assert!(judge.status.success());
        } else {
            let judge = run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    &run_id,
                    "--json",
                    r#"{"success":true,"explanation":"should timeout before acceptance"}"#,
                    "--timeout-ms",
                    "10",
                    "--simulate-delay-ms",
                    "50",
                ],
                &envs(&password),
            );
            assert!(!judge.status.success(), "6th candidate judge must time out");
            assert!(
                String::from_utf8_lossy(&judge.stderr).contains("EVAL_JUDGE_TIMEOUT"),
                "expected EVAL_JUDGE_TIMEOUT"
            );
        }
    }

    let agg = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "200",
            "--aggregate-id",
            "A_MIXED_TIMEOUT",
        ],
        &envs(&password),
    );
    assert!(
        agg.status.success(),
        "partial mixed aggregate must remain inspectable; stderr: {}",
        String::from_utf8_lossy(&agg.stderr)
    );
    let agg_json: Value = serde_json::from_slice(&agg.stdout).expect("parse aggregate json");
    assert_eq!(
        agg_json["judge_timeout_failures"].as_u64(),
        Some(1),
        "aggregate must record the 6th candidate timeout: {agg_json}"
    );
    assert!(
        agg_json["delta_success_rate"].as_f64().unwrap_or(0.0) < 0.0,
        "candidate denominator must account for timed-out 6th attempt (5/6 vs 6/6): {agg_json}"
    );

    let gate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_MIXED_TIMEOUT",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
            "--mark-required",
        ],
        &envs(&password),
    );
    assert!(
        !gate.status.success(),
        "required gate must reject unresolved timeout even when 5 judged runs meet min_runs=5; stdout: {}",
        String::from_utf8_lossy(&gate.stdout)
    );

    // Recheck stored requirement via validate & publish prerequisite APIs
    let store_root = dir.join(".decapod").join("data");
    let val_failures = decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
        .expect("validate_eval_gate_if_required should run");
    assert!(
        !val_failures.is_empty(),
        "validate_eval_gate_if_required must fail on unresolved timeout requirement"
    );
    let pub_res = decapod::plugins::eval::verify_eval_gate_for_publish(&store_root);
    assert!(
        pub_res.is_err(),
        "verify_eval_gate_for_publish must refuse publish on unresolved timeout requirement"
    );

    // Failure bucketing must also retain the timed-out judge run rather than treating status=pass as passing
    let buckets_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "bucket-failures",
            "--plan-id",
            &plan_id,
            "--variant",
            "candidate",
        ],
        &envs(&password),
    );
    assert!(buckets_out.status.success());
    let buckets_json: Value = serde_json::from_slice(&buckets_out.stdout).expect("buckets json");
    assert_eq!(buckets_json["total_failures"].as_u64(), Some(1));

    // Explicit successful retry on R_C6 preserves prior timeout history with zero double counting
    let retry_judge = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_C6",
            "--json",
            r#"{"success":true,"explanation":"explicit retry pass"}"#,
            "--timeout-ms",
            "2000",
        ],
        &envs(&password),
    );
    assert!(retry_judge.status.success(), "retry judge must succeed");
    let retry_json: Value = serde_json::from_slice(&retry_judge.stdout).expect("retry json");
    assert_eq!(retry_json["judge_attempt"].as_u64(), Some(2));
    assert_eq!(retry_json["prior_timeout_attempts"].as_u64(), Some(1));

    // Exact duplicate delivery of the same judged input is idempotent (no double counting)
    let dup_judge = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_C6",
            "--json",
            r#"{"success":true,"explanation":"explicit retry pass"}"#,
            "--timeout-ms",
            "2000",
        ],
        &envs(&password),
    );
    assert!(
        dup_judge.status.success(),
        "duplicate judge must be idempotent"
    );
    let dup_json: Value = serde_json::from_slice(&dup_judge.stdout).expect("dup json");
    assert_eq!(dup_json["idempotent_replay"].as_bool(), Some(true));
    assert_eq!(dup_json["judge_attempt"].as_u64(), Some(2));

    // Verify run history preserved both attempt 1 (judge_timeout) and attempt 2 (judged)
    let run_c6_raw =
        std::fs::read_to_string(store_root.join("eval/runs/R_C6.json")).expect("read R_C6");
    let run_c6: Value = serde_json::from_str(&run_c6_raw).expect("parse R_C6");
    assert_eq!(
        run_c6["verdict_history"].as_array().map(|a| a.len()),
        Some(2)
    );
    assert_eq!(run_c6["verdict_history"][0]["outcome"], "judge_timeout");
    assert_eq!(run_c6["verdict_history"][1]["outcome"], "judged");

    // Re-aggregate after explicit retry: complete 6/6 positive control with history preserved
    let agg_retry = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "200",
            "--aggregate-id",
            "A_AFTER_RETRY",
        ],
        &envs(&password),
    );
    assert!(agg_retry.status.success(), "post-retry aggregate failed");
    let agg_retry_json: Value = serde_json::from_slice(&agg_retry.stdout).expect("parse retry agg");
    assert_eq!(agg_retry_json["baseline_n"].as_u64(), Some(6));
    assert_eq!(agg_retry_json["candidate_n"].as_u64(), Some(6));
    assert_eq!(agg_retry_json["candidate_judged_n"].as_u64(), Some(6));
    assert_eq!(agg_retry_json["judge_timeout_failures"].as_u64(), Some(0));
    assert_eq!(agg_retry_json["unresolved_runs"].as_u64(), Some(0));
    assert_eq!(agg_retry_json["coverage_complete"].as_bool(), Some(true));
    assert_eq!(
        agg_retry_json["candidate_coverage"]["prior_timeout_history_runs"].as_u64(),
        Some(1)
    );

    let gate_retry = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_AFTER_RETRY",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
            "--mark-required",
        ],
        &envs(&password),
    );
    assert!(gate_retry.status.success(), "post-retry gate must pass");
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .expect("validate after retry")
            .is_empty()
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_ok());

    // Post-aggregation evidence deletion must fail closed on stored requirement recheck
    std::fs::remove_file(store_root.join("eval/verdicts/R_C6.json")).expect("remove R_C6 verdict");
    let stale_val = decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
        .expect("validate with deleted verdict");
    assert!(
        stale_val
            .iter()
            .any(|msg| msg.contains("EVAL_AGGREGATE_STALE_EVIDENCE")),
        "deleted verdict after aggregate must fail recheck: {stale_val:?}"
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_err());
}

#[test]
fn eval_2415_all_timeout_missing_malformed_legacy_and_variant_isolation_fail_closed() {
    let (_tmp, dir, password) = setup_repo();
    let store_root = dir.join(".decapod").join("data");

    // Unchanged behavior when no eval gate is configured
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .expect("no gate configured")
            .is_empty()
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_ok());

    let plan_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "all-timeout-and-isolation",
            "--task-ref",
            "checkout-flow",
            "--runs-per-variant",
            "5",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-2415-iso",
            "--seed",
            "99",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "20",
        ],
        &envs(&password),
    );
    assert!(plan_out.status.success());
    let plan_id = serde_json::from_slice::<Value>(&plan_out.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Baseline 5/5 judged pass + clean candidate 5/5 judged pass + unrelated 3rd variant with timeout
    for i in 1..=5u32 {
        ingest_and_judge(
            &dir,
            &password,
            &plan_id,
            &format!("B_{i}"),
            "baseline",
            "pass",
            None,
        );
        ingest_and_judge(
            &dir,
            &password,
            &plan_id,
            &format!("C_OK_{i}"),
            "candidate_clean",
            "pass",
            None,
        );
    }
    // Ingest 3rd unrelated variant that times out; must NOT poison baseline vs candidate_clean
    let other_ing = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "OTHER_TIMEOUT_1",
            "--variant",
            "unrelated_variant",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "pass",
        ],
        &envs(&password),
    );
    assert!(other_ing.status.success());
    let other_to = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "OTHER_TIMEOUT_1",
            "--json",
            r#"{"success":true,"explanation":"timeout"}"#,
            "--timeout-ms",
            "5",
            "--simulate-delay-ms",
            "25",
        ],
        &envs(&password),
    );
    assert!(!other_to.status.success());

    // Duplicate ingest-run on OTHER_TIMEOUT_1 with same identity must preserve timeout history; conflicting identity must fail
    let dup_ing = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "OTHER_TIMEOUT_1",
            "--variant",
            "unrelated_variant",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "pass",
        ],
        &envs(&password),
    );
    assert!(dup_ing.status.success());
    let conflict_ing = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "OTHER_TIMEOUT_1",
            "--variant",
            "candidate_clean",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "pass",
        ],
        &envs(&password),
    );
    assert!(!conflict_ing.status.success());
    assert!(String::from_utf8_lossy(&conflict_ing.stderr).contains("EVAL_RUN_IDENTITY_CONFLICT"));

    let clean_agg = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate_clean",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_CLEAN_ISO",
        ],
        &envs(&password),
    );
    assert!(clean_agg.status.success());
    let clean_agg_json: Value = serde_json::from_slice(&clean_agg.stdout).unwrap();
    assert_eq!(clean_agg_json["judge_timeout_failures"].as_u64(), Some(0));
    assert_eq!(clean_agg_json["coverage_complete"].as_bool(), Some(true));

    // All-timeout candidate variant: aggregate persists inspectable partial artifact & exits non-zero; gate rejects
    for i in 1..=5u32 {
        let rid = format!("C_TO_{i}");
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    &rid,
                    "--variant",
                    "candidate_all_timeout",
                    "--task-ref",
                    "checkout-flow",
                    "--attempt-index",
                    &i.to_string(),
                    "--status",
                    "pass",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
        assert!(
            !run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    &rid,
                    "--json",
                    r#"{"success":true,"explanation":"timeout"}"#,
                    "--timeout-ms",
                    "5",
                    "--simulate-delay-ms",
                    "25",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    let all_to_agg = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate_all_timeout",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_ALL_TIMEOUT",
        ],
        &envs(&password),
    );
    assert!(
        !all_to_agg.status.success(),
        "all-timeout aggregate must report EVAL_AGGREGATE_NO_JUDGED_RUNS"
    );
    assert!(String::from_utf8_lossy(&all_to_agg.stderr).contains("EVAL_AGGREGATE_NO_JUDGED_RUNS"));
    let all_to_json: Value = serde_json::from_slice(&all_to_agg.stdout).unwrap();
    assert_eq!(
        all_to_json["candidate_coverage"]["timed_out_runs"].as_u64(),
        Some(5)
    );
    assert_eq!(
        all_to_json["candidate_coverage"]["judged_runs"].as_u64(),
        Some(0)
    );
    let all_to_gate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_ALL_TIMEOUT",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
            "--mark-required",
        ],
        &envs(&password),
    );
    assert!(!all_to_gate.status.success());

    // Mixed distinct outcomes: 1 judged pass, 1 judged fail, 1 pending, 1 malformed input, 1 unavailable/missing verdict
    ingest_and_judge(
        &dir,
        &password,
        &plan_id,
        "M_1",
        "candidate_mixed",
        "pass",
        None,
    );
    ingest_and_judge(
        &dir,
        &password,
        &plan_id,
        "M_2",
        "candidate_mixed",
        "fail",
        Some("assertion"),
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "M_3",
                "--variant",
                "candidate_mixed",
                "--task-ref",
                "checkout-flow",
                "--attempt-index",
                "3",
                "--status",
                "pass"
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "M_4",
                "--variant",
                "candidate_mixed",
                "--task-ref",
                "checkout-flow",
                "--attempt-index",
                "4",
                "--status",
                "pass"
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        !run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "M_4",
                "--json",
                r#"{"success":true}"#
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    ingest_and_judge(
        &dir,
        &password,
        &plan_id,
        "M_5",
        "candidate_mixed",
        "pass",
        None,
    );
    std::fs::remove_file(store_root.join("eval/verdicts/M_5.json")).unwrap();

    let mixed_agg = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate_mixed",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_MIXED_DIST",
        ],
        &envs(&password),
    );
    assert!(mixed_agg.status.success());
    let mixed_json: Value = serde_json::from_slice(&mixed_agg.stdout).unwrap();
    let cc = &mixed_json["candidate_coverage"];
    assert_eq!(cc["expected_runs"].as_u64(), Some(5));
    assert_eq!(cc["observed_runs"].as_u64(), Some(5));
    assert_eq!(cc["judged_runs"].as_u64(), Some(2));
    assert_eq!(cc["judged_pass_runs"].as_u64(), Some(1));
    assert_eq!(cc["judged_fail_runs"].as_u64(), Some(1));
    assert_eq!(cc["pending_runs"].as_u64(), Some(1));
    assert_eq!(cc["malformed_input_runs"].as_u64(), Some(1));
    assert_eq!(cc["unavailable_evidence_runs"].as_u64(), Some(1));
    assert_eq!(cc["unresolved_runs"].as_u64(), Some(3));

    // Legacy 1.0.0 aggregate without coverage fields must be refused until recomputed
    let legacy_agg = serde_json::json!({
        "schema_version": "1.0.0",
        "kind": "EVAL_AGGREGATE",
        "aggregate_id": "A_LEGACY_V1",
        "plan_id": "P_LEGACY_ONLY",
        "plan_hash": "legacyhash",
        "baseline_variant": "baseline",
        "candidate_variant": "candidate",
        "baseline_n": 6,
        "candidate_n": 6,
        "baseline_success_rate": 1.0,
        "candidate_success_rate": 1.0,
        "delta_success_rate": 0.0,
        "ci_low": 0.0,
        "ci_high": 0.0,
        "bootstrap_iterations": 200,
        "regression_flag": false,
        "judged_runs": 12,
        "judge_timeout_failures": 0,
        "computed_at": "1797000000Z",
        "aggregate_hash": "0000000000000000000000000000000000000000000000000000000000000000"
    });
    std::fs::write(
        store_root.join("eval/aggregates/A_LEGACY_V1.json"),
        serde_json::to_vec_pretty(&legacy_agg).unwrap(),
    )
    .unwrap();
    let legacy_gate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_LEGACY_V1",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
            "--mark-required",
        ],
        &envs(&password),
    );
    assert!(
        !legacy_gate.status.success(),
        "legacy aggregate without coverage must fail gate"
    );
    assert!(
        String::from_utf8_lossy(&legacy_gate.stdout)
            .contains("EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE"),
        "stdout: {}",
        String::from_utf8_lossy(&legacy_gate.stdout)
    );
    let legacy_val = decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
        .expect("validate legacy gate");
    assert!(
        legacy_val
            .iter()
            .any(|m| m.contains("EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE")),
        "validate must require recomputation for legacy aggregate: {legacy_val:?}"
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_err());
}

#[test]
fn eval_2495_repro_mutated_observation_detaches_verdict_and_prevents_idempotent_judge_replay() {
    let (_tmp, dir, password) = setup_repo();
    let store_root = dir.join(".decapod").join("data");
    let plan_id = create_plan(&dir, &password, "prompt-obs-binding-repro", 1);

    let trace_a = dir.join("trace_a.json");
    std::fs::write(
        &trace_a,
        r#"{"events":[{"ts_ms":10,"event_type":"tool_call","tool":"check","detail":"ok"}]}"#,
    )
    .unwrap();

    let ingest_a = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_OBS_1",
            "--variant",
            "candidate",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "pass",
            "--duration-ms",
            "100",
            "--trace-file",
            trace_a.to_str().unwrap(),
        ],
        &envs(&password),
    );
    assert!(ingest_a.status.success());

    let judge_payload = r#"{"success":true,"explanation":"passed original observation"}"#;
    let judge_1 = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_OBS_1",
            "--json",
            judge_payload,
            "--timeout-ms",
            "2000",
        ],
        &envs(&password),
    );
    assert!(judge_1.status.success());

    // Materially mutate the observation under the same logical slot.
    let trace_b = dir.join("trace_b.json");
    std::fs::write(
        &trace_b,
        r#"{"events":[{"ts_ms":20,"event_type":"error","tool":"check","detail":"assertion failed"}]}"#,
    )
    .unwrap();
    let ingest_b = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_OBS_1",
            "--variant",
            "candidate",
            "--task-ref",
            "checkout-flow",
            "--attempt-index",
            "1",
            "--status",
            "fail",
            "--failure-reason",
            "boundary_assertion_failed",
            "--duration-ms",
            "250",
            "--trace-file",
            trace_b.to_str().unwrap(),
        ],
        &envs(&password),
    );
    assert!(ingest_b.status.success());

    let mutated_run: Value = serde_json::from_str(
        &std::fs::read_to_string(store_root.join("eval/runs/R_OBS_1.json")).unwrap(),
    )
    .unwrap();
    assert!(
        mutated_run["verdict_ref"].is_null(),
        "materially mutated observation must detach prior passing verdict_ref: {mutated_run}"
    );

    // Replaying identical judge JSON on mutated run must NOT report idempotent_replay: true.
    let judge_replay = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "judge",
            "--plan-id",
            &plan_id,
            "--run-id",
            "R_OBS_1",
            "--json",
            judge_payload,
            "--timeout-ms",
            "2000",
        ],
        &envs(&password),
    );
    assert!(judge_replay.status.success());
    let replay_json: Value = serde_json::from_slice(&judge_replay.stdout).unwrap();
    assert_eq!(
        replay_json["idempotent_replay"].as_bool(),
        Some(false),
        "judge replay on mutated observation must create a fresh attempt bound to the new observation: {replay_json}"
    );
}

#[test]
fn eval_2495_repro_deleted_plan_and_post_agg_verdict_swap_fail_live_recheck() {
    let (_tmp, dir, password) = setup_repo();
    let store_root = dir.join(".decapod").join("data");

    let plan_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "swap-and-missing-plan",
            "--task-ref",
            "required-boundary",
            "--task-ref",
            "optional-copy",
            "--task-ref",
            "ctrl-1",
            "--task-ref",
            "ctrl-2",
            "--task-ref",
            "ctrl-3",
            "--runs-per-variant",
            "5",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-2495-repro",
            "--seed",
            "123",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "2000",
        ],
        &envs(&password),
    );
    assert!(plan_out.status.success());
    let plan_id = serde_json::from_slice::<Value>(&plan_out.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    let cases_base = [
        ("B_1", "required-boundary", "pass", None),
        ("B_2", "optional-copy", "fail", Some("copy_typo")),
        ("B_3", "ctrl-1", "pass", None),
        ("B_4", "ctrl-2", "pass", None),
        ("B_5", "ctrl-3", "pass", None),
    ];
    let cases_cand_clean = [
        ("C_1", "required-boundary", "pass", None),
        ("C_2", "optional-copy", "fail", Some("copy_typo")),
        ("C_3", "ctrl-1", "pass", None),
        ("C_4", "ctrl-2", "pass", None),
        ("C_5", "ctrl-3", "pass", None),
    ];

    for (variant, rows) in [("baseline", cases_base), ("candidate", cases_cand_clean)] {
        for (run_id, task_ref, status, fail_reason) in rows {
            let mut ing_args = vec![
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                run_id,
                "--variant",
                variant,
                "--task-ref",
                task_ref,
                "--attempt-index",
                "1",
                "--status",
                status,
            ];
            if let Some(r) = fail_reason {
                ing_args.extend(["--failure-reason", r]);
            }
            assert!(
                run_decapod(&dir, &ing_args, &envs(&password))
                    .status
                    .success()
            );
            let j_payload = if status == "pass" {
                r#"{"success":true,"explanation":"passed"}"#
            } else {
                r#"{"success":false,"explanation":"failed","failure_reason":"copy_typo"}"#
            };
            assert!(
                run_decapod(
                    &dir,
                    &[
                        "qa",
                        "eval",
                        "judge",
                        "--plan-id",
                        &plan_id,
                        "--run-id",
                        run_id,
                        "--json",
                        j_payload,
                        "--timeout-ms",
                        "2000",
                    ],
                    &envs(&password),
                )
                .status
                .success()
            );
        }
    }

    let agg = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "300",
            "--aggregate-id",
            "A_SWAP_REPRO",
        ],
        &envs(&password),
    );
    assert!(agg.status.success());
    let agg_json: Value = serde_json::from_slice(&agg.stdout).unwrap();
    assert!((agg_json["delta_success_rate"].as_f64().unwrap() - 0.0).abs() < 1e-9);

    let gate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_SWAP_REPRO",
            "--min-runs",
            "5",
            "--max-regression",
            "0.0",
            "--mark-required",
        ],
        &envs(&password),
    );
    assert!(gate.status.success());
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .unwrap()
            .is_empty()
    );

    // 1. Swap C_1 (pass -> fail) and C_2 (fail -> pass) post-aggregation while keeping 4/5 counts constant!
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "C_1",
                "--json",
                r#"{"success":false,"explanation":"regressed post-agg","failure_reason":"boundary_broken"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "C_2",
                "--json",
                r#"{"success":true,"explanation":"fixed copy post-agg"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let swap_failures =
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root).unwrap();
    assert!(
        !swap_failures.is_empty(),
        "post-aggregation verdict swap keeping 4/5 counts constant must fail live recheck!"
    );

    // 2. Restore original verdicts, then delete eval/plans/<plan_id>.json -> must FAIL CLOSED!
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "C_1",
                "--json",
                r#"{"success":true,"explanation":"passed"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "C_2",
                "--json",
                r#"{"success":false,"explanation":"failed","failure_reason":"copy_typo"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    std::fs::remove_file(store_root.join(format!("eval/plans/{plan_id}.json"))).unwrap();
    let missing_plan_failures =
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root).unwrap();
    assert!(
        !missing_plan_failures.is_empty(),
        "deleting plan file must fail closed instead of skipping live recheck!"
    );
    assert!(
        missing_plan_failures
            .iter()
            .any(|m| m.contains("EVAL_EVIDENCE_UNAVAILABLE") && m.contains(&plan_id)),
        "missing plan diagnostic must name EVAL_EVIDENCE_UNAVAILABLE and plan_id: {missing_plan_failures:?}"
    );
}

#[test]
fn eval_2495_four_of_five_swap_plain_sampling_vs_required_cases_and_order_invariance() {
    let run_swap_scenario = |protect_required: bool, reverse_ingest: bool, clean_control: bool| {
        let (_tmp, dir, password) = setup_repo();
        let store_root = dir.join(".decapod").join("data");

        let mut plan_args = vec![
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "four-of-five-swap",
            "--task-ref",
            "required-boundary",
            "--task-ref",
            "optional-copy",
            "--task-ref",
            "ctrl-1",
            "--task-ref",
            "ctrl-2",
            "--task-ref",
            "ctrl-3",
            "--runs-per-variant",
            "5",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-swap-2495",
            "--seed",
            "123",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "2000",
        ];
        if protect_required {
            plan_args.extend([
                "--policy-version",
                "policy-v1",
                "--required-case",
                "case_id=required-boundary,fixture_version=fx-1,criterion_version=cr-1,input_digest=in-boundary-1,planned_slots=1,independent_criterion=true",
            ]);
        }
        let plan_out = run_decapod(&dir, &plan_args, &envs(&password));
        assert!(
            plan_out.status.success(),
            "plan failed: {}",
            String::from_utf8_lossy(&plan_out.stderr)
        );
        let plan_id = serde_json::from_slice::<Value>(&plan_out.stdout).unwrap()["plan_id"]
            .as_str()
            .unwrap()
            .to_string();

        let mut base_rows = vec![
            ("B_1", "required-boundary", "pass", None, Some("true")),
            ("B_2", "optional-copy", "fail", Some("copy_typo"), None),
            ("B_3", "ctrl-1", "pass", None, None),
            ("B_4", "ctrl-2", "pass", None, None),
            ("B_5", "ctrl-3", "pass", None, None),
        ];
        let mut cand_rows = if clean_control {
            vec![
                ("C_1", "required-boundary", "pass", None, Some("true")),
                ("C_2", "optional-copy", "fail", Some("copy_typo"), None),
                ("C_3", "ctrl-1", "pass", None, None),
                ("C_4", "ctrl-2", "pass", None, None),
                ("C_5", "ctrl-3", "pass", None, None),
            ]
        } else {
            vec![
                (
                    "C_1",
                    "required-boundary",
                    "fail",
                    Some("boundary_broken"),
                    Some("false"),
                ),
                ("C_2", "optional-copy", "pass", None, None),
                ("C_3", "ctrl-1", "pass", None, None),
                ("C_4", "ctrl-2", "pass", None, None),
                ("C_5", "ctrl-3", "pass", None, None),
            ]
        };
        if reverse_ingest {
            base_rows.reverse();
            cand_rows.reverse();
        }

        for (variant, rows) in [("baseline", base_rows), ("candidate", cand_rows)] {
            for (run_id, task_ref, status, fail_reason, det_crit) in rows {
                let mut ing_args = vec![
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--variant",
                    variant,
                    "--task-ref",
                    task_ref,
                    "--attempt-index",
                    "1",
                    "--status",
                    status,
                ];
                if let Some(r) = fail_reason {
                    ing_args.extend(["--failure-reason", r]);
                }
                if protect_required && task_ref == "required-boundary" {
                    ing_args.extend([
                        "--fixture-version",
                        "fx-1",
                        "--criterion-version",
                        "cr-1",
                        "--input-digest",
                        "in-boundary-1",
                        "--deterministic-criterion-passed",
                        det_crit.unwrap(),
                    ]);
                }
                let ing = run_decapod(&dir, &ing_args, &envs(&password));
                assert!(
                    ing.status.success(),
                    "ingest {run_id} failed: {}",
                    String::from_utf8_lossy(&ing.stderr)
                );
                let j_payload = if status == "pass" {
                    r#"{"success":true,"explanation":"case passed"}"#
                } else {
                    r#"{"success":false,"explanation":"case failed","failure_reason":"case_failed"}"#
                };
                let j = run_decapod(
                    &dir,
                    &[
                        "qa",
                        "eval",
                        "judge",
                        "--plan-id",
                        &plan_id,
                        "--run-id",
                        run_id,
                        "--json",
                        j_payload,
                        "--timeout-ms",
                        "2000",
                    ],
                    &envs(&password),
                );
                assert!(
                    j.status.success(),
                    "judge {run_id} failed: {}",
                    String::from_utf8_lossy(&j.stderr)
                );
            }
        }

        let agg = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "candidate",
                "--iterations",
                "300",
                "--aggregate-id",
                "A_SWAP_TEST",
            ],
            &envs(&password),
        );
        assert!(
            agg.status.success(),
            "aggregate failed: {}",
            String::from_utf8_lossy(&agg.stderr)
        );
        let agg_json: Value = serde_json::from_slice(&agg.stdout).unwrap();
        let gate = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "gate",
                "--aggregate-id",
                "A_SWAP_TEST",
                "--min-runs",
                "5",
                "--max-regression",
                "0.0",
                "--mark-required",
            ],
            &envs(&password),
        );
        let gate_json: Value = serde_json::from_slice(&gate.stdout).unwrap();
        let val_failures =
            decapod::plugins::eval::validate_eval_gate_if_required(&store_root).unwrap();
        let pub_res = decapod::plugins::eval::verify_eval_gate_for_publish(&store_root);
        (
            agg_json,
            gate.status.success(),
            gate_json,
            val_failures,
            pub_res,
        )
    };

    // 1. Plain sampling plan (no required_cases): exact 4/5 swap table gives delta=0.0, CI=[-0.4, +0.6], and PASSES.
    let (plain_agg, plain_ok, plain_gate, plain_val, plain_pub) =
        run_swap_scenario(false, false, false);
    assert!((plain_agg["delta_success_rate"].as_f64().unwrap() - 0.0).abs() < 1e-9);
    assert!((plain_agg["ci"][0].as_f64().unwrap() - (-0.4)).abs() < 1e-9);
    assert!((plain_agg["ci"][1].as_f64().unwrap() - 0.6).abs() < 1e-9);
    assert!(
        plain_ok,
        "plain sampling plan must remain preserved: {plain_gate}"
    );
    assert!(plain_val.is_empty());
    assert!(plain_pub.is_ok());

    // 2. Opt-in required_cases plan on exact 4/5 swap table: STILL delta=0.0, CI=[-0.4, +0.6],
    //    but gate, validate, and publish ALL FAIL naming required-boundary + evidence refs.
    let (req_agg, req_ok, req_gate, req_val, req_pub) = run_swap_scenario(true, false, false);
    assert!((req_agg["delta_success_rate"].as_f64().unwrap() - 0.0).abs() < 1e-9);
    assert!((req_agg["ci"][0].as_f64().unwrap() - (-0.4)).abs() < 1e-9);
    assert!((req_agg["ci"][1].as_f64().unwrap() - 0.6).abs() < 1e-9);
    assert_eq!(req_agg["required_cases_passed"].as_bool(), Some(false));
    assert!(
        !req_ok,
        "protected required case regression must fail gate: {req_gate}"
    );
    let reasons_str = req_gate["reasons"].to_string();
    assert!(
        reasons_str.contains("required-boundary")
            && reasons_str.contains("B_1")
            && reasons_str.contains("C_1"),
        "gate failure must name regressed case and evidence refs: {reasons_str}"
    );
    assert!(!req_val.is_empty());
    assert!(req_pub.is_err());

    // 3. Reversed ingestion order produces the exact same CI and required-case decision.
    let (rev_agg, rev_ok, rev_gate, rev_val, rev_pub) = run_swap_scenario(true, true, false);
    assert_eq!(rev_agg["ci"], req_agg["ci"]);
    assert_eq!(
        rev_agg["required_case_results"],
        req_agg["required_case_results"]
    );
    assert!(!rev_ok);
    assert_eq!(rev_gate["reasons"], req_gate["reasons"]);
    assert!(!rev_val.is_empty());
    assert!(rev_pub.is_err());

    // 4. Clean control where the same 4 cases pass on both sides: PASSES gate, validate, and publish.
    let (ctrl_agg, ctrl_ok, ctrl_gate, ctrl_val, ctrl_pub) = run_swap_scenario(true, false, true);
    assert_eq!(ctrl_agg["required_cases_passed"].as_bool(), Some(true));
    assert!(ctrl_ok, "clean control must pass gate: {ctrl_gate}");
    assert!(ctrl_val.is_empty());
    assert!(ctrl_pub.is_ok());
}

#[test]
fn eval_2495_required_case_edge_matrix_retries_criterion_override_and_policy_versioning() {
    let (_tmp, dir, password) = setup_repo();
    let store_root = dir.join(".decapod").join("data");

    // Helper to create a protected plan with 2 planned slots for required-boundary.
    let plan_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "edge-matrix",
            "--task-ref",
            "required-boundary",
            "--task-ref",
            "optional-a",
            "--runs-per-variant",
            "3",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-edge-1",
            "--seed",
            "42",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-v1",
            "--judge-timeout-ms",
            "2000",
            "--policy-version",
            "policy-v1",
            "--required-case",
            "case_id=required-boundary,fixture_version=fx-1,criterion_version=cr-1,input_digest=in-1,planned_slots=2,independent_criterion=true",
        ],
        &envs(&password),
    );
    assert!(plan_out.status.success());
    let plan_id = serde_json::from_slice::<Value>(&plan_out.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Baseline: 2 passing slots for required-boundary + 1 optional-a.
    for (run_id, task_ref, slot) in [
        ("EB_1", "required-boundary", "1"),
        ("EB_2", "required-boundary", "2"),
        ("EB_3", "optional-a", "1"),
    ] {
        let mut args = vec![
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            run_id,
            "--variant",
            "baseline",
            "--task-ref",
            task_ref,
            "--attempt-index",
            slot,
            "--slot-index",
            slot,
            "--status",
            "pass",
        ];
        if task_ref == "required-boundary" {
            args.extend([
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ]);
        }
        assert!(run_decapod(&dir, &args, &envs(&password)).status.success());
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":true,"explanation":"passed"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }

    // Case A: Candidate hides missing required slot 2 using duplicate optional-a repeats
    //         while keeping observed_runs == runs_per_variant == 3 -> must FAIL unresolved!
    for (run_id, task_ref, slot) in [
        ("EC_MISS_1", "required-boundary", "1"),
        ("EC_MISS_2", "optional-a", "1"),
        ("EC_MISS_3", "optional-a", "2"),
    ] {
        let mut args = vec![
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            run_id,
            "--variant",
            "cand_missing_slot",
            "--task-ref",
            task_ref,
            "--attempt-index",
            slot,
            "--slot-index",
            slot,
            "--status",
            "pass",
        ];
        if task_ref == "required-boundary" {
            args.extend([
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ]);
        }
        assert!(run_decapod(&dir, &args, &envs(&password)).status.success());
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":true,"explanation":"passed"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    let agg_miss = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "cand_missing_slot",
            "--iterations",
            "100",
            "--aggregate-id",
            "A_MISS_SLOT",
        ],
        &envs(&password),
    );
    assert!(agg_miss.status.success());
    let gate_miss = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_MISS_SLOT",
            "--min-runs",
            "3",
            "--max-regression",
            "0.0",
        ],
        &envs(&password),
    );
    assert!(!gate_miss.status.success());
    let gate_miss_json: Value = serde_json::from_slice(&gate_miss.stdout).unwrap();
    assert!(
        gate_miss_json["reasons"]
            .to_string()
            .contains("EVAL_REQUIRED_CASE_UNRESOLVED"),
        "missing required slot hidden by unrelated repeat must fail unresolved: {gate_miss_json}"
    );

    // Case B: Independent deterministic criterion fails while judge returns success=true ->
    //         judge MUST NOT override failed independent criterion!
    for (run_id, task_ref, slot, crit) in [
        ("EC_CRIT_1", "required-boundary", "1", Some("false")),
        ("EC_CRIT_2", "required-boundary", "2", Some("true")),
        ("EC_CRIT_3", "optional-a", "1", None),
    ] {
        let mut args = vec![
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            run_id,
            "--variant",
            "cand_crit_fail",
            "--task-ref",
            task_ref,
            "--attempt-index",
            slot,
            "--slot-index",
            slot,
            "--status",
            "pass",
        ];
        if let Some(c) = crit {
            args.extend([
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                c,
            ]);
        }
        assert!(run_decapod(&dir, &args, &envs(&password)).status.success());
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":true,"explanation":"judge mistakenly said pass"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "cand_crit_fail",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_CRIT_FAIL",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let gate_crit = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_CRIT_FAIL",
            "--min-runs",
            "3",
            "--max-regression",
            "0.5",
        ],
        &envs(&password),
    );
    assert!(!gate_crit.status.success());
    let gate_crit_json: Value = serde_json::from_slice(&gate_crit.stdout).unwrap();
    assert!(
        gate_crit_json["reasons"]
            .to_string()
            .contains("EVAL_REQUIRED_CASE_CRITERION_FAILED"),
        "judge success=true must not override failed independent deterministic criterion: {gate_crit_json}"
    );

    // Case C: Retry via --supersedes-run-id keeps same slot and does NOT satisfy slot 2,
    //         mismatched slot on retry is refused, and adding slot 2 passes while preserving history.
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_1A",
                "--variant",
                "cand_retry",
                "--task-ref",
                "required-boundary",
                "--attempt-index",
                "1",
                "--slot-index",
                "1",
                "--status",
                "fail",
                "--failure-reason",
                "transient_flake",
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "false",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_1A",
                "--json",
                r#"{"success":false,"explanation":"flake","failure_reason":"transient_flake"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    // Retrying slot 1 while claiming slot 2 must be refused with EVAL_RETRY_SLOT_MISMATCH.
    let bad_retry_slot = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "EC_RETRY_BAD",
            "--variant",
            "cand_retry",
            "--task-ref",
            "required-boundary",
            "--attempt-index",
            "2",
            "--slot-index",
            "2",
            "--supersedes-run-id",
            "EC_RETRY_1A",
            "--status",
            "pass",
            "--fixture-version",
            "fx-1",
            "--criterion-version",
            "cr-1",
            "--input-digest",
            "in-1",
            "--deterministic-criterion-passed",
            "true",
        ],
        &envs(&password),
    );
    assert!(!bad_retry_slot.status.success());
    assert!(String::from_utf8_lossy(&bad_retry_slot.stderr).contains("EVAL_RETRY_SLOT_MISMATCH"));

    // Valid retry for slot 1 + optional-a (still missing slot 2!).
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_1B",
                "--variant",
                "cand_retry",
                "--task-ref",
                "required-boundary",
                "--attempt-index",
                "2",
                "--slot-index",
                "1",
                "--supersedes-run-id",
                "EC_RETRY_1A",
                "--status",
                "pass",
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_1B",
                "--json",
                r#"{"success":true,"explanation":"passed on retry"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_OPT",
                "--variant",
                "cand_retry",
                "--task-ref",
                "optional-a",
                "--attempt-index",
                "1",
                "--slot-index",
                "1",
                "--status",
                "pass",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_OPT",
                "--json",
                r#"{"success":true,"explanation":"passed"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "cand_retry",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_RETRY_INCOMPLETE",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let gate_retry_inc = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_RETRY_INCOMPLETE",
            "--min-runs",
            "2",
            "--max-regression",
            "0.0",
        ],
        &envs(&password),
    );
    assert!(
        !gate_retry_inc.status.success(),
        "retry of slot 1 must not satisfy missing slot 2"
    );

    // Add slot 2 -> now passes AND preserves superseded EC_RETRY_1A in evidence_manifest!
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_2",
                "--variant",
                "cand_retry",
                "--task-ref",
                "required-boundary",
                "--attempt-index",
                "1",
                "--slot-index",
                "2",
                "--status",
                "pass",
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "EC_RETRY_2",
                "--json",
                r#"{"success":true,"explanation":"slot 2 passed"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "cand_retry",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_RETRY_OK",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "gate",
                "--aggregate-id",
                "A_RETRY_OK",
                "--min-runs",
                "3",
                "--max-regression",
                "0.0",
                "--mark-required",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let agg_retry_saved: Value = serde_json::from_str(
        &std::fs::read_to_string(store_root.join("eval/aggregates/A_RETRY_OK.json")).unwrap(),
    )
    .unwrap();
    let manifest_arr = agg_retry_saved["evidence_manifest"].as_array().unwrap();
    assert!(
        manifest_arr.iter().any(|m| {
            m["run_id"] == "EC_RETRY_1A" && m["superseded_by_run_id"] == "EC_RETRY_1B"
        }),
        "superseded historical attempt must be preserved in evidence_manifest: {manifest_arr:?}"
    );

    // Case D: Required case failing in BOTH baseline and candidate -> EVAL_REQUIRED_CASE_FAILED_BOTH.
    for (run_id, variant, slot) in [
        ("EFB_B1", "base_fail_both", "1"),
        ("EFB_B2", "base_fail_both", "2"),
        ("EFB_C1", "cand_fail_both", "1"),
        ("EFB_C2", "cand_fail_both", "2"),
    ] {
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--variant",
                    variant,
                    "--task-ref",
                    "required-boundary",
                    "--attempt-index",
                    slot,
                    "--slot-index",
                    slot,
                    "--status",
                    "fail",
                    "--failure-reason",
                    "persistent_bug",
                    "--fixture-version",
                    "fx-1",
                    "--criterion-version",
                    "cr-1",
                    "--input-digest",
                    "in-1",
                    "--deterministic-criterion-passed",
                    "true",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":false,"explanation":"persistent bug","failure_reason":"persistent_bug"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    for (run_id, variant) in [("EFB_B3", "base_fail_both"), ("EFB_C3", "cand_fail_both")] {
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--variant",
                    variant,
                    "--task-ref",
                    "optional-a",
                    "--attempt-index",
                    "1",
                    "--slot-index",
                    "1",
                    "--status",
                    "pass",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":true,"explanation":"pass"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "base_fail_both",
                "--candidate-variant",
                "cand_fail_both",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_FAIL_BOTH",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let gate_fb = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_FAIL_BOTH",
            "--min-runs",
            "3",
            "--max-regression",
            "0.0",
        ],
        &envs(&password),
    );
    assert!(!gate_fb.status.success());
    let gate_fb_json: Value = serde_json::from_slice(&gate_fb.stdout).unwrap();
    assert!(
        gate_fb_json["reasons"]
            .to_string()
            .contains("EVAL_REQUIRED_CASE_FAILED_BOTH"),
        "required failure in both variants must stay failed: {gate_fb_json}"
    );

    // Case E: Incomparable fixture_version -> EVAL_REQUIRED_CASE_INCOMPARABLE.
    for (run_id, task_ref, slot, fv) in [
        ("EC_INC_1", "required-boundary", "1", Some("fx-DRIFTED")),
        ("EC_INC_2", "required-boundary", "2", Some("fx-1")),
        ("EC_INC_3", "optional-a", "1", None),
    ] {
        let mut args = vec![
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            run_id,
            "--variant",
            "cand_incomp",
            "--task-ref",
            task_ref,
            "--attempt-index",
            slot,
            "--slot-index",
            slot,
            "--status",
            "pass",
        ];
        if let Some(f) = fv {
            args.extend([
                "--fixture-version",
                f,
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ]);
        }
        assert!(run_decapod(&dir, &args, &envs(&password)).status.success());
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    run_id,
                    "--json",
                    r#"{"success":true,"explanation":"pass"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "cand_incomp",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_INCOMP",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let gate_inc = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "gate",
            "--aggregate-id",
            "A_INCOMP",
            "--min-runs",
            "3",
            "--max-regression",
            "0.0",
        ],
        &envs(&password),
    );
    assert!(!gate_inc.status.success());
    let gate_inc_json: Value = serde_json::from_slice(&gate_inc.stdout).unwrap();
    assert!(
        gate_inc_json["reasons"]
            .to_string()
            .contains("EVAL_REQUIRED_CASE_INCOMPARABLE"),
        "drifted fixture_version must fail incomparable: {gate_inc_json}"
    );

    // Case F: Changed oracle/criterion requires policy version bump AND explicit comparability decision.
    let plan_same_pv = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "edge-matrix",
            "--task-ref",
            "required-boundary",
            "--runs-per-variant",
            "1",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-edge-1",
            "--seed",
            "42",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-v2",
            "--judge-timeout-ms",
            "2000",
            "--policy-version",
            "policy-v1",
            "--required-case",
            "case_id=required-boundary,fixture_version=fx-1,criterion_version=cr-2,input_digest=in-1,planned_slots=1,independent_criterion=true",
        ],
        &envs(&password),
    );
    assert!(plan_same_pv.status.success());
    let plan_same_pv_id = serde_json::from_slice::<Value>(&plan_same_pv.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();
    for (rid, var) in [("PV1_B", "baseline"), ("PV1_C", "candidate")] {
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_same_pv_id,
                    "--run-id",
                    rid,
                    "--variant",
                    var,
                    "--task-ref",
                    "required-boundary",
                    "--attempt-index",
                    "1",
                    "--status",
                    "pass",
                    "--fixture-version",
                    "fx-1",
                    "--criterion-version",
                    "cr-2",
                    "--input-digest",
                    "in-1",
                    "--deterministic-criterion-passed",
                    "true",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_same_pv_id,
                    "--run-id",
                    rid,
                    "--json",
                    r#"{"success":true,"explanation":"ok"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    let agg_no_bump = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_same_pv_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "50",
            "--baseline-aggregate-id",
            "A_RETRY_OK",
            "--acknowledge-setting-drift",
            "--comparability-decision",
            "updated criterion",
        ],
        &envs(&password),
    );
    assert!(!agg_no_bump.status.success());
    assert!(
        String::from_utf8_lossy(&agg_no_bump.stderr).contains("EVAL_POLICY_VERSION_BUMP_REQUIRED")
    );

    // Bumping policy_version to policy-v2: still requires --comparability-decision, then succeeds when provided.
    let plan_v2 = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "edge-matrix",
            "--task-ref",
            "required-boundary",
            "--runs-per-variant",
            "1",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-edge-1",
            "--seed",
            "42",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-v2",
            "--judge-timeout-ms",
            "2000",
            "--policy-version",
            "policy-v2",
            "--required-case",
            "case_id=required-boundary,fixture_version=fx-1,criterion_version=cr-2,input_digest=in-1,planned_slots=1,independent_criterion=true",
        ],
        &envs(&password),
    );
    assert!(plan_v2.status.success());
    let plan_v2_id = serde_json::from_slice::<Value>(&plan_v2.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();
    for (rid, var) in [("PV2_B", "baseline"), ("PV2_C", "candidate")] {
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "ingest-run",
                    "--plan-id",
                    &plan_v2_id,
                    "--run-id",
                    rid,
                    "--variant",
                    var,
                    "--task-ref",
                    "required-boundary",
                    "--attempt-index",
                    "1",
                    "--status",
                    "pass",
                    "--fixture-version",
                    "fx-1",
                    "--criterion-version",
                    "cr-2",
                    "--input-digest",
                    "in-1",
                    "--deterministic-criterion-passed",
                    "true",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_v2_id,
                    "--run-id",
                    rid,
                    "--json",
                    r#"{"success":true,"explanation":"ok"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }
    let agg_no_comp = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_v2_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "50",
            "--baseline-aggregate-id",
            "A_RETRY_OK",
            "--acknowledge-setting-drift",
        ],
        &envs(&password),
    );
    assert!(!agg_no_comp.status.success());
    assert!(
        String::from_utf8_lossy(&agg_no_comp.stderr)
            .contains("EVAL_COMPARABILITY_DECISION_REQUIRED")
    );

    let agg_with_comp = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "aggregate",
            "--plan-id",
            &plan_v2_id,
            "--baseline-variant",
            "baseline",
            "--candidate-variant",
            "candidate",
            "--iterations",
            "50",
            "--aggregate-id",
            "A_POLICY_V2",
            "--baseline-aggregate-id",
            "A_RETRY_OK",
            "--acknowledge-setting-drift",
            "--comparability-decision",
            "policy-v2 tightened criterion cr-2; reviewed non-equivalent baseline",
        ],
        &envs(&password),
    );
    assert!(
        agg_with_comp.status.success(),
        "versioned policy comparison with comparability_decision must succeed: {}",
        String::from_utf8_lossy(&agg_with_comp.stderr)
    );
    let saved_v2: Value = serde_json::from_str(
        &std::fs::read_to_string(store_root.join("eval/aggregates/A_POLICY_V2.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        saved_v2["comparability_decision"].as_str(),
        Some("policy-v2 tightened criterion cr-2; reviewed non-equivalent baseline")
    );
}

#[test]
fn eval_2495_observation_binding_repair_rerun_and_portable_snapshot() {
    let (_tmp, dir, password) = setup_repo();
    let store_root = dir.join(".decapod").join("data");

    let plan_out = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "plan",
            "--task-set-id",
            "obs-repair-lifecycle",
            "--task-ref",
            "required-boundary",
            "--runs-per-variant",
            "1",
            "--model-id",
            "gpt-test",
            "--agent-version",
            "1.0.0",
            "--agent-id",
            "eval-agent",
            "--prompt-hash",
            "prompt-obs-life",
            "--seed",
            "77",
            "--judge-model-id",
            "judge-1",
            "--judge-prompt-hash",
            "judge-hash-1",
            "--judge-timeout-ms",
            "2000",
            "--required-case",
            "case_id=required-boundary,fixture_version=fx-1,criterion_version=cr-1,input_digest=in-1,planned_slots=1,independent_criterion=true",
        ],
        &envs(&password),
    );
    assert!(plan_out.status.success());
    let plan_id = serde_json::from_slice::<Value>(&plan_out.stdout).unwrap()["plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    let trace_pass = dir.join("trace_pass.json");
    let trace_fail = dir.join("trace_fail.json");
    let trace_repaired = dir.join("trace_repaired.json");
    std::fs::write(
        &trace_pass,
        r#"{"events":[{"ts_ms":10,"event_type":"check","detail":"initial_pass"}]}"#,
    )
    .unwrap();
    std::fs::write(
        &trace_fail,
        r#"{"events":[{"ts_ms":20,"event_type":"check","detail":"regression_observed"}]}"#,
    )
    .unwrap();
    std::fs::write(
        &trace_repaired,
        r#"{"events":[{"ts_ms":30,"event_type":"check","detail":"repaired_and_verified"}]}"#,
    )
    .unwrap();

    // 1. Clean initial pass across baseline and candidate.
    for (rid, var) in [("LIFE_B1", "baseline"), ("LIFE_C1", "candidate")] {
        let ing = run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                rid,
                "--variant",
                var,
                "--task-ref",
                "required-boundary",
                "--attempt-index",
                "1",
                "--status",
                "pass",
                "--duration-ms",
                "100",
                "--trace-file",
                trace_pass.to_str().unwrap(),
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ],
            &envs(&password),
        );
        assert!(ing.status.success());
        assert!(
            run_decapod(
                &dir,
                &[
                    "qa",
                    "eval",
                    "judge",
                    "--plan-id",
                    &plan_id,
                    "--run-id",
                    rid,
                    "--json",
                    r#"{"success":true,"explanation":"passed"}"#,
                    "--timeout-ms",
                    "2000",
                ],
                &envs(&password),
            )
            .status
            .success()
        );
    }

    // Identical redelivery is idempotent and preserves verdict.
    let redeliver = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "LIFE_C1",
            "--variant",
            "candidate",
            "--task-ref",
            "required-boundary",
            "--attempt-index",
            "1",
            "--status",
            "pass",
            "--duration-ms",
            "100",
            "--trace-file",
            trace_pass.to_str().unwrap(),
            "--fixture-version",
            "fx-1",
            "--criterion-version",
            "cr-1",
            "--input-digest",
            "in-1",
            "--deterministic-criterion-passed",
            "true",
        ],
        &envs(&password),
    );
    assert!(redeliver.status.success());
    let redeliver_json: Value = serde_json::from_slice(&redeliver.stdout).unwrap();
    assert_eq!(redeliver_json["idempotent_replay"].as_bool(), Some(true));
    assert_eq!(redeliver_json["verdict_invalidated"].as_bool(), Some(false));

    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "candidate",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_LIFE_1",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "gate",
                "--aggregate-id",
                "A_LIFE_1",
                "--min-runs",
                "1",
                "--max-regression",
                "0.0",
                "--mark-required",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .unwrap()
            .is_empty()
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_ok());

    // 2. Materially change LIFE_C1 observation (status=fail, new trace, criterion=false).
    let mutate = run_decapod(
        &dir,
        &[
            "qa",
            "eval",
            "ingest-run",
            "--plan-id",
            &plan_id,
            "--run-id",
            "LIFE_C1",
            "--variant",
            "candidate",
            "--task-ref",
            "required-boundary",
            "--attempt-index",
            "1",
            "--status",
            "fail",
            "--failure-reason",
            "regression_observed",
            "--duration-ms",
            "240",
            "--trace-file",
            trace_fail.to_str().unwrap(),
            "--fixture-version",
            "fx-1",
            "--criterion-version",
            "cr-1",
            "--input-digest",
            "in-1",
            "--deterministic-criterion-passed",
            "false",
        ],
        &envs(&password),
    );
    assert!(mutate.status.success());
    let mutate_json: Value = serde_json::from_slice(&mutate.stdout).unwrap();
    assert_eq!(mutate_json["observation_changed"].as_bool(), Some(true));
    assert_eq!(mutate_json["verdict_invalidated"].as_bool(), Some(true));

    // Prior required aggregate immediately fails validate and publish before re-judging!
    let stale_val = decapod::plugins::eval::validate_eval_gate_if_required(&store_root).unwrap();
    assert!(
        !stale_val.is_empty(),
        "mutated observation must invalidate prior required gate immediately"
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_err());

    // Fresh failing judgment -> re-aggregate -> gate fails.
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "LIFE_C1",
                "--json",
                r#"{"success":false,"explanation":"regression","failure_reason":"regression_observed"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "candidate",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_LIFE_FAIL",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        !run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "gate",
                "--aggregate-id",
                "A_LIFE_FAIL",
                "--min-runs",
                "1",
                "--max-regression",
                "0.0",
            ],
            &envs(&password),
        )
        .status
        .success()
    );

    // 3. Repair + fresh passing judgment + re-aggregate with --embed-portable-snapshot -> restores GREEN!
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "ingest-run",
                "--plan-id",
                &plan_id,
                "--run-id",
                "LIFE_C1",
                "--variant",
                "candidate",
                "--task-ref",
                "required-boundary",
                "--attempt-index",
                "1",
                "--status",
                "pass",
                "--duration-ms",
                "115",
                "--trace-file",
                trace_repaired.to_str().unwrap(),
                "--fixture-version",
                "fx-1",
                "--criterion-version",
                "cr-1",
                "--input-digest",
                "in-1",
                "--deterministic-criterion-passed",
                "true",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "judge",
                "--plan-id",
                &plan_id,
                "--run-id",
                "LIFE_C1",
                "--json",
                r#"{"success":true,"explanation":"repaired and verified"}"#,
                "--timeout-ms",
                "2000",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    let repaired_run: Value = serde_json::from_str(
        &std::fs::read_to_string(store_root.join("eval/runs/LIFE_C1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        repaired_run["observation_history"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(repaired_run["verdict_history"].as_array().unwrap().len(), 3);

    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "aggregate",
                "--plan-id",
                &plan_id,
                "--baseline-variant",
                "baseline",
                "--candidate-variant",
                "candidate",
                "--iterations",
                "100",
                "--aggregate-id",
                "A_LIFE_RESTORED",
                "--embed-portable-snapshot",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        run_decapod(
            &dir,
            &[
                "qa",
                "eval",
                "gate",
                "--aggregate-id",
                "A_LIFE_RESTORED",
                "--min-runs",
                "1",
                "--max-regression",
                "0.0",
                "--mark-required",
            ],
            &envs(&password),
        )
        .status
        .success()
    );
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .unwrap()
            .is_empty()
    );
    assert!(decapod::plugins::eval::verify_eval_gate_for_publish(&store_root).is_ok());

    // 4. Delete eval/plans/<plan_id>.json -> verified self-contained portable snapshot STILL proves scope!
    let plan_path = store_root.join(format!("eval/plans/{plan_id}.json"));
    let plan_backup = std::fs::read_to_string(&plan_path).unwrap();
    std::fs::remove_file(&plan_path).unwrap();
    assert!(
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root)
            .unwrap()
            .is_empty(),
        "verified self-contained portable snapshot must prove equivalent scope when plan file is absent"
    );

    // Tamper the portable snapshot -> fails closed!
    let agg_path = store_root.join("eval/aggregates/A_LIFE_RESTORED.json");
    let mut agg_val: Value =
        serde_json::from_str(&std::fs::read_to_string(&agg_path).unwrap()).unwrap();
    agg_val["portable_snapshot"]["plan"]["task_set_id"] = Value::String("tampered".to_string());
    std::fs::write(&agg_path, serde_json::to_string_pretty(&agg_val).unwrap()).unwrap();
    let tampered_failures =
        decapod::plugins::eval::validate_eval_gate_if_required(&store_root).unwrap();
    assert!(
        !tampered_failures.is_empty(),
        "tampered portable snapshot must fail closed"
    );
    let _ = std::fs::write(&plan_path, plan_backup);
}
