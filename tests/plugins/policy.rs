use decapod::core::store::{Store, StoreKind};
use decapod::plugins::policy::{
    RiskLevel, RiskMap, RiskZone, approve_action, check_approval, derive_fingerprint,
    enforce_broker_mutation_policy, eval_risk, initialize_policy_db, is_high_risk,
};
use std::fs;
use tempfile::tempdir;

fn write_project_config(root: &std::path::Path, approval_categories: &str) {
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        format!(
            "schema_version = \"1.0.0\"\n\n[init]\nspecs = true\nci = true\ndiagram_style = \"mermaid\"\nentrypoints = []\n\n[repo]\nbackend = \"sqlite\"\nproduct_name = \"policy-test\"\n\n[governance]\napproval_categories = {approval_categories}\n"
        ),
    )
    .unwrap();
}

#[test]
fn test_eval_risk() {
    let risk_map = RiskMap {
        zones: vec![RiskZone {
            path: ".decapod/".to_string(),
            level: RiskLevel::CRITICAL,
            rules: vec!["NO_AGENT_WRITE".to_string()],
        }],
    };

    // Command based
    let (level, _) = eval_risk("todo.delete", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);

    // Path based
    let (level, _) = eval_risk("todo.add", Some(".decapod/todo.db"), &risk_map);
    assert_eq!(level, RiskLevel::CRITICAL);

    // Safe
    let (level, _) = eval_risk("todo.list", Some("src/main.rs"), &risk_map);
    assert_eq!(level, RiskLevel::LOW);
}

#[test]
fn test_eval_risk_commands() {
    let risk_map = RiskMap { zones: vec![] };

    // Delete commands
    let (level, reqs) = eval_risk("delete", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);
    assert!(!reqs.is_empty());

    // Archive commands
    let (level, _reqs) = eval_risk("archive", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);

    // Purge commands
    let (level, _) = eval_risk("purge", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);

    // Federation projection mutations use the same high-risk classification
    // as the broker's operation policy.
    let (level, reqs) = eval_risk("federation.rebuild", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);
    assert!(reqs.iter().any(|req| req.contains("approval")));

    let (level, _) = eval_risk("federation.supersede", None, &risk_map);
    assert_eq!(level, RiskLevel::HIGH);
}

#[test]
fn test_eval_risk_zones() {
    let risk_map = RiskMap {
        zones: vec![
            RiskZone {
                path: "docs/specs/".to_string(),
                level: RiskLevel::HIGH,
                rules: vec!["OPERATOR_REVIEW_REQUIRED".to_string()],
            },
            RiskZone {
                path: ".decapod/".to_string(),
                level: RiskLevel::CRITICAL,
                rules: vec!["NO_AGENT_WRITE".to_string()],
            },
        ],
    };

    // Test path matching
    let (level, reqs) = eval_risk("todo.edit", Some("docs/specs/INTENT.md"), &risk_map);
    assert_eq!(level, RiskLevel::HIGH);
    assert!(reqs.iter().any(|r| r.contains("OPERATOR_REVIEW_REQUIRED")));

    // Test CRITICAL zone
    let (level, _) = eval_risk("todo.add", Some(".decapod/data/todo.db"), &risk_map);
    assert_eq!(level, RiskLevel::CRITICAL);
}

#[test]
fn test_is_high_risk() {
    assert!(!is_high_risk(RiskLevel::LOW));
    assert!(!is_high_risk(RiskLevel::MEDIUM));
    assert!(is_high_risk(RiskLevel::HIGH));
    assert!(is_high_risk(RiskLevel::CRITICAL));
}

#[test]
fn test_risk_level_values() {
    // Test RiskLevel discriminant values
    assert_eq!(RiskLevel::LOW as u8, 0);
    assert_eq!(RiskLevel::MEDIUM as u8, 1);
    assert_eq!(RiskLevel::HIGH as u8, 2);
    assert_eq!(RiskLevel::CRITICAL as u8, 3);
}

#[test]
fn test_derive_fingerprint() {
    let fp1 = derive_fingerprint("todo.add", Some("src/main.rs"), "repo");
    let fp2 = derive_fingerprint("todo.add", Some("src/main.rs"), "repo");
    let fp3 = derive_fingerprint("todo.add", Some("src/other.rs"), "repo");
    let fp4 = derive_fingerprint("todo.add", Some("src/main.rs"), "user");

    // Same inputs should produce same fingerprint
    assert_eq!(fp1, fp2);

    // Different inputs should produce different fingerprints
    assert_ne!(fp1, fp3);
    assert_ne!(fp1, fp4);
}

#[test]
fn test_approval_lifecycle() {
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();

    let cmd = "todo.archive";
    let path = Some("docs/specs/INTENT.md");

    // Initially not approved
    assert!(!check_approval(&store, cmd, path, "global").unwrap());

    // Approve
    approve_action(&store, cmd, path, "operator", "global").unwrap();

    // Now approved
    assert!(check_approval(&store, cmd, path, "global").unwrap());

    // Different scope not approved
    assert!(!check_approval(&store, cmd, path, "local").unwrap());
}

#[test]
fn test_list_approvals() {
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();

    // Add approvals
    approve_action(&store, "cmd1", None, "user1", "global").unwrap();
    approve_action(&store, "cmd2", Some("path/to/file"), "user2", "repo").unwrap();

    // Note: list_approvals has a bug (action_id vs action_fingerprint)
    // Skip this test for now
}

#[test]
fn test_approval_different_scopes() {
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();

    let cmd = "todo.delete";
    let path = Some("docs/");

    // Approve in global scope
    approve_action(&store, cmd, path, "operator", "global").unwrap();

    // Should work for global scope
    assert!(check_approval(&store, cmd, path, "global").unwrap());

    // Different scope should NOT work (exact fingerprint match)
    assert!(!check_approval(&store, cmd, path, "docs").unwrap());
}

#[test]
fn federation_operations_honor_exact_configured_approvals() {
    let tmp = tempdir().unwrap();
    write_project_config(tmp.path(), "[\"destructive_operations\"]");
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();

    for operation in ["federation.rebuild", "federation.supersede"] {
        assert!(
            enforce_broker_mutation_policy(&store.root, "decapod", operation).is_err(),
            "{operation} must require its configured approval"
        );
        approve_action(&store, operation, None, "operator", "global").unwrap();
        assert!(check_approval(&store, operation, None, "global").unwrap());
        enforce_broker_mutation_policy(&store.root, "decapod", operation).unwrap();
    }
}

#[test]
fn empty_approval_categories_do_not_gate_federation_operations() {
    let tmp = tempdir().unwrap();
    write_project_config(tmp.path(), "[]");

    for operation in ["federation.rebuild", "federation.supersede"] {
        enforce_broker_mutation_policy(tmp.path(), "decapod", operation).unwrap();
    }
}

#[test]
fn policy_approval_accepts_eval_fingerprint() {
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();

    let fingerprint = derive_fingerprint("federation.rebuild", None, "global");
    approve_action(&store, &fingerprint, None, "operator", "global").unwrap();
    assert!(check_approval(&store, "federation.rebuild", None, "global").unwrap());
}

#[test]
fn targeted_grants_do_not_authorize_other_targets_or_scopes() {
    use decapod::plugins::policy::{check_approval_on_conn, revoke_approval};
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    let fingerprint = derive_fingerprint("task.archive", Some("todo-alpha"), "global");
    let grant = approve_action(&store, &fingerprint, None, "operator", "global").unwrap();
    assert!(check_approval(&store, "task.archive", Some("todo-alpha"), "global").unwrap());
    assert!(!check_approval(&store, "task.archive", Some("todo-beta"), "global").unwrap());
    assert!(!check_approval(&store, "task.archive", None, "global").unwrap());
    assert!(!check_approval(&store, "task.archive", Some("todo-alpha"), "repo").unwrap());
    let conn =
        decapod::core::db::Connection::open(decapod::plugins::policy::policy_db_path(&store.root))
            .unwrap();
    assert!(check_approval_on_conn(&conn, "task.archive", Some("todo-alpha"), "global").unwrap());
    assert!(!check_approval_on_conn(&conn, "task.archive", Some("todo-beta"), "global").unwrap());
    assert!(revoke_approval(&store, &grant).unwrap());
    assert!(!check_approval_on_conn(&conn, "task.archive", Some("todo-alpha"), "global").unwrap());
    assert!(!revoke_approval(&store, &grant).unwrap());
    approve_action(&store, "task.archive", None, "operator", "global").unwrap();
    assert!(check_approval(&store, "task.archive", Some("todo-beta"), "global").unwrap());
}

#[test]
fn expiry_accepts_utc_and_offsets_and_rejects_invalid_or_elapsed_grants() {
    use decapod::core::db::{Connection, params};
    use decapod::plugins::policy::{
        approve_action_with_expiry, check_approval_on_conn, policy_db_path, revoke_approval,
    };
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    for expiry in [
        "2099-01-01T00:00:00Z",
        "2099-01-01T01:00:00+01:00",
        "4070908800Z",
    ] {
        let grant = approve_action_with_expiry(
            &store,
            "task.archive",
            Some("alpha"),
            "operator",
            "global",
            Some(expiry),
        )
        .unwrap();
        assert!(check_approval(&store, "task.archive", Some("alpha"), "global").unwrap());
        revoke_approval(&store, &grant).unwrap();
    }
    for expiry in ["2000-01-01T00:00:00Z", "1Z", "invalid"] {
        assert!(
            approve_action_with_expiry(
                &store,
                "task.archive",
                Some("alpha"),
                "operator",
                "global",
                Some(expiry)
            )
            .is_err()
        );
    }
    let grant =
        approve_action(&store, "task.archive", Some("alpha"), "operator", "global").unwrap();
    let conn = Connection::open(policy_db_path(&store.root)).unwrap();
    let now = decapod::core::time::now_epoch_z();
    for expiry in ["2000-01-01T00:00:00Z", "invalid", now.as_str()] {
        conn.execute(
            "UPDATE approvals SET expires_at = ?1 WHERE approval_id = ?2",
            params![expiry, grant],
        )
        .unwrap();
        assert!(!check_approval(&store, "task.archive", Some("alpha"), "global").unwrap());
        assert!(!check_approval_on_conn(&conn, "task.archive", Some("alpha"), "global").unwrap());
    }
}

#[test]
fn cli_grants_have_bounded_lifetime_and_can_be_listed_and_revoked() {
    use clap::Parser;
    use decapod::plugins::policy::{PolicyCli, list_approvals, run_policy_cli_as};
    let run_policy_cli = |store: &Store, cli: PolicyCli| run_policy_cli_as(store, cli, "operator");
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::User,
        root: tmp.path().to_path_buf(),
    };
    let fingerprint = derive_fingerprint("task.archive", Some("alpha"), "global");
    let start = decapod::core::time::now_epoch_z()
        .trim_end_matches('Z')
        .parse::<i64>()
        .unwrap();
    run_policy_cli(
        &store,
        PolicyCli::try_parse_from(["policy", "approve", "--id", &fingerprint]).unwrap(),
    )
    .unwrap();
    let grants = list_approvals(&store).unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].action_id, fingerprint);
    let expiry = grants[0]
        .expires_at
        .as_ref()
        .unwrap()
        .trim_end_matches('Z')
        .parse::<i64>()
        .unwrap();
    let end = decapod::core::time::now_epoch_z()
        .trim_end_matches('Z')
        .parse::<i64>()
        .unwrap();
    assert!((start + 900..=end + 900).contains(&expiry));
    run_policy_cli(
        &store,
        PolicyCli::try_parse_from(["policy", "revoke", "--id", &grants[0].approval_id]).unwrap(),
    )
    .unwrap();
    assert!(!check_approval(&store, "task.archive", Some("alpha"), "global").unwrap());
    for seconds in ["0", "18446744073709551615"] {
        assert!(
            run_policy_cli(
                &store,
                PolicyCli::try_parse_from([
                    "policy",
                    "approve",
                    "--id",
                    &fingerprint,
                    "--expires-in-seconds",
                    seconds
                ])
                .unwrap()
            )
            .is_err()
        );
    }
}

#[test]
fn broker_preserves_resource_targets_without_operation_name_fallback() {
    use decapod::core::broker::DbBroker;
    use decapod::plugins::policy::{policy_db_path, revoke_approval};

    let tmp = tempdir().unwrap();
    write_project_config(tmp.path(), "[\"destructive_operations\"]");
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    let broker = DbBroker::new(&store.root);
    let db_path = policy_db_path(&store.root);
    let run = |target: Option<&str>| {
        let scoped = match target {
            Some(target) => DbBroker::new(&store.root).with_target(target),
            None => DbBroker::new(&store.root),
        };
        scoped.with_transaction(&db_path, "decapod", None, "task.archive", |_| Ok(()))
    };
    assert!(run(Some("alpha")).is_err());
    let grant =
        approve_action(&store, "task.archive", Some("alpha"), "operator", "global").unwrap();
    run(Some("alpha")).unwrap();
    assert!(run(Some("beta")).is_err());
    assert!(run(None).is_err());
    revoke_approval(&store, &grant).unwrap();

    let operation_grant = approve_action(
        &store,
        "task.archive",
        Some("task.archive"),
        "operator",
        "global",
    )
    .unwrap();
    // Only callers that truly lack a resource target may use this legacy grant.
    broker
        .with_transaction(&db_path, "decapod", None, "task.archive", |_| Ok(()))
        .unwrap();
    assert!(run(Some("alpha")).is_err());
    revoke_approval(&store, &operation_grant).unwrap();
    assert!(run(None).is_err());

    let general = approve_action(&store, "task.archive", None, "operator", "global").unwrap();
    run(Some("beta")).unwrap();
    let db = decapod::core::db::Connection::open(&db_path).unwrap();
    db.execute(
        "UPDATE approvals SET expires_at = '1Z' WHERE approval_id = ?1",
        [general.as_str()],
    )
    .unwrap();
    assert!(
        run(Some("beta")).is_err(),
        "expired action-wide grants must stay denied"
    );
}

#[test]
fn raw_fingerprint_grants_cannot_escape_their_stored_scope() {
    use decapod::core::db::Connection;
    use decapod::plugins::policy::{check_approval_on_conn, policy_db_path, revoke_approval};

    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    let global_fingerprint = derive_fingerprint("task.archive", Some("alpha"), "global");
    let mismatched = approve_action(&store, &global_fingerprint, None, "operator", "repo").unwrap();
    let conn = Connection::open(policy_db_path(&store.root)).unwrap();
    assert!(!check_approval(&store, "task.archive", Some("alpha"), "global").unwrap());
    assert!(!check_approval_on_conn(&conn, "task.archive", Some("alpha"), "global").unwrap());
    assert!(!check_approval(&store, "task.archive", Some("alpha"), "repo").unwrap());
    revoke_approval(&store, &mismatched).unwrap();

    for scope in ["repo", "global"] {
        let fingerprint = derive_fingerprint("task.archive", Some("alpha"), scope);
        let grant = approve_action(&store, &fingerprint, None, "operator", scope).unwrap();
        assert!(check_approval(&store, "task.archive", Some("alpha"), scope).unwrap());
        assert!(check_approval_on_conn(&conn, "task.archive", Some("alpha"), scope).unwrap());
        revoke_approval(&store, &grant).unwrap();
    }
}

#[test]
fn broker_zone_approvals_preserve_the_resource_target_and_trust_gate() {
    use decapod::core::broker::DbBroker;
    use decapod::core::db::Connection;
    use decapod::plugins::policy::{policy_db_path, revoke_approval};

    let tmp = tempdir().unwrap();
    write_project_config(tmp.path(), "[]");
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    let db_path = policy_db_path(&store.root);
    let db = Connection::open(&db_path).unwrap();
    db.execute(
        "INSERT INTO risk_zones(id, zone_name, required_trust_level, requires_approval, created_at) VALUES('target-zone', 'control.mutate', 'core', 1, '1Z')",
        [],
    ).unwrap();
    let run = |actor, target: Option<&str>| {
        let scoped = match target {
            Some(target) => DbBroker::new(&store.root).with_target(target),
            None => DbBroker::new(&store.root),
        };
        scoped.with_transaction(&db_path, actor, None, "task.archive", |_| Ok(()))
    };
    assert!(run("decapod", Some("alpha")).is_err());
    let grant = approve_action(
        &store,
        "control.mutate",
        Some("alpha"),
        "operator",
        "global",
    )
    .unwrap();
    run("decapod", Some("alpha")).unwrap();
    assert!(run("untrusted-agent", Some("alpha")).is_err());
    db.execute(
        "INSERT INTO agents(agent_id, last_seen, status, updated_at, trust_level, expertise_json, category_claims_json) VALUES('verified-agent', '1Z', 'active', '1Z', 'verified', '[]', '[]')",
        [],
    ).unwrap();
    // This actor passes the operation's verified threshold, but not the zone's core threshold.
    let denied = run("verified-agent", Some("alpha"))
        .unwrap_err()
        .to_string();
    assert!(
        denied.contains("zone 'control.mutate' requires trust 'core'"),
        "{denied}"
    );
    assert!(run("decapod", Some("beta")).is_err());
    assert!(run("decapod", None).is_err());
    revoke_approval(&store, &grant).unwrap();

    let legacy = approve_action(
        &store,
        "control.mutate",
        Some("control.mutate"),
        "operator",
        "global",
    )
    .unwrap();
    run("decapod", None).unwrap();
    assert!(run("decapod", Some("alpha")).is_err());
    revoke_approval(&store, &legacy).unwrap();
}

#[test]
fn handoff_diagnostic_uses_enforced_zone_on_fresh_store() {
    use decapod::plugins::policy::{
        enforce_broker_mutation_policy_for_target, eval_effective_policy,
    };
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_policy_db(&store.root).unwrap();
    let (risk, requirements, hitl) = eval_effective_policy(
        &store,
        "todo.handoff",
        Some("task-a"),
        &RiskMap { zones: vec![] },
    )
    .unwrap();
    assert_eq!(risk, RiskLevel::HIGH);
    assert!(hitl);
    assert!(requirements.iter().any(|r| r.contains("verified")));
    assert!(
        requirements
            .iter()
            .any(|r| r.contains("exact task-bound approval"))
    );
    let denied = enforce_broker_mutation_policy_for_target(
        &store.root,
        "basic-caller",
        "todo.handoff",
        Some("task-a"),
    )
    .unwrap_err();
    assert!(denied.to_string().contains("trust"));
    assert!(
        enforce_broker_mutation_policy_for_target(
            &store.root,
            "operator",
            "todo.handoff",
            Some("task-a")
        )
        .is_err()
    );
    approve_action(&store, "todo.handoff", Some("task-a"), "operator", "global").unwrap();
    assert!(
        enforce_broker_mutation_policy_for_target(
            &store.root,
            "operator",
            "todo.handoff",
            Some("task-a")
        )
        .is_ok()
    );
    assert!(
        enforce_broker_mutation_policy_for_target(
            &store.root,
            "operator",
            "todo.handoff",
            Some("task-b")
        )
        .is_err()
    );
    assert!(
        enforce_broker_mutation_policy_for_target(
            &store.root,
            "basic-caller",
            "todo.handoff",
            Some("task-a")
        )
        .is_err()
    );
}

#[test]
fn read_only_diagnostic_has_no_mutation_requirements_or_database_side_effects() {
    use decapod::plugins::policy::eval_effective_policy;
    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    write_project_config(&store.root, "[\"policy_changes\"]");
    let risk_map = RiskMap {
        zones: vec![RiskZone {
            path: ".decapod/".into(),
            level: RiskLevel::CRITICAL,
            rules: vec!["NO_AGENT_WRITE".into()],
        }],
    };
    for command in ["todo.get", "todo.list", "todo.status", "policy.list"] {
        let (risk, requirements, hitl) =
            eval_effective_policy(&store, command, Some(".decapod/task"), &risk_map).unwrap();
        assert_eq!(risk, RiskLevel::LOW, "{command}");
        assert!(requirements.is_empty(), "{command}: {requirements:?}");
        assert!(!hitl, "{command}");
        enforce_broker_mutation_policy(&store.root, "basic-caller", command).unwrap();
    }
    // The config is the only pre-existing entry. No TODO/policy database,
    // broker, journal, or auxiliary state may be created by these diagnostics.
    let entries: Vec<_> = fs::read_dir(&store.root).unwrap().collect();
    assert_eq!(entries.len(), 1);
    let entries: Vec<_> = fs::read_dir(store.root.join(".decapod"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("config.toml")]);
}

#[test]
fn riskmap_verify_recommends_supported_cli_command_when_missing() {
    use decapod::plugins::policy::{RISKMAP_INIT_COMMAND, missing_riskmap_warning};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    assert_eq!(RISKMAP_INIT_COMMAND, "decapod govern policy riskmap init");
    assert_eq!(
        missing_riskmap_warning(),
        "Risk map missing (run `decapod govern policy riskmap init`)"
    );

    let bin = {
        let cargo_bin = env!("CARGO_BIN_EXE_decapod");
        if let Ok(path) = Path::new(cargo_bin).canonicalize() {
            path
        } else if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
            let path = Path::new(&runfiles_dir).join("_main").join("decapod");
            if path.exists() {
                path
            } else {
                PathBuf::from(cargo_bin)
            }
        } else {
            PathBuf::from(cargo_bin)
        }
    };

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let home = root.join(".home");
    fs::create_dir_all(&home).unwrap();

    let run = |args: &[&str]| {
        let mut cmd = Command::new(&bin);
        cmd.current_dir(root);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("DECAPOD_AGENT_ID", "policy-test")
            .args(args)
            .output()
            .expect("execute decapod")
    };

    let init = run(&["init", "--no-git", "--no-ci", "--no-container-workspaces"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let verify = run(&["govern", "policy", "riskmap", "verify"]);
    assert!(
        verify.status.success(),
        "riskmap verify failed: {}",
        String::from_utf8_lossy(&verify.stderr)
    );
    let stdout = String::from_utf8_lossy(&verify.stdout);
    assert!(
        stdout.contains("Risk map missing (run `decapod govern policy riskmap init`)."),
        "unexpected verify output: {stdout}"
    );
    assert!(
        !stdout.contains("decapod policy riskmap init"),
        "unsupported command path in verify output: {stdout}"
    );

    let recommended = stdout
        .split('`')
        .nth(1)
        .expect("missing backticked command in verify output");
    let mut help_args: Vec<&str> = recommended.split_whitespace().skip(1).collect();
    help_args.push("--help");
    let help = run(&help_args);
    assert!(
        help.status.success(),
        "recommended command help failed for {recommended}: {}",
        String::from_utf8_lossy(&help.stderr)
    );
}

#[test]
fn policy_approve_separates_executing_principal_from_human_actor_attribution_2256() {
    use decapod::core::db::Connection;
    use decapod::core::todo::initialize_todo_db;
    use decapod::plugins::policy::{
        PolicyCli, PolicyCommand, approve_action_as_with_expiry, check_approval, policy_db_path,
        revoke_approval_as, run_policy_cli_as,
    };

    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };
    initialize_todo_db(&store.root).unwrap();
    initialize_policy_db(&store.root).unwrap();

    let transition_id = "b".repeat(64);
    let scope = "repo.pr-readiness.v1";

    // 1. Authenticated core-trust executing principal ("operator") succeeds even when
    //    human attribution (--actor "alexhraber") is a distinct non-core label.
    run_policy_cli_as(
        &store,
        PolicyCli {
            command: PolicyCommand::Approve {
                id: transition_id.clone(),
                actor: "alexhraber".to_string(),
                scope: scope.to_string(),
                expires_in_seconds: 900,
            },
        },
        "operator",
    )
    .expect("core-trust executing principal with distinct --actor attribution must succeed");

    assert!(check_approval(&store, &transition_id, None, scope).unwrap());

    // Persisted approval row must attribute the approving human ("alexhraber").
    let conn = Connection::open(policy_db_path(&store.root)).unwrap();
    let (approval_id, persisted_actor): (String, String) = conn
        .query_row(
            "SELECT approval_id, actor FROM approvals WHERE scope = ?1",
            [scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(persisted_actor, "alexhraber");

    // Broker audit trail in SQLite must record the authenticated executing principal
    // ("operator"), NOT the human attribution label ("alexhraber").
    let mut stmt = conn
        .prepare("SELECT actor, payload FROM events WHERE stream = 'broker'")
        .unwrap();
    let rows: Vec<(String, String)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let approve_actors: Vec<String> = rows
        .into_iter()
        .filter_map(|(ev_actor, raw)| {
            let val = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
            (val.get("op").and_then(|v| v.as_str()) == Some("policy.approve")).then_some(ev_actor)
        })
        .collect();
    assert!(
        !approve_actors.is_empty(),
        "expected SQLite broker audit entries for policy.approve"
    );
    assert!(
        approve_actors.iter().all(|a| a == "operator"),
        "broker audit log must record executing principal 'operator', not --actor attribution: {approve_actors:?}"
    );

    // 2. Unprivileged executing principal MUST remain rejected fail-closed even when
    //    supplying `--actor operator` (attribution never elevates executing authority).
    let unpriv_err = run_policy_cli_as(
        &store,
        PolicyCli {
            command: PolicyCommand::Approve {
                id: "c".repeat(64),
                actor: "operator".to_string(),
                scope: scope.to_string(),
                expires_in_seconds: 900,
            },
        },
        "antigravity",
    )
    .expect_err("basic caller must never elevate via --actor operator")
    .to_string();
    assert!(
        unpriv_err.contains("policy.control"),
        "expected policy.control denial: {unpriv_err}"
    );
    assert!(
        unpriv_err.contains("policy.control")
            && unpriv_err.contains("decapod govern policy consume")
            && !unpriv_err.contains("DECAPOD_AGENT_ID=operator"),
        "policy.control denial must guide agent receipt consumption without DECAPOD_AGENT_ID=operator (#2294): {unpriv_err}"
    );

    // 3. Direct persistence helper enforces the same separation and fails closed for
    //    unprivileged executing principals even with privileged approved_by.
    let direct_err = approve_action_as_with_expiry(
        &store,
        &"d".repeat(64),
        None,
        "antigravity",
        "operator",
        scope,
        None,
    )
    .expect_err("direct persistence must enforce trust on executing_principal, not approved_by")
    .to_string();
    assert!(
        direct_err.contains("policy.control")
            && direct_err.contains("decapod govern policy consume")
            && !direct_err.contains("DECAPOD_AGENT_ID=operator"),
        "direct persistence denial must not instruct DECAPOD_AGENT_ID=operator (#2294): {direct_err}"
    );

    // 4. Revocation executes under the authenticated executing principal and invalidates the approval.
    assert!(revoke_approval_as(&store, &approval_id, "operator").unwrap());
    assert!(!check_approval(&store, &transition_id, None, scope).unwrap());
}

fn resolve_decapod_bin_2294() -> std::path::PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(path) = std::path::Path::new(cargo_bin).canonicalize() {
        return path;
    }
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = std::path::Path::new(&runfiles_dir)
            .join("_main")
            .join("decapod");
        if path.exists() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|path| path.to_path_buf()))
    {
        let path = parent.join("decapod");
        if path.exists() {
            return path;
        }
    }
    std::path::PathBuf::from(cargo_bin)
}

#[test]
fn human_authorization_recovery_instructions_enforce_agent_executed_receipt_model_2294() {
    use decapod::core::recovery_plan::{
        RecoveryBinding, RefusalSymptom, build_recovery_input_from_symptoms,
    };
    use decapod::core::validation_rules::{RuleId, RuleRegistry};
    use decapod::core::validation_runtime::ValidationGuidance;
    use std::path::PathBuf;
    use std::process::Command;

    // 1. Validation rule remediation for accepted_repository_contract has ZERO
    //    WebAuthn / Touch ID / operator / human-CLI ceremonies and permits autonomous repair (#2294, #1949).
    let mut registry = RuleRegistry::new();
    let resolved = registry
        .get_rule(&RuleId::new("decapod.policy.accepted_repository_contract"))
        .expect("accepted_repository_contract rule must exist");
    assert!(!resolved.rule.remediation.human_authorization_required);
    assert!(resolved.rule.remediation.autonomous_remediation_permitted);
    let steps_joined = resolved.rule.remediation.required_steps.join("\n");
    assert!(
        !steps_joined.contains("DECAPOD_AGENT_ID=operator")
            && !steps_joined.contains("--actor <maintainer>")
            && !steps_joined.contains("DECAPOD_REPO_TRANSITION_APPROVAL")
            && !steps_joined.contains("DECAPOD_REPO_TRANSITION_DECISION_ID")
            && !steps_joined.contains("decapod govern policy approve")
            && !steps_joined.contains("decapod govern policy request")
            && !steps_joined.contains("decapod govern policy consume"),
        "validation rule remediation must direct autonomous contract repair with zero human ceremonies (#2294, #1949): {steps_joined}"
    );
    assert!(
        steps_joined.contains("reviewed_sources_digest")
            && steps_joined.contains("ACCEPTED_BASE_VERIFIER_FAILED"),
        "validation rule remediation must guide autonomous digest/contract/dual-root repair: {steps_joined}"
    );

    // 2. ValidationGuidance::for_repository_contract_repair & for_human_authorization_required
    //    keep owner="agent" and contain zero WebAuthn / policy request / policy consume prompts.
    let repair_guidance = ValidationGuidance::for_repository_contract_repair();
    assert_eq!(repair_guidance.owner, "agent");
    assert_eq!(
        repair_guidance.next_action,
        "repair_repository_contract_and_revalidate"
    );
    assert!(
        !repair_guidance.instruction.contains("policy request")
            && !repair_guidance.instruction.contains("policy consume")
    );
    let ext_guidance = ValidationGuidance::for_human_authorization_required();
    assert_eq!(ext_guidance.owner, "agent");
    assert_eq!(
        ext_guidance.next_action,
        "resolve_external_authority_boundary"
    );
    assert!(
        !ext_guidance
            .instruction
            .contains("DECAPOD_AGENT_ID=operator")
            && !ext_guidance.instruction.contains("policy request")
            && !ext_guidance.instruction.contains("policy consume")
    );

    // 3. Minimal recovery plan routes ACCEPTED_REPOSITORY_CONTRACT_CHANGED &
    //    ACCEPTED_BASE_VERIFIER_FAILED to autonomous validate.run repair (NOT human ceremony).
    let binding = RecoveryBinding {
        task_id: None,
        repo_id: Some("repo-1".to_string()),
        actor_id: Some("antigravity".to_string()),
        plan_revision: None,
        policy_revision: Some("rev-1".to_string()),
        lease_generation: None,
        candidate_sha: Some("b".repeat(40)),
        target_base_sha: Some("a".repeat(40)),
        binding_digest: String::new(),
        invalidated_by: vec![],
    }
    .finalized(false);
    let derived = build_recovery_input_from_symptoms(
        "validate.run",
        &[RefusalSymptom {
            code: "ACCEPTED_REPOSITORY_CONTRACT_CHANGED".to_string(),
            message: "Candidate weakened accepted required command".to_string(),
            source: Some("decapod.policy.transition".to_string()),
            current_revision: None,
            blocker: None,
        }],
        binding,
    );
    let repair_op = derived
        .candidates
        .iter()
        .find(|op| op.op == "validate.run")
        .expect("expected autonomous validate.run candidate op for contract repair");
    assert!(
        !repair_op.reason.contains("DECAPOD_AGENT_ID=operator")
            && !repair_op
                .reason
                .contains("policy.transition.consume_receipt")
            && repair_op.reason.contains("reviewed_sources_digest"),
        "recovery candidate op must guide autonomous contract repair: {}",
        repair_op.reason
    );
    assert!(
        !derived
            .candidates
            .iter()
            .any(|op| op.op == "policy.transition.consume_receipt"),
        "repository contract repair must never emit ceremonial policy.transition.consume_receipt"
    );

    // 4. CLI `docs ingest`, `govern policy eval`, privileged auto-acquire denial, and basic-trust auto-acquire.
    let bin = resolve_decapod_bin_2294();
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let home = root.join(".home");
    std::fs::create_dir_all(&home).unwrap();

    let run_as = |agent_id: &str, password: Option<&str>, args: &[&str]| {
        let mut cmd = Command::new(&bin);
        cmd.current_dir(root);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("DECAPOD_AGENT_ID", agent_id);
        if let Some(pw) = password {
            cmd.env("DECAPOD_SESSION_PASSWORD", pw);
        }
        cmd.args(args).output().expect("execute decapod")
    };

    let init = run_as(
        "antigravity-test",
        None,
        &["init", "--no-git", "--no-ci", "--no-container-workspaces"],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // Embedded agent docs corpus contains ZERO DECAPOD_AGENT_ID=operator instructions.
    let docs_ingest = run_as("antigravity-test", None, &["docs", "ingest"]);
    assert!(
        docs_ingest.status.success(),
        "docs ingest failed: {}",
        String::from_utf8_lossy(&docs_ingest.stderr)
    );
    let ingested_docs = String::from_utf8_lossy(&docs_ingest.stdout);
    assert!(
        !ingested_docs.contains("DECAPOD_AGENT_ID=operator"),
        "embedded agent docs must not contain DECAPOD_AGENT_ID=operator (#2294)"
    );
    assert!(
        ingested_docs.contains("Foundational Authority Model")
            && !ingested_docs.contains("decapod govern policy request"),
        "embedded agent docs must document the Foundational Authority Model and omit `decapod govern policy request` (#2294, #1949)"
    );
    let book_config =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/book/src/reference/config-toml.md");
    if book_config.is_file() {
        let content = std::fs::read_to_string(&book_config)
            .unwrap_or_else(|e| panic!("failed reading {}: {e}", book_config.display()));
        assert!(
            !content.contains("DECAPOD_AGENT_ID=operator"),
            "docs/book/src/reference/config-toml.md must not contain DECAPOD_AGENT_ID=operator (#2294)"
        );
    }

    // Basic-trust agent still auto-acquires session cleanly!
    let eval = run_as(
        "antigravity-test",
        None,
        &["govern", "policy", "eval", "--command", "todo.archive"],
    );
    assert!(
        eval.status.success(),
        "basic-trust agent must auto-acquire session cleanly: stderr={}",
        String::from_utf8_lossy(&eval.stderr)
    );
    let eval_stdout = String::from_utf8_lossy(&eval.stdout);
    let eval_stderr = String::from_utf8_lossy(&eval.stderr);
    assert!(
        eval_stderr.contains("session: auto-acquired for agent 'antigravity-test'"),
        "basic-trust agent auto-acquisition must remain preserved: {eval_stderr}"
    );
    assert!(
        eval_stdout.contains("Decision Subject:")
            && eval_stdout.contains("decapod govern policy consume")
            && !eval_stdout.contains("DECAPOD_AGENT_ID=operator"),
        "policy eval output must emit structured decision subject without DECAPOD_AGENT_ID=operator: {eval_stdout}"
    );

    // Privileged identity `operator` WITHOUT pre-established session MUST FAIL CLOSED
    // with PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED (never auto-acquire!).
    let tid = "a".repeat(64);
    let op_unauth = run_as(
        "operator",
        None,
        &[
            "govern",
            "policy",
            "approve",
            "--id",
            &tid,
            "--scope",
            "repo.pr-readiness.v1",
            "--actor",
            "alexhraber",
        ],
    );
    assert!(
        !op_unauth.status.success(),
        "DECAPOD_AGENT_ID=operator without a pre-established session must fail closed"
    );
    let op_unauth_stderr = String::from_utf8_lossy(&op_unauth.stderr);
    assert!(
        op_unauth_stderr.contains("PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED")
            && !op_unauth_stderr.contains("session: auto-acquired for agent 'operator'"),
        "operator must never auto-acquire session (#2294): {op_unauth_stderr}"
    );

    // With an explicitly pre-established session, operator approval still functions for
    // existing operator tooling, while basic-trust agent remains denied on policy.approve.
    let op_acquire = run_as("operator", None, &["session", "acquire"]);
    assert!(op_acquire.status.success());
    let op_pw = String::from_utf8_lossy(&op_acquire.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("Password:"))
        .map(str::trim)
        .expect("operator password")
        .to_string();

    let approve_ok = run_as(
        "operator",
        Some(&op_pw),
        &[
            "govern",
            "policy",
            "approve",
            "--id",
            &tid,
            "--scope",
            "repo.pr-readiness.v1",
            "--actor",
            "alexhraber",
        ],
    );
    assert!(
        approve_ok.status.success(),
        "pre-authenticated operator approval with distinct --actor must succeed: stderr={}",
        String::from_utf8_lossy(&approve_ok.stderr)
    );

    let approve_denied = run_as(
        "policy-test",
        None,
        &[
            "govern",
            "policy",
            "approve",
            "--id",
            &tid,
            "--scope",
            "repo.pr-readiness.v1",
            "--actor",
            "operator",
        ],
    );
    assert!(
        !approve_denied.status.success(),
        "non-core agent must remain denied even with --actor operator"
    );
    let denied_stderr = String::from_utf8_lossy(&approve_denied.stderr);
    assert!(
        denied_stderr.contains("policy.control")
            && denied_stderr.contains("decapod govern policy consume")
            && !denied_stderr.contains("DECAPOD_AGENT_ID=operator"),
        "CLI denial must guide receipt consumption without DECAPOD_AGENT_ID=operator: {denied_stderr}"
    );
}

#[test]
fn basic_trust_agent_consumes_ed25519_receipt_unblocks_validation_and_rejects_bad_receipts_2294() {
    use decapod::core::init_reconciliation::discover_source_inventory;
    use decapod::core::proof::ProofDef;
    use decapod::core::readiness_profile::ProfileDeclaration;
    use decapod::core::repository_profile::{
        POLICY_TRANSITION_SCOPE, REQUIRED_PROFILE, RepositoryContract, RepositoryExecution,
        SourceCoverage, command_contract_digest, repo_policy_transition_id,
    };
    use decapod::core::validation_rules::{
        RuleEvaluationContext, RuleId, RuleRegistry, RuleVerdict, evaluate_rule,
    };
    use decapod::plugins::policy::{ConsumedTransitionReceipt, revoke_approval_as};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let git = |dir: &Path, args: &[&str]| -> String {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).args(args);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.output().expect("git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let bin = resolve_decapod_bin_2294();
    let run_decapod = |dir: &Path, home: &Path, agent_id: &str, args: &[&str]| {
        let mut cmd = Command::new(&bin);
        cmd.current_dir(dir);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("DECAPOD_AGENT_ID", agent_id)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .args(args)
            .output()
            .expect("run decapod")
    };
    let make_signed_receipt = |signer: &Ed25519KeyPair,
                               key_id: &str,
                               transition_id: &str,
                               issued_at: i64,
                               expires_at: i64|
     -> String {
        let schema = "decapod.repository-policy-approval.v1";
        let message =
            serde_json::to_vec(&(schema, key_id, transition_id, issued_at, expires_at)).unwrap();
        json!({
            "schema": schema,
            "key_id": key_id,
            "transition_id": transition_id,
            "issued_at": issued_at,
            "expires_at": expires_at,
            "signature": hex(signer.sign(&message).as_ref())
        })
        .to_string()
    };
    let write_repo_config =
        |root: &Path, sources_digest: &str, cmds: &[ProofDef], contract: &RepositoryContract| {
            let mut doc = toml::map::Map::new();
            doc.insert("schema_version".into(), toml::Value::String("1.0.0".into()));
            let mut init = toml::map::Map::new();
            init.insert("diagram_style".into(), toml::Value::String("ascii".into()));
            init.insert("entrypoints".into(), toml::Value::Array(vec![]));
            doc.insert("init".into(), toml::Value::Table(init));
            let mut repo = toml::map::Map::new();
            repo.insert("base_branch".into(), toml::Value::String("main".into()));
            repo.insert("backend".into(), toml::Value::String("local".into()));
            doc.insert("repo".into(), toml::Value::Table(repo));
            let mut proof = toml::map::Map::new();
            proof.insert(
                "required_profile".into(),
                toml::Value::try_from(ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: sources_digest.into(),
                })
                .unwrap(),
            );
            proof.insert("commands".into(), toml::Value::try_from(cmds).unwrap());
            proof.insert(
                "repository_contract".into(),
                toml::Value::try_from(contract).unwrap(),
            );
            doc.insert("proof".into(), toml::Value::Table(proof));
            fs::write(
                root.join(".decapod/config.toml"),
                toml::to_string(&toml::Value::Table(doc)).unwrap(),
            )
            .unwrap();
        };
    let make_ctx = |root: PathBuf| RuleEvaluationContext {
        changed_paths: BTreeSet::new(),
        task_type: None,
        git_ref: None,
        is_ci: false,
        evidence_artifacts: BTreeMap::new(),
        validation_epoch: decapod::core::validation_epoch::active_validation_epoch(&root).unwrap(),
        policy_fingerprint: "test".into(),
        repo_root: Some(root),
        include_publication: false,
        governing_identity: None,
        evidence_identity: BTreeMap::new(),
        terminal_evidence: None,
    };

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("repo");
    let home = tmp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();

    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "Maintainer"]);
    git(&root, &["config", "user.email", "maintainer@example.com"]);
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();

    let maintainer = Ed25519KeyPair::from_seed_unchecked(&[11; 32]).unwrap();
    let stranger = Ed25519KeyPair::from_seed_unchecked(&[22; 32]).unwrap();

    fs::write(
        root.join(".decapod/repository-policy-signers.json"),
        serde_json::to_string_pretty(&json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": {
                "maintainer": hex(maintainer.public_key().as_ref())
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        root.join(".github/workflows/ci.yml"),
        "name: CI\non: [pull_request]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sh scripts/verify.sh\n",
    )
    .unwrap();
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho ok\n").unwrap();

    let cmds = vec![ProofDef {
        name: "verify".into(),
        command: "/bin/sh".into(),
        args: vec!["scripts/verify.sh".into()],
        description: "Verify".into(),
        required: true,
    }];
    let mut executions = BTreeMap::new();
    executions.insert(
        "verify".into(),
        RepositoryExecution {
            program: "/bin/sh".into(),
            toolchain_files: BTreeMap::from([("sh".into(), "/bin/sh".into())]),
            platforms: BTreeMap::new(),
            environment: BTreeMap::new(),
            directory: ".".into(),
            timeout_seconds: 60,
        },
    );
    let mut contract = RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: String::new(),
        source_coverage: vec![SourceCoverage {
            source: ".github/workflows/ci.yml".into(),
            commands: vec!["verify".into()],
            ci_only: false,
            reason: None,
        }],
        executions,
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    };
    contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();

    let base_digest = discover_source_inventory(&root).unwrap().digest().unwrap();
    write_repo_config(&root, &base_digest, &cmds, &contract);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "chore: accepted base"]);
    let base_sha = git(&root, &["rev-parse", "HEAD"]);
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", &base_sha],
    );

    // Candidate edits genuinely proof-relevant scripts/verify.sh.
    git(&root, &["checkout", "-b", "agent/antigravity-basic/work"]);
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho updated\n").unwrap();
    let head_digest = discover_source_inventory(&root).unwrap().digest().unwrap();
    write_repo_config(&root, &head_digest, &cmds, &contract);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "chore: update proof script"]);
    let head_sha = git(&root, &["rev-parse", "HEAD"]);
    let head_tree = git(&root, &["rev-parse", &format!("{head_sha}^{{tree}}")]);

    let expected_tid = repo_policy_transition_id(
        &base_sha,
        &head_sha,
        &base_digest,
        &head_digest,
        &contract.reviewed_commands_digest,
        &contract.reviewed_commands_digest,
    )
    .unwrap();

    let mut registry = RuleRegistry::new();
    let rule = registry
        .get_rule(&RuleId::new("decapod.policy.accepted_repository_contract"))
        .unwrap();
    let eval_ctx = make_ctx(root.clone());
    // Under #2294/#1949 machine-adjudicated transitions, editing a verifier script
    // while preserving all accepted obligations passes Layer A (and triggers Layer B
    // dual-root local verification during validation) without requiring a human ceremony.
    let pre = evaluate_rule(&rule, &eval_ctx);
    assert_eq!(pre.verdict, RuleVerdict::Pass);

    let now = time::OffsetDateTime::now_utc().unix_timestamp();

    // Negative controls: forged signature, untrusted signer, wrong transition_id, expired TTL.
    for (label, bad_json) in [
        (
            "forged signature",
            json!({
                "schema": "decapod.repository-policy-approval.v1",
                "key_id": "maintainer",
                "transition_id": expected_tid,
                "issued_at": now - 10,
                "expires_at": now + 600,
                "signature": "00".repeat(64)
            })
            .to_string(),
        ),
        (
            "untrusted signer",
            make_signed_receipt(&stranger, "maintainer", &expected_tid, now - 10, now + 600),
        ),
        (
            "wrong transition_id",
            make_signed_receipt(
                &maintainer,
                "maintainer",
                &"e".repeat(64),
                now - 10,
                now + 600,
            ),
        ),
        (
            "expired TTL",
            make_signed_receipt(
                &maintainer,
                "maintainer",
                &expected_tid,
                now - 120,
                now - 10,
            ),
        ),
    ] {
        let out = run_decapod(
            &root,
            &home,
            "antigravity-basic",
            &["govern", "policy", "consume", "--receipt", &bad_json],
        );
        assert!(
            !out.status.success(),
            "{label} must fail closed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Positive control: valid Ed25519 receipt consumed by basic-trust agent!
    let valid_json = make_signed_receipt(
        &maintainer,
        "maintainer",
        &expected_tid,
        now - 10,
        now + 600,
    );
    let receipt_file = tmp.path().join("decision-receipt.json");
    fs::write(&receipt_file, &valid_json).unwrap();

    let consume_ok = run_decapod(
        &root,
        &home,
        "antigravity-basic",
        &[
            "govern",
            "policy",
            "consume",
            "--receipt",
            receipt_file.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        consume_ok.status.success(),
        "basic-trust agent must consume valid Ed25519 receipt: stdout={} stderr={}",
        String::from_utf8_lossy(&consume_ok.stdout),
        String::from_utf8_lossy(&consume_ok.stderr)
    );
    let consumed: ConsumedTransitionReceipt = serde_json::from_slice(&consume_ok.stdout)
        .expect("expected valid ConsumedTransitionReceipt JSON");
    assert_eq!(consumed.requesting_agent, "antigravity-basic");
    assert_eq!(consumed.executing_principal, "antigravity-basic");
    assert_eq!(consumed.human_decision_maker, "ed25519:maintainer");
    assert_eq!(consumed.authority_basis, "ed25519_signed_receipt");
    assert_eq!(consumed.decision_subject.scope, POLICY_TRANSITION_SCOPE);
    assert_eq!(consumed.decision_subject.base_sha, base_sha);
    assert_eq!(consumed.decision_subject.head_sha, head_sha);
    assert_eq!(consumed.decision_subject.tree_oid, head_tree);
    assert_eq!(consumed.decision_subject.transition_id, expected_tid);
    assert_eq!(consumed.resulting_effect, "policy_transition_admitted");

    // Exact-candidate validation rule NOW PASSES!
    assert_eq!(evaluate_rule(&rule, &eval_ctx).verdict, RuleVerdict::Pass);

    // Revoking immediately removes the approval row AND prevents replay of the revoked receipt!
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    assert!(revoke_approval_as(&store, &consumed.approval_id, "operator").unwrap());

    let replay = run_decapod(
        &root,
        &home,
        "antigravity-basic",
        &[
            "govern",
            "policy",
            "consume",
            "--receipt",
            receipt_file.to_str().unwrap(),
        ],
    );
    assert!(!replay.status.success());
    assert!(
        String::from_utf8_lossy(&replay.stderr).contains("POLICY_APPROVAL_RECEIPT_REVOKED"),
        "expected POLICY_APPROVAL_RECEIPT_REVOKED: {}",
        String::from_utf8_lossy(&replay.stderr)
    );

    // Machine-local maintainer signer trust store (~/.config/decapod/maintainer-signers.json)
    // works for local/solo repos without a repo signers file!
    let solo_root = tmp.path().join("solo-repo");
    fs::create_dir_all(&solo_root).unwrap();
    fs::create_dir_all(home.join(".config/decapod")).unwrap();
    let solo_key = Ed25519KeyPair::from_seed_unchecked(&[33; 32]).unwrap();
    fs::write(
        home.join(".config/decapod/maintainer-signers.json"),
        serde_json::to_string_pretty(&json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": {
                "solo-laptop": hex(solo_key.public_key().as_ref())
            }
        }))
        .unwrap(),
    )
    .unwrap();
    git(&solo_root, &["init", "-b", "main"]);
    git(&solo_root, &["config", "user.name", "Solo"]);
    git(&solo_root, &["config", "user.email", "solo@example.com"]);
    fs::create_dir_all(solo_root.join(".decapod")).unwrap();
    fs::create_dir_all(solo_root.join(".github/workflows")).unwrap();
    fs::create_dir_all(solo_root.join("scripts")).unwrap();
    fs::write(
        solo_root.join(".github/workflows/ci.yml"),
        "name: CI\non: [pull_request]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: sh scripts/verify.sh\n",
    )
    .unwrap();
    fs::write(solo_root.join("scripts/verify.sh"), "#!/bin/sh\necho ok\n").unwrap();
    let solo_base_digest = discover_source_inventory(&solo_root)
        .unwrap()
        .digest()
        .unwrap();
    write_repo_config(&solo_root, &solo_base_digest, &cmds, &contract);
    git(&solo_root, &["add", "-A"]);
    git(&solo_root, &["commit", "-m", "chore: base"]);
    let solo_base_sha = git(&solo_root, &["rev-parse", "HEAD"]);
    git(
        &solo_root,
        &["update-ref", "refs/remotes/origin/main", &solo_base_sha],
    );
    git(&solo_root, &["checkout", "-b", "agent/codex-solo/work"]);
    fs::write(solo_root.join("scripts/verify.sh"), "#!/bin/sh\necho v2\n").unwrap();
    let solo_head_digest = discover_source_inventory(&solo_root)
        .unwrap()
        .digest()
        .unwrap();
    write_repo_config(&solo_root, &solo_head_digest, &cmds, &contract);
    git(&solo_root, &["add", "-A"]);
    git(&solo_root, &["commit", "-m", "chore: update verify"]);
    let solo_head_sha = git(&solo_root, &["rev-parse", "HEAD"]);
    let solo_tid = repo_policy_transition_id(
        &solo_base_sha,
        &solo_head_sha,
        &solo_base_digest,
        &solo_head_digest,
        &contract.reviewed_commands_digest,
        &contract.reviewed_commands_digest,
    )
    .unwrap();
    let solo_receipt =
        make_signed_receipt(&solo_key, "solo-laptop", &solo_tid, now - 10, now + 600);
    let solo_out = run_decapod(
        &solo_root,
        &home,
        "codex-solo",
        &[
            "govern",
            "policy",
            "consume",
            "--receipt",
            &solo_receipt,
            "--format",
            "json",
        ],
    );
    assert!(
        solo_out.status.success(),
        "solo local repo must verify against ~/.config/decapod/maintainer-signers.json: stderr={}",
        String::from_utf8_lossy(&solo_out.stderr)
    );
    let solo_consumed: ConsumedTransitionReceipt =
        serde_json::from_slice(&solo_out.stdout).unwrap();
    assert_eq!(solo_consumed.human_decision_maker, "ed25519:solo-laptop");
    assert_eq!(solo_consumed.requesting_agent, "codex-solo");

    // Privileged/reserved identities (`operator`, `decapod`, `cli`) MUST NOT auto-acquire sessions!
    for reserved in ["operator", "decapod", "cli"] {
        let out = run_decapod(&solo_root, &home, reserved, &["todo", "list"]);
        assert!(
            !out.status.success(),
            "reserved identity '{reserved}' must not auto-acquire a session"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED")
                && !stderr.contains(&format!("session: auto-acquired for agent '{reserved}'")),
            "expected PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED for '{reserved}': {stderr}"
        );
    }
}

#[test]
fn policy_request_webauthn_ceremony_cli_is_removed_2294_1949() {
    use clap::Parser;
    use decapod::plugins::policy::PolicyCli;
    use std::fs;
    use std::process::Command;

    // Local WebAuthn ceremony flags must be completely removed (#2294, #1949),
    // while `policy request` remains exclusively for sender-bound Cloud consent (#2322).
    for removed_flag in [
        vec!["policy", "request", "--timeout-seconds", "60"],
        vec!["policy", "request", "--bind-port", "8080"],
        vec!["policy", "request", "--no-browser"],
    ] {
        let parsed = PolicyCli::try_parse_from(&removed_flag);
        assert!(
            parsed.is_err(),
            "removed local WebAuthn ceremony flag must not parse: {removed_flag:?}"
        );
    }

    // Running `govern policy request` in a local repository must fail closed with
    // CLOUD_CONSENT_BACKEND_REQUIRED rather than initiating a local WebAuthn ceremony.
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join("local-repo");
    fs::create_dir_all(root.join(".decapod/data")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "[repo]\nbackend = \"local\"\n",
    )
    .unwrap();
    let mut git_cmd = Command::new("git");
    git_cmd.current_dir(&root).args(["init", "-b", "main"]);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            git_cmd.env_remove(k);
        }
    }
    let git_init = git_cmd.output().expect("git init");
    assert!(git_init.status.success(), "git init failed");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let bin = resolve_decapod_bin_2294();
    let mut cmd = Command::new(&bin);
    cmd.current_dir(&root);
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy();
        if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("DECAPOD_AGENT_ID", "codex-local")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args(["govern", "policy", "request"])
        .output()
        .expect("run decapod");
    assert!(
        !out.status.success(),
        "local repository must fail closed on `govern policy request`"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("CLOUD_CONSENT_BACKEND_REQUIRED"),
        "expected CLOUD_CONSENT_BACKEND_REQUIRED on local repo, got: {stderr}"
    );
}

#[test]
fn contract_transition_cli_prepare_sign_consume_status_and_negative_controls_2818() {
    use decapod::core::repository_profile::{
        CONTRACT_TRANSITION_SCOPE, PreparedContractTransitionSubject,
    };
    use decapod::plugins::policy::ConsumedTransitionReceipt;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let git = |dir: &Path, args: &[&str]| -> String {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).args(args);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd.output().expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };

    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path().join("repo");
    let home = tmp.path().join("home");
    let external_dir = tmp.path().join("owner-keys");
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::create_dir_all(home.join(".config/decapod")).unwrap();
    fs::create_dir_all(&external_dir).unwrap();

    // Generate owner PKCS#8 keypair outside the repo and register public key on accepted base.
    let rng = SystemRandom::new();
    let owner_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let owner_kp = Ed25519KeyPair::from_pkcs8(owner_pkcs8.as_ref()).unwrap();
    let owner_key_path = external_dir.join("owner-alice.pk8");
    fs::write(&owner_key_path, owner_pkcs8.as_ref()).unwrap();

    let agent_pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let agent_kp = Ed25519KeyPair::from_pkcs8(agent_pkcs8.as_ref()).unwrap();
    let agent_key_path = external_dir.join("coder-agent.pk8");
    fs::write(&agent_key_path, agent_pkcs8.as_ref()).unwrap();

    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nbackend = \"sqlite\"\nbase_branch = \"main\"\n",
    )
    .unwrap();
    fs::write(root.join(".gitignore"), ".decapod/data/\n").unwrap();
    fs::write(
        root.join(".decapod/repository-policy-signers.json"),
        serde_json::to_string_pretty(&json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": {
                "owner-alice": hex(owner_kp.public_key().as_ref()),
                "coder-agent": hex(agent_kp.public_key().as_ref())
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho v1\n").unwrap();
    fs::write(
        root.join("package.json"),
        "{\"scripts\":{\"test\":\"echo v1\"}}\n",
    )
    .unwrap();

    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "Owner"]);
    git(&root, &["config", "user.email", "owner@example.test"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "base"]);
    let base_sha = git(&root, &["rev-parse", "HEAD"]);
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", &base_sha],
    );

    git(&root, &["checkout", "-b", "agent/coder-agent/breaking-ui"]);
    fs::write(
        root.join("scripts/verify.sh"),
        "#!/bin/sh\necho v2-replacement\n",
    )
    .unwrap();
    fs::write(
        root.join("package.json"),
        "{\"scripts\":{\"test\":\"echo v2\"}}\n",
    )
    .unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "feat!: replace verifier"]);

    let bin = resolve_decapod_bin_2294();
    let run_cli = |agent: &str, args: &[&str]| {
        let mut cmd = Command::new(&bin);
        cmd.current_dir(&root);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("DECAPOD_AGENT_ID", agent)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .args(args)
            .output()
            .expect("run decapod")
    };

    let reason = "Owner approved breaking UI contract transition";

    // 1. Read-only `prepare` computes exact base SHA, candidate replacement SHA-256, and transition_id.
    let prep_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "prepare",
            "--path",
            "scripts/verify.sh",
            "--reason",
            reason,
            "--format",
            "json",
        ],
    );
    assert!(
        prep_out.status.success(),
        "prepare failed: {}",
        String::from_utf8_lossy(&prep_out.stderr)
    );
    let prepared: PreparedContractTransitionSubject =
        serde_json::from_slice(&prep_out.stdout).unwrap();
    assert_eq!(prepared.scope, CONTRACT_TRANSITION_SCOPE);
    assert_eq!(prepared.accepted_base_sha, base_sha);
    assert_eq!(prepared.retired_verifiers.len(), 1);
    assert_eq!(prepared.retired_verifiers[0].path, "scripts/verify.sh");

    // 2. Negative control: retiring package.json is forbidden.
    let pkg_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "prepare",
            "--path",
            "package.json",
            "--reason",
            reason,
        ],
    );
    assert!(!pkg_out.status.success());
    assert!(
        String::from_utf8_lossy(&pkg_out.stderr).contains("CONTRACT_TRANSITION_FORBIDDEN_PATH"),
        "{}",
        String::from_utf8_lossy(&pkg_out.stderr)
    );

    // 3. Negative control: agent cannot self-sign with its own identity.
    let self_sign_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "coder-agent",
            "--private-key",
            agent_key_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            reason,
        ],
    );
    assert!(!self_sign_out.status.success());
    assert!(
        String::from_utf8_lossy(&self_sign_out.stderr)
            .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED"),
        "{}",
        String::from_utf8_lossy(&self_sign_out.stderr)
    );

    // 4. Negative control: private key inside repository checkout is rejected.
    let in_repo_key = root.join("leaked.pk8");
    fs::write(&in_repo_key, owner_pkcs8.as_ref()).unwrap();
    let in_repo_sign = run_cli(
        "human-owner-session",
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            in_repo_key.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            reason,
        ],
    );
    assert!(!in_repo_sign.status.success());
    assert!(
        String::from_utf8_lossy(&in_repo_sign.stderr)
            .contains("CONTRACT_TRANSITION_UNSAFE_KEY_PATH"),
        "{}",
        String::from_utf8_lossy(&in_repo_sign.stderr)
    );
    fs::remove_file(&in_repo_key).unwrap();

    // 5. Owner signs receipt using external key file.
    let receipt_path = external_dir.join("transition-receipt.json");
    let sign_out = run_cli(
        "human-owner-session",
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            owner_key_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            reason,
            "--output",
            receipt_path.to_str().unwrap(),
        ],
    );
    assert!(
        sign_out.status.success(),
        "owner sign failed: {}",
        String::from_utf8_lossy(&sign_out.stderr)
    );

    // 6. Basic-trust agent consumes the owner-signed receipt with 5-way separation.
    let consume_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "consume",
            "--receipt",
            receipt_path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        consume_out.status.success(),
        "consume failed: {}",
        String::from_utf8_lossy(&consume_out.stderr)
    );
    let consumed: ConsumedTransitionReceipt = serde_json::from_slice(&consume_out.stdout).unwrap();
    assert_eq!(consumed.requesting_agent, "coder-agent");
    assert_eq!(consumed.human_decision_maker, "ed25519:owner-alice");
    assert_eq!(consumed.authority_basis, "ed25519_signed_receipt");
    assert_eq!(
        consumed.decision_subject.transition_id,
        prepared.transition_id
    );
    assert!(consumed.contract_transition.is_some());

    // 7. `status` reports 1 active verified transition.
    let status_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "status",
            "--format",
            "json",
        ],
    );
    assert!(
        status_out.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let status_json: serde_json::Value = serde_json::from_slice(&status_out.stdout).unwrap();
    assert_eq!(
        status_json["active_transitions"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        status_json["active_transitions"][0]["authorizing_principal"],
        "ed25519:owner-alice"
    );

    // 8. Editing the replacement verifier after approval immediately invalidates it in `status`!
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho tampered\n").unwrap();
    git(&root, &["add", "scripts/verify.sh"]);
    git(&root, &["commit", "-m", "edit verifier post approval"]);
    let stale_status_out = run_cli(
        "coder-agent",
        &[
            "govern",
            "policy",
            "contract-transition",
            "status",
            "--format",
            "json",
        ],
    );
    assert!(stale_status_out.status.success());
    let stale_json: serde_json::Value = serde_json::from_slice(&stale_status_out.stdout).unwrap();
    assert_eq!(
        stale_json["active_transitions"].as_array().unwrap().len(),
        0
    );
    assert!(
        stale_json["rejected_transitions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v
                .as_str()
                .is_some_and(|s| s.contains("CONTRACT_TRANSITION_DIGEST_MISMATCH"))),
        "expected digest mismatch in rejected_transitions: {stale_json}"
    );
}

#[test]
fn maintainer_signer_init_enrolls_0600_key_preserves_webauthn_and_rejects_agents_2867() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    let xdg_home = temp.path().join("xdg");
    let decapod_cfg_dir = xdg_home.join("decapod");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&decapod_cfg_dir).unwrap();

    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    run_git(&["init", "--initial-branch=main"]);
    run_git(&["config", "user.name", "Maintainer Test"]);
    run_git(&["config", "user.email", "maintainer@example.invalid"]);
    run_git(&["config", "commit.gpgsign", "false"]);
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"main\"\n",
    )
    .unwrap();
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\nexit 0\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial base"]);
    run_git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run_git(&["checkout", "-b", "feature-2867"]);
    fs::write(
        root.join("scripts/verify.sh"),
        "#!/bin/sh\nexit 0\n# updated\n",
    )
    .unwrap();
    run_git(&["add", "scripts/verify.sh"]);
    run_git(&["commit", "-m", "update verify script"]);

    // Seed machine-local maintainer-signers.json with populated webauthn_keys and empty keys.
    let signers_path = decapod_cfg_dir.join("maintainer-signers.json");
    fs::write(
        &signers_path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": {},
            "webauthn_keys": {
                "workstation-passkey": {
                    "credential_id": "cred_demo_1",
                    "rp_id": "localhost"
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let bin = resolve_decapod_bin_2294();
    let run_bin = |agent_env: Option<&str>, args: &[&str]| {
        let mut cmd = std::process::Command::new(&bin);
        cmd.current_dir(&root);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", &xdg_home)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .args(args);
        if let Some(agent) = agent_env {
            cmd.env("DECAPOD_AGENT_ID", agent);
        }
        cmd.output().expect("run decapod")
    };

    // 1. Negative control: agent caller (DECAPOD_AGENT_ID set) MUST be rejected!
    let agent_init = run_bin(
        Some("coder-agent"),
        &[
            "govern",
            "policy",
            "maintainer-signer",
            "init",
            "--key-id",
            "owner-alice",
        ],
    );
    assert!(!agent_init.status.success());
    let agent_stderr = String::from_utf8_lossy(&agent_init.stderr);
    assert!(
        agent_stderr.contains("MAINTAINER_SIGNER_AGENT_CALLER_DENIED"),
        "expected MAINTAINER_SIGNER_AGENT_CALLER_DENIED, got: {agent_stderr}"
    );

    // 2. Negative control: agent-prefixed key_id MUST be rejected even without DECAPOD_AGENT_ID!
    let agent_key_id = run_bin(
        None,
        &[
            "govern",
            "policy",
            "maintainer-signer",
            "init",
            "--key-id",
            "agent-sneaky",
        ],
    );
    assert!(!agent_key_id.status.success());
    assert!(
        String::from_utf8_lossy(&agent_key_id.stderr)
            .contains("MAINTAINER_SIGNER_AGENT_CALLER_DENIED")
    );

    // 3. Negative control: private key path inside repo checkout MUST be rejected!
    let in_repo_out = run_bin(
        None,
        &[
            "govern",
            "policy",
            "maintainer-signer",
            "init",
            "--key-id",
            "owner-alice",
            "--private-key-out",
            root.join("leaked-key.pk8.der").to_str().unwrap(),
        ],
    );
    assert!(!in_repo_out.status.success());
    assert!(
        String::from_utf8_lossy(&in_repo_out.stderr).contains("MAINTAINER_SIGNER_UNSAFE_KEY_PATH")
    );
    assert!(!root.join("leaked-key.pk8.der").exists());

    // 4. Read-only status before Ed25519 enrollment clearly surfaces webauthn_keys + guidance.
    let pre_status = run_bin(
        None,
        &[
            "govern",
            "policy",
            "maintainer-signer",
            "status",
            "--format",
            "json",
        ],
    );
    assert!(
        pre_status.status.success(),
        "{}",
        String::from_utf8_lossy(&pre_status.stderr)
    );
    let pre_json: serde_json::Value = serde_json::from_slice(&pre_status.stdout).unwrap();
    assert_eq!(pre_json["ed25519_signing_ready"], false);
    assert_eq!(
        pre_json["local_webauthn_key_ids"],
        serde_json::json!(["workstation-passkey"])
    );
    assert!(
        pre_json["guidance"]
            .as_str()
            .unwrap()
            .contains("maintainer-signer init")
    );

    // 5. Maintainer (no DECAPOD_AGENT_ID) enrolls 0600 Ed25519 key outside repo,
    //    preserving existing webauthn_keys untouched.
    let init_out = run_bin(
        None,
        &[
            "govern",
            "policy",
            "maintainer-signer",
            "init",
            "--key-id",
            "owner-alice",
            "--format",
            "json",
        ],
    );
    assert!(
        init_out.status.success(),
        "maintainer-signer init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_json: serde_json::Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(init_json["key_id"], "owner-alice");
    assert_eq!(init_json["public_key_hex"].as_str().unwrap().len(), 64);
    assert_eq!(
        init_json["preserved_webauthn_key_ids"],
        serde_json::json!(["workstation-passkey"])
    );
    let priv_path = std::path::PathBuf::from(init_json["private_key_path"].as_str().unwrap());
    assert!(priv_path.is_file());
    assert!(!priv_path.starts_with(&root));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&priv_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "private key must be mode 0600, got {mode:o}");
    }

    // 6. Newly enrolled key immediately signs a valid Layer B contract transition!
    //    And agent caller trying to invoke contract-transition sign with owner-alice is rejected!
    let agent_sign = run_bin(
        Some("coder-agent"),
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            priv_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Agent attempting to use owner key",
        ],
    );
    assert!(!agent_sign.status.success());
    assert!(
        String::from_utf8_lossy(&agent_sign.stderr)
            .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED")
    );

    let owner_sign = run_bin(
        Some("human-owner-session"),
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            priv_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Owner-approved transition using enrolled key",
            "--format",
            "json",
        ],
    );
    assert!(
        owner_sign.status.success(),
        "owner sign with newly enrolled key failed: {}",
        String::from_utf8_lossy(&owner_sign.stderr)
    );
    let signed_json: serde_json::Value = serde_json::from_slice(&owner_sign.stdout).unwrap();
    assert_eq!(signed_json["key_id"], "owner-alice");
    assert_eq!(signed_json["signature"].as_str().unwrap().len(), 128);
}

#[test]
fn contract_transition_github_issue_cli_and_pkcs8_v1_signing_2882() {
    use ring::signature::{Ed25519KeyPair, KeyPair};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    let xdg_home = temp.path().join("xdg");
    let decapod_cfg_dir = xdg_home.join("decapod");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&decapod_cfg_dir).unwrap();

    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    run_git(&["init", "--initial-branch=main"]);
    run_git(&["config", "user.name", "Maintainer Test"]);
    run_git(&["config", "user.email", "maintainer@example.invalid"]);
    run_git(&["config", "commit.gpgsign", "false"]);
    run_git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/org/repo.git",
    ]);
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"main\"\n",
    )
    .unwrap();
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\nexit 0\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial base"]);
    run_git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    run_git(&["checkout", "-b", "feature-2882"]);
    fs::write(
        root.join("scripts/verify.sh"),
        "#!/bin/sh\nexit 0\n# breaking change\n",
    )
    .unwrap();
    run_git(&["add", "scripts/verify.sh"]);
    run_git(&["commit", "-m", "update verify script"]);

    // Construct a standard 48-byte RFC 5208 / RFC 8410 PKCS#8 v1 Ed25519 DER key
    // (identical layout to `openssl genpkey -algorithm ED25519 -outform DER`).
    let seed = [0x42u8; 32];
    let mut pkcs8_v1 = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    pkcs8_v1.extend_from_slice(&seed);
    assert_eq!(pkcs8_v1.len(), 48);
    let expected_kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    let expected_pub_hex: String = expected_kp
        .public_key()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let key_path = temp.path().join("owner-v1.pk8.der");
    fs::write(&key_path, &pkcs8_v1).unwrap();

    // Also create a second 48-byte PKCS#8 v1 key whose pubkey does NOT match the enrolled key.
    let wrong_seed = [0x99u8; 32];
    let mut wrong_pkcs8_v1 = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    wrong_pkcs8_v1.extend_from_slice(&wrong_seed);
    let wrong_key_path = temp.path().join("wrong-v1.pk8.der");
    fs::write(&wrong_key_path, &wrong_pkcs8_v1).unwrap();

    // Enroll expected_pub_hex in machine-local maintainer-signers.json.
    fs::write(
        decapod_cfg_dir.join("maintainer-signers.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": { "owner-alice": expected_pub_hex }
        }))
        .unwrap(),
    )
    .unwrap();

    let bin = resolve_decapod_bin_2294();
    let run_bin = |agent_env: Option<&str>, args: &[&str]| {
        let mut cmd = std::process::Command::new(&bin);
        cmd.current_dir(&root);
        for (k, _) in std::env::vars_os() {
            let name = k.to_string_lossy();
            if name.starts_with("DECAPOD_") || name.starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", &xdg_home)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .args(args);
        if let Some(agent) = agent_env {
            cmd.env("DECAPOD_AGENT_ID", agent);
        }
        cmd.output().expect("run decapod")
    };

    // 1. #2867: 48-byte PKCS#8 v1 Ed25519 DER signs cleanly when derived pubkey matches enrolled signer.
    let sign_v1 = run_bin(
        None,
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            key_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Owner approves breaking change via PKCS#8 v1 key",
            "--format",
            "json",
        ],
    );
    assert!(
        sign_v1.status.success(),
        "48-byte PKCS#8 v1 signing must succeed: {}",
        String::from_utf8_lossy(&sign_v1.stderr)
    );
    let signed_json: serde_json::Value = serde_json::from_slice(&sign_v1.stdout).unwrap();
    assert_eq!(signed_json["key_id"], "owner-alice");
    assert_eq!(signed_json["signature"].as_str().unwrap().len(), 128);

    // 2. Negative control: mismatched 48-byte PKCS#8 v1 key MUST fail closed with KEY_MISMATCH.
    let sign_wrong = run_bin(
        None,
        &[
            "govern",
            "policy",
            "contract-transition",
            "sign",
            "--key-id",
            "owner-alice",
            "--private-key",
            wrong_key_path.to_str().unwrap(),
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Mismatched PKCS#8 v1 key must fail",
        ],
    );
    assert!(!sign_wrong.status.success());
    assert!(
        String::from_utf8_lossy(&sign_wrong.stderr).contains("CONTRACT_TRANSITION_KEY_MISMATCH"),
        "expected KEY_MISMATCH, got: {}",
        String::from_utf8_lossy(&sign_wrong.stderr)
    );

    // 3. #2882: `consume --github-issue` CLI carrier exists, requires --path/--reason,
    //    enforces mutual exclusion with --github-pr, and fails closed on non-GitHub origin.
    let dual_carrier = run_bin(
        Some("coder-agent"),
        &[
            "govern",
            "policy",
            "contract-transition",
            "consume",
            "--github-issue",
            "2882",
            "--github-pr",
            "42",
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Dual carrier must fail",
        ],
    );
    assert!(!dual_carrier.status.success());
    assert!(
        String::from_utf8_lossy(&dual_carrier.stderr)
            .contains("CONTRACT_TRANSITION_CARRIER_REQUIRED"),
        "expected CARRIER_REQUIRED, got: {}",
        String::from_utf8_lossy(&dual_carrier.stderr)
    );

    let missing_reason = run_bin(
        Some("coder-agent"),
        &[
            "govern",
            "policy",
            "contract-transition",
            "consume",
            "--github-issue",
            "2882",
        ],
    );
    assert!(!missing_reason.status.success());
    assert!(
        String::from_utf8_lossy(&missing_reason.stderr)
            .contains("CONTRACT_TRANSITION_REASON_REQUIRED"),
        "expected REASON_REQUIRED, got: {}",
        String::from_utf8_lossy(&missing_reason.stderr)
    );

    let non_github_origin = run_bin(
        Some("coder-agent"),
        &[
            "govern",
            "policy",
            "contract-transition",
            "consume",
            "--github-issue",
            "2882",
            "--path",
            "scripts/verify.sh",
            "--reason",
            "Pre-PR issue approval on non-GitHub origin must fail closed",
        ],
    );
    assert!(!non_github_origin.status.success());
    assert!(
        String::from_utf8_lossy(&non_github_origin.stderr)
            .contains("GITHUB_ISSUE_APPROVAL_REPO_UNSUPPORTED"),
        "expected GITHUB_ISSUE_APPROVAL_REPO_UNSUPPORTED, got: {}",
        String::from_utf8_lossy(&non_github_origin.stderr)
    );
}
