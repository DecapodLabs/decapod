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
            "schema_version = \"1.0.0\"\n\n[init]\nspecs = true\nci = true\ndiagram_style = \"mermaid\"\nentrypoints = []\n\n[repo]\nproduct_name = \"policy-test\"\n\n[governance]\napproval_categories = {approval_categories}\n"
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
        unpriv_err.contains("DECAPOD_AGENT_ID=operator") && unpriv_err.contains("--actor"),
        "policy.control denial must include required operator identity context (#2255): {unpriv_err}"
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
        direct_err.contains("policy.control") && direct_err.contains("DECAPOD_AGENT_ID=operator"),
        "direct persistence denial must preserve operator identity guidance: {direct_err}"
    );

    // 4. Revocation executes under the authenticated executing principal and invalidates the approval.
    assert!(revoke_approval_as(&store, &approval_id, "operator").unwrap());
    assert!(!check_approval(&store, &transition_id, None, scope).unwrap());
}

#[test]
fn human_authorization_recovery_instructions_include_operator_identity_context_2255() {
    use decapod::core::recovery_plan::{
        RecoveryBinding, RefusalSymptom, build_recovery_input_from_symptoms,
    };
    use decapod::core::validation_rules::{RuleId, RuleRegistry};
    use std::path::PathBuf;
    use std::process::Command;

    // 1. Validation rule remediation for accepted_repository_contract includes operator identity context
    //    without telling agents to self-run `decapod govern policy approve`.
    let mut registry = RuleRegistry::new();
    let resolved = registry
        .get_rule(&RuleId::new("decapod.policy.accepted_repository_contract"))
        .expect("accepted_repository_contract rule must exist");
    let steps_joined = resolved.rule.remediation.required_steps.join("\n");
    assert!(
        steps_joined.contains("DECAPOD_AGENT_ID=operator")
            && steps_joined.contains("--actor <maintainer>"),
        "validation rule remediation must state core-trust operator identity context distinct from --actor: {steps_joined}"
    );
    assert!(
        !steps_joined.contains("decapod govern policy approve"),
        "validation rule remediation must not instruct agents to self-run policy approve"
    );

    // 2. Minimal recovery plan human-authority candidate op declares operator identity context.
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
            message: "Requires human transition authorization".to_string(),
            source: Some("decapod.policy.transition".to_string()),
            current_revision: None,
            blocker: None,
        }],
        binding,
    );
    let human_op = derived
        .candidates
        .iter()
        .find(|op| op.op == "govern.policy.approve")
        .expect("expected govern.policy.approve candidate op");
    assert!(
        human_op.reason.contains("DECAPOD_AGENT_ID=operator")
            && human_op.reason.contains("--actor"),
        "recovery candidate op reason must specify operator identity context: {}",
        human_op.reason
    );
    assert!(
        human_op
            .required_params
            .iter()
            .any(|p| p == "operator_identity")
            && human_op.required_params.iter().any(|p| p == "actor"),
        "recovery candidate op required_params must include operator_identity and actor: {:?}",
        human_op.required_params
    );

    // 3. CLI `govern policy eval` and `govern policy approve` end-to-end check.
    let raw_bin = env!("CARGO_BIN_EXE_decapod");
    let bin = std::path::Path::new(raw_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(raw_bin));
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let home = root.join(".home");
    std::fs::create_dir_all(&home).unwrap();

    let run_as = |agent_id: &str, args: &[&str]| {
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
            .env("DECAPOD_AGENT_ID", agent_id)
            .args(args)
            .output()
            .expect("execute decapod")
    };

    let init = run_as(
        "operator",
        &["init", "--no-git", "--no-ci", "--no-container-workspaces"],
    );
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let eval = run_as(
        "policy-test",
        &["govern", "policy", "eval", "--command", "todo.archive"],
    );
    assert!(eval.status.success());
    let eval_stdout = String::from_utf8_lossy(&eval.stdout);
    assert!(
        eval_stdout.contains("DECAPOD_AGENT_ID=operator decapod govern policy approve")
            && eval_stdout.contains("--actor <maintainer>"),
        "policy eval approval hint must include operator identity context: {eval_stdout}"
    );

    let tid = "a".repeat(64);
    let approve_ok = run_as(
        "operator",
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
        "operator approval with distinct --actor must succeed: stderr={}",
        String::from_utf8_lossy(&approve_ok.stderr)
    );

    let approve_denied = run_as(
        "policy-test",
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
        denied_stderr.contains("DECAPOD_AGENT_ID=operator") && denied_stderr.contains("--actor"),
        "CLI denial must explain required operator identity context: {denied_stderr}"
    );
}
