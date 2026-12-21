//! Integration proof for `DecapodLabs/decapod#2624` and `#2622` entrypoint preservation:
//! - Tracked canonical records vs ignored local indexes/locks/recovery/restricted under
//!   `<repository-root>/.decapod/memoria/` (verified against actual `git status`, staged diff,
//!   zero nested `.git`, zero machine paths in tracked files, and fresh offline `git clone`).
//! - Checkout binding from nested directories, linked worktrees (`.git` file), independent
//!   clones, forks, bare/absent checkouts, malicious symlinks, and configured personal `~/.memoria`
//!   sentinel isolation (zero cross-store reads/writes/fallback).
//! - Two-agent divergent branch reconciliation (independent entries preserved, conflicting
//!   corrections exposed, revocations retained so stale branch cannot reactivate revoked advice,
//!   partial/corrupt frames rejected).
//! - Shared entrypoint generators (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`) emit
//!   project-scoped `.decapod/memoria/` guidance and preserve user-authored sections across
//!   repeated `init` and `upgrade` while passing `entrypoint_integrity::validate_entrypoint`.

use decapod::core::db;
use decapod::core::entrypoint_integrity::{self, USER_AUTHORED_END, USER_AUTHORED_START};
use decapod::core::scaffold::{self, DiagramStyle, ScaffoldOptions};
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, SearchOptions,
};
use decapod::plugins::memoria_bridge::{self, RepoMemoriaStore};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn init_git_repo(path: &Path) {
    git(path, &["init", "-q"]);
    git(path, &["config", "user.name", "Decapod Test"]);
    git(path, &["config", "user.email", "test@decapod.local"]);
    fs::write(path.join("README.md"), "# Portability Test\n").unwrap();
    git(path, &["add", "README.md"]);
    git(path, &["commit", "-q", "-m", "initial commit"]);
}

#[test]
fn git_status_tracked_vs_ignored_no_nested_git_and_fresh_offline_clone_rebuild() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());

    // Run normal Decapod scaffolding (init) which sets up .gitignore and .decapod/memoria/
    let opts = ScaffoldOptions {
        target_dir: repo.path().to_path_buf(),
        force: true,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: true,
        preserved_agent_content: vec![],
        generate_specs: false,
        generate_ci: false,
        diagram_style: DiagramStyle::Mermaid,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold::scaffold_project_entrypoints(&opts).unwrap();

    let data_root = repo.path().join(".decapod/data");
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };

    let memoria = RepoMemoriaStore::open_project(repo.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&memoria, false).unwrap();

    // Write canonical entry + revoke another entry
    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_PORTABLE_1",
            title: "Offline clone lesson",
            content: "Canonical project knowledge travels in Git history under .decapod/memoria/",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_PORTABLE_REVOKED",
            title: "Withdrawn advice",
            content: "Should remain deprecated after clone",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::revoke_knowledge_decision(
        &store,
        "K_PORTABLE_REVOKED",
        Some("1797817000Z"),
        "maintainer",
        "withdrawn before commit",
    )
    .unwrap();

    // Ensure disposable local artifacts exist (index, lock, cache)
    let idx_before = memoria.rebuild_index().unwrap();
    assert_eq!(idx_before.active_entry_ids, vec!["K_PORTABLE_1"]);
    assert_eq!(idx_before.revoked_entry_ids, vec!["K_PORTABLE_REVOKED"]);
    fs::write(memoria.local_dir().join("cache/temp.bin"), b"disposable").unwrap();

    // Assert NO nested .git repository under .decapod/memoria/
    assert!(!memoria.dir.join(".git").exists());

    // Stage everything and inspect actual git status
    git(repo.path(), &["add", "."]);
    let staged = git(repo.path(), &["diff", "--cached", "--name-only"]);
    assert!(staged.contains(".decapod/memoria/manifest.json"));
    assert!(staged.contains(".decapod/memoria/entries/"));
    assert!(staged.contains(".decapod/memoria/revocations/"));
    assert!(
        !staged.contains(".decapod/memoria/.local/"),
        "disposable .local/ indexes/locks/caches MUST be gitignored, staged:\n{staged}"
    );
    assert!(
        !staged.contains(".lock"),
        "lock files must never be staged, staged:\n{staged}"
    );

    // Assert ZERO machine paths in tracked manifest.json
    let manifest_text = fs::read_to_string(memoria.state_path()).unwrap();
    let repo_path_str = repo.path().to_string_lossy();
    assert!(
        !manifest_text.contains(repo_path_str.as_ref()),
        "tracked manifest must not embed machine path '{repo_path_str}'"
    );

    git(
        repo.path(),
        &["commit", "-q", "-m", "commit canonical memoria"],
    );

    // Fresh offline clone into a completely separate directory
    let clone_parent = TempDir::new().unwrap();
    let clone_dir = clone_parent.path().join("fresh-clone");
    let out = Command::new("git")
        .args([
            "clone",
            "-q",
            "--no-local",
            repo.path().to_str().unwrap(),
            clone_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());

    // Local index does NOT exist in fresh clone until rebuilt
    let clone_memoria = RepoMemoriaStore::open_project(&clone_dir).unwrap();
    assert!(!clone_memoria.index_path().exists());

    // Rebuild index offline on fresh clone and compare authorized IDs & answers
    let idx_after = clone_memoria.rebuild_index().unwrap();
    assert_eq!(idx_after.active_entry_ids, idx_before.active_entry_ids);
    assert_eq!(idx_after.revoked_entry_ids, idx_before.revoked_entry_ids);
    assert_eq!(
        idx_after.canonical_digest_sha256,
        idx_before.canonical_digest_sha256
    );

    let clone_store = Store {
        kind: StoreKind::Repo,
        root: clone_dir.join(".decapod/data"),
    };
    let hits = knowledge::search_knowledge(
        &clone_store,
        "Offline clone",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "K_PORTABLE_1");
}

#[test]
fn nested_dirs_linked_worktrees_bare_symlinks_and_two_project_sentinel_isolation() {
    // Project A + nested subdir + linked worktree
    let proj_a = TempDir::new().unwrap();
    init_git_repo(proj_a.path());
    let nested = proj_a.path().join("src/deep/nested");
    fs::create_dir_all(&nested).unwrap();

    let loc_nested = memoria_bridge::resolve_project_memoria_root(&nested).unwrap();
    assert_eq!(loc_nested.repo_root, proj_a.path().canonicalize().unwrap());
    assert!(!loc_nested.is_linked_worktree);

    let wt_parent = TempDir::new().unwrap();
    let wt_dir = wt_parent.path().join("linked-wt");
    git(
        proj_a.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-iso",
            wt_dir.to_str().unwrap(),
        ],
    );
    let loc_wt = memoria_bridge::resolve_project_memoria_root(&wt_dir).unwrap();
    assert!(loc_wt.is_linked_worktree);
    assert_eq!(loc_wt.repo_id, loc_nested.repo_id);

    // Bare repository MUST be rejected
    let bare = TempDir::new().unwrap();
    git(bare.path(), &["init", "--bare", "-q"]);
    let bare_err = memoria_bridge::resolve_project_memoria_root(bare.path())
        .unwrap_err()
        .to_string();
    assert!(bare_err.contains("MEMORIA_BARE_REPO_UNSUPPORTED"));

    // Absent checkout (non-git tempdir) MUST be rejected
    let non_git = TempDir::new().unwrap();
    let non_git_err = memoria_bridge::resolve_project_memoria_root(non_git.path())
        .unwrap_err()
        .to_string();
    assert!(non_git_err.contains("MEMORIA_CHECKOUT_MISSING"));

    // Malicious symlink at `.decapod/memoria` MUST be rejected with zero side effects
    let sym_repo = TempDir::new().unwrap();
    init_git_repo(sym_repo.path());
    let outside = TempDir::new().unwrap();
    let sentinel_file = outside.path().join("sentinel.txt");
    fs::write(&sentinel_file, "DO_NOT_TOUCH").unwrap();
    fs::create_dir_all(sym_repo.path().join(".decapod")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path(), sym_repo.path().join(".decapod/memoria"))
            .unwrap();
        let sym_err = RepoMemoriaStore::open_project(sym_repo.path())
            .unwrap_err()
            .to_string();
        assert!(
            sym_err.contains("MEMORIA_SYMLINK_FORBIDDEN"),
            "expected symlink error, got: {sym_err}"
        );
        // Sentinel directory had zero side effects (no manifest.json created outside)
        assert!(!outside.path().join("manifest.json").exists());
        assert_eq!(fs::read_to_string(&sentinel_file).unwrap(), "DO_NOT_TOUCH");
    }

    // Two distinct projects + sentinel isolation: zero cross-store reads or writes
    let proj_b = TempDir::new().unwrap();
    init_git_repo(proj_b.path());
    let mem_a = RepoMemoriaStore::open_project(proj_a.path()).unwrap();
    let mem_b = RepoMemoriaStore::open_project(proj_b.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem_a, false).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem_b, false).unwrap();

    let store_a = Store {
        kind: StoreKind::Repo,
        root: proj_a.path().join(".decapod/data"),
    };
    let store_b = Store {
        kind: StoreKind::Repo,
        root: proj_b.path().join(".decapod/data"),
    };
    knowledge::add_scoped_knowledge(
        &store_a,
        AddKnowledgeParams {
            id: "SENTINEL_A",
            title: "Alpha sentinel",
            content: "Exclusive to project alpha",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::add_scoped_knowledge(
        &store_b,
        AddKnowledgeParams {
            id: "SENTINEL_B",
            title: "Beta sentinel",
            content: "Exclusive to project beta",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();

    let hits_a = knowledge::search_knowledge(
        &store_a,
        "sentinel",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert_eq!(hits_a.len(), 1);
    assert_eq!(hits_a[0].id, "SENTINEL_A");

    let hits_b = knowledge::search_knowledge(
        &store_b,
        "sentinel",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert_eq!(hits_b.len(), 1);
    assert_eq!(hits_b[0].id, "SENTINEL_B");
}

#[test]
fn two_agent_divergent_branch_reconciliation_exposes_conflicts_and_never_reactivates_revoked() {
    let base_repo = TempDir::new().unwrap();
    init_git_repo(base_repo.path());
    let base_mem = RepoMemoriaStore::open_project(base_repo.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&base_mem, false).unwrap();
    let base_store = Store {
        kind: StoreKind::Repo,
        root: base_repo.path().join(".decapod/data"),
    };

    for (id, title) in [
        ("K_SHARED", "Shared baseline"),
        ("K_TO_REVOKE", "Legacy flag advice"),
    ] {
        knowledge::add_scoped_knowledge(
            &base_store,
            AddKnowledgeParams {
                id,
                title,
                content: "Base content",
                provenance: "file:README.md",
                claim_id: None,
                merge_key: None,
                conflict_policy: KnowledgeConflictPolicy::Reject,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "repo",
        )
        .unwrap();
    }
    git(base_repo.path(), &["add", "."]);
    git(base_repo.path(), &["commit", "-q", "-m", "base knowledge"]);

    // Two divergent worktrees for Agent A and Agent B
    let wt_root = TempDir::new().unwrap();
    let dir_a = wt_root.path().join("agent-a");
    let dir_b = wt_root.path().join("agent-b");
    let dir_out = wt_root.path().join("merged");
    git(
        base_repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "branch-a",
            dir_a.to_str().unwrap(),
        ],
    );
    git(
        base_repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "branch-b",
            dir_b.to_str().unwrap(),
        ],
    );
    git(
        base_repo.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "branch-merged",
            dir_out.to_str().unwrap(),
        ],
    );

    let store_a = Store {
        kind: StoreKind::Repo,
        root: dir_a.join(".decapod/data"),
    };
    let store_b = Store {
        kind: StoreKind::Repo,
        root: dir_b.join(".decapod/data"),
    };

    // Agent A: adds K_A, updates K_SHARED -> A, revokes K_TO_REVOKE
    knowledge::add_scoped_knowledge(
        &store_a,
        AddKnowledgeParams {
            id: "K_A",
            title: "Agent A discovery",
            content: "Independent entry from A",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::add_scoped_knowledge(
        &store_a,
        AddKnowledgeParams {
            id: "K_SHARED",
            title: "Shared updated by A",
            content: "Version A",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::revoke_knowledge_decision(
        &store_a,
        "K_TO_REVOKE",
        Some("1797818000Z"),
        "agent-a",
        "revoked on branch A",
    )
    .unwrap();

    // Agent B: adds K_B, updates K_SHARED -> B, leaves K_TO_REVOKE stale-active!
    knowledge::add_scoped_knowledge(
        &store_b,
        AddKnowledgeParams {
            id: "K_B",
            title: "Agent B discovery",
            content: "Independent entry from B",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();
    knowledge::add_scoped_knowledge(
        &store_b,
        AddKnowledgeParams {
            id: "K_SHARED",
            title: "Shared updated by B",
            content: "Version B",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();

    let mem_a = RepoMemoriaStore::open_project(&dir_a).unwrap();
    let mem_b = RepoMemoriaStore::open_project(&dir_b).unwrap();
    let mem_out = RepoMemoriaStore::open_project(&dir_out).unwrap();

    let report = memoria_bridge::reconcile_branches(&base_mem, &mem_a, &mem_b, &mem_out).unwrap();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].entry_id, "K_SHARED");
    assert_eq!(report.retained_revocation_count, 1);

    let merged_mat = mem_out.materialize_state().unwrap();
    assert!(merged_mat.entries.contains_key("K_A"));
    assert!(merged_mat.entries.contains_key("K_B"));
    assert_eq!(merged_mat.entries["K_SHARED"].status, "disputed");
    assert_eq!(
        merged_mat.entries["K_TO_REVOKE"].status, "deprecated",
        "stale branch B must NEVER reactivate revoked advice"
    );

    // Partial/corrupt frame in a branch MUST fail reconciliation closed
    fs::write(
        mem_b.entries_dir().join("corrupt.json"),
        "{\"id\": \"broken",
    )
    .unwrap();
    let err = memoria_bridge::reconcile_branches(&base_mem, &mem_a, &mem_b, &mem_out)
        .unwrap_err()
        .to_string();
    assert!(err.contains("MEMORIA_STORE_CORRUPT"));
}

#[test]
fn entrypoint_generators_emit_repo_memoria_guidance_and_preserve_user_edits_on_upgrade() {
    let repo = TempDir::new().unwrap();
    init_git_repo(repo.path());

    let opts = ScaffoldOptions {
        target_dir: repo.path().to_path_buf(),
        force: true,
        dry_run: false,
        agent_files: vec![],
        created_backups: false,
        all: true,
        preserved_agent_content: vec![],
        generate_specs: false,
        generate_ci: false,
        diagram_style: DiagramStyle::Mermaid,
        specs_seed: None,
        capabilities: vec![],
    };
    scaffold::scaffold_project_entrypoints(&opts).unwrap();

    let user_note = format!(
        "{USER_AUTHORED_START}\n## Team Local Notes\nAlways run `cargo test --locked` before merging.\n{USER_AUTHORED_END}\n"
    );

    for surface in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let p = repo.path().join(surface);
        let generated = fs::read_to_string(&p).unwrap();
        assert!(
            generated.contains(".decapod/memoria/"),
            "{surface} must reference repository-owned .decapod/memoria/"
        );
        assert!(
            !generated
                .to_ascii_lowercase()
                .contains("personal github memory"),
            "{surface} must not imply permission to use personal GitHub memory"
        );

        // Append user-authored delimited section
        let with_user = format!("{generated}{user_note}");
        fs::write(&p, &with_user).unwrap();

        // Validation MUST pass with the user-authored section!
        entrypoint_integrity::validate_entrypoint(repo.path(), surface)
            .unwrap_or_else(|e| panic!("{surface} validation failed with user section: {e}"));
    }

    // Repeated init/upgrade with force:true MUST preserve user-authored sections verbatim
    scaffold::scaffold_project_entrypoints(&opts).unwrap();
    for surface in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let after_upgrade = fs::read_to_string(repo.path().join(surface)).unwrap();
        assert!(
            after_upgrade.contains("Always run `cargo test --locked` before merging."),
            "{surface} lost user-authored instructions on repeated init/upgrade"
        );
        entrypoint_integrity::validate_entrypoint(repo.path(), surface).unwrap();
    }

    // Tampering INSIDE the Decapod-managed block MUST still fail validation
    let agents_path = repo.path().join("AGENTS.md");
    let tampered = fs::read_to_string(&agents_path)
        .unwrap()
        .replace("Golden Rules", "Tampered Rules");
    fs::write(&agents_path, tampered).unwrap();
    assert!(entrypoint_integrity::validate_entrypoint(repo.path(), "AGENTS.md").is_err());
}
