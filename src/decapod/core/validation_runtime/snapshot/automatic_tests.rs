//! Controlled provider transports exercise the actual SnapshotHost orchestration.
//! Local Git capture and exact same-branch H/T/ref verification are real.
//! Metadata and custody bytes below are fixtures, never a live provider request or
//! a replacement for the independently complete source catalog/custody adapters.
use super::tests::{command, project};
use super::*;
use provider::{Budget, CommandSpec, OfficialCli, Program, ProviderRequest, Reply};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

const PIPELINE: &str = "01a0bcf1-5e16-44ae-8457-04495fae8ff5";
const JOB: &str = "33333333-3333-3333-3333-333333333333";
const STEP: &str = "44444444-4444-4444-4444-444444444444";

#[derive(Clone, Copy, Debug)]
enum GithubFault {
    MissingShard,
    SkippedJob,
    CancelledJob,
    SkippedUploadStep,
    MismatchedHeadRun,
    ArtifactReadFailure {
        kind: io::ErrorKind,
        remove_handoff: bool,
    },
    UnacquiredMacosRecoversOnAttempt(u32),
    UnacquiredMacosAlwaysCancelled,
    AcquiredMacosCancelled,
    MixedUnacquiredMacosAndLinuxFailure,
    RetiredDocsWorkflowDisabled,
    RequiredDocsSyncWorkflowDisabled,
}
#[derive(Clone, Copy, Debug)]
enum Scenario {
    Progress,
    BuildkiteTerminal(&'static str),
    MissingBuildkite,
    DeniedMetadata,
    CancelMetadata,
    GithubCarrier(GithubFault),
}
struct State {
    scenario: Scenario,
    cancel: Cancellation,
    source_head: String,
    source_tree: String,
    base: String,
    published: Option<(String, String)>,
    buildkite: Vec<String>,
    github_actions: bool,
    ci_attempt: u32,
    cycle: usize,
    calls: BTreeMap<String, usize>,
    events: Vec<String>,
}
impl State {
    fn record(&mut self, key: String) {
        *self.calls.entry(key.clone()).or_default() += 1;
        self.events.push(key);
    }
    fn count(&self, key: &str) -> usize {
        self.calls.get(key).copied().unwrap_or(0)
    }
    fn snapshot(&self) -> (&str, &str) {
        let (head, reference) = self
            .published
            .as_ref()
            .expect("publish precedes provider reads");
        (head, reference)
    }
    fn buildkite_status(&self) -> &'static str {
        match self.scenario {
            Scenario::Progress if self.cycle == 1 => "scheduled",
            Scenario::Progress if self.cycle == 2 => "running",
            Scenario::BuildkiteTerminal(state) => state,
            _ => "passed",
        }
    }
}

struct FixtureRunner {
    official: OfficialCli,
    root: PathBuf,
    state: Rc<RefCell<State>>,
}
impl Runner for FixtureRunner {
    fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> io::Result<Reply> {
        budget.remaining()?;
        if spec.program() == Program::GitLocal {
            return self.official.execute(spec, budget);
        }
        if spec.program() == Program::GitTransport
            && spec.arguments().iter().any(|arg| arg == "config")
        {
            // The provider is synthetic; inspect only its actual fixture config.
            return provider::fixture_config::execute(&mut self.official, spec, budget);
        }
        if spec.program() == Program::GitTransport {
            let mut state = self.state.borrow_mut();
            assert!(
                spec.arguments()
                    .iter()
                    .any(|arg| arg == "https://github.com/fixture/decapod.git")
            );
            let stdout = if spec.arguments().iter().any(|arg| arg == "push") {
                assert!(state.published.is_none(), "one snapshot submission only");
                let (head, reference) = spec.arguments().last().unwrap().split_once(':').unwrap();
                assert_eq!(reference, "refs/heads/work");
                assert_eq!(head, state.source_head);
                assert!(
                    spec.arguments()
                        .iter()
                        .all(|arg| !arg.starts_with("--force")
                            && arg != "--delete"
                            && arg != "reset"
                            && !arg.starts_with('+'))
                );
                assert_eq!(command(&self.root, &["rev-parse", "HEAD"]), head);
                assert_eq!(
                    command(&self.root, &["rev-parse", &format!("{head}^{{tree}}")]),
                    state.source_tree
                );
                state.published = Some((head.into(), reference.into()));
                state.record("publish".into());
                Vec::new()
            } else {
                assert!(spec.arguments().iter().any(|arg| arg == "ls-remote"));
                if spec.arguments().iter().any(|arg| arg == "--tags") {
                    state.record("remote-tags".into());
                    Vec::new()
                } else {
                    let reference = spec.arguments().last().unwrap();
                    if reference == "refs/heads/master" {
                        state.record("accepted-target".into());
                        format!("{}\t{reference}\n", state.base).into_bytes()
                    } else if let Some((head, published_ref)) = &state.published {
                        assert_eq!(reference, published_ref);
                        let stdout = format!("{head}\t{reference}\n").into_bytes();
                        state.record("snapshot-exact-readback".into());
                        stdout
                    } else {
                        assert_eq!(reference, "refs/heads/work");
                        Vec::new()
                    }
                }
            };
            return Ok(Reply {
                exit_code: 0,
                stdout,
            });
        }
        // Every provider call goes through the production typed authorization seal.
        if matches!(
            spec.provider_request(),
            Some(ProviderRequest::GithubRerunWorkflow(_))
        ) {
            let rerun = spec.authorize_github_workflow_rerun()?;
            assert!(
                self.state.borrow().github_actions,
                "Buildkite-only preflight must not trigger GitHub Actions reruns"
            );
            let mut state = self.state.borrow_mut();
            assert_eq!(rerun.run_id(), 1001, "only affected ci.yml run may rerun");
            assert_eq!(rerun.failed_attempt(), state.ci_attempt);
            state.record(format!(
                "github-rerun:{}:{}",
                rerun.run_id(),
                rerun.failed_attempt()
            ));
            state.ci_attempt += 1;
            return Ok(Reply {
                exit_code: 0,
                stdout: b"{}".to_vec(),
            });
        }
        spec.authorize_provider_read()?;
        match spec
            .provider_request()
            .expect("typed fixture provider request")
        {
            ProviderRequest::GithubGet { path } => {
                if !self.state.borrow().github_actions {
                    assert!(
                        !path.contains("/actions/"),
                        "Buildkite-only preflight must not read GitHub Actions execution APIs"
                    );
                }
                self.state
                    .borrow_mut()
                    .record(format!("github-read:{path}"));
                let body = self.github_get(path)?;
                Ok(Reply {
                    exit_code: 0,
                    stdout: serde_json::to_vec(&body).unwrap(),
                })
            }
            _ => panic!("unexpected fixture provider capability"),
        }
    }
}
impl FixtureRunner {
    fn github_get(&self, path: &str) -> io::Result<Value> {
        let endpoint = path.strip_prefix("repos/fixture/decapod/").unwrap();
        let mut state = self.state.borrow_mut();
        if state.github_actions && endpoint.starts_with("actions/") {
            let (snapshot, _) = state.snapshot();
            let snapshot = snapshot.to_string();
            let fault = match state.scenario {
                Scenario::GithubCarrier(f) => f,
                _ => unreachable!("github_actions scenario required"),
            };
            if let Some(wf) = endpoint.strip_prefix("actions/workflows/") {
                if let Some((wf_id, _query)) = wf.split_once("/runs?") {
                    let wf_id: u64 = wf_id.parse().unwrap();
                    let wf_path = match wf_id {
                        1 => ".github/workflows/ci.yml",
                        2 => ".github/workflows/constitution-sync.yml",
                        3 => ".github/workflows/decapod-validate.yml",
                        4 => ".github/workflows/docs.yml",
                        5 => ".github/workflows/docs_sync.yml",
                        _ => panic!("unknown workflow id {wf_id}"),
                    };
                    let head_sha = if matches!(fault, GithubFault::MismatchedHeadRun) {
                        "e".repeat(40)
                    } else {
                        snapshot
                    };
                    let attempt = if wf_id == 1 { state.ci_attempt } else { 1 };
                    let conclusion = if wf_id == 1 {
                        match fault {
                            GithubFault::UnacquiredMacosRecoversOnAttempt(pass_attempt)
                                if attempt < pass_attempt =>
                            {
                                "failure"
                            }
                            GithubFault::UnacquiredMacosAlwaysCancelled
                            | GithubFault::AcquiredMacosCancelled
                            | GithubFault::MixedUnacquiredMacosAndLinuxFailure => "failure",
                            _ => "success",
                        }
                    } else {
                        "success"
                    };
                    return Ok(json!({
                        "total_count": 1,
                        "workflow_runs": [{
                            "id": 1000 + wf_id,
                            "run_attempt": attempt,
                            "workflow_id": wf_id,
                            "path": wf_path,
                            "head_sha": head_sha,
                            "head_branch": "work",
                            "event": "push",
                            "status": "completed",
                            "conclusion": conclusion,
                            "repository": {"id": 100, "full_name": "fixture/decapod"},
                            "head_repository": {"id": 100, "full_name": "fixture/decapod"}
                        }]
                    }));
                }
                let (wf_id, wf_path) = match wf {
                    "ci.yml" => (1, ".github/workflows/ci.yml"),
                    "constitution-sync.yml" => (2, ".github/workflows/constitution-sync.yml"),
                    "decapod-validate.yml" => (3, ".github/workflows/decapod-validate.yml"),
                    "docs.yml" => (4, ".github/workflows/docs.yml"),
                    "docs_sync.yml" => (5, ".github/workflows/docs_sync.yml"),
                    _ => panic!("unknown workflow file {wf}"),
                };
                let workflow_state = match (fault, wf) {
                    (GithubFault::RetiredDocsWorkflowDisabled, "docs.yml") => "disabled_manually",
                    (GithubFault::RequiredDocsSyncWorkflowDisabled, "docs_sync.yml") => {
                        "disabled_manually"
                    }
                    _ => "active",
                };
                return Ok(json!({
                    "id": wf_id,
                    "path": wf_path,
                    "state": workflow_state,
                    "url": format!("https://api.github.com/repos/fixture/decapod/actions/workflows/{wf_id}")
                }));
            }
            if let Some(rest) = endpoint.strip_prefix("actions/runs/") {
                if let Some((run_id_str, after_attempts)) = rest.split_once("/attempts/")
                    && let Some((attempt_str, _)) = after_attempts.split_once("/jobs?")
                {
                    let run_id: u64 = run_id_str.parse().unwrap();
                    let attempt: u32 = attempt_str.parse().unwrap();
                    let wf_path = match run_id {
                        1001 => ".github/workflows/ci.yml",
                        1002 => ".github/workflows/constitution-sync.yml",
                        1003 => ".github/workflows/decapod-validate.yml",
                        1004 => ".github/workflows/docs.yml",
                        1005 => ".github/workflows/docs_sync.yml",
                        _ => panic!("unknown run_id {run_id}"),
                    };
                    let changed = vec!["src/decapod/lib.rs".to_string()];
                    let mut jobs = Vec::new();
                    let mut next_id = run_id * 100 + u64::from(attempt) * 1000;
                    let mut seen_names = BTreeSet::new();
                    let mut omitted = false;
                    for inst in source::inventory(&changed, false) {
                        let inst_wf = format!(".github/workflows/{}", inst.workflow);
                        if inst_wf != wf_path || !inst.applicable {
                            continue;
                        }
                        let name = super::source_import::job_name(&inst_wf, inst.job, inst.matrix)?;
                        if !seen_names.insert(name.clone()) {
                            continue;
                        }
                        if matches!(fault, GithubFault::MissingShard) && name == "Tests (core 1/3)"
                        {
                            omitted = true;
                            continue;
                        }
                        next_id += 1;
                        let mut job_conclusion = "success";
                        let mut upload_conclusion = "success";
                        let mut runner_id = json!(1000210000 + next_id);
                        let mut runner_name =
                            json!(format!("GitHub Actions {}", 1000210000 + next_id));
                        let mut labels = if name.contains("macos-latest") {
                            json!(["macos-latest"])
                        } else {
                            json!(["ubuntu-latest"])
                        };
                        let mut steps = json!([{
                            "name": source::custody::UPLOAD_STEP_NAME,
                            "number": 1,
                            "status": "completed",
                            "conclusion": upload_conclusion
                        }]);
                        if matches!(fault, GithubFault::SkippedJob) && name == "Lint (fmt)" {
                            job_conclusion = "skipped";
                        } else if matches!(fault, GithubFault::CancelledJob)
                            && name == "Commit Lint"
                        {
                            job_conclusion = "cancelled";
                        } else if matches!(fault, GithubFault::SkippedUploadStep)
                            && name == "Lint (fmt)"
                        {
                            upload_conclusion = "skipped";
                            steps = json!([{
                                "name": source::custody::UPLOAD_STEP_NAME,
                                "number": 1,
                                "status": "completed",
                                "conclusion": upload_conclusion
                            }]);
                        } else if wf_path == ".github/workflows/ci.yml"
                            && name == "Golden Vectors (macos-latest)"
                        {
                            match fault {
                                GithubFault::UnacquiredMacosRecoversOnAttempt(pass_attempt)
                                    if attempt < pass_attempt =>
                                {
                                    job_conclusion = "cancelled";
                                    runner_id = json!(0);
                                    runner_name = json!("");
                                    labels = json!(["macos-latest"]);
                                    steps = json!([]);
                                }
                                GithubFault::UnacquiredMacosAlwaysCancelled
                                | GithubFault::MixedUnacquiredMacosAndLinuxFailure => {
                                    job_conclusion = "cancelled";
                                    runner_id = json!(0);
                                    runner_name = json!("");
                                    labels = json!(["macos-latest"]);
                                    steps = json!([]);
                                }
                                GithubFault::AcquiredMacosCancelled => {
                                    job_conclusion = "cancelled";
                                    runner_id = json!(1000210147);
                                    runner_name = json!("GitHub Actions 1000210147");
                                    labels = json!(["macos-latest"]);
                                    steps = json!([{
                                        "name": "Run platform golden vectors checks",
                                        "number": 1,
                                        "status": "completed",
                                        "conclusion": "cancelled"
                                    }]);
                                }
                                _ => {}
                            }
                        } else if wf_path == ".github/workflows/ci.yml"
                            && matches!(fault, GithubFault::MixedUnacquiredMacosAndLinuxFailure)
                            && name == "Lint (clippy)"
                        {
                            job_conclusion = "failure";
                            steps = json!([{
                                "name": "Run clippy",
                                "number": 1,
                                "status": "completed",
                                "conclusion": "failure"
                            }]);
                        }
                        jobs.push(json!({
                            "id": next_id,
                            "run_id": run_id,
                            "run_attempt": attempt,
                            "head_sha": snapshot,
                            "name": name,
                            "status": "completed",
                            "conclusion": job_conclusion,
                            "runner_id": runner_id,
                            "runner_name": runner_name,
                            "labels": labels,
                            "created_at": "2026-12-16T22:29:46Z",
                            "started_at": "2026-12-16T22:29:46Z",
                            "completed_at": "2026-12-16T22:48:11Z",
                            "steps": steps,
                        }));
                    }
                    if matches!(fault, GithubFault::MissingShard)
                        && wf_path == ".github/workflows/ci.yml"
                    {
                        assert!(omitted, "MissingShard fixture must omit core 1/3 shard");
                    }
                    return Ok(json!({"total_count": jobs.len(), "jobs": jobs}));
                }
                if rest.contains("/artifacts?") {
                    if let GithubFault::ArtifactReadFailure {
                        kind,
                        remove_handoff,
                    } = fault
                    {
                        if remove_handoff {
                            let evidence_parent = self.root.parent().unwrap().join("external");
                            let directory = fs::read_dir(evidence_parent)
                                .unwrap()
                                .next()
                                .unwrap()
                                .unwrap()
                                .path();
                            fs::remove_file(directory.join("snapshot-handoff.json")).unwrap();
                        }
                        return Err(io::Error::new(kind, "fixture GitHub artifact read stopped"));
                    }
                    return Ok(json!({"total_count": 0, "artifacts": []}));
                }
                if let Ok(run_id) = rest.parse::<u64>() {
                    let wf_id = run_id.saturating_sub(1000);
                    let wf_path = match wf_id {
                        1 => ".github/workflows/ci.yml",
                        2 => ".github/workflows/constitution-sync.yml",
                        3 => ".github/workflows/decapod-validate.yml",
                        4 => ".github/workflows/docs.yml",
                        5 => ".github/workflows/docs_sync.yml",
                        _ => panic!("unknown run_id {run_id}"),
                    };
                    let head_sha = if matches!(fault, GithubFault::MismatchedHeadRun) {
                        "e".repeat(40)
                    } else {
                        snapshot
                    };
                    let attempt = if run_id == 1001 { state.ci_attempt } else { 1 };
                    return Ok(json!({
                        "id": run_id,
                        "run_attempt": attempt,
                        "workflow_id": wf_id,
                        "path": wf_path,
                        "head_sha": head_sha,
                        "head_branch": "work",
                        "event": "push",
                        "status": "completed",
                        "conclusion": "success",
                        "repository": {"id": 100, "full_name": "fixture/decapod"},
                        "head_repository": {"id": 100, "full_name": "fixture/decapod"}
                    }));
                }
            }
            panic!("unexpected fixture GitHub Actions endpoint: {endpoint}");
        }
        if let Some(head) = endpoint.strip_prefix("git/commits/") {
            let (snapshot, _) = state.snapshot();
            assert!([snapshot, state.source_head.as_str()].contains(&head));
            // The returned metadata is derived from the real locally created
            // current source object, not a synthetic transport commit.
            let raw = command(&self.root, &["cat-file", "commit", head]);
            let (headers, message) = raw.split_once("\n\n").unwrap();
            return Ok(json!({"sha":head,
                "tree":{"sha":headers.lines().find_map(|line| line.strip_prefix("tree ")).unwrap()},
                "parents":headers.lines().filter_map(|line| line.strip_prefix("parent ")).map(|sha|json!({"sha":sha})).collect::<Vec<_>>(),
                "message":message}));
        }
        if let Some(reference) = endpoint.strip_prefix("git/ref/") {
            let reference = format!("refs/{reference}");
            let (snapshot, transport_ref) = state.snapshot();
            let head = if reference == "refs/heads/master" {
                state.base.as_str()
            } else {
                assert_eq!(reference, transport_ref);
                snapshot
            };
            return Ok(json!({"ref":reference,"object":{"sha":head,"type":"commit"}}));
        }
        if endpoint.contains("/statuses?") {
            let (snapshot, _) = state.snapshot();
            assert!(endpoint.starts_with(&format!("commits/{snapshot}/statuses?")));
            state.record("buildkite-locators".into());
            if matches!(state.scenario, Scenario::DeniedMetadata) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "fixture locator read denied",
                ));
            }
            if matches!(state.scenario, Scenario::CancelMetadata) {
                state.cancel.cancel();
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "fixture cancellation",
                ));
            }
            return Ok(json!([]));
        }
        if endpoint.contains("/check-runs?") {
            let (snapshot, _) = state.snapshot();
            let checks: Vec<_> = state.buildkite.iter().enumerate().filter(|(i, _)|
                !matches!(state.scenario, Scenario::MissingBuildkite) || *i != 0
            ).map(|(i, _)| json!({"id":i + 1,"head_sha":snapshot,
                "details_url":format!("https://buildkite.com/decapodlabs/decapod/builds/{}", i + 1)})).collect();
            return Ok(json!({"total_count":checks.len(),"check_runs":checks}));
        }
        panic!("unexpected fixture GitHub endpoint: {endpoint}");
    }
}

struct FixtureBuildkite(Rc<RefCell<State>>);
impl provider::public_buildkite::PublicReader for FixtureBuildkite {
    fn get(
        &mut self,
        request: &provider::public_buildkite::PublicRequest,
        budget: &Budget<'_>,
    ) -> io::Result<Vec<u8>> {
        budget.remaining()?;
        use provider::public_buildkite::PublicReadKind;
        let seal = request.authorize_read()?;
        let parts: Vec<_> = request.url().split('/').map(str::to_owned).collect();
        let position = parts.iter().position(|s| s == "builds").unwrap();
        let number: usize = parts[position + 1]
            .trim_end_matches(".json")
            .parse()
            .unwrap();
        let mut state = self.0.borrow_mut();
        let workflow = state.buildkite[number - 1].clone();
        let base = format!("/decapodlabs/decapod/builds/{number}");
        let body = match seal.kind() {
            PublicReadKind::BuildEnvelope => {
                // Native envelopes advance independently of the cached GitHub
                // locator registry. Build 1 starts each complete metadata poll.
                if number == 1 {
                    state.cycle += 1;
                }
                let status = state.buildkite_status();
                state.record(format!("buildkite-state:{status}"));
                let (head, reference) = state.snapshot();
                json!({"id":format!("00000000-0000-0000-0000-{number:012}"),"number":number,"path":base,
                    "commit_id":head,"branch_name":reference.trim_start_matches("refs/heads/"),
                    "github_workflow_path":workflow,"github_webhook_event":"push","state":status,"blocked_state":null,
                    "account":{"slug":"decapodlabs"},"project":{"id":PIPELINE,"slug":"decapod","public":true,
                        "provider":{"id":"github","url":"https://github.com/fixture/decapod"}},
                    "statistics":{"jobs_count":1,"steps_count":1}})
            }
            PublicReadKind::FullSteps => {
                assert_eq!(
                    state.buildkite_status(),
                    "passed",
                    "custody must await terminal metadata"
                );
                state.record(format!("buildkite-steps:{workflow}"));
                json!([{"uuid":STEP,"key":"fixture-source","type":"command","command_script":null,
                    "uploaded_by_step_uuid":null,"statistics":{"retries_count":0,"jobs_count":1,
                        "step_children_count":0,"latest_job_id":JOB}}])
            }
            PublicReadKind::FullJobs => {
                state.record(format!("buildkite-jobs:{workflow}"));
                json!({"has_next_page":false,"has_previous_page":false,"records":[{
                    "id":JOB,"step_uuid":STEP,"step_key":"fixture-source","command":null,"matrix":null,
                    "parallel_group_index":null,"parallel_group_total":null,"build_number":number,
                    "base_path":format!("/organizations/decapodlabs/pipelines/decapod/builds/{number}/jobs/{JOB}"),
                    "type":"script","retried_at":null,"retried_in_job_uuid":null,"retry_pending":false,
                    "passed":true,"soft_failed":false,"stack_errored":false,"will_fail":false,"exit_status":0,"state":"finished"}]})
            }
            PublicReadKind::JobArtifacts => {
                state.record(format!("buildkite-artifacts:{workflow}"));
                json!([])
            }
            kind => panic!("unexpected fixture Buildkite body: {kind:?}"),
        };
        Ok(serde_json::to_vec(&body).unwrap())
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    options: Options,
    project: CurrentProject,
    state: Rc<RefCell<State>>,
    index: Vec<u8>,
    refs: String,
}
impl Fixture {
    fn new(scenario: Scenario, cancel: &Cancellation) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("source");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join(".decapod")).unwrap();
        let external = temp.path().join("external");
        fs::create_dir(&external).unwrap();
        command(&root, &["init", "-b", "work"]);
        command(&root, &["config", "user.name", "Automatic Runtime Fixture"]);
        command(&root, &["config", "user.email", "fixture@example.invalid"]);
        let github_actions = matches!(scenario, Scenario::GithubCarrier(_));
        fs::write(
            root.join(CONFIG),
            if github_actions {
                "[proof]\nvalidation_github_actions_preflights=true\n"
            } else {
                "[proof]\nvalidation_buildkite_preflights=true\n"
            },
        )
        .unwrap();
        fs::write(
            root.join(GOVERNANCE),
            "{\"schema_version\":\"1.0.0\",\"claims\":{},\"sections\":{\"plan\":{},\"trajectory\":{}}}\n",
        )
        .unwrap();
        fs::write(root.join("source"), "base").unwrap();
        command(&root, &["add", "."]);
        command(&root, &["commit", "-m", "base"]);
        let base = command(&root, &["rev-parse", "HEAD"]);
        command(&root, &["update-ref", "refs/remotes/origin/master", &base]);
        if github_actions {
            fs::create_dir_all(root.join("src/decapod")).unwrap();
            fs::write(root.join("src/decapod/lib.rs"), "// candidate\n").unwrap();
        } else {
            fs::write(root.join("source"), "candidate").unwrap();
        }
        command(&root, &["add", "."]);
        command(&root, &["commit", "-m", "candidate"]);
        let mut project = project(&root);
        if github_actions {
            project.configuration.validation_buildkite_preflights = false;
            project.configuration.validation_github_actions_preflights = true;
            project.facts.changed_paths = BTreeSet::from(["src/decapod/lib.rs".into()]);
            project.catalog = profile::required_source_catalog_for_provider(
                project.configuration.required_profile.as_ref(),
                &project.sources,
                &project.facts,
                None,
                evidence::Provider::GithubActions,
            )
            .unwrap();
        }
        let plan = source_import::source_run_plan(&project).unwrap();
        let buildkite = if github_actions {
            assert!(
                plan.buildkite_pipelines.is_empty(),
                "source preflight plan must be GitHub-Actions-only"
            );
            Vec::new()
        } else {
            assert!(
                plan.github_workflows.is_empty(),
                "source preflight plan must be Buildkite-only"
            );
            plan.buildkite_pipelines[0].workflows.clone()
        };
        let state = Rc::new(RefCell::new(State {
            scenario,
            cancel: cancel.clone(),
            source_head: command(&root, &["rev-parse", "HEAD"]),
            source_tree: command(&root, &["rev-parse", "HEAD^{tree}"]),
            base,
            published: None,
            buildkite,
            github_actions,
            ci_attempt: 1,
            cycle: 0,
            calls: BTreeMap::new(),
            events: vec![],
        }));
        let options = Options {
            root: root.canonicalize().unwrap(),
            git: PathBuf::from("/usr/bin/git").canonicalize().unwrap(),
            repository: "fixture/decapod".into(),
            base_branch: "master".into(),
            accepted_base_ref: "refs/remotes/origin/master".into(),
            evidence_parent: external,
            timeout: Duration::from_secs(30),
            max_input_bytes: 128 * 1024 * 1024,
            max_files: 10_000,
            max_output_bytes: 1024 * 1024,
            target: None,
        };
        Self {
            _temp: temp,
            options,
            project,
            state,
            index: fs::read(root.join(".git/index")).unwrap(),
            refs: command(
                &root,
                &["for-each-ref", "--format=%(refname) %(objectname)"],
            ),
        }
    }
    fn host(&self) -> SnapshotHost<'static, FixtureRunner> {
        let state = self.state.clone();
        let published_before = state.borrow().published.clone();
        let mut host = SnapshotHost::new(
            self.options.clone(),
            Repository::new("fixture", "decapod").unwrap(),
            FixtureRunner {
                official: OfficialCli::git_only(self.options.git.clone(), |_, _| Ok(())).unwrap(),
                root: self.options.root.clone(),
                state: self.state.clone(),
            },
            SnapshotMode::PublishAndCollect,
            None,
            None,
            move |_| {
                state
                    .borrow_mut()
                    .record("provider-prerequisites-required".into());
                Ok(ProjectPrerequisites::ProviderRequired)
            },
        )
        .unwrap();
        if !self.state.borrow().github_actions {
            host = host
                .with_public_buildkite_reader(
                    FixtureBuildkite(self.state.clone()),
                    ReviewedBuildkiteImporter::reviewed(),
                )
                .unwrap();
        }
        let cancel = self.state.borrow().cancel.clone();
        assert_eq!(
            host.project_check(&runtime_budget(&cancel, Duration::from_secs(30)))
                .unwrap(),
            ProjectPrerequisites::ProviderRequired,
        );
        assert_eq!(self.state.borrow().published, published_before);
        host
    }
    fn assert_source_preserved(&self) {
        assert_eq!(
            command(&self.options.root, &["rev-parse", "HEAD"]),
            self.state.borrow().source_head
        );
        assert_eq!(
            fs::read(self.options.root.join(".git/index")).unwrap(),
            self.index
        );
        assert_eq!(
            command(
                &self.options.root,
                &["for-each-ref", "--format=%(refname) %(objectname)"]
            ),
            self.refs
        );
        assert_eq!(command(&self.options.root, &["status", "--porcelain"]), "");
    }
    fn assert_no_custody(&self) {
        let state = self.state.borrow();
        assert_eq!(state.count("provider-prerequisites-required"), 1);
        assert_eq!(state.count("publish"), 1);
        assert!(state.count("snapshot-exact-readback") >= 1);
        assert!(
            state
                .events
                .iter()
                .all(|event| !event.starts_with("buildkite-steps:")
                    && !event.starts_with("buildkite-jobs:")
                    && !event.starts_with("buildkite-artifacts:"))
        );
    }
}
fn runtime_budget(cancel: &Cancellation, timeout: Duration) -> RuntimeBudget<'_> {
    RuntimeBudget {
        deadline: Instant::now() + timeout,
        cancel,
        max_output_bytes: 1024 * 1024,
        bytes_left: 128 * 1024 * 1024,
    }
}

#[test]
fn automatic_buildkite_publish_waits_for_terminal_then_collects_once_and_stays_not_ready() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(Scenario::Progress, &cancel);
    let mut host = fixture.host();
    let governance = fs::read(fixture.options.root.join(GOVERNANCE)).unwrap();
    // Exercise the real controller with provider-owned prerequisites. No local
    // project suite or receipt exists; queued/running/terminal metadata and
    // source custody still determine its outcome.
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("aggregate provider success without source custody is never readiness");
    assert!(
        blockers
            .iter()
            .any(|b| b.code == "BUILDKITE_SOURCE_CUSTODY_BLOCKED"),
        "unexpected blockers: {blockers:#?}; provider events: {:#?}",
        fixture.state.borrow().events
    );
    assert_eq!(
        fs::read(fixture.options.root.join(GOVERNANCE)).unwrap(),
        governance
    );
    assert!(host.verified_checks.is_empty());
    assert!(host.terminal_sources.is_some());
    assert!(host.prepared_snapshot.is_some());
    let state = fixture.state.borrow();
    assert_eq!(state.count("provider-prerequisites-required"), 1);
    assert_eq!(
        state.events.first().map(String::as_str),
        Some("provider-prerequisites-required")
    );
    assert_eq!(state.count("publish"), 1);
    assert!(state.count("snapshot-exact-readback") >= 1);
    let first_custody = state
        .events
        .iter()
        .position(|e| e.starts_with("buildkite-steps:"))
        .unwrap();
    for status in [
        "buildkite-state:scheduled",
        "buildkite-state:running",
        "buildkite-state:passed",
    ] {
        assert!(
            state.events[..first_custody]
                .iter()
                .any(|event| event == status),
            "missing pre-custody transition {status}"
        );
    }
    let scheduled = state
        .events
        .iter()
        .position(|event| event == "buildkite-state:scheduled")
        .unwrap();
    let running = state
        .events
        .iter()
        .position(|event| event == "buildkite-state:running")
        .unwrap();
    let passed = state
        .events
        .iter()
        .position(|event| event == "buildkite-state:passed")
        .unwrap();
    assert!(scheduled < running && running < passed && passed < first_custody);
    assert_eq!(
        state.events[..passed]
            .iter()
            .filter(|event| event.as_str() == "buildkite-locators")
            .count(),
        1,
        "native progress must not require repeated locator discovery"
    );
    // One collection plus its immutable inventory recheck. Pending metadata
    // polls must never fetch jobs, steps, artifacts or execution receipts.
    for workflow in &state.buildkite {
        assert_eq!(state.count(&format!("buildkite-steps:{workflow}")), 2);
        assert_eq!(state.count(&format!("buildkite-jobs:{workflow}")), 2);
        assert_eq!(state.count(&format!("buildkite-artifacts:{workflow}")), 1);
    }
    assert!(
        state
            .events
            .iter()
            .filter(|e| e.starts_with("github-read:"))
            .all(|e| !e.contains("/actions/"))
    );
    drop(state);
    let directory = host.evidence_directory().unwrap();
    assert!(directory.join("snapshot-handoff.json").is_file());
    assert!(directory.join("cleanup-instructions.txt").is_file());
    assert!(!fs::read_dir(directory).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("source-")
    }));
    fixture.assert_source_preserved();
}

#[test]
fn automatic_buildkite_native_green_without_actual_setup_never_supplies_candidate() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(Scenario::BuildkiteTerminal("passed"), &cancel);
    let candidate = fixture
        .project
        .catalog
        .obligations()
        .iter()
        .find(|obligation| obligation.kind == evidence::CheckKind::CandidateBuild)
        .expect("complete catalog retains actual candidate build");
    let setup = fixture
        .project
        .catalog
        .obligations()
        .iter()
        .find(|obligation| {
            obligation.kind == evidence::CheckKind::SourceCi
                && obligation.key.provider == evidence::Provider::Buildkite
                && obligation.key.profile.ends_with("/setup-bazel")
        })
        .expect("candidate source build remains a required actual Buildkite setup check");
    assert!(
        fixture
            .project
            .catalog
            .obligations()
            .iter()
            .all(
                |obligation| obligation.kind != evidence::CheckKind::SourceCi
                    || obligation.key.provider == evidence::Provider::Buildkite
            )
    );
    let mut host = fixture.host();
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(20)),
        )
        .err()
        .unwrap();
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker.check.as_ref() == Some(&candidate.key))
    );
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker.check.as_ref() == Some(&setup.key)
                && blocker.code == "BUILDKITE_SOURCE_CUSTODY_BLOCKED")
    );
    assert!(!host.verified_checks.contains_key(&candidate.key));
    assert!(!host.verified_checks.contains_key(&setup.key));
    assert!(host.verified_checks.is_empty());
    fixture.assert_source_preserved();
}

#[test]
fn automatic_buildkite_failure_or_cancellation_stops_before_custody() {
    for scenario in [
        Scenario::BuildkiteTerminal("failed"),
        Scenario::BuildkiteTerminal("canceled"),
    ] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(scenario, &cancel);
        let mut host = fixture.host();
        let error = host
            .stage(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(20)),
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("completed without success"),
            "{scenario:?}: {error}"
        );
        assert!(host.terminal_sources.is_none());
        assert!(host.verified_checks.is_empty());
        fixture.assert_no_custody();
        fixture.assert_source_preserved();
    }
}

#[test]
fn automatic_missing_buildkite_build_exhausts_shared_deadline_without_custody() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(Scenario::MissingBuildkite, &cancel);
    let mut host = fixture.host();
    let error = host
        .stage(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(10)),
        )
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(host.terminal_sources.is_none());
    fixture.assert_no_custody();
    fixture.assert_source_preserved();
}

#[test]
fn automatic_buildkite_locator_denial_and_local_cancellation_are_not_retried() {
    for (scenario, kind) in [
        (Scenario::DeniedMetadata, io::ErrorKind::PermissionDenied),
        (Scenario::CancelMetadata, io::ErrorKind::Interrupted),
    ] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(scenario, &cancel);
        let mut host = fixture.host();
        let error = host
            .stage(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(20)),
            )
            .unwrap_err();
        assert_eq!(error.kind(), kind);
        let state = fixture.state.borrow();
        assert_eq!(state.count("buildkite-locators"), 1);
        assert!(
            !state
                .events
                .iter()
                .any(|event| event.starts_with("buildkite-state:"))
        );
        drop(state);
        assert!(host.terminal_sources.is_none());
        fixture.assert_no_custody();
        fixture.assert_source_preserved();
    }
}

#[test]
fn repeated_validation_reuses_exact_workbranch_without_ref_or_commit_fanout() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(Scenario::BuildkiteTerminal("passed"), &cancel);
    let objects = command(&fixture.options.root, &["count-objects", "-v"]);
    let mut locators = Vec::new();
    for _ in 0..2 {
        let mut host = fixture.host();
        let blockers = host
            .select(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(30)),
            )
            .err()
            .expect("missing actual source custody remains non-ready");
        assert!(
            blockers
                .iter()
                .any(|b| b.code == "BUILDKITE_SOURCE_CUSTODY_BLOCKED")
        );
        assert!(host.verified_checks.is_empty());
        let path = host
            .evidence_directory()
            .unwrap()
            .join("snapshot-handoff.json");
        let record = read_handoff(&path).unwrap();
        assert_eq!(record["transport_head"], fixture.state.borrow().source_head);
        assert_eq!(record["request"]["source_ref"], "refs/heads/work");
        locators.push(path);
    }
    assert_ne!(locators[0], locators[1]);
    assert_eq!(
        fixture.state.borrow().count("publish"),
        1,
        "equal remote H is reused"
    );
    assert_eq!(
        fixture.state.borrow().published.as_ref().unwrap().1,
        "refs/heads/work"
    );
    assert_eq!(
        command(&fixture.options.root, &["count-objects", "-v"]),
        objects
    );
    fixture.assert_source_preserved();
}

#[test]
fn dirty_source_and_moved_accepted_base_never_publish() {
    for change in ["dirty", "base"] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(Scenario::BuildkiteTerminal("passed"), &cancel);
        let mut host = fixture.host();
        if change == "base" {
            fixture.state.borrow_mut().base = "f".repeat(40);
        } else {
            fs::write(fixture.options.root.join("source"), "changed material").unwrap();
        }
        assert!(
            host.select(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(30))
            )
            .is_err()
        );
        assert!(host.verified_checks.is_empty());
        assert_eq!(fixture.state.borrow().count("publish"), 0, "{change}");
    }
}

#[test]
fn automatic_github_actions_rejects_missing_shard_skipped_cancelled_and_skipped_upload() {
    for (fault, expected) in [
        (GithubFault::MissingShard, "missing"),
        (GithubFault::SkippedJob, "incomplete"),
        (GithubFault::CancelledJob, "cancelled"),
        (GithubFault::SkippedUploadStep, "upload_step"),
    ] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(Scenario::GithubCarrier(fault), &cancel);
        let mut host = fixture.host();
        let blockers = host
            .select(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(30)),
            )
            .err()
            .expect("faulty GitHub Actions carrier must never satisfy readiness");
        assert!(
            blockers
                .iter()
                .any(|b| b.code.starts_with("GITHUB_") || b.code.contains("CUSTODY")),
            "{fault:?}: blockers={blockers:?}; expected tag={expected}"
        );
        assert!(host.verified_checks.is_empty(), "{fault:?}");
        let state = fixture.state.borrow();
        let timing_path = host
            .evidence_directory()
            .unwrap()
            .join(GITHUB_STAGE_TIMING_FILE);
        let timing: Value = serde_json::from_slice(&fs::read(timing_path).unwrap()).unwrap();
        assert_eq!(timing["schema"], "decapod.github-stage-timing.v1");
        assert_eq!(timing["source_head"], state.source_head);
        assert_eq!(timing["accepted_base"], state.base);
        assert_eq!(timing["measurement_only"], true);
        for key in [
            "provider_terminal_wait_ms",
            "custody_collection_ms",
            "terminal_recheck_ms",
        ] {
            assert!(timing[key].as_u64().is_some(), "{key}: {timing}");
        }
        assert_eq!(state.count("publish"), 1, "{fault:?}");
        assert!(
            !state
                .events
                .iter()
                .any(|event| event.contains("buildkite") || event.contains("build_create")),
            "{fault:?}: GitHub carrier fixture must never touch Buildkite: {:?}",
            state.events
        );
        drop(state);
        fixture.assert_source_preserved();
    }
}

#[test]
fn automatic_github_actions_artifact_deadline_guides_exact_retained_handoff() {
    use io::ErrorKind::{Interrupted, InvalidData, PermissionDenied, TimedOut};

    for (kind, remove_handoff, should_resume) in [
        (TimedOut, false, true),
        (TimedOut, true, false),
        (PermissionDenied, false, false),
        (Interrupted, false, false),
        (InvalidData, false, false),
    ] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(
            Scenario::GithubCarrier(GithubFault::ArtifactReadFailure {
                kind,
                remove_handoff,
            }),
            &cancel,
        );
        let mut host = fixture.host();
        let blockers = host
            .select(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(30)),
            )
            .err()
            .expect("a stopped artifact read must block selection");
        assert_eq!(blockers[0].code, "SNAPSHOT_NOT_READY");
        assert!(
            blockers[0]
                .detail
                .contains("fixture GitHub artifact read stopped")
        );
        assert!(host.verified_checks.is_empty());

        let guidance = host.selection_failure_guidance();
        assert_eq!(guidance.is_some(), should_resume, "{kind:?}");
        if let Some(guidance) = guidance {
            assert_eq!(guidance.next_action, "resume_snapshot");
            assert!(guidance.instruction.contains("--snapshot-resume"));
            assert!(guidance.instruction.contains("--provider-artifacts"));
            let record = read_handoff(
                &host
                    .evidence_directory()
                    .unwrap()
                    .join("snapshot-handoff.json"),
            )
            .unwrap();
            let state = fixture.state.borrow();
            assert_eq!(record["transport_head"], state.source_head);
            assert_eq!(record["request"]["accepted_base"], state.base);
        }
        fixture.assert_source_preserved();
    }
}

#[test]
fn automatic_github_actions_rejects_mismatched_head_run_and_never_uses_buildkite() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(
        Scenario::GithubCarrier(GithubFault::MismatchedHeadRun),
        &cancel,
    );
    let mut host = fixture.host();
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("mismatched workflow run head_sha must never verify");
    assert!(
        blockers.iter().any(|b| b
            .detail
            .contains("does not bind snapshot/workflow/repository")),
        "blockers={blockers:?}"
    );
    assert!(host.selection_failure_guidance().is_none());
    let state = fixture.state.borrow();
    assert_eq!(state.count("publish"), 1, "blockers={blockers:?}");
    assert!(
        !state
            .events
            .iter()
            .any(|event| event.contains("buildkite") || event.contains("build_create")),
        "GitHub carrier fixture must never touch Buildkite: {:?}",
        state.events
    );
    assert!(host.verified_checks.is_empty());
    drop(state);
    fixture.assert_source_preserved();
}

#[test]
fn automatic_github_actions_retries_unacquired_macos_capacity_and_records_custody() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(
        Scenario::GithubCarrier(GithubFault::UnacquiredMacosRecoversOnAttempt(2)),
        &cancel,
    );
    let mut host =
        fixture
            .host()
            .with_hosted_runner_retry_policy(automatic::HostedRunnerRetryPolicy {
                max_retries: 3,
                initial_backoff: Duration::from_millis(1),
                max_backoff: Duration::from_millis(4),
            });
    // Fixture returns empty artifacts after terminal recovery, so custody_collection
    // runs on attempt 2 and reports missing uploaded archives — proving we passed
    // provider_terminal_wait ONLY after attempt 2 passed, and never admitted
    // unexecuted jobs as passed!
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("fixture has no uploaded zip archives so custody collection still gates readiness");
    assert!(
        blockers
            .iter()
            .all(|b| b.code != automatic::HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE),
        "recovered attempt must not emit capacity exhaustion: {blockers:?}"
    );
    assert!(
        blockers.iter().any(|b| b.detail.contains("attempt-2")),
        "custody collection must bind strictly to recovered attempt 2: {blockers:?}"
    );
    let state = fixture.state.borrow();
    assert_eq!(state.ci_attempt, 2);
    assert_eq!(state.count("github-rerun:1001:1"), 1);
    let timing_path = host
        .evidence_directory()
        .unwrap()
        .join(GITHUB_STAGE_TIMING_FILE);
    let timing: Value = serde_json::from_slice(&fs::read(timing_path).unwrap()).unwrap();
    assert_eq!(timing["hosted_runner_capacity_retries"], 1);
    let retries_path = host
        .evidence_directory()
        .unwrap()
        .join(GITHUB_RUNNER_CAPACITY_RETRIES_FILE);
    let retries: Value = serde_json::from_slice(&fs::read(retries_path).unwrap()).unwrap();
    assert_eq!(
        retries["schema"],
        "decapod.github-runner-capacity-retries.v1"
    );
    assert_eq!(retries["source_head"], state.source_head);
    assert_eq!(retries["accepted_base"], state.base);
    assert_eq!(retries["retries_triggered"], 1);
    assert_eq!(retries["exhausted"], false);
    assert_eq!(retries["attempts"][0]["failed_attempt"], 1);
    assert_eq!(retries["attempts"][0]["recovered_attempt"], 2);
    assert_eq!(
        retries["attempts"][0]["unacquired_jobs"][0]["job_name"],
        "Golden Vectors (macos-latest)"
    );
    assert_eq!(
        retries["attempts"][0]["unacquired_jobs"][0]["queued_duration_secs"],
        1105
    );
    drop(state);
    fixture.assert_source_preserved();
}

#[test]
fn automatic_github_actions_exhausted_macos_capacity_emits_typed_blocker_and_guidance() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(
        Scenario::GithubCarrier(GithubFault::UnacquiredMacosAlwaysCancelled),
        &cancel,
    );
    let mut host =
        fixture
            .host()
            .with_hosted_runner_retry_policy(automatic::HostedRunnerRetryPolicy {
                max_retries: 2,
                initial_backoff: Duration::from_millis(1),
                max_backoff: Duration::from_millis(4),
            });
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("exhausted hosted-runner capacity must fail closed");
    assert_eq!(blockers.len(), 1);
    assert_eq!(
        blockers[0].code,
        automatic::HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE
    );
    assert!(blockers[0].detail.contains("retries_used=2/2"));
    assert!(host.verified_checks.is_empty());
    let guidance = host
        .selection_failure_guidance()
        .expect("capacity exhaustion emits typed guidance");
    assert_eq!(
        guidance.next_action,
        "retry_after_hosted_runner_capacity_recovery"
    );
    let state = fixture.state.borrow();
    assert_eq!(state.ci_attempt, 3);
    assert_eq!(state.count("github-rerun:1001:1"), 1);
    assert_eq!(state.count("github-rerun:1001:2"), 1);
    assert_eq!(state.count("github-rerun:1001:3"), 0);
    let retries_path = host
        .evidence_directory()
        .unwrap()
        .join(GITHUB_RUNNER_CAPACITY_RETRIES_FILE);
    let retries: Value = serde_json::from_slice(&fs::read(retries_path).unwrap()).unwrap();
    assert_eq!(retries["retries_triggered"], 2);
    assert_eq!(retries["exhausted"], true);
    assert_eq!(retries["attempts"].as_array().unwrap().len(), 3);
    assert_eq!(retries["attempts"][2]["action"], "retries_exhausted");
    drop(state);
    fixture.assert_source_preserved();
}

#[test]
fn automatic_github_actions_never_retries_acquired_cancellation_or_mixed_failure() {
    for (fault, expected_job) in [
        (
            GithubFault::AcquiredMacosCancelled,
            "Golden Vectors (macos-latest)",
        ),
        (
            GithubFault::MixedUnacquiredMacosAndLinuxFailure,
            "Lint (clippy)",
        ),
    ] {
        let cancel = Cancellation::default();
        let fixture = Fixture::new(Scenario::GithubCarrier(fault), &cancel);
        let mut host =
            fixture
                .host()
                .with_hosted_runner_retry_policy(automatic::HostedRunnerRetryPolicy {
                    max_retries: 3,
                    initial_backoff: Duration::from_millis(1),
                    max_backoff: Duration::from_millis(4),
                });
        let blockers = host
            .select(
                &fixture.project,
                &runtime_budget(&cancel, Duration::from_secs(30)),
            )
            .err()
            .expect("acquired cancellation and mixed failure must fail closed");
        assert_eq!(blockers[0].code, "SNAPSHOT_NOT_READY", "{fault:?}");
        assert!(
            blockers[0].detail.contains(expected_job),
            "{fault:?}: {:?}",
            blockers[0]
        );
        assert!(host.selection_failure_guidance().is_none(), "{fault:?}");
        assert!(host.verified_checks.is_empty(), "{fault:?}");
        let state = fixture.state.borrow();
        assert_eq!(state.ci_attempt, 1, "{fault:?}: must never issue rerun");
        assert!(
            !state.events.iter().any(|e| e.starts_with("github-rerun:")),
            "{fault:?}: unexpected rerun event: {:?}",
            state.events
        );
        drop(state);
        fixture.assert_source_preserved();
    }
}

#[test]
fn retired_docs_workflow_disabled_does_not_block_readiness_when_docs_build_runs_in_docs_sync() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(
        Scenario::GithubCarrier(GithubFault::RetiredDocsWorkflowDisabled),
        &cancel,
    );
    let mut host = fixture.host();
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("synthetic fixture omits custody archives after completing provider discovery");
    assert!(
        !blockers.iter().any(|b| b.code == "SNAPSHOT_NOT_READY"),
        "retired docs.yml being disabled_manually must not trigger SNAPSHOT_NOT_READY: {:?}",
        blockers
    );
    assert!(
        blockers.iter().any(|b| {
            b.check.as_ref().is_some_and(|k| {
                k.workflow == ".github/workflows/docs_sync.yml" && k.job == "build"
            })
        }),
        "docs-build must be required from active docs_sync.yml: {:?}",
        blockers
    );
    assert!(
        !blockers.iter().any(|b| {
            b.check
                .as_ref()
                .is_some_and(|k| k.workflow == ".github/workflows/docs.yml")
                || b.detail.contains("docs.yml")
        }),
        "retired docs.yml must never be required or block readiness: {:?}",
        blockers
    );
    fixture.assert_source_preserved();
}

#[test]
fn unexpectedly_disabled_required_workflow_fails_closed_and_names_affected_workflow() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new(
        Scenario::GithubCarrier(GithubFault::RequiredDocsSyncWorkflowDisabled),
        &cancel,
    );
    let mut host = fixture.host();
    let blockers = host
        .select(
            &fixture.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("unexpectedly disabled required workflow must fail closed");
    assert_eq!(blockers[0].code, "SNAPSHOT_NOT_READY");
    assert!(
        blockers[0]
            .detail
            .contains(".github/workflows/docs_sync.yml"),
        "diagnostic must name the affected workflow: {:?}",
        blockers[0]
    );
    assert!(
        blockers[0].detail.contains("disabled_manually"),
        "diagnostic must include the inactive workflow state: {:?}",
        blockers[0]
    );
    assert!(host.verified_checks.is_empty());
    fixture.assert_source_preserved();
}

#[test]
fn snapshot_host_inline_poll_heartbeat_renews_same_thread_and_surfaces_custody_changed_blocker_2907()
 {
    let cancel = Cancellation::default();
    let caller_thread = std::thread::current().id();

    // 1. Positive path: SnapshotHost invokes PollLeaseHeartbeat inline on the
    //    caller's thread while polling multi-cycle Scenario::Progress remote CI.
    let fixture = Fixture::new(Scenario::Progress, &cancel);
    let observed_threads = Rc::new(RefCell::new(Vec::new()));
    let observed_clone = observed_threads.clone();
    let mut host = fixture
        .host()
        .with_poll_lease_heartbeat(automatic::PollLeaseHeartbeat::new(
            Duration::ZERO,
            move || {
                observed_clone
                    .borrow_mut()
                    .push(std::thread::current().id());
                Ok(())
            },
        ));
    let _ = host.select(
        &fixture.project,
        &runtime_budget(&cancel, Duration::from_secs(30)),
    );
    assert!(
        host.terminal_sources.is_some(),
        "Scenario::Progress must reach terminal state when inline heartbeat succeeds"
    );
    let threads = observed_threads.borrow();
    assert!(
        threads.len() >= 2,
        "expected inline heartbeat on scheduled and running polls, got {}",
        threads.len()
    );
    assert!(
        threads.iter().all(|tid| *tid == caller_thread),
        "INV-DAEMONLESS: SnapshotHost poll heartbeat must execute strictly on the caller thread"
    );
    fixture.assert_source_preserved();

    // 2. Fail-closed path: custody change aborts provider_terminal_wait early
    //    and surfaces exact TASK_LIFECYCLE_CUSTODY_CHANGED blocker code.
    let fixture_abort = Fixture::new(Scenario::Progress, &cancel);
    let mut host_abort =
        fixture_abort
            .host()
            .with_poll_lease_heartbeat(automatic::PollLeaseHeartbeat::new(Duration::ZERO, || {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "TASK_LIFECYCLE_CUSTODY_CHANGED: lease released by operator",
                ))
            }));
    let blockers = host_abort
        .select(
            &fixture_abort.project,
            &runtime_budget(&cancel, Duration::from_secs(30)),
        )
        .err()
        .expect("custody change during poll must block SnapshotHost readiness");
    assert_eq!(blockers[0].code, "TASK_LIFECYCLE_CUSTODY_CHANGED");
    assert!(
        blockers[0].detail.contains("lease released by operator"),
        "blocker detail must preserve custody diagnostic: {:?}",
        blockers[0]
    );
    assert!(
        host_abort.terminal_sources.is_none(),
        "SnapshotHost must abort polling before reaching terminal state on custody change"
    );
    fixture_abort.assert_source_preserved();
}
