use decapod::core::derived_release_archive_parity::{
    DERIVED_RELEASE_ARCHIVE_PARITY_SCHEMA_VERSION, DerivedArchiveArtifact, DerivedPlanKind,
    DerivedReleaseCandidateSubject, DerivedReleaseManifestSnapshot, DerivedReleaseParityReason,
    DerivedReleaseSideEffectLedger, REQUIRED_DERIVED_PLATFORM_TARGETS,
    evaluate_derived_release_archive_parity,
};

fn sha(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn valid_plan(kind: DerivedPlanKind) -> DerivedReleaseManifestSnapshot {
    DerivedReleaseManifestSnapshot {
        plan_kind: kind,
        planned_version: "v0.194.2".to_string(),
        source_commit_sha: "c5f1009774185f034dbaa78d3f28e0ccd65c24a6".to_string(),
        plan_zip_sha256: sha('a'),
        api_plan_zip_sha256: sha('a'),
        declared_targets: REQUIRED_DERIVED_PLATFORM_TARGETS
            .iter()
            .map(|t| t.to_string())
            .collect(),
        source_archive_present: true,
        release_plz_version: "0.3.171".to_string(),
        cargo_dist_version: "0.30.2".to_string(),
        toolchain_pin_matches_production: true,
        semver_check_passed: true,
        unexpected_dependency_drift: false,
    }
}

fn valid_archives() -> Vec<DerivedArchiveArtifact> {
    REQUIRED_DERIVED_PLATFORM_TARGETS
        .iter()
        .enumerate()
        .map(|(idx, target)| {
            let digest = sha(char::from(b'1' + idx as u8));
            DerivedArchiveArtifact {
                target_triple: (*target).to_string(),
                archive_filename: format!("decapod-{target}.tar.xz"),
                archive_sha256: digest.clone(),
                checksum_sidecar_filename: format!("decapod-{target}.tar.xz.sha256"),
                checksum_sidecar_sha256: digest,
                job_executed: true,
                binary_version_probe: Some("v0.194.2".to_string()),
            }
        })
        .collect()
}

fn valid_subject() -> DerivedReleaseCandidateSubject {
    DerivedReleaseCandidateSubject {
        source_head_sha: "c5f1009774185f034dbaa78d3f28e0ccd65c24a6".to_string(),
        accepted_base_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
        derived_tree_sha: "d1e2f3a4b5c60718293a4b5c6d7e8f9012345678".to_string(),
        expected_version: "v0.194.2".to_string(),
        pr_plan: valid_plan(DerivedPlanKind::PullRequestPlan),
        tag_plan: Some(valid_plan(DerivedPlanKind::TagPlan)),
        built_archives: valid_archives(),
        side_effects: DerivedReleaseSideEffectLedger::default(),
        isolated_worktree_only: true,
    }
}

#[test]
fn valid_four_platform_derived_release_candidate_passes_with_zero_publish_side_effects() {
    let subject = valid_subject();
    let verdict = evaluate_derived_release_archive_parity(&subject);
    assert_eq!(
        verdict.schema_version,
        DERIVED_RELEASE_ARCHIVE_PARITY_SCHEMA_VERSION
    );
    assert!(verdict.ready);
    assert!(verdict.zero_publish_side_effects_verified);
    assert!(verdict.reasons.is_empty());
    assert!(verdict.missing_targets.is_empty());
    assert_eq!(verdict.verified_targets.len(), 4);
}

#[test]
fn skipped_pr_archive_jobs_and_checksum_or_version_mismatch_fail_closed() {
    // Reproduces the #1399 observation where PR plan matches tag plan, but archive-build jobs
    // were skipped on the PR run or a checksum/version probe disagrees.
    let mut skipped = valid_subject();
    skipped.built_archives[0].job_executed = false;
    skipped.built_archives[1].checksum_sidecar_sha256 = sha('f');
    skipped.built_archives[2].binary_version_probe = Some("v0.171.2".to_string());
    let verdict = evaluate_derived_release_archive_parity(&skipped);
    assert!(!verdict.ready);
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::SkippedArchiveBuildJob)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::ArchiveChecksumMismatch)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::BinaryVersionProbeMismatch)
    );
    assert_eq!(verdict.verified_targets.len(), 1);
    assert_eq!(verdict.missing_targets.len(), 3);
}

#[test]
fn plan_digest_drift_toolchain_divergence_and_publish_side_effects_are_refused() {
    let mut adverse = valid_subject();
    adverse.pr_plan.api_plan_zip_sha256 = sha('e');
    adverse.pr_plan.toolchain_pin_matches_production = false;
    adverse.pr_plan.semver_check_passed = false;
    adverse.pr_plan.unexpected_dependency_drift = true;
    adverse.isolated_worktree_only = false;
    adverse.side_effects.github_release_published = true;
    adverse.side_effects.cache_mutated = true;

    let verdict = evaluate_derived_release_archive_parity(&adverse);
    assert!(!verdict.ready);
    assert!(!verdict.zero_publish_side_effects_verified);
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::PlanZipDigestMismatch)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::ToolchainPinDivergence)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::SemverCheckFailed)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::UnexpectedDependencyDrift)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::NonIsolatedExecution)
    );
    assert!(
        verdict
            .reasons
            .contains(&DerivedReleaseParityReason::ForbiddenPublishSideEffect)
    );
}
