//! Keep the registry release path and storage feature contract publishable.

fn manifest() -> toml::Value {
    toml::from_str(include_str!("../Cargo.toml")).expect("valid Cargo manifest")
}

#[test]
fn dactyl_release_uses_registry_version_and_matching_lockfile() {
    let manifest = manifest();
    let dependency = &manifest["dependencies"]["dactyl-db"];
    assert_eq!(dependency["version"].as_str(), Some("=0.30.0"));
    for source in ["git", "rev", "branch", "tag", "path"] {
        assert!(
            dependency.get(source).is_none(),
            "unexpected {source} override"
        );
    }

    let lock: toml::Value =
        toml::from_str(include_str!("../Cargo.lock")).expect("valid Cargo lockfile");
    let packages = lock["package"].as_array().expect("locked packages");
    let dactyl: Vec<_> = packages
        .iter()
        .filter(|package| package["name"].as_str() == Some("dactyl-db"))
        .collect();
    assert_eq!(dactyl.len(), 1, "one canonical Dactyl dependency");
    assert_eq!(dactyl[0]["version"].as_str(), Some("0.30.0"));
    assert_eq!(
        dactyl[0]["source"].as_str(),
        Some("registry+https://github.com/rust-lang/crates.io-index")
    );
    assert_eq!(
        dactyl[0]["checksum"].as_str(),
        Some("279ff4e4dab75eaba2327ef9c682431a77f3828ae55930b068db59601a289969")
    );
}

#[test]
fn memoria_core_release_uses_registry_version_and_matching_lockfile() {
    let manifest = manifest();
    let dependency = &manifest["dependencies"]["memoria-core"];
    let version = dependency
        .as_str()
        .or_else(|| dependency.get("version").and_then(|v| v.as_str()));
    assert_eq!(version, Some("=0.5.0"));
    if let Some(table) = dependency.as_table() {
        for source in ["git", "rev", "branch", "tag", "path"] {
            assert!(
                !table.contains_key(source),
                "unexpected {source} override on memoria-core (#2675)"
            );
        }
    }

    let lock: toml::Value =
        toml::from_str(include_str!("../Cargo.lock")).expect("valid Cargo lockfile");
    let packages = lock["package"].as_array().expect("locked packages");
    let memoria: Vec<_> = packages
        .iter()
        .filter(|package| package["name"].as_str() == Some("memoria-core"))
        .collect();
    assert_eq!(memoria.len(), 1, "one canonical memoria-core dependency");
    assert_eq!(memoria[0]["version"].as_str(), Some("0.5.0"));
    assert_eq!(
        memoria[0]["source"].as_str(),
        Some("registry+https://github.com/rust-lang/crates.io-index")
    );
    assert_eq!(
        memoria[0]["checksum"].as_str(),
        Some("565eceeea127f3a4bed627824a236915c1e5465f92b3a32830a621ba619626a2")
    );
}

#[test]
fn publishable_dependencies_have_no_git_or_path_overrides() {
    let manifest = manifest();
    for section in ["dependencies", "build-dependencies"] {
        let Some(table) = manifest.get(section).and_then(|v| v.as_table()) else {
            continue;
        };
        for (name, spec) in table {
            let Some(dep_table) = spec.as_table() else {
                continue;
            };
            for forbidden in ["git", "rev", "branch", "tag", "path"] {
                assert!(
                    !dep_table.contains_key(forbidden),
                    "publishable manifest [{section}].{name} must not carry a {forbidden} source override (#2675)"
                );
            }
            assert!(
                dep_table
                    .get("version")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| !v.trim().is_empty()),
                "publishable manifest [{section}].{name} must pin a registry version (#2675)"
            );
        }
    }

    let lock: toml::Value =
        toml::from_str(include_str!("../Cargo.lock")).expect("valid Cargo lockfile");
    let packages = lock["package"].as_array().expect("locked packages");
    for package in packages {
        let name = package["name"].as_str().unwrap_or("<unknown>");
        if name == "decapod" {
            continue;
        }
        let source = package.get("source").and_then(|v| v.as_str());
        assert!(
            source.is_some_and(|s| s.starts_with("registry+")),
            "locked dependency {name} must come from crates.io registry (not git/path) so cargo package and Nix buildRustPackage succeed without outputHashes (#2675): source={source:?}"
        );
        assert!(
            package
                .get("checksum")
                .and_then(|v| v.as_str())
                .is_some_and(|c| c.len() == 64),
            "locked dependency {name} must record a 64-hex crates.io checksum (#2675)"
        );
    }
}

#[test]
fn locked_quinn_proto_preserves_the_patched_floor_including_inactive_entries() {
    let lock: toml::Value =
        toml::from_str(include_str!("../Cargo.lock")).expect("valid Cargo lockfile");
    let packages = lock["package"].as_array().expect("locked packages");
    let versions: Vec<_> = packages
        .iter()
        .filter(|package| package["name"].as_str() == Some("quinn-proto"))
        .map(|package| {
            let version = package["version"].as_str().expect("Quinn protocol version");
            let components: Vec<u64> = version
                .split('.')
                .map(|part| part.parse().expect("stable numeric Quinn protocol version"))
                .collect();
            assert_eq!(components.len(), 3, "complete protocol version: {version}");
            (components[0], components[1], components[2])
        })
        .collect();
    assert!(
        !versions.is_empty(),
        "Quinn protocol remains in the lock audit"
    );
    for version in versions {
        assert!(version >= (0, 11, 19), "unpatched quinn-proto: {version:?}");
    }
}

#[test]
fn locked_quinn_udp_and_rustix_preserve_patched_floors_including_inactive_entries() {
    let lock: toml::Value =
        toml::from_str(include_str!("../Cargo.lock")).expect("valid Cargo lockfile");
    let packages = lock["package"].as_array().expect("locked packages");

    let parse_semver = |name: &str| -> Vec<(u64, u64, u64)> {
        packages
            .iter()
            .filter(|package| package["name"].as_str() == Some(name))
            .map(|package| {
                let version = package["version"].as_str().expect("crate version");
                let components: Vec<u64> = version
                    .split('.')
                    .map(|part| part.parse().expect("numeric semver component"))
                    .collect();
                assert_eq!(components.len(), 3, "complete semver version: {version}");
                (components[0], components[1], components[2])
            })
            .collect()
    };

    let quinn_udp = parse_semver("quinn-udp");
    assert!(!quinn_udp.is_empty(), "quinn-udp remains in the lock audit");
    for version in quinn_udp {
        assert!(
            ((0, 5, 16)..(0, 6, 0)).contains(&version) || version >= (0, 6, 3),
            "unpatched quinn-udp (RUSTSEC-2026-0538): {version:?}"
        );
    }

    let rustix = parse_semver("rustix");
    assert!(!rustix.is_empty(), "rustix remains in the lock audit");
    for version in rustix {
        assert!(
            version >= (1, 1, 6),
            "unpatched rustix (RUSTSEC-2026-0486): {version:?}"
        );
    }
}

#[test]
fn dactyl_release_preserves_sqlite_neon_and_default_supabase_features() {
    let manifest = manifest();
    let handlers = manifest["dependencies"]["memoria-core"]["features"]
        .as_array()
        .unwrap();
    for handler in ["data-handler-sqlite", "data-handler-neon"] {
        assert!(handlers.iter().any(|v| v.as_str() == Some(handler)));
    }
    let features = manifest["dependencies"]["dactyl-db"]["features"]
        .as_array()
        .expect("Dactyl features");
    for feature in ["sqlite", "neon"] {
        assert!(features.iter().any(|value| value.as_str() == Some(feature)));
    }
    assert!(
        manifest["features"]["default"]
            .as_array()
            .expect("default features")
            .iter()
            .any(|value| value.as_str() == Some("supabase-cloud"))
    );
    assert!(
        manifest["features"]["supabase-cloud"]
            .as_array()
            .expect("Supabase feature forwarding")
            .iter()
            .any(|value| value.as_str() == Some("memoria-core/data-handler-supabase"))
    );
}

#[test]
fn local_sdk_budget_preserves_large_compatible_values_and_rejects_overflow_before_write() {
    use decapod::core::db::{Connection, params};
    let directory = tempfile::tempdir().unwrap();
    let conn = Connection::open(directory.path().join("compatibility.db")).unwrap();
    conn.execute_batch("CREATE TABLE legacy_values (id INTEGER PRIMARY KEY, body TEXT NOT NULL)")
        .unwrap();
    // A genuinely stored value above the new SDK default remains losslessly
    // readable at the full supported cell ceiling, including a bound key in
    // the same parameter set. This does not bypass a production task/event schema.
    let original = "x".repeat(8 * 1024 * 1024);
    conn.execute(
        "INSERT INTO legacy_values(id,body) VALUES (?1,?2)",
        params![1_i64, original.as_str()],
    )
    .unwrap();
    let actual: String = conn
        .query_row("SELECT body FROM legacy_values WHERE id=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(actual, original);
    // An unrelated update retains the original historical content.
    conn.execute("UPDATE legacy_values SET id=2 WHERE id=1", [])
        .unwrap();
    let actual: String = conn
        .query_row("SELECT body FROM legacy_values WHERE id=2", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(actual, original);
    let overflow = "x".repeat(8 * 1024 * 1024 + 1);
    let error = conn
        .execute(
            "INSERT INTO legacy_values(id,body) VALUES (3,?1)",
            params![overflow.as_str()],
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            decapod::core::dactyl_db::Error::Dactyl(dactyl_db::DactylError::Adapter {
                kind: dactyl_db::AdapterErrorKind::Quota,
                ..
            })
        ),
        "{error}"
    );
    // Two individually admissible cells plus a key still exceed the bounded
    // aggregate parameter allowance. Refuse before concatenation can persist
    // an unreadable larger cell in SQLite.
    let aggregate_error = conn
        .execute(
            "INSERT INTO legacy_values(id,body) VALUES (?1,?2 || ?3)",
            params![3_i64, original.as_str(), original.as_str()],
        )
        .unwrap_err();
    match &aggregate_error {
        decapod::core::dactyl_db::Error::Dactyl(error) => {
            assert_eq!(error.adapter_code(), Some("parameter_budget_exceeded"));
        }
        other => panic!("expected SDK aggregate preflight refusal: {other}"),
    }
    let count: i64 = conn
        .query_row("SELECT count(*) FROM legacy_values", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        count, 1,
        "budget rejection must not persist a partial write"
    );
}

#[test]
fn binstall_metadata_matches_cargo_dist_archives_for_all_four_targets() {
    let manifest = manifest();
    let binstall = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("binstall"))
        .expect("Cargo.toml must declare [package.metadata.binstall] (#2675)");
    assert_eq!(
        binstall.get("pkg-url").and_then(|v| v.as_str()),
        Some("{ repo }/releases/download/v{ version }/{ name }-{ target }.tar.xz")
    );
    assert_eq!(
        binstall.get("bin-dir").and_then(|v| v.as_str()),
        Some("{ name }-{ target }/{ bin }{ binary-ext }")
    );
    assert_eq!(
        binstall.get("pkg-fmt").and_then(|v| v.as_str()),
        Some("txz")
    );

    let dist: toml::Value =
        toml::from_str(include_str!("../dist-workspace.toml")).expect("valid dist-workspace.toml");
    let targets: Vec<&str> = dist["dist"]["targets"]
        .as_array()
        .expect("dist targets")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    for expected in [
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        assert!(
            targets.contains(&expected),
            "dist-workspace.toml must publish {expected} matching binstall targets (#2675)"
        );
    }
}

fn run_convergence_fixture(
    version: &str,
    fixture: &serde_json::Value,
    check_local: bool,
) -> (bool, serde_json::Value) {
    let dir = tempfile::tempdir().expect("tempdir");
    let script_path = dir.path().join("verify_release_convergence.py");
    std::fs::write(
        &script_path,
        include_str!("../assets/tools/verify_release_convergence.py"),
    )
    .expect("write convergence verifier");
    let fixture_path = dir.path().join("fixture.json");
    std::fs::write(
        &fixture_path,
        serde_json::to_string_pretty(fixture).unwrap(),
    )
    .expect("write fixture");

    let mut cmd = std::process::Command::new("python3");
    cmd.arg(&script_path)
        .arg("--version")
        .arg(version)
        .arg("--fixture-json")
        .arg(&fixture_path);
    if check_local {
        cmd.arg("--check-local");
    }
    let output = cmd.output().expect("execute verify_release_convergence.py");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid verifier JSON ({err}); stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), report)
}

fn converged_fixture(version: &str) -> serde_json::Value {
    let sha_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222222222222222222222222222";
    let sha_c = "3333333333333333333333333333333333333333333333333333333333333333";
    let sha_d = "4444444444444444444444444444444444444444444444444444444444444444";
    serde_json::json!({
        "crates_io": {
            "max_version": version,
            "versions": [{"vers": version, "yanked": false}],
            "dependencies": [
                {"name": "memoria-core", "version": "0.5.0", "git_or_path": false, "published": true},
                {"name": "dactyl-db", "version": "0.30.0", "git_or_path": false, "published": true}
            ]
        },
        "github_releases": {
            "tag_name": format!("v{version}"),
            "draft": false,
            "prerelease": false,
            "assets": {
                "decapod-x86_64-unknown-linux-gnu.tar.xz": {"sha256": sha_a},
                "decapod-x86_64-unknown-linux-gnu.tar.xz.sha256": {"sha256": sha_a},
                "decapod-aarch64-unknown-linux-gnu.tar.xz": {"sha256": sha_b},
                "decapod-aarch64-unknown-linux-gnu.tar.xz.sha256": {"sha256": sha_b},
                "decapod-x86_64-apple-darwin.tar.xz": {"sha256": sha_c},
                "decapod-x86_64-apple-darwin.tar.xz.sha256": {"sha256": sha_c},
                "decapod-aarch64-apple-darwin.tar.xz": {"sha256": sha_d},
                "decapod-aarch64-apple-darwin.tar.xz.sha256": {"sha256": sha_d},
                "dist-manifest.json": {"sha256": sha_a}
            }
        },
        "cargo_binstall": {
            "pkg_url": "{ repo }/releases/download/v{ version }/{ name }-{ target }.tar.xz",
            "bin_dir": "{ name }-{ target }/{ bin }{ binary-ext }",
            "pkg_fmt": "txz",
            "reachable_targets": {
                "x86_64-unknown-linux-gnu": true,
                "aarch64-unknown-linux-gnu": true,
                "x86_64-apple-darwin": true,
                "aarch64-apple-darwin": true
            }
        },
        "homebrew": {
            "version": version,
            "sha256_by_target": {
                "x86_64-unknown-linux-gnu": sha_a,
                "aarch64-unknown-linux-gnu": sha_b,
                "x86_64-apple-darwin": sha_c,
                "aarch64-apple-darwin": sha_d
            }
        },
        "nix_cachix": {
            "cargo_version": version,
            "has_git_dependencies": false,
            "cachix_public": true,
            "x86_64_linux_verified": true,
            "aarch64_darwin_verified": true,
            "cachix_published": true
        },
        "ghcr": {
            format!("v{version}-debian"): ["linux/amd64", "linux/arm64"],
            format!("v{version}-alpine"): ["linux/amd64", "linux/arm64"]
        },
        "local": {
            "binaries": [{"path": "/opt/homebrew/bin/decapod", "version": version}],
            "agents_declared_release": version
        }
    })
}

fn finding_codes(report: &serde_json::Value) -> Vec<String> {
    report["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .filter_map(|item| item["code"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn convergence_gate_passes_only_when_all_six_channels_and_local_contract_match() {
    let fixture = converged_fixture("0.200.1");
    let (ok, report) = run_convergence_fixture("0.200.1", &fixture, true);
    assert!(ok, "expected converged release to pass: {report}");
    assert_eq!(report["converged"], serde_json::json!(true));
    assert_eq!(report["native_only_partial"], serde_json::json!(false));
    assert!(finding_codes(&report).is_empty());
}

#[test]
fn convergence_gate_rejects_distribution_version_divergence_and_partial_native_release() {
    let mut fixture = converged_fixture("0.200.0");
    fixture["crates_io"]["max_version"] = serde_json::json!("0.199.0");
    fixture["crates_io"]["versions"] = serde_json::json!([{"vers": "0.199.0", "yanked": false}]);
    let (ok, report) = run_convergence_fixture("0.200.0", &fixture, false);
    assert!(!ok, "native-only release must fail convergence: {report}");
    assert_eq!(report["native_only_partial"], serde_json::json!(true));
    let codes = finding_codes(&report);
    assert!(codes.contains(&"DISTRIBUTION_VERSION_DIVERGENCE".to_string()));
    assert!(codes.contains(&"PARTIAL_RELEASE_NOT_CONVERGED".to_string()));
}

#[test]
fn convergence_gate_rejects_unpublished_registry_dependency() {
    let mut fixture = converged_fixture("0.200.1");
    fixture["crates_io"]["dependencies"][0]["published"] = serde_json::json!(false);
    let (ok, report) = run_convergence_fixture("0.200.1", &fixture, false);
    assert!(!ok);
    assert!(finding_codes(&report).contains(&"UNPUBLISHED_REGISTRY_DEPENDENCY".to_string()));
}

#[test]
fn convergence_gate_rejects_homebrew_checksum_mismatch_and_incomplete_ghcr() {
    let mut fixture = converged_fixture("0.200.1");
    fixture["homebrew"]["sha256_by_target"]["aarch64-apple-darwin"] =
        serde_json::json!("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff");
    fixture["ghcr"]["v0.200.1-alpine"] = serde_json::json!(["linux/amd64"]);
    let (ok, report) = run_convergence_fixture("0.200.1", &fixture, false);
    assert!(!ok);
    let codes = finding_codes(&report);
    assert!(codes.contains(&"HOMEBREW_CHECKSUM_MISMATCH".to_string()));
    assert!(codes.contains(&"GHCR_ARCH_INCOMPLETE".to_string()));
}

#[test]
fn convergence_gate_rejects_stale_shadowed_local_binary_and_incompatible_controller() {
    let mut fixture = converged_fixture("0.200.1");
    fixture["local"]["binaries"] = serde_json::json!([
        {"path": "/Users/arx/.cargo/bin/decapod", "version": "0.199.0"},
        {"path": "/opt/homebrew/bin/decapod", "version": "0.200.1"}
    ]);
    let (ok, report) = run_convergence_fixture("0.200.1", &fixture, true);
    assert!(!ok);
    let codes = finding_codes(&report);
    assert!(codes.contains(&"STALE_SHADOWED_BINARY".to_string()));
    assert!(codes.contains(&"INCOMPATIBLE_CONTROLLER_CONTRACT".to_string()));
}

#[cfg(feature = "supabase-cloud")]
#[test]
fn packaged_knowledge_ref_refuses_invalid_refs_and_missing_credentials() {
    use std::{fs, process::Command};

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repository");
    let home = dir.path().join("home");
    fs::create_dir_all(repo.join(".decapod/data")).unwrap();
    fs::create_dir(&home).unwrap();
    let execute = |bin: &str, args: &[&str]| {
        Command::new(bin)
            .args(args)
            .current_dir(&repo)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
    };
    assert!(execute("git", &["init", "-q"]).status.success());
    assert!(
        execute(
            "git",
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/DecapodLabs/decapod.git"
            ]
        )
        .status
        .success()
    );

    for (reference, expected) in [
        ("heads/../../test", "Invalid knowledge ref"),
        ("main", "\"status\": \"missing\""),
    ] {
        let result = execute(
            env!("CARGO_BIN_EXE_decapod"),
            &["cloud", "knowledge-ref", reference, "--format", "json"],
        );
        assert!(!result.status.success());
        let output = String::from_utf8([result.stdout, result.stderr].concat()).unwrap();
        assert!(output.contains(expected), "{output}");
        assert!(!output.contains("\"oid\""));
    }
}
