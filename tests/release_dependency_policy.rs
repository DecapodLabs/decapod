//! Keep the registry release path and storage feature contract publishable.

fn manifest() -> toml::Value {
    toml::from_str(include_str!("../Cargo.toml")).expect("valid Cargo manifest")
}

#[test]
fn dactyl_release_uses_registry_version_and_matching_lockfile() {
    let manifest = manifest();
    let dependency = &manifest["dependencies"]["dactyl-db"];
    assert_eq!(dependency["version"].as_str(), Some("=0.29.0"));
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
    assert_eq!(dactyl[0]["version"].as_str(), Some("0.29.0"));
    assert_eq!(
        dactyl[0]["source"].as_str(),
        Some("registry+https://github.com/rust-lang/crates.io-index")
    );
    assert_eq!(
        dactyl[0]["checksum"].as_str(),
        Some("212dd32b6f43ba9c496a2350a271950cfccb329b6d4a5372a8f13f88acb3c460")
    );
}

#[test]
fn memoria_core_release_uses_registry_version_and_matching_lockfile() {
    let manifest = manifest();
    let dependency = &manifest["dependencies"]["memoria-core"];
    let version = dependency
        .as_str()
        .or_else(|| dependency.get("version").and_then(|v| v.as_str()));
    assert_eq!(version, Some("=0.2.0"));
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
    assert_eq!(memoria[0]["version"].as_str(), Some("0.2.0"));
    assert_eq!(
        memoria[0]["source"].as_str(),
        Some("registry+https://github.com/rust-lang/crates.io-index")
    );
    assert_eq!(
        memoria[0]["checksum"].as_str(),
        Some("76e322b6415aa19541a6b264bccc05a47e2fc41058f6385bb1f860351dd5ee9c")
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
            .any(|value| value.as_str() == Some("dactyl-db/supabase"))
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
