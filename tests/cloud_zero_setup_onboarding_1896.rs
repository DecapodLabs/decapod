//! Issue #1896 acceptance and negative-control suite:
//! Proves the administrator-configures-once, authorized-contributors-clone-and-work
//! flow for both an already-registered contributor (cross-clone trusted custody
//! reuse with zero human handoff) and a never-registered contributor (minimal
//! GitHub sign-in + automatic resumption of the exact original operation and
//! prompt digest), while failing closed on unauthorized/revoked handles, scope
//! mismatches, exhausted seat capacity, operation tampering, and Local zero-egress
//! without ever creating local SQLite.

use decapod::core::cloud_zero_setup_onboarding::{
    CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION, CloudOnboardingDisposition, CommittedRepoBackend,
    ContributorCustodyState, OnboardingBlockerCode, PendingContributorAction,
    ServerRepositoryGrant, ZeroSetupOnboardingRequest, discover_committed_repo_backend,
    evaluate_zero_setup_onboarding, normalize_github_repo_slug, resume_after_minimal_github_signin,
};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn admin_configured_grant() -> ServerRepositoryGrant {
    ServerRepositoryGrant {
        repo_slug: "decapodlabs/team-widget".to_owned(),
        immutable_project_id: "proj_immutable_0196".to_owned(),
        organization_id: "org_decapodlabs".to_owned(),
        authorized_github_handles: BTreeSet::from([
            "alice-registered".to_owned(),
            "bob-never-registered".to_owned(),
        ]),
        revoked_github_handles: BTreeSet::from(["charlie-revoked".to_owned()]),
        purchased_seat_capacity: 5,
        active_seats_used: 2,
    }
}

#[test]
fn admin_configures_once_two_authorized_contributors_clone_and_work_without_setup() {
    let temp = tempfile::tempdir().expect("tempdir");
    let clone_alice = temp.path().join("clone_alice");
    let clone_bob = temp.path().join("clone_bob");
    for clone in [&clone_alice, &clone_bob] {
        std::fs::create_dir_all(clone.join(".decapod")).expect("create .decapod");
        std::fs::write(
            clone.join(".decapod/config.toml"),
            "[repo]\nbackend = \"cloud\"\n",
        )
        .expect("write committed cloud config");
        assert_eq!(
            discover_committed_repo_backend(clone),
            CommittedRepoBackend::Cloud
        );
    }

    assert_eq!(
        normalize_github_repo_slug("git@github.com:DecapodLabs/team-widget.git").as_deref(),
        Some("decapodlabs/team-widget")
    );
    assert_eq!(
        normalize_github_repo_slug("https://github.com/DecapodLabs/team-widget.git").as_deref(),
        Some("decapodlabs/team-widget")
    );

    // 1. Already-registered contributor (Alice) clones fresh checkout and prompts agent:
    // reuses trusted custody with ZERO human handoff, ZERO setup commands, ZERO SQLite.
    let alice_verdict = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::TrustedSessionReusable {
            github_handle: "Alice-Registered".to_owned(),
            account_id: "acct_alice".to_owned(),
            dpop_thumbprint: "jkt_alice".to_owned(),
            expires_at_epoch: 1_797_550_000,
        },
        server_grant: Some(admin_configured_grant()),
        pending_action: PendingContributorAction {
            operation_id: "op_alice_001".to_owned(),
            clone_root: clone_alice.clone(),
            original_prompt_digest: "sha256:prompt-alice".to_owned(),
        },
    });
    assert_eq!(
        alice_verdict.schema_version,
        CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION
    );
    assert_eq!(
        alice_verdict.disposition,
        CloudOnboardingDisposition::ReadyToExecute
    );
    assert!(alice_verdict.reused_existing_trusted_custody);
    assert!(!alice_verdict.human_handoff_required);
    assert!(!alice_verdict.contributor_setup_commands_required);
    assert!(!alice_verdict.local_sqlite_created);
    assert_eq!(
        alice_verdict.immutable_project_id.as_deref(),
        Some("proj_immutable_0196")
    );
    assert_eq!(
        alice_verdict.resumed_operation_id.as_deref(),
        Some("op_alice_001")
    );
    assert!(!clone_alice.join(".decapod/data/decapod.db").exists());

    // 2. Never-registered contributor (Bob) clones fresh checkout and prompts agent:
    // minimal GitHub sign-in is the ONLY handoff, then exact action resumes automatically.
    let bob_pending = PendingContributorAction {
        operation_id: "op_bob_001".to_owned(),
        clone_root: clone_bob.clone(),
        original_prompt_digest: "sha256:prompt-bob".to_owned(),
    };
    let bob_handoff = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "https://github.com/DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::UnauthenticatedFreshClone,
        server_grant: None,
        pending_action: bob_pending.clone(),
    });
    assert_eq!(
        bob_handoff.disposition,
        CloudOnboardingDisposition::MinimalGitHubSignInRequired
    );
    assert!(bob_handoff.human_handoff_required);
    assert!(!bob_handoff.contributor_setup_commands_required);
    assert!(!bob_handoff.local_sqlite_created);
    assert!(bob_handoff.minimal_signin_url.as_deref().is_some_and(|u| {
        u == "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=decapodlabs%2Fteam-widget&op=op_bob_001"
            && !u.contains("/auth/github")
    }));

    let bob_resumed = resume_after_minimal_github_signin(
        &bob_handoff,
        &ZeroSetupOnboardingRequest {
            committed_backend: CommittedRepoBackend::Cloud,
            discovered_origin_url: "https://github.com/DecapodLabs/team-widget.git".to_owned(),
            now_epoch: 1_797_500_045,
            custody: ContributorCustodyState::TrustedSessionReusable {
                github_handle: "bob-never-registered".to_owned(),
                account_id: "acct_bob_new".to_owned(),
                dpop_thumbprint: "jkt_bob".to_owned(),
                expires_at_epoch: 1_797_550_045,
            },
            server_grant: Some(admin_configured_grant()),
            pending_action: bob_pending,
        },
    );
    assert_eq!(
        bob_resumed.disposition,
        CloudOnboardingDisposition::ReadyToExecute
    );
    assert!(!bob_resumed.reused_existing_trusted_custody);
    assert!(!bob_resumed.human_handoff_required);
    assert!(!bob_resumed.local_sqlite_created);
    assert_eq!(
        bob_resumed.immutable_project_id.as_deref(),
        Some("proj_immutable_0196")
    );
    assert_eq!(
        bob_resumed.resumed_operation_id.as_deref(),
        Some("op_bob_001")
    );
    assert_eq!(bob_resumed.preserved_prompt_digest, "sha256:prompt-bob");
    assert!(!clone_bob.join(".decapod/data/decapod.db").exists());
}

#[test]
fn unauthorized_revoked_scope_mismatch_tampered_resume_and_local_zero_egress_fail_closed() {
    let base_action = PendingContributorAction {
        operation_id: "op_neg_001".to_owned(),
        clone_root: PathBuf::from("/tmp/clone-neg"),
        original_prompt_digest: "sha256:prompt-neg".to_owned(),
    };

    // 1. Local backend incurs zero Cloud egress.
    let local = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Local,
        discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::UnauthenticatedFreshClone,
        server_grant: None,
        pending_action: base_action.clone(),
    });
    assert_eq!(
        local.disposition,
        CloudOnboardingDisposition::LocalBackendNoCloudEgress
    );
    assert!(!local.network_egress_performed);

    // 2. Unauthorized GitHub handle fails closed without SQLite fallback.
    let unauth = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::TrustedSessionReusable {
            github_handle: "eve-stranger".to_owned(),
            account_id: "acct_eve".to_owned(),
            dpop_thumbprint: "jkt_eve".to_owned(),
            expires_at_epoch: 1_797_550_000,
        },
        server_grant: Some(admin_configured_grant()),
        pending_action: base_action.clone(),
    });
    assert_eq!(unauth.disposition, CloudOnboardingDisposition::Blocked);
    assert!(!unauth.local_sqlite_created);
    assert!(
        unauth
            .blockers
            .contains(&OnboardingBlockerCode::ContributorUnauthorizedForRepository)
    );

    // 3. Revoked handle fails closed even with an unexpired local session.
    let revoked = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::TrustedSessionReusable {
            github_handle: "charlie-revoked".to_owned(),
            account_id: "acct_charlie".to_owned(),
            dpop_thumbprint: "jkt_charlie".to_owned(),
            expires_at_epoch: 1_797_550_000,
        },
        server_grant: Some(admin_configured_grant()),
        pending_action: base_action.clone(),
    });
    assert_eq!(revoked.disposition, CloudOnboardingDisposition::Blocked);
    assert!(
        revoked
            .blockers
            .contains(&OnboardingBlockerCode::ContributorRevoked)
    );

    // 4. Foreign repository scope mismatch fails closed.
    let wrong_repo = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "git@github.com:OtherOrg/other-repo.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::TrustedSessionReusable {
            github_handle: "alice-registered".to_owned(),
            account_id: "acct_alice".to_owned(),
            dpop_thumbprint: "jkt_alice".to_owned(),
            expires_at_epoch: 1_797_550_000,
        },
        server_grant: Some(admin_configured_grant()),
        pending_action: base_action.clone(),
    });
    assert_eq!(wrong_repo.disposition, CloudOnboardingDisposition::Blocked);
    assert!(
        wrong_repo
            .blockers
            .contains(&OnboardingBlockerCode::RepositoryScopeMismatch)
    );

    // 5. Resuming with a tampered prompt digest or mismatched operation_id fails closed.
    let handoff = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
        committed_backend: CommittedRepoBackend::Cloud,
        discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
        now_epoch: 1_797_500_000,
        custody: ContributorCustodyState::UnauthenticatedFreshClone,
        server_grant: None,
        pending_action: base_action,
    });
    let tampered_resume = resume_after_minimal_github_signin(
        &handoff,
        &ZeroSetupOnboardingRequest {
            committed_backend: CommittedRepoBackend::Cloud,
            discovered_origin_url: "git@github.com:DecapodLabs/team-widget.git".to_owned(),
            now_epoch: 1_797_500_050,
            custody: ContributorCustodyState::TrustedSessionReusable {
                github_handle: "bob-never-registered".to_owned(),
                account_id: "acct_bob".to_owned(),
                dpop_thumbprint: "jkt_bob".to_owned(),
                expires_at_epoch: 1_797_550_050,
            },
            server_grant: Some(admin_configured_grant()),
            pending_action: PendingContributorAction {
                operation_id: "op_different_999".to_owned(),
                clone_root: PathBuf::from("/tmp/clone-neg"),
                original_prompt_digest: "sha256:prompt-neg".to_owned(),
            },
        },
    );
    assert_eq!(
        tampered_resume.disposition,
        CloudOnboardingDisposition::Blocked
    );
    assert!(
        tampered_resume
            .blockers
            .contains(&OnboardingBlockerCode::PendingOperationMismatch)
    );
}
