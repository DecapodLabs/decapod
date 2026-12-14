use super::*;
use serde_json::json;
const BUILD: &str = "11111111-1111-1111-1111-111111111111";
const PIPE: &str = "22222222-2222-2222-2222-222222222222";
const IMPORTER: &str = "33333333-3333-3333-3333-333333333333";
const JOB: &str = "44444444-4444-4444-4444-444444444444";
const ISTEP: &str = "55555555-5555-5555-5555-555555555555";
const STEP: &str = "66666666-6666-6666-6666-666666666666";
const AID: &str = "77777777-7777-7777-7777-777777777777";
const PID: &str = "88888888-8888-8888-8888-888888888888";
const EID: &str = "99999999-9999-9999-9999-999999999999";
struct Mock {
    responses: BTreeMap<String, Vec<u8>>,
    calls: usize,
}
impl PublicReader for Mock {
    fn get(&mut self, r: &PublicRequest, _: &Budget<'_>) -> Result<Vec<u8>> {
        self.calls += 1;
        self.responses
            .get(&r.path)
            .cloned()
            .ok_or_else(|| invalid("unexpected route"))
    }
}
fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}
fn build() -> PublicBuild {
    PublicBuild::new("org", "pipe", 7).unwrap()
}
fn expected() -> InventoryExpectation {
    InventoryExpectation {
        repository: Repository::new("owner", "repo").unwrap(),
        pipeline_id: PIPE.into(),
        commit: "a".repeat(40),
        branch: "work".into(),
        workflow_path: ".github/workflows/ci.yml".into(),
        event: "push".into(),
    }
}

#[test]
fn complete_inventory_uses_one_fresh_ordered_batch_through_collection_reader() {
    struct Batched {
        inner: Mock,
        batches: Vec<Vec<PublicReadKind>>,
    }
    impl PublicReader for Batched {
        fn get(&mut self, _: &PublicRequest, _: &Budget<'_>) -> Result<Vec<u8>> {
            panic!("inventory must forward the fresh metadata batch")
        }
        fn get_many(
            &mut self,
            requests: &[PublicRequest],
            budget: &Budget<'_>,
        ) -> Result<Vec<Vec<u8>>> {
            self.batches.push(
                requests
                    .iter()
                    .map(|request| request.authorize_read().unwrap().kind())
                    .collect(),
            );
            requests
                .iter()
                .map(|request| self.inner.get(request, budget))
                .collect()
        }
    }
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut raw = Batched {
        inner: fixture("success"),
        batches: Vec::new(),
    };
    let mut reader = CollectionReader::new(&mut raw);
    let inventory = collect_inventory(&mut reader, build(), &expected(), &budget).unwrap();
    recheck_inventory(&mut reader, &inventory, &expected(), &budget).unwrap();
    assert_eq!(reader.measurements()["public_get_requests"], 6);
    assert_eq!(reader.measurements()["cache_entries"], 0);
    drop(reader);
    assert_eq!(
        raw.batches,
        vec![
            vec![
                PublicReadKind::BuildEnvelope,
                PublicReadKind::FullSteps,
                PublicReadKind::FullJobs
            ];
            2
        ]
    );
}

#[test]
fn inventory_rejects_partial_reordered_malformed_and_oversized_batches() {
    struct Broken {
        inner: Mock,
        mode: u8,
        calls: usize,
    }
    impl PublicReader for Broken {
        fn get(&mut self, _: &PublicRequest, _: &Budget<'_>) -> Result<Vec<u8>> {
            panic!("invalid batch must not fall back to individual reads")
        }
        fn get_many(
            &mut self,
            requests: &[PublicRequest],
            budget: &Budget<'_>,
        ) -> Result<Vec<Vec<u8>>> {
            self.calls += 1;
            let mut bodies = requests
                .iter()
                .map(|request| self.inner.get(request, budget))
                .collect::<Result<Vec<_>>>()?;
            match self.mode {
                0 => {
                    bodies.pop();
                }
                1 => bodies.swap(0, 1),
                2 => bodies[1] = b"not JSON".to_vec(),
                3 => bodies[2] = vec![0; budget.max_bytes + 1],
                _ => unreachable!(),
            }
            Ok(bodies)
        }
    }
    for mode in 0..4 {
        let cancel = Cancellation::default();
        let budget = budget(&cancel);
        let mut reader = Broken {
            inner: fixture("success"),
            mode,
            calls: 0,
        };
        assert!(collect_inventory(&mut reader, build(), &expected(), &budget).is_err());
        assert_eq!(reader.calls, 1);
    }
}
fn recipe_expected() -> RecipeExpectation {
    RecipeExpectation {
        workflow_path: ".github/workflows/ci.yml".into(),
        workflow_digest: hash(b"source"),
        logical_job: "test".into(),
        compiler_version: "0.102.3".into(),
        compiler_digest: hash(b"compiler"),
        runtime_digest: hash(b"runtime"),
        matrix: Default::default(),
        job_index: 0,
        job_total: 1,
    }
}
// v0.102.3 Site/Job/Step shape follows the upstream shell.plans.golden.json;
// this fixture is structural test data, not independent proof of compilation.
fn program_site(source: &str, field: &str) -> Value {
    json!({"source":source,"location":{"file":"./.github/workflows/ci.yml","field":field}})
}
fn program_fixture() -> Value {
    json!({"version":2,"job":{
        "condition":program_site("", "job.if"),
        "continue_on_error":{},
        "defaults":{"shell":program_site("", "job.defaults.run.shell"),"working_directory":program_site("", "job.defaults.run.working-directory")},
        "services":{},
        "steps":[{
            "id":"verify","kind":"run","source":{"file":"./.github/workflows/ci.yml","field":"job.steps[0]"},
            "condition":program_site("", "job.steps[0].if"),"continue_on_error":{},"timeout_minutes":{},
            "name":program_site("Run source check", "job.steps[0].name"),
            "run":{"command":program_site("source-ci-profile run-ci --check test", "job.steps[0].run"),"shell":program_site("bash", "job.steps[0].shell"),"working_directory":program_site("", "job.steps[0].working-directory")}
        }]
    }})
}
fn fixture(result: &str) -> Mock {
    fixture_for_job(result, "test")
}
fn fixture_for_job(result: &str, logical_job: &str) -> Mock {
    let b = build();
    let e = expected();
    let envelope = json!({"id":BUILD,"number":7,"path":b.base(),"commit_id":e.commit,"branch_name":"work","github_workflow_path":e.workflow_path,"github_webhook_event":"push","blocked_state":null,"state":"passed","account":{"slug":"org"},"project":{"id":PIPE,"slug":"pipe","public":true,"provider":{"id":"github","url":"https://github.com/owner/repo"}},"statistics":{"jobs_count":2,"steps_count":2}});
    let mut steps = vec![];
    let mut jobs = vec![];
    for (id, step, key, producer) in [
        (IMPORTER, ISTEP, None, None),
        (JOB, STEP, Some("gha-test"), Some(ISTEP)),
    ] {
        steps.push(json!({"uuid":step,"key":key,"type":"command","command_script":null,"uploaded_by_step_uuid":producer,"statistics":{"retries_count":0,"jobs_count":1,"step_children_count":0,"latest_job_id":id}}));
        jobs.push(json!({"id":id,"step_uuid":step,"step_key":key,"command":null,"matrix":null,"parallel_group_index":null,"parallel_group_total":null,"build_number":7,"base_path":b.job_base(id).unwrap(),"type":"script","retried_at":null,"retried_in_job_uuid":null,"retry_pending":false,"passed":true,"soft_failed":false,"stack_errored":false,"will_fail":false,"exit_status":0,"state":"finished"}));
    }
    let event = b"event bytes";
    let plan = bytes(
        &json!({"schema":"https://buildkite.com/schemas/buildkite-gha/job-plan-v2.schema.json","workflow":{"path":"./.github/workflows/ci.yml","digest":hash(b"source"),"logical_job_id":logical_job},"compiler":{"version":"0.102.3","distribution_digest":hash(b"compiler")},"runtime":{"distribution_digest":hash(b"runtime")},"target":{"step_key":"gha-test"},"strategy":{"job-index":0,"job-total":1},"event":{"provider":"github","name":"push","sha":"a".repeat(40),"repository":"owner/repo","payload_digest":hash(event),"payload_artifact":true},"program":program_fixture()}),
    );
    let pd = hash(&plan);
    let manifest = bytes(
        &json!({"schema":"buildkite-gha/result-manifest/v2","plan_digest":pd,"producer":{"build_id":BUILD,"job_id":JOB,"step_key":"gha-test"},"result":result,"outputs":[],"artifacts":[]}),
    );
    let mut responses = BTreeMap::from([
        (format!("{}.json", b.base()), bytes(&envelope)),
        (format!("{}/data/steps", b.base()), bytes(&json!(steps))),
        (
            format!(
                "{}/data/jobs?include_retried_jobs=true&paginate=false",
                b.base()
            ),
            bytes(&json!({"records":jobs,"has_next_page":false,"has_previous_page":false})),
        ),
    ]);
    let mut listings: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (job, aid, path, data) in [
        (
            JOB,
            AID,
            format!("buildkite-gha/v1/results/gha-test/{}.json", &pd[7..]),
            manifest,
        ),
        (
            IMPORTER,
            PID,
            format!(".buildkite-gha/plans/{}.json", &pd[7..]),
            plan,
        ),
        (
            IMPORTER,
            EID,
            format!(".buildkite-gha/events/{}.json", &hash(event)[7..]),
            event.to_vec(),
        ),
    ] {
        let url = format!("{}/artifacts/{aid}", b.job_base(job).unwrap());
        listings.entry(job.into()).or_default().push(json!({"id":aid,"state":"finished","path":path,"url":url,"self_hosted":false,"sha256sum":&hash(&data)[7..]}));
        responses.insert(url, data);
    }
    for (job, rows) in listings {
        responses.insert(
            format!("{}/artifacts", b.job_base(&job).unwrap()),
            bytes(&json!(rows)),
        );
    }
    Mock {
        responses,
        calls: 0,
    }
}
fn mutate(mock: &mut Mock, path: String, change: impl FnOnce(&mut Value)) {
    let mut v = json(&mock.responses[&path]).unwrap();
    change(&mut v);
    mock.responses.insert(path, bytes(&v));
}
// Rebind every synthetic provider hash and content-addressed manifest path.
// Negative tests using this helper fail policy/shape rather than stale hashes.
fn reseal_plan(mock: &mut Mock, change: impl FnOnce(&mut Value)) {
    let b = build();
    let plan_url = format!("{}/artifacts/{PID}", b.job_base(IMPORTER).unwrap());
    mutate(mock, plan_url.clone(), change);
    let plan_digest = hash(&mock.responses[&plan_url]);
    mutate(
        mock,
        format!("{}/artifacts", b.job_base(IMPORTER).unwrap()),
        |rows| {
            let row = rows
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["id"] == PID)
                .unwrap();
            row["path"] = format!(".buildkite-gha/plans/{}.json", &plan_digest[7..]).into();
            row["sha256sum"] = plan_digest[7..].into();
        },
    );
    reseal_result(mock, |manifest| {
        manifest["plan_digest"] = plan_digest.into()
    });
}
fn reseal_result(mock: &mut Mock, change: impl FnOnce(&mut Value)) {
    let b = build();
    let url = format!("{}/artifacts/{AID}", b.job_base(JOB).unwrap());
    mutate(mock, url.clone(), change);
    let data = &mock.responses[&url];
    let result_digest = hash(data);
    let result = json(data).unwrap();
    let plan_digest = result["plan_digest"].as_str().unwrap();
    mutate(
        mock,
        format!("{}/artifacts", b.job_base(JOB).unwrap()),
        |rows| {
            rows[0]["path"] = format!(
                "buildkite-gha/v1/results/gha-test/{}.json",
                &plan_digest[7..]
            )
            .into();
            rows[0]["sha256sum"] = result_digest[7..].into();
        },
    );
}
fn budget(c: &Cancellation) -> Budget<'_> {
    Budget::new(Duration::from_secs(2), 1024 * 1024, c).unwrap()
}
#[test]
fn imported_program_rejects_empty_malformed_and_unknown_shapes_after_full_resealing() {
    for mode in 0..12 {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut mock = fixture("success");
        reseal_plan(&mut mock, |plan| {
            let program = &mut plan["program"];
            match mode {
                0 => *program = Value::Null,
                1 => *program = json!({"version":2,"job":{"steps":[]}}),
                2 => program["job"]["steps"] = json!([]),
                3 => program["job"]["steps"] = json!({}),
                4 => program["version"] = 3.into(),
                5 => program["job"]["steps"][0]["kind"] = "unreviewed".into(),
                6 => program["job"]["steps"][0]["run"]["command"]["source"] = "".into(),
                7 => program["job"]["env"] = json!({"PATH":"/candidate"}),
                8 => program["job"]["steps"][0]["condition"] = true.into(),
                9 => {
                    program["job"]["steps"][0]["continue_on_error"] = json!({"literal":true,"expression":program_site("${{ true }}", "job.steps[0].continue-on-error")})
                }
                10 => program["job"]["steps"][0]["post"] = json!({"run":"unreviewed"}),
                _ => {
                    program["job"].as_object_mut().unwrap().remove("defaults");
                }
            }
        });
        let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
        let error = collect_recipe(&mut mock, &inventory, JOB, &recipe_expected(), &b).unwrap_err();
        assert!(
            !error.to_string().contains("hash"),
            "must reach shape admission: {error}"
        );
    }
}
#[test]
fn imported_program_accepts_complete_composite_and_native_action_shapes() {
    let mut plan = json!({"program":program_fixture()});
    let native = "a-1111111111111111";
    let local = "a-2222222222222222";
    let empty = program_site("", "runs.pre-if");
    plan["actions"] = json!([
        {"id":native,"source":"github","repository":"actions/checkout","requested_ref":"v4","commit":"a".repeat(40),"source_digest":hash(b"native-source"),"executable_paths":[]},
        {"id":local,"source":"workspace","path":".github/actions/source-ci-profile","source_digest":hash(b"local-source"),"children":{"actions/checkout@v4":{"lock":native}}}
    ]);
    plan["program"]["job"]["steps"][0]
        .as_object_mut()
        .unwrap()
        .remove("run");
    plan["program"]["job"]["steps"][0]["kind"] = "uses".into();
    plan["program"]["job"]["steps"][0]["invocation"] = json!({"uses":program_site("./.github/actions/source-ci-profile", "job.steps[0].uses"),"lock":local});
    plan["program"]["actions"] = json!({local:{"runtime":"composite","pre_if":empty,"post_if":empty,"steps":[{
        "name":empty,"shell":empty,"working_directory":empty,"condition":empty,
        "invocation":{"uses":program_site("actions/checkout@v4", "runs.steps[0].uses"),"lock":native}
    }]}});
    program::verify(&plan).unwrap();
    for mode in 0..5 {
        let mut altered = plan.clone();
        match mode {
            0 => {
                altered["program"]["actions"]
                    .as_object_mut()
                    .unwrap()
                    .remove(local);
            }
            1 => {
                altered["actions"][1]["children"]["actions/checkout@v4"]["lock"] =
                    "a-3333333333333333".into()
            }
            2 => altered["program"]["actions"][local]["steps"] = json!([]),
            3 => altered["actions"][0]["commit"] = "main".into(),
            _ => altered["program"]["actions"][local]["post_if"] = false.into(),
        }
        assert!(program::verify(&altered).is_err(), "mode {mode}");
    }
}
#[test]
fn imported_recipe_requires_independent_root_importer_custody() {
    for mode in 0..3 {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut mock = fixture("success");
        mutate(
            &mut mock,
            format!("{}/data/steps", build().base()),
            |steps| match mode {
                0 => steps[1]["uploaded_by_step_uuid"] = STEP.into(),
                1 => steps[0]["uploaded_by_step_uuid"] = STEP.into(),
                _ => steps[1]["uploaded_by_step_uuid"] = AID.into(),
            },
        );
        let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
        assert!(
            collect_recipe(&mut mock, &inventory, JOB, &recipe_expected(), &b).is_err(),
            "mode {mode}"
        );
    }
}
#[test]
fn native_job_cannot_supply_the_importers_plan_artifact() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut mock = fixture("success");
    let root = format!("{}/artifacts", build().job_base(IMPORTER).unwrap());
    let rows = json(&mock.responses[&root]).unwrap();
    let mut plan = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == PID)
        .unwrap()
        .clone();
    let original_url = plan["url"].as_str().unwrap().to_owned();
    let replacement_url = format!("{}/artifacts/{PID}", build().job_base(JOB).unwrap());
    plan["url"] = replacement_url.clone().into();
    mock.responses
        .insert(replacement_url, mock.responses[&original_url].clone());
    mutate(&mut mock, root, |rows| {
        rows.as_array_mut().unwrap().retain(|row| row["id"] != PID)
    });
    mutate(
        &mut mock,
        format!("{}/artifacts", build().job_base(JOB).unwrap()),
        |rows| rows.as_array_mut().unwrap().push(plan),
    );
    let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
    assert!(
        collect_recipe(&mut mock, &inventory, JOB, &recipe_expected(), &b)
            .unwrap_err()
            .to_string()
            .contains("artifact missing")
    );
}
#[test]
fn resealed_importer_identity_and_required_matrix_substitutions_reject() {
    for mode in 0..9 {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut mock = fixture("success");
        reseal_plan(&mut mock, |plan| match mode {
            0 => plan["workflow"]["digest"] = hash(b"changed carrier").into(),
            1 => plan["compiler"]["distribution_digest"] = hash(b"other compiler").into(),
            2 => plan["runtime"]["distribution_digest"] = hash(b"other runtime").into(),
            3 => plan["event"]["sha"] = "b".repeat(40).into(),
            4 => plan["workflow"]["logical_job_id"] = "other-job".into(),
            5 => plan["strategy"]["job-total"] = 2.into(),
            6 => plan["matrix"] = json!({"shard":"missing-required-row"}),
            7 => plan["event"]["payload_digest"] = hash(b"other event").into(),
            _ => plan["target"]["step_key"] = "gha-other".into(),
        });
        let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
        assert!(
            collect_recipe(&mut mock, &inventory, JOB, &recipe_expected(), &b).is_err(),
            "mode {mode}"
        );
    }
    for key in ["build_id", "job_id", "step_key"] {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut mock = fixture("success");
        reseal_result(&mut mock, |manifest| {
            manifest["producer"][key] = "substituted".into()
        });
        let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
        assert!(
            collect_recipe(&mut mock, &inventory, JOB, &recipe_expected(), &b)
                .unwrap_err()
                .to_string()
                .contains("producer mismatch")
        );
    }
}
#[test]
fn required_matrix_cannot_disappear_from_a_resealed_plan() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut mock = fixture("success");
    let mut expected_recipe = recipe_expected();
    expected_recipe
        .matrix
        .insert("shard".into(), "required".into());
    reseal_plan(&mut mock, |plan| {
        plan["matrix"] = json!({"shard":"required"})
    });
    let inventory = collect_inventory(&mut mock, build(), &expected(), &b).unwrap();
    collect_recipe(&mut mock, &inventory, JOB, &expected_recipe, &b).unwrap();
    reseal_plan(&mut mock, |plan| {
        plan.as_object_mut().unwrap().remove("matrix");
    });
    assert!(
        collect_recipe(&mut mock, &inventory, JOB, &expected_recipe, &b)
            .unwrap_err()
            .to_string()
            .contains("matrix mismatch")
    );
}
#[test]
fn complete_native_exit_zero_does_not_override_logical_skip() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("skipped");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    assert!(i.all_native_scripts_passed());
    let r = collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b).unwrap();
    assert_eq!(r.logical_result(), "skipped");
}
#[test]
fn actual_failure_manifest_stays_failure() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("failure");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    assert_eq!(
        collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b)
            .unwrap()
            .logical_result(),
        "failure"
    );
}
#[test]
fn incomplete_pagination_is_not_complete() {
    let c = Cancellation::default();
    let mut m = fixture("success");
    mutate(
        &mut m,
        format!(
            "{}/data/jobs?include_retried_jobs=true&paginate=false",
            build().base()
        ),
        |v| v["has_next_page"] = true.into(),
    );
    assert!(collect_inventory(&mut m, build(), &expected(), &budget(&c)).is_err());
}
#[test]
fn missing_fields_have_no_rest_defaults() {
    let c = Cancellation::default();
    let mut m = fixture("success");
    mutate(
        &mut m,
        format!(
            "{}/data/jobs?include_retried_jobs=true&paginate=false",
            build().base()
        ),
        |v| {
            v["records"][0]
                .as_object_mut()
                .unwrap()
                .remove("soft_failed");
        },
    );
    assert!(collect_inventory(&mut m, build(), &expected(), &budget(&c)).is_err());
}
#[test]
fn retries_and_duplicate_jobs_reject() {
    for duplicate in [true, false] {
        let c = Cancellation::default();
        let mut m = fixture("success");
        mutate(
            &mut m,
            format!(
                "{}/data/jobs?include_retried_jobs=true&paginate=false",
                build().base()
            ),
            |v| {
                if duplicate {
                    v["records"][1] = v["records"][0].clone()
                } else {
                    v["records"][0]["retry_pending"] = true.into()
                }
            },
        );
        assert!(collect_inventory(&mut m, build(), &expected(), &budget(&c)).is_err());
    }
}
#[test]
fn filtered_steps_cannot_close_inventory() {
    let c = Cancellation::default();
    let mut m = fixture("success");
    mutate(&mut m, format!("{}/data/steps", build().base()), |v| {
        v.as_array_mut().unwrap().pop();
    });
    assert!(collect_inventory(&mut m, build(), &expected(), &budget(&c)).is_err());
}
#[test]
fn artifact_destination_cannot_redirect_to_arbitrary_url() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    mutate(
        &mut m,
        format!("{}/artifacts", build().job_base(JOB).unwrap()),
        |v| v[0]["url"] = "https://example.invalid/collect".into(),
    );
    assert!(collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b).is_err());
}
#[test]
fn modified_artifact_bytes_fail_provider_hash() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    m.responses.insert(
        format!("{}/artifacts/{AID}", build().job_base(JOB).unwrap()),
        b"{}".to_vec(),
    );
    assert!(collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b).is_err());
}
#[test]
fn independent_workflow_runtime_matrix_must_match() {
    for n in 0..5 {
        let c = Cancellation::default();
        let b = budget(&c);
        let mut m = fixture("success");
        let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
        let mut e = recipe_expected();
        match n {
            0 => e.workflow_digest = hash(b"different"),
            1 => e.runtime_digest = hash(b"different"),
            2 => e.compiler_digest = hash(b"different compiler"),
            3 => e.compiler_version = "0.102.2".into(),
            _ => {
                e.matrix.insert("shard".into(), "unexpected".into());
            }
        }
        assert!(collect_recipe(&mut m, &i, JOB, &e, &b).is_err());
    }
}
#[test]
fn distinct_compiler_and_platform_runtime_are_independently_pinned() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    let mut expected = recipe_expected();
    assert_ne!(expected.compiler_digest, expected.runtime_digest);
    collect_recipe(&mut m, &i, JOB, &expected, &b).unwrap();
    expected.compiler_digest = expected.runtime_digest.clone();
    assert!(
        collect_recipe(&mut m, &i, JOB, &expected, &b)
            .unwrap_err()
            .to_string()
            .contains("compiler digest mismatch")
    );
}
#[test]
fn changed_inventory_rejects_final_readback() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    mutate(&mut m, format!("{}.json", build().base()), |v| {
        v["state"] = "failed".into()
    });
    assert!(recheck_inventory(&mut m, &i, &expected(), &b).is_err());
}
#[test]
fn precancellation_never_calls_transport() {
    let c = Cancellation::default();
    c.cancel();
    let mut m = fixture("success");
    assert!(collect_inventory(&mut m, build(), &expected(), &budget(&c)).is_err());
    assert_eq!(m.calls, 0);
}
#[test]
fn malicious_locators_rejected() {
    assert!(PublicBuild::new("org/../else", "p", 1).is_err());
    assert!(PublicBuild::new("org", "p", 0).is_err());
    assert!(build().job_base("../anything").is_err());
}
#[test]
fn presentation_metadata_does_not_invalidate_execution_identity() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    mutate(
        &mut m,
        format!(
            "{}/data/jobs?include_retried_jobs=true&paginate=false",
            build().base()
        ),
        |v| v["records"][0]["hosted_concurrency"] = json!({"running_jobs_count":17}),
    );
    recheck_inventory(&mut m, &i, &expected(), &b).unwrap();
}
#[test]
fn log_is_measured_for_exact_inventory_job_without_step_inference() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    m.responses.insert(
        format!("{}/download.txt", build().job_base(JOB).unwrap()),
        b"--- potentially skipped label\n".to_vec(),
    );
    let log = collect_log(&mut m, &i, JOB, &b).unwrap();
    assert_eq!(log.digest(), hash(log.bytes()));
    assert_eq!(log.job_id(), JOB);
    assert!(collect_log(&mut m, &i, AID, &b).is_err());
}
#[test]
fn sealed_authorizer_rejects_post_like_queries_and_wrong_redirects() {
    for (path, redirect) in [
        ("/org/pipe/builds/7/data/jobs?state=passed", false),
        ("/org/pipe/builds/7.json", true),
        ("//evil.invalid/org/pipe/builds/7.json", false),
        ("/org/pipe/builds/7/cancel", false),
    ] {
        assert!(
            PublicRequest {
                path: path.into(),
                artifact_redirect: redirect,
                log_redirect: None,
            }
            .authorize_read()
            .is_err()
        );
    }
    let seal = PublicRequest {
        path: format!("{}/artifacts/{AID}", build().job_base(JOB).unwrap()),
        artifact_redirect: true,
        log_redirect: None,
    }
    .authorize_read()
    .unwrap();
    assert_eq!(seal.method(), "GET");
    assert_eq!(seal.kind(), PublicReadKind::ArtifactContent);
    assert_eq!(seal.max_https_redirects(), 3);
}
#[test]
fn redirects_are_validated_before_following_and_bound_to_exact_producer() {
    let request = PublicRequest {
        path: format!("{}/artifacts/{AID}", build().job_base(JOB).unwrap()),
        artifact_redirect: true,
        log_redirect: None,
    };
    let valid = format!(
        "https://s3.amazonaws.com/buildkiteartifacts.com/{BUILD}/{PIPE}/{ISTEP}/{JOB}/.buildkite-gha/plans/file.json?opaque=signature"
    );
    let current = valid.replace(
        "https://s3.amazonaws.com/buildkiteartifacts.com/",
        "https://buildkiteartifacts.com/",
    );
    for valid in [valid.clone(), current] {
        validate_storage_redirect(&request, &valid).unwrap();
        for bad in [
            valid.replace("https://", "http://"),
            valid.replace("https://", "https://name@"),
            valid.replace("https://", "https://evil.invalid/"),
            valid.replace("buildkiteartifacts.com/", "buildkiteartifacts.com:444/"),
            valid.replace(
                "buildkiteartifacts.com/",
                "buildkiteartifacts.com.evil.invalid/",
            ),
            valid.replace("buildkiteartifacts.com/", "another-bucket/"),
            valid.replace(JOB, IMPORTER),
            valid.replace(PIPE, "not-a-uuid"),
            valid.replace("file.json", "../file.json"),
            valid.replace("file.json", "%2e%2e/file.json"),
            valid.replace("file.json", "%2f/file.json"),
            format!("{valid}#fragment"),
        ] {
            assert!(validate_storage_redirect(&request, &bad).is_err(), "{bad}");
        }
    }
    assert!(
        validate_storage_redirect(
            &request,
            &valid.replace("s3.amazonaws.com/", "s3.amazonaws.com:444/")
        )
        .is_err()
    );
    assert!(validate_storage_redirect(&request, "https://buildkiteartifacts.com/").is_err());
}
#[test]
fn http_parser_rejects_ambiguous_locations_and_keeps_raw_body() {
    assert!(http_response(b"HTTP/1.1 302 Found\r\nLocation: a\r\nlocation: b\r\n\r\n").is_err());
    let (status, location, body) =
        http_response(b"HTTP/2 200\r\nContent-Type: application/octet-stream\r\n\r\n\x00binary\n")
            .unwrap();
    assert_eq!(status, 200);
    assert!(location.is_none());
    assert_eq!(body, b"\x00binary\n");
}

/// Live compatibility diagnostic through the production reader, never imported
/// into a validation receipt. The immutable producer/result hash comes from the
/// public provider artifact inventory, independently of this implementation.
#[cfg(unix)]
#[test]
#[ignore = "requires public Buildkite access; old provider artifact may expire"]
fn live_documented_artifact_host_retains_exact_content_and_producer_binding() {
    let route = "/organizations/decapodlabs/pipelines/decapod/builds/2442/jobs/01a16158-4cb1-428e-b73b-208b827a59d7/artifacts/01a1615b-1291-4514-9704-da711d502fe0";
    let request = PublicRequest {
        path: route.into(),
        artifact_redirect: true,
        log_redirect: None,
    };
    let curl = std::path::Path::new("/usr/bin/curl")
        .canonicalize()
        .unwrap();
    let mut reader = CurlPublicReader::new(curl, move |request, _| {
        ensure(
            request.path == route,
            "live diagnostic escaped its fixed artifact",
        )
    })
    .unwrap();
    let cancel = Cancellation::default();
    let budget = Budget::new(Duration::from_secs(60), 16 * 1024, &cancel).unwrap();
    let bytes = read_request(&mut reader, &request, &budget).unwrap();
    assert_eq!(
        hash(&bytes),
        "sha256:08739aaaba96db1f10136d6cc2c8d73d9b7cb180740785f6704e67c5763c1edf"
    );
    assert_eq!(bytes.len(), 952);
    assert_eq!(json(&bytes).unwrap()["result"], "success");
}
#[test]
fn imported_source_archive_is_bound_to_manifest_site_digest_and_real_job() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let z = super::super::artifact_archive::tests::zip(
        "fmt/preparation/preparation.json",
        b"{}",
        0x8000,
    );
    let result_path = format!("{}/artifacts/{AID}", build().job_base(JOB).unwrap());
    mutate(
        &mut m,
        result_path.clone(),
        |v| v["artifacts"] = json!([{"name":"source-proof","id":"opaque","path":"buildkite-gha/v1/artifacts/content.zip","digest":hash(&z),"size":z.len(),"file_count":1}]),
    );
    let result_sha = hash(&m.responses[&result_path]);
    let zip_id = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let zip_url = format!("{}/artifacts/{zip_id}", build().job_base(JOB).unwrap());
    mutate(
        &mut m,
        format!("{}/artifacts", build().job_base(JOB).unwrap()),
        |v| {
            v[0]["sha256sum"] = result_sha[7..].into();
            v.as_array_mut().unwrap().push(json!({"id":zip_id,"state":"finished","path":"buildkite-gha/v1/artifacts/content.zip","url":zip_url,"self_hosted":false,"sha256sum":&hash(&z)[7..]}));
        },
    );
    m.responses.insert(zip_url, z);
    let inventory = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    let recipe = collect_recipe(&mut m, &inventory, JOB, &recipe_expected(), &b).unwrap();
    let files = collect_named_archive(&mut m, &inventory, &recipe, "source-proof", &b).unwrap();
    assert_eq!(
        files.file("fmt/preparation/preparation.json").unwrap(),
        b"{}"
    );
}
#[test]
fn native_exit_zero_importer_skip_never_yields_source_execution_bundle() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("skipped");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    let r = collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b).unwrap();
    assert!(collect_named_archive(&mut m, &i, &r, "source-proof", &b).is_err());
}
#[test]
fn located_recipe_reuses_authenticated_plan_and_requires_independent_match() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    assert!(locate_recipe(&mut m, &i, IMPORTER, &b).unwrap().is_none());
    let l = locate_recipe(&mut m, &i, JOB, &b).unwrap().unwrap();
    assert_eq!(l.producer_job_id(), JOB);
    assert_eq!(l.logical_job(), "test");
    assert_eq!((l.job_index(), l.job_total()), (0, 1));
    assert!(l.matrix().is_empty());
    let before = m.calls;
    let r = collect_located_recipe(&mut m, &i, l, &recipe_expected(), &b).unwrap();
    assert_eq!(m.calls - before, 2);
    assert_eq!(r.logical_result(), "success");
    let l = locate_recipe(&mut m, &i, JOB, &b).unwrap().unwrap();
    let mut wrong = recipe_expected();
    wrong.logical_job = "unrelated".into();
    assert!(collect_located_recipe(&mut m, &i, l, &wrong, &b).is_err());
}
#[test]
fn missing_importer_result_is_only_a_locator_absence() {
    let c = Cancellation::default();
    let b = budget(&c);
    let mut m = fixture("success");
    let i = collect_inventory(&mut m, build(), &expected(), &b).unwrap();
    m.responses.insert(
        format!("{}/artifacts", build().job_base(JOB).unwrap()),
        b"[]".to_vec(),
    );
    assert!(locate_recipe(&mut m, &i, JOB, &b).unwrap().is_none());
    assert!(collect_recipe(&mut m, &i, JOB, &recipe_expected(), &b).is_err());
}

/// Synthetic provider test double only. Exercise the real inventory/recipe
/// verifier so source tests cannot mint an imported recipe from receipt JSON.
pub(crate) fn synthetic_source_recipe() -> ImportedRecipe {
    synthetic_source_recipe_for_job("test")
}
pub(crate) fn synthetic_source_recipe_for_job(job: &str) -> ImportedRecipe {
    let mut reader = fixture_for_job("success", job);
    let cancel = Cancellation::default();
    let budget = Budget::new(Duration::from_secs(3), 1024 * 1024, &cancel).unwrap();
    let inventory = collect_inventory(&mut reader, build(), &expected(), &budget).unwrap();
    let mut expected_recipe = recipe_expected();
    expected_recipe.logical_job = job.into();
    collect_recipe(&mut reader, &inventory, JOB, &expected_recipe, &budget).unwrap()
}

#[cfg(unix)]
fn timeout_curl_fixture(body: &str) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("curl-fixture");
    super::super::write_curl_fixture(
        &path,
        &format!(
            "#!/bin/sh\ncounter=\"${{0}}.count\"\nn=0\nif test -f \"$counter\"; then read -r n <\"$counter\"; fi\nn=$((n + 1))\nprintf '%s\\n' \"$n\" >\"$counter\"\n{body}\n"
        ),
    );
    (temp, path)
}

#[cfg(unix)]
fn timeout_request() -> PublicRequest {
    PublicRequest {
        path: "/org/pipe/builds/7.json".into(),
        artifact_redirect: false,
        log_redirect: None,
    }
}

#[cfg(unix)]
fn timeout_attempts(path: &Path) -> usize {
    std::fs::read_to_string(format!("{}.count", path.display()))
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[cfg(unix)]
fn timeout_capture(termination: Termination, exit: i32, stdout: &[u8]) -> ProcessCapture {
    use std::os::unix::process::ExitStatusExt;
    ProcessCapture {
        output: std::process::Output {
            status: std::process::ExitStatus::from_raw(exit << 8),
            stdout: stdout.to_vec(),
            stderr: Vec::new(),
        },
        termination,
        duration: Duration::ZERO,
    }
}

#[cfg(unix)]
#[test]
fn timeout_read_retries_only_current_get_and_discards_partial_responses() {
    let mut attempts = 0;
    let mut delays = Vec::new();
    let mut retries = 0;
    let out = read_with_timeout_retries(
        PublicReadKind::BuildEnvelope,
        &timeout_request().url(),
        &mut retries,
        || {
            attempts += 1;
            Ok(if attempts < 3 {
                timeout_capture(Termination::Exited, 28, b"incomplete response")
            } else {
                timeout_capture(Termination::Exited, 0, b"HTTP/2 200\r\n\r\ncomplete")
            })
        },
        |delay| {
            delays.push(delay);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(http_response(&out.output.stdout).unwrap().2, b"complete");
    assert_eq!(attempts, 3);
    assert_eq!(retries, 2);
    assert_eq!(delays, [Duration::from_secs(1), Duration::from_secs(2)]);
}

#[cfg(unix)]
#[test]
fn timeout_read_exhaustion_is_nonzero_and_bounded() {
    let mut attempts = 0;
    let mut delays = Vec::new();
    let mut retries = 0;
    let error = read_with_timeout_retries(
        PublicReadKind::BuildEnvelope,
        &timeout_request().url(),
        &mut retries,
        || {
            attempts += 1;
            Ok(timeout_capture(Termination::Exited, 28, b""))
        },
        |delay| {
            delays.push(delay);
            Ok(())
        },
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("bounded_timeout_attempts=3"),
        "{error}"
    );
    assert!(error.to_string().contains("exit_code=28"), "{error}");
    assert_eq!(attempts, 3);
    assert_eq!(retries, 2);
    assert_eq!(delays, [Duration::from_secs(1), Duration::from_secs(2)]);
}

#[cfg(unix)]
#[test]
fn timeout_retry_stops_before_another_attempt_when_shared_wait_fails() {
    for kind in [io::ErrorKind::TimedOut, io::ErrorKind::Interrupted] {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let mut retries = 0;
        let error = read_with_timeout_retries(
            PublicReadKind::BuildEnvelope,
            &timeout_request().url(),
            &mut retries,
            || {
                attempts += 1;
                Ok(timeout_capture(Termination::Exited, 28, b"incomplete"))
            },
            |delay| {
                delays.push(delay);
                Err(io::Error::new(kind, "shared budget stopped"))
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        assert_eq!(attempts, 1);
        assert_eq!(delays, [Duration::from_secs(1)]);
    }
}

#[cfg(unix)]
#[test]
fn timeout_retry_keeps_process_timeout_bounded_and_other_terminations_final() {
    for (termination, expected_kind, expected_attempts) in [
        (Termination::TimedOut, io::ErrorKind::TimedOut, 3),
        (Termination::Cancelled, io::ErrorKind::Interrupted, 1),
        (Termination::OutputLimit, io::ErrorKind::InvalidData, 1),
    ] {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let mut retries = 0;
        let error = read_with_timeout_retries(
            PublicReadKind::BuildEnvelope,
            &timeout_request().url(),
            &mut retries,
            || {
                attempts += 1;
                Ok(timeout_capture(termination, 28, b""))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), expected_kind, "{error}");
        assert_eq!(attempts, expected_attempts);
        assert_eq!(delays.len(), expected_attempts - 1);
    }
}

#[cfg(unix)]
#[test]
fn timeout_read_never_retries_http_authorization_tls_or_malformed_failures() {
    for (body, expected) in [
        (
            "printf 'HTTP/2 401\\r\\n\\r\\n'; exit 22",
            "exit_code=22 http_status=401",
        ),
        (
            "printf 'HTTP/2 403\\r\\n\\r\\n'; exit 22",
            "exit_code=22 http_status=403",
        ),
        (
            "printf 'HTTP/2 429\\r\\nRetry-After: 60\\r\\n\\r\\n'; exit 22",
            "exit_code=22 http_status=429 retry_after_seconds=60",
        ),
        ("exit 60", "exit_code=60 http_status=unavailable"),
        (
            "printf 'invalid provider response'",
            "provider response lacks HTTP headers",
        ),
    ] {
        let (_temp, path) = timeout_curl_fixture(body);
        let mut reader = CurlPublicReader::new(path.clone(), |_, _| Ok(())).unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(10), 4096, &cancel).unwrap();
        let error = reader.get(&timeout_request(), &budget).unwrap_err();
        assert!(error.to_string().contains(expected), "{body}: {error}");
        assert_eq!(timeout_attempts(&path), 1, "{body}");
    }
}

#[cfg(unix)]
#[test]
fn timeout_retry_shares_deadline_and_respects_denied_authorization() {
    // Expiry before capture must start no process. Retry-wait deadline and
    // cancellation are covered deterministically above, without a 100ms race.
    let (_temp, path) = timeout_curl_fixture("exit 28");
    let mut reader = CurlPublicReader::new(path.clone(), |_, _| Ok(())).unwrap();
    let cancel = Cancellation::default();
    let budget = Budget {
        deadline: Instant::now(),
        cancel: &cancel,
        max_bytes: 4096,
        github_quota: Default::default(),
    };
    assert_eq!(
        reader.get(&timeout_request(), &budget).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert!(!Path::new(&format!("{}.count", path.display())).exists());
    let (_temp, path) = timeout_curl_fixture("exit 28");
    let mut reader = CurlPublicReader::new(path.clone(), |_, _| {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
    })
    .unwrap();
    let budget = Budget::new(Duration::from_secs(10), 4096, &cancel).unwrap();
    assert_eq!(
        reader.get(&timeout_request(), &budget).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(!Path::new(&format!("{}.count", path.display())).exists());
}

fn log_request() -> PublicRequest {
    PublicRequest {
        path: format!("{}/download.txt", build().job_base(JOB).unwrap()),
        artifact_redirect: false,
        log_redirect: Some(LogRedirectIdentity {
            pipeline: PIPE.into(),
            build: BUILD.into(),
            job: JOB.into(),
        }),
    }
}
fn log_location() -> String {
    format!(
        "https://buildkite-cloud.s3.amazonaws.com/logs-by-pipeline/{PIPE}/{BUILD}/{JOB}.log?opaque=synthetic-signature"
    )
}
#[test]
fn log_redirect_requires_all_verified_ids_and_exact_https_storage_path() {
    let mut request = log_request();
    let seal = request.authorize_read().unwrap();
    assert_eq!(seal.kind(), PublicReadKind::JobLog);
    assert_eq!(seal.max_https_redirects(), 1);
    let valid = log_location();
    validate_log_redirect(&request, &valid).unwrap();
    for bad in [
        valid.replace(PIPE, IMPORTER),
        valid.replace(BUILD, IMPORTER),
        valid.replace(JOB, IMPORTER),
        valid.replace("https://", "http://"),
        valid.replace("buildkite-cloud.s3.amazonaws.com", "evil.invalid"),
        valid.replace(".com/", ".com:443/"),
        valid.replace("https://", "https://name@"),
        valid.replace("logs-by-pipeline/", "logs-by-pipeline/extra/"),
        valid.replace(".log?", ".log/extra?"),
        valid.replace("logs-by-pipeline/", "logs-by-pipeline/%2e%2e/"),
        format!("{valid}#fragment"),
        format!("{valid}\n"),
    ] {
        assert!(validate_log_redirect(&request, &bad).is_err());
    }
    request.log_redirect.as_mut().unwrap().job = IMPORTER.into();
    assert!(request.authorize_read().is_err());
    request.log_redirect = None;
    assert!(request.authorize_read().is_err());
    let mut request = log_request();
    request.path = build().base() + ".json";
    assert!(request.authorize_read().is_err());
}
#[cfg(unix)]
#[test]
fn log_reader_follows_one_scoped_redirect_and_retains_raw_body() {
    let location = log_location();
    let initial = log_request().url();
    let (_temp, path) = timeout_curl_fixture(&format!(
        "for arg in \"$@\"; do actual=\"$arg\"; done\nif test \"$n\" = 1; then test \"$actual\" = '{initial}' || exit 9; printf 'HTTP/2 302\\r\\nLocation: {location}\\r\\n\\r\\n'; else test \"$actual\" = '{location}' || exit 10; printf 'HTTP/2 200\\r\\n\\r\\nraw log bytes\\n'; fi"
    ));
    let mut reader = CurlPublicReader::new(path.clone(), |r, _| {
        assert_eq!(r.authorize_read()?.kind(), PublicReadKind::JobLog);
        Ok(())
    })
    .unwrap();
    let cancel = Cancellation::default();
    let budget = Budget::new(Duration::from_secs(3), 4096, &cancel).unwrap();
    assert_eq!(
        read_request(&mut reader, &log_request(), &budget).unwrap(),
        b"raw log bytes\n"
    );
    assert_eq!(timeout_attempts(&path), 2);
}
#[cfg(unix)]
#[test]
fn log_reader_rejects_escape_second_hop_and_http_denial_without_retry() {
    let fixture_timeout = Duration::from_secs(30);
    for location in [
        log_location().replace(PIPE, IMPORTER),
        log_location().replace(BUILD, IMPORTER),
        log_location().replace(JOB, IMPORTER),
        log_location().replace("https://", "http://"),
        log_location().replace("buildkite-cloud.s3.amazonaws.com", "evil.invalid"),
    ] {
        let (_temp, path) = timeout_curl_fixture(&format!(
            "printf 'HTTP/2 302\\r\\nLocation: {location}\\r\\n\\r\\n'"
        ));
        let mut reader = CurlPublicReader::new(path.clone(), |_, _| Ok(())).unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(fixture_timeout, 4096, &cancel).unwrap();
        let error = reader.get(&log_request(), &budget).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
        assert_eq!(timeout_attempts(&path), 1);
    }
    let location = log_location();
    for second in [
        format!("printf 'HTTP/2 302\\r\\nLocation: {location}\\r\\n\\r\\n'"),
        "printf 'HTTP/2 403\\r\\n\\r\\n'; exit 22".into(),
    ] {
        let (_temp, path) = timeout_curl_fixture(&format!(
            "if test \"$n\" = 1; then printf 'HTTP/2 302\\r\\nLocation: {location}\\r\\n\\r\\n'; else {second}; fi"
        ));
        let mut reader = CurlPublicReader::new(path.clone(), |_, _| Ok(())).unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(fixture_timeout, 4096, &cancel).unwrap();
        let error = reader.get(&log_request(), &budget).unwrap_err();
        assert!(!error.to_string().contains("synthetic-signature"));
        assert_eq!(timeout_attempts(&path), 2);
    }
}

fn many_recipe_fixture(count: usize) -> Mock {
    let mut mock = fixture("success");
    let b = build();
    let steps_route = format!("{}/data/steps", b.base());
    let jobs_route = format!(
        "{}/data/jobs?include_retried_jobs=true&paginate=false",
        b.base()
    );
    let mut steps = json(&mock.responses[&steps_route]).unwrap();
    let mut jobs = json(&mock.responses[&jobs_route]).unwrap();
    let template_step = steps[1].clone();
    let template_job = jobs["records"][1].clone();
    steps.as_array_mut().unwrap().truncate(1);
    jobs["records"].as_array_mut().unwrap().truncate(1);
    let importer_route = format!("{}/artifacts", b.job_base(IMPORTER).unwrap());
    let mut importer_rows = json(&mock.responses[&importer_route]).unwrap();
    importer_rows
        .as_array_mut()
        .unwrap()
        .retain(|row| row["id"] == EID);
    let plan_template =
        json(&mock.responses[&format!("{}/artifacts/{PID}", b.job_base(IMPORTER).unwrap())])
            .unwrap();
    for index in 0..count {
        let suffix = index + 1;
        let job = format!("44444444-4444-4444-4444-{suffix:012x}");
        let step = format!("66666666-6666-6666-6666-{suffix:012x}");
        let result_id = format!("aaaaaaaa-aaaa-aaaa-aaaa-{suffix:012x}");
        let plan_id = format!("bbbbbbbb-bbbb-bbbb-bbbb-{suffix:012x}");
        let key = format!("gha-test-{index}");
        let mut step_row = template_step.clone();
        step_row["uuid"] = step.clone().into();
        step_row["key"] = key.clone().into();
        step_row["statistics"]["latest_job_id"] = job.clone().into();
        steps.as_array_mut().unwrap().push(step_row);
        let mut job_row = template_job.clone();
        job_row["id"] = job.clone().into();
        job_row["step_uuid"] = step.into();
        job_row["step_key"] = key.clone().into();
        job_row["base_path"] = b.job_base(&job).unwrap().into();
        jobs["records"].as_array_mut().unwrap().push(job_row);
        let mut plan = plan_template.clone();
        plan["target"]["step_key"] = key.clone().into();
        plan["strategy"]["job-index"] = index.into();
        plan["strategy"]["job-total"] = count.into();
        plan["matrix"] = json!({"partition": index});
        let plan = bytes(&plan);
        let plan_digest = hash(&plan);
        let manifest = bytes(&json!({
            "schema": "buildkite-gha/result-manifest/v2", "plan_digest": plan_digest,
            "producer": {"build_id": BUILD, "job_id": job, "step_key": key},
            "result": "success", "outputs": [], "artifacts": []
        }));
        let result_url = format!("{}/artifacts/{result_id}", b.job_base(&job).unwrap());
        let plan_url = format!("{}/artifacts/{plan_id}", b.job_base(IMPORTER).unwrap());
        mock.responses.insert(
            format!("{}/artifacts", b.job_base(&job).unwrap()),
            bytes(&json!([{
                "id": result_id, "state": "finished", "self_hosted": false,
                "path": format!("buildkite-gha/v1/results/{key}/{}.json", &plan_digest[7..]),
                "url": result_url, "sha256sum": &hash(&manifest)[7..]
            }])),
        );
        importer_rows.as_array_mut().unwrap().push(json!({
            "id": plan_id, "state": "finished", "self_hosted": false,
            "path": format!(".buildkite-gha/plans/{}.json", &plan_digest[7..]),
            "url": plan_url, "sha256sum": &plan_digest[7..]
        }));
        mock.responses.insert(result_url, manifest);
        mock.responses.insert(plan_url, plan);
    }
    mutate(&mut mock, format!("{}.json", b.base()), |envelope| {
        envelope["statistics"]["jobs_count"] = (count + 1).into();
        envelope["statistics"]["steps_count"] = (count + 1).into();
    });
    mock.responses.insert(steps_route, bytes(&steps));
    mock.responses.insert(jobs_route, bytes(&jobs));
    mock.responses.insert(importer_route, bytes(&importer_rows));
    mock
}

struct Counted {
    inner: Mock,
    routes: BTreeMap<String, usize>,
}
impl PublicReader for Counted {
    fn get(&mut self, request: &PublicRequest, budget: &Budget<'_>) -> Result<Vec<u8>> {
        *self.routes.entry(request.path.clone()).or_default() += 1;
        self.inner.get(request, budget)
    }
}
#[test]
fn staged_discovery_deduplicates_importer_event_and_exact_bytes_with_fresh_inventory_recheck() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut raw = Counted {
        inner: many_recipe_fixture(5),
        routes: BTreeMap::new(),
    };
    {
        let mut cached = CollectionReader::new(&mut raw);
        let inventory = collect_inventory(&mut cached, build(), &expected(), &budget).unwrap();
        let mut locators = Vec::new();
        cached
            .locate_recipes(&inventory, &budget, |locator| {
                locator.verify_compiler("0.102.3", &hash(b"compiler"))?;
                locator.verify_runtime(&hash(b"runtime"))?;
                locators.push(locator);
                Ok(())
            })
            .unwrap();
        assert_eq!(locators.len(), 5);
        for locator in locators {
            let mut expected = recipe_expected();
            expected.matrix = locator.matrix().clone();
            expected.job_index = locator.job_index();
            expected.job_total = locator.job_total();
            assert_eq!(
                collect_located_recipe(&mut cached, &inventory, locator, &expected, &budget)
                    .unwrap()
                    .logical_result(),
                "success"
            );
        }
        // 3 inventory + 5 job lists + 5 results + 1 importer list + 5 plans + 1 event.
        assert_eq!(cached.measurements()["public_get_requests"], 20);
        recheck_inventory(&mut cached, &inventory, &expected(), &budget).unwrap();
        assert_eq!(cached.measurements()["public_get_requests"], 23);
    }
    let b = build();
    assert_eq!(
        raw.routes[&format!("{}/artifacts", b.job_base(IMPORTER).unwrap())],
        1
    );
    assert_eq!(
        raw.routes[&format!("{}/artifacts/{EID}", b.job_base(IMPORTER).unwrap())],
        1
    );
    assert_eq!(raw.routes[&format!("{}.json", b.base())], 2);
    assert_eq!(raw.routes[&format!("{}/data/steps", b.base())], 2);
    assert_eq!(
        raw.routes[&format!(
            "{}/data/jobs?include_retried_jobs=true&paginate=false",
            b.base()
        )],
        2
    );
}
#[test]
fn unsupported_compiler_stops_before_the_next_recipe_batch() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut raw = Counted {
        inner: many_recipe_fixture(9),
        routes: BTreeMap::new(),
    };
    {
        let mut cached = CollectionReader::new(&mut raw);
        let inventory = collect_inventory(&mut cached, build(), &expected(), &budget).unwrap();
        let error = cached
            .locate_recipes(&inventory, &budget, |locator| {
                locator.verify_compiler("unsupported-review", &hash(b"compiler"))
            })
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("importer compiler version mismatch")
        );
        assert_eq!(cached.measurements()["public_get_requests"], 28);
    }
    let next_batch = "44444444-4444-4444-4444-000000000009";
    assert!(!raw.routes.contains_key(&format!(
        "{}/artifacts",
        build().job_base(next_batch).unwrap()
    )));
}
#[test]
fn cached_bytes_still_fail_digest_and_wrong_runtime_checks() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut raw = fixture("success");
    let plan_route = format!("{}/artifacts/{PID}", build().job_base(IMPORTER).unwrap());
    raw.responses.insert(plan_route, b"tampered plan".to_vec());
    let mut cached = CollectionReader::new(&mut raw);
    let inventory = collect_inventory(&mut cached, build(), &expected(), &budget).unwrap();
    assert!(
        cached
            .locate_recipes(&inventory, &budget, |_| Ok(()))
            .unwrap_err()
            .to_string()
            .contains("bytes differ from provider hash")
    );
    drop(cached);
    let mut raw = fixture("success");
    let mut cached = CollectionReader::new(&mut raw);
    let inventory = collect_inventory(&mut cached, build(), &expected(), &budget).unwrap();
    assert!(
        cached
            .locate_recipes(&inventory, &budget, |locator| {
                locator.verify_runtime(&hash(b"wrong platform runtime"))
            })
            .unwrap_err()
            .to_string()
            .contains("runtime platform digest mismatch")
    );
}
#[cfg(unix)]
#[test]
fn parallel_transport_authorizes_whole_batch_before_any_process() {
    let (_temp, path) = timeout_curl_fixture("printf 'HTTP/2 200\\r\\n\\r\\nbody'");
    let mut calls = 0;
    let mut reader = CurlPublicReader::new(path.clone(), move |_, _| {
        calls += 1;
        if calls == 2 {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        } else {
            Ok(())
        }
    })
    .unwrap();
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let requests = [timeout_request(), timeout_request()];
    assert_eq!(
        reader.get_many(&requests, &budget).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(!Path::new(&format!("{}.count", path.display())).exists());
}

fn custody_fixture() -> Mock {
    let mut mock = fixture("success");
    let zip = super::super::artifact_archive::tests::zip("proof/receipt.json", b"{}", 0x8000);
    let result_route = format!("{}/artifacts/{AID}", build().job_base(JOB).unwrap());
    let zip_id = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let zip_route = format!("{}/artifacts/{zip_id}", build().job_base(JOB).unwrap());
    mutate(&mut mock, result_route.clone(), |result| {
        result["artifacts"] = json!([{"name":"source-proof","id":"opaque","path":"buildkite-gha/v1/artifacts/content.zip","digest":hash(&zip),"size":zip.len(),"file_count":1}]);
    });
    let result_digest = hash(&mock.responses[&result_route]);
    mutate(
        &mut mock,
        format!("{}/artifacts", build().job_base(JOB).unwrap()),
        |rows| {
            rows[0]["sha256sum"] = result_digest[7..].into();
            rows.as_array_mut().unwrap().push(json!({"id":zip_id,"state":"finished","path":"buildkite-gha/v1/artifacts/content.zip","url":zip_route,"self_hosted":false,"sha256sum":&hash(&zip)[7..]}));
        },
    );
    mock.responses.insert(zip_route, zip);
    mock.responses.insert(
        format!("{}/download.txt", build().job_base(JOB).unwrap()),
        b"actual provider log".to_vec(),
    );
    mock
}
#[test]
fn custody_transport_batch_preserves_archive_log_identity_and_verification() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut reader = custody_fixture();
    let inventory = collect_inventory(&mut reader, build(), &expected(), &budget).unwrap();
    let recipe = collect_recipe(&mut reader, &inventory, JOB, &recipe_expected(), &budget).unwrap();
    let selected =
        prepare_custody(&mut reader, &inventory, &recipe, "source-proof", &budget).unwrap();
    let before = reader.calls;
    let collected = collect_custody(&mut reader, &[&selected], &budget)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(reader.calls - before, 2);
    let (files, log) = collected.into_verified(&budget).unwrap();
    assert_eq!(files.file("proof/receipt.json").unwrap(), b"{}");
    assert_eq!(log.job_id(), JOB);
    assert_eq!(log.bytes(), b"actual provider log");
    recheck_inventory(&mut reader, &inventory, &expected(), &budget).unwrap();
    assert_eq!(reader.calls - before, 5, "final recheck remains fresh");
}
#[test]
fn transported_custody_still_rejects_wrong_archive_bytes_and_empty_log() {
    for wrong_archive in [false, true] {
        let cancel = Cancellation::default();
        let budget = budget(&cancel);
        let mut reader = custody_fixture();
        let inventory = collect_inventory(&mut reader, build(), &expected(), &budget).unwrap();
        let recipe =
            collect_recipe(&mut reader, &inventory, JOB, &recipe_expected(), &budget).unwrap();
        let selected =
            prepare_custody(&mut reader, &inventory, &recipe, "source-proof", &budget).unwrap();
        if wrong_archive {
            reader.responses.insert(
                format!(
                    "{}/artifacts/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                    build().job_base(JOB).unwrap()
                ),
                b"tampered ZIP".to_vec(),
            );
            let collected = collect_custody(&mut reader, &[&selected], &budget)
                .unwrap()
                .pop()
                .unwrap();
            assert!(
                collected
                    .into_verified(&budget)
                    .unwrap_err()
                    .to_string()
                    .contains("bytes differ from provider hash")
            );
        } else {
            reader.responses.insert(
                format!("{}/download.txt", build().job_base(JOB).unwrap()),
                Vec::new(),
            );
            assert!(collect_custody(&mut reader, &[&selected], &budget).is_err());
        }
    }
}
#[cfg(unix)]
#[test]
fn custody_batch_authorizes_every_request_before_spawning() {
    let cancel = Cancellation::default();
    let budget = budget(&cancel);
    let mut fixture = custody_fixture();
    let inventory = collect_inventory(&mut fixture, build(), &expected(), &budget).unwrap();
    let recipe =
        collect_recipe(&mut fixture, &inventory, JOB, &recipe_expected(), &budget).unwrap();
    let selected =
        prepare_custody(&mut fixture, &inventory, &recipe, "source-proof", &budget).unwrap();
    let (_temp, path) = timeout_curl_fixture("printf 'HTTP/2 200\\r\\n\\r\\nbody'");
    let mut count = 0;
    let mut reader = CurlPublicReader::new(path.clone(), move |_, _| {
        count += 1;
        if count == 2 {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        } else {
            Ok(())
        }
    })
    .unwrap();
    assert_eq!(
        collect_custody(&mut reader, &[&selected], &budget)
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert!(!Path::new(&format!("{}.count", path.display())).exists());
}
