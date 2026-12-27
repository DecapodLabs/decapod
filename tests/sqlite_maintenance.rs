use decapod::core::dactyl::DactylBridge;
use decapod::core::error::{DecapodError, StorageFailureKind};
use fs2::FileExt;
#[cfg(any(target_os = "linux", target_os = "android"))]
use memoria_core::data_handler::RecoveryJournalMode;
use memoria_core::data_handler::{AccessMode, AdapterErrorKind};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::{TempDir, tempdir};

#[path = "support/recovery_filesystem.rs"]
mod recovery_filesystem;

// Resolve the runfiles/Cargo binary before changing into a disposable repo.
fn resolve_decapod_bin() -> PathBuf {
    let binary = Path::new(env!("CARGO_BIN_EXE_decapod"));
    if let Ok(binary) = binary.canonicalize() {
        return binary;
    }
    if let Some(root) = std::env::var_os("RUNFILES_DIR") {
        let binary = Path::new(&root).join("_main/decapod");
        if let Ok(binary) = binary.canonicalize() {
            return binary;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        && let Ok(binary) = parent.join("decapod").canonicalize()
    {
        return binary;
    }
    panic!("actual Decapod test binary is unavailable");
}

// Private fixtures cover default storage. Shared recovery is exercised separately;
// production recovery never chmods an existing installation to proceed.
fn private_recovery_directory() -> TempDir {
    let directory = recovery_filesystem::recovery_fixture_directory();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700))
            .expect("private recovery fixture");
    }
    directory
}

fn open_local(path: &Path, access_mode: AccessMode) -> DactylBridge {
    DactylBridge::open_local(path, access_mode)
        .expect("required native SQLite maintenance capability must be available")
}

#[test]
fn healthy_verification_reports_dactyl_metadata() {
    let directory = tempdir().expect("temporary directory");
    let path = directory.path().join("healthy.db");
    let db = open_local(&path, AccessMode::ReadWrite);
    db.write(
        "create table records (id integer primary key, value text)",
        &[],
    )
    .expect("schema");
    db.write("pragma journal_mode = WAL", &[])
        .expect("WAL mode");
    db.write("pragma user_version = 37", &[])
        .expect("user version");
    db.write("pragma application_id = 4242", &[])
        .expect("application id");
    db.write("insert into records (value) values ('healthy')", &[])
        .expect("application row");

    let report = db.verify_integrity().expect("healthy verification");
    assert_eq!(report.journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(report.user_version, 37);
    assert_eq!(report.application_id, 4242);
}

#[test]
fn online_backup_preserves_wal_data_metadata_and_has_no_sidecars() {
    let directory = tempdir().expect("temporary directory");
    let source_path = directory.path().join("source.db");
    let backup_path = directory.path().join("backup.db");
    let source = open_local(&source_path, AccessMode::ReadWrite);
    source
        .write(
            "create table records (id integer primary key, payload blob)",
            &[],
        )
        .expect("schema");
    source
        .write("pragma journal_mode = WAL", &[])
        .expect("WAL mode");
    source
        .write("pragma user_version = 9", &[])
        .expect("user version");
    source
        .write("pragma application_id = 99", &[])
        .expect("application id");
    source
        .write(
            "insert into records (payload) values (?)",
            &[vec![1_u8, 2, 3].into()],
        )
        .expect("application row");

    let result = source.backup(&backup_path).expect("online backup");
    assert_eq!(result.source_journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(result.destination_journal_mode.to_ascii_lowercase(), "wal");
    assert!(result.bytes > 0);
    assert!(backup_path.is_file());
    assert!(!sidecar(&backup_path, "-wal").exists());
    assert!(!sidecar(&backup_path, "-shm").exists());

    drop(source);
    // A WAL database must be reopened read-write so SQLite can establish its
    // own current sidecars; the backup itself was published without copying
    // source `-wal`/`-shm` files.
    let backup = open_local(&backup_path, AccessMode::ReadWrite);
    let report = backup.verify_integrity().expect("backup verification");
    assert_eq!(report.journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(report.user_version, 9);
    assert_eq!(report.application_id, 99);
    let rows = backup
        .read("select payload from records", &[])
        .expect("backup data");
    assert_eq!(rows.as_slice()[0].get_blob(0).expect("payload"), &[1, 2, 3]);
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn damaged_secondary_index_is_reported_and_explicit_recovery_preserves_data() {
    let directory = private_recovery_directory();
    let source_path = directory.path().join("corrupt.db");
    let archive_path = directory.path().join("corrupt.before-recovery.db");
    let (page_size, root_page) = {
        let db = open_local(&source_path, AccessMode::ReadWrite);
        db.write(
            "create table records (id integer primary key, name text not null, payload blob)",
            &[],
        )
        .expect("schema");
        db.write("create unique index records_name on records(name)", &[])
            .expect("secondary index");
        db.write("pragma journal_mode = WAL", &[])
            .expect("WAL mode");
        db.write("pragma user_version = 9", &[])
            .expect("user version");
        db.write("pragma application_id = 99", &[])
            .expect("application id");
        db.write(
            "insert into records (name, payload) values (?, ?)",
            &["one".into(), vec![1_u8].into()],
        )
        .expect("first row");
        db.write(
            "insert into records (name, payload) values (?, ?)",
            &["two".into(), vec![2_u8].into()],
        )
        .expect("second row");
        db.write("pragma wal_checkpoint(TRUNCATE)", &[])
            .expect("checkpoint");
        let page_size = db
            .read("pragma page_size", &[])
            .expect("page size")
            .as_slice()[0]
            .get_int(0)
            .expect("page size value");
        let root_page = db
            .read(
                "select rootpage from sqlite_schema where type = 'index' and name = 'records_name'",
                &[],
            )
            .expect("index root page")
            .as_slice()[0]
            .get_int(0)
            .expect("root page value");
        (page_size, root_page)
    };

    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&source_path)
        .expect("corruption fixture");
    file.seek(SeekFrom::Start((root_page as u64 - 1) * page_size as u64))
        .expect("index page");
    file.write_all(&[0]).expect("damage index page");
    file.sync_all().expect("sync corruption fixture");
    let damaged_bytes = fs::read(&source_path).expect("read damaged fixture");

    let mut db = open_local(&source_path, AccessMode::ReadWrite);
    let error = db
        .verify_integrity()
        .expect_err("damaged index must fail verification");
    assert_eq!(
        fs::read(&source_path).expect("verification must not repair"),
        damaged_bytes,
        "integrity verification must be read-only"
    );
    assert_eq!(error.storage_failure_kind(), StorageFailureKind::Corrupt);
    match error {
        DecapodError::DactylError(error) => {
            assert_eq!(error.adapter_kind(), Some(AdapterErrorKind::Corrupt));
            assert_eq!(error.adapter_code(), Some("corrupt_database"));
        }
        other => panic!("unexpected corruption error: {other}"),
    }

    let recovered = db
        .recover_from_dump_reload(&archive_path)
        .expect("explicit Dactyl recovery");
    assert_eq!(recovered.journal_mode, RecoveryJournalMode::Delete);
    assert_eq!(recovered.user_version, 9);
    assert_eq!(recovered.application_id, 99);
    assert!(archive_path.is_file());

    let health = db.verify_integrity().expect("recovered verification");
    assert_eq!(health.journal_mode.to_ascii_lowercase(), "delete");
    assert_eq!(health.user_version, 9);
    assert_eq!(health.application_id, 99);
    let rows = db
        .read("select name, payload from records order by id", &[])
        .expect("recovered rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.as_slice()[0].get_str("name").expect("name"), "one");
    assert_eq!(
        rows.as_slice()[1].get_blob("payload").expect("payload"),
        &[2]
    );
    assert!(!sidecar(&source_path, "-wal").exists());
    assert!(!sidecar(&source_path, "-shm").exists());
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn recovery_requires_quiesced_connections_and_preserves_existing_archive() {
    let directory = private_recovery_directory();
    let source_path = directory.path().join("source.db");
    let archive_path = directory.path().join("archive.db");
    let mut primary = open_local(&source_path, AccessMode::ReadWrite);
    primary
        .write("create table records (id integer primary key)", &[])
        .expect("schema");
    let sibling = open_local(&source_path, AccessMode::ReadWrite);
    let error = primary
        .recover_from_dump_reload(&archive_path)
        .expect_err("open sibling must block recovery");
    match error {
        DecapodError::DactylError(error) => {
            assert_eq!(error.adapter_kind(), Some(AdapterErrorKind::Conflict));
            assert_eq!(error.adapter_code(), Some("open_connections"));
        }
        other => panic!("unexpected open-connection error: {other}"),
    }
    drop(sibling);

    fs::write(&archive_path, b"operator-owned archive").expect("archive sentinel");
    let error = primary
        .recover_from_dump_reload(&archive_path)
        .expect_err("existing archive must not be overwritten");
    match error {
        DecapodError::DactylError(error) => {
            assert_eq!(error.adapter_kind(), Some(AdapterErrorKind::Conflict));
            assert_eq!(error.adapter_code(), Some("path_exists"));
        }
        other => panic!("unexpected archive error: {other}"),
    }
    assert_eq!(
        fs::read(&archive_path).expect("archive contents"),
        b"operator-owned archive"
    );
    assert_eq!(
        primary
            .read("select count(*) from records", &[])
            .expect("source remains readable")
            .as_slice()[0]
            .get_int(0)
            .expect("count"),
        0
    );
}

#[test]
fn coordination_contention_is_bounded_and_never_cleans_the_sidecar() {
    let directory = tempdir().expect("temporary directory");
    let source_path = directory.path().join("locked.db");
    let sidecar_path = sidecar(&source_path, ".lock");
    fs::File::create(&source_path).expect("database target");
    let external = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&sidecar_path)
        .expect("sidecar");
    external.lock_exclusive().expect("external lock");

    let error = match DactylBridge::open_local(&source_path, AccessMode::ReadWrite) {
        Ok(_) => panic!("coordination lock should block the bridge"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("STORAGE_LOCK_TIMEOUT"));
    assert_eq!(error.storage_failure_kind(), StorageFailureKind::Contention);
    assert!(sidecar_path.exists());
    external.unlock().expect("unlock sidecar");
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[test]
fn operator_cli_exposes_verify_backup_and_recovery_without_automatic_repair() {
    let tmp = private_recovery_directory();
    let project = tmp.path();
    let executable = resolve_decapod_bin();
    let init = Command::new(&executable)
        .args(["init", "--force", "--backend", "sqlite", "--no-ci"])
        .current_dir(project)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("init");
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let session = Command::new(&executable)
        .args(["session", "acquire"])
        .current_dir(project)
        .env("DECAPOD_AGENT_ID", "maintenance-test")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("session");
    assert!(
        session.status.success(),
        "session failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );
    let password = String::from_utf8_lossy(&session.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("Password: ").map(str::to_owned))
        .expect("session password");

    // macOS temporary directories can have a `/var` -> `/private/var`
    // spelling difference. Dactyl requires the archive and active database to
    // have the same physical parent spelling, so use the resolved data path.
    let data_root = fs::canonicalize(project.join(".decapod/data")).expect("data directory");
    let source_path = data_root.join("decapod.db");
    let db = open_local(&source_path, AccessMode::ReadWrite);
    db.write(
        "create table records (id integer primary key, value text)",
        &[],
    )
    .expect("schema");
    db.write("insert into records (value) values ('operator')", &[])
        .expect("row");
    drop(db);

    let run = |args: &[&str]| {
        Command::new(&executable)
            .args(args)
            .current_dir(project)
            .env("DECAPOD_AGENT_ID", "maintenance-test")
            .env("DECAPOD_SESSION_PASSWORD", &password)
            .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
            .output()
            .expect("maintenance command")
    };

    let verify = run(&["data", "db", "verify"]);
    assert!(
        verify.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&verify.stderr)
    );
    let verify_json: serde_json::Value =
        serde_json::from_slice(&verify.stdout).expect("verify JSON");
    assert_eq!(verify_json["status"], "ok");
    assert_eq!(verify_json["diagnostic_status"], "healthy");
    assert_eq!(verify_json["automatic_repair"], false);

    let verify_alias = run(&["data", "database", "verify"]);
    assert!(
        verify_alias.status.success(),
        "database alias failed: {}",
        String::from_utf8_lossy(&verify_alias.stderr)
    );

    let backup_path = project.join("backup.db");
    let backup = run(&[
        "data",
        "db",
        "backup",
        "--destination",
        backup_path.to_str().expect("backup path"),
    ]);
    assert!(
        backup.status.success(),
        "backup failed: {}",
        String::from_utf8_lossy(&backup.stderr)
    );
    let backup_json: serde_json::Value =
        serde_json::from_slice(&backup.stdout).expect("backup JSON");
    assert_eq!(backup_json["operation"], "backup");
    assert_eq!(backup_json["diagnostic_status"], "healthy");
    assert!(backup_path.is_file());

    let archive_path = data_root.join("recovery-original.db");
    let recovery = run(&[
        "data",
        "db",
        "recover",
        "--preserve-original-at",
        archive_path.to_str().expect("archive path"),
    ]);
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        assert!(!recovery.status.success());
        let json: serde_json::Value =
            serde_json::from_slice(&recovery.stdout).expect("refusal JSON");
        assert_eq!(json["diagnostic_status"], "unsupported");
        assert_eq!(json["failure_code"], "secure_recovery_unsupported");
        assert!(!archive_path.exists());
        let db = open_local(&source_path, AccessMode::ReadOnly);
        assert_eq!(
            db.read("select value from records", &[])
                .unwrap()
                .as_slice()[0]
                .get_str(0)
                .unwrap(),
            "operator"
        );
        return;
    }
    assert!(
        recovery.status.success(),
        "recovery failed: {}",
        String::from_utf8_lossy(&recovery.stderr)
    );
    let recovery_json: serde_json::Value =
        serde_json::from_slice(&recovery.stdout).expect("recovery JSON");
    assert_eq!(recovery_json["operation"], "recovery");
    assert_eq!(recovery_json["diagnostic_status"], "healthy");
    assert_eq!(recovery_json["recovery"]["journal_mode"], "delete");
    assert!(archive_path.is_file());
    assert!(!sidecar(&source_path, "-wal").exists());
    assert!(!sidecar(&source_path, "-shm").exists());
}

#[test]
fn operator_cli_reports_malformed_database_without_repairing_it() {
    let tmp = TempDir::new().expect("temporary project");
    let project = tmp.path();
    let executable = resolve_decapod_bin();
    let init = Command::new(&executable)
        .args(["init", "--force", "--backend", "sqlite", "--no-ci"])
        .current_dir(project)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("init");
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let session = Command::new(&executable)
        .args(["session", "acquire"])
        .current_dir(project)
        .env("DECAPOD_AGENT_ID", "maintenance-corruption-test")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("session");
    assert!(
        session.status.success(),
        "session failed: {}",
        String::from_utf8_lossy(&session.stderr)
    );
    let password = String::from_utf8_lossy(&session.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("Password: ").map(str::to_owned))
        .expect("session password");

    let data_root = fs::canonicalize(project.join(".decapod/data")).expect("data directory");
    let source_path = data_root.join("decapod.db");
    let malformed = b"not a SQLite database";
    fs::write(&source_path, malformed).expect("malformed database");

    let verify = Command::new(&executable)
        .args(["data", "db", "verify"])
        .current_dir(project)
        .env("DECAPOD_AGENT_ID", "maintenance-corruption-test")
        .env("DECAPOD_SESSION_PASSWORD", &password)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("verify");
    assert!(!verify.status.success(), "malformed database must fail");
    let json: serde_json::Value = serde_json::from_slice(&verify.stdout).expect("diagnostic JSON");
    assert_eq!(json["status"], "corrupt");
    assert_eq!(json["diagnostic_status"], "corrupt");
    assert_eq!(json["failure_code"], "malformed_database");
    assert_eq!(json["automatic_repair"], false);
    assert_eq!(json["operator_action_required"], true);
    assert_eq!(
        fs::read(&source_path).expect("database remains unchanged"),
        malformed
    );

    let validation = Command::new(&executable)
        .args(["validate", "--format", "json"])
        .current_dir(project)
        .env("DECAPOD_AGENT_ID", "maintenance-corruption-test")
        .env("DECAPOD_SESSION_PASSWORD", &password)
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .output()
        .expect("ordinary validation");
    assert!(
        !validation.status.success(),
        "ordinary validation must surface malformed storage rather than repair it"
    );
    assert_eq!(
        fs::read(&source_path).expect("validation must not repair the database"),
        malformed
    );
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[test]
fn unsupported_platform_recovery_is_typed_and_preserves_the_original() {
    let directory = private_recovery_directory();
    let source = directory.path().join("source.db");
    let archive = directory.path().join("archive.db");
    let mut db = open_local(&source, AccessMode::ReadWrite);
    db.write("create table keep_original (id integer)", &[])
        .unwrap();
    let before = fs::read(&source).unwrap();
    match db.recover_from_dump_reload(&archive).unwrap_err() {
        DecapodError::DactylError(error) => {
            assert_eq!(error.adapter_kind(), Some(AdapterErrorKind::Capability));
            assert_eq!(error.adapter_code(), Some("secure_recovery_unsupported"));
        }
        other => panic!("unexpected refusal: {other}"),
    }
    assert_eq!(fs::read(&source).unwrap(), before);
    assert!(!archive.exists());
}

struct GovernedRepoFixture {
    _temp: TempDir,
    repo_root: PathBuf,
    xdg_config: PathBuf,
    home_dir: PathBuf,
}

struct ClaimedAgentWorktree {
    agent_id: String,
    password: String,
    worktree_dir: PathBuf,
}

#[test]
fn workspace_diagnostic_uses_accepted_authority_and_preserves_state() {
    use sha2::{Digest, Sha256};
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("diagnostic-alpha", "diagnostic-alpha");
    let beta = fixture.spawn_claimed_agent("diagnostic-beta", "diagnostic-beta");
    let path = alpha.worktree_dir.join(".decapod/config.toml");
    let original = fs::read_to_string(&path).unwrap();
    let proposal = format!(
        "{original}\n[governance.rbac]\nvalidation_bypass_roles = [\"reviewed\"]\n[governance.rbac.actor_roles]\ndiagnostic-alpha = [\"reviewed\"]\ndiagnostic-beta = [\"reviewed\"]\n[extension]\npassword = \"diagnostic-secret-value\"\n"
    );
    fs::write(&path, &proposal).unwrap();
    let diagnose = |agent: &ClaimedAgentWorktree| {
        fixture
            .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
            .args([
                "workspace",
                "diagnose",
                "--json",
                "--offline",
                "--operation",
                "validate.bypass",
            ])
            .output()
            .unwrap()
    };
    let db = fixture.repo_root.join(".decapod/data/decapod.db");
    let before = fs::read(&db).unwrap();
    let first = diagnose(&alpha);
    assert_eq!(
        first.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let a: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(a["schema_version"], "decapod.workspace-diagnostic.v1");
    assert_eq!(a["operation"]["allowed_by_policy"], false);
    assert_eq!(a["candidate_config"]["status"], "proposed");
    assert_eq!(a["publication_readiness"]["can_publish"], false);
    assert_eq!(a["merge_authorized"], false);
    assert!(!String::from_utf8_lossy(&first.stdout).contains("diagnostic-secret-value"));
    assert!(!String::from_utf8_lossy(&first.stdout).contains(&alpha.password));
    assert_eq!(
        fs::read(&db).unwrap(),
        before,
        "read-only diagnostic must not migrate, log, acquire or repair state"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), proposal);
    let b: serde_json::Value = serde_json::from_slice(&diagnose(&beta).stdout).unwrap();
    assert_eq!(
        a["effective_authority"]["digest"],
        b["effective_authority"]["digest"]
    );
    let denied = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "validate",
            "--bypass-validation",
            "--bypass-reason",
            "candidate self-grant must agree with diagnosis",
        ])
        .output()
        .unwrap();
    assert!(!denied.status.success());

    // Accept the exact bounded grant independently on the protected fixture
    // target. The diagnosis and the real mutating endpoint must agree.
    fs::write(fixture.repo_root.join(".decapod/config.toml"), &proposal).unwrap();
    for args in [
        vec!["add", ".decapod/config.toml"],
        vec!["commit", "-m", "fixture: accept diagnostic grant"],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&fixture.repo_root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let allowed = diagnose(&alpha);
    assert_eq!(
        allowed.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let accepted: serde_json::Value = serde_json::from_slice(&allowed.stdout).unwrap();
    assert_eq!(accepted["operation"]["allowed_by_policy"], true);
    assert_ne!(
        accepted["effective_authority"]["digest"],
        a["effective_authority"]["digest"]
    );
    assert_eq!(
        accepted["effective_authority"]["independently_authenticated_human"],
        false
    );
    let actual = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "validate",
            "--bypass-validation",
            "--bypass-reason",
            "accepted grant agrees with diagnosis",
        ])
        .output()
        .unwrap();
    assert!(
        actual.status.success(),
        "{}",
        String::from_utf8_lossy(&actual.stderr)
    );
    fs::write(&path, "[broken").unwrap();
    let broken = diagnose(&alpha);
    assert_eq!(broken.status.code(), Some(2));
    let report: serde_json::Value = serde_json::from_slice(&broken.stdout).unwrap();
    assert_eq!(report["candidate_config"]["status"], "invalid");
    assert_eq!(
        report["operation"]["allowed_by_policy"], true,
        "syntactic candidate errors are distinct from accepted policy grants"
    );
    assert_eq!(report["operation"]["ready"], false);
    assert_eq!(report["publication_readiness"]["can_publish"], false);
    fs::write(&path, &proposal).unwrap();
    let repaired = diagnose(&alpha);
    assert_eq!(repaired.status.code(), Some(0));
    let hash = format!(
        "sha256:{:x}",
        Sha256::digest(fs::read(fixture.repo_root.join(".decapod/config.toml")).unwrap())
    );
    let report: serde_json::Value = serde_json::from_slice(&repaired.stdout).unwrap();
    assert_eq!(report["effective_authority"]["digest"], hash);
}

#[test]
fn unaccepted_root_rbac_proposal_cannot_authorize_its_own_bypass() {
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("policy-alpha", "policy-alpha");
    let beta = fixture.spawn_claimed_agent("policy-beta", "policy-beta");
    let path = fixture.repo_root.join(".decapod/config.toml");
    let original = fs::read_to_string(&path).unwrap();
    let proposal = format!(
        "{original}\n[governance.rbac]\nvalidation_bypass_roles = [\"reviewed\"]\n[governance.rbac.actor_roles]\npolicy-alpha = [\"reviewed\"]\npolicy-beta = [\"reviewed\"]\n"
    );
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&fixture.repo_root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let bypass = |agent: &ClaimedAgentWorktree| {
        fixture
            .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
            .args([
                "validate",
                "--bypass-validation",
                "--bypass-reason",
                "exercise current accepted scoped grant",
                "--format",
                "json",
            ])
            .output()
            .unwrap()
    };
    for agent in [&alpha, &beta] {
        let denied = bypass(agent);
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("RBAC_PERMISSION_DENIED"));
    }
    git(&["checkout", "-b", "unaccepted-policy-proposal"]);
    fs::write(&path, &proposal).unwrap();
    for agent in [&alpha, &beta] {
        let denied = bypass(agent);
        assert!(
            !denied.status.success(),
            "unaccepted main-root proposal authorized {}: {}",
            agent.agent_id,
            String::from_utf8_lossy(&denied.stdout)
        );
        assert!(String::from_utf8_lossy(&denied.stderr).contains("RBAC_PERMISSION_DENIED"));
    }
    // A renamed base selector is itself a candidate proposal, never authority.
    let mut renamed: toml::Value = toml::from_str(&proposal).unwrap();
    renamed["repo"]["base_branch"] = "unaccepted-policy-proposal".into();
    fs::write(&path, toml::to_string(&renamed).unwrap()).unwrap();
    let denied = bypass(&alpha);
    assert!(
        !denied.status.success(),
        "candidate base selector authorized its own grant"
    );
    // Independent fixture owner accepts the bounded grant on the protected base.
    fs::write(&path, &original).unwrap();
    git(&["checkout", "master"]);
    fs::write(&path, &proposal).unwrap();
    git(&["add", ".decapod/config.toml"]);
    git(&["commit", "-m", "fixture: accept scoped bypass policy"]);
    for agent in [&alpha, &beta] {
        let allowed = bypass(agent);
        assert!(
            allowed.status.success(),
            "{}",
            String::from_utf8_lossy(&allowed.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&allowed.stdout).unwrap();
        assert_eq!(report["status"], "bypassed");
        assert_eq!(report["proof_ready"], false);
        assert_eq!(report["publication_ready"], false);
    }
    fs::write(&path, &original).unwrap();
    git(&["add", ".decapod/config.toml"]);
    git(&["commit", "-m", "fixture: revoke scoped bypass policy"]);
    for agent in [&alpha, &beta] {
        let denied = bypass(agent);
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("RBAC_PERMISSION_DENIED"));
        let ordinary = fixture
            .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
            .args([
                "todo",
                "add",
                &format!("ordinary-after-revocation-{}", agent.agent_id),
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        assert!(
            ordinary.status.success(),
            "{}",
            String::from_utf8_lossy(&ordinary.stderr)
        );
    }
}

impl GovernedRepoFixture {
    fn new() -> Self {
        Self::new_with_temp(tempdir().expect("governed repo fixture"))
    }

    fn new_in_recovery_dir() -> Self {
        Self::new_with_temp(private_recovery_directory())
    }

    fn new_with_temp(temp: TempDir) -> Self {
        let repo_root = temp.path().join("repo");
        let xdg_config = temp.path().join("xdg");
        let home_dir = temp.path().join("home");
        fs::create_dir_all(&repo_root).unwrap();
        fs::create_dir_all(&xdg_config).unwrap();
        fs::create_dir_all(&home_dir).unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&repo_root)
                .output()
                .expect("git command");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-b", "master"]);
        git(&["config", "user.email", "test@decapod.local"]);
        git(&["config", "user.name", "Decapod Test"]);

        let init = Self::isolated_command()
            .args(["init", "--force", "--backend", "sqlite", "--dir"])
            .arg(&repo_root)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env("HOME", &home_dir)
            .output()
            .expect("decapod init");
        assert!(
            init.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );

        git(&["add", "-A"]);
        git(&["commit", "-m", "chore: initial decapod bootstrap"]);

        Self {
            _temp: temp,
            repo_root,
            xdg_config,
            home_dir,
        }
    }

    // These children own disposable repositories. Provider context describes
    // the outer source job and must never impersonate a child checkout.
    fn isolated_command() -> Command {
        let mut command = Command::new(resolve_decapod_bin());
        for key in [
            "GITHUB_ACTIONS",
            "BUILDKITE",
            "GITHUB_EVENT_NAME",
            "GITHUB_WORKSPACE",
            "BUILDKITE_BUILD_CHECKOUT_PATH",
            "CHANGE_EVENT",
            "CHANGE_BASE",
            "CHANGE_HEAD",
            "DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT",
            "DECAPOD_VALIDATE_SKIP_GIT_GATES",
            "DECAPOD_VALIDATE_SKIP_TOOLING_GATES",
            "DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES",
            "DECAPOD_SESSION_PASSWORD",
            "DECAPOD_USER_ID",
            "DECAPOD_ROLE",
        ] {
            command.env_remove(key);
        }
        command
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1");
        command
    }

    fn decapod_cmd(&self, cwd: &Path, agent_id: &str, password: Option<&str>) -> Command {
        let mut cmd = Self::isolated_command();
        cmd.current_dir(cwd)
            .env("XDG_CONFIG_HOME", &self.xdg_config)
            .env("HOME", &self.home_dir)
            .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
            .env_remove("DECAPOD_SESSION_PASSWORD")
            .env_remove("DECAPOD_USER_ID")
            .env_remove("DECAPOD_ROLE");
        if !agent_id.is_empty() {
            cmd.env("DECAPOD_AGENT_ID", agent_id);
        } else {
            cmd.env_remove("DECAPOD_AGENT_ID");
        }
        if let Some(pw) = password {
            cmd.env("DECAPOD_SESSION_PASSWORD", pw);
        }
        cmd
    }

    fn spawn_claimed_agent(&self, agent_id: &str, topic: &str) -> ClaimedAgentWorktree {
        let session = self
            .decapod_cmd(&self.repo_root, agent_id, None)
            .args(["session", "acquire"])
            .output()
            .expect("session acquire");
        assert!(
            session.status.success(),
            "session acquire failed: {}",
            String::from_utf8_lossy(&session.stderr)
        );
        let password = String::from_utf8_lossy(&session.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("Password: ").map(|s| s.trim().to_string()))
            .expect("session password");

        let add = self
            .decapod_cmd(&self.repo_root, agent_id, Some(&password))
            .args(["todo", "add", &format!("Task for {agent_id}")])
            .output()
            .expect("todo add");
        assert!(
            add.status.success(),
            "todo add failed: {}",
            String::from_utf8_lossy(&add.stderr)
        );
        let add_json: serde_json::Value =
            serde_json::from_slice(&add.stdout).expect("todo add json");
        let task_id = add_json["id"].as_str().expect("task id").to_string();

        let claim = self
            .decapod_cmd(&self.repo_root, agent_id, Some(&password))
            .args(["todo", "claim", "--id", &task_id])
            .output()
            .expect("todo claim");
        assert!(
            claim.status.success(),
            "todo claim failed: {}",
            String::from_utf8_lossy(&claim.stderr)
        );

        let branch = format!("agent/{agent_id}/{task_id}-{topic}");
        let ensure = self
            .decapod_cmd(&self.repo_root, agent_id, Some(&password))
            .args(["workspace", "ensure", "--branch", &branch])
            .output()
            .expect("workspace ensure");
        assert!(
            ensure.status.success(),
            "workspace ensure failed: {}{}",
            String::from_utf8_lossy(&ensure.stdout),
            String::from_utf8_lossy(&ensure.stderr)
        );
        let ensure_json: serde_json::Value =
            serde_json::from_slice(&ensure.stdout).expect("workspace ensure json");
        let worktree_dir = PathBuf::from(
            ensure_json["worktree_path"]
                .as_str()
                .or_else(|| ensure_json["path"].as_str())
                .expect("worktree path"),
        );

        // Also acquire session scoped to the isolated worktree so worktree invocations verify cleanly.
        let wt_session = self
            .decapod_cmd(&worktree_dir, agent_id, None)
            .args(["session", "acquire"])
            .output()
            .expect("worktree session acquire");
        assert!(wt_session.status.success());
        let wt_password = String::from_utf8_lossy(&wt_session.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("Password: ").map(|s| s.trim().to_string()))
            .expect("worktree session password");

        ClaimedAgentWorktree {
            agent_id: agent_id.to_string(),
            password: wt_password,
            worktree_dir,
        }
    }

    fn set_canonical_db_maintenance(&self, section: Option<&str>) {
        let cfg_path = self.repo_root.join(".decapod/config.toml");
        let current = fs::read_to_string(&cfg_path).expect("read canonical config");
        let base = current
            .split("\n[governance.db_maintenance]")
            .next()
            .unwrap()
            .to_string();
        let updated = match section {
            Some(sec) => format!(
                "{}\n\n[governance.db_maintenance]\n{}\n",
                base.trim_end(),
                sec.trim()
            ),
            None => format!("{}\n", base.trim_end()),
        };
        fs::write(&cfg_path, updated).expect("write canonical config");
    }
}

#[cfg(unix)]
fn legacy_recovery_fixture(granted: bool) -> (GovernedRepoFixture, ClaimedAgentWorktree, Vec<u8>) {
    use decapod::core::storage_lock::{StorageLock, StorageLockMode};
    let fixture = GovernedRepoFixture::new();
    let agent = fixture.spawn_claimed_agent("operator", "legacy-recovery");
    let path = fixture.repo_root.join(".decapod/config.toml");
    let mut config: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let governance = config
        .entry("governance")
        .or_insert(toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .unwrap();
    let rbac = governance
        .entry("rbac")
        .or_insert(toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .unwrap();
    let actors = rbac
        .entry("actor_roles")
        .or_insert(toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .unwrap();
    let maintainers = toml::Value::Array(vec![toml::Value::String("maintainer".into())]);
    actors.insert("operator".into(), maintainers.clone());
    rbac.insert("journal_repair_roles".into(), maintainers.clone());
    rbac.insert(
        "legacy_todo_reconcile_roles".into(),
        if granted {
            maintainers
        } else {
            toml::Value::Array(vec![])
        },
    );
    fs::write(&path, toml::to_string_pretty(&config).unwrap()).unwrap();
    let root = fixture.repo_root.join(".decapod/data");
    let canonical = root.join("decapod.db");
    // Wait for the fixture's bounded foreground owner to close; never copy a
    // live WAL database or manufacture a journal/proof result.
    let _guard = StorageLock::acquire(
        &canonical,
        StorageLockMode::Exclusive,
        std::time::Duration::from_secs(5),
    )
    .unwrap();
    for suffix in ["-wal", "-shm", "-journal"] {
        assert!(!root.join(format!("decapod.db{suffix}")).exists());
    }
    let before = fs::read(&canonical).unwrap();
    fs::copy(&canonical, root.join("todo.db")).unwrap();
    (fixture, agent, before)
}

#[cfg(unix)]
fn legacy_recovery_command(
    fixture: &GovernedRepoFixture,
    agent: &ClaimedAgentWorktree,
    args: &[&str],
) -> std::process::Output {
    fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "journal", "reconcile-legacy"])
        .args(args)
        .output()
        .unwrap()
}

#[cfg(unix)]
fn legacy_recovery_report(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "missing recovery JSON: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_preserves_canonical_bytes_and_never_proves_completion() {
    use std::os::unix::fs::MetadataExt;
    let (fixture, agent, before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    let source_inode = fs::metadata(root.join("todo.db")).unwrap().ino();
    let reviewed = legacy_recovery_command(&fixture, &agent, &[]);
    assert!(
        reviewed.status.success(),
        "{}",
        String::from_utf8_lossy(&reviewed.stderr)
    );
    let report = legacy_recovery_report(&reviewed);
    assert_eq!(report["classification"], "canonical_copy");
    assert_eq!(report["canonical_journal_verified"], true);
    let token = report["review_sha256"].as_str().unwrap();
    let applied = legacy_recovery_command(&fixture, &agent, &["--expected-review", token]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    let result = legacy_recovery_report(&applied);
    assert_eq!(result["operation_phase"], "committed");
    assert_eq!(result["already_committed"], false);
    assert_eq!(result["publication_ready"], false);
    assert_eq!(result["completion_proven"], false);
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
    let archive = root.join("todo.db.legacy-recovery-v1.archive");
    assert_eq!(fs::read(&archive).unwrap(), before);
    assert_eq!(fs::metadata(&archive).unwrap().ino(), source_inode);
    assert!(!root.join("todo.db").exists());
    assert!(
        fs::metadata(root.join("legacy-todo-recovery-v1.json"))
            .unwrap()
            .len()
            < 4096
    );
    let replay = legacy_recovery_command(&fixture, &agent, &["--expected-review", token]);
    assert!(replay.status.success());
    assert_eq!(legacy_recovery_report(&replay)["already_committed"], true);
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
    let judgment = decapod::core::governed_transition::judge_stored_verification(
        &agent.worktree_dir,
        "pass",
        &result,
    )
    .unwrap();
    assert_ne!(
        judgment,
        decapod::core::governed_transition::ProofJudgment::Proven
    );
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_resumes_kernel_preparation_and_observed_archival() {
    let (fixture, agent, before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    let review = legacy_recovery_report(&legacy_recovery_command(&fixture, &agent, &[]));
    let token = review["review_sha256"].as_str().unwrap();
    let prepared = legacy_recovery_command(
        &fixture,
        &agent,
        &["--expected-review", token, "--prepare-only"],
    );
    assert!(
        prepared.status.success(),
        "{}",
        String::from_utf8_lossy(&prepared.stderr)
    );
    assert_eq!(
        legacy_recovery_report(&prepared)["operation_phase"],
        "prepared"
    );
    assert!(root.join("todo.db").exists());
    let blocked = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "list"])
        .output()
        .unwrap();
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("LEGACY_TODO_RECOVERY_PENDING"));
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
    // Construct the physical crash boundary using a real kernel-issued intent.
    // No success field, journal history or verifier outcome is fabricated.
    fs::hard_link(
        root.join("todo.db"),
        root.join("todo.db.legacy-recovery-v1.archive"),
    )
    .unwrap();
    fs::remove_file(root.join("todo.db")).unwrap();
    let still_blocked = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "list"])
        .output()
        .unwrap();
    assert!(!still_blocked.status.success());
    let resumed = legacy_recovery_command(&fixture, &agent, &["--expected-review", token]);
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert_eq!(
        legacy_recovery_report(&resumed)["operation_phase"],
        "committed"
    );
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
    let ordinary = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "list"])
        .output()
        .unwrap();
    assert!(
        ordinary.status.success(),
        "{}",
        String::from_utf8_lossy(&ordinary.stderr)
    );
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_requires_its_own_grant_and_fresh_exact_inputs() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let (fixture, agent, before) = legacy_recovery_fixture(false);
    let root = fixture.repo_root.join(".decapod/data");
    let denied = legacy_recovery_command(&fixture, &agent, &[]);
    assert!(!denied.status.success());
    let report = legacy_recovery_report(&denied);
    assert_eq!(report["classification"], "canonical_copy");
    assert_eq!(report["can_reconcile"], false);
    let arbitrary = format!("sha256:{}", "0".repeat(64));
    let denied_apply =
        legacy_recovery_command(&fixture, &agent, &["--expected-review", &arbitrary]);
    assert!(!denied_apply.status.success());
    assert!(String::from_utf8_lossy(&denied_apply.stderr).contains("RBAC_PERMISSION_DENIED"));
    let config_path = fixture.repo_root.join(".decapod/config.toml");
    let mut config: toml::Table =
        toml::from_str(&fs::read_to_string(&config_path).unwrap()).unwrap();
    config
        .get_mut("governance")
        .unwrap()
        .get_mut("rbac")
        .unwrap()
        .as_table_mut()
        .unwrap()
        .insert(
            "legacy_todo_reconcile_roles".into(),
            toml::Value::Array(vec![toml::Value::String("maintainer".into())]),
        );
    fs::write(&config_path, toml::to_string_pretty(&config).unwrap()).unwrap();
    let review = legacy_recovery_report(&legacy_recovery_command(&fixture, &agent, &[]));
    let token = review["review_sha256"].as_str().unwrap();
    fs::set_permissions(root.join("todo.db"), fs::Permissions::from_mode(0o640)).unwrap();
    assert!(
        !legacy_recovery_command(&fixture, &agent, &["--expected-review", token])
            .status
            .success()
    );
    fs::set_permissions(root.join("todo.db"), fs::Permissions::from_mode(0o600)).unwrap();
    OpenOptions::new()
        .append(true)
        .open(root.join("todo.db"))
        .unwrap()
        .write_all(b"changed")
        .unwrap();
    assert!(
        !legacy_recovery_command(&fixture, &agent, &["--expected-review", token])
            .status
            .success()
    );
    assert!(!root.join("todo.db.legacy-recovery-v1.archive").exists());
    assert!(!root.join("legacy-todo-recovery-v1.json").exists());
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_rejects_corrupt_symlinked_or_reappeared_input() {
    use std::os::unix::fs::symlink;
    let (fixture, agent, before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    fs::write(root.join("todo.db"), b"not a SQLite datastore").unwrap();
    let corrupt = legacy_recovery_command(&fixture, &agent, &[]);
    assert!(!corrupt.status.success());
    assert_eq!(
        legacy_recovery_report(&corrupt)["classification"],
        "corrupt"
    );
    assert_eq!(
        fs::read(root.join("todo.db")).unwrap(),
        b"not a SQLite datastore"
    );
    fs::remove_file(root.join("todo.db")).unwrap();
    symlink(root.join("decapod.db"), root.join("todo.db")).unwrap();
    assert!(
        !legacy_recovery_command(&fixture, &agent, &[])
            .status
            .success()
    );
    assert!(
        fs::symlink_metadata(root.join("todo.db"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(root.join("todo.db")).unwrap();
    fs::write(root.join("todo.db"), &before).unwrap();
    let review = legacy_recovery_report(&legacy_recovery_command(&fixture, &agent, &[]));
    let token = review["review_sha256"].as_str().unwrap();
    assert!(
        legacy_recovery_command(&fixture, &agent, &["--expected-review", token])
            .status
            .success()
    );
    fs::write(root.join("todo.db"), &before).unwrap();
    let replay = legacy_recovery_command(&fixture, &agent, &["--expected-review", token]);
    assert!(!replay.status.success());
    assert_eq!(
        legacy_recovery_report(&replay)["operation_phase"],
        "committed"
    );
    assert_eq!(legacy_recovery_report(&replay)["source_reappeared"], true);
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_preserves_empty_input_and_rejects_wrong_session() {
    let (fixture, agent, before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    fs::write(root.join("todo.db"), []).unwrap();
    let review = legacy_recovery_report(&legacy_recovery_command(&fixture, &agent, &[]));
    assert_eq!(review["classification"], "empty");
    let token = review["review_sha256"].as_str().unwrap();
    let denied = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some("wrong-password"))
        .args([
            "todo",
            "journal",
            "reconcile-legacy",
            "--expected-review",
            token,
        ])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("AGENT_IDENTITY_FORGED"));
    assert!(!root.join("legacy-todo-recovery-v1.json").exists());
    let applied = legacy_recovery_command(&fixture, &agent, &["--expected-review", token]);
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(
        fs::metadata(root.join("todo.db.legacy-recovery-v1.archive"))
            .unwrap()
            .len(),
        0
    );
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn legacy_reconciliation_rejects_unmatched_history_sidecars_and_corrupt_receipt() {
    let (fixture, agent, before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    let legacy = root.join("todo.db");
    fs::remove_file(&legacy).unwrap();
    {
        let db = open_local(&legacy, AccessMode::ReadWrite);
        db.write("create table unknown_history (value text)", &[])
            .unwrap();
        db.write("insert into unknown_history values ('unproven')", &[])
            .unwrap();
    }
    let source = fs::read(&legacy).unwrap();
    let unmatched = legacy_recovery_command(&fixture, &agent, &[]);
    assert!(!unmatched.status.success());
    assert_eq!(
        legacy_recovery_report(&unmatched)["classification"],
        "unmatched"
    );
    assert_eq!(fs::read(&legacy).unwrap(), source);
    fs::write(&legacy, &before).unwrap();
    let sidecar = root.join("todo.db-wal");
    fs::write(&sidecar, b"unknown live outcome").unwrap();
    assert!(
        !legacy_recovery_command(&fixture, &agent, &[])
            .status
            .success()
    );
    assert_eq!(fs::read(&sidecar).unwrap(), b"unknown live outcome");
    fs::remove_file(&sidecar).unwrap();
    let review = legacy_recovery_report(&legacy_recovery_command(&fixture, &agent, &[]));
    let token = review["review_sha256"].as_str().unwrap();
    let prepared = legacy_recovery_command(
        &fixture,
        &agent,
        &["--expected-review", token, "--prepare-only"],
    );
    assert!(prepared.status.success());
    let receipt = root.join("legacy-todo-recovery-v1.json");
    let mut forged: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    forged["binding"]["source_sha256"] = serde_json::json!(format!("sha256:{}", "0".repeat(64)));
    fs::write(&receipt, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(
        !legacy_recovery_command(&fixture, &agent, &["--expected-review", token])
            .status
            .success()
    );
    let ordinary = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "list"])
        .output()
        .unwrap();
    assert!(!ordinary.status.success());
    assert_eq!(fs::read(root.join("decapod.db")).unwrap(), before);
    assert_eq!(fs::read(&legacy).unwrap(), before);
    assert!(!root.join("todo.db.legacy-recovery-v1.archive").exists());
}

#[test]
fn governed_db_maintenance_enforces_default_deny_opt_in_anti_self_elevation_and_owner_boundary() {
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("agent-alpha", "db-maint");

    // 1. Default-deny in isolated git worktree on both CLI and RPC, while legacy read-only
    //    `data database inspect` continues working without opt-in.
    let legacy_inspect = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "database", "inspect", "--format", "json"])
        .output()
        .expect("legacy inspect");
    assert!(legacy_inspect.status.success());

    let denied_verify = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .expect("denied verify");
    assert!(!denied_verify.status.success());
    let stderr = String::from_utf8_lossy(&denied_verify.stderr);
    assert!(
        stderr.contains("POLICY_OPT_IN_DISABLED"),
        "expected POLICY_OPT_IN_DISABLED, got: {stderr}"
    );

    let denied_rpc = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["rpc", "--op", "data.database.verify"])
        .output()
        .expect("denied rpc verify");
    assert!(!denied_rpc.status.success());
    let rpc_json: serde_json::Value =
        serde_json::from_slice(&denied_rpc.stdout).expect("rpc error json");
    assert_eq!(rpc_json["success"], false);
    assert_eq!(rpc_json["error"]["code"], "POLICY_OPT_IN_DISABLED");

    // 2. Anti-self-elevation: agent edits `.decapod/config.toml` inside its own worktree to
    //    `enabled = true` — canonical main-repo policy MUST still deny!
    let wt_cfg_path = alpha.worktree_dir.join(".decapod/config.toml");
    let wt_cfg_orig = fs::read_to_string(&wt_cfg_path).unwrap();
    fs::write(
        &wt_cfg_path,
        format!("{wt_cfg_orig}\n[governance.db_maintenance]\nenabled = true\n"),
    )
    .unwrap();
    let self_elevate = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .expect("worktree self-elevation attempt");
    assert!(!self_elevate.status.success());
    assert!(
        String::from_utf8_lossy(&self_elevate.stderr).contains("POLICY_OPT_IN_DISABLED"),
        "worktree config edit must never self-elevate"
    );
    fs::write(&wt_cfg_path, &wt_cfg_orig).unwrap();

    // 3. Unmerged branch on main_root cannot self-elevate either (`UNMERGED_BRANCH_POLICY_UNTRUSTED`).
    let checkout_unmerged = Command::new("git")
        .args(["checkout", "-b", "unreviewed-policy-branch"])
        .current_dir(&fixture.repo_root)
        .output()
        .unwrap();
    assert!(checkout_unmerged.status.success());
    fixture.set_canonical_db_maintenance(Some("enabled = true"));
    let unmerged_attempt = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!unmerged_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&unmerged_attempt.stderr)
            .contains("UNMERGED_BRANCH_POLICY_UNTRUSTED"),
        "unmerged branch on main repo must not grant maintenance authority"
    );
    fixture.set_canonical_db_maintenance(None);
    assert!(
        Command::new("git")
            .args(["checkout", "master"])
            .current_dir(&fixture.repo_root)
            .output()
            .unwrap()
            .status
            .success()
    );

    // 4. Enable canonical `[governance.db_maintenance] enabled = true` on `master`.
    fixture.set_canonical_db_maintenance(Some("enabled = true"));

    let caps_out = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "capabilities",
            "--probe",
            "db.sql",
            "--probe",
            "db.vacuum",
        ])
        .output()
        .expect("capabilities");
    assert!(
        caps_out.status.success(),
        "capabilities failed: {}",
        String::from_utf8_lossy(&caps_out.stderr)
    );
    let caps_json: serde_json::Value = serde_json::from_slice(&caps_out.stdout).unwrap();
    let policy_sha = caps_json["policy"]["canonical_policy_sha256"]
        .as_str()
        .expect("policy sha256")
        .to_string();
    assert_eq!(caps_json["implies_validation_ready"], false);
    let cap_entries = caps_json["capabilities"].as_array().unwrap();
    let find_cap = |name: &str| {
        cap_entries
            .iter()
            .find(|c| c["capability"] == name)
            .cloned()
            .expect(name)
    };
    assert_eq!(find_cap("db.verify")["decision"], "allowed");
    assert_eq!(find_cap("db.backup")["decision"], "allowed");
    assert_eq!(find_cap("db.recover")["decision"], "denied");
    assert_eq!(
        find_cap("db.recover")["reason_code"],
        "OWNER_REPAIR_AUTHORITY_REQUIRED"
    );
    assert_eq!(find_cap("db.sql")["decision"], "unsupported");
    assert_eq!(find_cap("db.sql")["reason_code"], "CAPABILITY_UNSUPPORTED");

    // 5. Authorized `db.verify` (CLI + RPC parity) and `db.backup` inside `.decapod/backups/`.
    let ok_verify = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "verify",
            "--expected-policy-sha256",
            &policy_sha,
        ])
        .output()
        .unwrap();
    assert!(
        ok_verify.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&ok_verify.stderr)
    );
    let verify_json: serde_json::Value = serde_json::from_slice(&ok_verify.stdout).unwrap();
    assert_eq!(verify_json["status"], "ok");
    assert_eq!(verify_json["canonical_policy_sha256"], policy_sha);
    assert_eq!(verify_json["implies_validation_ready"], false);

    let rpc_verify = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "rpc",
            "--op",
            "data.database.verify",
            "--params",
            &serde_json::json!({ "expected_policy_sha256": policy_sha }).to_string(),
        ])
        .output()
        .unwrap();
    assert!(rpc_verify.status.success());
    let rpc_verify_json: serde_json::Value = serde_json::from_slice(&rpc_verify.stdout).unwrap();
    assert_eq!(rpc_verify_json["success"], true);
    assert_eq!(rpc_verify_json["result"]["status"], "ok");

    // `db.backup` rejects paths outside `.decapod/backups/`, succeeds inside `.decapod/backups/`,
    // rejects `operation_id` replay, and does NOT unlock `db.recover`.
    let outside_backup = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "backup",
            "--destination",
            "../outside.db",
        ])
        .output()
        .unwrap();
    assert!(!outside_backup.status.success());
    assert!(
        String::from_utf8_lossy(&outside_backup.stderr)
            .contains("BACKUP_DESTINATION_OUTSIDE_BOUNDARY")
    );

    let valid_backup_rel = ".decapod/backups/snap-01.db";
    let ok_backup = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "backup",
            "--destination",
            valid_backup_rel,
            "--operation-id",
            "backup-op-001",
        ])
        .output()
        .unwrap();
    assert!(
        ok_backup.status.success(),
        "backup failed: {}",
        String::from_utf8_lossy(&ok_backup.stderr)
    );
    let backup_json: serde_json::Value = serde_json::from_slice(&ok_backup.stdout).unwrap();
    assert_eq!(backup_json["grants_recovery_approval"], false);
    assert!(alpha.worktree_dir.join(valid_backup_rel).is_file());

    let replay_backup = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "backup",
            "--destination",
            ".decapod/backups/snap-02.db",
            "--operation-id",
            "backup-op-001",
        ])
        .output()
        .unwrap();
    assert!(!replay_backup.status.success());
    assert!(String::from_utf8_lossy(&replay_backup.stderr).contains("OPERATION_REPLAY_REJECTED"));

    // Even if `allowed = ["db.recover", "db.verify"]` is written to canonical config, `db.recover`
    // remains denied (`OWNER_REPAIR_AUTHORITY_REQUIRED`).
    fixture.set_canonical_db_maintenance(Some(
        "enabled = true\nallowed = [\"db.verify\", \"db.recover\"]",
    ));
    let denied_recover = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "recover",
            "--preserve-original-at",
            ".decapod/backups/orig.db",
        ])
        .output()
        .unwrap();
    assert!(!denied_recover.status.success());
    assert!(
        String::from_utf8_lossy(&denied_recover.stderr).contains("OWNER_REPAIR_AUTHORITY_REQUIRED")
    );

    // Stale expected_policy_sha256 is rejected (`POLICY_SNAPSHOT_STALE`).
    let stale_sha = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "verify",
            "--expected-policy-sha256",
            &policy_sha,
        ])
        .output()
        .unwrap();
    assert!(!stale_sha.status.success());
    assert!(String::from_utf8_lossy(&stale_sha.stderr).contains("POLICY_SNAPSHOT_STALE"));

    // Forged actor / wrong password / secret redaction in audit log.
    let forged_actor = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "verify",
            "--actor",
            "forged-owner-Bearer-supersecret123456",
        ])
        .output()
        .unwrap();
    assert!(!forged_actor.status.success());
    assert!(String::from_utf8_lossy(&forged_actor.stderr).contains("AGENT_IDENTITY_FORGED"));

    let wrong_pw = fixture
        .decapod_cmd(
            &alpha.worktree_dir,
            &alpha.agent_id,
            Some("wrong-password-value"),
        )
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!wrong_pw.status.success());
    assert!(String::from_utf8_lossy(&wrong_pw.stderr).contains("AGENT_IDENTITY_FORGED"));

    // Reverting canonical config to `enabled = false` immediately revokes access.
    fixture.set_canonical_db_maintenance(Some("enabled = false"));
    let revoked = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!revoked.status.success());
    assert!(String::from_utf8_lossy(&revoked.stderr).contains("POLICY_OPT_IN_DISABLED"));

    // Audit records remain readable, redacted, and never imply validation readiness.
    let audit = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "audit", "--limit", "50"])
        .output()
        .unwrap();
    assert!(audit.status.success());
    let audit_str = String::from_utf8_lossy(&audit.stdout);
    assert!(!audit_str.contains(&alpha.password));
    assert!(
        !audit_str.contains(fixture.repo_root.to_string_lossy().as_ref()),
        "audit log must redact absolute host repo paths"
    );
    let audit_json: serde_json::Value = serde_json::from_slice(&audit.stdout).unwrap();
    assert!(audit_json["count"].as_u64().unwrap() >= 5);
    assert_eq!(audit_json["implies_validation_ready"], false);

    // Cloud backend fails closed even with `enabled = true` and spoofed env vars.
    let main_cfg_path = fixture.repo_root.join(".decapod/config.toml");
    let cloud_cfg = fs::read_to_string(&main_cfg_path)
        .unwrap()
        .replace("backend = \"local\"", "backend = \"cloud\"")
        .replace("backend = \"sqlite\"", "backend = \"cloud\"");
    fs::write(&main_cfg_path, &cloud_cfg).unwrap();
    fs::write(
        &wt_cfg_path,
        fs::read_to_string(&wt_cfg_path)
            .unwrap()
            .replace("backend = \"local\"", "backend = \"cloud\"")
            .replace("backend = \"sqlite\"", "backend = \"cloud\""),
    )
    .unwrap();
    fixture.set_canonical_db_maintenance(Some("enabled = true"));

    let cloud_denied = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .env("DECAPOD_USER_ID", "owner-user-123")
        .env("DECAPOD_ROLE", "owner")
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!cloud_denied.status.success());
    assert!(
        String::from_utf8_lossy(&cloud_denied.stderr).contains("CLOUD_PRINCIPAL_UNVERIFIED"),
        "cloud backend must fail closed until Propodus #88 principal delegation"
    );
}

#[test]
fn two_concurrent_agents_diagnose_and_resolve_lock_contention_with_custody_isolation() {
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("agent-alpha", "lock-alpha");
    let beta = fixture.spawn_claimed_agent("agent-beta", "lock-beta");
    fixture.set_canonical_db_maintenance(Some("enabled = true"));

    // Custody isolation: agent-alpha cannot invoke governed maintenance from agent-beta's worktree!
    let cross_worktree = fixture
        .decapod_cmd(&beta.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "lock", "diagnose"])
        .output()
        .unwrap();
    assert!(!cross_worktree.status.success());
    let cross_err = String::from_utf8_lossy(&cross_worktree.stderr);
    assert!(
        cross_err.contains("WORKTREE_CUSTODY_MISMATCH")
            || cross_err.contains("AGENT_IDENTITY_UNAUTHENTICATED")
            || cross_err.contains("AGENT_IDENTITY_FORGED"),
        "unexpected cross-worktree error: {cross_err}"
    );

    let lock_path = fixture.repo_root.join(".decapod/data/decapod.db.lock");
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();

    // Hold an external exclusive advisory lock simulating transient contention from another process.
    lock_file.lock_exclusive().unwrap();

    // Agent alpha non-destructively diagnoses exclusive contention (`owner = unknown`) without deleting `.lock`.
    let diag_out = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "lock", "diagnose", "--timeout-ms", "40"])
        .output()
        .unwrap();
    assert!(
        diag_out.status.success(),
        "lock diagnose failed: {}",
        String::from_utf8_lossy(&diag_out.stderr)
    );
    let diag_json: serde_json::Value = serde_json::from_slice(&diag_out.stdout).unwrap();
    assert_eq!(
        diag_json["diagnosis"]["lock_state"],
        "exclusive_maintenance_active"
    );
    assert_eq!(diag_json["diagnosis"]["owner"], "unknown");
    assert_eq!(diag_json["diagnosis"]["timed_out"], true);
    assert!(lock_path.exists(), "diagnose must never delete .lock");

    // Bounded retry fails closed (`RETRY_DEADLINE_EXCEEDED`) when contention outlasts deadline.
    let timeout_retry = fixture
        .decapod_cmd(&beta.worktree_dir, &beta.agent_id, Some(&beta.password))
        .args([
            "rpc",
            "--op",
            "data.database.lock.retry",
            "--params",
            r#"{"target":"verify","max_attempts":2,"initial_backoff_ms":20,"deadline_ms":60}"#,
        ])
        .output()
        .unwrap();
    assert!(!timeout_retry.status.success());
    let timeout_json: serde_json::Value = serde_json::from_slice(&timeout_retry.stdout).unwrap();
    assert_eq!(timeout_json["success"], false);
    assert_eq!(timeout_json["error"]["code"], "RETRY_DEADLINE_EXCEEDED");

    // Release the transient exclusive lock after 120ms on a background thread while BOTH
    // agent-alpha and agent-beta run bounded `db.lock.retry` from their own isolated worktrees!
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        let _ = FileExt::unlock(&lock_file);
    });

    let alpha_child = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "lock",
            "retry",
            "--target",
            "verify",
            "--max-attempts",
            "8",
            "--initial-backoff-ms",
            "40",
            "--deadline-ms",
            "3000",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let beta_child = fixture
        .decapod_cmd(&beta.worktree_dir, &beta.agent_id, Some(&beta.password))
        .args([
            "rpc",
            "--op",
            "data.database.lock.retry",
            "--params",
            r#"{"target":"verify","max_attempts":8,"initial_backoff_ms":40,"deadline_ms":3000}"#,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let alpha_res = alpha_child.wait_with_output().unwrap();
    let beta_res = beta_child.wait_with_output().unwrap();
    releaser.join().unwrap();

    assert!(
        alpha_res.status.success(),
        "alpha retry failed: {}",
        String::from_utf8_lossy(&alpha_res.stderr)
    );
    assert!(
        beta_res.status.success(),
        "beta retry failed: {}{}",
        String::from_utf8_lossy(&beta_res.stdout),
        String::from_utf8_lossy(&beta_res.stderr)
    );

    let alpha_json: serde_json::Value = serde_json::from_slice(&alpha_res.stdout).unwrap();
    assert_eq!(alpha_json["status"], "ok");
    assert_eq!(alpha_json["target_result"]["integrity_check"], "ok");

    let beta_json: serde_json::Value = serde_json::from_slice(&beta_res.stdout).unwrap();
    assert_eq!(beta_json["success"], true);
    assert_eq!(
        beta_json["result"]["target_result"]["integrity_check"],
        "ok"
    );
}

#[test]
fn governed_db_maintenance_wal_checkpoint_aliases_and_top_level_maintenance_config() {
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("agent-wal", "wal-maint");

    // 1. Default-deny: wal-checkpoint, diagnose, lock-inspect, integrity-check all fail closed.
    for args in [
        vec!["data", "db", "maintain", "wal-checkpoint"],
        vec!["data", "db", "maintain", "diagnose"],
        vec!["data", "db", "maintain", "lock-inspect"],
        vec!["data", "db", "maintain", "integrity-check"],
    ] {
        let denied = fixture
            .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
            .args(&args)
            .output()
            .expect("denied maint alias");
        assert!(
            !denied.status.success(),
            "expected default deny for {args:?}"
        );
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains("POLICY_OPT_IN_DISABLED"),
            "expected POLICY_OPT_IN_DISABLED for {args:?}: {}",
            String::from_utf8_lossy(&denied.stderr)
        );
    }

    // 2. Enable via top-level `[maintenance]` shorthand without `db.wal.checkpoint` -> wal-checkpoint denied,
    //    while `diagnose`, `lock-inspect`, and `integrity-check` succeed!
    let cfg_path = fixture.repo_root.join(".decapod/config.toml");
    let orig_cfg = fs::read_to_string(&cfg_path).unwrap();
    fs::write(
        &cfg_path,
        format!(
            "{}\n\n[maintenance]\nenabled = true\nallowed = [\"db.inspect\", \"db.verify\", \"db.lock.diagnose\"]\n",
            orig_cfg.trim_end()
        ),
    )
    .unwrap();

    let not_allowed = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "wal-checkpoint"])
        .output()
        .unwrap();
    assert!(!not_allowed.status.success());
    assert!(
        String::from_utf8_lossy(&not_allowed.stderr).contains("CAPABILITY_NOT_ALLOWLISTED"),
        "expected CAPABILITY_NOT_ALLOWLISTED: {}",
        String::from_utf8_lossy(&not_allowed.stderr)
    );

    for args in [
        vec!["data", "db", "maintain", "diagnose"],
        vec!["data", "db", "maintain", "lock-inspect"],
        vec!["data", "db", "maintain", "integrity-check"],
    ] {
        let ok = fixture
            .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
            .args(&args)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&ok.stderr)
        );
    }

    // 3. Opt into `db.wal.checkpoint` via `[maintenance]` -> CLI + RPC succeed in PASSIVE mode.
    fs::write(
        &cfg_path,
        format!(
            "{}\n\n[maintenance]\nenabled = true\nallowed = [\"db.inspect\", \"db.verify\", \"db.lock.diagnose\", \"db.wal.checkpoint\"]\n",
            orig_cfg.trim_end()
        ),
    )
    .unwrap();

    let wal_cli = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "wal-checkpoint",
            "--timeout-ms",
            "500",
        ])
        .output()
        .unwrap();
    assert!(
        wal_cli.status.success(),
        "wal-checkpoint cli failed: {}",
        String::from_utf8_lossy(&wal_cli.stderr)
    );
    let wal_json: serde_json::Value = serde_json::from_slice(&wal_cli.stdout).unwrap();
    assert_eq!(wal_json["status"], "ok");
    assert_eq!(wal_json["mode"], "passive");
    assert!(wal_json["busy"].is_null());
    assert!(wal_json["log_frames"].is_null());
    assert!(wal_json["checkpointed_frames"].is_null());
    assert_eq!(wal_json["automatic_repair"], false);

    let wal_rpc = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "rpc",
            "--op",
            "data.database.wal_checkpoint",
            "--params",
            r#"{"timeout_ms":250}"#,
        ])
        .output()
        .unwrap();
    assert!(
        wal_rpc.status.success(),
        "wal-checkpoint rpc failed: {}{}",
        String::from_utf8_lossy(&wal_rpc.stdout),
        String::from_utf8_lossy(&wal_rpc.stderr)
    );
    let wal_rpc_json: serde_json::Value = serde_json::from_slice(&wal_rpc.stdout).unwrap();
    assert_eq!(wal_rpc_json["success"], true);
    assert_eq!(wal_rpc_json["result"]["mode"], "passive");
    assert!(wal_rpc_json["result"]["busy"].is_null());
    assert!(wal_rpc_json["result"]["log_frames"].is_null());
    assert!(wal_rpc_json["result"]["checkpointed_frames"].is_null());

    // Dactyl's read-only SQL guard remains enforced on read operations even on a ReadWrite handle.
    decapod::core::dactyl::ensure_local_sqlite_runtime().unwrap();
    let db_path = fixture.repo_root.join(".decapod/data/decapod.db");
    let conn = decapod::core::db::Connection::open_with_options(
        &db_path,
        AccessMode::ReadWrite,
        std::time::Duration::from_millis(500),
    )
    .unwrap();
    let read_guard_err = conn
        .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect_err("read path must continue rejecting mutating PRAGMA wal_checkpoint");
    assert!(
        read_guard_err
            .to_string()
            .contains("read operation cannot execute a mutating statement"),
        "unexpected read-guard error: {read_guard_err}"
    );
    drop(conn);

    // 4. Ambiguous dual configuration (`[governance.db_maintenance]` AND `[maintenance]`) fails closed!
    fs::write(
        &cfg_path,
        format!(
            "{}\n\n[governance.db_maintenance]\nenabled = true\n\n[maintenance]\nenabled = true\n",
            orig_cfg.trim_end()
        ),
    )
    .unwrap();
    let ambiguous = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!ambiguous.status.success());
    assert!(
        String::from_utf8_lossy(&ambiguous.stderr).contains("AMBIGUOUS_MAINTENANCE_POLICY"),
        "expected AMBIGUOUS_MAINTENANCE_POLICY: {}",
        String::from_utf8_lossy(&ambiguous.stderr)
    );
}

#[test]
fn governed_db_maintenance_enforces_backend_mismatch_backup_retry_idempotency_and_unrelated_datastore_isolation()
 {
    use fs2::FileExt;
    let fixture = GovernedRepoFixture::new();
    let alpha = fixture.spawn_claimed_agent("agent-iso", "iso-maint");
    fixture.set_canonical_db_maintenance(Some("enabled = true"));

    // 1. BACKEND_MISMATCH: worktree changes `backend = "cloud"` while canonical master is `local`.
    let wt_cfg_path = alpha.worktree_dir.join(".decapod/config.toml");
    let wt_cfg_orig = fs::read_to_string(&wt_cfg_path).unwrap();
    let wt_cfg_cloud = wt_cfg_orig
        .replace("backend = \"local\"", "backend = \"cloud\"")
        .replace("backend = \"sqlite\"", "backend = \"cloud\"");
    let wt_cfg_cloud = if wt_cfg_cloud == wt_cfg_orig {
        wt_cfg_orig.replace("[repo]\n", "[repo]\nbackend = \"cloud\"\n")
    } else {
        wt_cfg_cloud
    };
    fs::write(&wt_cfg_path, &wt_cfg_cloud).unwrap();

    let mismatch = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args(["data", "db", "maintain", "verify"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("BACKEND_MISMATCH"),
        "expected BACKEND_MISMATCH, got: {}",
        String::from_utf8_lossy(&mismatch.stderr)
    );
    fs::write(&wt_cfg_path, &wt_cfg_orig).unwrap();

    // 2. db.backup mutator-retry idempotency / anti-replay: running `lock retry --target backup`
    //    with an `operation_id` succeeds once, and replaying the same `operation_id` fails closed
    //    with `OPERATION_REPLAY_REJECTED` without overwriting or duplicating the backup!
    let backup_dest = alpha.worktree_dir.join(".decapod/backups/retry-idem.db");
    let first = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "lock",
            "retry",
            "--target",
            "backup",
            "--destination",
            backup_dest.to_str().unwrap(),
            "--operation-id",
            "op-backup-retry-idem-1",
        ])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "first backup retry failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(backup_dest.is_file());
    let backup_bytes_before = fs::read(&backup_dest).unwrap();

    let replay = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "lock",
            "retry",
            "--target",
            "backup",
            "--destination",
            backup_dest.to_str().unwrap(),
            "--operation-id",
            "op-backup-retry-idem-1",
        ])
        .output()
        .unwrap();
    assert!(
        !replay.status.success(),
        "duplicate mutator retry operation_id must fail closed"
    );
    assert!(
        String::from_utf8_lossy(&replay.stderr).contains("OPERATION_REPLAY_REJECTED"),
        "expected OPERATION_REPLAY_REJECTED, got: {}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(fs::read(&backup_dest).unwrap(), backup_bytes_before);

    // 3. Unrelated datastore non-blocking: holding an exclusive advisory lock on a separate
    //    SQLite database does NOT block `db.backup` on canonical `decapod.db`.
    let unrelated_lock_path = fixture.repo_root.join(".decapod/data/unrelated.db.lock");
    let unrelated_lock = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&unrelated_lock_path)
        .unwrap();
    unrelated_lock.lock_exclusive().unwrap();

    let backup_iso = alpha.worktree_dir.join(".decapod/backups/isolated-ok.db");
    let ok_backup = fixture
        .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
        .args([
            "data",
            "db",
            "maintain",
            "backup",
            "--destination",
            backup_iso.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ok_backup.status.success(),
        "unrelated datastore lock must not block db.backup: {}",
        String::from_utf8_lossy(&ok_backup.stderr)
    );
    assert!(backup_iso.is_file());
    let _ = FileExt::unlock(&unrelated_lock);
}

#[cfg(unix)]
#[test]
fn legacy_todo_nonempty_export_quarantine_and_opt_in_import_without_silent_overwrites() {
    // --- Case A + B: conflicting non-empty legacy store -> export, reject import, quarantine cleanly ---
    let (fixture, agent, canonical_before) = legacy_recovery_fixture(true);
    let root = fixture.repo_root.join(".decapod/data");
    let legacy = root.join("todo.db");
    let canonical_db = root.join("decapod.db");

    // Pick an existing canonical task ID so we can create 1 conflict + 1 legacy-only task.
    let existing_id: String = {
        let conn = decapod::core::db::Connection::open_with_options(
            &canonical_db,
            AccessMode::ReadOnly,
            std::time::Duration::from_secs(2),
        )
        .unwrap();
        conn.query_row("SELECT id FROM tasks ORDER BY id LIMIT 1", [], |r| r.get(0))
            .unwrap()
    };

    // Mutate legacy todo.db to have BOTH a conflicting task (same ID, different title) AND a missing legacy task.
    {
        let db = open_local(&legacy, AccessMode::ReadWrite);
        db.write(
            "UPDATE tasks SET title = 'CONFLICTING LEGACY TITLE' WHERE id = ?1",
            &[memoria_core::data_handler::Parameter::Text(
                existing_id.clone(),
            )],
        )
        .unwrap();
        db.write(
            "INSERT INTO tasks (id, hash, title, description, tags, owner, status, created_at, updated_at, dir_path, scope, priority, category, component, assigned_to, intent_anchor, revision)
             VALUES ('code_01legacyonly999', 'leg999', 'Legacy Only Task', 'desc', '', '', 'open', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '.', 'root', 'medium', '', '', '', '', 0)",
            &[],
        )
        .unwrap();
    }
    let legacy_conflict_bytes = fs::read(&legacy).unwrap();

    // 1. Export bundle non-destructively
    let export_dir = private_recovery_directory();
    let export_path = export_dir.path().join("legacy-export.json");
    let exported = legacy_recovery_command(
        &fixture,
        &agent,
        &["--export", export_path.to_str().unwrap()],
    );
    assert!(
        exported.status.success(),
        "export failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let exp_report = legacy_recovery_report(&exported);
    assert_eq!(exp_report["classification"], "divergent");
    assert_eq!(exp_report["export_written"], true);
    assert_eq!(exp_report["can_quarantine"], true);
    assert_eq!(exp_report["can_import_missing"], false);
    assert!(export_path.is_file());
    let export_doc: serde_json::Value =
        serde_json::from_slice(&fs::read(&export_path).unwrap()).unwrap();
    assert!(
        export_doc["logical_summary"]["conflicting_task_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == &existing_id)
    );
    assert!(
        export_doc["logical_summary"]["legacy_only_task_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "code_01legacyonly999")
    );
    // Neither DB changed during export!
    assert_eq!(fs::read(&legacy).unwrap(), legacy_conflict_bytes);
    assert_eq!(fs::read(&canonical_db).unwrap(), canonical_before);

    // 2. Attempting --import-missing on conflicting store FAILS CLOSED without modifying either store!
    let q_token = exp_report["quarantine_review_sha256"].as_str().unwrap();
    let conflict_import = legacy_recovery_command(
        &fixture,
        &agent,
        &["--expected-review", q_token, "--import-missing"],
    );
    assert!(!conflict_import.status.success());
    assert!(
        String::from_utf8_lossy(&conflict_import.stderr).contains("LEGACY_TODO_CONFLICT_BLOCKED"),
        "expected LEGACY_TODO_CONFLICT_BLOCKED: {}",
        String::from_utf8_lossy(&conflict_import.stderr)
    );
    assert_eq!(fs::read(&legacy).unwrap(), legacy_conflict_bytes);
    assert_eq!(fs::read(&canonical_db).unwrap(), canonical_before);

    // 3. Explicit --quarantine preserves original archive, retires todo.db, leaves decapod.db byte-identical!
    let quarantined = legacy_recovery_command(
        &fixture,
        &agent,
        &["--expected-review", q_token, "--quarantine"],
    );
    assert!(
        quarantined.status.success(),
        "quarantine failed: {}",
        String::from_utf8_lossy(&quarantined.stderr)
    );
    let q_report = legacy_recovery_report(&quarantined);
    assert_eq!(q_report["operation"], "quarantine");
    assert_eq!(q_report["operation_phase"], "committed");
    assert!(!legacy.exists());
    assert_eq!(
        fs::read(root.join("todo.db.legacy-recovery-v1.archive")).unwrap(),
        legacy_conflict_bytes
    );
    assert_eq!(fs::read(&canonical_db).unwrap(), canonical_before);

    // Ordinary todo operations resume cleanly after quarantine!
    let list_after = fixture
        .decapod_cmd(&agent.worktree_dir, &agent.agent_id, Some(&agent.password))
        .args(["todo", "list"])
        .output()
        .unwrap();
    assert!(
        list_after.status.success(),
        "todo list after quarantine failed: {}",
        String::from_utf8_lossy(&list_after.stderr)
    );

    // --- Case C: non-conflicting legacy store with missing task -> explicit --import-missing ---
    let (fixture2, agent2, _) = legacy_recovery_fixture(true);
    let root2 = fixture2.repo_root.join(".decapod/data");
    let legacy2 = root2.join("todo.db");
    {
        let db = open_local(&legacy2, AccessMode::ReadWrite);
        db.write(
            "INSERT INTO tasks (id, hash, title, description, tags, owner, status, created_at, updated_at, dir_path, scope, priority, category, component, assigned_to, intent_anchor, revision)
             VALUES ('code_01legimport777', 'imp777', 'Recovered Legacy Task', 'recovered description', '', '', 'open', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '.', 'root', 'high', '', '', '', '', 0)",
            &[],
        )
        .unwrap();
    }
    let legacy2_bytes = fs::read(&legacy2).unwrap();

    let rev2 = legacy_recovery_command(&fixture2, &agent2, &[]);
    assert!(!rev2.status.success()); // default reconcile still blocks divergent!
    let rev2_json = legacy_recovery_report(&rev2);
    assert_eq!(rev2_json["classification"], "divergent");
    assert_eq!(rev2_json["can_import_missing"], true);
    let imp_token = rev2_json["quarantine_review_sha256"].as_str().unwrap();

    let imported = legacy_recovery_command(
        &fixture2,
        &agent2,
        &["--expected-review", imp_token, "--import-missing"],
    );
    assert!(
        imported.status.success(),
        "import-missing failed: {}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let imp_json = legacy_recovery_report(&imported);
    assert_eq!(imp_json["operation"], "import_missing");
    assert_eq!(imp_json["operation_phase"], "committed");
    assert!(
        imp_json["imported_task_ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "code_01legimport777")
    );
    assert!(!legacy2.exists());
    assert_eq!(
        fs::read(root2.join("todo.db.legacy-recovery-v1.archive")).unwrap(),
        legacy2_bytes
    );

    // Canonical task journal MUST still verify cleanly after import, and todo list shows the imported task!
    let verify_j = fixture2
        .decapod_cmd(
            &agent2.worktree_dir,
            &agent2.agent_id,
            Some(&agent2.password),
        )
        .args(["todo", "journal", "verify"])
        .output()
        .unwrap();
    assert!(
        verify_j.status.success(),
        "journal verify after import failed: {}",
        String::from_utf8_lossy(&verify_j.stderr)
    );
    let list2 = fixture2
        .decapod_cmd(
            &agent2.worktree_dir,
            &agent2.agent_id,
            Some(&agent2.password),
        )
        .args(["todo", "list", "--format", "json"])
        .output()
        .unwrap();
    assert!(list2.status.success());
    assert!(String::from_utf8_lossy(&list2.stdout).contains("code_01legimport777"));

    // Idempotent repeat returns already_committed without duplicating tasks!
    let repeat = legacy_recovery_command(
        &fixture2,
        &agent2,
        &["--expected-review", imp_token, "--import-missing"],
    );
    assert!(repeat.status.success());
    assert_eq!(legacy_recovery_report(&repeat)["already_committed"], true);
}

#[test]
fn local_operator_database_cli_recovers_corrupt_git_repo_and_keeps_agent_worktree_cloud_fail_closed()
 {
    let fixture = GovernedRepoFixture::new_in_recovery_dir();
    let alpha = fixture.spawn_claimed_agent("agent-2720", "op-recover");

    let operator_cmd = |cwd: &Path| {
        let mut cmd = GovernedRepoFixture::isolated_command();
        cmd.current_dir(cwd)
            .env("XDG_CONFIG_HOME", &fixture.xdg_config)
            .env("HOME", &fixture.home_dir)
            .env_remove("DECAPOD_AGENT_ID")
            .env_remove("DECAPOD_SESSION_PASSWORD")
            .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES");
        cmd
    };

    // 1. Healthy Git-backed local repo on protected master without DECAPOD_VALIDATE_SKIP_GIT_GATES:
    //    direct local operator verify & backup succeed even when `[governance.db_maintenance]` is default-deny.
    let healthy_verify = operator_cmd(&fixture.repo_root)
        .args(["data", "db", "verify"])
        .output()
        .expect("operator verify");
    assert!(
        healthy_verify.status.success(),
        "local operator verify failed: {}",
        String::from_utf8_lossy(&healthy_verify.stderr)
    );
    let healthy_json: serde_json::Value =
        serde_json::from_slice(&healthy_verify.stdout).expect("healthy verify json");
    assert_eq!(healthy_json["status"], "ok");
    assert_eq!(healthy_json["diagnostic_status"], "healthy");

    let op_backup_out = operator_cmd(&fixture.repo_root)
        .args([
            "data",
            "db",
            "backup",
            "--destination",
            ".decapod/data/op-backup-2720.db",
        ])
        .output()
        .expect("operator backup");
    assert!(
        op_backup_out.status.success(),
        "local operator backup failed: {}",
        String::from_utf8_lossy(&op_backup_out.stderr)
    );
    assert!(
        fixture
            .repo_root
            .join(".decapod/data/op-backup-2720.db")
            .is_file()
    );

    // 2. Introduce secondary-index B-tree corruption in canonical decapod.db (same failure class
    //    that deadlocks `todo add` / `workspace ensure`).
    let source_path = fixture.repo_root.join(".decapod/data/decapod.db");
    let (page_size, root_page) = {
        let db = open_local(&source_path, AccessMode::ReadWrite);
        db.write(
            "create table recovery_probe_2720 (id integer primary key, code text not null)",
            &[],
        )
        .expect("probe table");
        db.write(
            "create unique index idx_recovery_probe_2720_code on recovery_probe_2720(code)",
            &[],
        )
        .expect("probe index");
        db.write(
            "insert into recovery_probe_2720 (code) values ('alpha'), ('beta')",
            &[],
        )
        .expect("probe rows");
        db.write("pragma wal_checkpoint(TRUNCATE)", &[])
            .expect("checkpoint");
        let page_size = db.read("pragma page_size", &[]).unwrap().as_slice()[0]
            .get_int(0)
            .unwrap();
        let root_page = db
            .read(
                "select rootpage from sqlite_schema where type = 'index' and name = 'idx_recovery_probe_2720_code'",
                &[],
            )
            .unwrap()
            .as_slice()[0]
            .get_int(0)
            .unwrap();
        (page_size, root_page)
    };
    {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&source_path)
            .unwrap();
        file.seek(SeekFrom::Start((root_page as u64 - 1) * page_size as u64))
            .unwrap();
        file.write_all(&[0]).unwrap();
        file.sync_all().unwrap();
    }
    let damaged_bytes = fs::read(&source_path).unwrap();

    // Direct operator verify reports corruption without repairing.
    let corrupt_verify = operator_cmd(&fixture.repo_root)
        .args(["data", "db", "verify"])
        .output()
        .expect("corrupt verify");
    assert!(!corrupt_verify.status.success());
    let corrupt_json: serde_json::Value =
        serde_json::from_slice(&corrupt_verify.stdout).expect("corrupt verify json");
    assert_eq!(corrupt_json["diagnostic_status"], "corrupt");
    assert_eq!(fs::read(&source_path).unwrap(), damaged_bytes);

    // 3. Direct operator recover reaches Dactyl's recovery primitive (never deadlocked on
    //    AGENT_IDENTITY_UNAUTHENTICATED or WORKTREE_CUSTODY_REQUIRED) using a relative archive path.
    let archive_rel = ".decapod/data/corrupt-archive-2720.db";
    let archive_abs = fixture.repo_root.join(archive_rel);
    let recovery = operator_cmd(&fixture.repo_root)
        .args([
            "data",
            "db",
            "recover",
            "--preserve-original-at",
            archive_rel,
        ])
        .output()
        .expect("operator recover");
    if cfg!(any(target_os = "linux", target_os = "android")) {
        assert!(
            recovery.status.success(),
            "local operator recover failed on Linux: stdout={} stderr={}",
            String::from_utf8_lossy(&recovery.stdout),
            String::from_utf8_lossy(&recovery.stderr)
        );
        let recovery_json: serde_json::Value =
            serde_json::from_slice(&recovery.stdout).expect("recovery json");
        assert_eq!(recovery_json["operation"], "recovery");
        assert_eq!(recovery_json["diagnostic_status"], "healthy");
        assert_eq!(fs::read(&archive_abs).unwrap(), damaged_bytes);

        let after_verify = operator_cmd(&fixture.repo_root)
            .args(["data", "db", "verify"])
            .output()
            .expect("verify after recovery");
        assert!(after_verify.status.success());

        let after_add = fixture
            .decapod_cmd(&alpha.worktree_dir, &alpha.agent_id, Some(&alpha.password))
            .args([
                "todo",
                "add",
                "Task after local operator recovery",
                "--format",
                "json",
            ])
            .output()
            .expect("todo add after recovery");
        assert!(
            after_add.status.success(),
            "todo add after recovery failed: {}",
            String::from_utf8_lossy(&after_add.stderr)
        );
    } else {
        assert!(!recovery.status.success());
        let refusal_json: serde_json::Value =
            serde_json::from_slice(&recovery.stdout).expect("non-linux refusal json");
        assert_eq!(refusal_json["diagnostic_status"], "unsupported");
        assert_eq!(refusal_json["failure_code"], "secure_recovery_unsupported");
        assert!(!archive_abs.exists());
        assert_eq!(fs::read(&source_path).unwrap(), damaged_bytes);
    }

    // Verify redacted local-operator audit record was appended (`implies_validation_ready = false`).
    let audit_raw = fs::read_to_string(
        fixture
            .repo_root
            .join(".decapod/data/maintenance/audit.ndjson"),
    )
    .expect("maintenance audit log");
    assert!(
        audit_raw.contains("\"agent_id\":\"local-operator\"")
            && audit_raw.contains("\"capability\":\"db.recover\"")
            && audit_raw.contains("\"implies_validation_ready\":false"),
        "expected redacted local-operator audit record, got: {audit_raw}"
    );
    assert!(
        !audit_raw.contains(fixture.repo_root.to_string_lossy().as_ref()),
        "operator audit log must redact absolute repo root path"
    );

    // 4. Negative controls: worktree, DECAPOD_AGENT_ID, --governed, unmerged branch, and cloud
    //    backend MUST remain fail-closed under governed agent admission.
    let wt_attempt = operator_cmd(&alpha.worktree_dir)
        .args([
            "data",
            "db",
            "recover",
            "--preserve-original-at",
            ".decapod/data/wt-denied.db",
        ])
        .output()
        .expect("worktree attempt");
    assert!(!wt_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&wt_attempt.stderr).contains("AGENT_IDENTITY_UNAUTHENTICATED"),
        "worktree invocation must stay governed: {}",
        String::from_utf8_lossy(&wt_attempt.stderr)
    );

    let root_session = fixture
        .decapod_cmd(&fixture.repo_root, "agent-2720-root", None)
        .args(["session", "acquire"])
        .output()
        .expect("root session acquire");
    assert!(
        root_session.status.success(),
        "root session acquire failed: {}",
        String::from_utf8_lossy(&root_session.stderr)
    );
    let root_password = String::from_utf8_lossy(&root_session.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("Password: ").map(|s| s.trim().to_string()))
        .expect("root session password");

    let agent_env_attempt = fixture
        .decapod_cmd(&fixture.repo_root, "agent-2720-root", Some(&root_password))
        .args([
            "data",
            "db",
            "recover",
            "--preserve-original-at",
            ".decapod/data/env-denied.db",
        ])
        .output()
        .expect("agent env attempt");
    assert!(!agent_env_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&agent_env_attempt.stderr).contains("WORKTREE_CUSTODY_REQUIRED"),
        "DECAPOD_AGENT_ID on main root must stay governed: {}",
        String::from_utf8_lossy(&agent_env_attempt.stderr)
    );

    let governed_flag_attempt = operator_cmd(&fixture.repo_root)
        .args([
            "data",
            "db",
            "recover",
            "--governed",
            "--preserve-original-at",
            ".decapod/data/flag-denied.db",
        ])
        .output()
        .expect("governed flag attempt");
    assert!(!governed_flag_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&governed_flag_attempt.stderr)
            .contains("AGENT_IDENTITY_UNAUTHENTICATED"),
        "--governed must force governed admission: {}",
        String::from_utf8_lossy(&governed_flag_attempt.stderr)
    );

    assert!(
        Command::new("git")
            .args(["checkout", "-b", "feature/unmerged-2720"])
            .current_dir(&fixture.repo_root)
            .output()
            .unwrap()
            .status
            .success()
    );
    let unmerged_attempt = operator_cmd(&fixture.repo_root)
        .args(["data", "db", "verify"])
        .output()
        .expect("unmerged branch attempt");
    assert!(!unmerged_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&unmerged_attempt.stderr)
            .contains("AGENT_IDENTITY_UNAUTHENTICATED"),
        "non-protected branch must not enter direct local operator mode: {}",
        String::from_utf8_lossy(&unmerged_attempt.stderr)
    );
    assert!(
        Command::new("git")
            .args(["checkout", "master"])
            .current_dir(&fixture.repo_root)
            .output()
            .unwrap()
            .status
            .success()
    );

    let main_cfg_path = fixture.repo_root.join(".decapod/config.toml");
    let orig_cfg = fs::read_to_string(&main_cfg_path).unwrap();
    let cloud_cfg = orig_cfg
        .replace("backend = \"local\"", "backend = \"darkmatter\"")
        .replace("backend = \"sqlite\"", "backend = \"darkmatter\"");
    let cloud_cfg = if cloud_cfg == orig_cfg {
        orig_cfg.replace("[repo]\n", "[repo]\nbackend = \"darkmatter\"\n")
    } else {
        cloud_cfg
    };
    fs::write(&main_cfg_path, cloud_cfg).unwrap();
    let cloud_attempt = operator_cmd(&fixture.repo_root)
        .args(["data", "db", "verify"])
        .output()
        .expect("cloud backend attempt");
    assert!(!cloud_attempt.status.success());
    assert!(
        String::from_utf8_lossy(&cloud_attempt.stderr).contains("AGENT_IDENTITY_UNAUTHENTICATED"),
        "backend=darkmatter must never use direct local SQLite operator mode: {}",
        String::from_utf8_lossy(&cloud_attempt.stderr)
    );
    fs::write(&main_cfg_path, orig_cfg).unwrap();
}

#[test]
fn governed_db_recover_validates_same_parent_data_dir_and_recovers_end_to_end() {
    let fixture = GovernedRepoFixture::new_in_recovery_dir();
    let owner = fixture.spawn_claimed_agent("owner-2720", "gov-recover");

    // Configure explicit owner_repair_enabled = true + db.recover allowlist + RBAC owner role.
    let cfg_path = fixture.repo_root.join(".decapod/config.toml");
    let current = fs::read_to_string(&cfg_path).unwrap();
    let updated = format!(
        "{}\n\n[governance.db_maintenance]\nenabled = true\nowner_repair_enabled = true\nallowed = [\"db.verify\", \"db.backup\", \"db.recover\"]\n\n[governance.rbac.actor_roles]\nowner-2720 = [\"owner\"]\n",
        current.trim_end()
    );
    fs::write(&cfg_path, updated).unwrap();

    // 1. Archive path under `.decapod/backups/` is rejected with explicit typed code because
    //    Dactyl requires the archive to share the `.decapod/data/` parent directory.
    let wrong_parent = fixture
        .decapod_cmd(&owner.worktree_dir, &owner.agent_id, Some(&owner.password))
        .args([
            "data",
            "db",
            "maintain",
            "recover",
            "--preserve-original-at",
            ".decapod/backups/wrong-parent.db",
        ])
        .output()
        .expect("wrong parent recover");
    assert!(!wrong_parent.status.success());
    assert!(
        String::from_utf8_lossy(&wrong_parent.stderr).contains("RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR"),
        "expected RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR, got: {}",
        String::from_utf8_lossy(&wrong_parent.stderr)
    );

    // 2. Archive path directly inside `.decapod/data/` passes governed validation and invokes
    //    Dactyl's recovery primitive (never failing with recovery_paths_must_share_parent).
    let archive_rel = ".decapod/data/governed-recover-2720.db";
    let ok_parent = fixture
        .decapod_cmd(&owner.worktree_dir, &owner.agent_id, Some(&owner.password))
        .args([
            "data",
            "db",
            "maintain",
            "recover",
            "--preserve-original-at",
            archive_rel,
        ])
        .output()
        .expect("governed recover");
    let stderr = String::from_utf8_lossy(&ok_parent.stderr);
    assert!(
        !stderr.contains("recovery_paths_must_share_parent")
            && !stderr.contains("BACKUP_DESTINATION_OUTSIDE_BOUNDARY")
            && !stderr.contains("RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR"),
        "governed recover hit archive-parent bug: {stderr}"
    );
    if cfg!(any(target_os = "linux", target_os = "android")) {
        assert!(
            ok_parent.status.success(),
            "governed recover failed on Linux: stdout={} stderr={stderr}",
            String::from_utf8_lossy(&ok_parent.stdout)
        );
        let json: serde_json::Value = serde_json::from_slice(&ok_parent.stdout).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["operation"], "recover");
        assert!(fixture.repo_root.join(archive_rel).is_file());
    } else {
        assert!(!ok_parent.status.success());
        assert!(
            stderr.contains("secure_recovery_unsupported"),
            "expected typed non-linux refusal, got: {stderr}"
        );
    }
}
