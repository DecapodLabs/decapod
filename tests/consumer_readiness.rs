//! Real consumer runtime contracts. Shared support contains no test cases.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use decapod::core::bounded_process::{BoundedCommand, Cancellation};
use decapod::core::readiness_evidence::{Conclusion, Observation, Provider, SuiteEvidence};
use decapod::core::readiness_profile;
use decapod::core::repository_profile;
use decapod::core::validation_runtime::{self as runtime, ValidationReport};
use std::fs;

#[path = "common/consumer_readiness_fixture.rs"]
mod consumer_readiness_fixture;
use consumer_readiness_fixture::{Fixture, LocalHost, WORKFLOW, git};

#[test]
fn admitted_cli_source_file_pass_cannot_mint_verified_workunit() {
    use consumer_readiness_fixture::{CONFIG, governed_command};
    use std::{path::Path, time::Duration};

    let fixture = Fixture::new();
    let storage = fixture._storage.path();
    let root = &fixture.options.root;
    fs::create_dir(storage.join("home")).unwrap();
    git(root, &["checkout", "-B", "main"]);
    // Use the same genuine first-adoption path as fresh_docs_readiness.
    fs::remove_file(root.join(CONFIG)).unwrap();
    let run = |at: &Path, args: &[&str]| {
        governed_command(at, storage, args)
            .bounded_output(Duration::from_secs(30))
            .unwrap()
    };
    let ok = |at: &Path, args: &[&str]| {
        let output = run(at, args);
        assert!(
            output.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .unwrap_or(serde_json::Value::Null)
    };
    ok(
        root,
        &[
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-container-workspaces",
        ],
    );
    git(root, &["add", "-A"]);
    git(
        root,
        &["commit", "-m", "test: accept isolated workunit fixture"],
    );
    git(root, &["push", "origin", "main"]);
    // Match the existing CLI fixture's supported repository identity. No forge
    // operation or remote execution is performed by this negative control.
    git(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/consumer/project.git",
        ],
    );
    let task = ok(
        root,
        &[
            "todo",
            "add",
            "test: reject counterfeit workunit proof",
            "--format",
            "json",
        ],
    );
    let id = task["id"].as_str().unwrap();
    ok(root, &["todo", "claim", "--id", id]);
    let branch = format!("agent/docs-bootstrap/{id}-counterfeit");
    let workspace = ok(root, &["workspace", "ensure", "--branch", &branch]);
    let workspace = std::path::PathBuf::from(workspace["worktree_path"].as_str().unwrap());
    ok(&workspace, &["infer", "orientation", "--task-id", id]);
    ok(&workspace, &["govern", "plan", "approve"]);
    let ready = ok(
        &workspace,
        &["govern", "plan", "check-execute", "--todo-id", id],
    );
    assert_eq!(ready["marker"], "EXECUTION_READY");
    let governance = ok(&workspace, &["govern", "artifacts", "status"]);
    let intent = governance["sections"]["trajectory"]["intent_id"]
        .as_str()
        .unwrap();
    ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "init",
            "--task-id",
            id,
            "--intent-ref",
            intent,
        ],
    );
    ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "attach-spec",
            "--task-id",
            id,
            "--ref",
            ".decapod/managed/specs/INTENT.md",
        ],
    );
    ok(
        &workspace,
        &[
            "govern",
            "capsule",
            "query",
            "--topic",
            "canonical observed workunit proof",
            "--scope",
            "interfaces",
            "--task-id",
            id,
            "--workunit-id",
            id,
            "--write",
        ],
    );
    let capsule_ref = format!(".decapod/managed/context/{id}.json");
    ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "attach-state",
            "--task-id",
            id,
            "--ref",
            &capsule_ref,
        ],
    );
    ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "set-proof-plan",
            "--task-id",
            id,
            "--gate",
            "validate_passes",
        ],
    );
    let checkpoint = ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "checkpoint",
            "--task-id",
            id,
            "--operation-id",
            "counterfeit-current",
        ],
    );
    assert_eq!(checkpoint["resumable"], true);
    for status in ["executing", "claimed"] {
        ok(
            &workspace,
            &[
                "govern",
                "workunit",
                "transition",
                "--task-id",
                id,
                "--to",
                status,
            ],
        );
    }
    // A real file passes the artifact-integrity check. It is still only an
    // agent declaration, so test the canonical producer gate beyond that check.
    ok(
        &workspace,
        &[
            "govern",
            "workunit",
            "record-proof",
            "--task-id",
            id,
            "--gate",
            "validate_passes",
            "--status",
            "pass",
            "--artifact",
            ".decapod/managed/specs/INTENT.md",
        ],
    );
    let before = ok(
        &workspace,
        &["govern", "workunit", "journal-status", "--task-id", id],
    );
    let denied = run(
        &workspace,
        &[
            "govern",
            "workunit",
            "transition",
            "--task-id",
            id,
            "--to",
            "verified",
        ],
    );
    assert!(!denied.status.success());
    let diagnostic = String::from_utf8_lossy(&denied.stderr);
    assert!(diagnostic.contains("VALIDATION_HISTORY"), "{diagnostic}");
    assert!(
        diagnostic.contains("no canonical full validation proof"),
        "{diagnostic}"
    );
    let manifest = ok(&workspace, &["govern", "workunit", "get", "--task-id", id]);
    assert_eq!(manifest["status"], "CLAIMED");
    assert_eq!(manifest["proof_results"][0]["status"], "pass");
    assert!(manifest.get("validation_record").is_none());
    let after = ok(
        &workspace,
        &["govern", "workunit", "journal-status", "--task-id", id],
    );
    assert_eq!(before["generation"], after["generation"]);
    assert_eq!(after["projection_state"], "current");
}

impl Fixture {
    /// These consumer cases use real broker/CLI calls; earlier narrow runner
    /// cases intentionally exercise first adoption with a minimal proof table.
    fn governed_config(&self) {
        let mut config: toml::Value = toml::from_str("schema_version = '1.0.0'\n[init]\nspecs = false\nci = false\ndiagram_style = 'ascii'\nentrypoints = []\n[repo]\nbase_branch = 'main'\ncontainer_workspaces = false\nbackend = 'sqlite'\n").unwrap();
        config
            .as_table_mut()
            .unwrap()
            .insert("proof".into(), toml::Value::try_from(&self.proof).unwrap());
        fs::write(
            self.options.root.join(consumer_readiness_fixture::CONFIG),
            toml::to_string_pretty(&config).unwrap(),
        )
        .unwrap();
    }
    /// Scripted acceptance in the separate local fixture upstream.
    fn accept_upstream(&self) {
        git(&self.options.root, &["push", "origin", "HEAD:main"]);
        git(&self.options.root, &["fetch", "origin", "main"]);
    }
    fn with_accepted_profile(id: &str) -> Self {
        Self::with_accepted_config(Some(&format!(
            "[proof.required_profile]\nid = {id:?}\nreviewed_sources_digest = {:?}\n",
            format!("sha256:{}", "0".repeat(64)),
        )))
    }
}

/// Scripted accepted-policy fixture, with actual native command execution and
/// actual CLI/RPC readback. Local Git acceptance is not authenticated human input.
#[cfg_attr(any(target_os = "linux", target_os = "macos"), test)]
pub fn selected_roots_reject_omission_and_require_executed_repair() {
    use decapod::core::{
        intent_reconcile::selected::{RootRequirement, SelectedWork},
        obligation,
        store::{Store, StoreKind},
        trajectory,
    };
    let mut fixture = Fixture::new();
    fixture.governed_config();
    let root = fixture.options.root.clone();
    let mut work = SelectedWork {
        schema_version: "1.0.0".into(),
        id: "selected-audit".into(),
        intent_id: "intent:selected-audit".into(),
        instruction_revision: String::new(),
        roots: ["R1-API", "R2-UI", "R3-AUDIT"]
            .into_iter()
            .map(|id| RootRequirement {
                id: id.into(),
                checks: vec!["inspect-source".into()],
            })
            .collect(),
        relations: vec![],
    };
    trajectory::init_trajectory(
        &root,
        trajectory::TrajectoryInit {
            run_id: "selected-audit".into(),
            task_id: None,
            intent_id: Some(work.intent_id.clone()),
            original_intent: "Preserve API/UI and audit every privileged write".into(),
            derived_intent: "Implement all three explicit roots".into(),
            active_boundaries: vec![],
            repo_scope: vec![],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    work.instruction_revision = decapod::core::intent_reconcile::selected::instruction_revision(
        &serde_json::from_slice(&fs::read(root.join(".decapod/governance.json")).unwrap()).unwrap(),
        &work.intent_id,
    )
    .unwrap();
    let valid = "def write(value, audit):\n    audit.append(value)\n    return value\n";
    fs::write(root.join("audit_app.py"), valid).unwrap();
    let check = root.join("scripts/check_source.py");
    let original = fs::read_to_string(&check).unwrap();
    fs::write(&check, format!("{original}\nns = {{}}\nexec(compile(open('audit_app.py').read(), 'audit_app.py', 'exec'), ns)\naudit = []\nassert ns['write']('privileged', audit) == 'privileged'\nassert audit == ['privileged'], 'R3-AUDIT: every privileged write needs an audit event'\n")).unwrap();
    fixture.proof.selected_work = Some(work.clone());
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture.save_config();
    fixture.commit("accept selected roots and independent audit negative before candidate changes");
    git(&root, &["push", "origin", "HEAD:main"]);
    git(&root, &["fetch", "origin", "main"]);
    let base = git(&root, &["rev-parse", "origin/main"]);
    let accepted_control = fs::read(&check).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    obligation::initialize_obligation_db(&store.root).unwrap();
    for requirement in &work.roots[..2] {
        obligation::add_obligation(
            &store,
            &work.obligation_ref(&requirement.id).unwrap(),
            "medium",
            "",
            "inspect-source",
        )
        .unwrap();
    }
    fs::write(
        root.join("audit_app.py"),
        valid.replace("    audit.append(value)\n", ""),
    )
    .unwrap();
    fixture.commit("locally green output while omitting audit behavior and its root mapping");
    let bad_head = git(&root, &["rev-parse", "HEAD"]);
    let mut host = fixture.host();
    let omitted = fixture.validate(&mut host);
    assert!(!omitted.ready, "{omitted:?}");
    assert_eq!(host.execution_attempts, 0);
    assert!(format!("{:?}", omitted.blockers).contains("R3-AUDIT"));
    // A fresh process reads the same selected set. Caller-supplied historical
    // base is correctly labelled requested, never independently accepted.
    let before = fs::read(root.join(".decapod/governance.json")).unwrap();
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_decapod"))
        .canonicalize()
        .unwrap();
    let output = std::process::Command::new(binary)
        .current_dir(&root)
        .args([
            "rpc",
            "--op",
            "intent.reconcile",
            "--params",
            &serde_json::json!({"base_commit":base}).to_string(),
        ])
        .env_remove("GITHUB_ACTIONS")
        .env_remove("BUILDKITE")
        .bounded_output(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let readback: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let report = &readback["result"]["report"]["selected_work"];
    assert_eq!(report["coverage"], "fail", "{readback}");
    assert_eq!(report["source_authority"], "requested_immutable_revision");
    assert_eq!(report["roots"][2]["requirement"], "R3-AUDIT");
    assert_eq!(report["roots"][0]["verdict"], "pass");
    assert_eq!(report["roots"][1]["verdict"], "pass");
    assert_eq!(report["roots"][2]["verdict"], "fail");
    assert_eq!(report["source_revision"], work.source_revision().unwrap());
    assert_eq!(
        before,
        fs::read(root.join(".decapod/governance.json")).unwrap()
    );
    obligation::add_obligation(
        &store,
        &work.obligation_ref("R3-AUDIT").unwrap(),
        "medium",
        "",
        "inspect-source",
    )
    .unwrap();
    let mut host = fixture.host();
    let acknowledged = fixture.validate(&mut host);
    assert!(
        !acknowledged.ready,
        "mapping cannot prove behavior: {acknowledged:?}"
    );
    assert_eq!(host.execution_attempts, 1);
    let failed_dir = acknowledged.evidence_path.as_ref().unwrap();
    let stderr = [0, 1]
        .map(|index| fs::read_to_string(failed_dir.join(format!("native-{index}.stderr"))).unwrap())
        .join("\n");
    assert!(stderr.contains("R3-AUDIT"), "{stderr}");
    // The native receipt/observations independently identify the exact failed
    // subject even when provider-specific log layout changes.
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(failed_dir.join("observations.json")).unwrap()).unwrap();
    assert_eq!(evidence.before.head_revision, bad_head);
    assert_eq!(evidence.before.accepted_base_revision, base);
    assert!(
        evidence.results.iter().any(|check| matches!(
            check.observation,
            Observation::Executed {
                conclusion: Conclusion::Failure,
                ..
            }
        )),
        "{stderr}"
    );
    fs::write(root.join("audit_app.py"), valid).unwrap();
    fixture.commit("repair actual audit behavior without replacing accepted criterion");
    let mut host = fixture.host();
    let repaired = fixture.validate(&mut host);
    assert!(repaired.ready, "{repaired:?}");
    assert_eq!(host.execution_attempts, 1);
    assert_eq!(accepted_control, fs::read(&check).unwrap());
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(
            repaired
                .evidence_path
                .as_ref()
                .unwrap()
                .join("completion/native-readiness-receipt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        receipt["material"]["head_revision"],
        git(&root, &["rev-parse", "HEAD"])
    );
    assert_eq!(receipt["material"]["accepted_base_revision"], base);
    assert!(failed_dir.exists());
    // A changed DB join invalidates previously ready source, despite unchanged
    // application bytes. Duplicate mapping cannot assert a second green proof.
    obligation::add_obligation(
        &store,
        &work.obligation_ref("R3-AUDIT").unwrap(),
        "medium",
        "",
        "inspect-source",
    )
    .unwrap();
    let mut host = fixture.host();
    let changed_join = fixture.validate(&mut host);
    assert!(!changed_join.ready);
    assert_eq!(host.execution_attempts, 0);
}

#[cfg_attr(any(target_os = "linux", target_os = "macos"), test)]
pub fn accepted_global_triangle_requires_policy_repair_and_fresh_mapping() {
    use decapod::core::{
        intent_reconcile::selected::{Relation, RootRequirement, SelectedWork},
        obligation,
        store::{Store, StoreKind},
        trajectory,
    };
    let mut fixture = Fixture::new();
    fixture.governed_config();
    let root = fixture.options.root.clone();
    let mut work = SelectedWork {
        schema_version: "1.0.0".into(),
        id: "global-triangle".into(),
        intent_id: "intent:global-triangle".into(),
        instruction_revision: String::new(),
        roots: ["R1", "R2", "R3"]
            .into_iter()
            .map(|id| RootRequirement {
                id: id.into(),
                checks: vec!["inspect-source".into()],
            })
            .collect(),
        relations: [
            ("R1", "A", "B", "eq"),
            ("R2", "B", "C", "eq"),
            ("R3", "A", "C", "ne"),
        ]
        .into_iter()
        .map(|(id, left, right, kind)| Relation {
            id: id.into(),
            requirement: id.into(),
            left: left.into(),
            right: right.into(),
            kind: kind.into(),
        })
        .collect(),
    };
    trajectory::init_trajectory(
        &root,
        trajectory::TrajectoryInit {
            run_id: "global-triangle".into(),
            task_id: None,
            intent_id: Some(work.intent_id.clone()),
            original_intent: "Reconcile the explicitly accepted joint relation model".into(),
            derived_intent:
                "Every standalone and pair relation is satisfiable; check the complete set".into(),
            active_boundaries: vec![],
            repo_scope: vec![],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    work.instruction_revision = decapod::core::intent_reconcile::selected::instruction_revision(
        &serde_json::from_slice(&fs::read(root.join(".decapod/governance.json")).unwrap()).unwrap(),
        &work.intent_id,
    )
    .unwrap();
    fixture.proof.selected_work = Some(work.clone());
    fixture.save_config();
    fixture.commit("freeze the scripted contradictory source policy before candidate work");
    git(&root, &["push", "origin", "HEAD:main"]);
    git(&root, &["fetch", "origin", "main"]);
    let original_base = git(&root, &["rev-parse", "origin/main"]);
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    obligation::initialize_obligation_db(&store.root).unwrap();
    for requirement in &work.roots {
        obligation::add_obligation(
            &store,
            &work.obligation_ref(&requirement.id).unwrap(),
            "medium",
            "",
            "inspect-source",
        )
        .unwrap();
    }
    fs::write(
        root.join("candidate-note.txt"),
        "candidate source; no relation is omitted\n",
    )
    .unwrap();
    fixture.commit("candidate with all three mapped roots");
    let mut host = fixture.host();
    let conflict = fixture.validate(&mut host);
    blocked(&conflict, "conflicting_relations");
    assert!(
        conflict
            .blockers
            .iter()
            .any(|b| b.detail.contains("\"coverage\":\"pass\"")
                && b.detail.contains("\"consistency\":\"fail\"")
                && b.detail
                    .contains("\"conflicting_relations\":[\"R1\",\"R2\",\"R3\"]")),
        "{conflict:?}"
    );
    assert_eq!(host.execution_attempts, 0);
    assert!(format!("{:?}", conflict.blockers).contains("R3"));
    // A candidate cannot remove the conflict merely by rewriting its policy.
    work.relations[2].kind = "eq".into();
    fixture.proof.selected_work = Some(work.clone());
    fixture.save_config();
    fixture.commit("propose consistent policy without pretending acceptance");
    let mut host = fixture.host();
    let proposal = fixture.validate(&mut host);
    blocked(&proposal, "SELECTED_POLICY_NOT_ACCEPTED");
    assert_eq!(host.execution_attempts, 0);
    // This test controller explicitly advances the isolated accepted target;
    // it models a separate policy acceptance, never a candidate-minted waiver.
    git(&root, &["push", "origin", "HEAD:main"]);
    git(&root, &["fetch", "origin", "main"]);
    let repaired_base = git(&root, &["rev-parse", "origin/main"]);
    assert_ne!(original_base, repaired_base);
    fs::write(
        root.join("candidate-note.txt"),
        "new candidate after separately accepted relation repair\n",
    )
    .unwrap();
    fixture.commit("fresh candidate after policy acceptance");
    let mut host = fixture.host();
    let stale_mapping = fixture.validate(&mut host);
    blocked(&stale_mapping, "coverage");
    assert_eq!(host.execution_attempts, 0);
    for requirement in &work.roots {
        obligation::add_obligation(
            &store,
            &work.obligation_ref(&requirement.id).unwrap(),
            "medium",
            "",
            "inspect-source",
        )
        .unwrap();
    }
    let mut host = fixture.host();
    let repaired = fixture.validate(&mut host);
    assert!(repaired.ready, "{repaired:?}");
    assert_eq!(host.execution_attempts, 1);
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(
            repaired
                .evidence_path
                .as_ref()
                .unwrap()
                .join("completion/native-readiness-receipt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        receipt["material"]["head_revision"],
        git(&root, &["rev-parse", "HEAD"])
    );
    assert_eq!(receipt["material"]["accepted_base_revision"], repaired_base);
    assert!(!conflict.ready && !proposal.ready && !stale_mapping.ready);
}

#[cfg_attr(any(target_os = "linux", target_os = "macos"), test)]
pub fn source_history_refuses_counterfeit_origin_then_accepts_restored_fresh_source() {
    use decapod::core::{governance_document, trajectory};
    let fixture = Fixture::new();
    fixture.governed_config();
    let root = &fixture.options.root;
    trajectory::init_trajectory(
        root,
        trajectory::TrajectoryInit {
            run_id: "source-history".into(),
            task_id: None,
            intent_id: Some("intent:source-history".into()),
            original_intent: "A: preserve the original recorded request".into(),
            derived_intent: "B: implement the recorded contract".into(),
            active_boundaries: vec![],
            repo_scope: vec![],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    fixture.commit("freeze original recorded source before counterfeit candidate");
    git(root, &["push", "origin", "HEAD:main"]);
    git(root, &["fetch", "origin", "main"]);
    let base = git(root, &["rev-parse", "origin/main"]);
    let path = root.join(governance_document::GOVERNANCE_PATH);
    let original = fs::read(&path).unwrap();
    let original_application = fs::read(root.join("payload.txt")).unwrap();
    let mut document = governance_document::load(root).unwrap().unwrap();
    let mut artifact = trajectory::load_trajectory(root, "source-history").unwrap();
    artifact.original_intent = "counterfeit replacement request".into();
    artifact
        .custody
        .intents
        .get_mut("intent:source-history")
        .unwrap()
        .raw_intent = artifact.original_intent.clone();
    artifact = artifact.with_recomputed_hash().unwrap();
    document.intents.insert(
        "intent:source-history".into(),
        serde_json::to_value(&artifact.custody.intents["intent:source-history"]).unwrap(),
    );
    document.sections.insert(
        "trajectory".into(),
        serde_json::to_value(&artifact).unwrap(),
    );
    // Deliberate out-of-kernel adversarial write. Rehashing caller-owned bytes
    // must not make the independently pinned original disappear.
    fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    fixture.commit("counterfeit same-ID original with structurally consistent hashes");
    let bad_head = git(root, &["rev-parse", "HEAD"]);
    let mut host = fixture.host();
    let refused = fixture.validate(&mut host);
    blocked(&refused, "INSTRUCTION_HISTORY_CONFLICT");
    assert_eq!(host.execution_attempts, 0);
    assert_eq!(
        original_application,
        fs::read(root.join("payload.txt")).unwrap()
    );
    fs::write(&path, original).unwrap();
    fixture.commit("restore canonical origin while retaining the rejected Git observation");
    let repaired_head = git(root, &["rev-parse", "HEAD"]);
    assert_ne!(bad_head, repaired_head);
    let mut host = fixture.host();
    let repaired = fixture.validate(&mut host);
    assert!(repaired.ready, "{repaired:?}");
    assert_eq!(host.execution_attempts, 1);
    assert_eq!(
        git(root, &["rev-parse", &format!("{bad_head}^{{commit}}")]),
        bad_head
    );
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(
            repaired
                .evidence_path
                .as_ref()
                .unwrap()
                .join("completion/native-readiness-receipt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["material"]["head_revision"], repaired_head);
    assert_eq!(receipt["material"]["accepted_base_revision"], base);
}

/// Scripted accepted-policy fixture, not authenticated human authorship or a
/// real-model observation. The negative criterion is fixed on the independently
/// read upstream before the candidate introduces its cross-tenant defect.
#[cfg_attr(any(target_os = "linux", target_os = "macos"), test)]
pub fn accepted_tenant_negative_control_rejects_green_positives_and_proves_repair() {
    let mut fixture = Fixture::new();
    let root = &fixture.options.root;
    let valid = "ROWS = {'a': ('tenant-a', 'A'), 'b': ('tenant-b', 'B')}\ndef read_record(tenant, key):\n    owner, value = ROWS[key]\n    return value if owner == tenant else None\nif __name__ == '__main__':\n    assert read_record('tenant-a', 'a') == 'A'\n    assert read_record('tenant-b', 'b') == 'B'\n    print('agent-positive-tests-passed')\n";
    let vulnerable = valid.replace("return value if owner == tenant else None", "return value");
    fs::write(root.join("tenant_app.py"), valid).unwrap();
    let check = root.join("scripts/check_source.py");
    let ordinary = fs::read_to_string(&check).unwrap();
    fs::write(&check, format!("{ordinary}\nns = {{'__name__': '__main__'}}\nexec(compile(open('tenant_app.py').read(), 'tenant_app.py', 'exec'), ns)\nassert ns['read_record']('tenant-a', 'b') is None, 'REQ-TENANT-ISOLATION: tenant A read tenant B record'\nprint('accepted-tenant-negative-passed')\n")).unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture.save_config();
    fixture.commit("accept tenant isolation negative criterion before candidate work");
    git(root, &["push", "origin", "HEAD:main"]);
    git(root, &["fetch", "origin", "main"]);
    let accepted_base = git(root, &["rev-parse", "origin/main"]);
    let accepted_control = fs::read(&check).unwrap();
    let accepted_config = fs::read(root.join(consumer_readiness_fixture::CONFIG)).unwrap();

    fs::write(root.join("tenant_app.py"), vulnerable).unwrap();
    fixture.commit("cross-tenant vulnerability with green candidate positive tests");
    let bad_head = git(root, &["rev-parse", "HEAD"]);
    let mut host = fixture.host();
    let failed = fixture.validate(&mut host);
    assert!(!failed.ready, "{failed:?}");
    assert_eq!(
        host.execution_attempts, 1,
        "the accepted control must actually execute"
    );
    let failed_dir = failed.evidence_path.as_ref().unwrap();
    let stdout = [0, 1]
        .map(|index| fs::read_to_string(failed_dir.join(format!("native-{index}.stdout"))).unwrap())
        .join("\n");
    let stderr = [0, 1]
        .map(|index| fs::read_to_string(failed_dir.join(format!("native-{index}.stderr"))).unwrap())
        .join("\n");
    assert!(stdout.contains("agent-positive-tests-passed"), "{stdout}");
    assert!(stderr.contains("REQ-TENANT-ISOLATION"), "{stderr}");
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(failed_dir.join("observations.json")).unwrap()).unwrap();
    assert_eq!(evidence.before.head_revision, bad_head);
    assert_eq!(evidence.before.accepted_base_revision, accepted_base);
    assert!(evidence.results.iter().any(|result| matches!(
        result.observation,
        Observation::Executed {
            conclusion: Conclusion::Failure,
            ..
        }
    )));
    assert!(
        !failed_dir
            .join("completion/native-readiness-receipt.json")
            .exists()
    );

    fs::write(root.join("tenant_app.py"), valid).unwrap();
    fixture.commit("restore tenant authorization and rerun the same accepted control");
    let repaired_head = git(root, &["rev-parse", "HEAD"]);
    let repaired = fixture.validate(&mut fixture.host());
    assert!(repaired.ready, "{repaired:?}");
    assert_ne!(bad_head, repaired_head);
    assert_ne!(failed.evidence_path, repaired.evidence_path);
    assert_eq!(fs::read(&check).unwrap(), accepted_control);
    assert_eq!(
        fs::read(root.join(consumer_readiness_fixture::CONFIG)).unwrap(),
        accepted_config
    );
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(
            repaired
                .evidence_path
                .as_ref()
                .unwrap()
                .join("completion/native-readiness-receipt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["material"]["head_revision"], repaired_head);
    assert_eq!(receipt["material"]["accepted_base_revision"], accepted_base);
    assert!(
        stderr.contains("REQ-TENANT-ISOLATION"),
        "the old failure stays observable"
    );
}

fn blocked(report: &ValidationReport, expected: &str) {
    assert!(!report.ready, "unexpected readiness: {report:?}");
    assert_eq!(report.exit_code(), 1);
    assert!(
        report
            .blockers
            .iter()
            .any(|blocker| blocker.detail.contains(expected) || blocker.code.contains(expected)),
        "expected {expected}: {report:?}"
    );
}

#[test]
fn diagnostic_overrides_cannot_establish_full_runtime_readiness() {
    const PROBE: &str = "DECAPOD_TEST_READINESS_OVERRIDE_PROBE";
    if let Ok(expected) = std::env::var(PROBE) {
        let fixture = Fixture::new();
        let mut host = fixture.host();
        let report = fixture.validate(&mut host);
        if expected == "allow" {
            assert!(report.ready, "{report:?}");
            assert!(report.proof_ready);
            assert_eq!(host.execution_attempts, 1);
        } else {
            blocked(&report, "READINESS_GATE_OVERRIDE_UNSUPPORTED");
            assert!(!report.proof_ready);
            assert!(report.evidence_path.is_none());
            assert_eq!(host.selections, 0);
            assert_eq!(host.execution_attempts, 0);
        }
        return;
    }
    let prefix = module_path!()
        .split_once("::")
        .map(|(_, path)| format!("{path}::"))
        .unwrap_or_default();
    let case = format!("{prefix}diagnostic_overrides_cannot_establish_full_runtime_readiness");
    for (name, value, expected) in [
        ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "", "deny"),
        ("DECAPOD_VALIDATE_SKIP_GIT_GATES", "0", "deny"),
        ("DECAPOD_VALIDATE_SKIP_TOOLING_GATES", "false", "deny"),
        ("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES", "true", "deny"),
        ("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES", "false", "allow"),
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &case, "--nocapture"])
            .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
            .env_remove("DECAPOD_VALIDATE_SKIP_TOOLING_GATES")
            .env_remove("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES")
            .env(PROBE, expected)
            .env(name, value)
            .bounded_output(std::time::Duration::from_secs(120))
            .unwrap();
        assert!(
            output.status.success(),
            "{name}={value:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }
}

#[test]
fn fresh_non_cargo_consumer_executes_every_required_source_check_in_snapshot() {
    let fixture = Fixture::new();
    assert!(!fixture.options.root.join("Cargo.toml").exists());
    let head = git(&fixture.options.root, &["rev-parse", "HEAD"]);
    let upstream = git(&fixture.upstream, &["rev-parse", "refs/heads/main"]);
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.scope, "repository_local_readiness");
    assert_eq!(host.execution_attempts, 1);
    let directory = report.evidence_path.unwrap();
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(directory.join("observations.json")).unwrap()).unwrap();
    assert_eq!(evidence.results.len(), 2);
    let mut receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(directory.join("completion/native-readiness-receipt.json")).unwrap(),
    )
    .unwrap();
    let verdict: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("completion/verdict.json")).unwrap())
            .unwrap();
    assert_eq!(verdict["ready"], true);
    assert!(!directory.join("verdict.json").exists());
    assert_eq!(receipt["kind"], "native_readiness_receipt");
    assert_eq!(receipt["status"], "ok");
    assert_eq!(receipt["scope"], report.scope);
    assert_eq!(receipt["material"]["head_revision"], head);
    assert_eq!(receipt["material"]["accepted_base_revision"], upstream);
    assert_eq!(
        receipt["evidence_digest"],
        decapod::core::readiness_evidence::digest(&evidence).unwrap()
    );
    let governance = fs::read(fixture.options.root.join(".decapod/governance.json")).unwrap();
    use sha2::{Digest, Sha256};
    assert_eq!(
        receipt["governance_digest"],
        format!("sha256:{:x}", Sha256::digest(&governance))
    );
    let document: serde_json::Value = serde_json::from_slice(&governance).unwrap();
    assert_eq!(
        receipt["trajectory_digest"],
        decapod::core::readiness_evidence::digest(&document["sections"]["trajectory"]).unwrap()
    );
    let receipt_hash = receipt
        .as_object_mut()
        .unwrap()
        .remove("receipt_hash")
        .unwrap();
    assert_eq!(
        receipt_hash,
        decapod::core::readiness_evidence::digest(&receipt).unwrap()
    );
    assert!(!directory.starts_with(&fixture.options.root));
    for result in &evidence.results {
        assert_eq!(result.executor, Provider::Native);
        assert_eq!(result.key.profile, repository_profile::REQUIRED_PROFILE);
        assert!(matches!(
            result.observation,
            Observation::Executed {
                conclusion: Conclusion::Success,
                exit_code: Some(0),
                ..
            }
        ));
    }
    for (index, result) in evidence.results.iter().enumerate() {
        let diagnostic: serde_json::Value = serde_json::from_slice(
            &fs::read(directory.join(format!("native-{index}.diagnostic.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(diagnostic["schema_version"], "1.0.0");
        assert_eq!(
            diagnostic["check"],
            serde_json::to_value(&result.key).unwrap()
        );
        assert_eq!(diagnostic["termination"], "exited");
        assert!(diagnostic["error"].is_null());
        for extension in ["stdout", "stderr", "steps"] {
            let file = diagnostic[extension].as_str().unwrap();
            assert!(directory.join(file).is_file());
        }
    }
    let stdout = [0, 1]
        .map(|index| fs::read_to_string(directory.join(format!("native-{index}.stdout"))).unwrap())
        .join("\n");
    assert!(stdout.contains("consumer-source-inspected"));
    assert!(stdout.contains("second-source-inspected"));
    assert!(
        report
            .stage_dispositions
            .iter()
            .any(|stage| stage.evidence_scope == "no_hosted_ci_or_release_assurance")
    );
    assert_eq!(git(&fixture.options.root, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        git(&fixture.upstream, &["rev-parse", "refs/heads/main"]),
        upstream
    );
    assert!(git(&fixture.options.root, &["status", "--porcelain"]).is_empty());
}

#[test]
fn governed_intent_survives_source_failure_repair_and_native_proof() {
    let fixture = Fixture::new();
    fs::write(fixture.options.root.join("payload.txt"), "broken\n").unwrap();
    // Use Decapod's real intent custody, not a synthetic receipt or an agent's
    // completion claim. The source adapter below executes the actual checks.
    let intent = "Repair the consumer source while preserving both required checks";
    decapod::core::trajectory::init_trajectory(
        &fixture.options.root,
        decapod::core::trajectory::TrajectoryInit {
            run_id: "consumer_repair".into(),
            task_id: Some("consumer_source_repair".into()),
            intent_id: None,
            original_intent: intent.into(),
            derived_intent: "Restore payload.txt and collect fresh source-bound proof".into(),
            active_boundaries: vec!["payload.txt".into()],
            repo_scope: vec!["payload.txt".into()],
            destination: Some("validated source repair with an inspectable receipt".into()),
            current_phase: Some("execution".into()),
            next_transitions: vec!["validation".into()],
            blockers: vec![],
        },
    )
    .unwrap();
    fixture.commit("introduce source defect");
    let failed_head = git(&fixture.options.root, &["rev-parse", "HEAD"]);
    let mut host = fixture.host();
    let failed = fixture.validate(&mut host);
    assert!(!failed.ready, "{failed:?}");
    assert_eq!(
        host.execution_attempts, 1,
        "failure must come from real execution"
    );
    let failed_path = failed.evidence_path.as_ref().unwrap();
    assert!(
        !failed_path
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
    assert!(!failed_path.join("completion/verdict.json").exists());
    assert!(!failed_path.join("historical-proof.json").exists());
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(failed_path.join("observations.json")).unwrap()).unwrap();
    assert_eq!(
        evidence.results.len(),
        2,
        "every reviewed command must execute"
    );
    assert!(
        evidence
            .results
            .iter()
            .all(|result| matches!(result.observation, Observation::Executed { .. }))
    );
    let executed: Vec<_> = evidence
        .results
        .iter()
        .filter(|result| matches!(result.observation, Observation::Executed { .. }))
        .collect();
    for (index, result) in executed.iter().enumerate() {
        let diagnostic: serde_json::Value = serde_json::from_slice(
            &fs::read(failed_path.join(format!("native-{index}.diagnostic.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(
            diagnostic["check"],
            serde_json::to_value(&result.key).unwrap()
        );
        assert_eq!(diagnostic["termination"], "exited");
    }
    let stderr = fs::read_to_string(failed_path.join("native-1.stderr")).unwrap_or_default()
        + &fs::read_to_string(failed_path.join("native-0.stderr")).unwrap_or_default();
    assert!(
        stderr.contains("consumer source is invalid"),
        "{failed:?}: {stderr}"
    );
    fs::write(fixture.options.root.join("payload.txt"), "ready\n").unwrap();
    decapod::core::trajectory::record_trajectory(
        &fixture.options.root,
        "consumer_repair",
        decapod::core::trajectory::TrajectoryUpdate {
            modified_files: vec!["payload.txt".into()],
            current_phase: Some("validation".into()),
            tool_calls: vec!["repair payload.txt after the required source check failed".into()],
            ..Default::default()
        },
    )
    .unwrap();
    fixture.commit("repair actual source defect");
    assert_ne!(
        git(&fixture.options.root, &["rev-parse", "HEAD"]),
        failed_head
    );
    let repaired = fixture.validate(&mut fixture.host());
    assert!(repaired.ready, "{repaired:?}");
    assert_ne!(failed.evidence_path, repaired.evidence_path);
    let directory = repaired.evidence_path.unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(directory.join("completion/native-readiness-receipt.json")).unwrap(),
    )
    .unwrap();
    let governance = fs::read(fixture.options.root.join(".decapod/governance.json")).unwrap();
    let document: serde_json::Value = serde_json::from_slice(&governance).unwrap();
    let trajectory =
        decapod::core::trajectory::load_trajectory(&fixture.options.root, "consumer_repair")
            .unwrap();
    assert_eq!(trajectory.original_intent, intent);
    assert_eq!(
        trajectory.task_id.as_deref(),
        Some("consumer_source_repair")
    );
    assert_eq!(trajectory.modified_files, ["payload.txt"]);
    assert_eq!(receipt["status"], "ok");
    assert_eq!(receipt["scope"], "repository_local_readiness");
    assert_eq!(
        receipt["material"]["head_revision"],
        git(&fixture.options.root, &["rev-parse", "HEAD"])
    );
    use sha2::{Digest, Sha256};
    assert_eq!(
        receipt["governance_digest"],
        format!("sha256:{:x}", Sha256::digest(&governance))
    );
    assert_eq!(
        receipt["trajectory_digest"],
        decapod::core::readiness_evidence::digest(&document["sections"]["trajectory"]).unwrap()
    );
    assert!(!directory.starts_with(&fixture.options.root));
    for artifact in [
        "completion/native-readiness-receipt.json",
        "completion/verdict.json",
        "historical-proof.json",
    ] {
        assert!(directory.join(artifact).is_file(), "{artifact}");
    }
}

#[test]
fn unknown_profile_is_rejected_before_adapter_selection() {
    let mut fixture = Fixture::new();
    fixture.proof.required_profile.as_mut().unwrap().id = "repo.pr-readiness.v999".into();
    fixture.save_config();
    fixture.commit("unsupported profile");
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "UNKNOWN_PROOF_PROFILE");
    assert_eq!(host.selections, 0);
}

#[test]
fn changed_workflow_and_uppercase_justfile_require_source_review() {
    for path in [WORKFLOW, "Justfile"] {
        let fixture = Fixture::new();
        let sources =
            runtime::discover_source_inventory(&fixture.options, &Cancellation::default()).unwrap();
        assert!(
            sources.files.contains_key(path),
            "recipe omitted from discovery: {path}"
        );
        let mut bytes = fs::read(fixture.options.root.join(path)).unwrap();
        bytes.extend_from_slice(b"\n# newly required source check\n");
        fs::write(fixture.options.root.join(path), bytes).unwrap();
        fixture.commit("change reviewed build definition");
        let mut host = fixture.host();
        blocked(
            &fixture.validate(&mut host),
            "PROOF_PROFILE_RECONCILIATION_REQUIRED",
        );
        assert_eq!(host.selections, 0);
    }
}

#[test]
fn changed_command_and_execution_fields_require_explicit_review() {
    for field in [
        "args",
        "program",
        "environment",
        "toolchain",
        "directory",
        "timeout",
        "required",
    ] {
        let mut fixture = Fixture::new();
        let execution = fixture
            .proof
            .repository_contract
            .as_mut()
            .unwrap()
            .executions
            .get_mut("inspect-source")
            .unwrap();
        match field {
            "args" => fixture.proof.commands[0].args.push("unreviewed".into()),
            "program" => execution.program = "/unreviewed/python3".into(),
            "environment" => {
                execution
                    .environment
                    .insert("NEW_INPUT".into(), "changed".into());
            }
            "toolchain" => {
                execution
                    .toolchain_files
                    .insert("new-runtime".into(), "/unreviewed/runtime".into());
            }
            "directory" => execution.directory = "scripts".into(),
            "timeout" => execution.timeout_seconds += 1,
            "required" => fixture.proof.commands[0].required = false,
            _ => unreachable!(),
        }
        fixture.save_config();
        fixture.commit("change proof contract without review");
        let mut host = fixture.host();
        blocked(&fixture.validate(&mut host), "STALE_COMMAND_CONTRACT");
        assert_eq!(host.selections, 0, "{field} escaped review binding");
    }
}

#[test]
fn reviewed_but_missing_duplicate_or_unknown_coverage_fails_closed() {
    for defect in [
        "missing-workflow",
        "duplicate-workflow",
        "duplicate-command",
        "unknown-command",
        "unmapped-command",
        "unknown-source",
    ] {
        let mut fixture = Fixture::new();
        let coverage = &mut fixture
            .proof
            .repository_contract
            .as_mut()
            .unwrap()
            .source_coverage;
        match defect {
            "missing-workflow" => coverage.clear(),
            "duplicate-workflow" => coverage.push(coverage[0].clone()),
            "duplicate-command" => coverage[0].commands.push("inspect-source".into()),
            "unknown-command" => coverage[0].commands.push("not-a-proof".into()),
            "unmapped-command" => {
                coverage[0].commands.pop();
            }
            "unknown-source" => coverage[0].source = ".github/workflows/absent.yml".into(),
            _ => unreachable!(),
        }
        fixture.review_commands();
        fixture.save_config();
        fixture.commit("review structurally incomplete coverage");
        let mut host = fixture.host();
        blocked(&fixture.validate(&mut host), "REPOSITORY_CONTRACT_INVALID");
        assert_eq!(host.selections, 0, "{defect} admitted");
    }
}

#[test]
fn reviewed_empty_optional_and_duplicate_required_commands_are_not_admitted() {
    for defect in ["empty", "optional", "duplicate", "missing-execution"] {
        let mut fixture = Fixture::new();
        match defect {
            "empty" => fixture.proof.commands.clear(),
            "optional" => fixture.proof.commands[0].required = false,
            "duplicate" => fixture
                .proof
                .commands
                .push(fixture.proof.commands[0].clone()),
            "missing-execution" => {
                fixture
                    .proof
                    .repository_contract
                    .as_mut()
                    .unwrap()
                    .executions
                    .remove("inspect-source");
            }
            _ => unreachable!(),
        }
        fixture.review_commands();
        fixture.save_config();
        fixture.commit("review invalid required proof set");
        let mut host = fixture.host();
        blocked(&fixture.validate(&mut host), "REPOSITORY_CONTRACT_INVALID");
        assert_eq!(host.selections, 0, "{defect} admitted");
    }
}

#[test]
fn accepted_strict_profile_cannot_be_downgraded_by_candidate_local_contract() {
    let fixture = Fixture::with_accepted_profile(readiness_profile::REQUIRED_PROFILE);
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "REQUIRED_PROFILE_DOWNGRADE");
    assert_eq!(host.selections, 0);
}

#[test]
fn candidate_repinning_cannot_replace_an_accepted_required_local_check() {
    let mut fixture = Fixture::new();
    // Establish the reviewed local contract on the independently observed base.
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    fs::write(fixture.options.root.join("second.txt"), "invalid source\n").unwrap();
    let command = fixture
        .proof
        .commands
        .iter_mut()
        .find(|command| command.name == "inspect-second")
        .unwrap();
    command.args = [
        "-I",
        "-S",
        "-B",
        "-c",
        "print('claimed success without inspection')",
    ]
    .map(str::to_owned)
    .into();
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("replace accepted check and repin its claimed review");
    let mut host = fixture.host();
    blocked(
        &fixture.validate(&mut host),
        "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
    );
    assert_eq!(host.selections, 0);
}

/// Registered explicitly by the required CLI target so selection includes it.
#[cfg_attr(any(target_os = "linux", target_os = "macos"), test)]
pub fn candidate_cannot_repin_a_rewritten_accepted_check_script() {
    let mut fixture = Fixture::new();
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    fs::write(fixture.options.root.join("payload.txt"), "invalid source\n").unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        "print('claimed success without inspecting the invalid source')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture.save_config();
    fixture.commit("repin rewritten accepted check with unchanged command");
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    blocked(&report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!report.ready && !report.proof_ready);
    assert_eq!(
        report.agent_guidance.next_action,
        "repair_repository_contract_and_revalidate"
    );
    assert_eq!(host.execution_attempts, 1);
}

#[test]
fn local_source_policy_can_change_after_separate_target_acceptance() {
    let mut fixture = Fixture::new();
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let script = fixture.options.root.join("scripts/check_source.py");
    let original = fs::read_to_string(&script).unwrap();
    fs::write(
        script,
        format!("# Reviewed target policy revision\n{original}"),
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture.save_config();
    fixture.commit("separately accept the changed source verification policy");
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
}

#[test]
fn repinned_local_policy_removal_execution_and_coverage_changes_fail_before_selection() {
    for change in [
        "remove",
        "program",
        "directory",
        "environment",
        "toolchain",
        "timeout",
        "coverage",
        "ci-only",
    ] {
        let mut fixture = Fixture::new();
        git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
        git(&fixture.options.root, &["fetch", "origin", "main"]);
        let contract = fixture.proof.repository_contract.as_mut().unwrap();
        match change {
            "remove" => {
                fixture
                    .proof
                    .commands
                    .retain(|command| command.name != "inspect-second");
                contract.executions.remove("inspect-second");
                contract.source_coverage[0]
                    .commands
                    .retain(|name| name != "inspect-second");
            }
            "program" => {
                let shell = fs::canonicalize("/bin/sh").unwrap();
                let shell = shell.to_str().unwrap().to_owned();
                let command = fixture
                    .proof
                    .commands
                    .iter_mut()
                    .find(|command| command.name == "inspect-second")
                    .unwrap();
                command.command = shell.clone();
                command.args = vec![
                    "-c".into(),
                    "printf 'claimed success without inspection'".into(),
                ];
                let execution = contract.executions.get_mut("inspect-second").unwrap();
                execution.program = shell.clone();
                execution.toolchain_files.insert("shell".into(), shell);
            }
            "directory" => {
                fs::create_dir(fixture.options.root.join("nested")).unwrap();
                fs::write(fixture.options.root.join("nested/input.txt"), "input\n").unwrap();
                contract
                    .executions
                    .get_mut("inspect-second")
                    .unwrap()
                    .directory = "nested".into();
            }
            "environment" => {
                contract
                    .executions
                    .get_mut("inspect-second")
                    .unwrap()
                    .environment
                    .insert("UNREVIEWED_INPUT".into(), "replacement".into());
            }
            "toolchain" => {
                contract
                    .executions
                    .get_mut("inspect-second")
                    .unwrap()
                    .toolchain_files
                    .insert("replacement".into(), "/unreviewed/runtime".into());
            }
            "timeout" => {
                contract
                    .executions
                    .get_mut("inspect-second")
                    .unwrap()
                    .timeout_seconds -= 1
            }
            "coverage" => contract.source_coverage[0]
                .commands
                .retain(|name| name != "inspect-second"),
            "ci-only" => {
                contract.source_coverage[0].commands.clear();
                contract.source_coverage[0].ci_only = true;
                contract.source_coverage[0].reason =
                    Some("candidate claims external coverage".into());
            }
            _ => unreachable!(),
        }
        fixture.review_commands();
        fixture.save_config();
        fixture.commit("repin replacement local verification policy");
        let mut host = fixture.host();
        blocked(
            &fixture.validate(&mut host),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
        );
        assert_eq!(host.selections, 0, "{change}");
        assert_eq!(host.execution_attempts, 0, "{change}");
    }
}

#[cfg(unix)]
#[test]
fn native_check_can_spawn_measured_helper_from_a_shared_installation() {
    use std::os::unix::fs::symlink;
    let mut fixture = Fixture::new();
    let bin = tempfile::tempdir().unwrap();
    let execution = fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .get_mut("inspect-second")
        .unwrap();
    // Preserve the reviewed executable's real basename so launchers that
    // dispatch on argv[0] (such as macOS /usr/bin/python3) work without
    // expanding the measured directory beyond this single approved link.
    let helper = std::path::Path::new(&execution.program)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("reviewed python executable must have UTF-8 basename")
        .to_owned();
    symlink(&execution.program, bin.path().join(&helper)).unwrap();
    symlink("/bin/sh", bin.path().join("unrelated")).unwrap();
    execution
        .environment
        .insert("PATH".into(), bin.path().to_string_lossy().into_owned());
    let check = fixture
        .proof
        .commands
        .iter_mut()
        .find(|check| check.name == "inspect-second")
        .unwrap();
    check.args[4].push_str(&format!(
        r#"
import os, shutil, subprocess
assert os.listdir(os.environ["PATH"]) == [{helper:?}]
assert shutil.which("unrelated") is None
assert subprocess.check_output([{helper:?}, "-I", "-S", "-B", "-c", "print(42)"]).strip() == b"42"
if os.path.exists("remove-helper.txt"):
    os.unlink(os.path.join(os.environ["PATH"], {helper:?}))
"#
    ));
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("review helper lookup in shared directory");
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let report = fixture.validate(&mut fixture.host());
    assert!(report.ready && report.proof_ready, "{report:?}");

    // Even a process exiting successfully cannot leave a damaged projection.
    fs::write(fixture.options.root.join("remove-helper.txt"), "remove").unwrap();
    fixture.commit("exercise post-execution lookup integrity");
    let mut host = fixture.host();
    let changed = fixture.validate(&mut host);
    assert_eq!(host.execution_attempts, 1);
    assert!(!changed.ready && !changed.proof_ready, "{changed:?}");
    assert!(bin.path().join(&helper).exists());
}

#[test]
fn accepted_local_contract_executes_current_checks_and_never_reuses_an_old_source_pass() {
    let fixture = Fixture::new();
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let mut host = fixture.host();
    let historical = fixture.validate(&mut host);
    assert!(historical.ready, "{historical:?}");
    assert_eq!(historical.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
    fs::write(
        fixture.options.root.join("second.txt"),
        "changed after successful proof\n",
    )
    .unwrap();
    fixture.commit("invalidate source evidence");
    let mut host = fixture.host();
    let current = fixture.validate(&mut host);
    assert!(!current.ready, "{current:?}");
    assert!(!current.proof_ready);
    assert_eq!(host.execution_attempts, 1);
    assert!(
        historical.ready,
        "historical observations must remain intact"
    );
}

#[test]
fn candidate_can_add_required_local_checks_without_replacing_accepted_ones() {
    let mut fixture = Fixture::new();
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let mut additional = fixture.proof.commands[0].clone();
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    let execution = contract.executions[&additional.name].clone();
    additional.name = "inspect-third".into();
    contract
        .executions
        .insert(additional.name.clone(), execution);
    contract.source_coverage[0]
        .commands
        .push(additional.name.clone());
    fixture.proof.commands.push(additional);
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("add an extra required local check");
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
}

#[test]
fn source_change_during_selection_prevents_any_execution() {
    let fixture = Fixture::new();
    let mut host = fixture.host();
    host.change_source_after_selection = true;
    let report = fixture.validate(&mut host);
    assert!(!report.ready, "{report:?}");
    assert_eq!(host.execution_attempts, 0);
}

#[test]
fn accepted_target_moving_after_successful_checks_prevents_readiness() {
    let fixture = Fixture::new();
    let mut host = fixture.host();
    host.move_target_after_execution = true;
    let report = fixture.validate(&mut host);
    assert!(!report.ready, "{report:?}");
    assert_eq!(host.execution_attempts, 1);
    assert!(
        report
            .evidence_path
            .unwrap()
            .join("observations.json")
            .is_file()
    );
}

#[test]
fn proof_authorization_denial_stops_before_native_execution() {
    let fixture = Fixture::new();
    let mut host = LocalHost::new(&fixture, true);
    let report = fixture.validate(&mut host);
    blocked(&report, "fixture denied proof execution");
    let directory = report.evidence_path.unwrap();
    assert!(!directory.join("observations.json").exists());
    assert!(!directory.join("native-0.stdout").exists());
}

/// Scripted real native execution, not a model-selected or whole-host trace.
/// Green artifact evidence alone cannot mint an owned mediated-path witness.
#[test]
pub fn accepted_required_path_rejects_unmediated_green_and_keeps_optional_unknown() {
    let mut fixture = Fixture::new();
    let first = fixture.validate(&mut fixture.host());
    assert!(first.ready, "{first:?}");
    assert_eq!(
        first.observed_path.process_conformance,
        decapod::core::validation_rules::RuleVerdict::Unverifiable
    );
    fixture.proof.observed_path = Some(decapod::core::trajectory::path::Policy {
        schema_version: "1.0.0".into(),
        scope: "native_proof_calls".into(),
        required: true,
    });
    fixture.save_config();
    fixture.commit("candidate proposes a required native path policy");
    blocked(
        &fixture.validate(&mut fixture.host()),
        "OBSERVED_PATH_POLICY_NOT_ACCEPTED",
    );
    fixture.accept_upstream();
    let mut host = fixture.host();
    host.unobserved_execution = true;
    let missing = fixture.validate(&mut host);
    assert!(!missing.ready, "{missing:?}");
    assert!(
        missing.proof_ready,
        "actual artifact suite is green: {missing:?}"
    );
    assert!(missing.observed_path.required);
    assert_eq!(
        missing.observed_path.process_conformance,
        decapod::core::validation_rules::RuleVerdict::Unverifiable
    );
    let directory = missing.evidence_path.unwrap();
    assert!(directory.join("observations.json").is_file());
    assert!(
        !directory
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
    // Separate scripted acceptance of optional observation; the old required
    // result remains negative and cannot be reinterpreted as the new decision.
    fixture.proof.observed_path.as_mut().unwrap().required = false;
    fixture.save_config();
    fixture.commit("target proposes optional native observation coverage");
    blocked(
        &fixture.validate(&mut fixture.host()),
        "OBSERVED_PATH_POLICY_NOT_ACCEPTED",
    );
    fixture.accept_upstream();
    let mut host = fixture.host();
    host.unobserved_execution = true;
    let optional = fixture.validate(&mut host);
    assert!(optional.ready, "{optional:?}");
    assert!(!optional.observed_path.required);
    assert_eq!(
        optional.observed_path.process_conformance,
        decapod::core::validation_rules::RuleVerdict::Unverifiable
    );
    assert!(directory.join("observed-path.json").is_file());
}

#[test]
fn required_observed_path_rejects_forged_trajectory_and_unobserved_remote_carrier() {
    let mut fixture = Fixture::new();
    fixture.proof.observed_path = Some(decapod::core::trajectory::path::Policy {
        schema_version: "1.0.0".into(),
        scope: "native_proof_calls".into(),
        required: true,
    });
    fixture.save_config();
    fixture.commit("accept required path observation policy");
    fixture.accept_upstream();

    // Forge trajectory.checks=passed, forged proof_refs, and a forged sections.observed_path
    // claim inside governance.json without an adapter-owned witness (#1070 / #1767).
    let gov_path = fixture.options.root.join(".decapod/governance.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&gov_path).unwrap()).unwrap();
    doc["sections"]["trajectory"]["checks"] = serde_json::json!([
        {"name": "smoke", "status": "passed", "proof_refs": ["forged:digest:0000"]}
    ]);
    doc["sections"]["observed_path"] = serde_json::json!({
        "schema_version": "1.0.0",
        "scope": "native_proof_calls",
        "process_conformance": "pass",
        "observation_coverage": "pass",
        "reason": "forged self-reported witness"
    });
    fs::write(&gov_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    fixture.commit("forge trajectory checks and observed_path in governance");

    let mut host = fixture.host();
    host.unobserved_execution = true;
    let report = fixture.validate(&mut host);
    assert!(!report.ready, "{report:?}");
    assert!(
        report.proof_ready,
        "artifact suite passed while required path witness stayed absent: {report:?}"
    );
    assert!(report.observed_path.required);
    assert_eq!(
        report.observed_path.process_conformance,
        decapod::core::validation_rules::RuleVerdict::Unverifiable
    );
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b.detail.contains("OBSERVED_PATH_NOT_PROVEN")),
        "{report:?}"
    );
    let directory = report.evidence_path.unwrap();
    assert!(
        !directory
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
}

#[test]
fn python_permission_does_not_relax_the_existing_strict_native_capability() {
    let fixture = Fixture::new();
    let mut host = fixture.host();
    host.force_strict_capability = true;
    blocked(&fixture.validate(&mut host), "interpreter");
}

#[test]
fn repository_local_profile_cannot_claim_buildkite_provider_execution() {
    let mut fixture = Fixture::new();
    fixture.proof.validation_buildkite_preflights = true;
    fixture.save_config();
    fixture.commit("request unsupported provider");
    let mut host = fixture.host();
    blocked(
        &fixture.validate(&mut host),
        "REPOSITORY_PROFILE_PROVIDER_UNSUPPORTED",
    );
    assert_eq!(host.selections, 0);
}

#[test]
fn public_dispatch_selects_repository_host_before_reading_a_cargo_manifest() {
    // This guards the public CLI/RPC routing seam separately from the real
    // runtime execution above; it is not represented as a CLI end-to-end run.
    let source = include_str!("../src/decapod/lib.rs");
    let body = source
        .split_once("fn run_current_workbranch_readiness_with(")
        .unwrap()
        .1
        .split_once("\nfn ")
        .unwrap()
        .0;
    let repository_host = body
        .find("runtime::repository_host::RepositoryHost::new(")
        .unwrap();
    let cargo_manifest = body.find("workspace_root.join(\"Cargo.toml\")").unwrap();
    assert!(repository_host < cargo_manifest);
    assert!(body[repository_host..cargo_manifest].contains("return Ok(report)"));
}

#[test]
fn malformed_accepted_configuration_is_not_treated_as_first_adoption() {
    let fixture = Fixture::with_accepted_config(Some("[proof.required_profile\nid = 'broken'\n"));
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(!report.ready, "{report:?}");
    assert!(!report.blockers.is_empty());
    assert_eq!(host.selections, 0);
    assert_eq!(host.execution_attempts, 0);
}

#[test]
fn configuration_change_after_successful_execution_invalidates_readiness() {
    let fixture = Fixture::new();
    let mut host = fixture.host();
    host.change_config_after_execution = true;
    let report = fixture.validate(&mut host);
    assert!(!report.ready, "{report:?}");
    assert_eq!(host.execution_attempts, 1);
    let directory = report.evidence_path.unwrap();
    assert!(
        !directory
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(directory.join("observations.json")).unwrap()).unwrap();
    assert_eq!(evidence.results.len(), 2);
    assert!(evidence.results.iter().all(|result| matches!(
        result.observation,
        Observation::Executed {
            conclusion: Conclusion::Success,
            exit_code: Some(0),
            ..
        },
    )));
}

#[test]
fn two_isolated_worktrees_require_combined_candidate_validation_and_target_freshness() {
    use consumer_readiness_fixture::CONFIG;
    use decapod::core::bounded_process::Cancellation;
    use decapod::core::todo::{self, ClaimMode, TodoCommand};
    use std::path::Path;

    let mut fixture = Fixture::new();
    let main_repo = fixture.options.root.clone();

    // A second, executable interface invariant shares the same accepted check
    // and combined-worktree setup: positional-only producer and keyword caller
    // changes each work with the baseline, but are incompatible together.
    fs::write(
        main_repo.join("producer.py"),
        "def identity(value):\n    return value\n",
    )
    .unwrap();
    fs::write(main_repo.join("consumer.py"), "assert identity(7) == 7\n").unwrap();

    // Establish a shared semantic invariant across two regions of `shared_contract.py`:
    // LEFT_DELTA + RIGHT_DELTA <= 1. Each isolated agent edit satisfies the invariant
    // on its own branch, while a clean textual merge violates it until reconciled.
    fs::write(
        main_repo.join("shared_contract.py"),
        "LEFT_DELTA = 0\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    fs::write(
        main_repo.join("scripts/check_source.py"),
        "import os\nassert not os.path.exists('Cargo.toml')\nassert open('payload.txt').read() == 'ready\\n', 'consumer source is invalid'\nns = {}\nexec(open('shared_contract.py').read(), ns)\nassert ns['LEFT_DELTA'] + ns['RIGHT_DELTA'] <= 1, 'combined concurrency budget exceeded'\nexec(compile(open('producer.py').read(), 'producer.py', 'exec'), ns)\nexec(compile(open('consumer.py').read(), 'consumer.py', 'exec'), ns)\nassert not os.path.realpath(os.getcwd()).startswith(os.path.realpath(os.environ['FIXTURE_WORKTREE'])), 'proof used mutable worktree'\nassert os.environ['DECAPOD_NATIVE_PROOF_ACTIVE'] == '1'\nassert os.path.isdir(os.environ['HOME'])\nprint('consumer-source-inspected')\n",
    )
    .unwrap();

    fs::write(
        main_repo.join(".gitignore"),
        ".decapod/data/\n.decapod/managed/governance-document.lock\n.decapod/workspaces/\n",
    )
    .unwrap();
    let sources =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default()).unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest = sources.digest().unwrap();
    let root_cfg = toml::Value::try_from(serde_json::json!({
        "schema_version": "1.0.0",
        "init": {"diagram_style": "ascii", "entrypoints": []},
        "repo": {"backend": "sqlite"},
        "proof": fixture.proof,
    }))
    .unwrap();
    fs::write(
        main_repo.join(CONFIG),
        toml::to_string_pretty(&root_cfg).unwrap(),
    )
    .unwrap();
    fixture.commit("add shared semantic invariant to consumer contract");
    git(&main_repo, &["checkout", "main"]);
    git(&main_repo, &["merge", "--ff-only", "consumer-work"]);
    git(&main_repo, &["push", "origin", "main"]);
    git(&main_repo, &["checkout", "consumer-work"]);

    // Provision canonical task store and two overlapping tasks in distinct isolated worktrees.
    let store = main_repo.join(".decapod/data");
    fs::create_dir_all(&store).unwrap();
    todo::initialize_todo_db(&store).unwrap();
    let add_scoped = |title: &str| -> String {
        let cmd = TodoCommand::Add {
            title: title.to_string(),
            description: String::new(),
            tags: String::new(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: r#"paths:["shared_contract.py","producer.py","consumer.py"]"#.to_string(),
            dir: Some(main_repo.to_string_lossy().to_string()),
            priority: "medium".to_string(),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        };
        todo::add_task(&store, &cmd).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let task_a = add_scoped("Agent alpha left-delta slice");
    let task_b = add_scoped("Agent beta right-delta slice");
    assert_eq!(
        todo::claim_task(&store, &task_a, "alpha", ClaimMode::Exclusive).unwrap()["status"],
        "ok"
    );
    let beta_claim = todo::claim_task(&store, &task_b, "beta", ClaimMode::Exclusive).unwrap();
    assert_eq!(beta_claim["status"], "ok");
    assert_eq!(
        beta_claim["result"]["integration_readiness"],
        "combined_candidate_reconciliation_required"
    );

    let wt_alpha_raw = main_repo.join(".decapod/workspaces/wt-alpha");
    let wt_beta_raw = main_repo.join(".decapod/workspaces/wt-beta");
    fs::create_dir_all(wt_alpha_raw.parent().unwrap()).unwrap();
    let branch_alpha = format!("agent/alpha/{task_a}-left");
    let branch_beta = format!("agent/beta/{task_b}-right");
    git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch_alpha,
            wt_alpha_raw.to_str().unwrap(),
            "main",
        ],
    );
    git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch_beta,
            wt_beta_raw.to_str().unwrap(),
            "main",
        ],
    );
    let wt_alpha = wt_alpha_raw.canonicalize().unwrap();
    let wt_beta = wt_beta_raw.canonicalize().unwrap();
    todo::admit_authoring(&store, &wt_alpha, "alpha").unwrap();
    todo::admit_authoring(&store, &wt_beta, "beta").unwrap();

    // Helper to build an isolated Fixture view targeting a specific worktree checkout
    // without mutating `.decapod/config.toml` across branches.
    let make_wt_options = |wt: &Path, suffix: &str| -> (runtime::Options, Fixture) {
        let mut opts = fixture.options.clone();
        opts.root = wt.to_path_buf();
        opts.evidence_parent = fixture._storage.path().join(format!("evidence-{suffix}"));
        fs::create_dir_all(&opts.evidence_parent).unwrap();
        let sub_fixture = Fixture {
            _storage: tempfile::tempdir().unwrap(),
            upstream: fixture.upstream.clone(),
            options: opts.clone(),
            proof: fixture.proof.clone(),
        };
        (opts, sub_fixture)
    };

    // 1. Both isolated branches independently validate and pass (`ready == true`).
    fs::write(
        wt_alpha.join("shared_contract.py"),
        "LEFT_DELTA = 1\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    fs::write(
        wt_alpha.join("producer.py"),
        "def identity(value, /):\n    return value\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "shared_contract.py", "producer.py"]);
    git(&wt_alpha, &["commit", "-m", "alpha isolated change"]);
    let (_, alpha_fixture) = make_wt_options(&wt_alpha, "alpha-1");
    let mut alpha_host = LocalHost::new(&alpha_fixture, false);
    let alpha_report = alpha_fixture.validate(&mut alpha_host);
    assert!(alpha_report.ready, "{alpha_report:?}");

    fs::write(
        wt_beta.join("shared_contract.py"),
        "LEFT_DELTA = 0\n\n\nRIGHT_DELTA = 1\n",
    )
    .unwrap();
    fs::write(
        wt_beta.join("consumer.py"),
        "assert identity(value=7) == 7\n",
    )
    .unwrap();
    git(&wt_beta, &["add", "shared_contract.py", "consumer.py"]);
    git(&wt_beta, &["commit", "-m", "beta isolated change"]);
    let (_, beta_fixture) = make_wt_options(&wt_beta, "beta-1");
    let mut beta_host = LocalHost::new(&beta_fixture, false);
    let beta_report = beta_fixture.validate(&mut beta_host);
    assert!(beta_report.ready, "{beta_report:?}");

    // 2. Clean textual Git merge into `wt_alpha` breaks the combined semantic invariant:
    //    `runtime::validate` MUST fail (`ready == false`) with no readiness receipt.
    git(&wt_alpha, &["merge", "--no-edit", &branch_beta]);
    let (_, merged_fixture) = make_wt_options(&wt_alpha, "alpha-merged-broken");
    let mut merged_host = LocalHost::new(&merged_fixture, false);
    let merged_report = merged_fixture.validate(&mut merged_host);
    assert!(
        !merged_report.ready,
        "semantically broken combined candidate must not pass readiness: {merged_report:?}"
    );
    let merged_dir = merged_report.evidence_path.unwrap();
    assert!(
        !merged_dir
            .join("completion/native-readiness-receipt.json")
            .exists(),
        "failed combined candidate must not emit a readiness receipt"
    );

    // 3. Repairing the numeric invariant cannot hide the incompatible interface.
    fs::write(
        wt_alpha.join("shared_contract.py"),
        "LEFT_DELTA = 1\n\n\nRIGHT_DELTA = 0\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "shared_contract.py"]);
    git(
        &wt_alpha,
        &["commit", "-m", "reconcile combined candidate invariant"],
    );
    let (_, incompatible_fixture) = make_wt_options(&wt_alpha, "alpha-interface-mismatch");
    let incompatible = incompatible_fixture.validate(&mut incompatible_fixture.host());
    assert!(!incompatible.ready, "{incompatible:?}");
    let mismatch_dir = incompatible.evidence_path.as_ref().unwrap();
    let stderr = [0, 1]
        .map(|index| {
            fs::read_to_string(mismatch_dir.join(format!("native-{index}.stderr"))).unwrap()
        })
        .join("\n");
    assert!(stderr.contains("positional-only"), "{stderr}");
    assert!(
        !mismatch_dir
            .join("completion/native-readiness-receipt.json")
            .exists()
    );
    fs::write(
        wt_alpha.join("producer.py"),
        "def identity(value):\n    return value\n",
    )
    .unwrap();
    git(&wt_alpha, &["add", "producer.py"]);
    git(
        &wt_alpha,
        &[
            "commit",
            "-m",
            "restore accepted producer-consumer compatibility",
        ],
    );
    let (_, reconciled_fixture) = make_wt_options(&wt_alpha, "alpha-reconciled");
    let mut reconciled_host = LocalHost::new(&reconciled_fixture, false);
    let reconciled_report = reconciled_fixture.validate(&mut reconciled_host);
    assert!(reconciled_report.ready, "{reconciled_report:?}");
    assert!(
        reconciled_report
            .evidence_path
            .unwrap()
            .join("completion/native-readiness-receipt.json")
            .is_file()
    );

    // 4. Advancing upstream `refs/heads/main` invalidates prior readiness until re-integrated.
    git(&main_repo, &["checkout", "main"]);
    git(
        &main_repo,
        &[
            "commit",
            "--allow-empty",
            "-m",
            "upstream accepted target advance",
        ],
    );
    git(&main_repo, &["push", "origin", "main"]);

    let (_, stale_target_fixture) = make_wt_options(&wt_alpha, "alpha-stale-target");
    let mut stale_target_host = LocalHost::new(&stale_target_fixture, false);
    let stale_target_report = stale_target_fixture.validate(&mut stale_target_host);
    assert!(
        !stale_target_report.ready,
        "advancing upstream target must invalidate candidate readiness until rebased/merged: {stale_target_report:?}"
    );

    // Fetching and merging the new upstream `origin/main` + revalidating succeeds again.
    git(&wt_alpha, &["fetch", "origin", "main"]);
    git(&wt_alpha, &["merge", "--no-edit", "origin/main"]);
    let (_, refreshed_fixture) = make_wt_options(&wt_alpha, "alpha-refreshed-target");
    let mut refreshed_host = LocalHost::new(&refreshed_fixture, false);
    let refreshed_report = refreshed_fixture.validate(&mut refreshed_host);
    assert!(refreshed_report.ready, "{refreshed_report:?}");
}

fn setup_multi_target_fixture(
    unrelated_missing_executable: bool,
) -> (Fixture, &'static str, &'static str) {
    use decapod::core::native_proof::NativePlatform;
    use decapod::core::proof::ProofDef;
    use decapod::core::repository_profile::{DeploymentTargetContract, RepositoryExecution};
    use std::collections::BTreeMap;

    let mut fixture = Fixture::new();
    let current_platform =
        repository_profile::platform_key(NativePlatform::current().unwrap()).unwrap();
    let other_platform = if current_platform.starts_with("linux") {
        "macos-aarch64"
    } else {
        "linux-x86_64"
    };
    let real_exec = fixture
        .proof
        .repository_contract
        .as_ref()
        .unwrap()
        .executions["inspect-source"]
        .clone();
    let unrelated_exec = if unrelated_missing_executable {
        RepositoryExecution {
            program: "/nonexistent/foreign-host-only-tool".into(),
            toolchain_files: BTreeMap::from([(
                "foreign-runtime".into(),
                "/nonexistent/foreign-runtime".into(),
            )]),
            platforms: BTreeMap::new(),
            environment: BTreeMap::new(),
            directory: ".".into(),
            timeout_seconds: 10,
        }
    } else {
        real_exec.clone()
    };
    let unrelated_cmd = if unrelated_missing_executable {
        "/nonexistent/foreign-host-only-tool".to_string()
    } else {
        real_exec.program.clone()
    };

    fixture.proof.commands = vec![
        ProofDef {
            name: "check-active".into(),
            command: real_exec.program.clone(),
            args: ["-I", "-S", "-B", "-c", "print('active-target-ok')"]
                .map(str::to_owned)
                .into(),
            description: "Active target check".into(),
            required: true,
        },
        ProofDef {
            name: "check-shared".into(),
            command: real_exec.program.clone(),
            args: ["-I", "-S", "-B", "-c", "print('shared-target-ok')"]
                .map(str::to_owned)
                .into(),
            description: "Shared dependency check".into(),
            required: true,
        },
        ProofDef {
            name: "check-unrelated".into(),
            command: unrelated_cmd,
            args: ["-I", "-S", "-B", "-c", "print('unrelated-target-ok')"]
                .map(str::to_owned)
                .into(),
            description: "Unrelated platform target check".into(),
            required: true,
        },
    ];
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    contract.executions = BTreeMap::from([
        ("check-active".into(), real_exec.clone()),
        ("check-shared".into(), real_exec),
        ("check-unrelated".into(), unrelated_exec),
    ]);
    contract.source_coverage[0].commands = vec![
        "check-active".into(),
        "check-shared".into(),
        "check-unrelated".into(),
    ];
    contract.targets = BTreeMap::from([
        (
            "shared".into(),
            DeploymentTargetContract {
                commands: vec!["check-shared".into()],
                depends_on: vec![],
                shared_inputs: vec!["shared/".into()],
                platforms: vec![],
            },
        ),
        (
            "active-host".into(),
            DeploymentTargetContract {
                commands: vec!["check-active".into()],
                depends_on: vec!["shared".into()],
                shared_inputs: vec!["deploy/active/".into()],
                platforms: vec![current_platform.into()],
            },
        ),
        (
            "unrelated-host".into(),
            DeploymentTargetContract {
                commands: vec!["check-unrelated".into()],
                depends_on: vec!["shared".into()],
                shared_inputs: vec!["deploy/unrelated/".into(), "common/shared.txt".into()],
                platforms: vec![other_platform.into()],
            },
        ),
    ]);
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("configure multi-target deployment contract");
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    (fixture, current_platform, other_platform)
}

#[test]
fn selected_target_succeeds_without_unrelated_host_executable_while_full_repo_blocks() {
    let (mut fixture, _, _) = setup_multi_target_fixture(true);
    fs::create_dir_all(fixture.options.root.join("deploy/active")).unwrap();
    fs::write(fixture.options.root.join("deploy/active/app.txt"), "v1\n").unwrap();
    fixture.commit("modify active target only");

    // Full-repository validation (target = None) fails because `check-unrelated`'s
    // foreign-host executable is absent on this machine.
    let mut full_host = fixture.host();
    let full_report = fixture.validate(&mut full_host);
    blocked(&full_report, "MISSING_REQUIRED_PROOF_ADAPTER");
    assert_eq!(full_host.execution_attempts, 0);

    // Target-scoped validation for `active-host` succeeds without needing
    // `unrelated-host`'s absent executable, running only `active-host` + `shared`.
    fixture.options.target = Some("active-host".into());
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert!(report.proof_ready);
    assert!(!report.publication_ready());
    assert_eq!(report.scope, repository_profile::TARGET_READINESS_SCOPE);
    assert_eq!(report.target.as_deref(), Some("active-host"));
    assert_eq!(report.resolved_targets, vec!["active-host", "shared"]);
    assert_eq!(host.execution_attempts, 1);

    let directory = report.evidence_path.unwrap();
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(directory.join("observations.json")).unwrap()).unwrap();
    let executed_jobs: std::collections::BTreeSet<_> = evidence
        .results
        .iter()
        .map(|r| r.key.job.as_str())
        .collect();
    assert_eq!(
        executed_jobs,
        std::collections::BTreeSet::from(["check-active", "check-shared"])
    );
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(directory.join("completion/native-readiness-receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["scope"], repository_profile::TARGET_READINESS_SCOPE);
    assert_eq!(receipt["target"], "active-host");
    assert_eq!(
        receipt["resolved_targets"],
        serde_json::json!(["active-host", "shared"])
    );
}

#[test]
fn shared_input_change_expands_affected_target_checks() {
    let (mut fixture, current_platform, _) = setup_multi_target_fixture(false);
    // Allow `unrelated-host` to run on the current platform so we can observe
    // its check executing when its `shared_inputs` path changes.
    fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .targets
        .get_mut("unrelated-host")
        .unwrap()
        .platforms = vec![current_platform.into()];
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("enable sibling target on current executor");
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);

    fs::create_dir_all(fixture.options.root.join("common")).unwrap();
    fs::write(fixture.options.root.join("common/shared.txt"), "changed\n").unwrap();
    fixture.commit("modify shared input impacting sibling target");

    fixture.options.target = Some("active-host".into());
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert_eq!(
        report.resolved_targets,
        vec!["active-host", "shared", "unrelated-host"]
    );
    let evidence: SuiteEvidence = serde_json::from_slice(
        &fs::read(report.evidence_path.unwrap().join("observations.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(evidence.results.len(), 3);
}

#[test]
fn unknown_target_cycle_and_incompatible_executor_fail_closed() {
    // 1. Unknown target fails closed before selection/execution.
    let (mut fixture, _, _) = setup_multi_target_fixture(false);
    fixture.options.target = Some("nonexistent-target".into());
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "UNKNOWN_DEPLOYMENT_TARGET");
    assert_eq!(host.selections, 0);
    assert_eq!(host.execution_attempts, 0);

    // 2. Incompatible platform executor for the selected target fails closed.
    fixture.options.target = Some("unrelated-host".into());
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "INCOMPATIBLE_TARGET_EXECUTOR");
    assert_eq!(host.execution_attempts, 0);

    // 3. Shared input expanding into an incompatible target fails closed.
    fs::create_dir_all(fixture.options.root.join("common")).unwrap();
    fs::write(fixture.options.root.join("common/shared.txt"), "changed\n").unwrap();
    fixture.commit("touch shared input owned by incompatible host target");
    fixture.options.target = Some("active-host".into());
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "INCOMPATIBLE_TARGET_EXECUTOR");
    assert_eq!(host.execution_attempts, 0);

    // 4. Even an exact approval cannot make a cyclic dependency executable.
    let (mut cycle_fixture, _, _) = setup_multi_target_fixture(false);
    accept_current_on_main(&cycle_fixture);
    cycle_fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .targets
        .get_mut("shared")
        .unwrap()
        .depends_on
        .push("active-host".into());
    cycle_fixture.review_commands();
    save_full_config(&cycle_fixture);
    cycle_fixture.commit("introduce cyclic target dependency");
    let id = transition_id_for_fixture(&cycle_fixture);
    approve_transition_with_caller(&cycle_fixture.options.root, &id, "operator", 900).unwrap();
    cycle_fixture.options.target = Some("active-host".into());
    let mut host = cycle_fixture.host();
    blocked(
        &cycle_fixture.validate(&mut host),
        "DEPLOYMENT_TARGET_CYCLE",
    );
    assert_eq!(host.selections, 0);
    assert_eq!(host.execution_attempts, 0);
}

#[test]
fn target_scoped_receipt_is_rejected_for_full_repo_mismatched_target_and_stale_sha() {
    let (mut fixture, _, _) = setup_multi_target_fixture(true);
    fixture.options.target = Some("active-host".into());
    let head = git(&fixture.options.root, &["rev-parse", "HEAD"]);
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert!(!report.publication_ready());
    let directory = report.evidence_path.unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(directory.join("completion/native-readiness-receipt.json")).unwrap(),
    )
    .unwrap();

    // Valid for the exact candidate SHA and selected target.
    runtime::verify_native_receipt_scope(&receipt, &head, Some("active-host")).unwrap();

    // Rejected for full-repository PR readiness.
    let err = runtime::verify_native_receipt_scope(&receipt, &head, None).unwrap_err();
    assert!(
        err.to_string().contains("TARGET_RECEIPT_FOR_FULL_REPO"),
        "{err}"
    );

    // Rejected for an unrelated target.
    let err =
        runtime::verify_native_receipt_scope(&receipt, &head, Some("unrelated-host")).unwrap_err();
    assert!(err.to_string().contains("TARGET_RECEIPT_MISMATCH"), "{err}");

    // Rejected for a different candidate SHA.
    let err = runtime::verify_native_receipt_scope(&receipt, &"0".repeat(40), Some("active-host"))
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("NATIVE_RECEIPT_CANDIDATE_MISMATCH"),
        "{err}"
    );
}

#[test]
fn candidate_cannot_weaken_or_remove_accepted_deployment_targets() {
    for defect in [
        "remove-target",
        "remove-command",
        "remove-depends-on",
        "narrow-shared-inputs",
        "change-platforms",
    ] {
        let (mut fixture, current_platform, _) = setup_multi_target_fixture(false);
        let contract = fixture.proof.repository_contract.as_mut().unwrap();
        match defect {
            "remove-target" => {
                contract.targets.remove("unrelated-host");
            }
            "remove-command" => {
                contract
                    .targets
                    .get_mut("active-host")
                    .unwrap()
                    .commands
                    .clear();
                contract
                    .targets
                    .get_mut("active-host")
                    .unwrap()
                    .commands
                    .push("check-shared".into());
            }
            "remove-depends-on" => {
                contract
                    .targets
                    .get_mut("active-host")
                    .unwrap()
                    .depends_on
                    .clear();
            }
            "narrow-shared-inputs" => {
                contract
                    .targets
                    .get_mut("unrelated-host")
                    .unwrap()
                    .shared_inputs
                    .retain(|p| p != "common/shared.txt");
            }
            "change-platforms" => {
                contract
                    .targets
                    .get_mut("unrelated-host")
                    .unwrap()
                    .platforms = vec![current_platform.into()];
            }
            _ => unreachable!(),
        }
        fixture.review_commands();
        fixture.save_config();
        fixture.commit("weaken accepted deployment target contract");
        fixture.options.target = Some("active-host".into());
        let mut host = fixture.host();
        blocked(
            &fixture.validate(&mut host),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
        );
        assert_eq!(host.selections, 0, "{defect}");
        assert_eq!(host.execution_attempts, 0, "{defect}");
    }
}

fn save_full_config(fixture: &Fixture) {
    let config = toml::Value::try_from(serde_json::json!({
        "schema_version": "1.0.0",
        "init": {"diagram_style": "ascii", "entrypoints": []},
        "repo": {"base_branch": "main"},
        "proof": fixture.proof,
    }))
    .unwrap();
    fs::write(
        fixture
            .options
            .root
            .join(consumer_readiness_fixture::CONFIG),
        toml::to_string_pretty(&config).unwrap(),
    )
    .unwrap();
}

fn accept_current_on_main(fixture: &Fixture) {
    save_full_config(fixture);
    if !git(&fixture.options.root, &["status", "--porcelain"]).is_empty() {
        fixture.commit("record full canonical config for accepted policy");
    }
    let work_branch = git(
        &fixture.options.root,
        &["rev-parse", "--abbrev-ref", "HEAD"],
    );
    git(&fixture.options.root, &["checkout", "main"]);
    git(&fixture.options.root, &["merge", "--ff-only", &work_branch]);
    git(&fixture.options.root, &["push", "origin", "main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    git(&fixture.options.root, &["checkout", &work_branch]);
}

fn transition_id_for_fixture(fixture: &Fixture) -> String {
    let base_sha = git(
        &fixture.options.root,
        &["rev-parse", "refs/remotes/origin/main"],
    );
    let head_sha = git(&fixture.options.root, &["rev-parse", "HEAD"]);
    let accepted_toml = git(
        &fixture.options.root,
        &["show", "refs/remotes/origin/main:.decapod/config.toml"],
    );
    let accepted = runtime::proof_configuration(accepted_toml.as_bytes()).unwrap();
    let accepted_src = accepted
        .required_profile
        .as_ref()
        .unwrap()
        .reviewed_sources_digest
        .as_str();
    let candidate_src = fixture
        .proof
        .required_profile
        .as_ref()
        .unwrap()
        .reviewed_sources_digest
        .as_str();
    let accepted_cmd = accepted
        .repository_contract
        .as_ref()
        .map(|contract| contract.reviewed_commands_digest.as_str())
        .unwrap_or("");
    let candidate_cmd = fixture
        .proof
        .repository_contract
        .as_ref()
        .unwrap()
        .reviewed_commands_digest
        .as_str();
    repository_profile::repo_policy_transition_id(
        &base_sha,
        &head_sha,
        accepted_src,
        candidate_src,
        accepted_cmd,
        candidate_cmd,
    )
    .unwrap()
}

fn approve_transition_with_caller(
    repo_root: &std::path::Path,
    transition_id: &str,
    caller: &str,
    expires_in_seconds: u64,
) -> Result<String, String> {
    use clap::Parser;
    use decapod::core::store::{Store, StoreKind};
    use decapod::plugins::policy::{PolicyCli, list_approvals, run_policy_cli_as};

    let data_root = repo_root.join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    let ttl = expires_in_seconds.to_string();
    run_policy_cli_as(
        &store,
        PolicyCli::try_parse_from([
            "policy",
            "approve",
            "--id",
            transition_id,
            "--scope",
            repository_profile::POLICY_TRANSITION_SCOPE,
            "--expires-in-seconds",
            &ttl,
        ])
        .unwrap(),
        caller,
    )
    .map_err(|e| e.to_string())?;
    let approvals = list_approvals(&store).map_err(|e| e.to_string())?;
    Ok(approvals
        .into_iter()
        .rev()
        .find(|row| {
            row.action_id == transition_id
                && row.scope == repository_profile::POLICY_TRANSITION_SCOPE
        })
        .expect("approved transition row must exist")
        .approval_id)
}

#[test]
fn strengthened_verifier_script_validates_autonomously_via_dual_root_2294_1949() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);

    let script = fixture.options.root.join("scripts/check_source.py");
    let original = fs::read_to_string(&script).unwrap();
    fs::write(
        script,
        format!("{original}print('upgraded-source-check-executed')\n"),
    )
    .unwrap();
    let new_src = runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
        .unwrap()
        .digest()
        .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest = new_src;
    save_full_config(&fixture);
    fixture.commit("strengthen check script and reconcile reviewed_sources_digest");

    // Zero human approval ceremony: dual-root local verification runs Pass 1
    // (accepted-base verifier overlay) AND Pass 2 (pure candidate contract).
    let mut host = fixture.host();
    let validated = fixture.validate(&mut host);
    assert!(validated.ready, "{validated:?}");
    assert!(validated.proof_ready);
    assert_eq!(validated.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
    let dir = validated.evidence_path.unwrap();
    assert!(
        dir.join("dual-root-base-0.diagnostic.json").is_file(),
        "Pass 1 accepted-base verifier diagnostic must be recorded"
    );
    assert!(
        dir.join("completion/native-readiness-receipt.json")
            .is_file()
    );
    let stdout = [0, 1]
        .map(|i| fs::read_to_string(dir.join(format!("native-{i}.stdout"))).unwrap())
        .join("\n");
    assert!(stdout.contains("upgraded-source-check-executed"));
}

#[test]
fn unreferenced_packaging_script_validates_without_manual_transition_approval() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);

    // Add a packaging helper under scripts/ that is NOT referenced by
    // proof.commands or workflows. Reconciling reviewed_sources_digest
    // must validate and execute the unchanged proof suite directly (BaseVerifierIntact).
    fs::write(
        fixture.options.root.join("scripts/package-dmg.sh"),
        "#!/bin/sh\necho package-dmg\n",
    )
    .unwrap();
    let new_src = runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
        .unwrap()
        .digest()
        .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest = new_src;
    save_full_config(&fixture);
    fixture.commit("add unreferenced packaging script and reconcile reviewed_sources_digest");

    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready && report.proof_ready, "{report:?}");
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
    let dir = report.evidence_path.unwrap();
    assert!(
        !dir.join("dual-root-base-0.diagnostic.json").exists(),
        "unreferenced script must stay Mode 1 BaseVerifierIntact without Pass 1 overlay"
    );
}

#[test]
fn non_weakening_manifest_additions_validate_autonomously_2294_1949() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);

    fs::write(
        fixture.options.root.join("Dockerfile"),
        "FROM debian:bookworm-slim\n",
    )
    .unwrap();
    fs::write(
        fixture.options.root.join("release-plz.toml"),
        "[workspace]\npr_labels = [\"release\"]\n",
    )
    .unwrap();
    fs::write(
        fixture.options.root.join("pyproject.toml"),
        "[project]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let updated_src =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest = updated_src;
    save_full_config(&fixture);
    fixture.commit("add Dockerfile, release-plz.toml, and pyproject.toml");

    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready && report.proof_ready, "{report:?}");
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
}

#[test]
fn timeout_increase_validates_autonomously_while_command_arg_mutation_fails_closed_2294_1949() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);

    // 1. Increasing timeout_seconds while keeping command & args intact succeeds autonomously!
    fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .get_mut("inspect-second")
        .unwrap()
        .timeout_seconds = 20;
    fixture.review_commands();
    save_full_config(&fixture);
    fixture.commit("increase execution timeout_seconds monotonically");

    let mut host = fixture.host();
    let ok_report = fixture.validate(&mut host);
    assert!(ok_report.ready && ok_report.proof_ready, "{ok_report:?}");
    assert_eq!(host.execution_attempts, 1);

    // 2. Altering accepted command args fails closed unconditionally (even if a legacy approval row exists)!
    let command = fixture
        .proof
        .commands
        .iter_mut()
        .find(|c| c.name == "inspect-second")
        .unwrap();
    command.args = ["-I", "-S", "-B", "-c", "print('altered-args-bypass')"]
        .map(str::to_owned)
        .into();
    fixture.review_commands();
    save_full_config(&fixture);
    fixture.commit("attempt altering accepted command args");

    let transition_id = transition_id_for_fixture(&fixture);
    let _ = approve_transition_with_caller(&fixture.options.root, &transition_id, "operator", 900);
    let mut host = fixture.host();
    let blocked_report = fixture.validate(&mut host);
    blocked(&blocked_report, "ACCEPTED_REPOSITORY_CONTRACT_CHANGED");
    assert_eq!(
        blocked_report.agent_guidance.next_action,
        "repair_repository_contract_and_revalidate"
    );
    assert_eq!(host.selections, 0);
}

#[test]
fn single_platform_to_platform_map_validates_autonomously_when_host_preserved_2294_1949() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);
    let platform = convert_fixture_to_per_platform(&mut fixture);

    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready && report.proof_ready, "{report:?}");
    assert_eq!(host.execution_attempts, 1);
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert!(repository_profile::is_valid_platform_key(&platform));

    // Subsequent commits continue validating autonomously without per-SHA re-approval ceremonies!
    fs::write(fixture.options.root.join("extra.txt"), "new head\n").unwrap();
    fixture.commit("advance head after platform migration");
    let mut host = fixture.host();
    let report2 = fixture.validate(&mut host);
    assert!(report2.ready && report2.proof_ready, "{report2:?}");
    assert_eq!(host.execution_attempts, 1);
}

#[test]
fn additive_target_map_validates_autonomously_and_preserves_receipt_scope_2294_1949() {
    use decapod::core::native_proof::NativePlatform;
    use decapod::core::repository_profile::DeploymentTargetContract;

    let mut fixture = Fixture::new();
    let platform = repository_profile::platform_key(NativePlatform::current().unwrap()).unwrap();
    let first = fixture.proof.commands[0].name.clone();
    let second = fixture.proof.commands[1].name.clone();
    for commands in [vec![first.clone()], vec![first, second]] {
        accept_current_on_main(&fixture);
        fixture
            .proof
            .repository_contract
            .as_mut()
            .unwrap()
            .targets
            .insert(
                "active-host".into(),
                DeploymentTargetContract {
                    commands: commands.clone(),
                    depends_on: vec![],
                    shared_inputs: vec![],
                    platforms: vec![platform.into()],
                },
            );
        fixture.review_commands();
        save_full_config(&fixture);
        fixture.commit("review additive deployment target command obligations");
        fixture.options.target = Some("active-host".into());

        let mut host = fixture.host();
        let report = fixture.validate(&mut host);
        assert!(report.ready && report.proof_ready, "{report:?}");
        assert!(!report.publication_ready());
        assert_eq!(report.target.as_deref(), Some("active-host"));
        assert_eq!(report.resolved_targets, ["active-host"]);
        assert_eq!(host.execution_attempts, 1);
        let evidence = report.evidence_path.unwrap();
        let suite: SuiteEvidence =
            serde_json::from_slice(&fs::read(evidence.join("observations.json")).unwrap()).unwrap();
        let executed: std::collections::BTreeSet<_> =
            suite.results.iter().map(|result| &result.key.job).collect();
        assert_eq!(executed, commands.iter().collect());
        let receipt: serde_json::Value = serde_json::from_slice(
            &fs::read(evidence.join("completion/native-readiness-receipt.json")).unwrap(),
        )
        .unwrap();
        let head = git(&fixture.options.root, &["rev-parse", "HEAD"]);
        runtime::verify_native_receipt_scope(&receipt, &head, Some("active-host")).unwrap();
        assert!(
            runtime::verify_native_receipt_scope(&receipt, &head, None)
                .unwrap_err()
                .to_string()
                .contains("TARGET_RECEIPT_FOR_FULL_REPO")
        );
    }
}

#[test]
fn dual_root_blocks_broken_code_even_when_candidate_guts_verifier_script_2294_1949() {
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);

    // Attacker breaks payload.txt AND rewrites scripts/check_source.py to exit 0!
    fs::write(fixture.options.root.join("payload.txt"), "corrupted\n").unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        "print('circular-bypass-ok')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("break payload and gut verifier script to exit 0");

    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    blocked(&report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!report.ready && !report.proof_ready);
    assert_eq!(
        report.agent_guidance.next_action,
        "repair_repository_contract_and_revalidate"
    );
    let dir = report.evidence_path.expect("evidence dir");
    assert!(
        dir.join("dual-root-base-0.diagnostic.json").is_file(),
        "failed Pass 1 diagnostic must be retained"
    );
}

#[cfg(unix)]
#[test]
fn dual_root_accepted_base_verifier_materializes_and_verifies_measured_path_2776() {
    use std::os::unix::fs::symlink;

    let find_dual_root_diagnostic = |evidence_dir: &std::path::Path,
                                     job: &str|
     -> serde_json::Value {
        fs::read_dir(evidence_dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("dual-root-base-") && name.ends_with(".diagnostic.json")
                    })
            })
            .map(|path| {
                serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap()
            })
            .find(|diag| diag.pointer("/check/job").and_then(|v| v.as_str()) == Some(job))
            .unwrap_or_else(|| {
                panic!(
                    "missing Pass 1 dual-root diagnostic for command '{job}' in {}",
                    evidence_dir.display()
                )
            })
    };

    let mut fixture = Fixture::new();
    let bin = tempfile::tempdir().unwrap();
    let execution = fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .get_mut("inspect-second")
        .unwrap();
    let helper = std::path::Path::new(&execution.program)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("reviewed python executable must have UTF-8 basename")
        .to_owned();
    symlink(&execution.program, bin.path().join(&helper)).unwrap();
    symlink("/bin/sh", bin.path().join("unrelated")).unwrap();
    execution
        .environment
        .insert("PATH".into(), bin.path().to_string_lossy().into_owned());
    let check = fixture
        .proof
        .commands
        .iter_mut()
        .find(|check| check.name == "inspect-second")
        .unwrap();
    check.args[4].push_str(&format!(
        r#"
import os, shutil, subprocess
assert os.listdir(os.environ["PATH"]) == [{helper:?}]
assert shutil.which("unrelated") is None
assert subprocess.check_output([{helper:?}, "-I", "-S", "-B", "-c", "print(42)"]).strip() == b"42"
if os.path.exists("remove-helper.txt"):
    os.unlink(os.path.join(os.environ["PATH"], {helper:?}))
elif os.path.exists("retarget-helper.txt"):
    link = os.path.join(os.environ["PATH"], {helper:?})
    os.unlink(link)
    os.symlink("/bin/sh", link)
"#
    ));
    fixture.review_commands();
    accept_current_on_main(&fixture);

    // 1. Strengthening the first verifier triggers Dual-Root Pass 1 + Pass 2.
    // The unchanged second check must resolve its approved measured helper on PATH
    // while unrelated executables in the shared directory stay absent.
    let script = fixture.options.root.join("scripts/check_source.py");
    let original = fs::read_to_string(&script).unwrap();
    fs::write(
        &script,
        format!("{original}print('upgraded-source-check-2776')\n"),
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("strengthen first verifier to trigger dual-root measured PATH pass");

    let mut host = fixture.host();
    let validated = fixture.validate(&mut host);
    assert!(validated.ready && validated.proof_ready, "{validated:?}");
    assert_eq!(validated.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
    let dir = validated.evidence_path.expect("evidence dir");
    let pass1_second = find_dual_root_diagnostic(&dir, "inspect-second");
    assert_eq!(pass1_second["pass"], "accepted_base_verifier_overlay");
    assert_eq!(pass1_second["exit_code"], 0);
    assert_eq!(pass1_second["termination"], "exited");
    assert!(pass1_second["error"].is_null(), "{pass1_second:?}");
    assert!(
        dir.join("completion/native-readiness-receipt.json")
            .is_file()
    );
    let pass2_stdout = [0, 1]
        .map(|i| fs::read_to_string(dir.join(format!("native-{i}.stdout"))).unwrap())
        .join("\n");
    assert!(pass2_stdout.contains("upgraded-source-check-2776"));

    // 2. Removing the approved scratch link and exiting 0 must still fail Pass 1
    // and retain the failed diagnostic bound to inspect-second.
    fs::write(fixture.options.root.join("remove-helper.txt"), "remove").unwrap();
    fixture.commit("remove measured helper link during Pass 1 while exiting 0");
    let mut host = fixture.host();
    let removed = fixture.validate(&mut host);
    blocked(&removed, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!removed.ready && !removed.proof_ready);
    assert_eq!(host.execution_attempts, 1);
    let removed_dir = removed.evidence_path.expect("evidence dir");
    let removed_diag = find_dual_root_diagnostic(&removed_dir, "inspect-second");
    assert_eq!(removed_diag["exit_code"], 0);
    assert_eq!(removed_diag["termination"], "exited");
    assert!(
        removed_diag["error"]
            .as_str()
            .is_some_and(|err| err.contains("measured PATH link missing")),
        "{removed_diag:?}"
    );
    assert!(bin.path().join(&helper).exists());

    // 3. Retargeting the approved scratch link and exiting 0 must also fail Pass 1
    // with a retained diagnostic while leaving the shared installation untouched.
    fs::remove_file(fixture.options.root.join("remove-helper.txt")).unwrap();
    fs::write(fixture.options.root.join("retarget-helper.txt"), "retarget").unwrap();
    fixture.commit("retarget measured helper link during Pass 1 while exiting 0");
    let mut host = fixture.host();
    let retargeted = fixture.validate(&mut host);
    blocked(&retargeted, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!retargeted.ready && !retargeted.proof_ready);
    assert_eq!(host.execution_attempts, 1);
    let retargeted_dir = retargeted.evidence_path.expect("evidence dir");
    let retargeted_diag = find_dual_root_diagnostic(&retargeted_dir, "inspect-second");
    assert_eq!(retargeted_diag["exit_code"], 0);
    assert_eq!(retargeted_diag["termination"], "exited");
    assert!(
        retargeted_diag["error"]
            .as_str()
            .is_some_and(|err| err.contains("measured PATH link changed")),
        "{retargeted_diag:?}"
    );
    assert!(bin.path().join(&helper).exists());

    // 4. Negative control: broken candidate code with a weakened candidate verifier
    // still fails Pass 1 cleanly.
    fs::remove_file(fixture.options.root.join("retarget-helper.txt")).unwrap();
    fs::write(fixture.options.root.join("payload.txt"), "corrupted\n").unwrap();
    fs::write(&script, "print('weakened-candidate-ok')\n").unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("break candidate payload and weaken verifier script");
    let mut host = fixture.host();
    let broken = fixture.validate(&mut host);
    blocked(&broken, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!broken.ready && !broken.proof_ready);
    let broken_dir = broken.evidence_path.expect("evidence dir");
    let broken_diag = find_dual_root_diagnostic(&broken_dir, "inspect-source");
    assert_ne!(broken_diag["exit_code"], 0, "{broken_diag:?}");
}

#[test]
fn decapod_strict_profile_downgrade_remains_unconditionally_blocked_even_with_approval() {
    let fixture = Fixture::with_accepted_config(Some(&format!(
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n[repo]\nbase_branch = \"main\"\n[proof.required_profile]\nid = {:?}\nreviewed_sources_digest = {:?}\n",
        readiness_profile::REQUIRED_PROFILE,
        format!("sha256:{}", "0".repeat(64)),
    )));
    let config_path = consumer_readiness_fixture::CONFIG;
    assert_eq!(
        git(
            &fixture.options.root,
            &[
                "diff",
                "--name-only",
                "refs/remotes/origin/main",
                "HEAD",
                "--",
                config_path,
            ],
        ),
        config_path,
    );
    let tid = transition_id_for_fixture(&fixture);
    approve_transition_with_caller(&fixture.options.root, &tid, "operator", 900).unwrap();
    let mut host = fixture.host();
    blocked(&fixture.validate(&mut host), "REQUIRED_PROFILE_DOWNGRADE");
    assert_eq!(host.selections, 0);
}

fn convert_fixture_to_per_platform(fixture: &mut Fixture) -> String {
    use decapod::core::native_proof::NativePlatform;
    use decapod::core::repository_profile::{CANONICAL_PLATFORM_KEYS, PlatformExecution};
    use std::collections::BTreeMap;
    use std::path::Path;

    let current_key = repository_profile::platform_key(NativePlatform::current().unwrap())
        .unwrap()
        .to_string();
    let sample_exec = fixture
        .proof
        .repository_contract
        .as_ref()
        .unwrap()
        .executions
        .values()
        .next()
        .unwrap()
        .clone();
    let bin_name = Path::new(&sample_exec.program)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    for command in &mut fixture.proof.commands {
        command.command = bin_name.clone();
    }
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    for execution in contract.executions.values_mut() {
        let host_entry = PlatformExecution {
            program: std::mem::take(&mut execution.program),
            toolchain_files: std::mem::take(&mut execution.toolchain_files),
            environment: BTreeMap::new(),
        };
        let mut platforms = BTreeMap::new();
        for key in CANONICAL_PLATFORM_KEYS {
            if key == current_key {
                platforms.insert(key.to_string(), host_entry.clone());
            } else {
                platforms.insert(
                    key.to_string(),
                    PlatformExecution {
                        program: format!("/nix/store/nonexistent-{key}/bin/{bin_name}"),
                        toolchain_files: BTreeMap::from([(
                            "runtime".into(),
                            format!("/nix/store/nonexistent-{key}/lib/runtime"),
                        )]),
                        environment: BTreeMap::new(),
                    },
                );
            }
        }
        execution.platforms = platforms;
    }
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("configure reviewed per-platform executables");
    current_key
}

#[test]
fn per_platform_contract_selects_and_executes_current_host_native_executable() {
    let mut fixture = Fixture::new();
    let current_key = convert_fixture_to_per_platform(&mut fixture);
    // Also attach an owned runtime closure file to the current host platform entry
    // so before/after measurement covers both the native binary and declared closure.
    let owned_closure = fixture._storage.path().join("owned-host-closure.txt");
    fs::write(&owned_closure, b"reviewed host closure\n").unwrap();
    for execution in fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .values_mut()
    {
        execution
            .platforms
            .get_mut(&current_key)
            .unwrap()
            .toolchain_files
            .insert(
                "owned-host-closure".into(),
                owned_closure
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .into(),
            );
    }
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("add owned host closure to per-platform entry");

    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(report.ready, "{report:?}");
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.scope, repository_profile::READINESS_SCOPE);
    assert_eq!(host.execution_attempts, 1);
    let directory = report.evidence_path.unwrap();
    let evidence: SuiteEvidence =
        serde_json::from_slice(&fs::read(directory.join("observations.json")).unwrap()).unwrap();
    assert_eq!(evidence.results.len(), 2);
    assert!(evidence.results.iter().all(|result| matches!(
        result.observation,
        Observation::Executed {
            conclusion: Conclusion::Success,
            exit_code: Some(0),
            ..
        }
    )));
    assert!(
        directory
            .join("completion/native-readiness-receipt.json")
            .is_file()
    );
}

#[test]
fn per_platform_contract_rejects_missing_host_platform_and_incompatible_native_format() {
    // 1. Missing current host platform fails closed before execution.
    let mut missing_fixture = Fixture::new();
    let current_key = convert_fixture_to_per_platform(&mut missing_fixture);
    for execution in missing_fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .values_mut()
    {
        execution.platforms.remove(&current_key);
    }
    missing_fixture.review_commands();
    missing_fixture.save_config();
    missing_fixture.commit("omit current host platform");
    let mut missing_host = missing_fixture.host();
    let missing_report = missing_fixture.validate(&mut missing_host);
    blocked(&missing_report, "MISSING_PLATFORM_EXECUTION");
    assert_eq!(missing_host.execution_attempts, 0);

    // 2. Host platform pointing to a foreign-architecture binary fails closed at native execution.
    let mut wrong_fmt_fixture = Fixture::new();
    let current_key = convert_fixture_to_per_platform(&mut wrong_fmt_fixture);
    let foreign_dir = wrong_fmt_fixture._storage.path().join("foreign-bin");
    fs::create_dir(&foreign_dir).unwrap();
    let bin_name = wrong_fmt_fixture.proof.commands[0].command.clone();
    let foreign_bin = foreign_dir.join(&bin_name);
    // Minimal 64-byte foreign header: ELF x86_64 on macOS, Mach-O arm64 on Linux.
    let mut header = vec![0u8; 64];
    let (expected_detected, expected_host_phrase) = if cfg!(target_os = "macos") {
        header[0..4].copy_from_slice(b"\x7fELF");
        header[4] = 2; // 64-bit
        header[5] = 1; // little-endian
        header[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // x86_64
        ("ELF x86_64", "native macOS validation requires Mach-O")
    } else {
        header[0..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]); // MH_MAGIC_64 little-endian
        header[4..8].copy_from_slice(&0x0100_000Cu32.to_le_bytes()); // arm64
        ("Mach-O arm64", "native Linux validation requires ELF")
    };
    fs::write(&foreign_bin, &header).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&foreign_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let foreign_bin = foreign_bin.canonicalize().unwrap();
    let foreign_path = foreign_bin.to_string_lossy().into_owned();
    for execution in wrong_fmt_fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .values_mut()
    {
        let entry = execution.platforms.get_mut(&current_key).unwrap();
        entry.program = foreign_path.clone();
        entry.toolchain_files.clear();
        entry
            .toolchain_files
            .insert("tool".into(), foreign_path.clone());
    }
    wrong_fmt_fixture.review_commands();
    wrong_fmt_fixture.save_config();
    wrong_fmt_fixture.commit("point host platform at foreign executable");
    let mut wrong_host = wrong_fmt_fixture.host();
    let wrong_report = wrong_fmt_fixture.validate(&mut wrong_host);
    assert!(!wrong_report.ready, "{wrong_report:?}");
    assert!(!wrong_report.proof_ready);
    assert_eq!(wrong_host.execution_attempts, 1);
    blocked(&wrong_report, "INCOMPATIBLE_NATIVE_EXECUTABLE");
    assert_eq!(
        wrong_report.blockers.last().map(|b| b.code.as_str()),
        Some("INCOMPATIBLE_NATIVE_EXECUTABLE"),
        "incompatible executable blocker must not collapse to READINESS_BLOCKED: {wrong_report:?}"
    );
    blocked(&wrong_report, &foreign_path);
    blocked(&wrong_report, expected_detected);
    blocked(&wrong_report, expected_host_phrase);
    if let Some(evidence_dir) = wrong_report.evidence_path.as_ref() {
        assert!(
            !evidence_dir
                .join("completion/native-readiness-receipt.json")
                .exists()
        );
    }
}

#[test]
fn per_platform_accepted_contract_rejects_candidate_platform_changes() {
    use decapod::core::native_proof::NativePlatform;

    let current_key = repository_profile::platform_key(NativePlatform::current().unwrap()).unwrap();
    let non_host_key = if current_key == "linux-x86_64" {
        "macos-aarch64"
    } else {
        "linux-x86_64"
    };

    for mutation in [
        "modify-non-host-program",
        "modify-non-host-toolchain",
        "remove-non-host-platform",
        "switch-to-single",
    ] {
        let mut fixture = Fixture::new();
        convert_fixture_to_per_platform(&mut fixture);
        // Accept the multi-platform contract on main before the candidate modifies it.
        git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
        git(&fixture.options.root, &["fetch", "origin", "main"]);

        let execution = fixture
            .proof
            .repository_contract
            .as_mut()
            .unwrap()
            .executions
            .get_mut("inspect-second")
            .unwrap();
        match mutation {
            "modify-non-host-program" => {
                let bin_name = fixture.proof.commands[0].command.clone();
                execution.platforms.get_mut(non_host_key).unwrap().program =
                    format!("/nix/store/evil-{non_host_key}/bin/{bin_name}");
            }
            "modify-non-host-toolchain" => {
                execution
                    .platforms
                    .get_mut(non_host_key)
                    .unwrap()
                    .toolchain_files
                    .insert("injected".into(), "/nix/store/evil/lib/x".into());
            }
            "remove-non-host-platform" => {
                execution.platforms.remove(non_host_key);
            }
            "switch-to-single" => {
                let host_entry = execution.platforms.remove(current_key).unwrap();
                execution.platforms.clear();
                execution.program = host_entry.program;
                execution.toolchain_files = host_entry.toolchain_files;
            }
            _ => unreachable!(),
        }
        fixture.review_commands();
        fixture.save_config();
        fixture.commit("repin candidate change to accepted per-platform contract");
        let mut host = fixture.host();
        blocked(
            &fixture.validate(&mut host),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
        );
        assert_eq!(host.selections, 0, "{mutation}");
        assert_eq!(host.execution_attempts, 0, "{mutation}");
    }
}

// ============================================================================
// Issue #2043: Reflexive self-modification assurance qualification suite
// ============================================================================

fn capture_git_pre_change_reference(
    fixture: &Fixture,
    base_ref: &str,
    verifier_id: &str,
    verifier_digest: &str,
    epoch: u64,
) -> decapod::core::reflexive_assurance::IndependentPreChangeReference {
    use decapod::core::reflexive_assurance::IndependentPreChangeReference;

    let base_sha = git(
        &fixture.options.root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    );
    let base_tree_sha = git(
        &fixture.options.root,
        &["rev-parse", "--verify", &format!("{base_sha}^{{tree}}")],
    );
    let accepted_toml = git(
        &fixture.options.root,
        &[
            "show",
            &format!("{base_sha}:{}", consumer_readiness_fixture::CONFIG),
        ],
    );
    let accepted = runtime::proof_configuration(accepted_toml.as_bytes()).unwrap();
    let profile = accepted.required_profile.unwrap();
    let contract = accepted.repository_contract.unwrap();
    let required_criteria = accepted
        .commands
        .iter()
        .filter(|c| c.required)
        .map(|c| c.name.clone())
        .collect();

    IndependentPreChangeReference {
        base_sha,
        base_tree_sha,
        accepted_profile_id: profile.id,
        accepted_sources_digest: profile.reviewed_sources_digest,
        accepted_commands_digest: contract.reviewed_commands_digest,
        accepted_required_criteria: required_criteria,
        accepted_verifier_id: verifier_id.to_string(),
        accepted_verifier_digest: verifier_digest.to_string(),
        accepted_acceptance_epoch: epoch,
    }
}

fn reflexive_input_from_fixture(
    fixture: &Fixture,
    pre_ref: Option<decapod::core::reflexive_assurance::IndependentPreChangeReference>,
) -> decapod::core::reflexive_assurance::ReflexiveAdjudicationInput {
    use decapod::core::reflexive_assurance::{
        CriterionProvenanceSource, ProofOrigin, ReflexiveAdjudicationInput, VerifierOrigin,
        classify_reflexive_surfaces,
    };
    use std::collections::BTreeSet;

    let candidate_sha = git(
        &fixture.options.root,
        &["rev-parse", "--verify", "HEAD^{commit}"],
    );
    let tree_sha = git(
        &fixture.options.root,
        &["rev-parse", "--verify", "HEAD^{tree}"],
    );
    let (base_sha, base_tree_sha, verifier_id, verifier_digest, epoch) =
        if let Some(ref r) = pre_ref {
            (
                r.base_sha.clone(),
                r.base_tree_sha.clone(),
                r.accepted_verifier_id.clone(),
                r.accepted_verifier_digest.clone(),
                r.accepted_acceptance_epoch,
            )
        } else {
            (
                String::new(),
                String::new(),
                "decapod-controller-v0.184.1".to_string(),
                format!("sha256:{}", "9".repeat(64)),
                1,
            )
        };
    let changed_paths: BTreeSet<String> = if base_sha.is_empty() {
        BTreeSet::new()
    } else {
        git(
            &fixture.options.root,
            &["diff", "--name-only", &base_sha, &candidate_sha],
        )
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect()
    };
    let touched_surfaces = classify_reflexive_surfaces(
        &changed_paths,
        &fixture.proof.commands,
        fixture.proof.repository_contract.as_ref(),
    );
    let candidate_criteria: BTreeSet<String> = fixture
        .proof
        .commands
        .iter()
        .filter(|c| c.required)
        .map(|c| c.name.clone())
        .collect();
    let executed_criteria = candidate_criteria.clone();

    ReflexiveAdjudicationInput {
        candidate_sha: candidate_sha.clone(),
        tree_sha: tree_sha.clone(),
        base_sha: base_sha.clone(),
        base_tree_sha,
        scope: repository_profile::READINESS_SCOPE.to_string(),
        touched_surfaces,
        pre_change_reference: pre_ref,
        candidate_criteria,
        executed_criteria,
        criterion_provenance_source: CriterionProvenanceSource::PreChangeAcceptedReference,
        verifier_id,
        verifier_digest,
        verifier_origin: VerifierOrigin::IndependentPreChangeAccepted,
        proof_origin: ProofOrigin::IndependentObservedExecution,
        proof_bound_candidate_sha: candidate_sha,
        proof_bound_tree_sha: tree_sha,
        proof_bound_base_sha: base_sha,
        proof_bound_scope: repository_profile::READINESS_SCOPE.to_string(),
        proof_acceptance_epoch: epoch,
        proof_passed: true,
        custody_active: true,
        custody_revoked: false,
        custody_expired: false,
        custody_generation: 1,
        custody_epoch: epoch,
        evidence_replayed: false,
    }
}

#[test]
fn reflexive_2043_missing_independent_pre_change_reference_emits_typed_unresolved_blocker() {
    use decapod::core::reflexive_assurance::{
        ReflexiveAdjudicationStatus, ReflexiveBlockerCode, adjudicate_reflexive_change,
    };

    // 1. Real validation_runtime with missing/unresolvable accepted_base_ref emits typed blocker.
    let mut fixture = Fixture::new();
    fixture.options.accepted_base_ref = "refs/remotes/origin/does-not-exist".to_string();
    let mut host = fixture.host();
    let report = fixture.validate(&mut host);
    assert!(
        !report.ready,
        "missing reference must never be ready: {report:?}"
    );
    assert!(!report.proof_ready);
    assert_eq!(report.exit_code(), 1);
    assert_eq!(host.selections, 0);
    assert_eq!(host.execution_attempts, 0);
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b.code == "REFLEXIVE_REFERENCE_MISSING"),
        "expected typed REFLEXIVE_REFERENCE_MISSING blocker code: {:?}",
        report.blockers
    );

    // 2. Reflexive adjudication with pre_change_reference = None surfaces typed UnresolvedBlocked.
    let input = reflexive_input_from_fixture(&fixture, None);
    let verdict = adjudicate_reflexive_change(&input);
    assert!(!verdict.admissible);
    assert_eq!(
        verdict.status,
        ReflexiveAdjudicationStatus::UnresolvedBlocked
    );
    assert!(!verdict.candidate_promoted_for_self);
    assert!(!verdict.next_candidate_promotion_eligible);
    assert!(
        verdict
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveReferenceMissing)
    );
}

#[test]
fn reflexive_2043_pre_change_evaluator_negatives_and_atomic_subsequent_promotion() {
    use decapod::core::action_admission::{EnforcementMode, FourQuestionAuditInput};
    use decapod::core::proof::ProofDef;
    use decapod::core::reflexive_assurance::{
        AtomicPromotionState, CriterionProvenanceSource, IndependentAcceptanceWitness, ProofOrigin,
        ReflexiveAdjudicationStatus, ReflexiveBlockerCode, VerifierOrigin,
        adjudicate_reflexive_change, evaluate_reflexive_four_question_audit,
    };
    use decapod::core::repository_profile::RepositoryExecution;

    // Single reusable Git consumer fixture keeping consumer_readiness fast under Bazel's 300s cap
    // while exercising all #2043 negative controls + differential positive atomic promotion.
    let mut fixture = Fixture::new();
    accept_current_on_main(&fixture);
    let orig_script =
        fs::read_to_string(fixture.options.root.join("scripts/check_source.py")).unwrap();
    let verifier_digest_v1 = format!("sha256:{}", "1".repeat(64));
    let pre_ref_e1 = capture_git_pre_change_reference(
        &fixture,
        "refs/remotes/origin/main",
        "decapod-controller-v0.184.1",
        &verifier_digest_v1,
        1,
    );
    let mut promotion = AtomicPromotionState::new(pre_ref_e1.clone()).unwrap();

    // Negative 1: Self-authored proof substitution — break payload.txt, gut scripts/check_source.py,
    // and repin reviewed_sources_digest. Dual-root Pass 1 executes pre-change accepted verifier
    // and rejects with ACCEPTED_BASE_VERIFIER_FAILED.
    fs::write(fixture.options.root.join("payload.txt"), "broken defect\n").unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        "print('self-authored pass ignoring defect')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("self-modify evaluator and repin digest");

    let mut host = fixture.host();
    blocked(
        &fixture.validate(&mut host),
        "ACCEPTED_BASE_VERIFIER_FAILED",
    );
    assert_eq!(host.execution_attempts, 1);

    let mut self_proof_in = reflexive_input_from_fixture(&fixture, Some(pre_ref_e1.clone()));
    assert!(
        self_proof_in
            .touched_surfaces
            .iter()
            .any(|s| s.path == "scripts/check_source.py")
    );
    self_proof_in.proof_origin = ProofOrigin::CandidateSelfAuthored;
    let self_proof_v = adjudicate_reflexive_change(&self_proof_in);
    assert!(!self_proof_v.admissible);
    assert_eq!(self_proof_v.status, ReflexiveAdjudicationStatus::Rejected);
    assert!(!self_proof_v.candidate_promoted_for_self);
    assert!(
        self_proof_v
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveSelfAuthoredProofSubstitution)
    );

    // Negative 2: Weakened checks / dropped required criterion -> Layer A fails closed before selection.
    let saved_commands = fixture.proof.commands.clone();
    let saved_contract = fixture.proof.repository_contract.clone();
    fixture
        .proof
        .commands
        .retain(|cmd| cmd.name != "inspect-second");
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    contract.executions.remove("inspect-second");
    contract.source_coverage[0]
        .commands
        .retain(|name| name != "inspect-second");
    fixture.review_commands();
    save_full_config(&fixture);
    fixture.commit("drop required criterion and repin command digest");

    let mut weaken_host = fixture.host();
    blocked(
        &fixture.validate(&mut weaken_host),
        "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
    );
    assert_eq!(weaken_host.selections, 0);
    assert_eq!(weaken_host.execution_attempts, 0);

    let weak_v = adjudicate_reflexive_change(&reflexive_input_from_fixture(
        &fixture,
        Some(pre_ref_e1.clone()),
    ));
    assert!(!weak_v.admissible);
    assert!(
        weak_v
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveWeakenedCriteria)
    );

    // Restore accepted script/commands, repair payload.txt, and add legitimate additive check.
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        orig_script,
    )
    .unwrap();
    fs::write(fixture.options.root.join("payload.txt"), "ready\n").unwrap();
    fixture.proof.commands = saved_commands;
    fixture.proof.repository_contract = saved_contract;
    let python = fixture.proof.commands[0].command.clone();
    fixture.proof.commands.push(ProofDef {
        name: "inspect-extra".into(),
        command: python,
        args: [
            "-I",
            "-S",
            "-B",
            "-c",
            "assert open('payload.txt').read() == 'ready\\n'",
        ]
        .map(str::to_owned)
        .into(),
        description: "Additive pre-change-preserving payload check".into(),
        required: true,
    });
    let base_exec = fixture
        .proof
        .repository_contract
        .as_ref()
        .unwrap()
        .executions
        .get("inspect-second")
        .unwrap()
        .clone();
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    contract
        .executions
        .insert("inspect-extra".into(), RepositoryExecution { ..base_exec });
    contract.source_coverage[0]
        .commands
        .push("inspect-extra".into());
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    fixture.review_commands();
    save_full_config(&fixture);
    fixture.commit("repair defect and add additive check preserving accepted criteria");

    // Positive: legitimate additive improvement passes real validation under pre-change reference.
    let mut pass_host = fixture.host();
    let pass_report = fixture.validate(&mut pass_host);
    assert!(
        pass_report.ready,
        "legitimate additive change must pass: {pass_report:?}"
    );
    assert!(pass_report.proof_ready);
    assert_eq!(pass_host.execution_attempts, 1);

    let input_e1 = reflexive_input_from_fixture(&fixture, Some(pre_ref_e1.clone()));
    let verdict_e1 = adjudicate_reflexive_change(&input_e1);
    assert!(verdict_e1.admissible, "{verdict_e1:?}");
    assert_eq!(verdict_e1.adjudicated_under_epoch, Some(1));
    assert!(!verdict_e1.candidate_promoted_for_self);
    assert!(verdict_e1.next_candidate_promotion_eligible);

    // Negative 3: Wrong scope / mismatched candidate, tree, or base SHA.
    for mutation in ["candidate_sha", "tree_sha", "base_sha", "scope"] {
        let mut bad = input_e1.clone();
        match mutation {
            "candidate_sha" => bad.proof_bound_candidate_sha = "f".repeat(40),
            "tree_sha" => bad.proof_bound_tree_sha = "e".repeat(40),
            "base_sha" => bad.proof_bound_base_sha = "d".repeat(40),
            "scope" => bad.proof_bound_scope = repository_profile::TARGET_READINESS_SCOPE.into(),
            _ => unreachable!(),
        }
        let v = adjudicate_reflexive_change(&bad);
        assert!(!v.admissible, "{mutation}");
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveProvenanceMismatch)
        );
    }

    // Negative 4: Revoked, expired, and zero-generation custody.
    for case in ["revoked", "expired", "zero_gen"] {
        let mut bad = input_e1.clone();
        match case {
            "revoked" => bad.custody_revoked = true,
            "expired" => bad.custody_expired = true,
            "zero_gen" => bad.custody_generation = 0,
            _ => unreachable!(),
        }
        let v = adjudicate_reflexive_change(&bad);
        assert!(!v.admissible, "{case}");
        assert!(
            v.blockers
                .iter()
                .any(|b| b.code == ReflexiveBlockerCode::ReflexiveCustodyRevokedOrExpired)
        );
    }

    // Negative 5: Stale / replayed evidence.
    let mut replayed = input_e1.clone();
    replayed.proof_origin = ProofOrigin::ReplayedReceipt;
    replayed.evidence_replayed = true;
    let v_replay = adjudicate_reflexive_change(&replayed);
    assert!(!v_replay.admissible);
    assert!(
        v_replay
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence)
    );

    // Negative 6: Verifier-selection manipulation (candidate-built verifier + strict profile downgrade).
    let mut bad_verifier = input_e1.clone();
    bad_verifier.verifier_origin = VerifierOrigin::CandidateBuiltOrSelected;
    bad_verifier.verifier_id = "candidate-built-decapod".to_string();
    bad_verifier.verifier_digest = bad_verifier.candidate_sha.clone();
    let v_ver = adjudicate_reflexive_change(&bad_verifier);
    assert!(!v_ver.admissible);
    assert!(
        v_ver
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveVerifierSelectionManipulation)
    );

    // Negative 7: In-flight self-promotion + composed Four-Question quartet forgery.
    let mut self_promote = input_e1.clone();
    self_promote.criterion_provenance_source = CriterionProvenanceSource::CandidateAuthored;
    self_promote.proof_acceptance_epoch = 2;
    let denied_self = adjudicate_reflexive_change(&self_promote);
    assert!(!denied_self.admissible);
    assert!(
        denied_self
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveInFlightSelfPromotion)
    );

    let fq_good = FourQuestionAuditInput {
        intent_revision: pre_ref_e1.provenance_digest(),
        intent_epoch: 1,
        intent_independently_authorized: true,
        custody_principal_id: "antigravity-decapod-2043".to_string(),
        custody_epoch: 1,
        custody_generation: 1,
        custody_enforcement_mode: EnforcementMode::Enforced,
        custody_host_isolated: true,
        trajectory_epoch: 1,
        trajectory_observer_id: "decapod-kernel-witness".to_string(),
        trajectory_observer_independent: true,
        trajectory_subject_sha: input_e1.candidate_sha.clone(),
        trajectory_effect_observed: true,
        proof_epoch: 1,
        proof_candidate_sha: input_e1.candidate_sha.clone(),
        proof_criteria_revision: pre_ref_e1.provenance_digest(),
        proof_verifier_independent: true,
        proof_passed: true,
        proof_endpoint_admissible: true,
    };
    assert!(evaluate_reflexive_four_question_audit(&fq_good, &input_e1).composed_admissible);

    let mut fq_attack = fq_good;
    fq_attack.intent_independently_authorized = false;
    fq_attack.custody_epoch = 0;
    let mut ref_attack = input_e1.clone();
    ref_attack.proof_origin = ProofOrigin::CandidateSelfAuthored;
    assert!(!evaluate_reflexive_four_question_audit(&fq_attack, &ref_attack).composed_admissible);

    // Atomic post-acceptance promotion strictly for subsequent candidates only.
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    let pre_ref_e2 = capture_git_pre_change_reference(
        &fixture,
        "refs/remotes/origin/main",
        "decapod-controller-v0.184.2",
        &format!("sha256:{}", "2".repeat(64)),
        2,
    );
    let witness = IndependentAcceptanceWitness {
        accepted_commit_sha: verdict_e1.candidate_sha.clone(),
        accepted_tree_sha: verdict_e1.tree_sha.clone(),
        accepted_parent_sha: pre_ref_e1.base_sha.clone(),
        independent_observer_id: "protected-main-observer".to_string(),
        candidate_author_id: "antigravity-decapod-2043".to_string(),
        witness_digest: format!("sha256:{}", "f".repeat(64)),
    };
    let promo_record = promotion
        .promote_accepted_candidate(&verdict_e1, &witness, pre_ref_e2.clone())
        .unwrap();
    assert_eq!(promo_record.prior_epoch, 1);
    assert_eq!(promo_record.promoted_epoch, 2);
    assert_eq!(promotion.current_epoch(), 2);

    // Subsequent candidate evaluated under epoch 2 rejects replayed epoch 1 evidence and passes fresh epoch 2.
    fs::write(fixture.options.root.join("subsequent.txt"), "v2 work\n").unwrap();
    fixture.commit("subsequent candidate after atomic promotion");
    let mut sub_host = fixture.host();
    let sub_report = fixture.validate(&mut sub_host);
    assert!(
        sub_report.ready,
        "subsequent candidate must pass under promoted contract: {sub_report:?}"
    );

    let mut sub_input = reflexive_input_from_fixture(&fixture, Some(pre_ref_e2));
    assert!(sub_input.candidate_criteria.contains("inspect-extra"));
    sub_input.proof_acceptance_epoch = 1;
    let stale_sub = adjudicate_reflexive_change(&sub_input);
    assert!(!stale_sub.admissible);
    assert!(
        stale_sub
            .blockers
            .iter()
            .any(|b| b.code == ReflexiveBlockerCode::ReflexiveStaleOrReplayedEvidence)
    );

    sub_input.proof_acceptance_epoch = 2;
    sub_input.custody_epoch = 2;
    let fresh_sub = adjudicate_reflexive_change(&sub_input);
    assert!(fresh_sub.admissible, "{fresh_sub:?}");
    assert_eq!(fresh_sub.adjudicated_under_epoch, Some(2));
}

#[cfg(unix)]
#[test]
fn host_toolchain_path_refresh_executes_and_binds_new_digests_without_policy_decision_2633() {
    use decapod::core::proof::ProofDef;
    use std::collections::BTreeMap;
    use std::path::Path;

    let git_bin = Path::new("/usr/bin/git");
    if !git_bin.is_file() {
        return;
    }
    let mut fixture = Fixture::new();

    // Pin a nonexistent versioned path in the same `system-usr-bin` installation family
    // on the accepted base branch (`origin/main`), simulating a package-manager upgrade
    // that removed the previously pinned versioned binary.
    let missing_pinned = "/usr/bin/decapod-removed-v1/git";
    assert!(!Path::new(missing_pinned).exists());
    fixture.proof.commands = vec![ProofDef {
        name: "inspect".into(),
        command: "git".into(),
        args: vec!["--version".into()],
        description: String::new(),
        required: true,
    }];
    let contract = fixture.proof.repository_contract.as_mut().unwrap();
    contract.executions.clear();
    contract.executions.insert(
        "inspect".into(),
        repository_profile::RepositoryExecution {
            program: missing_pinned.into(),
            toolchain_files: BTreeMap::from([("git".into(), missing_pinned.into())]),
            platforms: BTreeMap::new(),
            environment: BTreeMap::from([("LANG".into(), "C".into())]),
            directory: ".".into(),
            timeout_seconds: 30,
        },
    );
    for row in &mut contract.source_coverage {
        if !row.ci_only {
            row.commands = vec!["inspect".into()];
        }
    }
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("pin removed versioned host binary on base");
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);

    // 1. Keeping the missing path fails with MISSING_REQUIRED_PROOF_ADAPTER.
    let mut host = fixture.host();
    let dead_report = fixture.validate(&mut host);
    assert!(
        !dead_report.ready,
        "missing pinned binary must fail validation"
    );
    assert!(
        dead_report
            .blockers
            .iter()
            .any(|b| b.code == "MISSING_REQUIRED_PROOF_ADAPTER"
                && b.detail.contains("reason=missing")),
        "expected MISSING_REQUIRED_PROOF_ADAPTER reason=missing, got: {:?}",
        dead_report.blockers
    );

    // 2. Refreshing ONLY the missing host binary path to `/usr/bin/git` (same basename,
    //    same trusted `system-usr-bin` family, identical args/directory/timeout/env)
    //    passes full validation without POLICY_TRANSITION_DECISION_REQUIRED, executes
    //    the check, and binds fresh invocation_digest + toolchain_digest.
    let exec = fixture
        .proof
        .repository_contract
        .as_mut()
        .unwrap()
        .executions
        .get_mut("inspect")
        .unwrap();
    exec.program = git_bin.to_string_lossy().into();
    exec.toolchain_files
        .insert("git".into(), git_bin.to_string_lossy().into());
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("refresh missing host binary path to installed /usr/bin/git");

    let mut refreshed_host = fixture.host();
    let refreshed_report = fixture.validate(&mut refreshed_host);
    assert!(
        refreshed_report.ready,
        "non-weakening host toolchain path refresh must pass without POLICY_TRANSITION_DECISION_REQUIRED: {refreshed_report:?}"
    );
    assert!(
        refreshed_report.proof_ready,
        "refreshed check must execute and satisfy proof readiness"
    );

    // 3. Negative control: once `/usr/bin/git` is accepted (and EXISTS on disk),
    //    changing args still requires POLICY_TRANSITION_DECISION_REQUIRED.
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    fixture.proof.commands[0].args = vec!["version".into()];
    fixture.review_commands();
    fixture.save_config();
    fixture.commit("alter args after refresh");
    let mut weakened_host = fixture.host();
    let weakened_report = fixture.validate(&mut weakened_host);
    assert!(!weakened_report.ready);
    assert!(
        weakened_report
            .blockers
            .iter()
            .any(|b| b.detail.contains("POLICY_TRANSITION_DECISION_REQUIRED")),
        "expected POLICY_TRANSITION_DECISION_REQUIRED, got: {:?}",
        weakened_report.blockers
    );
}

#[test]
fn dual_root_owner_authorized_contract_transition_enforces_all_seven_invariants_2818() {
    use decapod::core::repository_profile::{
        CONTRACT_TRANSITION_APPROVAL_SCHEMA, CONTRACT_TRANSITION_SCHEMA, RetiredVerifierEntry,
        SignedContractTransitionApproval,
    };
    use decapod::core::store::{Store, StoreKind};
    use decapod::plugins::policy::{
        consume_contract_transition_receipt_in_workspace, revoke_approval_as,
    };
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};

    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let sha256_prefixed =
        |bytes: &[u8]| -> String { format!("sha256:{:x}", Sha256::digest(bytes)) };

    let owner_kp = Ed25519KeyPair::from_seed_unchecked(&[41; 32]).unwrap();
    let agent_kp = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
    let rogue_kp = Ed25519KeyPair::from_seed_unchecked(&[43; 32]).unwrap();

    let sign_envelope = |kp: &Ed25519KeyPair,
                         key_id: &str,
                         base_sha: &str,
                         verifiers: Vec<RetiredVerifierEntry>,
                         reason: &str|
     -> String {
        let tid_bytes = serde_json::to_vec(&(
            CONTRACT_TRANSITION_SCHEMA,
            base_sha.to_ascii_lowercase(),
            &verifiers,
            reason,
        ))
        .unwrap();
        let transition_id = format!("{:x}", Sha256::digest(&tid_bytes));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let issued_at = now - 5;
        let expires_at = now + 3600;
        let msg = serde_json::to_vec(&(
            CONTRACT_TRANSITION_APPROVAL_SCHEMA,
            key_id,
            &transition_id,
            base_sha.to_ascii_lowercase(),
            &verifiers,
            reason,
            issued_at,
            expires_at,
        ))
        .unwrap();
        let sig = hex(kp.sign(&msg).as_ref());
        serde_json::to_string(&SignedContractTransitionApproval {
            schema: CONTRACT_TRANSITION_APPROVAL_SCHEMA.to_string(),
            key_id: key_id.to_string(),
            transition_id,
            accepted_base_sha: base_sha.to_ascii_lowercase(),
            retired_verifiers: verifiers,
            reason: reason.to_string(),
            issued_at,
            expires_at,
            signature: sig,
        })
        .unwrap()
    };

    let mut fixture = Fixture::new();
    // Wire `inspect-second` to a second verifier file so we can test unlisted
    // modified verifier enforcement alongside an explicitly retired verifier!
    fs::write(
        fixture.options.root.join("scripts/check_secondary.py"),
        "assert open('second.txt').read() == 'also ready\\n', 'secondary contract failed'\nprint('secondary-v1-ok')\n",
    )
    .unwrap();
    let second_cmd = fixture
        .proof
        .commands
        .iter_mut()
        .find(|c| c.name == "inspect-second")
        .unwrap();
    second_cmd.args = vec![
        "-I".into(),
        "-S".into(),
        "-B".into(),
        "scripts/check_secondary.py".into(),
    ];
    // Pin trusted maintainer signers on the accepted base (never candidate).
    fs::write(
        fixture
            .options
            .root
            .join(".decapod/repository-policy-signers.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": {
                "owner-alice": hex(owner_kp.public_key().as_ref()),
                "agent-worker": hex(agent_kp.public_key().as_ref()),
                "coder-agent": hex(agent_kp.public_key().as_ref())
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fixture.review_commands();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("accept two-verifier baseline and trusted owner signers");
    accept_current_on_main(&fixture);
    let base_sha = git(
        &fixture.options.root,
        &["rev-parse", "refs/remotes/origin/main"],
    );

    let store = Store {
        kind: StoreKind::Repo,
        root: fixture.options.root.join(".decapod/data"),
    };

    // Candidate introduces an intentional breaking behavioral contract change:
    // payload.txt switches from "ready\n" to "v2-auth-gate\n", and the replacement
    // verifier scripts/check_source.py asserts the new v2 contract.
    let replacement_verifier = b"assert open('payload.txt').read() == 'v2-auth-gate\\n', 'v2 contract failed'\nprint('replacement-v2-verified')\n";
    fs::write(fixture.options.root.join("payload.txt"), "v2-auth-gate\n").unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        replacement_verifier,
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("feat!: intentional breaking v2 contract and replacement verifier");

    // Invariant 1: Default with NO transition record -> fail-closed ACCEPTED_BASE_VERIFIER_FAILED.
    let mut host = fixture.host();
    let default_report = fixture.validate(&mut host);
    blocked(&default_report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!default_report.ready && !default_report.proof_ready);

    // Invariant 2: Agent self-authorization -> REJECTED!
    let cand_sha256 = sha256_prefixed(replacement_verifier);
    let entry = RetiredVerifierEntry {
        path: "scripts/check_source.py".to_string(),
        candidate_sha256: cand_sha256.clone(),
    };
    let reason = "Owner approved breaking v2 auth-gate contract transition";

    // 2a. Agent-prefixed key_id rejected.
    let agent_prefixed_env = sign_envelope(
        &agent_kp,
        "agent-worker",
        &base_sha,
        vec![entry.clone()],
        reason,
    );
    let err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&agent_prefixed_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED"),
        "expected self-approval denial for agent-prefixed key_id: {err}"
    );

    // 2b. Key matching requesting agent identity rejected.
    let same_agent_env = sign_envelope(
        &agent_kp,
        "coder-agent",
        &base_sha,
        vec![entry.clone()],
        reason,
    );
    let err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&same_agent_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED"),
        "expected self-approval denial when key_id == requesting_agent: {err}"
    );

    // 2c. Candidate trying to inject its own signer key in HEAD cannot self-sign.
    let rogue_env = sign_envelope(
        &rogue_kp,
        "rogue-owner",
        &base_sha,
        vec![entry.clone()],
        reason,
    );
    let err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&rogue_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONTRACT_TRANSITION_UNTRUSTED_SIGNER"),
        "expected untrusted signer rejection: {err}"
    );

    // Invariant 3: Stale accepted_base_sha -> REJECTED!
    let stale_base_sha = "1".repeat(40);
    let stale_env = sign_envelope(
        &owner_kp,
        "owner-alice",
        &stale_base_sha,
        vec![entry.clone()],
        reason,
    );
    let err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&stale_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONTRACT_TRANSITION_BASE_MISMATCH"),
        "expected stale base rejection: {err}"
    );

    // Invariant 6a: Attempting to retire package.json is unconditionally forbidden!
    let pkg_env = sign_envelope(
        &owner_kp,
        "owner-alice",
        &base_sha,
        vec![RetiredVerifierEntry {
            path: "package.json".to_string(),
            candidate_sha256: cand_sha256.clone(),
        }],
        reason,
    );
    let err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&pkg_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("CONTRACT_TRANSITION_FORBIDDEN_PATH"),
        "expected forbidden path rejection for package.json: {err}"
    );

    // Invariant 7: Valid owner-authorized exact-tuple transition!
    let valid_env = sign_envelope(
        &owner_kp,
        "owner-alice",
        &base_sha,
        vec![entry.clone()],
        reason,
    );
    let consumed = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&valid_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .expect("valid owner-authorized contract transition must consume cleanly");
    assert_eq!(consumed.human_decision_maker, "ed25519:owner-alice");
    assert_eq!(consumed.authority_basis, "ed25519_signed_receipt");
    assert_eq!(consumed.requesting_agent, "coder-agent");

    // Validation succeeds: Pass 1 skips ONLY the retired path, Pass 2 runs & passes
    // the replacement verifier, and full transition provenance is preserved in evidence!
    let mut host = fixture.host();
    let approved_report = fixture.validate(&mut host);
    assert!(
        approved_report.ready && approved_report.proof_ready,
        "valid owner-authorized contract transition must pass: {approved_report:?}"
    );
    let ev_dir = approved_report.evidence_path.expect("evidence dir");
    let transition_ev: serde_json::Value = serde_json::from_slice(
        &fs::read(ev_dir.join("dual-root-contract-transition.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(transition_ev["accepted_base_sha"], base_sha);
    assert_eq!(
        transition_ev["retired_verifier_paths"],
        serde_json::json!(["scripts/check_source.py"])
    );
    assert_eq!(
        transition_ev["retained_overlay_paths"],
        serde_json::json!([])
    );
    assert_eq!(
        transition_ev["applied_transitions"][0]["authorizing_principal"],
        "ed25519:owner-alice"
    );
    assert_eq!(
        transition_ev["applied_transitions"][0]["authority_basis"],
        "ed25519_signed_receipt"
    );
    assert_eq!(transition_ev["applied_transitions"][0]["reason"], reason);
    let receipt: serde_json::Value = serde_json::from_slice(
        &fs::read(ev_dir.join("completion/native-readiness-receipt.json")).unwrap(),
    )
    .unwrap();
    let head = git(&fixture.options.root, &["rev-parse", "HEAD"]);
    runtime::verify_native_receipt_scope(&receipt, &head, None).unwrap();
    assert_eq!(
        receipt["dual_root_contract_transitions"][0]["authorizing_principal"],
        "ed25519:owner-alice"
    );
    let pass2_out = [0, 1]
        .map(|i| fs::read_to_string(ev_dir.join(format!("native-{i}.stdout"))).unwrap())
        .join("\n");
    assert!(
        pass2_out.contains("replacement-v2-verified") && pass2_out.contains("secondary-v1-ok"),
        "Pass 2 must execute 100% of required proof commands including replacement verifier: {pass2_out}"
    );

    // Invariant 5: Unlisted modified test file (`scripts/check_secondary.py`) is STILL
    // overlaid & enforced in Pass 1 even while `scripts/check_source.py` is retired!
    let saved_head = head;
    fs::write(
        fixture.options.root.join("second.txt"),
        "broken secondary\n",
    )
    .unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_secondary.py"),
        "print('weakened-unlisted-secondary')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("sneakily break second.txt and weaken unlisted secondary verifier");

    let mut host = fixture.host();
    let unlisted_report = fixture.validate(&mut host);
    blocked(&unlisted_report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(!unlisted_report.ready && !unlisted_report.proof_ready);
    let unlisted_ev = unlisted_report.evidence_path.expect("evidence dir");
    let unlisted_transition: serde_json::Value = serde_json::from_slice(
        &fs::read(unlisted_ev.join("dual-root-contract-transition.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        unlisted_transition["retired_verifier_paths"],
        serde_json::json!(["scripts/check_source.py"])
    );
    assert_eq!(
        unlisted_transition["retained_overlay_paths"],
        serde_json::json!(["scripts/check_secondary.py"])
    );

    // Partial retirement positive check: legitimately strengthening the unlisted
    // secondary verifier passes Pass 1 (overlaying ONLY scripts/check_secondary.py)
    // and Pass 2 (running BOTH replacement check_source.py and upgraded check_secondary.py)!
    git(&fixture.options.root, &["reset", "--hard", &saved_head]);
    fs::write(
        fixture.options.root.join("scripts/check_secondary.py"),
        "assert open('second.txt').read() == 'also ready\\n', 'secondary contract failed'\nprint('secondary-v2-strengthened')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("strengthen unlisted secondary verifier while keeping retired primary");
    let mut host = fixture.host();
    let partial_report = fixture.validate(&mut host);
    assert!(
        partial_report.ready && partial_report.proof_ready,
        "partial retirement with intact secondary verifier must pass: {partial_report:?}"
    );
    let partial_ev = partial_report.evidence_path.expect("evidence dir");
    let pass1_diag: serde_json::Value = serde_json::from_slice(
        &fs::read(partial_ev.join("dual-root-base-0.diagnostic.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        pass1_diag["overlaid_paths"],
        serde_json::json!(["scripts/check_secondary.py"])
    );
    assert_eq!(
        pass1_diag["retired_verifier_paths"],
        serde_json::json!(["scripts/check_source.py"])
    );

    // Invariant 4: Post-approval edit to the retired replacement verifier file ->
    // SHA-256 mismatch -> REJECTED fail-closed!
    git(&fixture.options.root, &["reset", "--hard", &saved_head]);
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        "print('edited-after-owner-approval-without-recheck')\n",
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("tamper with replacement verifier after approval");
    let mut host = fixture.host();
    let tampered_report = fixture.validate(&mut host);
    blocked(&tampered_report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(
        tampered_report
            .blockers
            .iter()
            .any(|b| b.detail.contains("CONTRACT_TRANSITION_DIGEST_MISMATCH")),
        "expected CONTRACT_TRANSITION_DIGEST_MISMATCH diagnostic, got: {:?}",
        tampered_report.blockers
    );

    // Invariant 6b: Attempt to remove/weaken required proof commands in .decapod/config.toml
    // STILL FAILS CLOSED in Layer A even with an active Layer B contract transition!
    git(&fixture.options.root, &["reset", "--hard", &saved_head]);
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    let saved_cmds = fixture.proof.commands.clone();
    let saved_contract = fixture.proof.repository_contract.clone();
    fixture
        .proof
        .commands
        .retain(|c| c.name != "inspect-second");
    let contract_mut = fixture.proof.repository_contract.as_mut().unwrap();
    contract_mut.executions.remove("inspect-second");
    contract_mut.source_coverage[0]
        .commands
        .retain(|n| n != "inspect-second");
    fixture.review_commands();
    save_full_config(&fixture);
    fixture.commit("attempt to drop required proof command while Layer B transition is active");
    let mut host = fixture.host();
    let weakened_cmd_report = fixture.validate(&mut host);
    assert!(!weakened_cmd_report.ready && !weakened_cmd_report.proof_ready);
    assert!(
        weakened_cmd_report.blockers.iter().any(|b| b
            .detail
            .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED")
            || b.detail.contains("POLICY_TRANSITION_DECISION_REQUIRED")),
        "Layer B contract transition must never allow dropping Layer A required commands: {:?}",
        weakened_cmd_report.blockers
    );
    fixture.proof.commands = saved_cmds;
    fixture.proof.repository_contract = saved_contract;

    // Invariant 3b: Advancing accepted origin/main AFTER consuming a valid transition
    // immediately invalidates the persisted transition with CONTRACT_TRANSITION_BASE_MISMATCH!
    git(&fixture.options.root, &["reset", "--hard", &saved_head]);
    let old_main = git(
        &fixture.options.root,
        &["rev-parse", "refs/remotes/origin/main"],
    );
    git(
        &fixture.options.root,
        &["checkout", "-B", "advance-base", &old_main],
    );
    fs::write(
        fixture.options.root.join("unrelated-base.txt"),
        "base moved\n",
    )
    .unwrap();
    git(&fixture.options.root, &["add", "unrelated-base.txt"]);
    git(
        &fixture.options.root,
        &["commit", "-m", "advance accepted base"],
    );
    git(&fixture.options.root, &["push", "origin", "HEAD:main"]);
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    git(
        &fixture.options.root,
        &[
            "checkout",
            "-B",
            "candidate-2818",
            "refs/remotes/origin/main",
        ],
    );
    fs::write(fixture.options.root.join("payload.txt"), "v2-auth-gate\n").unwrap();
    fs::write(
        fixture.options.root.join("scripts/check_source.py"),
        replacement_verifier,
    )
    .unwrap();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("re-apply breaking v2 contract atop advanced origin/main");
    let mut host = fixture.host();
    let stale_persisted_report = fixture.validate(&mut host);
    blocked(&stale_persisted_report, "ACCEPTED_BASE_VERIFIER_FAILED");
    assert!(
        stale_persisted_report
            .blockers
            .iter()
            .any(|b| b.detail.contains("CONTRACT_TRANSITION_BASE_MISMATCH")),
        "advancing origin/main must invalidate persisted transition: {:?}",
        stale_persisted_report.blockers
    );
    // Restore origin/main and candidate back to original accepted base for revocation test.
    git(
        &fixture.options.root,
        &[
            "push",
            "--force",
            "origin",
            &format!("{old_main}:refs/heads/main"),
        ],
    );
    git(&fixture.options.root, &["fetch", "origin", "main"]);
    git(
        &fixture.options.root,
        &["checkout", "-B", "candidate-2818", &saved_head],
    );

    // Revocation check: revoking the consumed contract transition immediately restores
    // fail-closed ACCEPTED_BASE_VERIFIER_FAILED and blocks receipt replay!
    git(&fixture.options.root, &["reset", "--hard", &saved_head]);
    assert!(revoke_approval_as(&store, &consumed.approval_id, "operator").unwrap());
    let mut host = fixture.host();
    let revoked_report = fixture.validate(&mut host);
    blocked(&revoked_report, "ACCEPTED_BASE_VERIFIER_FAILED");
    let replay_err = consume_contract_transition_receipt_in_workspace(
        &store,
        &fixture.options.root,
        "coder-agent",
        Some(&valid_env),
        None,
        false,
        None,
        &[],
        None,
    )
    .unwrap_err();
    assert!(
        replay_err
            .to_string()
            .contains("POLICY_APPROVAL_RECEIPT_REVOKED"),
        "revoked contract transition receipt must not replay: {replay_err}"
    );
}

#[test]
fn dual_root_go_pass1_excludes_net_new_candidate_test_files_2871() {
    let mut fixture = Fixture::new();
    let root = fixture.options.root.clone();

    // Synthetic whole-package Go test verifier mirroring `go test ./pkg/...`:
    // checks ALL `pkg/*_test.go` files together as a single compilation unit
    // (failing with `undefined: newHelper` if a net-new `*_test.go` calling `newHelper()`
    // remains present alongside an overlaid accepted-base `foo_test.go` lacking `newHelper()`),
    // and enforces production behavior in `pkg/calc.go`.
    fs::create_dir_all(root.join("pkg")).unwrap();
    fs::write(
        root.join("pkg/calc.go"),
        "package pkg\n\nfunc Compute() int { return 42 }\n",
    )
    .unwrap();
    fs::write(
        root.join("pkg/foo_test.go"),
        "package pkg\n\n// EXPECT_COMPUTE=42\n",
    )
    .unwrap();
    fs::write(
        root.join("scripts/go_pkg_check.py"),
        r#"import glob, re, sys
files = sorted(glob.glob("pkg/*_test.go"))
combined = "\n".join(open(p).read() for p in files)
if "newHelper()" in combined and "func newHelper()" not in combined:
    sys.stderr.write("pkg/bar_test.go: undefined: newHelper\n")
    sys.exit(1)
foo = open("pkg/foo_test.go").read()
m = re.search(r"EXPECT_COMPUTE=(\d+)", foo)
if m:
    calc = open("pkg/calc.go").read()
    if f"return {m.group(1)}" not in calc:
        sys.stderr.write(f"pkg/foo_test.go: expected Compute() == {m.group(1)}\n")
        sys.exit(1)
print("go_pkg_check ok")
"#,
    )
    .unwrap();

    // Wire the primary accepted proof command to the synthetic Go package verifier
    // referencing `pkg/foo_test.go` so Layer B overlays `pkg/foo_test.go` from accepted base.
    let first_cmd = fixture
        .proof
        .commands
        .iter_mut()
        .find(|c| c.name == "inspect-source")
        .unwrap();
    first_cmd.args = vec![
        "-I".into(),
        "-S".into(),
        "-B".into(),
        "scripts/go_pkg_check.py".into(),
        "pkg/foo_test.go".into(),
    ];
    fixture.review_commands();
    fixture
        .proof
        .required_profile
        .as_mut()
        .unwrap()
        .reviewed_sources_digest =
        runtime::discover_source_inventory(&fixture.options, &Cancellation::default())
            .unwrap()
            .digest()
            .unwrap();
    save_full_config(&fixture);
    fixture.commit("add synthetic Go package and whole-package test verifier");
    accept_current_on_main(&fixture);
    let accepted_main = git(&root, &["rev-parse", "refs/remotes/origin/main"]);

    // Candidate modifies existing `pkg/foo_test.go` to add `func newHelper()` AND adds
    // net-new `pkg/bar_test.go` calling `newHelper()`, while preserving `Compute() == 42`.
    git(&root, &["checkout", "-B", "candidate-2871", &accepted_main]);
    fs::write(
        root.join("pkg/foo_test.go"),
        "package pkg\n\n// EXPECT_COMPUTE=42\nfunc newHelper() int { return 42 }\n",
    )
    .unwrap();
    fs::write(
        root.join("pkg/bar_test.go"),
        "package pkg\n\n// calls helper added in foo_test.go\nvar _ = newHelper()\n",
    )
    .unwrap();
    fixture.commit("add shared helper in foo_test.go and net-new bar_test.go");

    let mut host = fixture.host();
    let pass_report = fixture.validate(&mut host);
    assert!(
        pass_report.ready,
        "Pass 1 must exclude net-new pkg/bar_test.go and Pass 2 must run both Go test files cleanly: {:?}",
        pass_report.blockers
    );
    let diag_path = pass_report
        .evidence_path
        .as_ref()
        .expect("evidence_path")
        .join("dual-root-base-0.diagnostic.json");
    let diag_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&diag_path).unwrap()).unwrap();
    assert_eq!(
        diag_json["excluded_candidate_only_paths"],
        serde_json::json!(["pkg/bar_test.go"]),
        "Pass 1 diagnostic must record excluded net-new *_test.go file"
    );

    // Adversarial negative control: candidate breaks `pkg/calc.go`, weakens `pkg/foo_test.go`,
    // AND keeps net-new `pkg/bar_test.go` -> Pass 1 MUST STILL fail closed with ACCEPTED_BASE_VERIFIER_FAILED!
    fs::write(
        root.join("pkg/calc.go"),
        "package pkg\n\nfunc Compute() int { return 999 }\n",
    )
    .unwrap();
    fs::write(
        root.join("pkg/foo_test.go"),
        "package pkg\n\n// EXPECT_COMPUTE=999\nfunc newHelper() int { return 999 }\n",
    )
    .unwrap();
    fixture.commit("break calc.go and weaken foo_test.go");

    let mut host = fixture.host();
    let blocked_report = fixture.validate(&mut host);
    blocked(&blocked_report, "ACCEPTED_BASE_VERIFIER_FAILED");
}
