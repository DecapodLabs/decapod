use super::*;
use serde_json::{Value, json};
const PIPE: &str = "11111111-2222-3333-4444-555555555555";
fn snapshot() -> snapshot::PreparedSnapshot {
    snapshot::PreparedSnapshot::fixture(
        snapshot::SnapshotRequest {
            repository: Repository::new("org", "repo").unwrap(),
            request_id: PIPE.into(),
            source_ref: "refs/heads/work".into(),
            source_head: "a".repeat(40),
            source_tree: "b".repeat(40),
            accepted_base: "c".repeat(40),
            accepted_base_ref: "refs/heads/master".into(),
            tags: Default::default(),
        },
        "a".repeat(40),
        "/tmp".into(),
    )
}
fn plan() -> SourceRunPlan {
    let workflows = vec![
        ".github/workflows/ci.yml".into(),
        ".github/workflows/security.yml".into(),
    ];
    SourceRunPlan {
        github_workflows: workflows.clone(),
        buildkite_pipelines: vec![ImportedPipeline {
            organization: "org".into(),
            pipeline: "pipe".into(),
            pipeline_id: PIPE.into(),
            workflows,
        }],
        ..SourceRunPlan::default()
    }
}
struct Gh {
    missing: bool,
    running: bool,
    security_running: bool,
    attempt: u32,
    denied: bool,
    urls: Vec<String>,
    calls: usize,
    bad_head: bool,
    failed: bool,
    remote_base: Option<String>,
}
impl Default for Gh {
    fn default() -> Self {
        Self {
            missing: false,
            running: false,
            security_running: false,
            attempt: 1,
            denied: false,
            urls: vec![
                "https://buildkite.com/org/pipe/builds/7".into(),
                "https://buildkite.com/org/pipe/builds/8".into(),
            ],
            calls: 0,
            bad_head: false,
            failed: false,
            remote_base: None,
        }
    }
}
impl Runner for Gh {
    fn execute(&mut self, spec: &CommandSpec, _: &Budget<'_>) -> Result<Reply> {
        self.calls += 1;
        if self.denied {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "synthetic denied",
            ));
        }
        if spec.program() == Program::GitTransport {
            if spec
                .arguments()
                .iter()
                .any(|argument| argument == "ls-remote")
                && spec
                    .arguments()
                    .last()
                    .is_some_and(|argument| argument == "refs/heads/master")
            {
                return Ok(Reply {
                    exit_code: 0,
                    stdout: self
                        .remote_base
                        .as_ref()
                        .map(|head| format!("{head}\trefs/heads/master\n").into_bytes())
                        .unwrap_or_default(),
                });
            }
            return Ok(Reply {
                exit_code: if spec.arguments().iter().any(|s| s == "config") {
                    1
                } else {
                    0
                },
                stdout: vec![],
            });
        }
        spec.authorize_provider_read()?;
        let path = spec.arguments().last().unwrap();
        let s = snapshot();
        let r = s.request();
        let body = if path.contains("/git/commits/") {
            json!({"sha":r.source_head,"tree":{"sha":r.source_tree},"parents":[{"sha":r.accepted_base}],"message":"ordinary candidate commit"})
        } else if path.contains("/git/ref/") {
            let transport = path.ends_with("/heads/work");
            json!({"ref":if transport{r.transport_ref()}else{r.accepted_base_ref.clone()},"object":{"type":"commit","sha":if transport{s.transport_head()}else{&r.accepted_base}}})
        } else if path.contains("/statuses?") {
            json!([])
        } else if path.contains("/check-runs?") {
            let checks:Vec<_>=self.urls.iter().enumerate().map(|(i,url)|json!({"id":i+1,"head_sha":if self.bad_head{"f".repeat(40)}else{s.transport_head().into()},"details_url":url})).collect();
            json!({"total_count":checks.len(),"check_runs":checks})
        } else if path.contains("/runs?") {
            let security = path.contains("/102/");
            let id = if security { 102 } else { 101 };
            let workflow = if security {
                ".github/workflows/security.yml"
            } else {
                ".github/workflows/ci.yml"
            };
            let running = self.running || (security && self.security_running);
            let run = json!({"id":id,"run_attempt":self.attempt,"workflow_id":id,"path":workflow,"head_sha":s.transport_head(),"head_branch":r.transport_ref().trim_start_matches("refs/heads/"),"event":"push","status":if running{"in_progress"}else{"completed"},"conclusion":if running{None}else if self.failed{Some("failure")}else{Some("success")},"repository":{"id":1,"full_name":"org/repo"},"head_repository":{"id":1,"full_name":"org/repo"}});
            json!({"total_count":if self.missing{0}else{1},"workflow_runs":if self.missing{vec![]}else{vec![run]}})
        } else if path.ends_with("ci.yml") || path.ends_with("security.yml") {
            let security = path.ends_with("security.yml");
            let id = if security { 102 } else { 101 };
            json!({"id":id,"path":if security{".github/workflows/security.yml"}else{".github/workflows/ci.yml"},"state":"active","url":format!("https://api.github.com/repos/org/repo/actions/workflows/{id}")})
        } else {
            panic!("unexpected non-metadata request: {path}")
        };
        Ok(Reply {
            exit_code: 0,
            stdout: serde_json::to_vec(&body).unwrap(),
        })
    }
}
struct Bk {
    envelopes: BTreeMap<u64, Value>,
    calls: usize,
    batches: Vec<usize>,
}
impl Default for Bk {
    fn default() -> Self {
        let s = snapshot();
        Self { calls:0, batches: Vec::new(), envelopes:[7,8].into_iter().map(|number|(number,json!({
            "id":format!("00000000-0000-0000-0000-{number:012}"),"number":number,"path":format!("/org/pipe/builds/{number}"),
            "commit_id":s.transport_head(),"branch_name":s.request().transport_ref().trim_start_matches("refs/heads/"),
            "github_workflow_path":if number==7{".github/workflows/ci.yml"}else{".github/workflows/security.yml"},"github_webhook_event":"push",
            "state":"passed","blocked_state":null,"account":{"slug":"org"},"project":{"id":PIPE,"slug":"pipe","public":true,"provider":{"id":"github","url":"https://github.com/org/repo"}}
        }))).collect() }
    }
}
impl buildkite::PublicReader for Bk {
    fn get(&mut self, request: &buildkite::PublicRequest, _: &Budget<'_>) -> Result<Vec<u8>> {
        self.calls += 1;
        assert_eq!(
            request.authorize_read()?.kind(),
            buildkite::PublicReadKind::BuildEnvelope
        );
        let url = request.url();
        let n = url
            .rsplit('/')
            .next()
            .unwrap()
            .strip_suffix(".json")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        Ok(serde_json::to_vec(self.envelopes.get(&n).unwrap()).unwrap())
    }
    fn get_many(
        &mut self,
        requests: &[buildkite::PublicRequest],
        budget: &Budget<'_>,
    ) -> Result<Vec<Vec<u8>>> {
        self.batches.push(requests.len());
        requests
            .iter()
            .map(|request| self.get(request, budget))
            .collect()
    }
}
fn budget(c: &Cancellation) -> Budget<'_> {
    Budget::new(Duration::from_secs(5), 1024 * 1024, c).unwrap()
}
#[test]
fn pending_source_proof_requires_the_original_accepted_target() {
    let cancel = Cancellation::default();
    let pending = snapshot();
    let mut runner = Gh {
        remote_base: Some(pending.request().accepted_base.clone()),
        ..Default::default()
    };
    verify_pending_accepted_target(&mut runner, &pending, &budget(&cancel)).unwrap();
    runner.remote_base = Some("d".repeat(40));
    let error =
        verify_pending_accepted_target(&mut runner, &pending, &budget(&cancel)).unwrap_err();
    assert!(error.to_string().contains("STALE_ACCEPTED_BASE"));
    runner.remote_base = None;
    assert!(verify_pending_accepted_target(&mut runner, &pending, &budget(&cancel)).is_err());
}
#[test]
fn multiple_imported_workflows_in_one_pipeline_complete_without_artifact_writes() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh::default();
    let mut bk = Bk::default();
    let result = wait_for_source_runs(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan(),
        Duration::from_secs(1),
        &b,
    )
    .unwrap();
    assert_eq!(
        result.github(".github/workflows/ci.yml").unwrap().run_id(),
        101
    );
    assert_eq!(
        result
            .buildkite("org", "pipe", ".github/workflows/security.yml")
            .unwrap()
            .build()
            .number(),
        8
    );
    result
        .recheck(&mut gh, &mut bk, &snapshot(), &plan(), &b)
        .unwrap();
    assert_eq!(bk.calls, 6); // envelopes only: initial, barrier recheck, caller recheck
    assert_eq!(bk.batches, [2, 2, 2]);
}

#[test]
fn build_envelope_batches_are_bounded_and_remain_fresh_on_later_polls() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut gh = Gh::default();
    let mut bk = Bk::default();
    let template = bk.envelopes[&7].clone();
    let mut plan = plan();
    plan.github_workflows.clear();
    plan.buildkite_pipelines[0].workflows.clear();
    gh.urls.clear();
    bk.envelopes.clear();
    for number in 1..=9 {
        let workflow = format!(".github/workflows/source-{number}.yml");
        let mut envelope = template.clone();
        envelope["id"] = format!("00000000-0000-0000-0000-{number:012}").into();
        envelope["number"] = number.into();
        envelope["path"] = format!("/org/pipe/builds/{number}").into();
        envelope["github_workflow_path"] = workflow.clone().into();
        bk.envelopes.insert(number, envelope);
        plan.buildkite_pipelines[0].workflows.push(workflow);
        gh.urls
            .push(format!("https://buildkite.com/org/pipe/builds/{number}"));
    }
    let mut state = PollState::default();
    assert!(poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &budget).unwrap());
    assert_eq!(bk.batches, [8, 1]);
    bk.envelopes.get_mut(&1).unwrap()["state"] = "running".into();
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &budget).unwrap());
    assert_eq!(bk.batches, [8, 1, 8, 1]);
    assert_eq!(bk.calls, 18);
}

#[test]
fn denied_partial_reordered_and_cancelled_envelope_batches_do_not_become_terminal() {
    struct Broken<'a> {
        inner: Bk,
        mode: u8,
        calls: usize,
        cancel: &'a Cancellation,
    }
    impl buildkite::PublicReader for Broken<'_> {
        fn get(&mut self, _: &buildkite::PublicRequest, _: &Budget<'_>) -> Result<Vec<u8>> {
            panic!("batch failures must not fall back to serial reads")
        }
        fn get_many(
            &mut self,
            requests: &[buildkite::PublicRequest],
            budget: &Budget<'_>,
        ) -> Result<Vec<Vec<u8>>> {
            self.calls += 1;
            if self.mode == 0 {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
            }
            let mut responses = self.inner.get_many(requests, budget)?;
            match self.mode {
                1 => {
                    responses.pop();
                }
                2 => responses.reverse(),
                3 => self.cancel.cancel(),
                _ => unreachable!(),
            }
            Ok(responses)
        }
    }
    for mode in 0..4 {
        let cancel = Cancellation::default();
        let budget = budget(&cancel);
        let mut reader = Broken {
            inner: Bk::default(),
            mode,
            calls: 0,
            cancel: &cancel,
        };
        let mut plan = plan();
        plan.github_workflows.clear();
        let mut state = PollState::default();
        assert!(
            poll(
                &mut Gh::default(),
                &mut reader,
                &snapshot(),
                &plan,
                &mut state,
                &budget
            )
            .is_err()
        );
        assert_eq!(reader.calls, 1);
        assert!(state.buildkite.is_empty());
    }
}
#[test]
fn missing_and_running_are_pending_then_terminal_without_repeated_receipts() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh {
        missing: true,
        ..Gh::default()
    };
    let mut bk = Bk::default();
    let mut state = PollState::default();
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).unwrap());
    gh.missing = false;
    gh.running = true;
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).unwrap());
    gh.running = false;
    assert!(poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).unwrap());
}
#[test]
fn changed_pending_attempt_or_duplicate_workflow_is_never_adopted() {
    for duplicate in [false, true] {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut gh = Gh {
            running: !duplicate,
            ..Gh::default()
        };
        let mut bk = Bk::default();
        let mut state = PollState::default();
        assert_eq!(
            poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).unwrap(),
            duplicate
        );
        if duplicate {
            bk.envelopes.get_mut(&8).unwrap()["github_workflow_path"] =
                ".github/workflows/ci.yml".into();
        } else {
            gh.attempt = 2;
        }
        assert!(poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).is_err());
    }
}
#[test]
fn foreign_base_source_pipeline_event_and_blocked_pass_reject() {
    for (key, value) in [
        ("commit_id", json!("e".repeat(40))),
        ("branch_name", json!("master")),
        ("github_webhook_event", json!("unreviewed_event")),
        ("blocked_state", json!("blocked")),
        ("state", json!("skipped")),
        ("state", json!("unknown")),
    ] {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut gh = Gh::default();
        let mut bk = Bk::default();
        bk.envelopes.get_mut(&7).unwrap()[key] = value;
        assert!(
            poll(
                &mut gh,
                &mut bk,
                &snapshot(),
                &plan(),
                &mut PollState::default(),
                &b
            )
            .is_err(),
            "{key}"
        );
    }
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh {
        bad_head: true,
        ..Gh::default()
    };
    let mut bk = Bk::default();
    assert!(
        poll(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan(),
            &mut PollState::default(),
            &b
        )
        .is_err()
    );
}
#[test]
fn locator_hosts_paths_queries_and_credentials_cannot_be_followed() {
    let p = &plan().buildkite_pipelines[0];
    for url in [
        "https://evil.invalid/org/pipe/builds/7",
        "https://buildkite.com.evil.invalid/org/pipe/builds/7",
        "https://user@buildkite.com/org/pipe/builds/7",
        "http://buildkite.com/org/pipe/builds/7",
        "https://buildkite.com:443/org/pipe/builds/7",
        "https://buildkite.com/org/pipe/builds/7?secret=x",
        "https://buildkite.com/org/pipe/builds/../7",
        "https://buildkite.com/org/pipe/builds/07",
    ] {
        assert!(build_number(url, p).is_none(), "{url}");
    }
}
#[test]
fn authorization_denial_cancellation_and_deadline_stop_without_retry() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh {
        denied: true,
        ..Gh::default()
    };
    let mut bk = Bk::default();
    let e = wait_for_source_runs(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan(),
        Duration::from_secs(1),
        &b,
    )
    .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(gh.calls, 1);
    assert_eq!(bk.calls, 0);
    c.cancel();
    gh.denied = false;
    gh.calls = 0;
    assert_eq!(
        wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan(),
            Duration::from_secs(1),
            &b
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(gh.calls, 0);
    let c = Cancellation::default();
    let b = Budget::new(Duration::from_millis(1), 1024 * 1024, &c).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(
        wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan(),
            Duration::from_secs(1),
            &b
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn terminal_failure_diagnostics_identify_verified_workflow_and_provider_target() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh {
        failed: true,
        ..Gh::default()
    };
    let mut bk = Bk::default();
    let error = poll(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan(),
        &mut PollState::default(),
        &b,
    )
    .unwrap_err()
    .to_string();
    for part in [
        "completed without success",
        "workflow=.github/workflows/ci.yml",
        "run=101",
        "attempt=1",
        "status=completed",
        "conclusion=failure",
        "https://github.com/org/repo/actions/runs/101/attempts/1",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    gh.failed = false;
    for blocked in [false, true] {
        bk.envelopes.get_mut(&7).unwrap()["state"] = if blocked {
            "passed".into()
        } else {
            "failed".into()
        };
        bk.envelopes.get_mut(&7).unwrap()["blocked_state"] = if blocked {
            "blocked".into()
        } else {
            Value::Null
        };
        let error = poll(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan(),
            &mut PollState::default(),
            &b,
        )
        .unwrap_err()
        .to_string();
        for part in [
            "workflow=.github/workflows/ci.yml",
            "build=7",
            "uuid=00000000-0000-0000-0000-000000000007",
            "https://buildkite.com/org/pipe/builds/7",
        ] {
            assert!(error.contains(part), "{part}: {error}");
        }
        assert!(error.contains(if blocked {
            "state=passed blocked=true"
        } else {
            "state=failed blocked=false"
        }));
    }
}

/// GitHub remains the snapshot object/Buildkite locator provider; Actions
/// execution and artifact endpoints must never be consulted in this mode.
struct NoActions(Gh);
impl Runner for NoActions {
    fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
        assert!(
            !spec.arguments().iter().any(|arg| arg.contains("/actions/")),
            "Buildkite-only barrier requested GitHub Actions"
        );
        self.0.execute(spec, budget)
    }
}
fn buildkite_only_plan() -> SourceRunPlan {
    let mut plan = plan();
    plan.github_workflows.clear();
    plan
}
#[test]
fn buildkite_only_barrier_uses_no_actions_and_rechecks_native_build_identity() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = NoActions(Gh::default());
    let mut bk = Bk::default();
    let plan = buildkite_only_plan();
    let terminal = wait_for_source_runs(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        &b,
    )
    .unwrap();
    assert!(terminal.github.is_empty());
    assert_eq!(terminal.buildkite.len(), 2);
    terminal
        .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
        .unwrap();
    bk.envelopes.get_mut(&7).unwrap()["id"] = json!("00000000-0000-0000-0000-000000000099");
    assert!(
        terminal
            .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
            .is_err()
    );
}
#[test]
fn successful_github_attempt_is_polled_once_until_fresh_final_recheck() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh {
        security_running: true,
        ..Gh::default()
    };
    let mut bk = Bk::default();
    let snapshot = snapshot();
    let mut plan = plan();
    plan.buildkite_pipelines.clear();
    let mut state = PollState::default();

    assert!(!poll(&mut gh, &mut bk, &snapshot, &plan, &mut state, &b).unwrap());
    assert_eq!(gh.calls, 4); // metadata plus run for both workflows
    for _ in 0..10 {
        assert!(!poll(&mut gh, &mut bk, &snapshot, &plan, &mut state, &b).unwrap());
    }
    assert_eq!(gh.calls, 24); // only the pending workflow needs more reads

    gh.security_running = false;
    assert!(poll(&mut gh, &mut bk, &snapshot, &plan, &mut state, &b).unwrap());
    assert_eq!(gh.calls, 26);
    let terminal = terminal(state, &plan);
    terminal
        .recheck(&mut gh, &mut bk, &snapshot, &plan, &b)
        .unwrap();

    let before = gh.calls;
    gh.attempt = 2;
    let error = terminal
        .recheck(&mut gh, &mut bk, &snapshot, &plan, &b)
        .unwrap_err();
    assert_eq!(gh.calls - before, 4); // a fresh read of both exact workflows
    assert!(
        error
            .to_string()
            .contains("source run/attempt/build changed")
    );
    assert_eq!(bk.calls, 0);
}

#[test]
fn github_source_ci_barrier_rechecks_attempt_without_buildkite_reads() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = Gh::default();
    let mut bk = Bk::default();
    let mut plan = plan();
    plan.buildkite_pipelines.clear();
    let terminal = wait_for_source_runs(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        &b,
    )
    .unwrap();
    assert_eq!(terminal.github.len(), plan.github_workflows.len());
    assert!(terminal.buildkite.is_empty());
    terminal
        .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
        .unwrap();
    gh.attempt = 2;
    assert!(
        terminal
            .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
            .is_err()
    );
    assert_eq!(bk.calls, 0);
}

#[test]
fn empty_provider_plan_is_rejected_without_external_reads() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = NoActions(Gh::default());
    let mut bk = Bk::default();
    let plan = SourceRunPlan {
        github_workflows: Vec::new(),
        buildkite_pipelines: Vec::new(),
        ..SourceRunPlan::default()
    };
    assert!(
        wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan,
            Duration::from_secs(1),
            &b
        )
        .is_err()
    );
    assert_eq!((gh.0.calls, bk.calls), (0, 0));
}
#[test]
fn buildkite_only_pending_failure_and_locator_denial_remain_blocking() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = NoActions(Gh::default());
    let mut bk = Bk::default();
    let plan = buildkite_only_plan();
    let mut state = PollState::default();
    bk.envelopes.get_mut(&7).unwrap()["state"] = json!("running");
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    bk.envelopes.get_mut(&7).unwrap()["state"] = json!("failed");
    assert!(poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).is_err());
    gh.0.denied = true;
    let calls = gh.0.calls;
    // Locator authorization is checked on discovery and the fresh final barrier.
    let mut fresh = PollState::default();
    assert_eq!(
        poll(&mut gh, &mut bk, &snapshot(), &plan, &mut fresh, &b)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(gh.0.calls, calls + 1);
}

#[derive(Default)]
struct CountMetadata {
    inner: Gh,
    paths: Vec<String>,
}
impl Runner for CountMetadata {
    fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
        if let Some(ProviderRequest::GithubGet { path }) = spec.provider_request() {
            assert!(
                !path.contains("/actions/"),
                "Buildkite-only poll requested Actions"
            );
            self.paths.push(path.clone());
        }
        self.inner.execute(spec, budget)
    }
}
fn terminal(state: PollState, plan: &SourceRunPlan) -> TerminalSourceRuns {
    TerminalSourceRuns {
        source_binding: source_binding(&snapshot()).unwrap(),
        plan_binding: plan_binding(plan),
        github: state.github,
        github_advisory_warnings: state.github_advisory_warnings,
        buildkite: state.buildkite,
    }
}
#[test]
fn five_workflows_one_hundred_polls_use_two_locator_reads_then_fresh_final_registry() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = CountMetadata::default();
    let mut bk = Bk::default();
    let template = bk.envelopes[&7].clone();
    bk.envelopes.clear();
    let mut plan = buildkite_only_plan();
    plan.buildkite_pipelines[0].workflows.clear();
    gh.inner.urls.clear();
    for number in 7..12 {
        let workflow = format!(".github/workflows/source-{number}.yml");
        plan.buildkite_pipelines[0].workflows.push(workflow.clone());
        gh.inner
            .urls
            .push(format!("https://buildkite.com/org/pipe/builds/{number}"));
        let mut row = template.clone();
        row["id"] = format!("00000000-0000-0000-0000-{number:012}").into();
        row["number"] = number.into();
        row["path"] = format!("/org/pipe/builds/{number}").into();
        row["github_workflow_path"] = workflow.into();
        row["state"] = "running".into();
        bk.envelopes.insert(number, row);
    }
    let mut state = PollState::default();
    for _ in 0..100 {
        assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    }
    assert_eq!(gh.paths.len(), 2); // one statuses page plus one check-runs page
    assert_eq!(bk.calls, 500); // every public native build was read on every poll
    for row in bk.envelopes.values_mut() {
        row["state"] = "passed".into();
    }
    assert!(poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    assert_eq!(gh.paths.len(), 2);
    let terminal = terminal(state, &plan);
    terminal
        .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
        .unwrap();
    assert_eq!(bk.calls, 510);
    assert_eq!(gh.paths.len(), 7); // initial2 + fresh registry2 + source object/ref3
    assert_eq!(
        gh.paths.iter().filter(|p| p.contains("/statuses?")).count(),
        2
    );
    assert_eq!(
        gh.paths
            .iter()
            .filter(|p| p.contains("/check-runs?"))
            .count(),
        2
    );
}
#[test]
fn partial_registry_is_not_cached_until_every_required_workflow_is_bound() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = CountMetadata::default();
    let mut bk = Bk::default();
    let plan = buildkite_only_plan();
    gh.inner.urls.pop();
    bk.envelopes.get_mut(&7).unwrap()["state"] = "running".into();
    let mut state = PollState::default();
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    assert_eq!(gh.paths.len(), 2);
    gh.inner
        .urls
        .push("https://buildkite.com/org/pipe/builds/8".into());
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    assert_eq!(gh.paths.len(), 4);
    assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    assert_eq!(gh.paths.len(), 4);
}
#[test]
fn final_locator_refresh_rejects_missing_replacement_duplicate_and_denial() {
    for mode in 0..4 {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut gh = CountMetadata::default();
        let mut bk = Bk::default();
        let plan = buildkite_only_plan();
        let mut state = PollState::default();
        assert!(poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
        match mode {
            0 => {
                gh.inner.urls.pop();
            }
            1 | 2 => {
                let mut replacement = bk.envelopes[&7].clone();
                replacement["id"] = "00000000-0000-0000-0000-000000000009".into();
                replacement["number"] = 9.into();
                replacement["path"] = "/org/pipe/builds/9".into();
                bk.envelopes.insert(9, replacement);
                if mode == 1 {
                    gh.inner.urls.remove(0);
                }
                gh.inner
                    .urls
                    .push("https://buildkite.com/org/pipe/builds/9".into());
            }
            _ => {
                gh.inner.denied = true;
            }
        }
        let terminal = terminal(state, &plan);
        let error = terminal
            .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
            .unwrap_err();
        if mode == 3 {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
    }
}

// Public fourth-preflight check URLs, used only as route-parser regression data.
const OBSERVED_JOB_LOCATORS: [(u64, &str); 5] = [
    (
        902,
        "https://buildkite.com/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e",
    ),
    (
        903,
        "https://buildkite.com/decapodlabs/decapod/builds/903#01a12eb5-13b0-4bc4-a663-ea29cdc74b24",
    ),
    (
        904,
        "https://buildkite.com/decapodlabs/decapod/builds/904#01a12eb5-137c-45ad-917e-d56e5e281498",
    ),
    (
        905,
        "https://buildkite.com/decapodlabs/decapod/builds/905#01a12eb5-1e62-43dd-aa0c-fad1ef59849e",
    ),
    (
        906,
        "https://buildkite.com/decapodlabs/decapod/builds/906#01a12eb5-16a5-4091-8f22-727a1488e299",
    ),
];
#[test]
fn observed_job_fragments_are_locators_and_malformed_fragments_are_rejected() {
    let mut pipeline = plan().buildkite_pipelines.remove(0);
    pipeline.organization = "decapodlabs".into();
    pipeline.pipeline = "decapod".into();
    for (number, url) in OBSERVED_JOB_LOCATORS {
        assert_eq!(build_number(url, &pipeline), Some(number));
        assert_eq!(
            build_number(url.split_once('#').unwrap().0, &pipeline),
            Some(number)
        );
    }
    for url in [
        "https://buildkite.com/decapodlabs/decapod/builds/902#",
        "https://buildkite.com/decapodlabs/decapod/builds/902#job",
        "https://buildkite.com/decapodlabs/decapod/builds/902#00000000-0000-0000-0000-000000000000",
        "https://buildkite.com/decapodlabs/decapod/builds/902#01A12EB5-252C-4192-8384-431D42F0D29E",
        "https://buildkite.com/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e#extra",
        "https://buildkite.com/decapodlabs/decapod/builds/902?token=hidden#01a12eb5-252c-4192-8384-431d42f0d29e",
        "https://buildkite.com/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e?extra=1",
        "https://buildkite.com/decapodlabs/decapod/builds/902%2301a12eb5-252c-4192-8384-431d42f0d29e",
        "https://buildkite.com/decapodlabs/decapod/builds/%39%30%32#01a12eb5-252c-4192-8384-431d42f0d29e",
        "https://buildkite.com/decapodlabs/decapod/builds/0902#01a12eb5-252c-4192-8384-431d42f0d29e",
        "https://user@buildkite.com/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e",
        "https://buildkite.com.evil.invalid/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e",
        "https://buildkite.com:443/decapodlabs/decapod/builds/902#01a12eb5-252c-4192-8384-431d42f0d29e",
    ] {
        assert_eq!(build_number(url, &pipeline), None, "{url}");
    }
}
#[test]
fn five_job_fragment_urls_surface_native_failure_on_first_poll() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = CountMetadata::default();
    let mut bk = Bk::default();
    let template = bk.envelopes[&7].clone();
    bk.envelopes.clear();
    gh.inner.urls.clear();
    let mut plan = buildkite_only_plan();
    plan.buildkite_pipelines[0].workflows.clear();
    for (number, url) in OBSERVED_JOB_LOCATORS {
        let workflow = format!(".github/workflows/source-{number}.yml");
        plan.buildkite_pipelines[0].workflows.push(workflow.clone());
        gh.inner
            .urls
            .push(url.replace("/decapodlabs/decapod/", "/org/pipe/"));
        let mut row = template.clone();
        row["id"] = format!("00000000-0000-0000-0000-{number:012}").into();
        row["number"] = number.into();
        row["path"] = format!("/org/pipe/builds/{number}").into();
        row["github_workflow_path"] = workflow.into();
        row["state"] = if number == 904 { "failed" } else { "running" }.into();
        bk.envelopes.insert(number, row);
    }
    let error = poll(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        &mut PollState::default(),
        &b,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("completed without success"));
    assert!(error.contains("workflow=.github/workflows/source-904.yml"));
    assert!(error.contains("build=904"));
    assert!(error.contains("state=failed"));
    assert_eq!(gh.paths.len(), 2);
    assert_eq!(bk.calls, 5);
}

#[test]
fn buildkite_started_is_pending_until_passed_and_never_rechecks_as_terminal() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = NoActions(Gh::default());
    let mut bk = Bk::default();
    let plan = buildkite_only_plan();
    let mut state = PollState::default();
    // The public site reports an active build as started with no finish time.
    // Each poll must read that native envelope, including after locator caching.
    for active in ["scheduled", "started"] {
        bk.envelopes.get_mut(&7).unwrap()["state"] = json!(active);
        bk.envelopes.get_mut(&7).unwrap()["finished_at"] = Value::Null;
        assert!(!poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    }
    bk.envelopes.get_mut(&7).unwrap()["state"] = json!("passed");
    assert!(poll(&mut gh, &mut bk, &snapshot(), &plan, &mut state, &b).unwrap());
    let terminal = terminal(state, &plan);
    bk.envelopes.get_mut(&7).unwrap()["state"] = json!("started");
    assert!(
        terminal
            .recheck(&mut gh, &mut bk, &snapshot(), &plan, &b)
            .is_err()
    );
    c.cancel();
    assert_eq!(
        wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan,
            Duration::from_secs(1),
            &b
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::Interrupted
    );
    let c = Cancellation::default();
    let b = Budget::new(Duration::from_millis(1), 1024 * 1024, &c).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    assert_eq!(
        wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan,
            Duration::from_secs(1),
            &b
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn unknown_public_buildkite_state_is_rejected_with_bounded_escaped_identity() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut gh = NoActions(Gh::default());
    let mut bk = Bk::default();
    bk.envelopes.get_mut(&7).unwrap()["state"] = json!(format!("new\n\u{1b}{}", "x".repeat(10000)));
    let error = poll(
        &mut gh,
        &mut bk,
        &snapshot(),
        &buildkite_only_plan(),
        &mut PollState::default(),
        &b,
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    let message = error.to_string();
    for expected in [
        "unknown public Buildkite state",
        "state=",
        "build=7",
        "uuid=00000000-0000-0000-0000-000000000007",
        "https://buildkite.com/org/pipe/builds/7",
    ] {
        assert!(message.contains(expected), "{expected}: {message}");
    }
    assert!(message.len() < 1024);
    assert!(!message.contains(['\n', '\r', '\u{1b}']));
}

#[test]
fn same_head_pr_builds_do_not_replace_or_ambiguate_required_push_proof() {
    for event in ["pull_request", "workflow_dispatch"] {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut gh = Gh::default();
        gh.urls
            .push("https://buildkite.com/org/pipe/builds/9".into());
        let mut bk = Bk::default();
        let mut extra = bk.envelopes[&7].clone();
        extra["id"] = "00000000-0000-0000-0000-000000000009".into();
        extra["number"] = 9.into();
        extra["path"] = "/org/pipe/builds/9".into();
        extra["github_webhook_event"] = event.into();
        extra["state"] = "failed".into();
        bk.envelopes.insert(9, extra);
        let result = wait_for_source_runs(
            &mut gh,
            &mut bk,
            &snapshot(),
            &plan(),
            Duration::from_secs(1),
            &b,
        )
        .unwrap();
        assert_eq!(
            result
                .buildkite("org", "pipe", ".github/workflows/ci.yml")
                .unwrap()
                .build()
                .number(),
            7
        );
        result
            .recheck(&mut gh, &mut bk, &snapshot(), &plan(), &b)
            .unwrap();

        // A green other-event build never fills a missing push obligation.
        gh.urls.retain(|url| !url.ends_with("/7"));
        bk.envelopes.get_mut(&9).unwrap()["state"] = "passed".into();
        assert!(
            !poll(
                &mut gh,
                &mut bk,
                &snapshot(),
                &plan(),
                &mut PollState::default(),
                &b
            )
            .unwrap()
        );
        // Event substitution after a bound push is never treated as pending.
        gh.urls
            .push("https://buildkite.com/org/pipe/builds/7".into());
        let mut state = PollState::default();
        assert!(poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).unwrap());
        bk.envelopes.get_mut(&7).unwrap()["github_webhook_event"] = event.into();
        assert!(poll(&mut gh, &mut bk, &snapshot(), &plan(), &mut state, &b).is_err());
    }
}
#[test]
fn other_event_is_authenticated_before_filtering_and_duplicate_push_still_rejects() {
    for foreign_source in [false, true] {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut gh = Gh::default();
        gh.urls
            .push("https://buildkite.com/org/pipe/builds/9".into());
        let mut bk = Bk::default();
        let mut extra = bk.envelopes[&7].clone();
        extra["id"] = "00000000-0000-0000-0000-000000000009".into();
        extra["number"] = 9.into();
        extra["path"] = "/org/pipe/builds/9".into();
        if foreign_source {
            extra["github_webhook_event"] = "pull_request".into();
            extra["commit_id"] = "e".repeat(40).into();
        }
        bk.envelopes.insert(9, extra);
        assert!(
            poll(
                &mut gh,
                &mut bk,
                &snapshot(),
                &plan(),
                &mut PollState::default(),
                &b
            )
            .is_err()
        );
    }
}

#[test]
fn buildkite_wait_drops_duplicate_binding_check_and_paces_only_anonymous_github_polls() {
    struct QuotaMetadata {
        inner: CountMetadata,
        rate_header: Option<Vec<u8>>,
    }
    impl Runner for QuotaMetadata {
        fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
            let reply = self.inner.execute(spec, budget)?;
            if spec.provider_request().is_some()
                && let Some(header) = &self.rate_header
            {
                budget.observe_public_github_quota(header)?;
            }
            Ok(reply)
        }
    }

    struct FlippingBk {
        inner: Bk,
        promote_after_calls: usize,
    }
    impl buildkite::PublicReader for FlippingBk {
        fn get(
            &mut self,
            request: &buildkite::PublicRequest,
            budget: &Budget<'_>,
        ) -> Result<Vec<u8>> {
            if self.inner.calls >= self.promote_after_calls {
                self.inner.envelopes.get_mut(&7).unwrap()["state"] = json!("passed");
            }
            self.inner.get(request, budget)
        }
    }

    let future_tight_quota =
        b"HTTP/2 200\r\nX-RateLimit-Remaining: 4\r\nX-RateLimit-Reset: 4102444800\r\n\r\n{}"
            .to_vec();
    let plan = buildkite_only_plan();

    // 1. Cold partial discovery uses the anonymous GitHub reader and paces against half-allowance.
    let cancel = Cancellation::default();
    let tight_budget = Budget::new(Duration::from_millis(25), 4096, &cancel).unwrap();
    let mut partial_gh = QuotaMetadata {
        inner: CountMetadata::default(),
        rate_header: Some(future_tight_quota.clone()),
    };
    partial_gh.inner.inner.urls.pop();
    let mut partial_bk = Bk::default();
    let err = wait_for_source_runs(
        &mut partial_gh,
        &mut partial_bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        &tight_budget,
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    assert!(
        err.to_string().contains("rate_limit_reset_unix=4102444800"),
        "expected quota-paced cold discovery wait, got: {err}"
    );

    // 2. Once initial discovery binds every required Buildkite workflow (even with a tight
    //    future reset header recorded during discovery), subsequent bound Buildkite envelope
    //    polls issue zero anonymous GitHub reads and return immediately on their ordinary interval.
    let cancel = Cancellation::default();
    let bound_poll_budget = Budget::new(Duration::from_millis(200), 4096, &cancel).unwrap();
    let mut bound_gh = QuotaMetadata {
        inner: CountMetadata::default(),
        rate_header: Some(future_tight_quota),
    };
    let mut bound_bk = Bk::default();
    bound_bk.envelopes.get_mut(&7).unwrap()["state"] = json!("running");
    let mut state = PollState::default();
    assert!(
        !poll(
            &mut bound_gh,
            &mut bound_bk,
            &snapshot(),
            &plan,
            &mut state,
            &bound_poll_budget,
        )
        .unwrap()
    );
    assert_eq!(bound_gh.inner.paths.len(), 2);
    let requests_before = bound_poll_budget.public_github_requests().unwrap();
    assert!(
        !poll(
            &mut bound_gh,
            &mut bound_bk,
            &snapshot(),
            &plan,
            &mut state,
            &bound_poll_budget,
        )
        .unwrap()
    );
    assert_eq!(bound_gh.inner.paths.len(), 2);
    bound_poll_budget
        .wait_for_public_github_poll(requests_before, Duration::from_millis(1))
        .unwrap();

    // 3. Full wait_for_source_runs across bound Buildkite polling performs 10 total GitHub GETs:
    //    3 initial verify_remote_binding + 2 initial locator + 0 across bound polls + 2 recheck locator + 3 recheck verify_remote_binding.
    let cancel = Cancellation::default();
    let wait_budget = Budget::new(Duration::from_secs(5), 4096, &cancel).unwrap();
    let mut gh = CountMetadata::default();
    let mut bk = FlippingBk {
        inner: Bk::default(),
        promote_after_calls: 2,
    };
    bk.inner.envelopes.get_mut(&7).unwrap()["state"] = json!("running");
    let terminal = wait_for_source_runs(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        &wait_budget,
    )
    .unwrap();
    assert_eq!(terminal.buildkite.len(), 2);
    assert_eq!(gh.paths.len(), 10);
}

fn observed_job(value: Value) -> github::GithubObservedJob {
    serde_json::from_value(value).unwrap()
}

#[allow(clippy::too_many_arguments)]
fn job_json(
    id: u64,
    attempt: u32,
    name: &str,
    conclusion: &str,
    runner_id: Value,
    runner_name: Value,
    labels: &[&str],
    steps: Value,
) -> Value {
    json!({
        "id": id,
        "run_id": 101,
        "run_attempt": attempt,
        "head_sha": "a".repeat(40),
        "name": name,
        "status": "completed",
        "conclusion": conclusion,
        "runner_id": runner_id,
        "runner_name": runner_name,
        "labels": labels,
        "created_at": "2026-12-16T22:29:46Z",
        "started_at": "2026-12-16T22:29:46Z",
        "completed_at": "2026-12-16T22:48:11Z",
        "steps": steps,
    })
}

#[test]
fn classifier_strictly_distinguishes_unacquired_hosted_capacity_from_genuine_or_acquired_failures()
{
    let passing = observed_job(job_json(
        1,
        1,
        "Golden Vectors (ubuntu-latest)",
        "success",
        json!(1000210001),
        json!("GitHub Actions 1000210001"),
        &["ubuntu-latest"],
        json!([{"name": "Run checks", "number": 1, "status": "completed", "conclusion": "success"}]),
    ));
    let skipped = observed_job(job_json(
        2,
        1,
        "Tests (Full)",
        "skipped",
        Value::Null,
        Value::Null,
        &["ubuntu-latest"],
        json!([]),
    ));
    let unacquired_macos = observed_job(job_json(
        153860237657,
        1,
        "Golden Vectors (macos-latest)",
        "cancelled",
        json!(0),
        json!(""),
        &["macos-latest"],
        json!([]),
    ));
    assert!(unacquired_macos.is_unacquired_hosted_runner_cancellation());
    assert_eq!(unacquired_macos.queued_duration_secs(), Some(1105));

    // Pure unacquired macOS capacity cancellation alongside passing/skipped jobs.
    match classify_github_workflow_failure(Some("failure"), &[passing, skipped, unacquired_macos]) {
        GithubWorkflowFailureClassification::UnacquiredHostedRunnerCapacity { jobs } => {
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].job_id, 153860237657);
            assert_eq!(jobs[0].job_name, "Golden Vectors (macos-latest)");
            assert_eq!(jobs[0].runner_id, 0);
            assert_eq!(jobs[0].runner_name, "");
            assert_eq!(jobs[0].steps_count, 0);
            assert_eq!(jobs[0].queued_duration_secs, Some(1105));
        }
        other => panic!("expected unacquired capacity classification, got {other:?}"),
    }

    // Nullable runner_id/runner_name on an unacquired cancelled job is also admitted.
    let unacquired_null = observed_job(job_json(
        10,
        1,
        "Golden Vectors (macos-latest)",
        "cancelled",
        Value::Null,
        Value::Null,
        &["macos-latest"],
        json!([]),
    ));
    assert!(matches!(
        classify_github_workflow_failure(Some("cancelled"), &[unacquired_null]),
        GithubWorkflowFailureClassification::UnacquiredHostedRunnerCapacity { .. }
    ));

    // Any acquired signal, executed step, self-hosted label, or genuine failure fails closed.
    let fail_closed_cases = [
        (
            "acquired runner_id with 0 steps",
            job_json(
                11,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(1000210082),
                json!(""),
                &["macos-latest"],
                json!([]),
            ),
        ),
        (
            "acquired runner_name with runner_id=0 and 0 steps",
            job_json(
                12,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(0),
                json!("GitHub Actions 1000210082"),
                &["macos-latest"],
                json!([]),
            ),
        ),
        (
            "executed step with runner_id=0",
            job_json(
                13,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(0),
                json!(""),
                &["macos-latest"],
                json!([{"name": "Checkout", "number": 1, "status": "completed", "conclusion": "success"}]),
            ),
        ),
        (
            "self-hosted runner label",
            job_json(
                14,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(0),
                json!(""),
                &["self-hosted", "macOS"],
                json!([]),
            ),
        ),
        (
            "genuine failure conclusion",
            job_json(
                15,
                1,
                "Golden Vectors (macos-latest)",
                "failure",
                json!(0),
                json!(""),
                &["macos-latest"],
                json!([]),
            ),
        ),
    ];
    for (label, raw) in fail_closed_cases {
        let job = observed_job(raw);
        assert!(
            !job.is_unacquired_hosted_runner_cancellation(),
            "case must fail closed: {label}"
        );
        assert!(
            matches!(
                classify_github_workflow_failure(Some("failure"), &[job]),
                GithubWorkflowFailureClassification::GenuineFailure { .. }
            ),
            "classifier must fail closed: {label}"
        );
    }

    // Mixed failure: 1 unacquired macOS job + 1 genuine Linux test failure fails closed.
    let mixed = vec![
        observed_job(job_json(
            20,
            1,
            "Golden Vectors (macos-latest)",
            "cancelled",
            json!(0),
            json!(""),
            &["macos-latest"],
            json!([]),
        )),
        observed_job(job_json(
            21,
            1,
            "Tests (core 1/3)",
            "failure",
            json!(1000210055),
            json!("GitHub Actions 1000210055"),
            &["ubuntu-latest"],
            json!([{"name": "Run tests", "number": 1, "status": "completed", "conclusion": "failure"}]),
        )),
    ];
    match classify_github_workflow_failure(Some("failure"), &mixed) {
        GithubWorkflowFailureClassification::GenuineFailure {
            non_capacity_jobs,
            unacquired_jobs,
        } => {
            assert_eq!(non_capacity_jobs.len(), 1);
            assert_eq!(non_capacity_jobs[0].job_name, "Tests (core 1/3)");
            assert_eq!(unacquired_jobs.len(), 1);
            assert_eq!(unacquired_jobs[0].job_name, "Golden Vectors (macos-latest)");
        }
        other => panic!("mixed failure must fail closed, got {other:?}"),
    }

    // Non-eligible workflow run conclusions and empty job lists fail closed.
    let unacquired_again = observed_job(job_json(
        22,
        1,
        "Golden Vectors (macos-latest)",
        "cancelled",
        json!(0),
        json!(""),
        &["macos-latest"],
        json!([]),
    ));
    for bad_conclusion in [
        Some("timed_out"),
        Some("startup_failure"),
        Some("action_required"),
        None,
    ] {
        assert!(matches!(
            classify_github_workflow_failure(
                bad_conclusion,
                std::slice::from_ref(&unacquired_again)
            ),
            GithubWorkflowFailureClassification::GenuineFailure { .. }
        ));
    }
    assert!(matches!(
        classify_github_workflow_failure(Some("failure"), &[]),
        GithubWorkflowFailureClassification::GenuineFailure { .. }
    ));
}

#[derive(Clone)]
struct AttemptScenario {
    status: &'static str,
    conclusion: Option<&'static str>,
    jobs: Vec<Value>,
}

struct CapacityRetryGh {
    ci_attempts: BTreeMap<u32, AttemptScenario>,
    ci_current_attempt: u32,
    stale_polls_after_rerun: usize,
    rerun_requests: Vec<(u64, u32)>,
    rerun_exit_code: i32,
    remote_base: Option<String>,
    move_base_after_job_read: Option<String>,
}
impl CapacityRetryGh {
    fn new(ci_attempts: BTreeMap<u32, AttemptScenario>) -> Self {
        let s = snapshot();
        Self {
            ci_attempts,
            ci_current_attempt: 1,
            stale_polls_after_rerun: 0,
            rerun_requests: Vec::new(),
            rerun_exit_code: 0,
            remote_base: Some(s.request().accepted_base.clone()),
            move_base_after_job_read: None,
        }
    }
}
impl Runner for CapacityRetryGh {
    fn execute(&mut self, spec: &CommandSpec, _: &Budget<'_>) -> Result<Reply> {
        if spec.program() == Program::GitTransport {
            if spec.arguments().iter().any(|arg| arg == "ls-remote")
                && spec
                    .arguments()
                    .last()
                    .is_some_and(|arg| arg == "refs/heads/master")
            {
                return Ok(Reply {
                    exit_code: 0,
                    stdout: self
                        .remote_base
                        .as_ref()
                        .map(|head| format!("{head}\trefs/heads/master\n").into_bytes())
                        .unwrap_or_default(),
                });
            }
            return Ok(Reply {
                exit_code: if spec.arguments().iter().any(|s| s == "config") {
                    1
                } else {
                    0
                },
                stdout: Vec::new(),
            });
        }
        if matches!(
            spec.provider_request(),
            Some(ProviderRequest::GithubRerunWorkflow(_))
        ) {
            let auth = spec.authorize_github_workflow_rerun()?;
            self.rerun_requests
                .push((auth.run_id(), auth.failed_attempt()));
            if self.rerun_exit_code != 0 {
                return Ok(Reply {
                    exit_code: self.rerun_exit_code,
                    stdout: Vec::new(),
                });
            }
            if self.stale_polls_after_rerun == 0 {
                self.ci_current_attempt += 1;
            }
            return Ok(Reply {
                exit_code: 0,
                stdout: b"{}".to_vec(),
            });
        }
        spec.authorize_provider_read()?;
        let path = spec.arguments().last().unwrap();
        let s = snapshot();
        let r = s.request();
        let body = if path.contains("/git/commits/") {
            json!({"sha":r.source_head,"tree":{"sha":r.source_tree},"parents":[{"sha":r.accepted_base}],"message":"ordinary candidate commit"})
        } else if path.contains("/git/ref/") {
            let transport = path.ends_with("/heads/work");
            let base_sha = self
                .remote_base
                .as_deref()
                .unwrap_or(r.accepted_base.as_str());
            json!({"ref":if transport{r.transport_ref()}else{r.accepted_base_ref.clone()},"object":{"type":"commit","sha":if transport{s.transport_head()}else{base_sha}}})
        } else if path.ends_with("ci.yml") {
            json!({"id":101,"path":".github/workflows/ci.yml","state":"active","url":"https://api.github.com/repos/org/repo/actions/workflows/101"})
        } else if path.ends_with("security.yml") {
            json!({"id":102,"path":".github/workflows/security.yml","state":"active","url":"https://api.github.com/repos/org/repo/actions/workflows/102"})
        } else if path.contains("/workflows/101/runs?") {
            if !self.rerun_requests.is_empty() && self.stale_polls_after_rerun > 0 {
                self.stale_polls_after_rerun -= 1;
                if self.stale_polls_after_rerun == 0 {
                    self.ci_current_attempt += 1;
                }
            }
            let scenario = self
                .ci_attempts
                .get(&self.ci_current_attempt)
                .expect("configured ci attempt");
            json!({
                "total_count": 1,
                "workflow_runs": [{
                    "id": 101,
                    "run_attempt": self.ci_current_attempt,
                    "workflow_id": 101,
                    "path": ".github/workflows/ci.yml",
                    "head_sha": s.transport_head(),
                    "head_branch": "work",
                    "event": "push",
                    "status": scenario.status,
                    "conclusion": scenario.conclusion,
                    "repository": {"id": 1, "full_name": "org/repo"},
                    "head_repository": {"id": 1, "full_name": "org/repo"}
                }]
            })
        } else if path.contains("/workflows/102/runs?") {
            json!({
                "total_count": 1,
                "workflow_runs": [{
                    "id": 102,
                    "run_attempt": 1,
                    "workflow_id": 102,
                    "path": ".github/workflows/security.yml",
                    "head_sha": s.transport_head(),
                    "head_branch": "work",
                    "event": "push",
                    "status": "completed",
                    "conclusion": "success",
                    "repository": {"id": 1, "full_name": "org/repo"},
                    "head_repository": {"id": 1, "full_name": "org/repo"}
                }]
            })
        } else if let Some(rest) = path.strip_prefix("repos/org/repo/actions/runs/101/attempts/") {
            let attempt: u32 = rest.split_once("/jobs?").unwrap().0.parse().unwrap();
            if let Some(new_base) = self.move_base_after_job_read.take() {
                self.remote_base = Some(new_base);
            }
            let scenario = self
                .ci_attempts
                .get(&attempt)
                .expect("configured jobs for attempt");
            json!({"total_count": scenario.jobs.len(), "jobs": scenario.jobs})
        } else {
            panic!("unexpected request in CapacityRetryGh: {path}");
        };
        Ok(Reply {
            exit_code: 0,
            stdout: serde_json::to_vec(&body).unwrap(),
        })
    }
}

fn github_only_plan() -> SourceRunPlan {
    SourceRunPlan {
        github_workflows: vec![
            ".github/workflows/ci.yml".into(),
            ".github/workflows/security.yml".into(),
        ],
        buildkite_pipelines: vec![],
        ..SourceRunPlan::default()
    }
}

fn fast_retry_policy(max_retries: u32) -> HostedRunnerRetryPolicy {
    HostedRunnerRetryPolicy {
        max_retries,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(4),
    }
}

#[test]
fn unacquired_macos_runner_capacity_triggers_bounded_retry_and_recovers() {
    let mut attempts = BTreeMap::new();
    attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![
                job_json(
                    1001,
                    1,
                    "Golden Vectors (ubuntu-latest)",
                    "success",
                    json!(1000210001),
                    json!("GitHub Actions 1000210001"),
                    &["ubuntu-latest"],
                    json!([{"name": "Run checks", "number": 1, "status": "completed", "conclusion": "success"}]),
                ),
                job_json(
                    153860237657,
                    1,
                    "Golden Vectors (macos-latest)",
                    "cancelled",
                    json!(0),
                    json!(""),
                    &["macos-latest"],
                    json!([]),
                ),
            ],
        },
    );
    attempts.insert(
        2,
        AttemptScenario {
            status: "completed",
            conclusion: Some("success"),
            jobs: vec![
                job_json(
                    2001,
                    2,
                    "Golden Vectors (ubuntu-latest)",
                    "success",
                    json!(1000210002),
                    json!("GitHub Actions 1000210002"),
                    &["ubuntu-latest"],
                    json!([{"name": "Run checks", "number": 1, "status": "completed", "conclusion": "success"}]),
                ),
                job_json(
                    2002,
                    2,
                    "Golden Vectors (macos-latest)",
                    "success",
                    json!(1000210082),
                    json!("GitHub Actions 1000210082"),
                    &["macos-latest"],
                    json!([{"name": "Run checks", "number": 1, "status": "completed", "conclusion": "success"}]),
                ),
            ],
        },
    );
    let mut gh = CapacityRetryGh::new(attempts);
    // Simulate one eventual-consistency poll still observing attempt 1 before attempt 2 surfaces.
    gh.stale_polls_after_rerun = 2;
    let mut bk = Bk::default();
    let cancel = Cancellation::default();
    let b = budget(&cancel);
    let mut retry_log = HostedRunnerRetryLog::default();
    let terminal = wait_for_source_runs_with_retry_policy(
        &mut gh,
        &mut bk,
        &snapshot(),
        &github_only_plan(),
        Duration::from_secs(1),
        fast_retry_policy(3),
        &mut retry_log,
        &b,
    )
    .unwrap();
    assert_eq!(gh.rerun_requests, vec![(101, 1)]);
    assert_eq!(
        terminal
            .github(".github/workflows/ci.yml")
            .unwrap()
            .run_attempt(),
        2
    );
    assert_eq!(
        terminal
            .github(".github/workflows/security.yml")
            .unwrap()
            .run_attempt(),
        1
    );
    assert_eq!(retry_log.retries_triggered(), 1);
    assert!(!retry_log.is_exhausted());
    assert_eq!(retry_log.attempts().len(), 1);
    assert_eq!(retry_log.attempts()[0].failed_attempt, 1);
    assert_eq!(retry_log.attempts()[0].recovered_attempt, Some(2));
    assert_eq!(
        retry_log.attempts()[0].unacquired_jobs[0].job_id,
        153860237657
    );
    assert_eq!(
        retry_log.attempts()[0].unacquired_jobs[0].queued_duration_secs,
        Some(1105)
    );
}

#[test]
fn acquired_cancelled_job_never_retries_as_capacity_and_fails_closed() {
    for (label, job) in [
        (
            "acquired runner_id and executed step",
            job_json(
                3001,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(1000210147),
                json!("GitHub Actions 1000210147"),
                &["macos-latest"],
                json!([{"name": "Run platform golden vectors checks", "number": 1, "status": "completed", "conclusion": "cancelled"}]),
            ),
        ),
        (
            "executed step even with runner_id=0",
            job_json(
                3002,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(0),
                json!(""),
                &["macos-latest"],
                json!([{"name": "Checkout", "number": 1, "status": "completed", "conclusion": "success"}]),
            ),
        ),
        (
            "genuine failure",
            job_json(
                3003,
                1,
                "Golden Vectors (macos-latest)",
                "failure",
                json!(1000210148),
                json!("GitHub Actions 1000210148"),
                &["macos-latest"],
                json!([{"name": "Run platform golden vectors checks", "number": 1, "status": "completed", "conclusion": "failure"}]),
            ),
        ),
    ] {
        let mut attempts = BTreeMap::new();
        attempts.insert(
            1,
            AttemptScenario {
                status: "completed",
                conclusion: Some("failure"),
                jobs: vec![job],
            },
        );
        let mut gh = CapacityRetryGh::new(attempts);
        let mut bk = Bk::default();
        let cancel = Cancellation::default();
        let b = budget(&cancel);
        let mut retry_log = HostedRunnerRetryLog::default();
        let err = wait_for_source_runs_with_retry_policy(
            &mut gh,
            &mut bk,
            &snapshot(),
            &github_only_plan(),
            Duration::from_secs(1),
            fast_retry_policy(3),
            &mut retry_log,
            &b,
        )
        .unwrap_err();
        assert!(
            gh.rerun_requests.is_empty(),
            "{label}: must never auto-retry acquired/failed jobs"
        );
        assert_eq!(retry_log.retries_triggered(), 0, "{label}");
        assert!(!retry_log.is_exhausted(), "{label}");
        let msg = err.to_string();
        assert!(
            !msg.contains(HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE),
            "{label}: must not misclassify as capacity exhaustion: {msg}"
        );
        assert!(
            msg.contains("Golden Vectors (macos-latest)"),
            "{label}: {msg}"
        );
    }
}

#[test]
fn mixed_unacquired_macos_and_linux_test_failure_fails_closed_without_masking() {
    let mut attempts = BTreeMap::new();
    attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![
                job_json(
                    4001,
                    1,
                    "Golden Vectors (macos-latest)",
                    "cancelled",
                    json!(0),
                    json!(""),
                    &["macos-latest"],
                    json!([]),
                ),
                job_json(
                    4002,
                    1,
                    "Tests (core 1/3)",
                    "failure",
                    json!(1000210055),
                    json!("GitHub Actions 1000210055"),
                    &["ubuntu-latest"],
                    json!([{"name": "Run tests", "number": 1, "status": "completed", "conclusion": "failure"}]),
                ),
            ],
        },
    );
    let mut gh = CapacityRetryGh::new(attempts);
    let mut bk = Bk::default();
    let cancel = Cancellation::default();
    let b = budget(&cancel);
    let mut retry_log = HostedRunnerRetryLog::default();
    let err = wait_for_source_runs_with_retry_policy(
        &mut gh,
        &mut bk,
        &snapshot(),
        &github_only_plan(),
        Duration::from_secs(1),
        fast_retry_policy(3),
        &mut retry_log,
        &b,
    )
    .unwrap_err()
    .to_string();
    assert!(gh.rerun_requests.is_empty());
    assert_eq!(retry_log.retries_triggered(), 0);
    assert!(!err.contains(HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE));
    assert!(err.contains("Tests (core 1/3)"), "{err}");
    assert!(err.contains("mixed genuine failure"), "{err}");
}

#[test]
fn exhausted_hosted_runner_capacity_retries_fails_closed_with_typed_diagnostic() {
    let mut attempts = BTreeMap::new();
    for attempt in 1..=3 {
        attempts.insert(
            attempt,
            AttemptScenario {
                status: "completed",
                conclusion: Some("failure"),
                jobs: vec![job_json(
                    5000 + u64::from(attempt),
                    attempt,
                    "Golden Vectors (macos-latest)",
                    "cancelled",
                    json!(0),
                    json!(""),
                    &["macos-latest"],
                    json!([]),
                )],
            },
        );
    }
    let mut gh = CapacityRetryGh::new(attempts);
    let mut bk = Bk::default();
    let cancel = Cancellation::default();
    let b = budget(&cancel);
    let mut retry_log = HostedRunnerRetryLog::default();
    let err = wait_for_source_runs_with_retry_policy(
        &mut gh,
        &mut bk,
        &snapshot(),
        &github_only_plan(),
        Duration::from_secs(1),
        fast_retry_policy(2),
        &mut retry_log,
        &b,
    )
    .unwrap_err()
    .to_string();
    assert_eq!(gh.rerun_requests, vec![(101, 1), (101, 2)]);
    assert!(err.starts_with(&format!("{HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE}:")));
    assert!(err.contains("retries_used=2/2"), "{err}");
    assert!(retry_log.is_exhausted());
    assert_eq!(retry_log.retries_triggered(), 2);
    assert_eq!(retry_log.attempts().len(), 3);
    assert_eq!(retry_log.attempts()[0].action, "rerun_requested");
    assert_eq!(retry_log.attempts()[1].action, "rerun_requested");
    assert_eq!(retry_log.attempts()[2].action, "retries_exhausted");
    assert_eq!(retry_log.attempts()[2].recovered_attempt, None);
}

#[test]
fn stale_accepted_base_and_rerun_denial_stop_before_further_retries() {
    let mut attempts = BTreeMap::new();
    attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![job_json(
                6001,
                1,
                "Golden Vectors (macos-latest)",
                "cancelled",
                json!(0),
                json!(""),
                &["macos-latest"],
                json!([]),
            )],
        },
    );
    // Accepted base moves before rerun -> fail closed with STALE_ACCEPTED_BASE, 0 reruns.
    let mut gh = CapacityRetryGh::new(attempts.clone());
    gh.move_base_after_job_read = Some("d".repeat(40));
    let mut bk = Bk::default();
    let cancel = Cancellation::default();
    let b = budget(&cancel);
    let mut retry_log = HostedRunnerRetryLog::default();
    let err = wait_for_source_runs_with_retry_policy(
        &mut gh,
        &mut bk,
        &snapshot(),
        &github_only_plan(),
        Duration::from_secs(1),
        fast_retry_policy(2),
        &mut retry_log,
        &b,
    )
    .unwrap_err();
    assert!(err.to_string().contains("STALE_ACCEPTED_BASE"), "{err}");
    assert!(gh.rerun_requests.is_empty());

    // Rerun auth denial -> fail closed with PermissionDenied immediately.
    let mut gh_denied = CapacityRetryGh::new(attempts);
    gh_denied.rerun_exit_code = 4;
    let err = wait_for_source_runs_with_retry_policy(
        &mut gh_denied,
        &mut bk,
        &snapshot(),
        &github_only_plan(),
        Duration::from_secs(1),
        fast_retry_policy(3),
        &mut HostedRunnerRetryLog::default(),
        &b,
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(gh_denied.rerun_requests, vec![(101, 1)]);
}

#[test]
fn hosted_runner_retry_policy_backoff_and_bounds_are_enforced() {
    let policy = HostedRunnerRetryPolicy::default();
    policy.validate().unwrap();
    assert_eq!(policy.backoff_for_retry(0), Duration::from_secs(15));
    assert_eq!(policy.backoff_for_retry(1), Duration::from_secs(30));
    assert_eq!(policy.backoff_for_retry(2), Duration::from_secs(60));
    assert_eq!(policy.backoff_for_retry(3), Duration::from_secs(60));

    let too_many = HostedRunnerRetryPolicy {
        max_retries: MAX_HOSTED_RUNNER_CAPACITY_RETRIES_CEILING + 1,
        ..policy
    };
    assert!(too_many.validate().is_err());

    let inverted_backoff = HostedRunnerRetryPolicy {
        max_retries: 2,
        initial_backoff: Duration::from_secs(30),
        max_backoff: Duration::from_secs(10),
    };
    assert!(inverted_backoff.validate().is_err());
}

#[test]
fn advisory_ci_job_flake_surfaces_warning_without_weakening_required_jobs_2870() {
    let mut attempts = BTreeMap::new();
    attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![
                job_json(
                    2001,
                    1,
                    "Lint (fmt)",
                    "success",
                    json!(1000210001),
                    json!("GitHub Actions 1000210001"),
                    &["ubuntu-latest"],
                    json!([{"name": "Run fmt", "number": 1, "status": "completed", "conclusion": "success"}]),
                ),
                job_json(
                    2002,
                    1,
                    "Optional Smoke (macos-latest)",
                    "cancelled",
                    json!(0),
                    json!(""),
                    &["macos-latest"],
                    json!([]),
                ),
            ],
        },
    );

    // 1. Advisory-only flake completes with non-blocking warning (0 reruns) when all required jobs pass.
    let mut plan = github_only_plan();
    plan.required_github_jobs.insert(
        ".github/workflows/ci.yml".into(),
        BTreeSet::from(["Lint (fmt)".into()]),
    );
    plan.advisory_github_jobs.insert(
        ".github/workflows/ci.yml".into(),
        BTreeSet::from(["Optional Smoke (macos-latest)".into()]),
    );
    let mut gh = CapacityRetryGh::new(attempts.clone());
    let mut bk = Bk::default();
    let cancel = Cancellation::default();
    let b = budget(&cancel);
    let mut retry_log = HostedRunnerRetryLog::default();
    let terminal = wait_for_source_runs_with_retry_policy(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        fast_retry_policy(2),
        &mut retry_log,
        &b,
    )
    .expect("advisory-only runner flake must not block when every required job passes");
    assert!(gh.rerun_requests.is_empty());
    assert!(terminal.allows_advisory_workflow_conclusion(".github/workflows/ci.yml"));
    assert_eq!(
        terminal.advisory_warnings()[".github/workflows/ci.yml"].len(),
        1
    );
    assert_eq!(
        terminal.advisory_warnings()[".github/workflows/ci.yml"][0].job_name,
        "Optional Smoke (macos-latest)"
    );
    assert!(terminal.advisory_warnings()[".github/workflows/ci.yml"][0].unacquired_runner);

    // 2. Negative control: listing a REQUIRED job in advisory_github_jobs MUST NOT downgrade it!
    let mut forged_attempts = BTreeMap::new();
    forged_attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![job_json(
                2001,
                1,
                "Lint (fmt)",
                "failure",
                json!(1000210001),
                json!("GitHub Actions 1000210001"),
                &["ubuntu-latest"],
                json!([{"name": "Run fmt", "number": 1, "status": "completed", "conclusion": "failure"}]),
            )],
        },
    );
    let mut overlap_plan = github_only_plan();
    overlap_plan.required_github_jobs.insert(
        ".github/workflows/ci.yml".into(),
        BTreeSet::from(["Lint (fmt)".into()]),
    );
    overlap_plan.advisory_github_jobs.insert(
        ".github/workflows/ci.yml".into(),
        BTreeSet::from(["Lint (fmt)".into()]),
    );
    let mut gh_req = CapacityRetryGh::new(forged_attempts);
    let err = wait_for_source_runs_with_retry_policy(
        &mut gh_req,
        &mut bk,
        &snapshot(),
        &overlap_plan,
        Duration::from_secs(1),
        fast_retry_policy(1),
        &mut HostedRunnerRetryLog::default(),
        &b,
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("Lint (fmt)"),
        "failed required check must remain blocking even if listed in advisory_github_jobs: {err}"
    );
    assert!(gh_req.rerun_requests.is_empty());

    // 3. Negative control: missing required job cannot be masked by an advisory failure.
    let mut missing_req_attempts = BTreeMap::new();
    missing_req_attempts.insert(
        1,
        AttemptScenario {
            status: "completed",
            conclusion: Some("failure"),
            jobs: vec![job_json(
                2002,
                1,
                "Optional Smoke (macos-latest)",
                "failure",
                json!(1000210002),
                json!("GitHub Actions 1000210002"),
                &["macos-latest"],
                json!([{"name": "Run smoke", "number": 1, "status": "completed", "conclusion": "failure"}]),
            )],
        },
    );
    let mut gh_missing = CapacityRetryGh::new(missing_req_attempts);
    assert!(
        wait_for_source_runs_with_retry_policy(
            &mut gh_missing,
            &mut bk,
            &snapshot(),
            &plan,
            Duration::from_secs(1),
            fast_retry_policy(1),
            &mut HostedRunnerRetryLog::default(),
            &b,
        )
        .is_err(),
        "absent required job must fail closed even when only advisory job failed"
    );
}

#[test]
fn poll_loop_renews_lease_heartbeat_inline_and_aborts_fail_closed_on_custody_change_2907() {
    struct ProgressGh {
        inner: Gh,
        remaining_running_polls: usize,
    }
    impl Runner for ProgressGh {
        fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
            let is_runs_poll = spec.arguments().iter().any(|arg| arg.contains("/runs?"));
            if is_runs_poll {
                if self.remaining_running_polls > 0 {
                    self.remaining_running_polls -= 1;
                    self.inner.running = true;
                } else {
                    self.inner.running = false;
                }
            }
            self.inner.execute(spec, budget)
        }
    }

    let c = Cancellation::default();
    let b = Budget::new(Duration::from_secs(30), 1024 * 1024, &c).unwrap();
    let mut plan = plan();
    plan.buildkite_pipelines.clear();
    plan.github_workflows = vec![".github/workflows/ci.yml".into()];

    // 1. Positive path: multi-poll wait invokes PollLeaseHeartbeat inline on the
    //    exact caller thread (INV-DAEMONLESS: zero background threads).
    let caller_thread = std::thread::current().id();
    let mut observed_threads = Vec::new();
    let mut gh = ProgressGh {
        inner: Gh::default(),
        remaining_running_polls: 2,
    };
    let mut bk = Bk::default();
    let mut retry_log = HostedRunnerRetryLog::default();
    let mut hb = PollLeaseHeartbeat::new(Duration::ZERO, || {
        observed_threads.push(std::thread::current().id());
        Ok(())
    });
    let terminal = wait_for_source_runs_with_retry_policy_and_heartbeat(
        &mut gh,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        HostedRunnerRetryPolicy::default(),
        &mut retry_log,
        Some(&mut hb),
        &b,
    )
    .expect("inline lease heartbeat during multi-poll wait must succeed");
    drop(hb);
    assert_eq!(
        terminal
            .github(".github/workflows/ci.yml")
            .unwrap()
            .run_id(),
        101
    );
    assert_eq!(
        observed_threads.len(),
        2,
        "heartbeat must fire once per non-terminal poll when interval=0"
    );
    assert!(
        observed_threads.iter().all(|tid| *tid == caller_thread),
        "INV-DAEMONLESS: every inline heartbeat must run on the caller's thread"
    );

    // 2. Bounded-interval pacing: fires on the first non-terminal poll, then
    //    skips redundant calls within the 300s interval.
    let mut paced_calls = 0usize;
    let mut gh_paced = ProgressGh {
        inner: Gh::default(),
        remaining_running_polls: 3,
    };
    let mut hb_paced = PollLeaseHeartbeat::new(PollLeaseHeartbeat::DEFAULT_INTERVAL, || {
        paced_calls += 1;
        Ok(())
    });
    wait_for_source_runs_with_retry_policy_and_heartbeat(
        &mut gh_paced,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        HostedRunnerRetryPolicy::default(),
        &mut HostedRunnerRetryLog::default(),
        Some(&mut hb_paced),
        &b,
    )
    .unwrap();
    drop(hb_paced);
    assert_eq!(
        paced_calls, 1,
        "bounded 300s interval must not spam lease renewals across rapid polls"
    );

    // 3. Adversarial fail-closed control: custody change aborts polling immediately.
    let mut gh_abort = ProgressGh {
        inner: Gh::default(),
        remaining_running_polls: 5,
    };
    let mut hb_abort = PollLeaseHeartbeat::new(Duration::ZERO, || {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "TASK_LIFECYCLE_CUSTODY_CHANGED: foreign actor claimed task",
        ))
    });
    let err = wait_for_source_runs_with_retry_policy_and_heartbeat(
        &mut gh_abort,
        &mut bk,
        &snapshot(),
        &plan,
        Duration::from_secs(1),
        HostedRunnerRetryPolicy::default(),
        &mut HostedRunnerRetryLog::default(),
        Some(&mut hb_abort),
        &b,
    )
    .expect_err("custody change during poll-loop heartbeat must fail closed immediately");
    assert!(
        err.to_string().contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
        "expected TASK_LIFECYCLE_CUSTODY_CHANGED, got: {err}"
    );
    assert_eq!(
        gh_abort.remaining_running_polls, 4,
        "poll loop must abort immediately on the first failed heartbeat without waiting for remaining polls"
    );
}
