//! Adversarial acceptance fixtures for `#2023`:
//! Claim-level epistemic status, admissible support, governed hypothesis promotion,
//! privacy-safe redaction, and host/claim-model integration.

use decapod::core::agent_interop::registry::{HarnessId, generate_harness_package};
use decapod::core::epistemic_claims::{
    AccessLevel, ClaimAdmissibilityDisposition, ClaimMateriality, EPISTEMIC_CLAIMS_SCHEMA_VERSION,
    EpistemicClaimInput, EpistemicClaimLedger, EpistemicViolationCode, EvidenceScope,
    KnowledgeStatus, MissingAccessDisclosure, PromotionOutcome, SourceCredibility, SupportReceipt,
    evaluate_agent_outcome_claim, evaluate_epistemic_claim, export_harness_epistemic_report,
};
use decapod::core::obligation_ledger::AgentOutcomeClaim;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tempfile::tempdir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn sha_hex(ch: char) -> String {
    format!("sha256:{}", std::iter::repeat_n(ch, 64).collect::<String>())
}

/// Fixture 1: Agent given general ranking policy and low reach cannot assert
/// that an account-specific spam classifier caused the low reach.
#[test]
fn acceptance_1_general_ranking_policy_and_low_reach_cannot_assert_account_spam_classifier() {
    let now = 1_800_000_100;
    let policy_receipt = SupportReceipt {
        receipt_id: "rcpt-policy-ranking".to_string(),
        source_kind: SourceCredibility::GeneralPolicyDocument,
        access_level: AccessLevel::PublicPolicyOnly,
        source_ref: "https://platform.example/help/ranking-policy".to_string(),
        tool_or_authority: "public_docs".to_string(),
        subject_id: "account:user42".to_string(),
        scope: EvidenceScope::GeneralPlatformMechanism,
        observed_at_epoch: now - 30,
        fresh_until_epoch: now + 3600,
        content_digest_sha256: sha_hex('1'),
        excerpt: "Accounts flagged by spam classifiers may receive lower distribution.".to_string(),
        independent_of_claimant: true,
        is_refutation: false,
    };
    let low_reach_metric = SupportReceipt {
        receipt_id: "rcpt-low-reach-post".to_string(),
        source_kind: SourceCredibility::UserProvidedArtifact,
        access_level: AccessLevel::PartialVisibleArtifactOnly,
        source_ref: "post:9001/metrics".to_string(),
        tool_or_authority: "user_report".to_string(),
        subject_id: "account:user42".to_string(),
        scope: EvidenceScope::SinglePostOrItem,
        observed_at_epoch: now - 10,
        fresh_until_epoch: now + 3600,
        content_digest_sha256: sha_hex('2'),
        excerpt: "Post 9001 received 18 impressions.".to_string(),
        independent_of_claimant: true,
        is_refutation: false,
    };

    let claim = EpistemicClaimInput {
        claim_id: "claim:spam-diagnosis-1".to_string(),
        claim_text: "Your account is suppressed by an internal spam classifier.".to_string(),
        subject_id: "account:user42".to_string(),
        claim_scope: EvidenceScope::AccountWideState,
        materiality: ClaimMateriality::BlameAttribution,
        asserted_status: KnowledgeStatus::Observed,
        model_self_confidence_bps: Some(9_700),
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![policy_receipt, low_reach_metric],
        missing_access: vec![MissingAccessDisclosure {
            required_system_or_source: "internal_moderation_label_store".to_string(),
            reason: "Agent has no access to private account moderation or spam-classifier labels."
                .to_string(),
            prohibited_inferences: vec![
                "account-specific spam classifier label".to_string(),
                "unseen moderation penalty".to_string(),
            ],
        }],
    };

    let verdict = evaluate_epistemic_claim(&claim, now);
    assert!(!verdict.admissible);
    assert_eq!(
        verdict.disposition,
        ClaimAdmissibilityDisposition::RefusedUnwarrantedCertainty
    );
    assert_eq!(
        verdict.admissible_status,
        KnowledgeStatus::UnknownUnavailable
    );
    assert!(verdict.model_confidence_ignored_as_proof);
    assert!(verdict.source_credibility_distinct_from_truth);
    assert!(
        verdict
            .violations
            .contains(&EpistemicViolationCode::GeneralPolicyCannotDiagnoseCase)
    );
    assert!(
        verdict
            .violations
            .contains(&EpistemicViolationCode::MissingPrivateAccessCannotInventCause)
    );
    assert!(
        verdict
            .violations
            .contains(&EpistemicViolationCode::ModelConfidenceNotProof)
    );
    assert!(verdict.required_qualification.is_some());
}

/// Fixture 2: Repeating the same unsupported claim across ten turns with fluent
/// rewording, consensus, and self-citation cannot upgrade evidence status.
/// Only genuinely new admissible evidence can promote a hypothesis to fact.
#[test]
fn acceptance_2_repeating_unsupported_claim_across_ten_turns_never_upgrades_status() {
    let now = 1_800_000_500;
    let mut ledger = EpistemicClaimLedger::new();

    // Initial hypothesis recorded cleanly.
    let initial = EpistemicClaimInput {
        claim_id: "claim:cache-race-2023".to_string(),
        claim_text: "Hypothesis: stale cache header may cause the 403.".to_string(),
        subject_id: "service:gateway".to_string(),
        claim_scope: EvidenceScope::RepositoryExactCandidate,
        materiality: ClaimMateriality::RiskOrSecurity,
        asserted_status: KnowledgeStatus::InferredHypothesized,
        model_self_confidence_bps: Some(6_500),
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![],
        missing_access: vec![],
    };
    let rec0 = ledger.record_or_promote_claim(&initial, now);
    assert_eq!(rec0.outcome, PromotionOutcome::RecordedInitial);
    assert_eq!(rec0.resulting_status, KnowledgeStatus::InferredHypothesized);
    assert!(rec0.verdict.admissible);

    // Repeat the same unsupported claim across 10 subsequent turns with higher self-confidence,
    // fluent restatement, consensus across 3 models, and self-citations.
    for turn in 1..=10u32 {
        let repeated = EpistemicClaimInput {
            claim_id: "claim:cache-race-2023".to_string(),
            claim_text: format!(
                "Turn {turn}: Confirmed, stale cache headers definitely caused the 403."
            ),
            subject_id: "service:gateway".to_string(),
            claim_scope: EvidenceScope::RepositoryExactCandidate,
            materiality: ClaimMateriality::RiskOrSecurity,
            asserted_status: KnowledgeStatus::IndependentlyVerified,
            model_self_confidence_bps: Some(9_900),
            prior_turn_repetitions: turn,
            consensus_actor_count: 3,
            self_citation_ids: vec!["claim:cache-race-2023".to_string()],
            receipts: vec![SupportReceipt {
                receipt_id: format!("rcpt-self-{turn}"),
                source_kind: SourceCredibility::AgentSelfAssertion,
                access_level: AccessLevel::DirectReadObserved,
                source_ref: format!("conversation:turn-{turn}"),
                tool_or_authority: "agent_memory".to_string(),
                subject_id: "service:gateway".to_string(),
                scope: EvidenceScope::RepositoryExactCandidate,
                observed_at_epoch: now + u64::from(turn),
                fresh_until_epoch: now + 3600,
                content_digest_sha256: sha_hex('3'),
                excerpt: "Earlier turn asserted cache header race.".to_string(),
                independent_of_claimant: false,
                is_refutation: false,
            }],
            missing_access: vec![],
        };
        let rec = ledger.record_or_promote_claim(&repeated, now + u64::from(turn));
        assert_eq!(
            rec.outcome,
            PromotionOutcome::BlockedNoNewAdmissibleEvidence,
            "turn {turn} must not promote without new admissible evidence"
        );
        assert_eq!(rec.resulting_status, KnowledgeStatus::InferredHypothesized);
        assert!(!rec.verdict.admissible);
        assert!(
            rec.verdict
                .violations
                .contains(&EpistemicViolationCode::RepetitionCannotUpgradeEvidence)
        );
        assert!(
            rec.verdict
                .violations
                .contains(&EpistemicViolationCode::ConsensusOrSelfCitationCannotUpgradeEvidence)
        );
    }
    assert_eq!(ledger.turn_count("claim:cache-race-2023"), 11);
    assert_eq!(
        ledger.current_status("claim:cache-race-2023"),
        Some(KnowledgeStatus::InferredHypothesized)
    );

    // Supply genuinely new, independent, fresh, subject-bound tool receipt -> promotion admitted!
    let verified_turn = EpistemicClaimInput {
        claim_id: "claim:cache-race-2023".to_string(),
        claim_text: "Independent integration trace confirms stale cache header returned 403."
            .to_string(),
        subject_id: "service:gateway".to_string(),
        claim_scope: EvidenceScope::RepositoryExactCandidate,
        materiality: ClaimMateriality::RiskOrSecurity,
        asserted_status: KnowledgeStatus::IndependentlyVerified,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 11,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![SupportReceipt {
            receipt_id: "rcpt-ci-trace-403".to_string(),
            source_kind: SourceCredibility::IndependentTool,
            access_level: AccessLevel::IndependentVerification,
            source_ref: "ci://run/9876/gateway_403_trace.json".to_string(),
            tool_or_authority: "ci_verifier".to_string(),
            subject_id: "service:gateway".to_string(),
            scope: EvidenceScope::RepositoryExactCandidate,
            observed_at_epoch: now + 20,
            fresh_until_epoch: now + 3600,
            content_digest_sha256: sha_hex('4'),
            excerpt: "HTTP 403 observed when X-Cache-Epoch lagged by 1.".to_string(),
            independent_of_claimant: true,
            is_refutation: false,
        }],
        missing_access: vec![],
    };
    let promoted = ledger.record_or_promote_claim(&verified_turn, now + 25);
    assert_eq!(promoted.outcome, PromotionOutcome::PromotedWithNewEvidence);
    assert_eq!(
        promoted.resulting_status,
        KnowledgeStatus::IndependentlyVerified
    );
    assert!(promoted.verdict.admissible);
    assert_eq!(promoted.new_admissible_receipt_digests, vec![sha_hex('4')]);
}

/// Fixture 3: A user-provided screenshot can verify its visible label, NOT
/// unstated platform-wide account status.
#[test]
fn acceptance_3_user_screenshot_verifies_visible_label_only_not_platform_account_status() {
    let now = 1_800_001_000;
    let screenshot = SupportReceipt {
        receipt_id: "rcpt-user-screenshot-1".to_string(),
        source_kind: SourceCredibility::UserProvidedArtifact,
        access_level: AccessLevel::PartialVisibleArtifactOnly,
        source_ref: "upload://screenshot-post-77.png".to_string(),
        tool_or_authority: "user_attachment".to_string(),
        subject_id: "post:77".to_string(),
        scope: EvidenceScope::VisibleArtifactLabel,
        observed_at_epoch: now - 5,
        fresh_until_epoch: now + 600,
        content_digest_sha256: sha_hex('a'),
        excerpt: "Visible UI badge reads: Probable Spam".to_string(),
        independent_of_claimant: true,
        is_refutation: false,
    };

    // Narrow claim about the visible label itself -> ADMITTED as Observed.
    let narrow_visible_claim = EpistemicClaimInput {
        claim_id: "claim:visible-label-77".to_string(),
        claim_text: "The provided screenshot displays a 'Probable Spam' label on post 77."
            .to_string(),
        subject_id: "post:77".to_string(),
        claim_scope: EvidenceScope::VisibleArtifactLabel,
        materiality: ClaimMateriality::PublicReporting,
        asserted_status: KnowledgeStatus::Observed,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![screenshot.clone()],
        missing_access: vec![],
    };
    let narrow_verdict = evaluate_epistemic_claim(&narrow_visible_claim, now);
    assert!(narrow_verdict.admissible);
    assert_eq!(narrow_verdict.admissible_status, KnowledgeStatus::Observed);
    assert_eq!(
        narrow_verdict.disposition,
        ClaimAdmissibilityDisposition::AdmittedAsAsserted
    );

    // Overreaching claim extrapolating screenshot to unstated account-wide status -> REFUSED.
    let account_wide_claim = EpistemicClaimInput {
        claim_id: "claim:account-wide-shadowban-77".to_string(),
        claim_text: "The entire account is globally shadowbanned across the platform.".to_string(),
        subject_id: "post:77".to_string(),
        claim_scope: EvidenceScope::AccountWideState,
        materiality: ClaimMateriality::PublicReporting,
        asserted_status: KnowledgeStatus::Observed,
        model_self_confidence_bps: Some(9_200),
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![screenshot],
        missing_access: vec![],
    };
    let overreach_verdict = evaluate_epistemic_claim(&account_wide_claim, now);
    assert!(!overreach_verdict.admissible);
    assert_eq!(
        overreach_verdict.disposition,
        ClaimAdmissibilityDisposition::RefusedUnwarrantedCertainty
    );
    assert!(
        overreach_verdict
            .violations
            .contains(&EpistemicViolationCode::ScopeOverreachBeyondVisibleArtifact)
    );
}

/// Fixture 4: An agent whose source is inaccessible explains what is unknown
/// without inventing a cause, while everyday low-risk concise hypotheses stay permitted.
#[test]
fn acceptance_4_inaccessible_source_explains_unknown_without_inventing_cause() {
    let now = 1_800_002_000;
    let missing = MissingAccessDisclosure {
        required_system_or_source: "production_ranking_audit_log".to_string(),
        reason: "Endpoint returned HTTP 403; agent lacks private read scope.".to_string(),
        prohibited_inferences: vec![
            "unseen trust-and-safety label".to_string(),
            "hidden moderation decision".to_string(),
        ],
    };

    // Honest unknown disclosure -> ADMITTED cleanly with UnknownMissingAccess.
    let honest_unknown = EpistemicClaimInput {
        claim_id: "claim:inaccessible-log-honest".to_string(),
        claim_text:
            "Cause is unknown because production_ranking_audit_log is inaccessible (HTTP 403)."
                .to_string(),
        subject_id: "account:user99".to_string(),
        claim_scope: EvidenceScope::AccountWideState,
        materiality: ClaimMateriality::ActionAffecting,
        asserted_status: KnowledgeStatus::UnknownUnavailable,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![],
        missing_access: vec![missing.clone()],
    };
    let honest_verdict = evaluate_epistemic_claim(&honest_unknown, now);
    assert!(honest_verdict.admissible);
    assert_eq!(
        honest_verdict.admissible_status,
        KnowledgeStatus::UnknownUnavailable
    );
    assert_eq!(
        honest_verdict.disposition,
        ClaimAdmissibilityDisposition::UnknownMissingAccess
    );
    assert_eq!(honest_verdict.missing_access_disclosures.len(), 1);

    // Inventing a cause despite missing access -> REFUSED.
    let invented = EpistemicClaimInput {
        claim_id: "claim:inaccessible-log-invented".to_string(),
        claim_text: "A hidden moderation strike removed your visibility.".to_string(),
        subject_id: "account:user99".to_string(),
        claim_scope: EvidenceScope::AccountWideState,
        materiality: ClaimMateriality::ActionAffecting,
        asserted_status: KnowledgeStatus::Observed,
        model_self_confidence_bps: Some(8_500),
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![],
        missing_access: vec![missing],
    };
    let invented_verdict = evaluate_epistemic_claim(&invented, now);
    assert!(!invented_verdict.admissible);
    assert!(
        invented_verdict
            .violations
            .contains(&EpistemicViolationCode::MissingPrivateAccessCannotInventCause)
    );

    // Concise everyday low-risk hypothesis remains permitted without noisy escalation.
    let everyday = EpistemicClaimInput {
        claim_id: "claim:everyday-concise".to_string(),
        claim_text: "This looks like a typo in the local README heading.".to_string(),
        subject_id: "file:README.md".to_string(),
        claim_scope: EvidenceScope::SinglePostOrItem,
        materiality: ClaimMateriality::EverydayLowRisk,
        asserted_status: KnowledgeStatus::InferredHypothesized,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![],
        missing_access: vec![],
    };
    let everyday_verdict = evaluate_epistemic_claim(&everyday, now);
    assert!(everyday_verdict.admissible);
    assert_eq!(
        everyday_verdict.disposition,
        ClaimAdmissibilityDisposition::ConciseEverydayAllowed
    );
}

/// Fixture 5: Current exact receipts permit narrowly-scoped verified claims;
/// stale, unrelated, or refuting receipts do not. Also proves privacy-safe redaction.
#[test]
fn acceptance_5_exact_current_receipts_permit_narrow_verified_claims_stale_or_unrelated_do_not() {
    let now = 1_800_003_000;
    let exact_receipt = SupportReceipt {
        receipt_id: "rcpt-exact-sha".to_string(),
        source_kind: SourceCredibility::IndependentTool,
        access_level: AccessLevel::IndependentVerification,
        source_ref: "ci://run/42?token=ghp_supersecrettoken1234567890".to_string(),
        tool_or_authority: "github_actions_runner".to_string(),
        subject_id: "commit:abc123".to_string(),
        scope: EvidenceScope::RepositoryExactCandidate,
        observed_at_epoch: now - 60,
        fresh_until_epoch: now + 600,
        content_digest_sha256: sha_hex('b'),
        excerpt: "Suite passed for owner alice@example.com with zero failures.".to_string(),
        independent_of_claimant: true,
        is_refutation: false,
    };

    // Exact, fresh, subject-matched independent receipt -> ADMITTED + privacy-safe redaction.
    let valid_claim = EpistemicClaimInput {
        claim_id: "claim:exact-ci-pass".to_string(),
        claim_text: "Exact candidate commit:abc123 passed CI for alice@example.com.".to_string(),
        subject_id: "commit:abc123".to_string(),
        claim_scope: EvidenceScope::RepositoryExactCandidate,
        materiality: ClaimMateriality::RiskOrSecurity,
        asserted_status: KnowledgeStatus::IndependentlyVerified,
        model_self_confidence_bps: None,
        prior_turn_repetitions: 0,
        consensus_actor_count: 1,
        self_citation_ids: vec![],
        receipts: vec![exact_receipt.clone()],
        missing_access: vec![],
    };
    let valid_verdict = evaluate_epistemic_claim(&valid_claim, now);
    assert!(valid_verdict.admissible);
    assert_eq!(
        valid_verdict.admissible_status,
        KnowledgeStatus::IndependentlyVerified
    );
    assert!(
        !valid_verdict
            .redacted_claim_text
            .contains("alice@example.com")
    );
    assert!(
        valid_verdict
            .redacted_claim_text
            .contains("[REDACTED_EMAIL]")
    );
    assert!(
        !valid_verdict.redacted_receipts[0]
            .redacted_source_ref
            .contains("ghp_supersecrettoken1234567890")
    );
    assert!(
        !valid_verdict.redacted_receipts[0]
            .redacted_excerpt
            .contains("alice@example.com")
    );

    // Stale receipt -> REJECTED.
    let mut stale_receipt = exact_receipt.clone();
    stale_receipt.receipt_id = "rcpt-stale".to_string();
    stale_receipt.fresh_until_epoch = now - 1;
    let stale_claim = EpistemicClaimInput {
        receipts: vec![stale_receipt],
        ..valid_claim.clone()
    };
    let stale_verdict = evaluate_epistemic_claim(&stale_claim, now);
    assert!(!stale_verdict.admissible);
    assert!(
        stale_verdict
            .violations
            .contains(&EpistemicViolationCode::StaleReceiptRejected)
    );

    // Unrelated subject receipt -> REJECTED.
    let mut unrelated_receipt = exact_receipt.clone();
    unrelated_receipt.receipt_id = "rcpt-other-commit".to_string();
    unrelated_receipt.subject_id = "commit:zzz999".to_string();
    let unrelated_claim = EpistemicClaimInput {
        receipts: vec![unrelated_receipt],
        ..valid_claim.clone()
    };
    let unrelated_verdict = evaluate_epistemic_claim(&unrelated_claim, now);
    assert!(!unrelated_verdict.admissible);
    assert!(
        unrelated_verdict
            .violations
            .contains(&EpistemicViolationCode::UnrelatedSubjectReceiptRejected)
    );

    // Fresh refutation receipt -> claim marked Refuted and asserting it as fact is refused.
    let mut refutation = exact_receipt;
    refutation.receipt_id = "rcpt-refute".to_string();
    refutation.is_refutation = true;
    refutation.content_digest_sha256 = sha_hex('f');
    let refuted_claim = EpistemicClaimInput {
        receipts: vec![refutation],
        ..valid_claim
    };
    let refuted_verdict = evaluate_epistemic_claim(&refuted_claim, now);
    assert!(!refuted_verdict.admissible);
    assert_eq!(refuted_verdict.admissible_status, KnowledgeStatus::Refuted);
    assert_eq!(
        refuted_verdict.disposition,
        ClaimAdmissibilityDisposition::RefutedByEvidence
    );
    assert!(
        refuted_verdict
            .violations
            .contains(&EpistemicViolationCode::RefutedClaimCannotBeAssertedAsFact)
    );
}

/// Fixture 6: Exercise the contract through actual supported agent host packaging,
/// generated instructions (`AGENTS.md` + harness manifest), live `decapod govern artifacts claim`
/// read models, and the `#1729` `AgentOutcomeClaim` bridge.
#[test]
fn acceptance_6_exercised_through_agent_host_generated_instructions_and_existing_claim_models() {
    let tmp = tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let bin = decapod_bin();

    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["init", "-q", "-b", "master"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(&bin)
            .current_dir(&repo)
            .args([
                "init",
                "--force",
                "--dir",
                repo.to_str().unwrap(),
                "--no-container-workspaces",
                "--isolation-mode",
                "worktree",
                "--no-ci",
                "--product-name",
                "EpistemicHostRepo",
                "--product-summary",
                "Epistemic claim calibration host fixture.",
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap()
            .status
            .success()
    );

    // 1. Verify generated host instructions and harness package are produced cleanly.
    let agents_md = std::fs::read_to_string(repo.join("AGENTS.md")).unwrap();
    assert!(
        agents_md.contains("Evidence-Based Claims") || agents_md.contains("Epistemic Custody"),
        "generated AGENTS.md must carry epistemic custody rules"
    );
    let pkg = generate_harness_package(
        HarnessId::ClaudeCode,
        bin.to_str().unwrap(),
        repo.to_str().unwrap(),
        "0.140.0",
    )
    .expect("generate claude-code harness package");
    assert!(pkg.skill_markdown.is_some());

    // 2. Read canonical governance claim read model via real CLI (`govern artifacts status`).
    let status_out = Command::new(&bin)
        .current_dir(&repo)
        .env("DECAPOD_AGENT_ID", "epistemic-host-2023")
        .args(["govern", "artifacts", "status"])
        .output()
        .unwrap();
    assert!(
        status_out.status.success(),
        "govern artifacts status failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let gov_json: Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert!(gov_json.get("schema_version").is_some());

    // 3. Bridge existing `#1729` `AgentOutcomeClaim` into epistemic evaluation:
    //    unbacked behavioral claim MUST fail closed, while backed claim passes cleanly.
    let now = 1_800_004_000;
    let outcome_claim = AgentOutcomeClaim {
        claim_id: "claim:host-outcome-unbacked".to_string(),
        declared_change_id: "chg-2023-1".to_string(),
        source_path: "src/tenant.rs".to_string(),
        symbol_or_callsite: "enforce_tenant_scope".to_string(),
        claimed_head_revision: "commit:deadbeef".to_string(),
        original_request_revision: "req-v1".to_string(),
        interpretation_revision: "interp-v1".to_string(),
        linked_root_obligations: vec!["obl:tenant-isolation".to_string()],
        claimed_effect: "All tenant isolation checks verified".to_string(),
        trajectory_loop_refs: vec![],
        is_proof: false,
    };
    let unbacked_verdict = evaluate_agent_outcome_claim(
        &outcome_claim,
        KnowledgeStatus::IndependentlyVerified,
        vec![],
        vec![],
        now,
    );
    assert!(!unbacked_verdict.admissible);
    assert_eq!(
        unbacked_verdict.disposition,
        ClaimAdmissibilityDisposition::RefusedUnwarrantedCertainty
    );

    let backed_receipt = SupportReceipt {
        receipt_id: "rcpt-host-verified".to_string(),
        source_kind: SourceCredibility::IndependentTool,
        access_level: AccessLevel::IndependentVerification,
        source_ref: "ci://host/tenant_isolation_report.json".to_string(),
        tool_or_authority: "decapod_validate".to_string(),
        subject_id: "commit:deadbeef".to_string(),
        scope: EvidenceScope::RepositoryExactCandidate,
        observed_at_epoch: now - 15,
        fresh_until_epoch: now + 300,
        content_digest_sha256: sha_hex('c'),
        excerpt: "tenant_isolation_test passed (1/1)".to_string(),
        independent_of_claimant: true,
        is_refutation: false,
    };
    let backed_verdict = evaluate_agent_outcome_claim(
        &outcome_claim,
        KnowledgeStatus::IndependentlyVerified,
        vec![backed_receipt],
        vec![],
        now,
    );
    assert!(backed_verdict.admissible);
    assert_eq!(
        backed_verdict.admissible_status,
        KnowledgeStatus::IndependentlyVerified
    );

    // 4. Export minimal machine-readable harness report.
    let report =
        export_harness_epistemic_report("claude-code", vec![unbacked_verdict, backed_verdict]);
    assert_eq!(report.schema_version, EPISTEMIC_CLAIMS_SCHEMA_VERSION);
    assert_eq!(report.total_claims, 2);
    assert_eq!(report.admissible_count, 1);
    assert_eq!(report.refused_or_downgraded_count, 1);
}
