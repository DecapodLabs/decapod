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
