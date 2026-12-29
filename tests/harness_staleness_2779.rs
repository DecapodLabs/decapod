//! Regression & qualification suite for `DecapodLabs/decapod#2779`:
//! - Separate detection, configured files, executable availability, compatible version,
//!   supported delivery methods, and last verified round trip
//! - Never launch arbitrary configured commands during read-only inspection
//! - Compare last managed content, observed content, and intended release per surface:
//!   clean, outdated, locally_edited, missing, unknown_ownership
//! - Preserve same-name foreign entries and post-install local edits across install,
//!   update, rollback, and removal
//! - Preview only selected repairs (`preview_harness_repair`), idempotent reruns,
//!   unchanged version with changed bytes, disabled integration, missing command/version,
//!   moved binary, synthetic non-working executable, unrelated key preservation,
//!   and strict project-scoped writes

use decapod::core::agent_interop::registry::{
    HarnessId, HarnessRepairActionKind, HarnessSurfaceState, generate_harness_package,
    inspect_harness_package, install_harness_package, preview_harness_repair,
    record_verified_harness_round_trip, remove_harness_package, rollback_harness_package,
    update_harness_package,
};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn create_fake_executable(dir: &Path, name: &str, executable_bit: bool) -> PathBuf {
    let p = dir.join(name);
    // Write a script that would create a side-effect marker if ever executed!
    let marker = dir.join("SHOULD_NEVER_BE_EXECUTED.marker");
    fs::write(
        &p,
        format!("#!/bin/sh\necho executed > \"{}\"\n", marker.display()),
    )
    .expect("write fake exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable_bit { 0o755 } else { 0o644 };
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).expect("chmod");
    }
    p
}

#[test]
fn inspect_separates_surfaces_detects_missing_metadata_and_never_executes_configured_binary() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    let exe = create_fake_executable(&bin_dir, "decapod-mock", true);
    let exe_str = exe.to_string_lossy().to_string();
    let marker = bin_dir.join("SHOULD_NEVER_BE_EXECUTED.marker");

    // 1. Clean install -> healthy, unverified round trip, executable available, never executed.
    let installed =
        install_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0").expect("install");
    assert!(installed.conflicts.is_empty());

    let status = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("inspect");
    assert_eq!(status.status, "healthy");
    assert_eq!(status.detection_state, "detected");
    assert_eq!(status.executable_availability, "available");
    assert_eq!(status.version_compatibility, "compatible");
    assert_eq!(status.host_reachability, "unverified");
    assert!(status.last_verified_round_trip.is_none());
    assert_eq!(status.fallback_read_path, "repository_read_path");
    assert!(
        status
            .supported_delivery_methods
            .contains(&"mcp_stdio".to_string())
    );
    assert!(
        status
            .configured_files
            .iter()
            .all(|s| s.state == HarnessSurfaceState::Clean)
    );
    assert!(
        !marker.exists(),
        "read-only inspect MUST NEVER execute the configured binary"
    );

    // 2. Separately record a qualified round-trip receipt.
    let rcpt = record_verified_harness_round_trip(
        &repo,
        HarnessId::ClaudeCode,
        "mcp_stdio",
        "2026-12-27T03:00:00Z",
        "sha256:abcd",
    )
    .expect("record round trip");
    let status_rt = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("inspect rt");
    assert_eq!(status_rt.host_reachability, "verified_round_trip");
    assert_eq!(status_rt.last_verified_round_trip, Some(rcpt));

    // 3. Missing command & missing decapod_version MUST NOT evade skew/binary checks!
    let pkg_hints = generate_harness_package(
        HarnessId::ClaudeCode,
        &exe_str,
        &repo.to_string_lossy(),
        "0.0.0",
    )
    .expect("pkg hints");
    let cfg_path = repo.join(&pkg_hints.config_path_hint);
    let mut cfg: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    cfg["mcpServers"]["decapod"]
        .as_object_mut()
        .unwrap()
        .remove("decapod_version");
    fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    let missing_ver = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("missing ver");
    assert!(missing_ver.version_skew);
    assert_eq!(missing_ver.version_compatibility, "missing_metadata");
    assert_eq!(missing_ver.status, "version_skew");

    cfg["mcpServers"]["decapod"]
        .as_object_mut()
        .unwrap()
        .remove("command");
    fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    let missing_cmd = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("missing cmd");
    assert!(missing_cmd.missing_binary);
    assert_eq!(missing_cmd.executable_availability, "missing_metadata");
    assert_eq!(missing_cmd.status, "missing_binary");

    // 4. Synthetic non-executable binary fails closed as not_executable without executing it.
    let non_exec = create_fake_executable(&bin_dir, "decapod-nonexec", false);
    cfg["mcpServers"]["decapod"]["command"] = serde_json::json!(non_exec.to_string_lossy());
    cfg["mcpServers"]["decapod"]["decapod_version"] = serde_json::json!(env!("CARGO_PKG_VERSION"));
    fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    let non_exec_status =
        inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("non exec status");
    assert!(non_exec_status.missing_binary);
    assert_eq!(non_exec_status.executable_availability, "not_executable");
    assert_eq!(non_exec_status.status, "missing_binary");
    assert!(!marker.exists());

    // 5. Moved/deleted binary fails closed as missing.
    let moved_exe = bin_dir.join("decapod-moved-away");
    cfg["mcpServers"]["decapod"]["command"] = serde_json::json!(moved_exe.to_string_lossy());
    fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    let moved_status = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("moved");
    assert!(moved_status.missing_binary);
    assert_eq!(moved_status.executable_availability, "missing");

    // 6. Disabled integration preserves disabled state and repository_read_path fallback.
    cfg["mcpServers"]["decapod"]["disabled"] = serde_json::json!(true);
    fs::write(&cfg_path, serde_json::to_vec_pretty(&cfg).unwrap()).unwrap();
    let disabled_status = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("disabled");
    assert!(disabled_status.disabled);
    assert_eq!(disabled_status.status, "disabled");
    assert_eq!(disabled_status.detection_state, "disabled");
    assert_eq!(
        disabled_status.supported_delivery_methods,
        vec!["repository_read_path".to_string()]
    );
}

#[test]
fn preserve_local_edits_and_foreign_entries_across_preview_update_rollback_and_remove() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    let exe = create_fake_executable(&bin_dir, "decapod-mock", true);
    let exe_str = exe.to_string_lossy().to_string();

    // Seed unrelated user keys and a same-name foreign skill file before install!
    let pkg_hints = generate_harness_package(
        HarnessId::ClaudeCode,
        &exe_str,
        &repo.to_string_lossy(),
        "0.0.0",
    )
    .expect("pkg hints");
    let cfg_path = repo.join(&pkg_hints.config_path_hint);
    fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
    fs::write(
        &cfg_path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "userTheme": "obsidian",
            "mcpServers": {
                "otherTool": { "command": "other-tool" }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let skill_path = repo.join(pkg_hints.skill_path_hint.as_deref().unwrap());
    fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
    let foreign_skill = "# Foreign user skill\nDo not overwrite me!\n";
    fs::write(&skill_path, foreign_skill).unwrap();

    // 1. Preview detects unknown_ownership on foreign skill and Write on missing config_fragment.
    let preview =
        preview_harness_repair(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0").expect("preview");
    assert!(preview.project_scoped_only);
    let skill_plan = preview
        .planned_repairs
        .iter()
        .find(|p| p.surface == "skill")
        .unwrap();
    assert_eq!(skill_plan.state, HarnessSurfaceState::UnknownOwnership);
    assert_eq!(skill_plan.action, HarnessRepairActionKind::ConflictPreserve);
    let cfg_plan = preview
        .planned_repairs
        .iter()
        .find(|p| p.surface == "config_fragment")
        .unwrap();
    assert_eq!(cfg_plan.state, HarnessSurfaceState::Missing);
    assert_eq!(cfg_plan.action, HarnessRepairActionKind::Write);

    // 2. Install writes config_fragment (preserving userTheme & otherTool) and leaves foreign skill intact!
    let inst =
        install_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0").expect("install");
    assert!(inst.preserved_existing_config);
    assert_eq!(
        fs::read_to_string(&skill_path).unwrap(),
        foreign_skill,
        "foreign same-name skill must remain untouched on install"
    );
    assert!(!inst.conflicts.is_empty());
    let cfg_after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(cfg_after["userTheme"], "obsidian");
    assert_eq!(
        cfg_after["mcpServers"]["otherTool"]["command"],
        "other-tool"
    );

    // 3. Remove foreign skill, install cleanly, verify idempotent rerun.
    fs::remove_file(&skill_path).unwrap();
    let inst2 = install_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0")
        .expect("clean install");
    assert!(inst2.conflicts.is_empty());
    let rerun = update_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0")
        .expect("idempotent rerun");
    assert!(
        rerun.written_paths.is_empty(),
        "idempotent rerun should be a noop"
    );
    assert!(rerun.conflicts.is_empty());

    // 4. Developer edits skill file locally after install -> detected as locally_edited,
    //    preserved across update, rollback, AND remove!
    let edited_skill = format!(
        "{}\n## My custom team note\n",
        fs::read_to_string(&skill_path).unwrap()
    );
    fs::write(&skill_path, &edited_skill).unwrap();

    let st_edited = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("inspect edited");
    assert_eq!(st_edited.status, "conflict");
    let sk = st_edited
        .configured_files
        .iter()
        .find(|f| f.surface == "skill")
        .unwrap();
    assert_eq!(sk.state, HarnessSurfaceState::LocallyEdited);

    let upd = update_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0")
        .expect("update with local edit");
    assert_eq!(fs::read_to_string(&skill_path).unwrap(), edited_skill);
    assert!(!upd.preserved_local_edits.is_empty());

    let rb = rollback_harness_package(&repo, HarnessId::ClaudeCode).expect("rollback");
    assert_eq!(
        fs::read_to_string(&skill_path).unwrap(),
        edited_skill,
        "rollback must preserve post-install local edits"
    );
    assert!(!rb.preserved_local_edits.is_empty());

    let rem = remove_harness_package(&repo, HarnessId::ClaudeCode).expect("remove");
    assert_eq!(
        fs::read_to_string(&skill_path).unwrap(),
        edited_skill,
        "remove must preserve locally edited skill file"
    );
    assert!(!rem.preserved_local_edits.is_empty());
    let cfg_final: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(cfg_final["userTheme"], "obsidian");
    assert_eq!(
        cfg_final["mcpServers"]["otherTool"]["command"],
        "other-tool"
    );
}

#[test]
fn detects_unchanged_version_with_changed_bytes_as_stale_content() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    let exe = create_fake_executable(&bin_dir, "decapod-mock", true);
    let exe_str = exe.to_string_lossy().to_string();

    install_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0").expect("install");

    // Simulate an older release whose skill bytes differed while decapod_version stayed the same:
    // both on-disk skill AND managed manifest record the old bytes' digest.
    let pkg_hints = generate_harness_package(
        HarnessId::ClaudeCode,
        &exe_str,
        &repo.to_string_lossy(),
        "0.0.0",
    )
    .expect("pkg hints");
    let skill_path = repo.join(pkg_hints.skill_path_hint.as_deref().unwrap());
    let old_skill = "# Older managed skill bytes (same version)\n";
    fs::write(&skill_path, old_skill).unwrap();

    // Update managed manifest's skill_sha256 to match old_skill so observed == last_managed != intended!
    let manifest_path = repo
        .join(".decapod")
        .join("data")
        .join("harness-managed")
        .join(format!("{}.json", HarnessId::ClaudeCode.slug()));
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    use sha2::{Digest, Sha256};
    let old_hex = format!("{:x}", Sha256::digest(old_skill.as_bytes()));
    manifest["skill_sha256"] = serde_json::json!(old_hex);
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let st = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("inspect stale");
    assert_eq!(st.version_compatibility, "compatible");
    assert_eq!(st.status, "stale_content");
    let sk = st
        .configured_files
        .iter()
        .find(|f| f.surface == "skill")
        .unwrap();
    assert_eq!(sk.state, HarnessSurfaceState::Outdated);

    // Update refreshes the outdated skill cleanly back to healthy!
    let upd = update_harness_package(&repo, HarnessId::ClaudeCode, &exe_str, "0.0.0")
        .expect("refresh stale");
    assert!(upd.conflicts.is_empty());
    assert!(upd.written_paths.iter().any(|p| p.ends_with("SKILL.md")));
    let st_after = inspect_harness_package(&repo, HarnessId::ClaudeCode).expect("inspect after");
    assert_eq!(st_after.status, "healthy");
}
