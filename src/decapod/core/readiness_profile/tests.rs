use super::*;
use evidence::{CheckResult, Conclusion, Observation};

fn d(value: &str) -> String {
    evidence::digest(&value).unwrap()
}
fn release() -> ReleaseProfile {
    super::super::derived_release_profile::profile(
        "[package]\nname = \"decapod\"\nversion = \"0.107.5\"\nrust-version = \"1.96.1\"\nrepository = \"https://github.com/DecapodLabs/decapod\"\n[[bin]]\nname = \"decapod\"\npath = \"src/main.rs\"\n",
        "[workspace]\nchangelog_update = true\nchangelog_path = \"CHANGELOG.md\"\ngit_tag_name = \"v{{ version }}\"\npr_labels = [\"release\"]\nallow_dirty = true\n",
        "[workspace]\nmembers = [\"cargo:.\"]\n[dist]\ncargo-dist-version = \"0.22.1\"\nci = \"github\"\ninstallers = []\ntargets = [\"x86_64-unknown-linux-gnu\", \"aarch64-apple-darwin\"]\nallow-dirty = [\"ci\"]\n[dist.github-custom-runners]\nglobal = \"ubuntu-24.04\"\nx86_64-unknown-linux-gnu = \"ubuntu-24.04\"\naarch64-apple-darwin = \"macos-14\"\n",
        "[package]\nbinaries = [\"decapod\"]\n",
    ).unwrap()
}
fn inputs() -> (
    ProfileDeclaration,
    SourceInventory,
    ApplicabilityFacts,
    ReleaseProfile,
) {
    let mut discovered = SourceInventory {
        files: catalog_source_paths()
            .iter()
            .map(|p| ((*p).into(), d(p)))
            .collect(),
    };
    for (path, contents) in definition_files().into_iter().chain(carrier_files()) {
        discovered.files.insert(path.into(), bytes_digest(contents));
    }
    for (path, digest) in reviewed_workflow_digests() {
        discovered.files.insert((*path).into(), (*digest).into());
    }
    let declaration = ProfileDeclaration {
        id: REQUIRED_PROFILE.into(),
        reviewed_sources_digest: discovered.digest().unwrap(),
    };
    let facts = ApplicabilityFacts {
        event: "pull_request".into(),
        target_branch: "master".into(),
        changed_paths: [
            "src/decapod/core/todo.rs",
            "src/decapod/core/sql/new.sql",
            "src/decapod/plugins/todo.rs",
            "src/main.rs",
            "Cargo.toml",
            ".github/workflows/ci.yml",
            "tests/gatling.rs",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    };
    (declaration, discovered, facts, release())
}

fn accepted_executor_files() -> SourceInventory {
    SourceInventory {
        files: definition_files()
            .into_iter()
            .map(|(path, bytes)| (path.into(), bytes_digest(bytes)))
            .collect(),
    }
}

fn accepted_executor() -> AcceptedExecutor {
    AcceptedExecutor::from_captured("b".repeat(40), "c".repeat(40), accepted_executor_files())
        .unwrap()
}

fn accepted_executor_inputs() -> (ProfileDeclaration, SourceInventory, ApplicabilityFacts) {
    let (declaration, sources, facts, _) = inputs();
    (declaration, sources, facts)
}

fn catalog_shape(catalog: &RequiredCatalog) -> Vec<(CheckKey, CheckKind, InvocationRole)> {
    catalog
        .obligations()
        .iter()
        .map(|row| (row.key.clone(), row.kind, row.role))
        .collect()
}

#[test]
fn preparation_research_preserves_release_boundaries_without_self_authorization() {
    let proposed = include_bytes!("../../../../tests/fixtures/release_pinned_preparation.yml");
    let proposed_text = std::str::from_utf8(proposed).unwrap();
    let accepted_raw = include_str!("../../../../.github/workflows/release.yml");
    let accepted = pre_parity_release_workflow(accepted_raw);
    let artifact_jobs = "\n  # Run 'cargo dist plan'";
    let proposal = proposed_text.split_once(artifact_jobs).unwrap().1;
    let image_job = "  publish-decapod-image:\n";
    let local_archives = "  # Build and packages all the platform-specific things";
    let (before_images, proposal_with_images) = proposal.split_once(image_job).unwrap();
    let (proposal_images, after_images) = proposal_with_images.split_once(local_archives).unwrap();
    assert_eq!(
        accepted.split_once(artifact_jobs).unwrap().1,
        format!("{before_images}{local_archives}{after_images}")
    );
    let accepted_images = include_str!("../../../../.github/workflows/release-images.yml");
    assert!(
        accepted_images.contains("  build-decapod-image:\n")
            && accepted_images.contains("  merge-decapod-image:\n")
            && accepted_images.contains("ubuntu-24.04-arm")
            && accepted_images.contains("docker buildx imagetools create")
            && proposal_images.contains("ghcr.io/decapodlabs/decapod")
    );
    let owner = |text: &str| {
        text.split_once("\n  release-owner:")
            .unwrap()
            .1
            .split_once("\n  release-publish:")
            .unwrap()
            .0
            .to_owned()
    };
    assert_eq!(owner(&accepted), owner(proposed_text));
    let admission = |text: &str| {
        text.split_once("\n  release-publish:")
            .unwrap()
            .1
            .split_once("    steps:\n")
            .unwrap()
            .0
            .to_owned()
    };
    assert_eq!(admission(&accepted), admission(proposed_text));
    assert!(!proposed_text.contains("vega-native"));
    assert!(!proposed_text.contains("decapod-release-native-lock"));

    let (mut declaration, mut sources, facts, _) = inputs();
    sources.files.insert(
        ".github/workflows/release.yml".into(),
        bytes_digest(proposed),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    // Research fixtures and candidate-authored inventory pins cannot grant a
    // new workflow execution contract, including with an accepted executor.
    for executor in [None, Some(accepted_executor())] {
        assert!(matches!(
            required_source_catalog_with_executor(
                Some(&declaration),
                &sources,
                &facts,
                executor.as_ref(),
            ),
            Err(PlanningFailure::ControllerContractUnsupported(path))
                if path == ".github/workflows/release.yml"
        ));
    }
}

#[test]
fn accepted_executor_requires_complete_exact_compiled_closure_and_git_identities() {
    let expected = accepted_executor();
    assert_eq!(expected.revision(), "b".repeat(40));
    assert_eq!(expected.tree(), "c".repeat(40));
    assert_eq!(
        expected.profile_digest(),
        source::custody::profile_digest().unwrap()
    );
    for (path, _) in definition_files() {
        for missing in [false, true] {
            let mut files = accepted_executor_files();
            if missing {
                files.files.remove(path);
            } else {
                files
                    .files
                    .insert(path.into(), d("tampered accepted helper"));
            }
            assert!(
                matches!(
                    AcceptedExecutor::from_captured("b".repeat(40), "c".repeat(40), files),
                    Err(PlanningFailure::ControllerContractUnsupported(_))
                ),
                "accepted helper {path}, missing={missing}"
            );
        }
    }
    let mut files = accepted_executor_files();
    files
        .files
        .insert("assets/tools/unreviewed.rs".into(), d("extra"));
    assert!(matches!(
        AcceptedExecutor::from_captured("b".repeat(40), "c".repeat(40), files),
        Err(PlanningFailure::ControllerContractUnsupported(_))
    ));
    for invalid in ["HEAD".into(), "b".repeat(39), "G".repeat(40)] {
        for (revision, tree) in [
            (invalid.clone(), "c".repeat(40)),
            ("b".repeat(40), invalid.clone()),
        ] {
            assert!(matches!(
                AcceptedExecutor::from_captured(revision, tree, accepted_executor_files()),
                Err(PlanningFailure::InvalidPlan(_))
            ));
        }
    }
}

#[test]
fn accepted_executor_admits_reviewed_newer_candidate_helpers_without_dropping_obligations() {
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let executor = accepted_executor();
    let original = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    for path in [
        "assets/tools/source_ci_profile.rs",
        "assets/tools/source_ci/health.sh",
    ] {
        sources
            .files
            .insert(path.into(), d(&format!("newer candidate {path}")));
    }
    // R does not excuse H from its independent complete-inventory review.
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor)
        ),
        Err(PlanningFailure::SourceContractChanged)
    ));
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::ControllerContractUnsupported(_))
    ));
    let admitted = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(catalog_shape(&admitted), catalog_shape(&original));
    assert_eq!(admitted.exclusions(), original.exclusions());
    assert_eq!(admitted.stage_dispositions(), original.stage_dispositions());
    assert!(
        admitted
            .obligations()
            .iter()
            .zip(original.obligations())
            .all(|(a, b)| { a.definition_digest != b.definition_digest })
    );
}

#[test]
fn accepted_executor_binds_accepted_identity_and_candidate_source_to_every_obligation() {
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let executor = accepted_executor();
    let original = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    for (revision, tree) in [
        ("d".repeat(40), "c".repeat(40)),
        ("b".repeat(40), "d".repeat(40)),
    ] {
        let changed_executor =
            AcceptedExecutor::from_captured(revision, tree, accepted_executor_files()).unwrap();
        let changed = required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&changed_executor),
        )
        .unwrap();
        assert_eq!(catalog_shape(&changed), catalog_shape(&original));
        assert!(
            changed
                .obligations()
                .iter()
                .zip(original.obligations())
                .all(|(a, b)| { a.definition_digest != b.definition_digest })
        );
    }
    sources
        .files
        .insert("assets/tools/source_ci/health.sh".into(), d("changed H"));
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let changed = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(catalog_shape(&changed), catalog_shape(&original));
    assert!(
        changed
            .obligations()
            .iter()
            .zip(original.obligations())
            .all(|(a, b)| { a.definition_digest != b.definition_digest })
    );
}

#[test]
fn accepted_executor_never_authorizes_changed_candidate_workflows_or_carriers() {
    let executor = accepted_executor();
    let protected: Vec<_> = reviewed_workflow_digests()
        .iter()
        .map(|(path, _)| *path)
        .chain(carrier_files().into_iter().map(|(path, _)| path))
        .collect();
    for path in protected {
        let (mut declaration, mut sources, facts) = accepted_executor_inputs();
        sources
            .files
            .insert(path.into(), d("reviewed but unsupported carrier"));
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        assert!(
            matches!(
                required_source_catalog_with_executor(Some(&declaration), &sources, &facts, Some(&executor)),
                Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == path
            ),
            "candidate carrier {path}"
        );
    }
}

#[test]
fn reviewed_shared_rustup_action_preserves_github_catalog_and_stays_path_bound() {
    let path = ".github/actions/source-ci-profile/action.yml";
    let other_path = ".github/actions/ci-context/action.yml";
    let reviewed = "sha256:8f42f7cdafc4c31ee56215273e1cdd82db5cf9bc711994553873d6b498ebfa87";
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let original = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();

    sources.files.insert(path.into(), reviewed.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let transition = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    assert_eq!(catalog_shape(&transition), catalog_shape(&original));
    assert_eq!(transition.exclusions(), original.exclusions());
    assert_eq!(
        transition.stage_dispositions(),
        original.stage_dispositions()
    );

    sources.files.insert(other_path.into(), reviewed.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_for_provider(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
            Provider::GithubActions,
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == other_path
    ));
}

#[test]
fn reviewed_bash32_source_ci_profile_action_preserves_github_catalog_and_stays_path_bound() {
    let path = ".github/actions/source-ci-profile/action.yml";
    let other_path = ".github/actions/ci-context/action.yml";
    let reviewed = "sha256:d74a1f059af3e76cd69ab98b1aa45e00edec45162811df63c663797d2ab57c5b";
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let original = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();

    sources.files.insert(path.into(), reviewed.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let transition = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    assert_eq!(catalog_shape(&transition), catalog_shape(&original));
    assert_eq!(transition.exclusions(), original.exclusions());
    assert_eq!(
        transition.stage_dispositions(),
        original.stage_dispositions()
    );

    sources.files.insert(other_path.into(), reviewed.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_for_provider(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
            Provider::GithubActions,
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == other_path
    ));
}

#[test]
fn reviewed_next_hop_ci_workflow_digest_is_admitted_without_weakening_unknown_digests() {
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let (_, next_digest) = reviewed_next_hop_workflow_digests()
        .iter()
        .find(|(path, _)| *path == ".github/workflows/ci.yml")
        .unwrap();
    sources
        .files
        .insert(".github/workflows/ci.yml".into(), (*next_digest).into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        )
        .is_ok()
    );

    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        d("unreviewed ci workflow edit"),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected))
            if rejected == ".github/workflows/ci.yml"
    ));
}

#[test]
fn constitution_release_replacement_workflow_admits_only_the_reviewed_patch() {
    const WORKFLOW: &str = ".github/workflows/constitution-sync.yml";
    let (_, next_digest) = reviewed_next_hop_workflow_digests()
        .iter()
        .find(|(path, _)| *path == WORKFLOW)
        .unwrap();
    let current = include_bytes!("../../../../.github/workflows/constitution-sync.yml");
    if bytes_digest(current) != *next_digest {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join(WORKFLOW);
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, current).unwrap();
        let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/constitution_release_replacement.patch");
        let result = std::process::Command::new("git")
            .current_dir(temp.path())
            .args(["apply", "--whitespace=nowarn"])
            .arg(patch)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        assert_eq!(bytes_digest(&std::fs::read(output).unwrap()), *next_digest);
    }

    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let baseline = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    sources.files.insert(WORKFLOW.into(), (*next_digest).into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let reviewed = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(catalog_shape(&baseline), catalog_shape(&reviewed));

    let other = ".github/workflows/docs.yml";
    sources.files.insert(other.into(), (*next_digest).into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration), &sources, &facts, Some(&executor),
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == other
    ));
}

#[test]
fn reviewed_attempt_scoped_ci_preserves_the_independent_check_plan() {
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        source::SEPARATE_CONSUMER_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let baseline = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    let prospective = ATTEMPT_SCOPED_WORKFLOW_DIGEST;
    assert!(is_reviewed_workflow_digest(
        ".github/workflows/ci.yml",
        "prior",
        Some(prospective)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/docs.yml",
        "prior",
        Some(prospective)
    ));
    sources
        .files
        .insert(".github/workflows/ci.yml".into(), prospective.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let candidate = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(candidate.obligations().len(), baseline.obligations().len());
    assert!(
        candidate
            .obligations()
            .iter()
            .zip(baseline.obligations())
            .all(|(after, before)| after.key == before.key
                && after.kind == before.kind
                && after.role == before.role)
    );
}

#[test]
fn reviewed_next_hop_docs_workflow_digest_preserves_checks_and_stays_path_bound() {
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let original = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    let installer_digest =
        "sha256:03c0add60a54485649b387151e9ec8a50c032fa5dcad05fb32d83a5d7a8677e2";
    sources
        .files
        .insert(".github/workflows/docs.yml".into(), installer_digest.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let updated = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(original.obligations().len(), updated.obligations().len());
    assert!(
        original
            .obligations()
            .iter()
            .zip(updated.obligations())
            .all(|(before, after)| before.key == after.key
                && before.kind == after.kind
                && before.role == after.role)
    );

    sources
        .files
        .insert(".github/workflows/ci.yml".into(), installer_digest.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected))
            if rejected == ".github/workflows/ci.yml"
    ));
}

#[test]
fn reviewed_release_host_staging_digest_preserves_catalog_and_is_path_bound() {
    let release_path = ".github/workflows/release.yml";
    let other_path = ".github/workflows/docs.yml";
    let staging_digest = "sha256:849bb57ca0550650e7cd0300f7e7bcc52b8691363efb1c107ce12763242ff439";
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let baseline = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();

    sources
        .files
        .insert(release_path.into(), staging_digest.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let transition = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(catalog_shape(&transition), catalog_shape(&baseline));

    sources
        .files
        .insert(other_path.into(), staging_digest.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        ),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == other_path
    ));
}

#[test]
fn exact_consumer_split_workflow_admits_two_independently_required_recipes() {
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let obligation = |catalog: &RequiredCatalog, job: &str, check: &str| {
        catalog.obligations().iter().any(|row| {
            row.key.job == job
                && row.key.profile == format!("{REQUIRED_PROFILE}/{check}")
                && row.kind == CheckKind::SourceCi
        })
    };
    let combined = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert!(obligation(
        &combined,
        "supabase-consumer",
        "supabase-consumer"
    ));
    assert!(!obligation(&combined, "test-core-library", "core-library"));

    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        source::SEPARATE_CONSUMER_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let separate = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert!(obligation(
        &separate,
        "supabase-consumer",
        "supabase-consumer-fixtures"
    ));
    assert!(obligation(&separate, "test-core-library", "core-library"));
    assert!(obligation(
        &separate,
        "test-core-status",
        "selective-core-status"
    ));
    assert!(!obligation(
        &separate,
        "supabase-consumer",
        "supabase-consumer"
    ));
    assert_eq!(
        separate.obligations().len(),
        combined.obligations().len() + 1
    );
}

#[test]
fn scheduled_docs_recovery_workflow_transition_is_exact_and_path_scoped() {
    let path = ".github/workflows/docs_autosync.yml";
    let digest = "sha256:3350cbce1715f654898d0d49488a27dae5f1de3bc0d6e8dbf8b1f94bdddc67c3";
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();

    assert!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        )
        .is_ok()
    );
    sources.files.insert(path.into(), digest.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        )
        .is_ok()
    );
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/docs.yml",
        "",
        Some(digest),
    ));

    sources
        .files
        .insert(path.into(), d("unreviewed docs auto-sync workflow"));
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == path
    ));
}

#[test]
fn accepted_executor_never_authorizes_unknown_candidate_execution_surfaces() {
    let executor = accepted_executor();
    for path in [
        ".github/workflows/new.yml",
        ".github/actions/new/action.yml",
        ".github/scripts/new.sh",
        ".buildkite/pipeline.yml",
        ".circleci/config.yml",
        ".gitlab-ci.yml",
        "Jenkinsfile",
    ] {
        let (mut declaration, mut sources, facts) = accepted_executor_inputs();
        sources.files.insert(path.into(), d("new source"));
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        assert!(
            matches!(
                required_source_catalog_with_executor(Some(&declaration), &sources, &facts, Some(&executor)),
                Err(PlanningFailure::UnsupportedSource(rejected)) if rejected == path
            ),
            "candidate source {path}"
        );
    }
}

#[test]
fn legacy_catalog_also_requires_exact_complete_pinned_carrier() {
    for path in [
        ".github/actions/source-ci-profile/action.yml",
        ".github/scripts/release-build.sh",
        "assets/tools/ci_event_context.rs",
    ] {
        for missing in [false, true] {
            let (mut declaration, mut sources, facts) = accepted_executor_inputs();
            if missing {
                sources.files.remove(path);
            } else {
                sources
                    .files
                    .insert(path.into(), d("changed legacy carrier"));
            }
            declaration.reviewed_sources_digest = sources.digest().unwrap();
            let failure =
                required_source_catalog_with_executor(Some(&declaration), &sources, &facts, None)
                    .unwrap_err();
            assert!(
                matches!(failure,
                    PlanningFailure::MissingSource(ref rejected)
                    | PlanningFailure::ControllerContractUnsupported(ref rejected) if rejected == path
                ),
                "{path}, missing={missing}: {failure:?}"
            );
        }
    }
    for path in [
        ".github/actions/extra/action.yml",
        ".github/scripts/extra.sh",
    ] {
        let (mut declaration, mut sources, facts) = accepted_executor_inputs();
        sources.files.insert(path.into(), d("extra legacy carrier"));
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        assert!(matches!(
            required_source_catalog_with_executor(Some(&declaration), &sources, &facts, None),
            Err(PlanningFailure::UnsupportedSource(rejected)) if rejected == path
        ));
    }
}
fn identity() -> MaterialIdentity {
    MaterialIdentity {
        repository: "github.com/DecapodLabs/decapod".into(),
        work_branch: "work/feature".into(),
        head_revision: "a".repeat(40),
        base_branch: "master".into(),
        accepted_base_revision: "b".repeat(40),
        history_digest: d("history"),
        tree_digest: d("tree"),
        configuration_digest: d("config"),
        workflow_digest: d("workflows"),
        toolchain_digest: d("tools"),
        candidate_digest: d("candidate"),
    }
}
fn catalog() -> RequiredCatalog {
    let (decl, files, facts, release) = inputs();
    required_catalog(Some(&decl), &files, &facts, &release).unwrap()
}
fn bindings(catalog: &RequiredCatalog) -> (ExecutionPolicy, BTreeMap<CheckKey, ExecutionBinding>) {
    let map: BTreeMap<_, _> = catalog
        .obligations()
        .iter()
        .map(|o| {
            (
                o.key.clone(),
                ExecutionBinding {
                    role: o.role,
                    definition_digest: o.definition_digest.clone(),
                    invocation_digest: d(&o.key.profile),
                    toolchain_digest: d("tool"),
                    executor: Provider::Native,
                    dependencies: Vec::new(),
                },
            )
        })
        .collect();
    let policy = ExecutionPolicy {
        buildkite_preflights: false,
        github_actions_preflights: false,
        executors: map.keys().map(|k| (k.clone(), Provider::Native)).collect(),
    };
    (policy, map)
}
fn compiled() -> CompiledProfile {
    let catalog = catalog();
    let (policy, bindings) = bindings(&catalog);
    compile_plan(
        catalog,
        &policy,
        &bindings,
        &identity(),
        &d("governance policy"),
    )
    .unwrap()
}
fn state() -> PublicationState {
    PublicationState {
        identity: identity(),
        governance_policy_digest: d("governance policy"),
        governance_worktree_digest: d("governance"),
        governance_index_digest: d("governance"),
        governance_commit_digest: d("governance"),
        uncommitted_paths: BTreeSet::new(),
    }
}
fn target() -> TargetObservation {
    TargetObservation {
        invocation_id: "run-1".into(),
        repository: identity().repository,
        branch: "master".into(),
        revision: "b".repeat(40),
    }
}
fn success(profile: &CompiledProfile) -> SuiteEvidence {
    SuiteEvidence {
        schema_version: evidence::SCHEMA_VERSION.into(),
        expected_plan_digest: profile.plan().digest().unwrap(),
        before: identity(),
        after: identity(),
        facts: profile.facts().clone(),
        results: profile
            .plan()
            .checks
            .iter()
            .map(|c| CheckResult {
                key: c.key.clone(),
                definition_digest: c.definition_digest.clone(),
                invocation_digest: c.invocation_digest.clone(),
                toolchain_digest: c.toolchain_digest.clone(),
                executor: c.executor,
                identity: identity(),
                observation: Observation::Executed {
                    execution_id: format!("run/{}", c.key.profile),
                    conclusion: Conclusion::Success,
                    exit_code: Some(0),
                    output_digest: d("output"),
                    artifact_digest: (c.kind == CheckKind::CandidateBuild)
                        .then(|| d("actual candidate")),
                },
            })
            .collect(),
    }
}

#[test]
fn core_catalog_keeps_all_source_rows_platforms_and_candidate_without_release_packaging() {
    let c = catalog();
    assert!(!c.obligations.is_empty());
    assert_eq!(
        c.obligations
            .iter()
            .filter(|o| o.kind == CheckKind::DerivedRelease)
            .count(),
        0
    );
    assert_eq!(
        c.obligations
            .iter()
            .filter(|o| o.kind == CheckKind::CandidateBuild)
            .count(),
        1
    );
    assert!(
        c.obligations
            .iter()
            .any(|o| o.key.matrix.get("os").is_some_and(|v| v == "macos-latest"))
    );
    assert!(c.obligations.iter().any(|o| {
        o.key
            .matrix
            .get("target")
            .is_some_and(|v| v == "aarch64-unknown-linux-musl")
    }));
    for job in ["health", "validate"] {
        assert!(
            c.obligations
                .iter()
                .any(|o| o.key.job == job && o.role == InvocationRole::ProjectPrerequisites)
        );
    }
    assert!(
        c.obligations
            .iter()
            .any(|o| o.key.job == "integration-prepare")
    );
    assert!(
        c.obligations
            .iter()
            .any(|o| o.key.job == "integration-status")
    );
}

#[test]
fn missing_unknown_and_stale_profile_are_actionable_failures() {
    let (mut decl, mut files, facts, release) = inputs();
    assert!(matches!(
        required_catalog(None, &files, &facts, &release),
        Err(PlanningFailure::MissingProfile)
    ));
    decl.id = "unknown".into();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::UnknownProfile(_))
    ));
    decl.id = REQUIRED_PROFILE.into();
    files
        .files
        .insert(".github/workflows/new.yml".into(), d("new workflow"));
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::SourceContractChanged)
    ));
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::UnsupportedSource(_))
    ));
}

#[test]
fn edited_compiled_selection_helper_and_unknown_provider_cannot_be_auto_blessed() {
    let (mut decl, mut files, facts, release) = inputs();
    files.files.insert(
        "assets/tools/source_ci_profile.rs".into(),
        d("modified helper"),
    );
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::ControllerContractUnsupported(path))
            if path == "assets/tools/source_ci_profile.rs"
    ));
    let (mut decl, mut files, facts, release) = inputs();
    files
        .files
        .insert(".buildkite/pipeline.yml".into(), d("new provider"));
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::UnsupportedSource(_))
    ));
}

#[test]
fn missing_source_and_self_referential_config_are_rejected() {
    let (mut decl, mut files, facts, release) = inputs();
    files.files.remove(".github/workflows/ci.yml");
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::MissingSource(_))
    ));
    files.files.insert(".decapod/config.toml".into(), d("self"));
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::SourceContractChanged)
    ));
}

#[test]
fn exclusions_are_recomputed_from_source_facts_not_provider_skip_results() {
    let (decl, files, mut facts, release) = inputs();
    let full = required_catalog(Some(&decl), &files, &facts, &release).unwrap();
    facts.changed_paths = ["README.md".into()].into();
    let docs = required_catalog(Some(&decl), &files, &facts, &release).unwrap();
    assert!(!docs.exclusions().is_empty());
    assert_ne!(full.source_inventory_digest, docs.source_inventory_digest);
    assert!(
        docs.obligations
            .iter()
            .any(|o| o.kind == CheckKind::CandidateBuild)
    );
    assert!(
        !docs
            .obligations
            .iter()
            .any(|o| o.kind == CheckKind::DerivedRelease)
    );
    assert!(
        docs.exclusions
            .iter()
            .any(|o| o.key.profile.ends_with("selective-core-1"))
    );
}

#[test]
fn every_missing_binding_is_blocking_including_workflow_owned_and_foreign_platform() {
    let c = catalog();
    let (policy, all) = bindings(&c);
    for key in all.keys() {
        let mut fewer = all.clone();
        fewer.remove(key);
        assert!(matches!(
            compile_plan(c.clone(), &policy, &fewer, &identity(), &d("policy")),
            Err(PlanningFailure::MissingBinding(_))
        ));
    }
}

#[test]
fn extra_wrong_role_recursive_and_wrong_backend_bindings_fail() {
    for case in 0..4 {
        let c = catalog();
        let (policy, mut bindings) = bindings(&c);
        let key = bindings.keys().next().unwrap().clone();
        match case {
            0 => {
                let mut k = key.clone();
                k.job = "extra".into();
                bindings.insert(k, bindings[&key].clone());
            }
            1 => bindings.get_mut(&key).unwrap().role = InvocationRole::FullValidator,
            2 => bindings.get_mut(&key).unwrap().executor = Provider::Buildkite,
            _ => bindings
                .get_mut(&key)
                .unwrap()
                .dependencies
                .push(Dependency::ValidationReceipt),
        }
        assert!(compile_plan(c, &policy, &bindings, &identity(), &d("policy")).is_err());
    }
}

#[test]
fn native_and_mixed_remote_policies_have_same_required_inventory() {
    let c = catalog();
    let (mut policy, mut bindings) = bindings(&c);
    let native = compile_plan(c.clone(), &policy, &bindings, &identity(), &d("policy")).unwrap();
    policy.buildkite_preflights = true;
    for (key, executor) in &mut policy.executors {
        *executor = key.provider;
        bindings.get_mut(key).unwrap().executor = *executor;
    }
    let remote = compile_plan(c.clone(), &policy, &bindings, &identity(), &d("policy")).unwrap();
    assert_eq!(
        native.plan.source_inventory_digest,
        remote.plan.source_inventory_digest
    );
    assert_eq!(
        native
            .plan
            .checks
            .iter()
            .map(|c| &c.key)
            .collect::<Vec<_>>(),
        remote
            .plan
            .checks
            .iter()
            .map(|c| &c.key)
            .collect::<Vec<_>>()
    );
    policy.buildkite_preflights = false;
    assert!(compile_plan(c, &policy, &bindings, &identity(), &d("policy")).is_err());
}

#[test]
fn prerequisites_are_explicitly_partial_never_public_readiness() {
    assert_eq!(
        ProjectPrerequisites::Passed.readiness_verdict(),
        Verdict::NotReady
    );
    assert_eq!(
        publication_exit_code(&Ok(ProjectPrerequisites::Passed.readiness_verdict())),
        1
    );
    assert!(matches!(
        freeze(
            "run-1",
            ProjectPrerequisites::Failed,
            &compiled(),
            &state(),
            &target()
        ),
        Err(LifecycleFailure::PrerequisitesFailed)
    ));
}

#[test]
fn frozen_exact_head_with_complete_evidence_is_the_only_success() {
    let profile = compiled();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &profile,
        &state(),
        &target(),
    )
    .unwrap();
    let evidence = success(&profile);
    assert_eq!(
        publication_exit_code(&finish(
            &frozen,
            &profile,
            &state(),
            &target(),
            ProviderOutcome::Complete(&evidence)
        )),
        0
    );
    for outcome in [
        ProviderOutcome::Pending,
        ProviderOutcome::Failed("missing adapter"),
    ] {
        assert_eq!(
            publication_exit_code(&finish(&frozen, &profile, &state(), &target(), outcome)),
            1
        );
    }
    let mut missing = evidence;
    missing.results.clear();
    assert_eq!(
        publication_exit_code(&finish(
            &frozen,
            &profile,
            &state(),
            &target(),
            ProviderOutcome::Complete(&missing)
        )),
        1
    );
}

#[test]
fn fresh_target_equality_is_required_before_and_after_run() {
    let profile = compiled();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &profile,
        &state(),
        &target(),
    )
    .unwrap();
    for case in 0..4 {
        let mut target = target();
        match case {
            0 => target.revision = "c".repeat(40),
            1 => target.branch = "other".into(),
            2 => target.repository = "other".into(),
            _ => target.invocation_id = "old-run".into(),
        }
        assert!(matches!(
            freeze(
                "run-1",
                ProjectPrerequisites::Passed,
                &profile,
                &state(),
                &target
            ),
            Err(LifecycleFailure::StaleBase)
        ));
        assert!(matches!(
            finish(
                &frozen,
                &profile,
                &state(),
                &target,
                ProviderOutcome::Complete(&success(&profile))
            ),
            Err(LifecycleFailure::StaleBase)
        ));
    }
}

#[test]
fn all_commits_including_governance_only_and_receipt_writes_invalidate_readiness() {
    let profile = compiled();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &profile,
        &state(),
        &target(),
    )
    .unwrap();
    for case in 0..5 {
        let mut current = state();
        match case {
            0 => current.identity.head_revision = "c".repeat(40),
            1 => current.identity.history_digest = d("new history"),
            2 => current.governance_worktree_digest = d("new receipt"),
            3 => current.governance_index_digest = d("staged receipt"),
            _ => {
                current
                    .uncommitted_paths
                    .insert(".decapod/governance.json".into());
            }
        }
        assert_eq!(
            publication_exit_code(&finish(
                &frozen,
                &profile,
                &current,
                &target(),
                ProviderOutcome::Complete(&success(&profile))
            )),
            1
        );
    }
}

#[test]
fn stale_config_governance_policy_workflow_toolchain_or_tree_never_pass() {
    let profile = compiled();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &profile,
        &state(),
        &target(),
    )
    .unwrap();
    for mutate in [
        (|s: &mut PublicationState| s.identity.configuration_digest = d("new"))
            as fn(&mut PublicationState),
        |s| s.governance_policy_digest = d("new"),
        |s| s.identity.workflow_digest = d("new"),
        |s| s.identity.toolchain_digest = d("new"),
        |s| s.identity.tree_digest = d("new"),
    ] {
        let mut current = state();
        mutate(&mut current);
        assert_eq!(
            publication_exit_code(&finish(
                &frozen,
                &profile,
                &current,
                &target(),
                ProviderOutcome::Complete(&success(&profile))
            )),
            1
        );
    }
}

#[test]
fn replanned_policy_and_changed_predicate_facts_require_new_proof() {
    let old = compiled();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &old,
        &state(),
        &target(),
    )
    .unwrap();
    let (decl, files, mut facts, release) = inputs();
    facts.changed_paths = ["README.md".into()].into();
    let c = required_catalog(Some(&decl), &files, &facts, &release).unwrap();
    let (policy, bindings) = bindings(&c);
    let new = compile_plan(c, &policy, &bindings, &identity(), &d("governance policy")).unwrap();
    assert!(matches!(
        finish(
            &frozen,
            &new,
            &state(),
            &target(),
            ProviderOutcome::Complete(&success(&new))
        ),
        Err(LifecycleFailure::StalePolicy)
    ));
}

#[test]
fn repeated_final_verification_is_stable_and_never_rewrites_governance() {
    let profile = compiled();
    let state = state();
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::Passed,
        &profile,
        &state,
        &target(),
    )
    .unwrap();
    let proof = success(&profile);
    let before = state.governance_worktree_digest.clone();
    for _ in 0..3 {
        assert_eq!(
            finish(
                &frozen,
                &profile,
                &state,
                &target(),
                ProviderOutcome::Complete(&proof)
            ),
            Ok(Verdict::Ready)
        );
    }
    assert_eq!(before, state.governance_worktree_digest);
}

#[test]
fn modified_known_workflow_cannot_be_blessed_by_only_repinning_project_config() {
    let (mut decl, mut files, facts, release) = inputs();
    files.files.insert(
        ".github/workflows/docs_autosync.yml".into(),
        d("new pull_request trigger"),
    );
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::SourceContractChanged)
    ));
    decl.reviewed_sources_digest = files.digest().unwrap();
    assert!(matches!(
        required_catalog(Some(&decl), &files, &facts, &release),
        Err(PlanningFailure::ControllerContractUnsupported(path))
            if path == ".github/workflows/docs_autosync.yml"
    ));
}

#[test]
fn source_matrix_keys_preserve_actual_workflow_axes() {
    assert_eq!(
        matrix("test", Some("plugins")).unwrap(),
        [("target".into(), "plugins".into())].into()
    );
    assert_eq!(
        matrix("test-core", Some("core-1")).unwrap(),
        [("shard".into(), "core-1".into())].into()
    );
    assert_eq!(
        matrix("test-cli", Some("cli-1")).unwrap(),
        [("shard".into(), "cli-1".into())].into()
    );
    assert_eq!(
        matrix("musl-publication", Some("x86_64-unknown-linux-musl")).unwrap(),
        [
            ("target".into(), "x86_64-unknown-linux-musl".into()),
            ("execution".into(), "native".into())
        ]
        .into()
    );
    assert_eq!(
        matrix("musl-publication", Some("aarch64-unknown-linux-musl")).unwrap(),
        [
            ("target".into(), "aarch64-unknown-linux-musl".into()),
            ("execution".into(), "QEMU user-mode".into())
        ]
        .into()
    );
}

#[test]
fn unknown_matrix_shape_requires_explicit_adapter_reconciliation() {
    assert_eq!(
        matrix("new-job", Some("foo")),
        Err(PlanningFailure::SourceContractChanged)
    );
    assert_eq!(
        matrix("musl-publication", Some("new-target")),
        Err(PlanningFailure::SourceContractChanged)
    );
}

#[test]
fn source_catalog_keeps_every_logical_row_once_on_buildkite() {
    let c = catalog();
    let paths: Vec<_> = c.facts.changed_paths.iter().cloned().collect();
    let mut expected_required = BTreeSet::new();
    let mut expected_excluded = BTreeSet::new();
    for job in source::inventory(&paths, false) {
        let members = if job.checks.is_empty() {
            vec!["workflow-owned"]
        } else {
            job.checks.clone()
        };
        for id in members {
            let check_key = key(
                job.workflow,
                job.job,
                matrix(job.job, job.matrix).unwrap(),
                id,
            );
            assert_eq!(check_key.provider, Provider::Buildkite);
            let required = job.applicable
                && (id == "workflow-owned"
                    || source::selected(source::find_check(id).unwrap(), &paths, false));
            if required {
                assert!(expected_required.insert(check_key));
            } else {
                assert!(expected_excluded.insert(check_key));
            }
        }
    }
    assert_eq!(
        c.obligations
            .iter()
            .filter(|o| o.kind == CheckKind::SourceCi)
            .map(|o| o.key.clone())
            .collect::<BTreeSet<_>>(),
        expected_required
    );
    assert_eq!(
        c.exclusions
            .iter()
            .map(|o| o.key.clone())
            .collect::<BTreeSet<_>>(),
        expected_excluded
    );
    assert!(
        c.obligations
            .iter()
            .all(|o| o.key.provider == Provider::Buildkite)
    );
    assert_eq!(c.obligations.len(), expected_required.len() + 1);
    assert!(
        c.stage_dispositions()
            .iter()
            .any(|row| row.stage == "github-pull-request-ci"
                && row.disposition == StageDispositionKind::NonApplicable
                && row.evidence_scope == "no_github_actions_execution_or_assurance_claim")
    );
}

#[test]
fn github_success_never_substitutes_for_buildkite_preflight() {
    let c = catalog();
    let (mut policy, mut bindings) = bindings(&c);
    policy.buildkite_preflights = true;
    for (key, executor) in &mut policy.executors {
        *executor = Provider::Buildkite;
        bindings.get_mut(key).unwrap().executor = *executor;
    }
    let profile = compile_plan(c, &policy, &bindings, &identity(), &d("policy")).unwrap();
    let mut proof = success(&profile);
    for row in &mut proof.results {
        row.key.provider = Provider::GithubActions;
        row.executor = Provider::GithubActions;
    }
    assert_eq!(
        evidence::verify(profile.plan(), &identity(), profile.facts(), &proof).verdict,
        Verdict::NotReady
    );
}

#[test]
fn true_mode_routes_all_source_and_candidate_builds_only_to_buildkite() {
    for executor in [
        Provider::GithubActions,
        Provider::Buildkite,
        Provider::Native,
    ] {
        let c = catalog();
        let (mut policy, mut bindings) = bindings(&c);
        policy.buildkite_preflights = true;
        for (key, route) in &mut policy.executors {
            *route = executor;
            bindings.get_mut(key).unwrap().executor = executor;
        }
        let result = compile_plan(c, &policy, &bindings, &identity(), &d("policy"));
        if executor == Provider::Buildkite {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(PlanningFailure::InvalidBinding(_))));
        }
    }
    let c = catalog();
    let (mut policy, mut bindings) = bindings(&c);
    policy.buildkite_preflights = true;
    for (key, route) in &mut policy.executors {
        *route = Provider::Buildkite;
        bindings.get_mut(key).unwrap().executor = Provider::Buildkite;
    }
    let candidate = c
        .obligations()
        .iter()
        .find(|o| o.kind == CheckKind::CandidateBuild)
        .unwrap()
        .key
        .clone();
    policy
        .executors
        .insert(candidate.clone(), Provider::GithubActions);
    bindings.get_mut(&candidate).unwrap().executor = Provider::GithubActions;
    assert!(matches!(
        compile_plan(c, &policy, &bindings, &identity(), &d("policy")),
        Err(PlanningFailure::InvalidBinding(key)) if key == candidate
    ));
}

#[test]
fn native_mode_retains_complete_platform_obligations() {
    let c = catalog();
    let (policy, mut bindings) = bindings(&c);
    let foreign = c
        .obligations()
        .iter()
        .find(|o| {
            o.key
                .matrix
                .get("os")
                .is_some_and(|os| os == "macos-latest")
        })
        .unwrap()
        .key
        .clone();
    bindings.remove(&foreign);
    assert!(matches!(
        compile_plan(c, &policy, &bindings, &identity(), &d("policy")),
        Err(PlanningFailure::MissingBinding(key)) if key == foreign
    ));
}

#[test]
fn core_dispositions_require_real_source_builds_and_claim_no_release_assurance() {
    let (declaration, mut sources, facts, _) = inputs();
    for path in [".github/release.toml", "dist.toml", "dist-workspace.toml"] {
        sources.files.remove(path);
    }
    let declaration = ProfileDeclaration {
        reviewed_sources_digest: sources.digest().unwrap(),
        ..declaration
    };
    let catalog = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    for obligation in catalog.obligations() {
        let disposition = catalog
            .stage_dispositions()
            .iter()
            .find(|d| d.key.as_ref() == Some(&obligation.key))
            .unwrap();
        assert_eq!(disposition.disposition, StageDispositionKind::Real);
        assert_eq!(
            disposition.evidence_scope,
            "authenticated_execution_required"
        );
        assert_ne!(obligation.kind, CheckKind::DerivedRelease);
    }
    for stage in ["publish", "deploy"] {
        let row = catalog
            .stage_dispositions()
            .iter()
            .find(|d| d.stage == stage)
            .unwrap();
        assert_eq!(row.disposition, StageDispositionKind::Mocked);
        assert_eq!(
            row.evidence_scope,
            "simulation_only_no_execution_or_assurance_claim"
        );
        assert!(row.key.is_none());
    }
    let release = catalog
        .stage_dispositions()
        .iter()
        .find(|d| d.stage == "derived-release-packaging")
        .unwrap();
    assert_eq!(release.disposition, StageDispositionKind::NonApplicable);
    assert!(release.reason.contains("#1399"));
    assert_eq!(release.evidence_scope, "no_release_packaging_assurance");
}

#[test]
fn provider_owned_prerequisites_require_remote_rows_and_complete_actual_evidence() {
    let c = catalog();
    let (mut policy, mut bindings) = bindings(&c);
    policy.buildkite_preflights = true;
    for (key, binding) in &mut bindings {
        binding.executor = Provider::Buildkite;
        policy.executors.insert(key.clone(), Provider::Buildkite);
    }
    let profile =
        compile_plan(c, &policy, &bindings, &identity(), &d("governance policy")).unwrap();
    assert_eq!(
        ProjectPrerequisites::ProviderRequired.readiness_verdict(),
        Verdict::NotReady
    );
    let frozen = freeze(
        "run-1",
        ProjectPrerequisites::ProviderRequired,
        &profile,
        &state(),
        &target(),
    )
    .unwrap();
    assert!(
        finish(
            &frozen,
            &profile,
            &state(),
            &target(),
            ProviderOutcome::Pending
        )
        .is_err()
    );
    let mut evidence = success(&profile);
    let row = evidence
        .results
        .iter()
        .position(|row| {
            row.key.profile.ends_with("/health")
                || row.key.profile.ends_with("/standalone-validation")
        })
        .unwrap();
    evidence.results.remove(row);
    assert!(
        finish(
            &frozen,
            &profile,
            &state(),
            &target(),
            ProviderOutcome::Complete(&evidence)
        )
        .is_err()
    );
    assert_eq!(
        finish(
            &frozen,
            &profile,
            &state(),
            &target(),
            ProviderOutcome::Complete(&success(&profile))
        )
        .unwrap(),
        Verdict::Ready
    );
    assert!(
        freeze(
            "run-1",
            ProjectPrerequisites::ProviderRequired,
            &compiled(),
            &state(),
            &target()
        )
        .is_err()
    );
    let mut without_project_rows = profile;
    without_project_rows.provider_prerequisites_required = false;
    assert!(
        freeze(
            "run-1",
            ProjectPrerequisites::ProviderRequired,
            &without_project_rows,
            &state(),
            &target()
        )
        .is_err()
    );
}

#[test]
fn missing_required_build_and_test_contracts_never_compile_an_empty_profile() {
    for path in [
        "assets/tools/source_ci_profile.rs",
        ".github/workflows/ci.yml",
    ] {
        let (mut declaration, mut sources, facts, _) = inputs();
        sources.files.remove(path);
        // Even a matching inventory declaration cannot bless missing coverage.
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        let error = required_source_catalog(Some(&declaration), &sources, &facts).unwrap_err();
        assert_eq!(error, PlanningFailure::MissingSource(path.into()));
        let diagnostic = error.to_string();
        assert!(diagnostic.contains("agent must restore or reconcile"));
        assert!(diagnostic.contains("rerun decapod validate"));
    }
}

#[test]
fn controller_mismatch_is_distinct_only_after_complete_inventory_review() {
    for path in [
        ".github/workflows/ci.yml",
        "assets/tools/source_ci_profile.rs",
        "assets/tools/ci_event_context.rs",
    ] {
        let (mut declaration, mut sources, facts, _) = inputs();
        sources.files.insert(path.into(), d("candidate contract"));
        let error = required_source_catalog(Some(&declaration), &sources, &facts).unwrap_err();
        assert_eq!(error, PlanningFailure::SourceContractChanged);
        assert!(
            error
                .to_string()
                .starts_with("PROOF_PROFILE_RECONCILIATION_REQUIRED:")
        );
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        let error = required_source_catalog(Some(&declaration), &sources, &facts).unwrap_err();
        assert_eq!(
            error,
            PlanningFailure::ControllerContractUnsupported(path.into())
        );
        let detail = error.to_string();
        assert!(detail.starts_with("CONTROLLER_CONTRACT_UNSUPPORTED:"));
        assert!(detail.contains("controller does not support this reviewed source contract"));
        assert!(detail.contains("independently supported controller"));
        assert!(detail.contains("preserve the blocker if none is available"));

        sources
            .files
            .insert(".github/workflows/new.yml".into(), d("unknown workflow"));
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        assert!(matches!(
            required_source_catalog(Some(&declaration), &sources, &facts),
            Err(PlanningFailure::UnsupportedSource(_))
        ));
        sources.files.remove(".github/workflows/ci.yml");
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        assert!(matches!(
            required_source_catalog(Some(&declaration), &sources, &facts),
            Err(PlanningFailure::MissingSource(_))
        ));
    }
}

#[test]
fn github_source_ci_keeps_all_reviewed_obligations_and_requires_its_own_bindings() {
    let (declaration, sources, facts, _) = inputs();
    let baseline = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    let github = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        None,
        Provider::GithubActions,
    )
    .unwrap();
    let logical_graph = |catalog: &RequiredCatalog| {
        let rows: Vec<_> = catalog
            .obligations()
            .iter()
            .map(|obligation| {
                let mut key = obligation.key.clone();
                key.provider = Provider::Native;
                (key, obligation.role)
            })
            .collect();
        let excluded: Vec<_> = catalog
            .exclusions()
            .iter()
            .map(|exclusion| {
                let mut key = exclusion.key.clone();
                key.provider = Provider::Native;
                (key, exclusion.rule.clone())
            })
            .collect();
        (rows, excluded)
    };
    assert_eq!(logical_graph(&baseline), logical_graph(&github));
    assert_ne!(
        baseline.source_inventory_digest,
        github.source_inventory_digest
    );

    let (mut policy, mut bindings) = bindings(&github);
    policy.github_actions_preflights = true;
    for (key, binding) in &mut bindings {
        binding.executor = Provider::GithubActions;
        policy
            .executors
            .insert(key.clone(), Provider::GithubActions);
    }
    let compiled = compile_plan(
        github.clone(),
        &policy,
        &bindings,
        &identity(),
        &d("policy"),
    )
    .unwrap();
    assert!(compiled.provider_prerequisites_required);
    assert!(!compiled.plan.buildkite_enabled);
    let key = github.obligations().first().unwrap().key.clone();
    bindings.remove(&key);
    assert!(matches!(
        compile_plan(github.clone(), &policy, &bindings, &identity(), &d("policy")),
        Err(PlanningFailure::MissingBinding(missing)) if missing == key
    ));
    policy.buildkite_preflights = true;
    assert!(matches!(
        compile_plan(github, &policy, &bindings, &identity(), &d("policy")),
        Err(PlanningFailure::InvalidPlan(_))
    ));
}

#[test]
fn reviewed_release_workflow_pair_preserves_source_obligations_and_rejects_partial_activation() {
    let executor = accepted_executor();
    let (mut declaration, original_sources, facts) = accepted_executor_inputs();
    let original = required_source_catalog_with_executor(
        Some(&declaration),
        &original_sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    let build_catalog = |declaration: &mut ProfileDeclaration, sources: &SourceInventory| {
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        required_source_catalog_with_executor(Some(declaration), sources, &facts, Some(&executor))
    };

    let mut split = original_sources.clone();
    split.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        SPLIT_RELEASE_WORKFLOW_DIGEST.into(),
    );
    assert!(matches!(
        build_catalog(&mut declaration, &split),
        Err(PlanningFailure::MissingSource(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));
    split.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let updated = build_catalog(&mut declaration, &split).unwrap();
    assert_eq!(original.obligations().len(), updated.obligations().len());
    assert!(
        original
            .obligations()
            .iter()
            .zip(updated.obligations())
            .all(|(before, after)| {
                before.key == after.key && before.kind == after.kind && before.role == after.role
            })
    );
    assert_eq!(original.exclusions(), updated.exclusions());

    let mut duplicate = original_sources;
    duplicate.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    assert!(matches!(
        build_catalog(&mut declaration, &duplicate),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));

    let unexpected = ".github/workflows/release-images-copy.yml";
    split
        .files
        .insert(unexpected.into(), RELEASE_IMAGES_WORKFLOW_DIGEST.into());
    assert!(matches!(
        build_catalog(&mut declaration, &split),
        Err(PlanningFailure::UnsupportedSource(path)) if path == unexpected
    ));
    split.files.remove(unexpected);
    split.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        d("different image workflow"),
    );
    assert!(matches!(
        build_catalog(&mut declaration, &split),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));

    // Issue #2258: reviewed native amd64/arm64 release-images.yml digest is admitted
    // alongside the current split release-images workflow without changing PR obligations.
    split.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let native_images = build_catalog(&mut declaration, &split).unwrap();
    assert_eq!(
        original.obligations().len(),
        native_images.obligations().len()
    );
    assert!(
        original
            .obligations()
            .iter()
            .zip(native_images.obligations())
            .all(|(before, after)| {
                before.key == after.key && before.kind == after.kind && before.role == after.role
            })
    );
    assert_eq!(original.exclusions(), native_images.exclusions());

    // Native release-images.yml remains rejected without the matching split release.yml.
    let mut native_without_split = split.clone();
    native_without_split.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        reviewed_workflow_digests()
            .iter()
            .find(|(path, _)| *path == RELEASE_WORKFLOW_PATH)
            .unwrap()
            .1
            .into(),
    );
    assert!(matches!(
        build_catalog(&mut declaration, &native_without_split),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));

    // Issue #2159: reviewed glibc-floor release.yml digest is admitted alongside
    // split release-images.yml without changing PR obligations or exclusions.
    let mut glibc_release = split.clone();
    glibc_release.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST.into(),
    );
    glibc_release.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let glibc_updated = build_catalog(&mut declaration, &glibc_release).unwrap();
    assert_eq!(
        original.obligations().len(),
        glibc_updated.obligations().len()
    );
    assert!(
        original
            .obligations()
            .iter()
            .zip(glibc_updated.obligations())
            .all(|(before, after)| {
                before.key == after.key && before.kind == after.kind && before.role == after.role
            })
    );
    assert_eq!(original.exclusions(), glibc_updated.exclusions());

    // Without the paired release-images.yml, glibc-floor release.yml fails closed.
    glibc_release.files.remove(RELEASE_IMAGES_WORKFLOW_PATH);
    assert!(matches!(
        build_catalog(&mut declaration, &glibc_release),
        Err(PlanningFailure::MissingSource(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));

    // Wave-2 (#2159 v2): fixed Debian 12 smoke-command release.yml digest is admitted
    // alongside native split release-images.yml without changing PR obligations.
    let mut glibc_v2 = split.clone();
    glibc_v2.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V2.into(),
    );
    glibc_v2.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let glibc_v2_catalog = build_catalog(&mut declaration, &glibc_v2).unwrap();
    assert_eq!(
        original.obligations().len(),
        glibc_v2_catalog.obligations().len()
    );
    assert_eq!(original.exclusions(), glibc_v2_catalog.exclusions());

    // V3 (#2159 QEMU arm64 setup): release.yml registering docker/setup-qemu-action@v3
    // before the aarch64 Debian 12 smoke check preserves PR obligations and exclusions.
    let mut glibc_v3 = split.clone();
    glibc_v3.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3.into(),
    );
    glibc_v3.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let glibc_v3_catalog = build_catalog(&mut declaration, &glibc_v3).unwrap();
    assert_eq!(
        original.obligations().len(),
        glibc_v3_catalog.obligations().len()
    );
    assert_eq!(original.exclusions(), glibc_v3_catalog.exclusions());

    // Reviewed docs-dispatch successor: release.yml dispatching `docs-updated` from
    // `announce` under `native-owner == 'true'` preserves PR obligations and exclusions.
    let mut docs_dispatch = split.clone();
    docs_dispatch.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST.into(),
    );
    docs_dispatch.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    let docs_dispatch_catalog = build_catalog(&mut declaration, &docs_dispatch).unwrap();
    assert_eq!(
        original.obligations().len(),
        docs_dispatch_catalog.obligations().len()
    );
    assert_eq!(original.exclusions(), docs_dispatch_catalog.exclusions());

    // Without the paired release-images.yml, docs-dispatch release.yml fails closed.
    docs_dispatch.files.remove(RELEASE_IMAGES_WORKFLOW_PATH);
    assert!(matches!(
        build_catalog(&mut declaration, &docs_dispatch),
        Err(PlanningFailure::MissingSource(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));
}

#[test]
fn reviewed_cascade_workflows_admitted_only_at_exact_digests_without_changing_pr_obligations() {
    let (mut declaration, sources, facts, _) = inputs();
    let original = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();

    let emit_bytes = include_bytes!("../../../../tests/fixtures/emit-release-cascade.yml");
    let upgrade_bytes = include_bytes!("../../../../tests/fixtures/cascade-upgrade.yml");
    assert_eq!(
        bytes_digest(emit_bytes),
        EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST
    );
    assert_eq!(bytes_digest(upgrade_bytes), CASCADE_UPGRADE_WORKFLOW_DIGEST);
    let emit_text = std::str::from_utf8(emit_bytes).unwrap();
    let upgrade_text = std::str::from_utf8(upgrade_bytes).unwrap();
    assert!(
        !emit_text.contains("pull_request:"),
        "staged emit-release-cascade.yml must never carry a pull_request trigger"
    );
    assert!(
        !emit_text.contains("repositories: pincher,darkmatter,homebrew-tap"),
        "staged emit-release-cascade.yml must mint per-target tokens individually"
    );
    assert!(
        !upgrade_text.contains("pull_request:"),
        "staged cascade-upgrade.yml must never carry a pull_request trigger"
    );
    assert!(
        upgrade_text.contains("fix(deps): cascade upgrade")
            && upgrade_text.contains("--update-bazel-lock")
            && upgrade_text.contains("createCommitOnBranch"),
        "staged cascade-upgrade.yml must preserve v2 release-plz, Bazel lock, and verified signature contracts"
    );

    let mut with_cascade = sources.clone();
    with_cascade.files.insert(
        EMIT_RELEASE_CASCADE_WORKFLOW_PATH.into(),
        bytes_digest(emit_bytes),
    );
    with_cascade.files.insert(
        CASCADE_UPGRADE_WORKFLOW_PATH.into(),
        bytes_digest(upgrade_bytes),
    );
    declaration.reviewed_sources_digest = with_cascade.digest().unwrap();
    let admitted = required_source_catalog(Some(&declaration), &with_cascade, &facts).unwrap();
    assert_eq!(catalog_shape(&admitted), catalog_shape(&original));
    assert_eq!(admitted.exclusions(), original.exclusions());

    for path in [
        EMIT_RELEASE_CASCADE_WORKFLOW_PATH,
        CASCADE_UPGRADE_WORKFLOW_PATH,
    ] {
        let mut tampered = with_cascade.clone();
        tampered
            .files
            .insert(path.into(), d("tampered cascade workflow"));
        declaration.reviewed_sources_digest = tampered.digest().unwrap();
        assert!(matches!(
            required_source_catalog(Some(&declaration), &tampered, &facts),
            Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == path
        ));
    }

    let mut unexpected = with_cascade.clone();
    unexpected.files.insert(
        ".github/workflows/unexpected-cascade.yml".into(),
        EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = unexpected.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &unexpected, &facts),
        Err(PlanningFailure::UnsupportedSource(rejected))
            if rejected == ".github/workflows/unexpected-cascade.yml"
    ));
}

#[test]
fn docs_dispatch_release_workflow_next_hop_digest_matches_reviewed_patch() {
    assert!(is_reviewed_workflow_digest(
        RELEASE_WORKFLOW_PATH,
        "prior",
        Some(DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/ci.yml",
        "prior",
        Some(DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST)
    ));

    let current = include_bytes!("../../../../.github/workflows/release.yml");
    let patched_bytes = if bytes_digest(current) == DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST {
        current.to_vec()
    } else {
        let base_str = pre_parity_release_workflow(std::str::from_utf8(current).unwrap());
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join(RELEASE_WORKFLOW_PATH);
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, base_str.as_bytes()).unwrap();
        let patch_path = temp.path().join("release_announce_docs_dispatch.patch");
        std::fs::write(
            &patch_path,
            include_bytes!("../../../../tests/fixtures/release_announce_docs_dispatch.patch"),
        )
        .unwrap();
        let result = std::process::Command::new("git")
            .current_dir(temp.path())
            .args(["apply", "--whitespace=nowarn"])
            .arg(&patch_path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "patch failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let patched = std::fs::read(&output).unwrap();
        assert_eq!(
            bytes_digest(&patched),
            DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST
        );
        patched
    };

    let patched_str = std::str::from_utf8(&patched_bytes).unwrap();
    let announce = patched_str
        .split_once("\n  announce:\n")
        .expect("announce job exists")
        .1;
    assert!(announce.contains("needs.release-owner.outputs.native-owner == 'true'"));
    assert!(announce.contains("environment: release"));
    assert!(announce.contains("uses: actions/create-github-app-token@v2"));
    assert!(announce.contains("app-id: ${{ secrets.GH_APP_ID }}"));
    assert!(announce.contains("private-key: ${{ secrets.GH_APP_PRIVATE_KEY }}"));
    assert!(announce.contains("owner: DecapodLabs"));
    assert!(announce.contains("repositories: decapodlabs.github.io"));
    assert!(announce.contains("/repos/DecapodLabs/decapodlabs.github.io/dispatches"));
    assert!(announce.contains("event_type=docs-updated"));
    assert!(announce.contains("client_payload[product]=decapod"));
    assert!(announce.contains("RELEASE_TAG: ${{ needs.plan.outputs.tag }}"));
    assert!(announce.contains("client_payload[tag]=${RELEASE_TAG}"));
}

#[test]
fn wave2_attempt_scoped_ci_v2_and_combined_rustup_bash32_carrier_are_path_bound() {
    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        source::SEPARATE_CONSUMER_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let baseline = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();

    // Wave-2 (#2064/#2071 on sharded ci.yml)
    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let ci_v2 = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    assert_eq!(catalog_shape(&ci_v2), catalog_shape(&baseline));

    // Wave-2 (#2241 + #2314 combined carrier action)
    let combined_carrier =
        "sha256:122c35534209c7fcd1383823bbfe09e700e00926f6d9d5516ab6ad26d8897da8";
    sources.files.insert(
        ".github/actions/source-ci-profile/action.yml".into(),
        combined_carrier.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let carrier_v2 = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    assert_eq!(catalog_shape(&carrier_v2), catalog_shape(&baseline));

    // Path-bound rejection on another action path
    let other_path = ".github/actions/ci-context/action.yml";
    sources
        .files
        .insert(other_path.into(), combined_carrier.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_for_provider(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
            Provider::GithubActions,
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == other_path
    ));
}

#[test]
fn musl_timeout_workflow_admits_only_the_reviewed_patch_and_preserves_checks() {
    const WORKFLOW: &str = ".github/workflows/ci.yml";
    assert!(
        reviewed_next_hop_workflow_digests().contains(&(WORKFLOW, MUSL_TIMEOUT_WORKFLOW_DIGEST))
    );
    assert!(is_reviewed_workflow_digest(
        WORKFLOW,
        "prior",
        Some(MUSL_TIMEOUT_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/docs.yml",
        "prior",
        Some(MUSL_TIMEOUT_WORKFLOW_DIGEST)
    ));

    let current = include_bytes!("../../../../.github/workflows/ci.yml");
    if !matches!(
        bytes_digest(current).as_str(),
        MUSL_TIMEOUT_WORKFLOW_DIGEST | DOCKER_TIMEOUT_WORKFLOW_DIGEST
    ) {
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join(WORKFLOW);
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::write(&output, current).unwrap();
        let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ci_musl_timeout_2487.patch");
        let result = std::process::Command::new("git")
            .current_dir(temp.path())
            .args(["apply", "--whitespace=nowarn"])
            .arg(&patch)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "patch failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let patched = std::fs::read(&output).unwrap();
        assert_eq!(bytes_digest(&patched), MUSL_TIMEOUT_WORKFLOW_DIGEST);

        let before_str = std::str::from_utf8(current).unwrap();
        let after_str = std::str::from_utf8(&patched).unwrap();
        let diffs: Vec<_> = before_str
            .lines()
            .zip(after_str.lines())
            .enumerate()
            .filter(|(_, (before, after))| before != after)
            .collect();
        assert_eq!(before_str.lines().count(), after_str.lines().count());
        assert_eq!(
            diffs.len(),
            1,
            "expected only musl-publication timeout line to change"
        );
        assert_eq!(
            diffs[0].1,
            ("    timeout-minutes: 20", "    timeout-minutes: 40")
        );
    }

    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    sources
        .files
        .insert(WORKFLOW.into(), ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let baseline_gha = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    let baseline_bk = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();

    sources
        .files
        .insert(WORKFLOW.into(), MUSL_TIMEOUT_WORKFLOW_DIGEST.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let reviewed_gha = required_source_catalog_for_provider(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
        Provider::GithubActions,
    )
    .unwrap();
    let reviewed_bk = required_source_catalog_with_executor(
        Some(&declaration),
        &sources,
        &facts,
        Some(&executor),
    )
    .unwrap();
    assert_eq!(catalog_shape(&baseline_gha), catalog_shape(&reviewed_gha));
    assert_eq!(catalog_shape(&baseline_bk), catalog_shape(&reviewed_bk));
    assert_eq!(sources.consumer_proof(), source::ConsumerProof::Separate);

    // Path-bound rejection on another workflow path
    let other = ".github/workflows/docs.yml";
    sources
        .files
        .insert(other.into(), MUSL_TIMEOUT_WORKFLOW_DIGEST.into());
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog_for_provider(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
            Provider::GithubActions,
        ),
        Err(PlanningFailure::ControllerContractUnsupported(rejected)) if rejected == other
    ));
}

#[test]
fn docker_timeout_preserves_the_exact_split_workflow_and_required_checks() {
    const PATH: &str = ".github/workflows/ci.yml";
    let workflow = include_str!("../../../../.github/workflows/ci.yml");
    // Check the exact pair in both the controller release and the later activation.
    let before = workflow.replace("    timeout-minutes: 25\n", "    timeout-minutes: 15\n");
    assert_eq!(
        bytes_digest(before.as_bytes()),
        MUSL_TIMEOUT_WORKFLOW_DIGEST
    );
    let (prefix, docker) = before
        .split_once("  workspace-lifecycle-docker:\n")
        .unwrap();
    let after = format!(
        "{prefix}  workspace-lifecycle-docker:\n{}",
        docker.replacen("    timeout-minutes: 15\n", "    timeout-minutes: 25\n", 1)
    );
    assert_eq!(
        bytes_digest(after.as_bytes()),
        DOCKER_TIMEOUT_WORKFLOW_DIGEST
    );
    assert!(is_reviewed_workflow_digest(
        PATH,
        MUSL_TIMEOUT_WORKFLOW_DIGEST,
        Some(DOCKER_TIMEOUT_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/docs.yml",
        "prior",
        Some(DOCKER_TIMEOUT_WORKFLOW_DIGEST)
    ));
    let changed = after.replace("timeout-minutes: 25", "timeout-minutes: 26");
    assert!(!is_reviewed_workflow_digest(
        PATH,
        MUSL_TIMEOUT_WORKFLOW_DIGEST,
        Some(&bytes_digest(changed.as_bytes()))
    ));

    let executor = accepted_executor();
    let (mut declaration, mut sources, facts) = accepted_executor_inputs();
    let mut catalogs = |digest: &str| {
        sources.files.insert(PATH.into(), digest.into());
        declaration.reviewed_sources_digest = sources.digest().unwrap();
        let github = required_source_catalog_for_provider(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
            Provider::GithubActions,
        )
        .unwrap();
        let canonical = required_source_catalog_with_executor(
            Some(&declaration),
            &sources,
            &facts,
            Some(&executor),
        )
        .unwrap();
        (catalog_shape(&github), catalog_shape(&canonical))
    };
    assert_eq!(
        catalogs(MUSL_TIMEOUT_WORKFLOW_DIGEST),
        catalogs(DOCKER_TIMEOUT_WORKFLOW_DIGEST)
    );
    assert_eq!(
        catalogs(DOCKER_TIMEOUT_WORKFLOW_DIGEST),
        catalogs(PR_VERDICT_WORKFLOW_DIGEST)
    );
}

#[test]
fn staged_pr_verdict_2916_keeps_the_source_graph_and_rejects_incomplete_results() {
    const PATH: &str = ".github/workflows/ci.yml";
    let live = include_str!("../../../../.github/workflows/ci.yml");
    let staged = include_str!("../../../../tests/fixtures/ci-pr-verdict-2916.yml");
    let job = staged
        .strip_prefix(live)
        .unwrap()
        .strip_prefix("  pr-verdict:\n")
        .unwrap();
    assert_eq!(bytes_digest(staged.as_bytes()), PR_VERDICT_WORKFLOW_DIGEST);
    assert!(is_reviewed_workflow_digest(
        PATH,
        DOCKER_TIMEOUT_WORKFLOW_DIGEST,
        Some(PR_VERDICT_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        RELEASE_WORKFLOW_PATH,
        "prior",
        Some(PR_VERDICT_WORKFLOW_DIGEST)
    ));
    let changed = staged.replace(
        "always() && github.event_name",
        "success() && github.event_name",
    );
    assert!(!is_reviewed_workflow_digest(
        PATH,
        DOCKER_TIMEOUT_WORKFLOW_DIGEST,
        Some(&bytes_digest(changed.as_bytes()))
    ));
    assert!(job.contains("if: always() && github.event_name == 'pull_request'\n"));
    assert!(job.contains(
        "github.event_name == 'pull_request' && 'PR source verdict' || 'Non-PR (no verdict)'"
    ));
    assert!(!job.contains("uses:"));
    assert!(!job.contains(": write"));
    let inventory = |metadata| {
        source::inventory_with_consumer_proof(&[], metadata, source::ConsumerProof::Separate)
            .into_iter()
            .filter(|j| j.workflow == "ci.yml" && (!metadata || j.applicable))
            .map(|j| j.job)
            .collect::<BTreeSet<_>>()
    };
    let needs = job
        .split_once("    needs:\n")
        .unwrap()
        .1
        .split_once("    steps:\n")
        .unwrap()
        .0
        .lines()
        .map(|line| line.strip_prefix("      - ").unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(needs, inventory(false));

    // Execute the exact staged decision logic offline. Only GitHub observations are synthetic.
    let script = job
        .split_once("        run: |\n")
        .unwrap()
        .1
        .split_once("          if __name__")
        .unwrap()
        .0
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let cases = r#"
import copy, sys
jobs, metadata_jobs = map(json.loads, sys.argv[1:])
pr = dict(number=2916, state="open", head=dict(sha="head"), base=dict(sha="base", ref="master"))
outputs = dict(event="pull_request", trigger_event="pull_request", pr_like="true",
               pre_pr="false", head="head", base="base", checkout_head="merge",
               validation_head="merge", release_only="false")
needs = {job: dict(result="success") for job in jobs}
needs["release-metadata"]["outputs"] = outputs
needs["detect-migration-script-changes"]["outputs"] = dict(changed="true")
needs["integration-prepare"]["outputs"] = dict(count="2")
runs = []
api = {"pulls/2916": pr, "git/ref/heads/master": dict(object=dict(sha="base")),
       "actions/runs?event=pull_request&head_sha=head&per_page=100": dict(total_count=3, workflow_runs=runs)}
for i, (path, names) in enumerate([("constitution-sync", ["validate-constitution"]),
                                    ("decapod-validate", ["validate"]),
                                    ("docs_sync", ["build", "sync-docs"])], 1):
    runs.append(dict(id=i, path=f".github/workflows/{path}.yml", event="pull_request",
                     head_sha="head", pull_requests=[pr], run_attempt=2, updated_at="now",
                     status="completed", conclusion="success"))
    api[f"actions/runs/{i}/attempts/2/jobs"] = dict(total_count=len(names), jobs=[
        dict(name=name, status="completed", conclusion="success", completed_at="now") for name in names])

def reject(observations, reader=api.__getitem__):
    try:
        verify(pr, "merge", observations, reader)
    except SystemExit as e:
        assert e.code
    else:
        raise AssertionError("accepted incomplete PR evidence")

verify(pr, "merge", needs, api.__getitem__)
for job in jobs:
    reject({k:v for k,v in needs.items() if k != job})
    for state in ("failure", "cancelled", "skipped", "queued"):
        reject({**needs, job: dict(needs[job], result=state)})
for key in outputs:
    bad = copy.deepcopy(needs)
    bad["release-metadata"]["outputs"][key] = "push"
    reject(bad)
for state in ("queued", "in_progress"):
    runs[0]["status"] = state
    reject(needs)
runs[0]["status"] = "completed"
runs[0]["event"] = "push"
reject(needs)
runs[0]["event"] = "pull_request"
api["actions/runs/3/attempts/2/jobs"]["jobs"][1]["conclusion"] = "skipped"
reject(needs)
api["actions/runs/3/attempts/2/jobs"]["jobs"][1]["conclusion"] = "success"
reject(needs, {**api, "pulls/2916": dict(pr, head=dict(sha="moved"))}.__getitem__)
reject(needs, {**api, "git/ref/heads/master": dict(object=dict(sha="moved"))}.__getitem__)
needs["integration-prepare"]["outputs"]["count"] = "0"
needs["detect-migration-script-changes"]["outputs"]["changed"] = "false"
for job in ("test-integration", "migration-script-tests"):
    needs[job]["result"] = "skipped"
verify(pr, "merge", needs, api.__getitem__)
outputs["release_only"] = "true"
reject(needs)
for job in set(jobs) - set(metadata_jobs):
    needs[job] = dict(result="skipped")
verify(pr, "merge", needs, api.__getitem__)
for job in metadata_jobs:
    reject({**needs, job: dict(needs[job], result="skipped")})
"#;
    let result = std::process::Command::new("python3")
        .args(["-I", "-c", &format!("{script}\n{cases}")])
        .arg(serde_json::to_string(&needs).unwrap())
        .arg(serde_json::to_string(&inventory(true)).unwrap())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn release_cli_parity_workflow_next_hop_digest_matches_reviewed_fixture() {
    assert!(
        reviewed_next_hop_workflow_digests()
            .contains(&(RELEASE_WORKFLOW_PATH, RELEASE_CLI_PARITY_WORKFLOW_DIGEST))
    );
    assert!(is_reviewed_workflow_digest(
        RELEASE_WORKFLOW_PATH,
        "prior",
        Some(RELEASE_CLI_PARITY_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/ci.yml",
        "prior",
        Some(RELEASE_CLI_PARITY_WORKFLOW_DIGEST)
    ));

    let staged = include_bytes!("../../../../tests/fixtures/release-cli-parity-2849.yml");
    assert_eq!(bytes_digest(staged), RELEASE_CLI_PARITY_WORKFLOW_DIGEST);

    let staged_text = std::str::from_utf8(staged).unwrap();
    let accepted_text = include_str!("../../../../.github/workflows/release.yml");
    let build_local = staged_text
        .split_once("\n  build-local-artifacts:\n")
        .expect("build-local-artifacts job exists")
        .1
        .split_once("\n  build-global-artifacts:\n")
        .expect("build-global-artifacts job exists")
        .0;
    let parity_pos = build_local
        .find("bash assets/tools/verify_release_cli_parity.sh")
        .expect("release parity script must run in build-local-artifacts");
    let upload_pos = build_local
        .find("uses: actions/upload-artifact@v4")
        .expect("upload-artifact step exists");
    assert!(
        parity_pos < upload_pos,
        "release CLI parity gate must run BEFORE Upload artifacts"
    );
    assert!(build_local.contains("--source-cli src/decapod/cli.rs"));
    assert!(build_local.contains("--cargo-toml Cargo.toml"));
    assert!(build_local.contains("--docker-image debian:bookworm-slim"));

    // Triggers, release-owner, and release-publish remain byte-identical to accepted release.yml.
    fn prefix(text: &str) -> &str {
        text.split_once("\n  build-local-artifacts:\n").unwrap().0
    }
    assert_eq!(prefix(accepted_text), prefix(staged_text));

    // Admitted alongside paired release-images.yml without changing PR obligations.
    let (mut declaration, mut sources, facts, _) = inputs();
    let original = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    sources.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        RELEASE_CLI_PARITY_WORKFLOW_DIGEST.into(),
    );
    sources.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let admitted = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    assert_eq!(catalog_shape(&admitted), catalog_shape(&original));
    assert_eq!(admitted.exclusions(), original.exclusions());

    // Fails closed without paired release-images.yml.
    sources.files.remove(RELEASE_IMAGES_WORKFLOW_PATH);
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::MissingSource(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));
}

/// Reconstruct the historical input to the preparation and docs-dispatch fixtures.
/// Only the reviewed host and CLI parity additions may differ from that revision.
fn pre_parity_release_workflow(workflow: &str) -> String {
    assert_eq!(
        bytes_digest(workflow.as_bytes()),
        DRAFT_GATED_RELEASE_WORKFLOW_DIGEST
    );
    let parity = include_str!("../../../../tests/fixtures/release-cli-parity-2849.yml");
    assert_eq!(
        bytes_digest(parity.as_bytes()),
        RELEASE_CLI_PARITY_WORKFLOW_DIGEST
    );
    let (live_before, live_after) = workflow.split_once("\n  host:\n").unwrap();
    let (before, after) = parity.split_once("\n  host:\n").unwrap();
    assert_eq!(live_before, before);
    assert_eq!(
        live_after.split_once("\n  announce:\n").unwrap().1,
        after.split_once("\n  announce:\n").unwrap().1
    );
    let step_start = "      - name: Verify release archive CLI subcommand-surface parity (#2849)\n";
    let next_step = "      - id: cargo-dist\n        name: Post-build\n";
    let (prefix, rest) = parity.split_once(step_start).unwrap();
    let (_, suffix) = rest.split_once(next_step).unwrap();
    format!("{prefix}{next_step}{suffix}")
}

#[test]
fn live_workflows_match_2642_and_2879_and_preserve_2849_parity() {
    let ci_bytes = include_bytes!("../../../../.github/workflows/ci.yml");
    assert_eq!(
        bytes_digest(ci_bytes),
        DOCKER_TIMEOUT_WORKFLOW_DIGEST,
        "live .github/workflows/ci.yml must be activated at #2642 DOCKER_TIMEOUT_WORKFLOW_DIGEST"
    );
    let release_bytes = include_bytes!("../../../../.github/workflows/release.yml");
    let staged_2879 = include_bytes!("../../../../tests/fixtures/release-draft-gated-2879.yml");
    assert_eq!(release_bytes, staged_2879);
    assert_eq!(
        bytes_digest(release_bytes),
        DRAFT_GATED_RELEASE_WORKFLOW_DIGEST,
        "live workflow must use the admitted draft release gate"
    );
    assert!(is_reviewed_workflow_digest(
        RELEASE_WORKFLOW_PATH,
        "prior",
        Some(DRAFT_GATED_RELEASE_WORKFLOW_DIGEST)
    ));
}

#[test]
fn draft_gated_release_workflow_2879_admits_fixture_and_enforces_upload_before_undraft() {
    // 1. Controller admission is strictly path-bound to `.github/workflows/release.yml`.
    assert!(
        reviewed_next_hop_workflow_digests()
            .contains(&(RELEASE_WORKFLOW_PATH, DRAFT_GATED_RELEASE_WORKFLOW_DIGEST))
    );
    assert!(is_reviewed_workflow_digest(
        RELEASE_WORKFLOW_PATH,
        "prior",
        Some(DRAFT_GATED_RELEASE_WORKFLOW_DIGEST)
    ));
    assert!(!is_reviewed_workflow_digest(
        ".github/workflows/ci.yml",
        "prior",
        Some(DRAFT_GATED_RELEASE_WORKFLOW_DIGEST)
    ));

    // Draft creation and the host step that publishes it must be activated together.
    let config: toml::Table = include_str!("../../../../.github/release.toml")
        .parse()
        .unwrap();
    let workspace = &config["workspace"];
    assert_eq!(workspace["git_release_draft"].as_bool(), Some(true));
    assert_eq!(workspace["git_release_latest"].as_bool(), Some(false));

    // 3. Exact fixture digest and strict diff scope: built strictly atop `release-cli-parity-2849.yml`
    //    preserving triggers, `release-owner`, `release-publish`, `plan`, `build-local-artifacts`
    //    (including #2849 CLI parity), `build-global-artifacts`, and `announce` byte-for-byte.
    let parity_text = include_str!("../../../../tests/fixtures/release-cli-parity-2849.yml");
    let staged = include_bytes!("../../../../tests/fixtures/release-draft-gated-2879.yml");
    assert_eq!(bytes_digest(staged), DRAFT_GATED_RELEASE_WORKFLOW_DIGEST);
    let staged_text = std::str::from_utf8(staged).unwrap();

    let (parity_before_host, parity_host_and_after) =
        parity_text.split_once("\n  host:\n").expect("parity host");
    let (staged_before_host, staged_host_and_after) =
        staged_text.split_once("\n  host:\n").expect("staged host");
    assert_eq!(
        parity_before_host, staged_before_host,
        "everything before `host:` (triggers, release-owner, release-publish, plan, #2849 build-local-artifacts, build-global-artifacts) must stay byte-identical"
    );
    let (_, parity_announce) = parity_host_and_after
        .split_once("\n  announce:\n")
        .expect("parity announce");
    let (staged_host, staged_announce) = staged_host_and_after
        .split_once("\n  announce:\n")
        .expect("staged announce");
    assert_eq!(
        parity_announce, staged_announce,
        "`announce:` job must stay byte-identical to release-cli-parity-2849.yml"
    );

    // Verify preserved jobs/steps explicitly.
    assert!(staged_text.contains("\n  release-owner:\n"));
    assert!(staged_text.contains("\n  release-publish:\n"));
    assert!(staged_text.contains("bash assets/tools/verify_release_cli_parity.sh"));
    assert!(staged_text.contains("\n  announce:\n"));

    // 4. Structural fail-closed & upload-before-undraft ordering in `host`.
    let stage_step_pos = staged_host
        .find("RELEASE_ARTIFACTS_INCOMPLETE")
        .expect("Stage step must enforce target archive completeness");
    let upload_pos = staged_host
        .find("gh release upload \"$release_tag\" \"${assets[@]}\" --clobber")
        .expect("host must upload assets first on existing draft release");
    let create_draft_pos = staged_host
        .find("gh release create \"$release_tag\" --draft ")
        .expect("host must create as --draft first when no release exists");
    let verify_assets_pos = staged_host
        .find("gh release view \"$release_tag\" --json assets --jq '.assets | length'")
        .expect("host must verify non-zero uploaded assets before un-drafting");
    let undraft_pos = staged_host
        .find("gh release edit \"$release_tag\" --draft=false ")
        .expect("host must publish via --draft=false only after asset upload verification");
    assert!(stage_step_pos < upload_pos);
    assert!(upload_pos < verify_assets_pos);
    assert!(create_draft_pos < verify_assets_pos);
    assert!(verify_assets_pos < undraft_pos);

    // 5. Controller catalog admission with paired `release-images.yml`, zero obligation/exclusion drift,
    //    and fail-closed rejection when `release-images.yml` is absent or when placed on the wrong path.
    let (mut declaration, mut sources, facts, _) = inputs();
    let original = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    sources.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        DRAFT_GATED_RELEASE_WORKFLOW_DIGEST.into(),
    );
    sources.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    let admitted = required_source_catalog(Some(&declaration), &sources, &facts).unwrap();
    assert_eq!(catalog_shape(&admitted), catalog_shape(&original));
    assert_eq!(admitted.exclusions(), original.exclusions());

    // Fails closed on a 1-byte mutation to the fixture (both with and without release-images.yml).
    let tampered = staged_text.replace("--draft=false", "--draft=true");
    sources.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        bytes_digest(tampered.as_bytes()),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::ControllerContractUnsupported(path))
            if path == RELEASE_WORKFLOW_PATH || path == RELEASE_IMAGES_WORKFLOW_PATH
    ));
    sources.files.remove(RELEASE_IMAGES_WORKFLOW_PATH);
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == RELEASE_WORKFLOW_PATH
    ));

    // Fails closed without paired `release-images.yml`.
    sources.files.insert(
        RELEASE_WORKFLOW_PATH.into(),
        DRAFT_GATED_RELEASE_WORKFLOW_DIGEST.into(),
    );
    sources.files.remove(RELEASE_IMAGES_WORKFLOW_PATH);
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::MissingSource(path)) if path == RELEASE_IMAGES_WORKFLOW_PATH
    ));

    // Fails closed if replayed onto a wrong workflow path.
    sources.files.insert(
        RELEASE_IMAGES_WORKFLOW_PATH.into(),
        NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST.into(),
    );
    sources.files.insert(
        ".github/workflows/ci.yml".into(),
        DRAFT_GATED_RELEASE_WORKFLOW_DIGEST.into(),
    );
    declaration.reviewed_sources_digest = sources.digest().unwrap();
    assert!(matches!(
        required_source_catalog(Some(&declaration), &sources, &facts),
        Err(PlanningFailure::ControllerContractUnsupported(path)) if path == ".github/workflows/ci.yml"
    ));

    // 6. Real bash execution of extracted `host` scripts against a mock `gh` binary.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let extract_step = |step_header: &str, next_marker: &str| -> String {
            staged_host
                .split_once(step_header)
                .unwrap_or_else(|| panic!("missing {step_header}"))
                .1
                .split_once("        run: |\n")
                .expect("step run block")
                .1
                .split_once(next_marker)
                .map(|(body, _)| body)
                .unwrap_or_else(|| {
                    staged_host
                        .split_once(step_header)
                        .unwrap()
                        .1
                        .split_once("        run: |\n")
                        .unwrap()
                        .1
                })
                .lines()
                .map(|line| line.strip_prefix("          ").unwrap_or(line))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let stage_script = extract_step(
            "      - name: Stage GitHub Release assets\n",
            "\n      - name: Create GitHub Release\n",
        );
        let create_script =
            extract_step("      - name: Create GitHub Release\n", "\n  announce:\n")
                .replace("${{ needs.plan.outputs.tag }}", "v0.209.0");

        let seed_complete_distrib = |root: &std::path::Path| {
            let distrib = root.join("target/distrib");
            std::fs::create_dir_all(&distrib).unwrap();
            for target in [
                "aarch64-apple-darwin",
                "aarch64-unknown-linux-gnu",
                "x86_64-apple-darwin",
                "x86_64-unknown-linux-gnu",
            ] {
                std::fs::write(distrib.join(format!("decapod-{target}.tar.xz")), b"archive")
                    .unwrap();
                std::fs::write(
                    distrib.join(format!("decapod-{target}.tar.xz.sha256")),
                    b"sha256",
                )
                .unwrap();
            }
            std::fs::write(root.join("dist-manifest.json"), b"{\"releases\":[]}").unwrap();
        };

        let write_mock_gh = |bin_dir: &std::path::Path| {
            std::fs::create_dir_all(bin_dir).unwrap();
            let gh = bin_dir.join("gh");
            std::fs::write(
                &gh,
                r#"#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "$MOCK_LOG"
case "${1:-}:${2:-}" in
  release:view)
    if [[ "$*" == *"--json assets"* ]]; then
      printf '%s\n' "${MOCK_UPLOADED_COUNT:-0}"
      exit 0
    fi
    if [ "${MOCK_RELEASE_EXISTS:-0}" = "1" ]; then
      exit 0
    fi
    exit 1
    ;;
  release:upload)
    if [ "${MOCK_UPLOAD_FAIL:-0}" = "1" ]; then
      echo "simulated upload failure" >&2
      exit 1
    fi
    exit 0
    ;;
  release:create)
    exit 0
    ;;
  release:edit)
    exit 0
    ;;
  *)
    echo "unexpected gh invocation: $*" >&2
    exit 99
    ;;
esac
"#,
            )
            .unwrap();
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        };

        // Scenario A: Missing one target archive fails closed in `Stage GitHub Release assets`.
        {
            let tmp = tempfile::tempdir().unwrap();
            seed_complete_distrib(tmp.path());
            std::fs::remove_file(
                tmp.path()
                    .join("target/distrib/decapod-aarch64-unknown-linux-gnu.tar.xz"),
            )
            .unwrap();
            let out = std::process::Command::new("bash")
                .args(["-c", &stage_script])
                .current_dir(tmp.path())
                .output()
                .unwrap();
            assert!(!out.status.success(), "missing target archive must fail");
            assert!(String::from_utf8_lossy(&out.stderr).contains("RELEASE_ARTIFACTS_INCOMPLETE"));
        }

        // Scenario B: Existing draft release uploads assets FIRST, verifies count, THEN flips `--draft=false`.
        {
            let tmp = tempfile::tempdir().unwrap();
            seed_complete_distrib(tmp.path());
            let bin_dir = tmp.path().join("mock-bin");
            write_mock_gh(&bin_dir);
            let runner_temp = tmp.path().join("runner-temp");
            std::fs::create_dir_all(&runner_temp).unwrap();
            let log_path = tmp.path().join("gh.log");
            let stage_out = std::process::Command::new("bash")
                .args(["-c", &stage_script])
                .current_dir(tmp.path())
                .output()
                .unwrap();
            assert!(stage_out.status.success(), "{stage_out:?}");

            let out = std::process::Command::new("bash")
                .args(["-c", &create_script])
                .current_dir(tmp.path())
                .env("RUNNER_TEMP", &runner_temp)
                .env("MOCK_LOG", &log_path)
                .env("MOCK_RELEASE_EXISTS", "1")
                .env("MOCK_UPLOADED_COUNT", "9")
                .env("PRERELEASE_FLAG", "")
                .env("ANNOUNCEMENT_TITLE", "v0.209.0")
                .env("ANNOUNCEMENT_BODY", "Release notes")
                .env("RELEASE_COMMIT", "a".repeat(40))
                .env(
                    "PATH",
                    format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            assert!(out.status.success(), "existing draft path failed: {out:?}");
            let calls: Vec<String> = std::fs::read_to_string(&log_path)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(calls.len(), 4, "expected 4 gh calls: {calls:?}");
            assert_eq!(calls[0], "release view v0.209.0");
            assert!(
                calls[1].starts_with("release upload v0.209.0 ")
                    && calls[1].ends_with(" --clobber"),
                "call[1] must upload assets before un-drafting: {}",
                calls[1]
            );
            assert!(calls[2].starts_with("release view v0.209.0 --json assets"));
            assert!(
                calls[3].starts_with("release edit v0.209.0 --draft=false "),
                "call[3] must flip --draft=false only after verification: {}",
                calls[3]
            );
        }

        // Scenario C: Absent release creates `--draft` with assets FIRST, verifies count, THEN flips `--draft=false`.
        {
            let tmp = tempfile::tempdir().unwrap();
            seed_complete_distrib(tmp.path());
            let bin_dir = tmp.path().join("mock-bin");
            write_mock_gh(&bin_dir);
            let runner_temp = tmp.path().join("runner-temp");
            std::fs::create_dir_all(&runner_temp).unwrap();
            let log_path = tmp.path().join("gh.log");
            assert!(
                std::process::Command::new("bash")
                    .args(["-c", &stage_script])
                    .current_dir(tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            let out = std::process::Command::new("bash")
                .args(["-c", &create_script])
                .current_dir(tmp.path())
                .env("RUNNER_TEMP", &runner_temp)
                .env("MOCK_LOG", &log_path)
                .env("MOCK_RELEASE_EXISTS", "0")
                .env("MOCK_UPLOADED_COUNT", "9")
                .env("PRERELEASE_FLAG", "")
                .env("ANNOUNCEMENT_TITLE", "v0.209.0")
                .env("ANNOUNCEMENT_BODY", "Release notes")
                .env("RELEASE_COMMIT", "a".repeat(40))
                .env(
                    "PATH",
                    format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            assert!(out.status.success(), "fresh release path failed: {out:?}");
            let calls: Vec<String> = std::fs::read_to_string(&log_path)
                .unwrap()
                .lines()
                .map(String::from)
                .collect();
            assert_eq!(calls.len(), 4, "expected 4 gh calls: {calls:?}");
            assert_eq!(calls[0], "release view v0.209.0");
            assert!(
                calls[1].starts_with("release create v0.209.0 --draft --target "),
                "call[1] must create as --draft first: {}",
                calls[1]
            );
            assert!(calls[2].starts_with("release view v0.209.0 --json assets"));
            assert!(calls[3].starts_with("release edit v0.209.0 --draft=false "));
        }

        // Scenario D: Failed upload keeps release in draft (never calls `--draft=false`).
        {
            let tmp = tempfile::tempdir().unwrap();
            seed_complete_distrib(tmp.path());
            let bin_dir = tmp.path().join("mock-bin");
            write_mock_gh(&bin_dir);
            let runner_temp = tmp.path().join("runner-temp");
            std::fs::create_dir_all(&runner_temp).unwrap();
            let log_path = tmp.path().join("gh.log");
            assert!(
                std::process::Command::new("bash")
                    .args(["-c", &stage_script])
                    .current_dir(tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            let out = std::process::Command::new("bash")
                .args(["-c", &create_script])
                .current_dir(tmp.path())
                .env("RUNNER_TEMP", &runner_temp)
                .env("MOCK_LOG", &log_path)
                .env("MOCK_RELEASE_EXISTS", "1")
                .env("MOCK_UPLOAD_FAIL", "1")
                .env("MOCK_UPLOADED_COUNT", "0")
                .env("PRERELEASE_FLAG", "")
                .env("ANNOUNCEMENT_TITLE", "v0.209.0")
                .env("ANNOUNCEMENT_BODY", "Release notes")
                .env("RELEASE_COMMIT", "a".repeat(40))
                .env(
                    "PATH",
                    format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            assert!(!out.status.success(), "upload failure must exit non-zero");
            let log = std::fs::read_to_string(&log_path).unwrap();
            assert!(
                !log.contains("--draft=false"),
                "failed upload must never flip --draft=false: {log}"
            );
        }

        // Scenario E: Zero uploaded assets reported by GitHub fails closed (never calls `--draft=false`).
        {
            let tmp = tempfile::tempdir().unwrap();
            seed_complete_distrib(tmp.path());
            let bin_dir = tmp.path().join("mock-bin");
            write_mock_gh(&bin_dir);
            let runner_temp = tmp.path().join("runner-temp");
            std::fs::create_dir_all(&runner_temp).unwrap();
            let log_path = tmp.path().join("gh.log");
            assert!(
                std::process::Command::new("bash")
                    .args(["-c", &stage_script])
                    .current_dir(tmp.path())
                    .status()
                    .unwrap()
                    .success()
            );
            let out = std::process::Command::new("bash")
                .args(["-c", &create_script])
                .current_dir(tmp.path())
                .env("RUNNER_TEMP", &runner_temp)
                .env("MOCK_LOG", &log_path)
                .env("MOCK_RELEASE_EXISTS", "1")
                .env("MOCK_UPLOADED_COUNT", "0")
                .env("PRERELEASE_FLAG", "")
                .env("ANNOUNCEMENT_TITLE", "v0.209.0")
                .env("ANNOUNCEMENT_BODY", "Release notes")
                .env("RELEASE_COMMIT", "a".repeat(40))
                .env(
                    "PATH",
                    format!("{}:{}", bin_dir.display(), std::env::var("PATH").unwrap()),
                )
                .output()
                .unwrap();
            assert!(
                !out.status.success(),
                "zero verified uploaded assets must fail closed"
            );
            assert!(String::from_utf8_lossy(&out.stderr).contains("RELEASE_ASSETS_NOT_VERIFIED"));
            let log = std::fs::read_to_string(&log_path).unwrap();
            assert!(
                !log.contains("--draft=false"),
                "0-asset release must never flip --draft=false: {log}"
            );
        }
    }
}
