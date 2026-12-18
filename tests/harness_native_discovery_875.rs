//! Issue #875 acceptance and negative-control suite:
//! Verifies the exact-version six-harness integration matrix (Codex, Claude Code,
//! Antigravity, OpenCode, Grok Build, pi), separate reporting of tool availability,
//! cooperative hooks, and OS/forge enforcement with explicit bypass paths,
//! conflict-safe manifest install/update/skew/missing-binary/disabled/removal
//! preserving user-authored configuration, and cross-host continuity rejecting
//! stale intent/custody/obligation/proof inputs.

use decapod::core::harness_packaging::{
    CanonicalTaskContinuity, EnforcementStatus, HARNESS_INTEGRATION_MATRIX_SCHEMA_VERSION,
    HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION, HarnessHealthState, HarnessKind,
    HarnessSwitchBlockerCode, HarnessSwitchRequest, ManifestMutationAction,
    default_harness_integration_matrix, evaluate_harness_switch, inspect_harness_health,
    install_or_update_harness_manifest, remove_harness_manifest,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[test]
fn integration_matrix_covers_all_six_harnesses_and_separates_enforcement_boundaries() {
    let matrix = default_harness_integration_matrix();
    assert_eq!(
        matrix.schema_version,
        HARNESS_INTEGRATION_MATRIX_SCHEMA_VERSION
    );
    assert_eq!(matrix.decapod_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(matrix.rows.len(), 6);

    let kinds: BTreeSet<HarnessKind> = matrix.rows.iter().map(|r| r.harness).collect();
    assert_eq!(
        kinds,
        BTreeSet::from([
            HarnessKind::Codex,
            HarnessKind::ClaudeCode,
            HarnessKind::Antigravity,
            HarnessKind::OpenCode,
            HarnessKind::GrokBuild,
            HarnessKind::Pi,
        ])
    );

    for row in &matrix.rows {
        assert!(
            !row.vendor_prebundled,
            "must never claim vendor pre-bundling without shipped artifacts"
        );
        assert!(
            !row.automatic_arbitrary_skill_trust,
            "arbitrary skill auto-trust must remain disabled (#672)"
        );
        assert!(
            !row.known_bypass_paths.is_empty(),
            "every harness row must declare explicit bypass paths"
        );
        // Untested OS/forge enforcement must not be conflated with tool availability or hooks.
        assert_eq!(row.os_or_forge_enforcement, EnforcementStatus::Untested);
    }

    let claude = matrix
        .rows
        .iter()
        .find(|r| r.harness == HarnessKind::ClaudeCode)
        .expect("claude row");
    assert_eq!(claude.tool_availability, EnforcementStatus::Available);
    assert_eq!(
        claude.cooperative_hook_enforcement,
        EnforcementStatus::Available
    );
    let grok = matrix
        .rows
        .iter()
        .find(|r| r.harness == HarnessKind::GrokBuild)
        .expect("grok row");
    assert_eq!(
        grok.cooperative_hook_enforcement,
        EnforcementStatus::Unsupported
    );
}

#[test]
fn conflict_safe_manifest_install_update_health_skew_and_safe_removal_preserve_authored_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config_path = temp.path().join(".mcp.json");
    let fake_bin = temp.path().join("decapod-bin");
    std::fs::write(&fake_bin, b"#!/bin/sh\nexit 0\n").expect("write dummy bin");

    // Seed user-authored host configuration that MUST survive install, update, and removal.
    let authored = json!({
        "userPreference": "keep-me",
        "mcpServers": {
            "custom-internal-tool": {
                "command": "/usr/local/bin/custom",
                "args": ["--serve"]
            }
        }
    });
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&authored).expect("serialize authored"),
    )
    .expect("write authored config");

    // 1. Conflict-safe install preserves authored keys & sibling MCP servers.
    let installed =
        install_or_update_harness_manifest(&config_path, HarnessKind::Antigravity, &fake_bin, true)
            .expect("install manifest");
    assert_eq!(installed.action, ManifestMutationAction::Installed);
    assert_eq!(installed.preserved_user_keys, vec!["userPreference"]);

    let healthy = inspect_harness_health(&config_path, env!("CARGO_PKG_VERSION"));
    assert_eq!(healthy.state, HarnessHealthState::Healthy);
    assert!(healthy.binary_present);
    assert!(healthy.enabled);

    // Idempotent second install is a no-op.
    let unchanged =
        install_or_update_harness_manifest(&config_path, HarnessKind::Antigravity, &fake_bin, true)
            .expect("idempotent install");
    assert_eq!(unchanged.action, ManifestMutationAction::Unchanged);

    // 2. Version skew detection.
    let skewed = inspect_harness_health(&config_path, "9.9.9");
    assert_eq!(skewed.state, HarnessHealthState::VersionSkew);

    // 3. Disabled integration detection.
    let disabled_receipt = install_or_update_harness_manifest(
        &config_path,
        HarnessKind::Antigravity,
        &fake_bin,
        false,
    )
    .expect("disable integration");
    assert_eq!(disabled_receipt.action, ManifestMutationAction::Updated);
    let disabled = inspect_harness_health(&config_path, env!("CARGO_PKG_VERSION"));
    assert_eq!(disabled.state, HarnessHealthState::DisabledIntegration);

    // 4. Missing binary detection.
    let missing_bin = temp.path().join("does-not-exist-bin");
    install_or_update_harness_manifest(&config_path, HarnessKind::Antigravity, &missing_bin, true)
        .expect("point to missing bin");
    let missing = inspect_harness_health(&config_path, env!("CARGO_PKG_VERSION"));
    assert_eq!(missing.state, HarnessHealthState::MissingBinary);

    // 5. Safe removal removes ONLY mcpServers.decapod and preserves all authored config.
    let removed =
        remove_harness_manifest(&config_path, HarnessKind::Antigravity).expect("safe remove");
    assert_eq!(removed.action, ManifestMutationAction::Removed);
    assert!(config_path.exists());
    let after_remove: Value =
        serde_json::from_slice(&std::fs::read(&config_path).expect("read after remove"))
            .expect("parse after remove");
    assert_eq!(after_remove["userPreference"], "keep-me");
    assert!(after_remove["mcpServers"]["custom-internal-tool"].is_object());
    assert!(after_remove["mcpServers"].get("decapod").is_none());
    assert_eq!(
        inspect_harness_health(&config_path, env!("CARGO_PKG_VERSION")).state,
        HarnessHealthState::NotInstalled
    );

    // 6. Corrupt/non-object config fails closed without overwriting authored file.
    let corrupt_path = temp.path().join("corrupt.json");
    std::fs::write(&corrupt_path, b"not valid json").expect("write corrupt");
    let err =
        install_or_update_harness_manifest(&corrupt_path, HarnessKind::Codex, &fake_bin, true)
            .expect_err("corrupt manifest must refuse overwrite");
    assert!(err.to_string().contains("HARNESS_CONFIG_CONFLICT"), "{err}");
    assert_eq!(
        std::fs::read(&corrupt_path).expect("read corrupt untouched"),
        b"not valid json"
    );
}

#[test]
fn host_switching_preserves_canonical_state_and_rejects_stale_inputs() {
    let canonical = CanonicalTaskContinuity {
        task_id: "feat_875_demo".to_owned(),
        intent_id: "intent:875".to_owned(),
        intent_revision: "sha256:intent-rev-3".to_owned(),
        custody_generation: 4,
        pending_obligations: BTreeSet::from([
            "duty:qa:behavior_relevant_tests".to_owned(),
            "duty:docs:affected_interface_docs".to_owned(),
        ]),
        proof_refs: BTreeSet::from(["tests/harness_native_discovery_875.rs".to_owned()]),
    };

    // Valid switch Codex -> ClaudeCode preserves exact canonical state.
    let ok = evaluate_harness_switch(&HarnessSwitchRequest {
        from_harness: HarnessKind::Codex,
        to_harness: HarnessKind::ClaudeCode,
        canonical: canonical.clone(),
        incoming_intent_revision: canonical.intent_revision.clone(),
        incoming_custody_generation: 4,
        incoming_pending_obligations: canonical.pending_obligations.clone(),
        incoming_proof_refs: canonical.proof_refs.clone(),
    });
    assert_eq!(ok.schema_version, HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION);
    assert!(ok.admitted);
    assert!(ok.blockers.is_empty());
    assert_eq!(ok.preserved_canonical, canonical);
    assert_eq!(ok.continuity_digest.len(), 64);

    // Stale intent revision + stale custody generation + dropped obligation + dropped proof ref fail closed.
    let stale = evaluate_harness_switch(&HarnessSwitchRequest {
        from_harness: HarnessKind::ClaudeCode,
        to_harness: HarnessKind::Pi,
        canonical: canonical.clone(),
        incoming_intent_revision: "sha256:intent-rev-1".to_owned(),
        incoming_custody_generation: 2,
        incoming_pending_obligations: BTreeSet::from(
            ["duty:qa:behavior_relevant_tests".to_owned()],
        ),
        incoming_proof_refs: BTreeSet::new(),
    });
    assert!(!stale.admitted);
    assert!(
        stale
            .blockers
            .contains(&HarnessSwitchBlockerCode::StaleIntentRevision)
    );
    assert!(
        stale
            .blockers
            .contains(&HarnessSwitchBlockerCode::StaleCustodyGeneration)
    );
    assert!(
        stale
            .blockers
            .contains(&HarnessSwitchBlockerCode::PendingObligationDropped)
    );
    assert!(
        stale
            .blockers
            .contains(&HarnessSwitchBlockerCode::ProofReferenceDropped)
    );
}
