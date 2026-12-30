// Moved from src/decapod/plugins/container.rs
use super::*;
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn disable_container_runtime_override(
    repo_root: &Path,
    reason: &str,
    remediation: &str,
) -> Result<bool, error::DecapodError> {
    let path = override_file_path(repo_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(error::DecapodError::IoError)?;
    }
    let mut content = if path.exists() {
        fs::read_to_string(&path).map_err(error::DecapodError::IoError)?
    } else {
        String::new()
    };
    if content.contains(CONTAINER_DISABLE_MARKER) {
        return Ok(false);
    }
    if !content.ends_with('\n') && !content.is_empty() {
        content.push('\n');
    }
    content.push_str(
        "\n### plugins/CONTAINER\n\
## Runtime Guard Override (auto-generated)\n\
",
    );
    content.push_str(CONTAINER_DISABLE_MARKER);
    content.push('\n');
    content.push_str(&format!("reason: {reason}\n"));
    content.push_str(&format!("remediation: {remediation}\n"));
    content.push_str("warning: disabling isolated containers increases risk of concurrent agents stepping on each other.\n");
    fs::write(path, content).map_err(error::DecapodError::IoError)?;
    Ok(true)
}

#[test]
fn docker_spec_contains_safety_flags_and_sdlc_steps() {
    let repo = PathBuf::from("/tmp/repo");
    let workspace = PathBuf::from("/tmp/repo/.decapod/workspaces/w1");
    let spec = build_docker_spec(
        "docker",
        &repo,
        &workspace,
        "rust:1.96.1",
        "agent-a",
        "cargo test -q",
        "ahr/branch",
        "master",
        "2g",
        "2.0",
        None,
        Some("R_123"),
        false,
        false,
    )
    .expect("spec");

    let joined = spec.args.join(" ");
    assert!(joined.contains("--rm"));
    assert!(joined.contains("--cap-drop ALL"));
    assert!(joined.contains("--security-opt no-new-privileges:true"));
    assert!(!joined.contains("-e PATH="));
    assert!(
        joined.contains("-v /tmp/repo/.decapod/workspaces/w1:/tmp/repo/.decapod/workspaces/w1")
    );
    assert!(
        joined
            .contains("-v /tmp/repo/.decapod/data:/tmp/repo/.decapod/workspaces/w1/.decapod/data")
    );
    assert!(
        !spec
            .args
            .iter()
            .any(|arg| arg == "/tmp/repo/.decapod:/tmp/repo/.decapod/workspaces/w1/.decapod")
    );
    assert!(joined.contains("-v /tmp/repo/.decapod/data:/tmp/repo/.decapod/data"));
    assert!(joined.contains("DECAPOD_LOCAL_ONLY=1"));
    assert!(joined.contains("decapod() { cargo run --quiet --bin decapod -- \"$@\"; }"));
    assert!(joined.contains("git_safe checkout -B 'ahr/branch'"));
    assert!(!joined.contains("git_safe fetch --no-write-fetch-head origin 'master'"));
    assert!(!joined.contains("git_safe rebase origin/'master'"));
    assert!(joined.contains("decapod update"));
    assert!(
        joined.find("decapod govern artifacts checkpoint").unwrap()
            < joined.find("git_safe commit -m").unwrap()
    );
    assert!(!joined.contains("git_safe push -u origin HEAD"));
    assert!(!joined.contains("gh auth status"));
    assert!(!joined.contains("gh pr create --base 'master' --head 'ahr/branch'"));
}

#[test]
fn docker_spec_local_only_avoids_remote_git_operations() {
    let repo = PathBuf::from("/tmp/repo");
    let workspace = PathBuf::from("/tmp/repo/.decapod/workspaces/w1");
    let spec = build_docker_spec(
        "docker",
        &repo,
        &workspace,
        "rust:1.96.1",
        "agent-a",
        "cargo test -q",
        "ahr/branch",
        "master",
        "2g",
        "2.0",
        None,
        Some("R_123"),
        false,
        true,
    )
    .expect("spec");

    let joined = spec.args.join(" ");
    assert!(joined.contains("DECAPOD_LOCAL_ONLY=1"));
    assert!(!joined.contains("git_safe fetch --no-write-fetch-head origin 'master'"));
    assert!(!joined.contains("git_safe rebase origin/'master'"));
    assert!(!joined.contains("git_safe push -u origin"));
    assert!(!joined.contains("gh pr create --base 'master' --head 'ahr/branch'"));
    assert!(!joined.contains("ssh-keyscan -t ed25519 github.com"));
    assert!(joined.contains("git_safe checkout -B 'ahr/branch' 'master'"));
}

#[test]
fn podman_spec_does_not_force_host_uid_mapping() {
    let repo = PathBuf::from("/tmp/repo");
    let workspace = PathBuf::from("/tmp/repo/.decapod/workspaces/w1");
    let spec = build_docker_spec(
        "podman",
        &repo,
        &workspace,
        "rust:1.96.1",
        "agent-a",
        "decapod validate",
        "ahr/branch",
        "master",
        "2g",
        "2.0",
        None,
        Some("R_123"),
        false,
        true,
    )
    .expect("spec");

    assert!(
        !spec.args.iter().any(|arg| arg == "--user"),
        "rootless podman should use its default user namespace for mounted worktree writes"
    );
}

#[cfg(unix)]
fn write_executable_fixture(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    // Keep the writable descriptor out of the parent test process so parallel
    // forks cannot inherit it and trigger Linux ETXTBSY (#1838).
    let written = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\"", "write-exec-fixture"])
        .arg(script)
        .arg(path)
        .output()
        .expect("write executable fixture in child process");
    assert!(
        written.status.success(),
        "write executable fixture {}: {}",
        path.display(),
        String::from_utf8_lossy(&written.stderr)
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable fixture");
}

#[test]
fn podman_machine_start_is_quiet_headless_and_noninteractive() {
    let args = podman_machine_start_args();
    assert_eq!(
        args,
        [
            "machine",
            "start",
            "--quiet",
            "--no-info",
            "--update-connection=false"
        ]
    );
    verify_headless_podman_machine_args(&args).expect("default args must remain headless");
    for forbidden in [
        vec!["machine", "start", "--log-level=debug"],
        vec!["machine", "start", "--log-level", "debug"],
        vec!["machine", "start", "-l", "debug"],
        vec!["machine", "start", "--log-level=trace"],
        vec!["machine", "start", "--gui"],
    ] {
        assert!(
            verify_headless_podman_machine_args(&forbidden).is_err(),
            "expected headless guard to reject {forbidden:?}"
        );
    }
}

#[test]
fn vfkit_headless_invariant_rejects_gui_and_display_input_devices() {
    let headless_vfkit = [
        "--cpus",
        "8",
        "--memory",
        "12288",
        "--device",
        "virtio-blk,path=/tmp/machine.raw",
        "--device",
        "virtio-rng",
        "--device",
        "virtio-vsock,port=1025,socketURL=/tmp/machine.sock,listen",
        "--device",
        "virtio-serial,logFilePath=/tmp/machine.log",
        "--device",
        "virtio-net,unixSocketPath=/tmp/gvproxy.sock",
        "--timesync",
        "vsockPort=1234",
    ];
    verify_headless_vfkit_args(&headless_vfkit).expect("headless vfkit args must pass");

    for gui_args in [
        vec!["--cpus", "4", "--gui"],
        vec!["--device", "virtio-gpu,width=1920,height=1080"],
        vec!["--device", "virtio-input,keyboard"],
        vec!["--device", "virtio-input,pointing"],
    ] {
        assert!(
            verify_headless_vfkit_args(&gui_args).is_err(),
            "expected headless vfkit check to reject {gui_args:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn podman_machine_start_captures_output_without_reading_terminal_input() {
    let root = tempdir().expect("tempdir");
    let args_file = root.path().join("args");
    let env_file = root.path().join("env");
    let fake_runtime = root.path().join("podman");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf 'PODMAN=%s\\nCONTAINERS=%s\\n' \"${{PODMAN_LOG_LEVEL:-}}\" \"${{CONTAINERS_LOG_LEVEL:-}}\" > '{}'\nif IFS= read -r line; then exit 42; fi\nprintf 'captured\\n'\n",
        args_file.display(),
        env_file.display()
    );
    write_executable_fixture(&fake_runtime, &script);

    let output = start_podman_machine_quietly(fake_runtime.to_str().expect("runtime path"))
        .expect("start fake podman");
    assert!(output.status.success(), "stdin must be non-interactive");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "captured\n");
    assert_eq!(
        fs::read_to_string(args_file)
            .expect("read arguments")
            .lines()
            .collect::<Vec<_>>(),
        vec![
            "machine",
            "start",
            "--quiet",
            "--no-info",
            "--update-connection=false"
        ]
    );
    assert_eq!(
        fs::read_to_string(env_file).expect("read env"),
        "PODMAN=\nCONTAINERS=\n"
    );

    let diag = format_machine_start_diagnostic(Some(&output));
    assert!(diag.contains("podman machine start (headless):"));
    assert!(diag.contains("captured"));
    assert!(!diag.contains("--log-level=debug"));
    assert!(!diag.contains("--gui"));
}

#[test]
fn sanitize_name_normalizes_agent_identifiers() {
    assert_eq!(sanitize_name("Agent_One"), "agent-one");
    assert_eq!(sanitize_name("  team/a  "), "team-a");
}

#[test]
fn default_branch_name_includes_agent_and_task() {
    let branch = default_branch_name("Agent_One", Some("R_ABC-123"));
    assert_eq!(branch, "agent/agent-one/r-abc-123");
}

#[test]
fn configured_base_branch_is_used_when_cli_override_is_absent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".decapod")).expect("config dir");
    std::fs::write(
            tmp.path().join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\nspecs = true\nci = true\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\n",
        )
        .expect("write config");

    assert_eq!(resolve_base_branch(tmp.path(), None), "main");
    assert_eq!(resolve_base_branch(tmp.path(), Some("release")), "release");
}

#[test]
fn generated_workspace_dockerfile_includes_decapod_and_rust_when_needed() {
    let content = render_generated_dockerfile(&ProjectCapabilities {
        primary_language: Some(ProjectLanguage::Rust),
        rust: true,
        node: false,
        python: false,
        go: false,
    });
    assert!(content.contains(&format!(
        "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v{}-debian",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(content.contains("FROM $DECAPOD_IMAGE"));
    assert!(content.contains("ARG DECAPOD_USE_LOCAL_BINARY=0"));
    assert!(content.contains("ARG DECAPOD_WORKSPACE_PATH=unknown"));
    assert!(content.contains("LABEL org.decapod.managed=\"workspace\""));
    assert!(content.contains("LABEL org.decapod.workspace.path=\"$DECAPOD_WORKSPACE_PATH\""));
    assert!(content.contains("git"));
    assert!(content.contains("openssh-client"));
    assert!(content.contains("coreutils"));
    assert!(content.contains("sqlite-libs"));
    assert!(content.contains("libsqlite3-0"));
    assert!(content.contains("rust"));
    assert!(content.contains("rustc"));
    assert!(content.contains("cargo"));
    assert!(!content.contains("sqlite-dev"));
    assert!(!content.contains("sqlite-static"));
    assert!(content.contains(&format!(
        "ARG DECAPOD_VERSION={}",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(content.contains("COPY .decapod/managed/decapod /usr/local/bin/decapod.local"));
    assert!(content.contains("DECAPOD_USE_LOCAL_BINARY"));
    assert!(content.contains("cp /usr/local/bin/decapod.local /usr/local/bin/decapod"));
    assert!(content.contains("/usr/local/bin/decapod --help >/dev/null"));
}

#[test]
fn generated_workspace_dockerfile_layers_project_packages_on_decapod_image() {
    let content = render_generated_dockerfile(&ProjectCapabilities {
        primary_language: Some(ProjectLanguage::Python),
        rust: false,
        node: false,
        python: false,
        go: false,
    });
    assert!(content.contains("FROM $DECAPOD_IMAGE"));
    assert!(content.contains("git"));
    assert!(content.contains("coreutils"));
    assert!(content.contains("python3"));
    assert!(content.contains("py3-pip"));
    assert!(content.contains("python3-pip"));
    assert!(content.contains("decapod.local"));
    assert!(!content.contains("nodejs"));
    assert!(!content.contains(" go "));
    assert!(!content.contains(" golang-go "));
}

#[test]
fn generated_profile_stages_current_decapod_binary() {
    let root = std::env::temp_dir().join(format!(
        "decapod-generated-profile-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    fs::create_dir_all(&root).expect("mkdir");
    let dockerfile = prepare_generated_container_profile(&root).expect("prepare profile");
    assert_eq!(
        dockerfile,
        root.join(".decapod")
            .join("managed")
            .join("Dockerfile.decapod")
    );
    assert!(
        root.join(".decapod")
            .join("managed")
            .join("decapod")
            .exists(),
        "current decapod binary should be staged into the ignored generated build context"
    );
    let content = fs::read_to_string(dockerfile).expect("read Dockerfile");
    assert!(content.contains("COPY .decapod/managed/decapod /usr/local/bin/decapod.local"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn generated_profile_migrates_legacy_dockerfile_without_overwriting_it() {
    let root = std::env::temp_dir().join(format!(
        "decapod-legacy-profile-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    let managed = root.join(".decapod").join("managed");
    fs::create_dir_all(&managed).expect("mkdir managed");
    let legacy = managed.join("Dockerfile");
    let legacy_content = "# project-specific workspace package\nRUN echo keep-me\n";
    fs::write(&legacy, legacy_content).expect("write legacy Dockerfile");

    let current = prepare_generated_container_profile(&root).expect("migrate profile");

    assert_eq!(
        current,
        root.join(".decapod")
            .join("managed")
            .join("Dockerfile.decapod")
    );
    assert!(!legacy.exists(), "legacy Dockerfile should be renamed");
    assert_eq!(
        fs::read_to_string(&current).expect("read migrated Dockerfile"),
        legacy_content,
        "migration must preserve project-specific Dockerfile content"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn generated_dockerfile_final_stage_uses_configured_primary_language() {
    let root = std::env::temp_dir().join(format!(
        "decapod-primary-language-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    fs::create_dir_all(root.join(".decapod")).expect("mkdir .decapod");
    fs::write(
        root.join(".decapod").join("config.toml"),
        r#"
[repo]
primary_languages = ["Python"]
"#,
    )
    .expect("write config");

    let content = generated_dockerfile_for_repo(&root);
    assert!(content.contains("FROM $DECAPOD_IMAGE"));
    assert!(content.contains("python3"));
    assert!(content.contains("py3-pip"));
    assert!(content.contains("decapod.local"));

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn local_generated_image_builds_generated_dockerfile_from_repo_context() {
    let root = std::env::temp_dir().join(format!(
        "decapod-local-image-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    fs::create_dir_all(&root).expect("mkdir repo");
    let fake_runtime = root.join("fake-runtime");
    let args_file = root.join("runtime-args.txt");
    write_executable_fixture(
        &fake_runtime,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            args_file.display()
        ),
    );

    let image = ensure_local_generated_workspace_image(fake_runtime.to_str().unwrap(), &root)
        .expect("local image");

    assert_eq!(
        image,
        format!(
            "decapod-local-{}:workspace",
            root.file_name().unwrap().to_string_lossy()
        )
    );
    let args = fs::read_to_string(&args_file).expect("runtime args");
    assert!(args.contains("build\n"));
    assert!(args.contains(&format!(
        "{}\n",
        root.join(".decapod")
            .join("managed")
            .join("Dockerfile.decapod")
            .display()
    )));
    assert!(
        args.ends_with(&format!("{}\n", root.display())),
        "build context should be the repository root, got: {args}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn container_failures_are_classified_for_common_validation_causes() {
    assert_eq!(
        classify_container_failure("", "fatal: unable to create index.lock: Permission denied").0,
        "container_workspace_permission_denied"
    );
    assert_eq!(
        classify_container_failure("", "fatal: refusing to fetch into branch").0,
        "container_branch_sync_checked_out"
    );
    assert_eq!(
        classify_container_failure("", "clang: invalid linker name in argument '-fuse-ld=lld'").0,
        "rust_toolchain_linker_config"
    );
}

#[test]
fn generated_dockerfile_expands_with_detected_stacks() {
    let content = render_generated_dockerfile(&ProjectCapabilities {
        primary_language: Some(ProjectLanguage::Go),
        rust: false,
        node: true,
        python: true,
        go: true,
    });
    assert!(content.contains("FROM $DECAPOD_IMAGE"));
    assert!(content.contains("nodejs"));
    assert!(content.contains("python3"));
    assert!(content.contains("go"));
}

#[test]
fn container_schema_includes_dockerfile_template_component() {
    let schema = schema();
    let component = schema
        .get("components")
        .and_then(|v| v.get("dockerfile_template"))
        .expect("dockerfile_template component exists");
    assert_eq!(
        component.get("path").and_then(|v| v.as_str()),
        Some(".decapod/managed/Dockerfile.decapod")
    );
    assert_eq!(
        component.get("extra_packages_env").and_then(|v| v.as_str()),
        Some("DECAPOD_CONTAINER_SYSTEM_PACKAGES")
    );
    assert_eq!(
        component
            .get("legacy_extra_packages_env")
            .and_then(|v| v.as_str()),
        Some("DECAPOD_CONTAINER_APK_PACKAGES")
    );
}

#[test]
fn disable_override_marks_container_runtime_disabled() {
    let root = std::env::temp_dir().join(format!(
        "decapod-container-override-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    fs::create_dir_all(&root).expect("mkdir");
    disable_container_runtime_override(&root, "test-reason", "test-remediation").expect("write");
    let override_path = root.join(".decapod").join("OVERRIDE.md");
    let content = fs::read_to_string(&override_path).expect("override");
    assert!(content.contains(CONTAINER_DISABLE_MARKER));
    assert!(content.contains("warning: disabling isolated containers"));
    assert!(container_runtime_disabled(&root).expect("disabled check"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn clear_override_strips_container_runtime_disabled_marker() {
    let root = std::env::temp_dir().join(format!(
        "decapod-container-clear-{}",
        crate::core::ulid::new_ulid().to_lowercase()
    ));
    fs::create_dir_all(&root).expect("mkdir");
    let wrote = disable_container_runtime_override(&root, "test-reason", "test-remediation")
        .expect("disable override");
    assert!(wrote, "override should be written");
    let cleared = clear_container_runtime_override(&root).expect("clear override");
    assert!(cleared, "disable marker should be removed");
    assert!(
        !container_runtime_disabled(&root).expect("disabled check"),
        "container disable marker should be cleared"
    );
    let content = fs::read_to_string(root.join(".decapod").join("OVERRIDE.md")).expect("read");
    assert!(
        !content.contains(CONTAINER_DISABLE_MARKER),
        "override should no longer contain the disable marker"
    );

    let _ = fs::remove_dir_all(root);
}

#[test]
fn managed_dockerfile_release_refresh_preserves_body_and_is_idempotent() {
    for ending in ["\n", "\r\n"] {
        for final_newline in [false, true] {
            let root = tempdir().expect("owned fixture");
            let path = managed_dockerfile_path(root.path());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut old = [
                "# Generated by decapod container profile",
                "# Workspace creation and validation refresh this pin only when the evaluating Decapod release changes.",
                "",
                "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.0.1-debian",
                "FROM $DECAPOD_IMAGE",
                "ARG DECAPOD_VERSION=0.0.1",
                "",
                "# Authored content and its whitespace remain unchanged.",
                "RUN echo 'keep 0.0.1 and v0.0.1-debian'  ",
            ].join(ending);
            if final_newline {
                old.push_str(ending);
            }
            let expected = old
                .replace(
                    "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.0.1-debian",
                    &format!(
                        "ARG DECAPOD_IMAGE={}",
                        expected_managed_decapod_image(expected_managed_decapod_version())
                    ),
                )
                .replace(
                    "ARG DECAPOD_VERSION=0.0.1",
                    &format!("ARG DECAPOD_VERSION={}", expected_managed_decapod_version()),
                );
            fs::write(&path, old).unwrap();
            assert!(refresh_managed_dockerfile_release(root.path()).unwrap());
            assert_eq!(fs::read_to_string(&path).unwrap(), expected);
            assert!(!refresh_managed_dockerfile_release(root.path()).unwrap());
            assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        }
    }
}

#[test]
fn managed_dockerfile_release_pin_accepts_current_debian_or_alpine() {
    let release = expected_managed_decapod_version();
    let debian = format!(
        "# Generated by decapod container profile\n\
         ARG DECAPOD_IMAGE={}\n\
         FROM $DECAPOD_IMAGE\n\
         ARG DECAPOD_VERSION={release}\n\
         RUN echo keep\n",
        expected_managed_decapod_image(release)
    );
    managed_dockerfile_matches_release(&debian, release).expect("debian pin");

    let alpine = format!(
        "# Generated by decapod container profile\n\
         ARG DECAPOD_IMAGE={}\n\
         FROM $DECAPOD_IMAGE\n\
         ARG DECAPOD_VERSION={release}\n",
        expected_managed_decapod_image_alpine(release)
    );
    managed_dockerfile_matches_release(&alpine, release).expect("alpine pin");
}

#[test]
fn managed_dockerfile_release_pin_rejects_stale_version() {
    let release = expected_managed_decapod_version();
    let stale = "\
# Generated by decapod container profile
ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.0.0-debian
FROM $DECAPOD_IMAGE
ARG DECAPOD_VERSION=0.0.0
";
    let err = managed_dockerfile_matches_release(stale, release).expect_err("stale pin");
    assert!(
        err.contains("DECAPOD_VERSION") || err.contains("does not match"),
        "expected version mismatch detail, got: {err}"
    );
}

#[test]
fn prepare_workspace_clone_inherits_parent_github_remote_and_remote_tip() {
    let tmp = tempdir().expect("tempdir");
    let origin = tmp.path().join("origin.git");
    let parent = tmp.path().join("parent");
    git(
        tmp.path(),
        &[
            "init",
            "--bare",
            "--initial-branch",
            "master",
            "-q",
            origin.to_str().unwrap(),
        ],
    );

    fs::create_dir_all(&parent).expect("parent");
    git(&parent, &["init", "-q"]);
    git(&parent, &["config", "user.email", "test@test.com"]);
    git(&parent, &["config", "user.name", "Test"]);
    git(&parent, &["checkout", "-q", "-b", "master"]);
    fs::create_dir_all(parent.join(".decapod")).expect("create .decapod");
    fs::write(
        parent.join(".decapod/config.toml"),
        "[repo]\nbase_branch = \"master\"\n[workspace]\nmin_free_bytes = 0\n",
    )
    .expect("write config.toml");
    fs::write(parent.join("README.md"), "stale\n").expect("readme");
    git(&parent, &["add", "README.md", ".decapod/config.toml"]);
    git(&parent, &["commit", "-m", "stale local main"]);
    git(
        &parent,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&parent, &["push", "-u", "origin", "master"]);

    // Advance origin without updating the parent's local master tip.
    let updater = tmp.path().join("updater");
    git(
        tmp.path(),
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            updater.to_str().unwrap(),
        ],
    );
    git(&updater, &["config", "user.email", "test@test.com"]);
    git(&updater, &["config", "user.name", "Test"]);
    fs::write(updater.join("README.md"), "remote tip\n").expect("advance");
    git(&updater, &["commit", "-am", "advance origin/master"]);
    git(&updater, &["push", "origin", "HEAD:master"]);

    git(
        &parent,
        &[
            "remote",
            "add",
            "upstream",
            "git@github.com:DecapodLabs/dactyl.git",
        ],
    );

    let workspace = prepare_workspace_clone(&parent, "agent/test-1259", "master", "docker")
        .expect("clone workspace");

    let head = Command::new("git")
        .args(["-C", workspace.path.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("workspace head");
    let remote_tip = Command::new("git")
        .args(["-C", origin.to_str().unwrap(), "rev-parse", "master"])
        .output()
        .expect("origin tip");
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        String::from_utf8_lossy(&remote_tip.stdout).trim(),
        "workspace must snapshot origin/master, not the stale local branch"
    );

    let inherited = Command::new("git")
        .args([
            "-C",
            workspace.path.to_str().unwrap(),
            "remote",
            "get-url",
            "upstream",
        ])
        .output()
        .expect("workspace upstream");
    assert!(inherited.status.success());
    assert_eq!(
        String::from_utf8_lossy(&inherited.stdout).trim(),
        "git@github.com:DecapodLabs/dactyl.git"
    );
}

#[test]
fn native_templates_preserve_master_bytes() {
    use sha2::{Digest, Sha256};

    // Independently compiled from master 5bf48f1f before extraction. These
    // goldens validate the old Rust escape decoding, not newly edited files.
    let startup = include_str!("../../../src/decapod/plugins/container/startup.sh");
    let dockerfile = include_str!("../../../src/decapod/plugins/container/Dockerfile.template");
    assert_eq!(
        format!("{:x}", Sha256::digest(startup.as_bytes())),
        "241b2ec486f69fd663f4df581c87745a0e5c41ca0cc11317b77dc4dd2df1e7b4"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(dockerfile.as_bytes())),
        "fa51174eabf68804067945e90cae6904c4d081e1b2be287585d2407b7705d5bf"
    );
    let rendered = format!(
        include_str!("../../../src/decapod/plugins/container/Dockerfile.template"),
        decapod_image = "example.invalid/decapod:v0.106.1-debian",
        decapod_version = "0.106.1",
        apk_pkg_line = "ca-certificates git",
        apt_pkg_line = "ca-certificates git openssh-client",
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(rendered.as_bytes())),
        "0a0d888cd844c9d29fa464054357aceb88fb320586bfc43103cd2c9aed1a4823"
    );
}

#[test]
fn container_scripts_preserve_the_already_prepared_branch() {
    for local_only in [true, false] {
        let script = build_container_script("echo governed", "agent/test", "main", local_only);
        assert!(
            script.contains("if [ \"$(git_safe branch --show-current)\" = 'agent/test' ]; then")
        );
        assert!(
            script.find("Preserve the creator's captured base").unwrap()
                < script.find("git_safe checkout -B").unwrap()
        );
        assert!(
            script.find("git_safe checkout -B").unwrap() < script.find("echo governed").unwrap()
        );
    }
}

#[test]
fn generated_container_script_keeps_newer_base_and_branch_local_governance() {
    let temp = tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "master"]);
    git(&repo, &["config", "user.name", "Container Tests"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("README"), "old main").unwrap();
    git(&repo, &["add", "README"]);
    git(&repo, &["commit", "-m", "old main"]);
    git(&repo, &["checkout", "-b", "accepted-remote"]);
    fs::write(repo.join("README"), "new accepted base").unwrap();
    git(&repo, &["commit", "-am", "new accepted base"]);
    let workspace = repo.join(".decapod/workspaces/branch");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test",
            workspace.to_str().unwrap(),
            "HEAD",
        ],
    );
    fs::create_dir_all(workspace.join(".decapod")).unwrap();
    fs::write(
        workspace.join(".decapod/governance.json"),
        "branch-local journal",
    )
    .unwrap();
    fs::create_dir_all(repo.join(".decapod")).unwrap();
    fs::write(
        repo.join(".decapod/governance.json"),
        "accepted host journal",
    )
    .unwrap();
    let home = temp.path().join("home");
    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    for (name, executable) in [
        ("git", "/usr/bin/git"),
        ("mkdir", "/bin/mkdir"),
        ("cat", "/bin/cat"),
    ] {
        std::os::unix::fs::symlink(executable, bin.join(name)).unwrap();
    }
    let script = build_container_script(
        "test \"$(cat README)\" = 'new accepted base' && test \"$(cat .decapod/governance.json)\" = 'branch-local journal'; set +e; decapod() { return 17; }",
        "agent/test",
        "master",
        true,
    );
    let output = Command::new("/bin/sh")
        .args(["-c", &script])
        .env("DECAPOD_WORKSPACE", &workspace)
        .env("HOME", &home)
        .env("PATH", &bin)
        .env("GIT_CONFIG_GLOBAL", home.join(".gitconfig"))
        .output()
        .unwrap();
    // A failed real checkpoint must stop the automatic commit and preserve work.
    assert_eq!(output.status.code(), Some(17));
    let head = Command::new("git")
        .args(["log", "-1", "--format=%s"])
        .current_dir(&workspace)
        .output()
        .unwrap();
    assert!(head.status.success());
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        "new accepted base"
    );
    assert_eq!(
        fs::read_to_string(workspace.join("README")).unwrap(),
        "new accepted base"
    );
    assert_eq!(
        fs::read_to_string(repo.join(".decapod/governance.json")).unwrap(),
        "accepted host journal"
    );
    assert_eq!(
        fs::read_to_string(workspace.join(".decapod/governance.json")).unwrap(),
        "branch-local journal"
    );
}

/// Called by the existing opt-in actual-Docker lifecycle test, so the established
/// CI job also exercises the production volume arguments without workflow edits.
pub(crate) fn assert_actual_docker_governance_mount_isolation() {
    use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
    let temp = tempdir().unwrap();
    let repo = temp.path();
    let workspace = repo.join(".decapod/workspaces/mount-proof");
    fs::create_dir_all(workspace.join(".decapod")).unwrap();
    let nested_targets = [
        workspace.join(".decapod/data"),
        workspace.join(".decapod/managed/migrations"),
    ];
    for target in &nested_targets {
        assert!(
            !target.exists(),
            "fixture must not prepare {}",
            target.display()
        );
    }
    fs::write(
        repo.join(".decapod/governance.json"),
        "accepted host journal",
    )
    .unwrap();
    fs::write(
        workspace.join(".decapod/governance.json"),
        "branch-local journal",
    )
    .unwrap();
    let image = std::env::var("DECAPOD_TEST_DOCKER_IMAGE").expect("explicit disposable image");
    let mut spec = build_docker_spec(
        "docker",
        repo,
        &workspace,
        &image,
        "mount-proof",
        "true",
        "agent/mount-proof",
        "master",
        "128m",
        "1",
        None,
        None,
        false,
        true,
    )
    .unwrap();
    let target_metadata: Vec<_> = nested_targets
        .iter()
        .map(|target| {
            let metadata = fs::symlink_metadata(target).unwrap();
            assert!(metadata.is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(metadata.uid(), fs::metadata(repo).unwrap().uid());
            }
            metadata
        })
        .collect();
    // Busybox intentionally has no Git/Decapod. Exercise the exact production
    // mounts and isolation flags with a bounded filesystem probe instead.
    let resolved_data = crate::core::store::find_governance_root(&workspace).join(".decapod/data");
    assert_eq!(resolved_data, repo.join(".decapod/data"));
    crate::core::governance_document::with_lock(&workspace, || Ok(())).unwrap();
    let lock_path = workspace.join(".decapod/managed/governance-document.lock");
    assert!(lock_path.is_file());
    fs::write(&lock_path, "workspace lock inode").unwrap();
    let quoted_data = shell_escape(resolved_data.to_str().unwrap());
    let host_managed = repo.join(".decapod/managed");
    fs::write(host_managed.join("version_counter.json"), "host version").unwrap();
    fs::write(
        host_managed.join("migrations/applied.json"),
        "shared ledger",
    )
    .unwrap();
    let quoted_managed = shell_escape(host_managed.to_str().unwrap());
    *spec.args.last_mut().unwrap() = format!(
        "set -eu; test \"$(cat .decapod/managed/governance-document.lock)\" = 'workspace lock inode'; printf '%s' 'current branch journal' > .decapod/governance.json; printf '%s' 'shared coordination' > {}/mount-proof; test \"$(cat .decapod/data/mount-proof)\" = 'shared coordination'; printf '%s' 'same workspace volume' > .decapod/managed/governance-document.lock",
        quoted_data
    );
    spec.args.last_mut().unwrap().push_str(&format!(
        "; test \"$(cat {quoted_managed}/migrations/applied.json)\" = 'shared ledger'; test \"$(cat .decapod/managed/migrations/applied.json)\" = 'shared ledger'; printf '%s' 'workspace version' > {quoted_managed}/version_counter.json; printf '%s' 'updated ledger' > {quoted_managed}/migrations/applied.next; mv {quoted_managed}/migrations/applied.next {quoted_managed}/migrations/applied.json"
    ));
    let output = Command::new("docker")
        .args(&spec.args)
        .bounded_output(CONTROL_TIMEOUT);
    let cleanup = crate::core::container_runtime::remove_container_for_invocation(
        "docker",
        &spec.container_name,
        &workspace,
        None,
    );
    assert!(
        cleanup.is_ok(),
        "mount-proof container cleanup failed: {cleanup:?}"
    );
    let output = output.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(repo.join(".decapod/governance.json")).unwrap(),
        "accepted host journal"
    );
    assert_eq!(
        fs::read_to_string(workspace.join(".decapod/governance.json")).unwrap(),
        "current branch journal"
    );
    assert_eq!(
        fs::read_to_string(lock_path).unwrap(),
        "same workspace volume"
    );
    assert_eq!(
        fs::read_to_string(host_managed.join("version_counter.json")).unwrap(),
        "host version"
    );
    assert_eq!(
        fs::read_to_string(workspace.join(".decapod/managed/version_counter.json")).unwrap(),
        "workspace version"
    );
    assert_eq!(
        fs::read_to_string(host_managed.join("migrations/applied.json")).unwrap(),
        "updated ledger"
    );
    assert_eq!(
        fs::read_to_string(repo.join(".decapod/data/mount-proof")).unwrap(),
        "shared coordination"
    );
    for (target, before) in nested_targets.iter().zip(target_metadata) {
        let after = fs::symlink_metadata(target).unwrap();
        assert!(after.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(
                (
                    after.dev(),
                    after.ino(),
                    after.uid(),
                    after.gid(),
                    after.mode()
                ),
                (
                    before.dev(),
                    before.ino(),
                    before.uid(),
                    before.gid(),
                    before.mode()
                ),
                "mountpoint ownership or identity changed: {}",
                target.display()
            );
        }
        #[cfg(not(unix))]
        let _ = before;
    }
    temp.close()
        .expect("host must be able to remove Docker mount-proof scratch");
}

#[test]
fn container_spec_prepares_owned_nested_mount_targets() {
    #[cfg(unix)]
    if std::env::var_os("DECAPOD_MOUNT_TARGETS_CHILD").is_none() {
        use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
        for shared in ["0", "1"] {
            // Keep the parallel harness's environment and umask unchanged.
            let output = Command::new("sh")
                .args(["-c", "umask 000; exec \"$@\"", "mount-targets-child"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "plugins::container::tests::container_spec_prepares_owned_nested_mount_targets",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("DECAPOD_MOUNT_TARGETS_CHILD", "1")
                .env(crate::core::fs_permissions::SHARED_STORAGE_ENV, shared)
                .bounded_output(CONTROL_TIMEOUT)
                .unwrap();
            assert!(
                output.status.success(),
                "shared={shared}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    }
    let mut fixture = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The fixture itself must remain private even under the child's
        // deliberately permissive umask; creation below it is what we test.
        fixture.permissions(fs::Permissions::from_mode(0o700));
    }
    let temp = fixture.tempdir().unwrap();
    let repo = temp.path();
    let workspace = repo.join(".decapod/workspaces/mount-targets");
    let targets = [
        workspace.join(".decapod/data"),
        workspace.join(".decapod/managed/migrations"),
    ];
    for target in &targets {
        assert!(!target.exists());
    }
    let build_spec = || {
        build_docker_spec(
            "docker",
            repo,
            &workspace,
            "busybox",
            "mount-targets",
            "true",
            "agent/mount-targets",
            "master",
            "128m",
            "1",
            None,
            None,
            false,
            true,
        )
        .unwrap()
    };
    build_spec();
    let before: Vec<_> = targets
        .iter()
        .map(|target| {
            let metadata = fs::symlink_metadata(target).unwrap();
            assert!(
                metadata.is_dir(),
                "target must be a real directory: {}",
                target.display()
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                assert_eq!(metadata.uid(), fs::metadata(repo).unwrap().uid());
                let expected_mode = if crate::core::fs_permissions::shared_storage() {
                    0o770
                } else {
                    0o700
                };
                assert_eq!(metadata.mode() & 0o777, expected_mode);
            }
            metadata
        })
        .collect();
    // Existing trusted-group targets must remain accepted and untouched.
    build_spec();
    for (target, before) in targets.iter().zip(before) {
        let after = fs::symlink_metadata(target).unwrap();
        assert!(after.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(
                (
                    after.dev(),
                    after.ino(),
                    after.uid(),
                    after.gid(),
                    after.mode()
                ),
                (
                    before.dev(),
                    before.ino(),
                    before.uid(),
                    before.gid(),
                    before.mode()
                )
            );
        }
        #[cfg(not(unix))]
        let _ = before;
    }
    temp.close()
        .expect("prepared targets must remain removable by the caller");
}

#[test]
fn container_clone_rejects_missing_base_before_creating_workspace() {
    let temp = tempdir().unwrap();
    let repo = temp.path();
    git(repo, &["init", "-b", "master"]);
    git(repo, &["config", "user.name", "Container Tests"]);
    git(repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("README"), "accepted").unwrap();
    git(repo, &["add", "README"]);
    git(repo, &["commit", "-m", "accepted"]);
    let error = prepare_workspace_clone(repo, "agent/test", "missing-base", "docker")
        .expect_err("missing base must fail closed");
    assert!(error.to_string().contains("WORKSPACE_BASE_UNRESOLVED"));
    assert!(!repo.join(".decapod/workspaces").exists());
    let status = Command::new("git")
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            "refs/remotes/origin/missing-base",
        ])
        .current_dir(repo)
        .status()
        .unwrap();
    assert!(!status.success());
}

#[test]
fn container_spec_preserves_host_policy_read_only_and_branch_files_local() {
    let temp = tempdir().unwrap();
    let repo = temp.path();
    fs::create_dir_all(repo.join(".decapod")).unwrap();
    for name in ["config.toml", "OVERRIDE.md"] {
        fs::write(repo.join(".decapod").join(name), "explicit host policy").unwrap();
    }
    let workspace = repo.join(".decapod/workspaces/policy");
    let spec = build_docker_spec(
        "docker",
        repo,
        &workspace,
        "busybox",
        "policy",
        "true",
        "agent/policy",
        "master",
        "128m",
        "1",
        None,
        None,
        false,
        true,
    )
    .unwrap();
    assert!(spec.args.contains(&format!(
        "{}:{}",
        workspace.join(".decapod/managed").display(),
        repo.join(".decapod/managed").display()
    )));
    for target in [
        repo.join(".decapod/managed/migrations"),
        workspace.join(".decapod/managed/migrations"),
    ] {
        assert!(spec.args.contains(&format!(
            "{}:{}",
            repo.join(".decapod/managed/migrations").display(),
            target.display()
        )));
    }
    for name in ["config.toml", "OVERRIDE.md"] {
        let path = repo.join(".decapod").join(name).display().to_string();
        assert!(spec.args.contains(&format!("{path}:{path}:ro")));
        assert!(
            !spec
                .args
                .iter()
                .any(|arg| arg.ends_with(&format!("/workspaces/policy/.decapod/{name}")))
        );
    }
    assert!(!spec.args.contains(&format!(
        "{}:{}",
        repo.join(".decapod").display(),
        workspace.join(".decapod").display()
    )));
}

fn cleanup_fixture() -> (tempfile::TempDir, WorkspaceSpec) {
    let temp = tempdir().unwrap();
    git(temp.path(), &["init", "-b", "master"]);
    git(temp.path(), &["config", "user.name", "Container Tests"]);
    git(
        temp.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    fs::create_dir_all(temp.path().join(".decapod")).unwrap();
    fs::write(
        temp.path().join(".decapod/config.toml"),
        "[repo]\nbase_branch = \"master\"\n[workspace]\nmin_free_bytes = 0\n",
    )
    .unwrap();
    fs::write(temp.path().join("README"), "accepted\n").unwrap();
    fs::write(temp.path().join(".gitignore"), "ignored-output/\n").unwrap();
    git(
        temp.path(),
        &["add", "README", ".gitignore", ".decapod/config.toml"],
    );
    git(temp.path(), &["commit", "-m", "accepted"]);
    let workspace = prepare_workspace_clone(temp.path(), "agent/test", "master", "docker")
        .expect("owned clone without running a container");
    (temp, workspace)
}

#[test]
fn standalone_clone_admission_uses_the_same_repository_lease() {
    let (repo, existing) = cleanup_fixture();
    let root = repo.path();
    let parent = root.join(".decapod/workspaces");

    let workspace_entries = || {
        fs::read_dir(&parent)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = workspace_entries();
    let allocating = crate::core::workspace_lifecycle::acquire_admission_lease(root).unwrap();
    let error = prepare_workspace_clone(root, "agent/concurrent", "master", "docker").unwrap_err();
    assert!(
        error.to_string().contains("WORKSPACE_ADMISSION_BUSY"),
        "{error}"
    );
    assert_eq!(workspace_entries(), before);
    drop(allocating);

    let retry = prepare_workspace_clone(root, "agent/concurrent", "master", "docker").unwrap();
    assert_ne!(retry.path, existing.path);
    assert!(retry.path.join(".git/objects").is_dir());
    assert!(existing.path.join("README").is_file());
    assert!(!retry.path.join(".git/objects/info/alternates").exists());
}

#[test]
fn failed_container_cleanup_preserves_tracked_untracked_and_ignored_work() {
    for synced in [false, true] {
        let (_temp, workspace) = cleanup_fixture();
        fs::write(workspace.path.join("README"), "uncommitted work\n").unwrap();
        fs::write(workspace.path.join("new-file"), "new work\n").unwrap();
        fs::create_dir(workspace.path.join("ignored-output")).unwrap();
        fs::write(
            workspace.path.join("ignored-output/diagnostic"),
            "failure evidence\n",
        )
        .unwrap();
        let state = cleanup_workspace_clone(&workspace, false, false, synced).unwrap();
        assert_eq!(state, "preserved_failed_execution");
        assert_eq!(
            fs::read_to_string(workspace.path.join("README")).unwrap(),
            "uncommitted work\n"
        );
        assert_eq!(
            fs::read_to_string(workspace.path.join("new-file")).unwrap(),
            "new work\n"
        );
        assert_eq!(
            fs::read_to_string(workspace.path.join("ignored-output/diagnostic")).unwrap(),
            "failure evidence\n"
        );
    }
}

#[test]
fn successful_container_cleanup_preserves_dirty_tracked_staged_and_untracked_work() {
    for kind in ["tracked", "staged", "untracked"] {
        let (_temp, workspace) = cleanup_fixture();
        let file = if kind == "untracked" {
            "new-file"
        } else {
            "README"
        };
        fs::write(workspace.path.join(file), "recover me\n").unwrap();
        if kind == "staged" {
            git(&workspace.path, &["add", file]);
        }
        assert_eq!(
            cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
            "preserved_dirty_workspace"
        );
        assert_eq!(
            fs::read_to_string(workspace.path.join(file)).unwrap(),
            "recover me\n"
        );
    }
}

#[test]
fn successful_local_only_container_keeps_committed_history() {
    let (_temp, workspace) = cleanup_fixture();
    git(
        &workspace.path,
        &[
            "-c",
            "user.name=Container Tests",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "only copy",
        ],
    );
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, false).unwrap(),
        "preserved_unsynced_branch"
    );
    let head = Command::new("git")
        .current_dir(&workspace.path)
        .args(["log", "-1", "--format=%s"])
        .output()
        .unwrap();
    assert!(head.status.success());
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "only copy");
}

#[test]
fn explicit_container_retention_keeps_clean_workspace() {
    let (_temp, workspace) = cleanup_fixture();
    assert_eq!(
        cleanup_workspace_clone(&workspace, true, true, true).unwrap(),
        "preserved_by_request"
    );
    assert!(workspace.path.join("README").exists());
}

#[test]
fn successful_synced_clean_container_workspace_is_removed() {
    let (temp, workspace) = cleanup_fixture();
    sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch).unwrap();
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
        "removed"
    );
    assert!(!workspace.path.exists());
    assert!(git_ref_exists(temp.path(), "refs/heads/agent/test").unwrap());
}

#[test]
fn container_cleanup_preserves_unverifiable_git_state() {
    let (_temp, workspace) = cleanup_fixture();
    // A corrupt index must fail closed, never be interpreted as a clean status.
    fs::write(workspace.path.join(".git/index"), "corrupt").unwrap();
    let error = cleanup_workspace_clone(&workspace, false, true, true).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("container_workspace_status_unavailable")
    );
    assert!(
        error
            .to_string()
            .contains(&workspace.path.display().to_string())
    );
    assert!(workspace.path.join("README").exists());
}

#[test]
fn container_cleanup_preserves_detached_or_different_head() {
    for detached in [true, false] {
        let (_temp, workspace) = cleanup_fixture();
        if detached {
            git(&workspace.path, &["checkout", "--detach"]);
        } else {
            git(&workspace.path, &["checkout", "-b", "other-work"]);
        }
        assert_eq!(
            cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
            "preserved_unexpected_head"
        );
        assert!(workspace.path.join("README").exists());
    }
}

#[test]
fn container_cleanup_ignores_untracked_visibility_configuration() {
    let (_temp, workspace) = cleanup_fixture();
    git(
        &workspace.path,
        &["config", "status.showUntrackedFiles", "no"],
    );
    fs::write(workspace.path.join("new-file"), "recover me\n").unwrap();
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
        "preserved_dirty_workspace"
    );
    assert!(workspace.path.join("new-file").exists());
}

#[test]
fn container_cleanup_preserves_dirty_submodule_despite_ignore_configuration() {
    let (temp, workspace) = cleanup_fixture();
    git(
        &workspace.path,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            temp.path().to_str().unwrap(),
            "nested",
        ],
    );
    git(
        &workspace.path,
        &[
            "-c",
            "user.name=Container Tests",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-am",
            "add nested repo",
        ],
    );
    git(
        &workspace.path,
        &["config", "submodule.nested.ignore", "all"],
    );
    fs::write(
        workspace.path.join("nested/README"),
        "recover nested work\n",
    )
    .unwrap();
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
        "preserved_dirty_workspace"
    );
    assert_eq!(
        fs::read_to_string(workspace.path.join("nested/README")).unwrap(),
        "recover nested work\n"
    );
}

#[test]
fn container_cleanup_does_not_delete_replaced_owned_directory() {
    let (_temp, workspace) = cleanup_fixture();
    let original = workspace.path.with_extension("original");
    fs::rename(&workspace.path, &original).unwrap();
    fs::create_dir(&workspace.path).unwrap();
    fs::write(workspace.path.join("unrelated"), "not ours").unwrap();
    assert!(cleanup_workspace_clone(&workspace, false, true, true).is_err());
    assert_eq!(
        fs::read_to_string(workspace.path.join("unrelated")).unwrap(),
        "not ours"
    );
    assert!(original.join("README").exists());
}

#[test]
fn successful_clean_container_cleanup_keeps_ignored_outputs_disposable() {
    let (temp, workspace) = cleanup_fixture();
    fs::create_dir(workspace.path.join("ignored-output")).unwrap();
    fs::write(
        workspace.path.join("ignored-output/build-cache"),
        "disposable",
    )
    .unwrap();
    sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch).unwrap();
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
        "removed"
    );
    assert!(!workspace.path.exists());
}

#[test]
fn container_timeout_keeps_recoverable_workspace_files() {
    let (_temp, workspace) = cleanup_fixture();
    fs::write(workspace.path.join("README"), "interrupted work\n").unwrap();
    let error = execute_container_with_timeout("/bin/sh", &["-c".into(), "sleep 10".into()], 1)
        .unwrap_err();
    assert!(error.to_string().contains("container_command_timeout"));
    // Exercise the same failure cleanup arguments used after runtime removal.
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, false, false).unwrap(),
        "preserved_failed_execution"
    );
    assert_eq!(
        fs::read_to_string(workspace.path.join("README")).unwrap(),
        "interrupted work\n"
    );
}

#[test]
fn failed_container_finalization_never_pushes_or_publishes() {
    for (push, pr) in [(true, false), (false, true), (true, true)] {
        let calls = std::cell::RefCell::new(Vec::new());
        let result = finalize_container_branch(
            false,
            false,
            push,
            pr,
            || {
                calls.borrow_mut().push("foldback");
                Ok(())
            },
            || -> Result<(), error::DecapodError> { panic!("failed execution pushed") },
            || -> Result<(), error::DecapodError> { panic!("failed execution published") },
        )
        .unwrap();
        assert_eq!(result, (true, None));
        assert_eq!(*calls.borrow(), ["foldback"]);
    }
}

#[test]
fn successful_container_pr_uses_governed_publication_before_final_foldback() {
    let calls = std::cell::RefCell::new(Vec::new());
    let result = finalize_container_branch(
        true,
        false,
        true,
        true,
        || {
            calls.borrow_mut().push("foldback-final-candidate");
            Ok(())
        },
        || -> Result<(), error::DecapodError> { panic!("duplicate unvalidated push") },
        || {
            calls.borrow_mut().push("governed-publisher");
            Ok("verified-pr")
        },
    )
    .unwrap();
    assert_eq!(result, (true, Some("verified-pr")));
    assert_eq!(
        *calls.borrow(),
        ["governed-publisher", "foldback-final-candidate"]
    );
}

#[test]
fn publication_gate_failure_preserves_clone_and_stops_finalization() {
    let (_temp, workspace) = cleanup_fixture();
    fs::write(workspace.path.join("retained"), "recover me").unwrap();
    let result = finalize_container_branch(
        true,
        false,
        true,
        true,
        || -> Result<(), error::DecapodError> { panic!("foldback after failed publication") },
        || -> Result<(), error::DecapodError> { panic!("push after failed publication") },
        || -> Result<(), error::DecapodError> {
            Err(error::DecapodError::ValidationError(
                "readiness rejected".into(),
            ))
        },
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("readiness rejected")
    );
    assert_eq!(
        fs::read_to_string(workspace.path.join("retained")).unwrap(),
        "recover me"
    );
}

#[test]
fn successful_container_push_only_folds_back_before_push() {
    let calls = std::cell::RefCell::new(Vec::new());
    let result = finalize_container_branch(
        true,
        false,
        true,
        false,
        || {
            calls.borrow_mut().push("foldback");
            Ok(())
        },
        || {
            calls.borrow_mut().push("push");
            Ok(())
        },
        || -> Result<(), error::DecapodError> { panic!("unrequested publication") },
    )
    .unwrap();
    assert_eq!(result, (true, None));
    assert_eq!(*calls.borrow(), ["foldback", "push"]);
}

#[test]
fn failed_foldback_never_pushes_stale_host_branch() {
    let result = finalize_container_branch(
        true,
        false,
        true,
        false,
        || Err(error::DecapodError::ValidationError("diverged".into())),
        || -> Result<(), error::DecapodError> { panic!("pushed stale host branch") },
        || -> Result<(), error::DecapodError> { panic!("unrequested publication") },
    );
    assert!(result.unwrap_err().to_string().contains("diverged"));
}

#[test]
fn local_only_publication_conflicts_are_rejected_without_side_effects() {
    for (push, pr) in [(true, false), (false, true), (true, true)] {
        let result = finalize_container_branch(
            true,
            true,
            push,
            pr,
            || -> Result<(), error::DecapodError> { panic!("local-only foldback") },
            || -> Result<(), error::DecapodError> { panic!("local-only push") },
            || -> Result<(), error::DecapodError> { panic!("local-only publication") },
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("container_local_only_publication_conflict")
        );
    }
    let result = finalize_container_branch(
        true,
        true,
        false,
        false,
        || -> Result<(), error::DecapodError> { panic!("local-only foldback") },
        || -> Result<(), error::DecapodError> { panic!("local-only push") },
        || -> Result<(), error::DecapodError> { panic!("local-only publication") },
    )
    .unwrap();
    assert_eq!(result, (false, None));
}

#[test]
fn container_pr_rejects_substituted_publication_base() {
    let (_temp, mut workspace) = cleanup_fixture();
    workspace.base_branch = "different-target".into();
    let error = publish_container_workspace(&workspace, None, None).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("container_publication_base_mismatch")
    );
    assert!(workspace.path.exists());
}

#[test]
fn container_pr_cannot_bypass_common_governance_gate() {
    let (_temp, workspace) = cleanup_fixture();
    assert!(workspace::is_worktree(&workspace.path).unwrap());
    let error =
        publish_container_workspace(&workspace, Some("must not publish"), None).unwrap_err();
    // The owned clone is accepted, then the common publisher rejects absent
    // branch-local governance before remote resolution, push, or gh invocation.
    assert!(
        error
            .to_string()
            .contains("Cannot publish: missing trajectory cookie"),
        "{error}"
    );
    assert!(!error.to_string().contains("not in a git worktree"));
    assert!(workspace.path.exists());
}

fn git_value(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit_workspace_file(repo: &Path, file: &str, contents: &str) {
    fs::write(repo.join(file), contents).unwrap();
    git(repo, &["add", file]);
    git(
        repo,
        &[
            "-c",
            "user.name=Container Tests",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-m",
            "fixture work",
        ],
    );
}

#[test]
fn container_foldback_rejects_divergent_host_history_atomically() {
    let (temp, workspace) = cleanup_fixture();
    git(temp.path(), &["checkout", "-b", &workspace.branch]);
    commit_workspace_file(temp.path(), "host-only", "host work");
    let host = git_value(temp.path(), &["rev-parse", "HEAD"]);
    git(temp.path(), &["checkout", "master"]);
    commit_workspace_file(&workspace.path, "container-only", "container work");
    let candidate = git_value(&workspace.path, &["rev-parse", "HEAD"]);
    let error = sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch)
        .unwrap_err();
    assert!(error.to_string().contains("container_branch_sync_failed"));
    assert_eq!(
        git_value(temp.path(), &["rev-parse", &workspace.branch]),
        host
    );
    assert_eq!(
        git_value(&workspace.path, &["rev-parse", "HEAD"]),
        candidate
    );
    assert!(workspace.path.exists());
}

#[test]
fn container_foldback_allows_new_branch_and_fast_forward() {
    let (temp, workspace) = cleanup_fixture();
    sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch).unwrap();
    commit_workspace_file(&workspace.path, "next", "next revision");
    sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch).unwrap();
    assert_eq!(
        git_value(temp.path(), &["rev-parse", &workspace.branch]),
        git_value(&workspace.path, &["rev-parse", "HEAD"])
    );
}

#[test]
fn container_foldback_checked_out_host_branch_is_fast_forward_only() {
    let (temp, workspace) = cleanup_fixture();
    git(temp.path(), &["checkout", "-b", &workspace.branch]);
    commit_workspace_file(&workspace.path, "next", "next revision");
    sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch).unwrap();
    assert_eq!(
        fs::read_to_string(temp.path().join("next")).unwrap(),
        "next revision"
    );
    commit_workspace_file(temp.path(), "host-only", "host work");
    let host = git_value(temp.path(), &["rev-parse", "HEAD"]);
    commit_workspace_file(&workspace.path, "diverged", "container work");
    assert!(
        sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch)
            .is_err()
    );
    assert_eq!(git_value(temp.path(), &["rev-parse", "HEAD"]), host);
}

#[test]
fn cleanup_retains_hidden_index_work_without_mutating_flags() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let (temp, workspace) = cleanup_fixture();
        git(&workspace.path, &["update-index", flag, "README"]);
        fs::write(workspace.path.join("README"), "hidden work\n").unwrap();
        assert!(!workspace::worktree_is_dirty(&workspace.path).unwrap());
        let before = git_value(&workspace.path, &["ls-files", "-v", "README"]);
        sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch)
            .unwrap();
        assert_eq!(
            cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
            "preserved_hidden_index"
        );
        assert_eq!(
            fs::read_to_string(workspace.path.join("README")).unwrap(),
            "hidden work\n"
        );
        assert_eq!(
            git_value(&workspace.path, &["ls-files", "-v", "README"]),
            before
        );
    }
}

#[test]
fn cleanup_retains_stash_and_side_branch_not_returned_to_host() {
    for kind in ["stash", "branch", "tag"] {
        let (temp, workspace) = cleanup_fixture();
        let retained_ref = match kind {
            "stash" => {
                fs::write(workspace.path.join("README"), "stashed work").unwrap();
                git(
                    &workspace.path,
                    &[
                        "-c",
                        "user.name=Container Tests",
                        "-c",
                        "user.email=test@example.invalid",
                        "stash",
                        "push",
                    ],
                );
                "refs/stash"
            }
            "branch" => {
                git(&workspace.path, &["checkout", "-b", "side-work"]);
                commit_workspace_file(&workspace.path, "side-only", "side work");
                git(&workspace.path, &["checkout", &workspace.branch]);
                "refs/heads/side-work"
            }
            _ => {
                git(
                    &workspace.path,
                    &[
                        "-c",
                        "user.name=Container Tests",
                        "-c",
                        "user.email=test@example.invalid",
                        "tag",
                        "-a",
                        "local-tag",
                        "-m",
                        "annotation",
                    ],
                );
                "refs/tags/local-tag"
            }
        };
        let oid = git_value(&workspace.path, &["rev-parse", retained_ref]);
        assert!(!workspace::worktree_is_dirty(&workspace.path).unwrap());
        sync_workspace_branch_to_host_repo(temp.path(), &workspace.path, &workspace.branch)
            .unwrap();
        assert!(
            !Command::new("git")
                .arg("-C")
                .arg(temp.path())
                .args(["cat-file", "-e", &oid])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(
            cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
            "preserved_unreturned_refs"
        );
        assert_eq!(
            git_value(&workspace.path, &["rev-parse", retained_ref]),
            oid
        );
    }
}

#[test]
fn cleanup_retains_changed_inherited_ref() {
    let (_temp, workspace) = cleanup_fixture();
    commit_workspace_file(&workspace.path, "work", "new commit");
    git(
        &workspace.path,
        &["update-ref", "refs/heads/master", "HEAD"],
    );
    assert_eq!(
        cleanup_workspace_clone(&workspace, false, true, true).unwrap(),
        "preserved_unreturned_refs"
    );
}

#[test]
fn cleanup_allows_unchanged_inherited_tag_metadata() {
    let (temp, workspace) = cleanup_fixture();
    git(
        temp.path(),
        &["tag", "-a", "inherited-tag", "-m", "accepted tag"],
    );
    let tagged = prepare_workspace_clone(temp.path(), "agent/tagged", "master", "docker").unwrap();
    assert!(tagged.initial_refs.contains_key("refs/tags/inherited-tag"));
    sync_workspace_branch_to_host_repo(temp.path(), &tagged.path, &tagged.branch).unwrap();
    assert_eq!(
        cleanup_workspace_clone(&tagged, false, true, true).unwrap(),
        "removed"
    );
    assert!(workspace.path.exists());
}

#[test]
fn container_pr_rejects_changed_or_detached_head_before_publisher() {
    for detached in [false, true] {
        let (_temp, workspace) = cleanup_fixture();
        if detached {
            git(&workspace.path, &["checkout", "--detach"]);
        } else {
            git(&workspace.path, &["checkout", "-b", "agent/unrequested"]);
        }
        let error = publish_container_workspace(&workspace, None, None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("container_publication_head_mismatch"),
            "{error}"
        );
        assert!(workspace.path.exists());
    }
}

#[cfg(unix)]
#[test]
fn override_healing_probes_a_runtime_only_for_a_disabled_marker() {
    use crate::core::bounded_process::BoundedCommand;
    const CHILD_ROOT: &str = "DECAPOD_TEST_CONTAINER_HEAL_SCOPE";
    const PROBE_LOG: &str = "DECAPOD_TEST_CONTAINER_PROBE_LOG";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let root = PathBuf::from(root);
        let disabled = container_runtime_disabled(&root).unwrap();
        let result = heal_container_runtime_override(&root).unwrap();
        if disabled {
            assert!(matches!(result, ContainerRuntimeOverrideHeal::Cleared));
            assert!(!container_runtime_disabled(&root).unwrap());
        } else {
            assert!(matches!(result, ContainerRuntimeOverrideHeal::Unchanged));
        }
        return;
    }
    let case = format!(
        "{}::override_healing_probes_a_runtime_only_for_a_disabled_marker",
        module_path!().split_once("::").unwrap().1
    );
    for scenario in ["missing", "unrelated", "disabled"] {
        let temp = tempdir().unwrap();
        let root = temp.path().join("repo");
        let bin = temp.path().join("bin");
        let log = temp.path().join("runtime-probes");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let runtime = bin.join("podman");
        write_executable_fixture(
            &runtime,
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$DECAPOD_TEST_CONTAINER_PROBE_LOG"
exit 0
"#,
        );
        let path = override_file_path(&root);
        if scenario != "missing" {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                &path,
                "# Project override\n\n### unrelated\nretain this section\n",
            )
            .unwrap();
        }
        if scenario == "disabled" {
            disable_container_runtime_override(&root, "test-reason", "test-remediation").unwrap();
        }
        let before = fs::read(&path).ok();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &case, "--nocapture"])
            .env(CHILD_ROOT, &root)
            .env(PROBE_LOG, &log)
            .env("PATH", &bin)
            .bounded_output(std::time::Duration::from_secs(30))
            .unwrap();
        assert!(
            output.status.success(),
            "{scenario}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        if scenario == "disabled" {
            assert_eq!(fs::read_to_string(&log).unwrap(), "info\n");
            let after = fs::read_to_string(&path).unwrap();
            assert!(after.contains("### unrelated\nretain this section\n"));
            assert!(!after.contains(CONTAINER_DISABLE_MARKER));
        } else {
            assert!(
                !log.exists(),
                "{scenario} unexpectedly probed or started a runtime"
            );
            assert_eq!(fs::read(&path).ok(), before);
        }
    }
}

#[test]
fn validate_cgroup_parent_accepts_delegated_paths_and_systemd_slices() {
    for valid in [
        "/decapod",
        "/delegated/decapod",
        "/user.slice/user-1000.slice/session-1.scope",
        "/user.slice/user-1000.slice/user@1000.service/app.slice",
        "/work_01/podman-containers",
        "decapod.slice",
        "user-1000.slice",
    ] {
        assert_eq!(
            validate_cgroup_parent(valid).expect(valid),
            valid,
            "expected valid cgroup parent: {valid}"
        );
    }
}

#[test]
fn validate_cgroup_parent_rejects_traversal_metacharacters_and_unsafe_values() {
    let oversized = format!("/{}", "a".repeat(MAX_CGROUP_PARENT_LEN));
    for invalid in [
        "",
        " ",
        "/",
        "/delegated/",
        "/delegated//child",
        "/delegated/./child",
        "/delegated/../escape",
        "../escape",
        "delegated/relative",
        "/sys/fs/cgroup",
        "/sys/fs/cgroup/delegated",
        "--privileged",
        "-e",
        "/delegated\0evil",
        "/delegated\nevil",
        "/delegated evil",
        "/delegated;id",
        "/delegated|cat",
        "/delegated$(id)",
        "/delegated:split",
        "/delegated\\escape",
        "/.hidden",
        "/-flag",
        ".slice",
        "..slice",
        "bad..name.slice",
        oversized.as_str(),
    ] {
        let err = validate_cgroup_parent(invalid)
            .expect_err(&format!("expected invalid cgroup parent: {invalid:?}"));
        assert!(
            err.to_string().contains("container_invalid_cgroup_parent"),
            "unexpected error for {invalid:?}: {err}"
        );
    }
}

#[test]
fn podman_spec_passes_validated_cgroup_parent_while_preserving_resource_limits() {
    let temp = tempdir().expect("tempdir");
    let repo = temp.path();
    let workspace = repo.join(".decapod/workspaces/w1");
    let spec = build_docker_spec(
        "podman",
        repo,
        &workspace,
        "rust:1.96.1",
        "agent-a",
        "true",
        "agent/a/task",
        "master",
        "2g",
        "2.0",
        Some("/delegated/decapod"),
        Some("bugs_1820"),
        false,
        true,
    )
    .expect("spec");

    let cgroup_idx = spec
        .args
        .iter()
        .position(|arg| arg == "--cgroup-parent")
        .expect("--cgroup-parent present");
    assert_eq!(spec.args[cgroup_idx + 1], "/delegated/decapod");
    let pids_idx = spec
        .args
        .iter()
        .position(|arg| arg == "--pids-limit")
        .expect("--pids-limit preserved");
    assert_eq!(spec.args[pids_idx + 1], "512");
    let mem_idx = spec
        .args
        .iter()
        .position(|arg| arg == "--memory")
        .expect("--memory preserved");
    assert_eq!(spec.args[mem_idx + 1], "2g");
    let cpus_idx = spec
        .args
        .iter()
        .position(|arg| arg == "--cpus")
        .expect("--cpus preserved");
    assert_eq!(spec.args[cpus_idx + 1], "2.0");
    assert!(
        !spec.args.iter().any(|arg| arg.starts_with("--cgroups")),
        "launcher must never disable cgroups"
    );
}

#[test]
fn build_docker_spec_fails_closed_on_invalid_cgroup_parent() {
    let temp = tempdir().expect("tempdir");
    let repo = temp.path();
    let workspace = repo.join(".decapod/workspaces/w1");
    let err = build_docker_spec(
        "podman",
        repo,
        &workspace,
        "rust:1.96.1",
        "agent-a",
        "true",
        "agent/a/task",
        "master",
        "2g",
        "2.0",
        Some("/delegated/../escape"),
        Some("bugs_1820"),
        false,
        true,
    )
    .expect_err("traversal cgroup parent must fail closed");
    assert!(err.to_string().contains("container_invalid_cgroup_parent"));
}

#[test]
fn parse_podman_info_identifies_local_rootless_cgroupfs_v2() {
    let local_rootless_cgroupfs = r#"
host:
  cgroupManager: cgroupfs
  cgroupVersion: v2
  serviceIsRemote: false
  security:
    rootless: true
"#;
    assert!(parse_podman_info(local_rootless_cgroupfs).is_local_rootless_cgroupfs_v2());

    let systemd_manager = r#"
host:
  cgroupManager: systemd
  cgroupVersion: v2
  serviceIsRemote: false
  security:
    rootless: true
"#;
    assert!(!parse_podman_info(systemd_manager).is_local_rootless_cgroupfs_v2());

    let remote_service = r#"
host:
  cgroupManager: cgroupfs
  cgroupVersion: v2
  serviceIsRemote: true
  security:
    rootless: true
"#;
    assert!(!parse_podman_info(remote_service).is_local_rootless_cgroupfs_v2());

    let rootful = r#"
host:
  cgroupManager: cgroupfs
  cgroupVersion: v2
  serviceIsRemote: false
  security:
    rootless: false
"#;
    assert!(!parse_podman_info(rootful).is_local_rootless_cgroupfs_v2());

    let cgroup_v1 = r#"
host:
  cgroupManager: cgroupfs
  cgroupVersion: v1
  serviceIsRemote: false
  security:
    rootless: true
"#;
    assert!(!parse_podman_info(cgroup_v1).is_local_rootless_cgroupfs_v2());
}

#[cfg(unix)]
#[test]
fn detect_delegated_cgroup_v2_parent_honors_writable_ancestor_with_required_controllers() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempdir().expect("tempdir");
    let cgroup_root = temp.path().join("cgroup");
    let delegated = cgroup_root.join("delegated/decapod");
    let leaf = delegated.join("caller");
    fs::create_dir_all(&leaf).expect("mkdir delegated leaf");
    fs::write(
        delegated.join("cgroup.subtree_control"),
        "cpu io memory pids\n",
    )
    .expect("write subtree_control");
    fs::write(leaf.join("cgroup.subtree_control"), "").expect("write empty leaf subtree_control");
    let proc_cgroup = temp.path().join("proc-self-cgroup");
    fs::write(&proc_cgroup, "0::/delegated/decapod/caller\n").expect("write proc cgroup");

    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root).as_deref(),
        Some("/delegated/decapod")
    );

    // Missing pids controller -> fail closed (None).
    fs::write(delegated.join("cgroup.subtree_control"), "cpu memory\n").unwrap();
    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root),
        None
    );

    // Restore controllers, then make delegated dir read-only -> fail closed (None).
    fs::write(
        delegated.join("cgroup.subtree_control"),
        "cpu memory pids\n",
    )
    .unwrap();
    fs::set_permissions(&delegated, fs::Permissions::from_mode(0o555)).unwrap();
    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root),
        None
    );
    fs::set_permissions(&delegated, fs::Permissions::from_mode(0o755)).unwrap();

    // Root cgroup `/` -> None.
    fs::write(&proc_cgroup, "0::/\n").unwrap();
    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root),
        None
    );

    // Traversal in /proc/self/cgroup -> None.
    fs::write(&proc_cgroup, "0::/delegated/../escape\n").unwrap();
    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root),
        None
    );

    // Symlink inside cgroup_root -> rejected (None).
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("cgroup.subtree_control"), "cpu memory pids\n").unwrap();
    std::os::unix::fs::symlink(&outside, cgroup_root.join("link")).unwrap();
    fs::write(&proc_cgroup, "0::/link\n").unwrap();
    assert_eq!(
        detect_delegated_cgroup_v2_parent_from(&proc_cgroup, &cgroup_root),
        None
    );
}

#[test]
fn classify_container_failure_distinguishes_cgroup_from_workspace_permissions() {
    let (code, action) = classify_container_failure(
        "",
        "crun: cannot set limits without cgroups: create /sys/fs/cgroup/libpod-1234: Permission denied",
    );
    assert_eq!(code, "container_cgroup_permission_denied");
    assert!(action.contains("--cgroup-parent"));
    assert!(action.contains("DECAPOD_CONTAINER_CGROUP_PARENT"));

    let (code, _) = classify_container_failure(
        "",
        "Error: OCI runtime error: runc create failed: openat2 /sys/fs/cgroup/foo/pids.max: permission denied",
    );
    assert_eq!(code, "container_cgroup_permission_denied");

    let (code, _) =
        classify_container_failure("", "Error: crun: cannot set limits without cgroups");
    assert_eq!(code, "container_cgroup_permission_denied");

    let (code, _) =
        classify_container_failure("", "fatal: unable to create index.lock: Permission denied");
    assert_eq!(code, "container_workspace_permission_denied");

    let (code, _) = classify_container_failure(
        "",
        "sh: 1: cannot create /workspace/src/cgroup_notes.rs: Permission denied",
    );
    assert_eq!(code, "container_workspace_permission_denied");
}

#[test]
fn prepare_container_signer_server_splices_flags_before_image_arg() {
    let temp = tempdir().unwrap();
    let repo = temp.path().join("repo");
    let ws = temp.path().join("ws");
    fs::create_dir_all(repo.join(".decapod/data")).unwrap();
    fs::create_dir_all(ws.join(".decapod/managed")).unwrap();
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let status = Command::new("git")
        .args([
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(status.success());
    let mut cfg = crate::cli::DecapodProjectConfig::default();
    cfg.workspace.credentials.propodus_cloud = Some("signer-broker".to_string());
    fs::write(
        repo.join(".decapod/config.toml"),
        toml::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();

    let mut spec = build_docker_spec(
        "podman",
        &repo,
        &ws,
        "localhost/decapod-test:latest",
        "test-agent",
        "echo ok",
        "agent/test/branch",
        "master",
        "2g",
        "1.0",
        None,
        Some("code_01test"),
        false,
        true,
    )
    .unwrap();

    assert!(
        spec.args
            .iter()
            .any(|a| a == "DECAPOD_WORKSPACE_IMAGE=localhost/decapod-test:latest")
    );
    assert!(spec.args.iter().any(|a| a == "DECAPOD_CONTAINER=1"));

    let server =
        prepare_container_signer_server(&repo, &ws, "podman", "inv-01", &mut spec).unwrap();
    assert!(server.is_some(), "expected HostContainerSignerServer bound");

    let img_idx = spec
        .args
        .iter()
        .position(|a| a == "localhost/decapod-test:latest")
        .expect("image positional arg present");
    let sock_env_idx = spec
        .args
        .iter()
        .position(|a| a.starts_with("DECAPOD_CONTAINER_SIGNER_SOCKET="))
        .expect("signer socket env present");
    assert!(
        sock_env_idx < img_idx,
        "signer socket flags must be spliced before the image positional arg; args={:?}",
        spec.args
    );
    assert_eq!(spec.args[img_idx + 1], "/bin/sh");
    assert_eq!(spec.args[img_idx + 2], "-c");
}

#[test]
fn local_policy_view_pins_a_non_default_branch_across_host_movement() {
    let temp = tempdir().unwrap();
    let repo = temp.path();
    git(repo, &["init", "-b", "base/stable"]);
    fs::create_dir(repo.join(".decapod")).unwrap();
    let accepted = "schema_version = \"1.0.0\"\n[repo]\nbase_branch = \"base/stable\"\n";
    commit_workspace_file(repo, ".decapod/config.toml", accepted);
    let base = git_value(repo, &["rev-parse", "HEAD"]);
    // A proposed config cannot establish its own nonstandard default.
    assert!(policy_view::prepare(repo, &base).is_err());
    let remote = "refs/remotes/origin/base/stable";
    git(repo, &["update-ref", remote, &base]);
    git(repo, &["symbolic-ref", "refs/remotes/origin/HEAD", remote]);
    let view = policy_view::prepare(repo, &base).unwrap();
    commit_workspace_file(repo, "later.txt", "later");
    assert_eq!(
        git_value(view.path(), &["rev-parse", "refs/heads/base/stable"]),
        base
    );
    assert_eq!(
        git_value(
            view.path(),
            &["show", "refs/heads/base/stable:.decapod/config.toml"]
        ),
        accepted.trim()
    );
    assert!(policy_view::prepare(repo, &base).is_err());
}

#[test]
fn container_policy_view_pins_the_accepted_commit_without_host_git_state() {
    let temp = tempdir().unwrap();
    let repo = temp.path();
    git(repo, &["init", "-b", "main"]);
    fs::create_dir(repo.join(".decapod")).unwrap();
    commit_workspace_file(repo, "private.txt", "unrelated");
    let config = ".decapod/config.toml";
    let accepted = "schema_version = \"1.0.0\"\n[repo]\nbase_branch = \"main\"\n[governance]\nmain_merge = true\n";
    commit_workspace_file(repo, config, accepted);
    let base = git_value(repo, &["rev-parse", "HEAD"]);
    git(
        repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/host.git",
        ],
    );
    let view = policy_view::prepare(repo, &base).unwrap();
    let root = view.path();
    let read = |args: &[&str]| {
        crate::core::workspace::read_canonical_local_git(root, Path::new("git"), args).unwrap()
    };
    assert_eq!(
        read(&["show", "refs/heads/main:.decapod/config.toml"]),
        accepted.trim()
    );
    assert_eq!(
        read(&["rev-parse", "--verify", "refs/heads/main^{commit}"]),
        base
    );
    assert_eq!(read(&["rev-parse", "refs/remotes/origin/main"]), base);
    assert_eq!(read(&["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
    fs::create_dir(root.join(".decapod")).unwrap();
    assert_eq!(
        git_value(root, &["rev-parse", "--verify", "refs/heads/main^{commit}"]),
        base
    );
    assert_eq!(
        git_value(
            root,
            &["rev-parse", "--verify", "refs/remotes/origin/main^{commit}"]
        ),
        base
    );
    assert_eq!(
        git_value(root, &["show", "refs/heads/main:.decapod/config.toml"]),
        accepted.trim()
    );
    assert_eq!(
        git_value(root, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "HEAD"
    );
    // Even if the local configuration changes, the immutable Git view decides.
    fs::write(
        root.join(config),
        format!("{accepted}standing_pr_merge = true\n"),
    )
    .unwrap();
    let (_, cfg, revision, _) =
        crate::core::db_maintenance::resolve_repository_policy(root).unwrap();
    assert!(cfg.governance.main_merge);
    assert!(!cfg.governance.standing_pr_merge);
    assert_eq!(revision, format!("{base}:accepted-ref"));
    assert_eq!(git_value(root, &["remote"]), "");
    assert!(
        !Command::new("git")
            .current_dir(root)
            .args(["cat-file", "-e", "HEAD:private.txt"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(policy_view::prepare(repo, &git_value(repo, &["rev-parse", "HEAD^"])).is_err());
    fs::write(
        repo.join(config),
        format!("{accepted}standing_pr_merge = true\n"),
    )
    .unwrap();
    assert!(policy_view::prepare(repo, &base).is_err());
    fs::write(repo.join(config), accepted).unwrap();
    commit_workspace_file(repo, "move.txt", "later host target");
    assert_ne!(git_value(repo, &["rev-parse", "HEAD"]), base);
    assert!(policy_view::prepare(repo, &base).is_err());
    assert_eq!(
        read(&["rev-parse", "--verify", "refs/heads/main^{commit}"]),
        base
    );
    let path = root.to_path_buf();
    drop(view);
    assert!(!path.exists());
}

#[test]
fn local_candidate_requires_exact_task_tip_and_accepted_ancestry() {
    let temp = tempdir().unwrap();
    let repo = temp.path();
    let task = "code_01mad1ccp3dp970v";
    let branch = format!("agent/test/{task}-topic");
    git(repo, &["init", "-b", "main"]);
    fs::create_dir_all(repo.join(".decapod")).unwrap();
    commit_workspace_file(
        repo,
        ".decapod/config.toml",
        "[repo]\nbase_branch = \"main\"\n[workspace]\nmin_free_bytes = 0\n",
    );
    commit_workspace_file(repo, "README", "initial");
    let old = git_value(repo, &["rev-parse", "HEAD"]);
    commit_workspace_file(repo, "README", "accepted");
    let base = git_value(repo, &["rev-parse", "HEAD"]);
    git(repo, &["checkout", "-b", &branch]);
    commit_workspace_file(repo, "README", "candidate");
    let oid = git_value(repo, &["rev-parse", "HEAD"]);
    git(repo, &["checkout", "main"]);
    let clone = prepare_workspace_clone(repo, &branch, "main", "docker").unwrap();
    assert!(checkout_candidate(repo, &clone, &oid, Some("code_wrong")).is_err());
    assert!(checkout_candidate(repo, &clone, &base, Some(task)).is_err());
    git(repo, &["branch", "-f", &branch, &old]);
    assert!(checkout_candidate(repo, &clone, &old, Some(task)).is_err());
    assert_eq!(git_value(&clone.path, &["rev-parse", "HEAD"]), base);
    git(repo, &["branch", "-f", &branch, &oid]);
    checkout_candidate(repo, &clone, &oid, Some(task)).unwrap();
    assert_eq!(git_value(&clone.path, &["rev-parse", "HEAD"]), oid);
    assert_eq!(git_value(&clone.path, &["rev-parse", "origin/main"]), base);
    assert_eq!(git_value(repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(fs::read_to_string(repo.join("README")).unwrap(), "accepted");
}

#[test]
fn resolve_repo_path_resolves_canonical_root_from_retained_worktree() {
    let temp = tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    commit_workspace_file(&repo, "README", "initial");

    let worktree = repo.join(".decapod/workspaces/retained-wt");
    fs::create_dir_all(worktree.parent().unwrap()).unwrap();
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/code_01mad1ccp3dp970v-topic",
            worktree.to_str().unwrap(),
            "HEAD",
        ],
    );

    let resolved = resolve_repo_path_from(None, &worktree).unwrap();
    assert_eq!(resolved, repo.canonicalize().unwrap());

    let nested = worktree.join("sub");
    fs::create_dir_all(&nested).unwrap();
    let resolved_nested = resolve_repo_path_from(None, &nested).unwrap();
    assert_eq!(resolved_nested, repo.canonicalize().unwrap());
}

#[test]
fn generated_container_script_propagates_failed_and_list_before_checkpoint() {
    let temp = tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    commit_workspace_file(&repo, "README", "initial");

    let workspace = repo.join(".decapod/workspaces/branch");
    fs::create_dir_all(workspace.parent().unwrap()).unwrap();
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/code_01mad1ccp3dp970v",
            workspace.to_str().unwrap(),
            "HEAD",
        ],
    );
    let home = temp.path().join("home");
    let bin = temp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    for (name, executable) in [
        ("git", "/usr/bin/git"),
        ("mkdir", "/bin/mkdir"),
        ("echo", "/bin/echo"),
    ] {
        std::os::unix::fs::symlink(executable, bin.join(name)).unwrap();
    }

    // A non-final AND-list element fails after modifying a file.
    // POSIX `set -e` alone does not abort on non-final `&&` elements; our wrapper
    // must capture and propagate exit status 42 before any checkpoint or commit.
    let script = build_container_script(
        "echo dirty > README && (exit 42) && echo should_never_run",
        "agent/test/code_01mad1ccp3dp970v",
        "main",
        true,
    );
    let output = Command::new("/bin/sh")
        .args(["-c", &script])
        .env("DECAPOD_WORKSPACE", &workspace)
        .env("HOME", &home)
        .env("PATH", &bin)
        .env("GIT_CONFIG_GLOBAL", home.join(".gitconfig"))
        .output()
        .unwrap();

    assert_eq!(
        output.status.code(),
        Some(42),
        "failed AND-list must propagate exact nonzero exit code, stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("should_never_run"),
        "subsequent AND-list command must not run"
    );
    assert_eq!(
        git_value(&workspace, &["log", "-1", "--format=%s"]),
        "fixture work",
        "checkpoint/commit post-processing must not run after failed AND-list"
    );
}
