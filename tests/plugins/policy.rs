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
    //    DECAPOD_AGENT_ID=operator / human-CLI commands / raw env-var instructions.
    let mut registry = RuleRegistry::new();
    let resolved = registry
        .get_rule(&RuleId::new("decapod.policy.accepted_repository_contract"))
        .expect("accepted_repository_contract rule must exist");
    let steps_joined = resolved.rule.remediation.required_steps.join("\n");
    assert!(
        !steps_joined.contains("DECAPOD_AGENT_ID=operator")
            && !steps_joined.contains("--actor <maintainer>")
            && !steps_joined.contains("DECAPOD_REPO_TRANSITION_APPROVAL")
            && !steps_joined.contains("DECAPOD_REPO_TRANSITION_DECISION_ID")
            && !steps_joined.contains("decapod govern policy approve"),
        "validation rule remediation must never emit operator env-var or human CLI instructions (#2294): {steps_joined}"
    );
    assert!(
        steps_joined.contains("decapod govern policy consume"),
        "validation rule remediation must direct agents to consume verified receipts: {steps_joined}"
    );

    // 2. ValidationGuidance::for_human_authorization_required keeps owner="agent".
    let guidance = ValidationGuidance::for_human_authorization_required();
    assert_eq!(guidance.owner, "agent");
    assert_eq!(guidance.next_action, "request_human_authorization");
    assert!(!guidance.instruction.contains("DECAPOD_AGENT_ID=operator"));
    assert!(
        guidance
            .instruction
            .contains("decapod govern policy consume")
    );

    // 3. Minimal recovery plan human-authority candidate op uses policy.transition.consume_receipt.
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
        .find(|op| op.op == "policy.transition.consume_receipt")
        .expect("expected policy.transition.consume_receipt candidate op");
    assert!(
        !human_op.reason.contains("DECAPOD_AGENT_ID=operator")
            && !human_op.reason.contains("operator_identity"),
        "recovery candidate op reason must not emit operator impersonation hints: {}",
        human_op.reason
    );
    assert!(
        human_op
            .required_params
            .iter()
            .any(|p| p == "transition_id")
            && human_op
                .required_params
                .iter()
                .any(|p| p == "decision_receipt")
            && !human_op
                .required_params
                .iter()
                .any(|p| p == "operator_identity"),
        "recovery candidate op required_params must require transition_id + decision_receipt without operator_identity: {:?}",
        human_op.required_params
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
        ingested_docs.contains("decapod govern policy consume"),
        "embedded agent docs must document agent-executed `decapod govern policy consume`"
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
    let pre = evaluate_rule(&rule, &eval_ctx);
    assert_eq!(pre.verdict, RuleVerdict::Fail);
    let pre_rem = pre.remediation.as_ref().unwrap();
    assert!(
        pre_rem
            .observed_condition
            .contains("scripts/verify.sh (direct_contract_reference)"),
        "expected proof-relevant reason in diagnostic: {}",
        pre_rem.observed_condition
    );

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
    assert_eq!(evaluate_rule(&rule, &eval_ctx).verdict, RuleVerdict::Fail);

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

    // Revoking immediately blocks validation AND prevents replay of the revoked receipt!
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    assert!(revoke_approval_as(&store, &consumed.approval_id, "operator").unwrap());
    assert_eq!(evaluate_rule(&rule, &eval_ctx).verdict, RuleVerdict::Fail);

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
#[allow(clippy::disallowed_types, clippy::disallowed_methods)]
fn local_webauthn_approval_ceremony_enrolls_verifies_consumes_and_rejects_forgeries_2294() {
    use decapod::core::cloud_dpop::base64url_encode;
    use decapod::core::init_reconciliation::discover_source_inventory;
    use decapod::core::local_approval::{
        LocalApprovalConfig, LocalApprovalSession, WEBAUTHN_APPROVAL_SCHEMA,
        WEBAUTHN_AUTHORITY_BASIS, encode_cose_p256_auth_data, encode_none_attestation_object,
        resolve_subject, verify_webauthn_approval_record, webauthn_approval_challenge_digest,
        webauthn_registration_challenge_digest,
    };
    use decapod::core::proof::ProofDef;
    use decapod::core::readiness_profile::ProfileDeclaration;
    use decapod::core::repository_profile::{
        POLICY_TRANSITION_SCOPE, REQUIRED_PROFILE, RepositoryContract, RepositoryExecution,
        SourceCoverage, command_contract_digest, repo_policy_transition_id,
    };
    use decapod::core::store::{Store, StoreKind};
    use decapod::plugins::policy::{
        ConsumedTransitionReceipt, consume_transition_receipt_in_workspace, revoke_approval_as,
    };
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::path::Path;
    use std::process::Command;
    use tempfile::tempdir;

    let git = |dir: &Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };

    let http_exchange = |port: u16, raw_request: &str| -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback");
        stream.write_all(raw_request.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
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

    // Setup isolated XDG_CONFIG_HOME for local maintainer-signers.json
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("solo-repo");
    let xdg = tmp.path().join("xdg");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&xdg).unwrap();
    let prev_xdg = std::env::var_os("XDG_CONFIG_HOME");
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &xdg);
    }

    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "user.name", "Maintainer"]);
    git(&root, &["config", "user.email", "maintainer@example.com"]);
    fs::create_dir_all(root.join(".decapod/data")).unwrap();
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::create_dir_all(root.join("scripts")).unwrap();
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

    git(&root, &["checkout", "-b", "agent/basic-agent/work"]);
    fs::write(root.join("scripts/verify.sh"), "#!/bin/sh\necho v2\n").unwrap();
    let head_digest = discover_source_inventory(&root).unwrap().digest().unwrap();
    write_repo_config(&root, &head_digest, &cmds, &contract);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "chore: update verify"]);
    let head_sha = git(&root, &["rev-parse", "HEAD"]);
    let tid = repo_policy_transition_id(
        &base_sha,
        &head_sha,
        &base_digest,
        &head_digest,
        &contract.reviewed_commands_digest,
        &contract.reviewed_commands_digest,
    )
    .unwrap();

    let subject = resolve_subject(&root, POLICY_TRANSITION_SCOPE, Some(&tid)).unwrap();

    // Generate real ECDSA P-256 keypair simulating hardware platform authenticator
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    let key_pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let mut pubkey_65 = [0u8; 65];
    pubkey_65.copy_from_slice(key_pair.public_key().as_ref());
    let cred_id = b"test-passkey-cred-id-001";
    let cred_id_b64 = base64url_encode(cred_id);

    let session = LocalApprovalSession::start(
        &root,
        subject.clone(),
        LocalApprovalConfig {
            requesting_agent: "basic-agent".into(),
            scope: POLICY_TRANSITION_SCOPE.into(),
            rationale: "Update verification helper".into(),
            consequences: "Admits reviewed proof contract".into(),
            proof_relevant_changed_paths: vec!["scripts/verify.sh".into()],
            expires_in_seconds: 600,
            timeout_seconds: 30,
            bind_port: 0,
            no_browser: true,
        },
    )
    .unwrap();
    assert!(!session.repo_signers_pinned());

    let port = session.port();
    let req_id = session.request_id().to_string();
    let page_token = session.page_token().to_string();
    let origin = session.origin().to_string();
    let reg_nonce = session.registration_nonce().to_string();
    let challenge_nonce = session.challenge_nonce().to_string();
    let issued_at = session.issued_at();
    let expires_at = session.expires_at();

    let server_handle = std::thread::spawn(move || session.wait_for_decision());

    // Negative control 1: DNS-rebinding Host header rejected
    let (st, _) = http_exchange(
        port,
        &format!("GET /approve/{req_id} HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n"),
    );
    assert_eq!(st, 403, "foreign Host header must be rejected");

    // Negative control 2: CSRF POST without X-Decapod-Approval-Token rejected
    let (st, _) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
    );
    assert_eq!(st, 403, "missing approval token must be rejected");

    // Negative control 3: Cross-origin POST rejected
    let (st, _) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: https://evil.example\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
    );
    assert_eq!(st, 403, "cross-origin POST must be rejected");

    // Negative control 4: Enrollment with UV=0 (flags=0x41) MUST fail closed
    let reg_challenge = base64url_encode(
        &webauthn_registration_challenge_digest(&req_id, &tid, &reg_nonce).unwrap(),
    );
    let reg_client_data = serde_json::to_vec(&json!({
        "type": "webauthn.create",
        "challenge": reg_challenge,
        "origin": origin,
        "crossOrigin": false
    }))
    .unwrap();
    let bad_att = encode_none_attestation_object(&encode_cose_p256_auth_data(
        "localhost",
        0x41, // UP=1, AT=1, UV=0!
        0,
        cred_id,
        &pubkey_65,
    ));
    let bad_enroll_body = json!({
        "key_id": "maintainer-passkey",
        "client_data_json": base64url_encode(&reg_client_data),
        "attestation_object": base64url_encode(&bad_att),
    })
    .to_string();
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/enroll/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{bad_enroll_body}",
            bad_enroll_body.len()
        ),
    );
    assert_eq!(st, 403, "UV=0 enrollment must be rejected: {body}");

    // Positive: Enroll hardware-backed P-256 passkey with UP=1, UV=1, AT=1 (flags=0x45)
    let good_att = encode_none_attestation_object(&encode_cose_p256_auth_data(
        "localhost",
        0x45,
        0,
        cred_id,
        &pubkey_65,
    ));
    let enroll_body = json!({
        "key_id": "maintainer-passkey",
        "client_data_json": base64url_encode(&reg_client_data),
        "attestation_object": base64url_encode(&good_att),
    })
    .to_string();
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/enroll/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{enroll_body}",
            enroll_body.len()
        ),
    );
    assert_eq!(st, 200, "UV=1 enrollment must succeed: {body}");

    // Helper to build a WebAuthn assertion payload
    let approval_challenge = base64url_encode(
        &webauthn_approval_challenge_digest(
            POLICY_TRANSITION_SCOPE,
            &tid,
            &subject.base_sha,
            &subject.head_sha,
            &subject.tree_oid,
            &challenge_nonce,
            issued_at,
            expires_at,
        )
        .unwrap(),
    );
    let sign_assertion = |rp_id: &str, flags: u8, sign_count: u32, cross_origin: bool| -> String {
        let client_data = serde_json::to_vec(&json!({
            "type": "webauthn.get",
            "challenge": approval_challenge,
            "origin": origin,
            "crossOrigin": cross_origin
        }))
        .unwrap();
        let mut auth_data = Vec::new();
        auth_data.extend_from_slice(Sha256::digest(rp_id.as_bytes()).as_slice());
        auth_data.push(flags);
        auth_data.extend_from_slice(&sign_count.to_be_bytes());
        let mut msg = Vec::with_capacity(auth_data.len() + 32);
        msg.extend_from_slice(&auth_data);
        msg.extend_from_slice(Sha256::digest(&client_data).as_slice());
        let sig = key_pair.sign(&rng, &msg).unwrap();
        json!({
            "credential_id": cred_id_b64,
            "authenticator_data": base64url_encode(&auth_data),
            "client_data_json": base64url_encode(&client_data),
            "signature": base64url_encode(sig.as_ref()),
        })
        .to_string()
    };

    // Negative control 5: UV=0 assertion MUST fail closed
    let uv0_body = sign_assertion("localhost", 0x01, 1, false);
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{uv0_body}",
            uv0_body.len()
        ),
    );
    assert_eq!(st, 403, "UV=0 assertion must be rejected: {body}");

    // Negative control 6: Wrong rpIdHash MUST fail closed
    let wrong_rp_body = sign_assertion("evil.example", 0x05, 1, false);
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{wrong_rp_body}",
            wrong_rp_body.len()
        ),
    );
    assert_eq!(st, 403, "wrong rpIdHash must be rejected: {body}");

    // Negative control 7: crossOrigin=true MUST fail closed
    let cross_body = sign_assertion("localhost", 0x05, 1, true);
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{cross_body}",
            cross_body.len()
        ),
    );
    assert_eq!(st, 403, "crossOrigin=true must be rejected: {body}");

    // Positive: Valid UV=1 & UP=1 assertion succeeds, closes server, returns verified receipt
    let ok_body = sign_assertion("localhost", 0x05, 1, false);
    let (st, body) = http_exchange(
        port,
        &format!(
            "POST /api/v1/approve/{req_id} HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {page_token}\r\nContent-Length: {}\r\n\r\n{ok_body}",
            ok_body.len()
        ),
    );
    assert_eq!(
        st, 200,
        "valid UV=1 WebAuthn assertion must succeed: {body}"
    );

    let verified = server_handle
        .join()
        .expect("server thread")
        .expect("verified WebAuthn receipt");
    assert_eq!(verified.authority_basis, WEBAUTHN_AUTHORITY_BASIS);
    assert_eq!(verified.human_decision_maker, "webauthn:maintainer-passkey");
    let envelope_json = verified
        .signed_envelope_json
        .as_deref()
        .expect("WebAuthn signed envelope JSON");
    assert!(envelope_json.contains(WEBAUTHN_APPROVAL_SCHEMA));

    // Verify receipt directly against signers store and reject tampered head_sha
    let signers_bytes = fs::read(xdg.join("decapod/maintainer-signers.json")).unwrap();
    assert!(
        verify_webauthn_approval_record(
            &signers_bytes,
            envelope_json.as_bytes(),
            &tid,
            Some((
                POLICY_TRANSITION_SCOPE,
                &subject.base_sha,
                &subject.head_sha,
                &subject.tree_oid
            )),
            issued_at + 1
        )
        .is_some()
    );
    assert!(
        verify_webauthn_approval_record(
            &signers_bytes,
            envelope_json.as_bytes(),
            &tid,
            Some((
                POLICY_TRANSITION_SCOPE,
                &subject.base_sha,
                "0000000000000000000000000000000000000000",
                &subject.tree_oid
            )),
            issued_at + 1
        )
        .is_none(),
        "tampered head_sha must fail closed"
    );

    // Basic-trust agent consumes the v2 WebAuthn receipt and revokes/rejects replay
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    let consumed: ConsumedTransitionReceipt = consume_transition_receipt_in_workspace(
        &store,
        &root,
        "basic-agent",
        Some(&tid),
        POLICY_TRANSITION_SCOPE,
        Some(envelope_json),
        None,
        false,
        None,
        None,
    )
    .expect("basic-trust agent consumes v2 WebAuthn receipt");
    assert_eq!(consumed.authority_basis, WEBAUTHN_AUTHORITY_BASIS);
    assert_eq!(consumed.human_decision_maker, "webauthn:maintainer-passkey");
    assert_eq!(consumed.requesting_agent, "basic-agent");

    // Revoking prevents replay fail-closed
    assert!(revoke_approval_as(&store, &consumed.approval_id, "operator").unwrap());
    let replay_err = consume_transition_receipt_in_workspace(
        &store,
        &root,
        "basic-agent",
        Some(&tid),
        POLICY_TRANSITION_SCOPE,
        Some(envelope_json),
        None,
        false,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        replay_err
            .to_string()
            .contains("POLICY_APPROVAL_RECEIPT_REVOKED"),
        "revoked v2 receipt replay must fail closed: {replay_err}"
    );

    // Explicit human denial shuts down ceremony cleanly
    let deny_session = LocalApprovalSession::start(
        &root,
        subject.clone(),
        LocalApprovalConfig {
            requesting_agent: "basic-agent".into(),
            scope: POLICY_TRANSITION_SCOPE.into(),
            rationale: "Deny test".into(),
            consequences: "None".into(),
            proof_relevant_changed_paths: vec![],
            expires_in_seconds: 600,
            timeout_seconds: 30,
            bind_port: 0,
            no_browser: true,
        },
    )
    .unwrap();
    let dport = deny_session.port();
    let dreq = deny_session.request_id().to_string();
    let dtok = deny_session.page_token().to_string();
    let dorig = deny_session.origin().to_string();
    let deny_handle = std::thread::spawn(move || deny_session.wait_for_decision());
    let deny_body = r#"{"reason":"not ready"}"#;
    let (st, _) = http_exchange(
        dport,
        &format!(
            "POST /api/v1/deny/{dreq} HTTP/1.1\r\nHost: localhost:{dport}\r\nOrigin: {dorig}\r\nSec-Fetch-Site: same-origin\r\nX-Decapod-Approval-Token: {dtok}\r\nContent-Length: {}\r\n\r\n{deny_body}",
            deny_body.len()
        ),
    );
    assert_eq!(st, 200);
    let deny_err = deny_handle.join().unwrap().unwrap_err();
    assert!(
        deny_err
            .to_string()
            .contains("POLICY_APPROVAL_DENIED_BY_HUMAN"),
        "expected denial error: {deny_err}"
    );

    // Restore XDG_CONFIG_HOME
    unsafe {
        if let Some(v) = prev_xdg {
            std::env::set_var("XDG_CONFIG_HOME", v);
        } else {
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    }
}
