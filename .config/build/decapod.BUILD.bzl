load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_library", "rust_test")
load(
    "@rules_rust//cargo:defs.bzl",
    "cargo_build_script",
    "cargo_toml_env_vars",
)
load("@crates//:defs.bzl", "all_crate_deps")
load("//.config/build:cargo_inputs_tests.bzl", "cargo_inputs_test")


def decapod_targets():
    cargo_inputs_test(name = "cargo_inputs_policy")

    # Native-proof integration fixture only; never a shipped Cargo binary.
    rust_binary(
        name = "native_proof_fixture",
        srcs = ["tests/fixtures/native_proof_fixture.rs"],
        edition = "2024",
        testonly = True,
    )

    # Compiled continuation plugin fixture for offline simulator tests without ambient rustc.
    rust_binary(
        name = "continuation_plugin_fixture",
        srcs = ["tests/fixtures/continuation_plugin_fixture.rs"],
        edition = "2024",
        testonly = True,
    )

    # Precompiled stdio JSON-RPC Constitution content provider test fixture (#2767).
    rust_binary(
        name = "constitution_provider_fixture",
        srcs = ["tests/fixtures/constitution_provider_fixture.rs"],
        edition = "2024",
        testonly = True,
    )

    # Compile the real verifier for its shell-boundary test without ambient rustc.
    rust_binary(
        name = "integration_custody_fixture",
        srcs = ["assets/tools/integration_custody.rs"],
        edition = "2024",
        testonly = True,
    )

    # Created-branch workflow tests execute real CLIs in relocated shards.
    rust_binary(
        name = "created_context_fixture",
        srcs = ["assets/tools/ci_event_context.rs"],
        edition = "2024",
        testonly = True,
    )

    rust_binary(
        name = "created_profile_fixture",
        srcs = [
            "assets/tools/source_ci_profile.rs",
            "assets/tools/source_ci_custody.rs",
            "assets/tools/source_ci_toolchain.rs",
            "assets/tools/source_ci_workflow_owned.rs",
            "assets/tools/integration_shards.rs",
            "assets/tools/integration_custody.rs",
            "assets/tools/ci_event_context.rs",
            "assets/tools/release_metadata.rs",
            "assets/tools/docs_sync.rs",
            "src/decapod/core/release_metadata.rs",
        ],
        crate_root = "assets/tools/source_ci_profile.rs",
        compile_data = native.glob(["assets/tools/source_ci/*.sh"]) + ["assets/tools/docs_seo.py"],
        edition = "2024",
        testonly = True,
    )

    # Docs-boundary tests run in relocated shards without an ambient Rust install.
    rust_binary(
        name = "docs_sync_fixture",
        srcs = ["tests/fixtures/docs_sync_fixture.rs"],
        edition = "2024",
        testonly = True,
    )

    # This supervisor owns only test scratch, never Bazel's output/cache trees.
    rust_binary(
        name = "build_lifecycle",
        srcs = ["assets/tools/build_lifecycle.rs"],
        edition = "2024",
    )

    rust_binary(
        name = "integration_shards",
        srcs = ["assets/tools/integration_shards.rs"],
        edition = "2024",
    )

    rust_test(
        name = "build_lifecycle_tests",
        srcs = [
            "assets/tools/build_lifecycle.rs",
            "assets/tools/build_lifecycle_tests.rs",
        ],
        crate_root = "assets/tools/build_lifecycle.rs",
        edition = "2024",
        compile_data = [
            "//:.cargo/config.toml",
            "//.config/build:BUILD.bazel",
            "//.config/build:bazelrc",
            "//.config/build:decapod.BUILD.bzl",
        ],
    )

    cargo_toml_env_vars(
        name = "cargo_pkg_env",
        src = "Cargo.toml",
    )

    cargo_build_script(
        name = "build_script",
        srcs = ["assets/build/compress_constitution.rs", "assets/build/constitution_admission.rs"],
        crate_root = "assets/build/compress_constitution.rs",
        edition = "2024",
        data = [
            "assets/kernel_orientation.json",
            "assets/constitution_directive_ids.json",
            "assets/constitution.json",
            "CHANGELOG.md",
            "docs/agent/README.md",
            "docs/agent/api-index.md",
            "docs/agent/command-contracts.md",
            "docs/agent/config-schema.md",
            "docs/agent/contribution-conventions.md",
            "docs/agent/error-recovery.md",
            "docs/agent/llms.txt",
            "docs/agent/mcp.md",
            "docs/agent/payload-examples.md",
            "docs/agent/product-field-guide.md",
            "docs/agent/repository-readiness.md",
            "docs/agent/state-model.md",
        ],
        deps = all_crate_deps(build = True),
    )

    rust_library(
        name = "decapod_lib",
        srcs = native.glob(["src/**/*.rs"], exclude = ["src/main.rs", "src/bin/*.rs"]),
        compile_data = native.glob(["src/**/*.sql"])
        + ["docs/agent/repository-readiness.md"]
        + [
            # Synthetic release inputs are materialized only inside test fixtures.
            "tests/fixtures/derived-release/Cargo.toml.fixture",
            "tests/fixtures/derived-release/Cargo.lock",
            "tests/fixtures/derived-release/CHANGELOG.md",
            "tests/fixtures/derived-release/.github_release.toml",
            "tests/fixtures/derived-release/dist-workspace.toml",
            "tests/fixtures/derived-release/dist.toml",
            "tests/fixtures/release_pinned_preparation.yml",
            "tests/fixtures/release-cli-parity-2849.yml",
        ]
        + native.glob(["src/decapod/core/snapshot_provider/source_execution/*.json"])
        # Public metadata regression fixtures and the authored policy they check.
        + native.glob(["src/decapod/core/snapshot_provider/public_buildkite/ci_attested/fixtures/*.json"])
        + [".decapod/config.toml"]
        # The controller embeds the complete reviewed carrier, and runtime
        # admission fixtures materialize the same workflow bytes. Keep these
        # explicit sandbox inputs aligned with readiness_profile::carrier_files.
        + native.glob([
            ".github/actions/**",
            ".github/scripts/**",
            ".github/workflows/*.yml",
        ])
        + native.glob(["assets/tools/source_ci/*.sh"])
        + ["assets/tools/docs_seo.py"]
        + native.glob(["assets/schemas/*.schema.json"])
        + native.glob(["assets/schemas/examples/*.json"])
        + native.glob(["assets/fixtures/skill_author_conformance/**"])
        + [
            "assets/tools/source_ci_profile.rs",
                "assets/tools/source_ci_custody.rs",
                "assets/tools/source_ci_toolchain.rs",
                "assets/tools/source_ci_workflow_owned.rs",
                "assets/tools/release_metadata.rs",
                "assets/tools/docs_sync.rs",
                "assets/tools/integration_custody.rs",
                "assets/tools/ci_event_context.rs",
            "assets/tools/integration_shards.rs",
            "assets/templates/claims.json",
            "assets/templates/governance.json",
            "src/decapod/hooks/commit-msg.sh",
            "src/decapod/plugins/container/Dockerfile.template",
            "src/decapod/plugins/container/startup.sh",
            "src/decapod/plugins/container/host-control-plane.sh",
        ],
        edition = "2024",
        crate_features = ["supabase-cloud"],
        crate_name = "decapod",
        # Keep Bazel's release identity aligned with Cargo.toml instead of
        # duplicating the package version in this BUILD file.
        rustc_env_files = [":cargo_pkg_env"],
        deps = [
            ":build_script",
        ] + all_crate_deps(normal = True),
        proc_macro_deps = all_crate_deps(proc_macro = True),
    )

    rust_binary(
        name = "decapod",
        srcs = ["src/main.rs"],
        edition = "2024",
        crate_features = ["supabase-cloud"],
        # The CI setup receipt includes this executable within a 128 MiB member limit.
        rustc_flags = select({
            "@bazel_tools//src/conditions:linux": ["-Cstrip=symbols"],
            "//conditions:default": [],
        }),
        deps = [
            ":decapod_lib",
        ] + all_crate_deps(normal = True),
        proc_macro_deps = all_crate_deps(proc_macro = True),
    )

    rust_binary(
        name = "release_projection_drift",
        srcs = [
            "assets/tools/release_projection_drift.rs",
            "src/decapod/core/release_projection_drift.rs",
        ],
        crate_root = "assets/tools/release_projection_drift.rs",
        edition = "2024",
        deps = [":decapod_lib"] + all_crate_deps(normal = True),
        proc_macro_deps = all_crate_deps(proc_macro = True),
    )

    rust_test(
        name = "release_projection_drift_policy",
        srcs = [
            "assets/tools/release_projection_drift.rs",
            "src/decapod/core/release_projection_drift.rs",
            "assets/tools/release_projection_drift_tests.rs",
        ],
        crate_root = "assets/tools/release_projection_drift.rs",
        edition = "2024",
        deps = [":decapod_lib"] + all_crate_deps(normal = True, normal_dev = True),
        proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True),
    )

    rust_test(
        name = "core_tests",
        timeout = "long",
        tags = ["exclusive"],
        env = {
            "RUST_TEST_THREADS": "1",
        },
        crate_root = "tests/core/core.rs",
        srcs = ["tests/core/core.rs", "tests/datastore_encoding_compat_1937.rs", "tests/datastore_relational_compaction.rs", "tests/datastore_contract.rs", "tests/datastore_scope.rs", "tests/lease_fencing_consistency_1935.rs", "tests/crash_durability_1934.rs", "tests/derived_replay_1936.rs", "tests/kernel_workload_1938.rs"],
        edition = "2024",
        compile_data = ["docs/datastore-v2/logical_contract_v1.json", "docs/encoding-compatibility.md"] + native.glob(["tests/fixtures/migration/**"]),
        crate_features = ["supabase-cloud"],
        rustc_env_files = [":cargo_pkg_env"],
        rustc_env = {
            "CARGO_BIN_EXE_decapod": "./$(rootpath //:decapod)",
        },
        data = [
            "//:decapod",
        ] + native.glob(["tests/fixtures/migration/**"]),
        deps = [
            ":decapod_lib",
        ] + all_crate_deps(normal = True, normal_dev = True),
        proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True),
    )

    # Automatically generate rust_test targets for each integration test in tests/*.rs
    [
        rust_test(
            name = path[6:-3],  # strip "tests/" and ".rs"
            # The broker suite includes 20 separately authenticated clients,
            # crash recovery and launch probes. Individual client waits remain
            # bounded; retain a finite aggregate budget for their stage evidence.
            # Gatling runs the complete 50-case CLI suite. The 300s moderate
            # ceiling cut off post-merge CI before completion; keep its full
            # suite and four threads while allowing Bazel's finite 900s budget.
            # The expanded CLI contract suite took 294s even in isolation.
            # Use the finite 900s aggregate class for its real CLI fixtures.
            # The entrypoint suite includes genuine docs CLI admission and
            # infer_precision; give it the finite 900s budget and exclusive isolation.
            # Contract enforcement runs 22 real CLI cases sequentially; its
            # 300s aggregate expired after 16 completed cases in hosted CI.
            # The shared helper retains a separate 60s subprocess deadline.
            timeout = "long" if path in ["tests/gatling.rs", "tests/group_broker.rs", "tests/interop_conformance.rs", "tests/cli_contract_enforcement.rs", "tests/entrypoint_validation_contracts.rs"] else "moderate",
            # These suites depend on finite process/request deadlines. Rust's
            # test-threads flag alone does not isolate concurrent Bazel targets.
            # Keep all broker clients concurrent within its exclusive target.
            tags = ["exclusive"] if path in [
                "tests/group_broker.rs",
                "tests/validate_termination.rs",
            ] else [],
            srcs = [path, "tests/concurrency_state_machine_2174.rs"] if path == "tests/gatling.rs" else [path] + [
                "tests/common/consumer_readiness_fixture.rs",
                "tests/support/cli_bin.rs",
                "tests/support/cli_workunit_recovery.rs",
                "tests/support/justfile_inventory.rs",
                "tests/support/storage_inventory.rs",
                "tests/support/recovery_filesystem.rs",
                "tests/fixtures/justfile_consumer/src/lib.rs",
                "tests/fixtures/justfile_consumer/src/distance.rs",
                "tests/fixtures/justfile_consumer/src/temperature.rs",
            ] if path == "tests/cli_contracts.rs" else [
                path,
                "tests/support/cli_bin.rs",
            ] if path in ["tests/effective_grant_cli_contracts.rs", "tests/entrypoint_correctness.rs"] else [
                path,
                "tests/support/cli_bin.rs",
                "tests/common/consumer_readiness_fixture.rs",
                "tests/support/fresh_docs_readiness.rs",
                "tests/acceptance/publication_admission.rs",
            ] if path == "tests/entrypoint_validation_contracts.rs" else [
                path,
                "tests/support/recovery_filesystem.rs",
            ] if path == "tests/sqlite_maintenance.rs" else [
                path,
                "tests/common/consumer_readiness_fixture.rs",
            ] if path == "tests/consumer_readiness.rs" else [path] + [
                "assets/tools/release_metadata.rs",
                "src/decapod/core/release_metadata.rs",
                "assets/tools/source_ci_profile.rs",
                "assets/tools/source_ci_custody.rs",
                "assets/tools/source_ci_toolchain.rs",
                "assets/tools/source_ci_workflow_owned.rs",
                "assets/tools/docs_sync.rs",
                "assets/tools/integration_custody.rs",
                "assets/tools/ci_event_context.rs",
                "assets/tools/integration_shards.rs",
            ] if path == "tests/release_metadata_policy.rs" else [path] + [
                "assets/tools/release_cpu.rs",
            ] if path == "tests/release_cpu_policy.rs" else [path] + [
                "assets/tools/integration_shards.rs",
            ] if path == "tests/integration_sharding_policy.rs" else [path] + [
                "assets/tools/ci_event_context.rs",
                "src/decapod/core/release_metadata.rs",
            ] if path == "tests/ci_event_context_policy.rs" else [path] + [
                "assets/tools/integration_custody.rs",
                "assets/tools/ci_event_context.rs",
            ] if path == "tests/integration_custody_policy.rs" else [path] + [
                "assets/tools/docs_sync.rs",
                "tests/support/docs_sync_cases.rs",
            ] if path == "tests/docs_sync_checkpoint_boundary.rs" else [path] + [
                "assets/tools/source_ci_profile.rs",
                "assets/tools/source_ci_custody.rs",
                "assets/tools/source_ci_toolchain.rs",
                "assets/tools/source_ci_workflow_owned.rs",
                "assets/tools/release_metadata.rs",
                "assets/tools/docs_sync.rs",
                "assets/tools/integration_custody.rs",
                "assets/tools/ci_event_context.rs",
                "assets/tools/integration_shards.rs",
                "src/decapod/core/release_metadata.rs",
            ] if path in ["tests/source_ci_profile_policy.rs", "tests/ci_checkout_policy.rs"] else [path, "tests/support/interop_harness.rs"] if path == "tests/interop_conformance.rs" else [path, "assets/build/constitution_admission.rs", "assets/tools/constitution_history.rs"] if path == "tests/constitution_scaffolding.rs" else [path],
            crate_root = path,
            compile_data = native.glob(["assets/tools/source_ci/*.sh"]) + ["assets/tools/docs_seo.py"] + ([
                "assets/constitution.json",
                "assets/schemas/constitution.schema.json",
            ] if path == "tests/constitution_scaffolding.rs" else ["src/decapod/lib.rs"] if path == "tests/consumer_readiness.rs" else [".github/actions/ci-context/action.yml"] if path == "tests/ci_event_context_policy.rs" else [".github/workflows/ci.yml", ".github/workflows/decapod-validate.yml", ".github/workflows/docs.yml", ".github/workflows/docs_sync.yml"] if path == "tests/integration_custody_policy.rs" else ["tests/fixtures/native_proof_fixture.rs"] if path == "tests/native_proof_execution.rs" else ["tests/fixtures/continuation_plugin_fixture.rs"] if path == "tests/wave2a_marketplace_plugin_machines.rs" else ["Cargo.toml", "Cargo.lock", "dist-workspace.toml", "assets/tools/verify_release_convergence.py"] if path == "tests/release_dependency_policy.rs" else [
                ".github/workflows/ci.yml",
                ".github/workflows/nix-flake.yml",
            ] if path == "tests/release_metadata_policy.rs" else [
                ".github/workflows/ci.yml",
                "//.config/build:decapod.BUILD.bzl",
            ] if path == "tests/integration_sharding_policy.rs" else [
                ".bazelversion",
                "//.config/build:bazelrc",
                ".github/actions/validation-checkout/action.yml",
                ".github/actions/ci-context/action.yml",
                ".github/workflows/ci.yml",
                ".github/workflows/decapod-validate.yml",
            ] if path == "tests/ci_checkout_policy.rs" else [
                ".github/actions/ci-context/action.yml",
                ".github/actions/source-ci-profile/action.yml",
                "assets/tools/source_ci_profile.rs",
                "assets/tools/source_ci_custody.rs",
                "assets/tools/source_ci_workflow_owned.rs",
                ".github/workflows/release.yml",
                ".github/workflows/release-images.yml",
            ] if path == "tests/release_workflow_policy.rs" else [
                ".github/actions/ci-context/action.yml",
                ".github/workflows/constitution-sync.yml",
            ] if path == "tests/created_branch_workflow_policy.rs" else [
                ".github/workflows/release.yml",
                ".github/scripts/release-build.sh",
                "dist-workspace.toml",
                "//:.cargo/config.toml",
            ] if path == "tests/release_cpu_policy.rs" else [
                "Cargo.toml",
                "dist.toml",
                "dist-workspace.toml",
            ] if path == "tests/release_distribution_policy.rs" else [
                "assets/schemas/trajectory.schema.json",
                "docs/agent/command-contracts.md",
                "docs/agent/payload-examples.md",
            ] if path == "tests/trajectory_docs.rs" else [
                "docs/agent/README.md",
                "docs/agent/api-index.md",
                "docs/agent/llms.txt",
            ] if path == "tests/contract_conformance.rs" else [
                "src/decapod/core/assets.rs",
                "src/decapod/core/docs_cli.rs",
                "src/decapod/core/validate.rs",
                "src/decapod/cli.rs",
                "src/decapod/lib.rs",
                "docs/agent/api-index.md",
                "docs/agent/command-contracts.md",
                "docs/agent/config-schema.md",
                "docs/agent/contribution-conventions.md",
            ] if path == "tests/specs_refresh_docs.rs" else [
                ".github/workflows/docs_sync.yml",
                ".github/workflows/docs_autosync.yml",
                ".github/actions/docs-drift/action.yml",
                "assets/tools/docs_sync.rs",
                "assets/tools/docs_autosync_governed.sh",
                "tests/fixtures/docs_sync_fixture.rs",
            ] if path == "tests/docs_sync_checkpoint_boundary.rs" else [
                "docs/trust-and-egress-inventory.md",
                "src/decapod/lib.rs",
                "src/decapod/core/rpc.rs",
                "src/decapod/core/observability_projections/telemetry.rs",
            ] if path == "tests/trust_egress_gate.rs" else [
                ".github/actions/source-ci-profile/action.yml",
                "tests/fixtures/derived-release/Cargo.toml.fixture",
                "src/decapod/core/derived_release_profile_tests.rs",
            ] + native.glob([".github/workflows/*.yml"]) if path == "tests/source_ci_profile_policy.rs" else []) + (native.glob(["tests/fixtures/justfile_consumer/**"]) if path == "tests/cli_contracts.rs" else []) + (["tests/fixtures/interop_strict_json.py", "tests/fixtures/interop_json_vectors.v1.json", "assets/schemas/interop-json-vectors.schema.json"] if path == "tests/interop_conformance.rs" else []) + (native.glob(["tests/fixtures/migration/**"]) + ["docs/encoding-compatibility.md"] if path == "tests/datastore_encoding_compat_1937.rs" else []) + (["assets/fixtures/constitution_synthetic.json"] if path == "tests/slim_kernel_constitution_provider.rs" else []),
            edition = "2024",
            crate_features = ["supabase-cloud"],
            rustc_env_files = [":cargo_pkg_env"],
            rustc_env = {
                "CARGO_BIN_EXE_decapod": "./$(rootpath //:decapod)",
                "DECAPOD_CUSTODY_TEST_FIXTURE": "./$(rootpath //:integration_custody_fixture)" if path == "tests/integration_custody_policy.rs" else "",
                "DECAPOD_DOCS_SYNC_TEST_FIXTURE": "./$(rootpath //:docs_sync_fixture)" if path == "tests/docs_sync_checkpoint_boundary.rs" else "",
                "DECAPOD_NATIVE_PROOF_TEST_FIXTURE": "./$(rootpath //:native_proof_fixture)" if path == "tests/native_proof_execution.rs" else "",
                "DECAPOD_CONTINUATION_PLUGIN_FIXTURE": "./$(rootpath //:continuation_plugin_fixture)" if path == "tests/wave2a_marketplace_plugin_machines.rs" else "",
                "DECAPOD_CREATED_CONTEXT_TEST_FIXTURE": "./$(rootpath //:created_context_fixture)" if path == "tests/created_branch_workflow_policy.rs" else "",
                "DECAPOD_CREATED_PROFILE_TEST_FIXTURE": "./$(rootpath //:created_profile_fixture)" if path == "tests/created_branch_workflow_policy.rs" else "",
                "DECAPOD_CONSTITUTION_PROVIDER_FIXTURE": "./$(rootpath //:constitution_provider_fixture)" if path == "tests/slim_kernel_constitution_provider.rs" else "",
            },
            data = [
                "//:decapod",
                ".github/workflows/ci.yml",
                ".decapod/config.toml",
                ".decapod/contracts/README_CONTRACTS.json",
                "AGENTS.md",
                "CLAUDE.md",
                "CODEX.md",
                "GEMINI.md",
                "README.md",
                "SECURITY.md",
                "assets/constitution.json",
                "src/decapod/cli.rs",
                "src/decapod/lib.rs",
            ] + (native.glob(["assets/fixtures/skill_author_conformance/**"]) if path == "tests/host_marketplace_live_execution_2765_2768_2816.rs" else []) + ([
                # This policy reads repository fixtures and executes only the
                # checked-in plan helper against mocked cargo binaries.
                "Cargo.toml",
                "Cargo.lock",
                ".github/scripts/release-plan.sh",
                ".github/workflows/release.yml",
                ".github/workflows/release-images.yml",
                ".github/workflows/decapod-validate.yml",
                ".github/workflows/docs_sync.yml",
                "assets/Dockerfile.workspace",
            ] if path == "tests/release_workflow_policy.rs" else [
                "assets/tools/verify_release_cli_parity.sh",
                "tests/fixtures/release-cli-parity-2849.yml",
            ] if path == "tests/release_cli_parity_2849.rs" else native.glob([
                ".github/workflows/*.yml",
            ], exclude = [".github/workflows/ci.yml"]) if path == "tests/source_ci_profile_policy.rs" else []) + native.glob([
                # Runtime state is intentionally absent from a clean checkout;
                # tests create the managed surfaces they need at runtime.
                ".decapod/managed/**/*",
                ".decapod/governance.json",
            ], allow_empty = True) + ([":native_proof_fixture"] if path == "tests/native_proof_execution.rs" else [":continuation_plugin_fixture"] if path == "tests/wave2a_marketplace_plugin_machines.rs" else [":integration_custody_fixture"] if path == "tests/integration_custody_policy.rs" else [":docs_sync_fixture", "assets/tools/docs_autosync_governed.sh"] if path == "tests/docs_sync_checkpoint_boundary.rs" else [":created_context_fixture", ":created_profile_fixture"] if path == "tests/created_branch_workflow_policy.rs" else [":constitution_provider_fixture"] if path == "tests/slim_kernel_constitution_provider.rs" else []),
            deps = [
                ":decapod_lib",
            ] + all_crate_deps(normal = True, normal_dev = True),
            proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True),
        )
        for path in native.glob(["tests/*.rs"])
    ]

    # Automatically generate rust_test targets for plugins integration tests
    [
        rust_test(
            name = "plugins_" + path[14:-3] + "_tests",  # e.g., plugins_todo_tests
            # Forty sequential custody/storage cases exhausted the moderate
            # aggregate in hosted CI. Keep the complete suite finite and
            # isolated; its internal concurrent workers still run together.
            timeout = "long" if path == "tests/plugins/todo.rs" else "moderate",
            tags = ["exclusive"] if path == "tests/plugins/todo.rs" else [],
            srcs = [path],
            edition = "2024",
            crate_features = ["supabase-cloud"],
            rustc_env_files = [":cargo_pkg_env"],
            rustc_env = {
                "CARGO_BIN_EXE_decapod": "./$(rootpath //:decapod)",
            },
            data = [
                "//:decapod",
            ],
            deps = [
                ":decapod_lib",
            ] + all_crate_deps(normal = True, normal_dev = True),
            proc_macro_deps = all_crate_deps(proc_macro = True, proc_macro_dev = True),
        )
        for path in native.glob(["tests/plugins/*.rs"], exclude = ["tests/plugins/mod.rs"])
    ]
