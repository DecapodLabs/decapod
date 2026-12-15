//! Selective test planning and execution for the `decapod qa` command.

use crate::core::error::DecapodError;
use clap::Args;
use std::collections::HashMap;
use std::process::{Command, Stdio};

#[derive(Args, Debug)]
pub struct SelectiveTestCli {
    #[arg(help = "Files to test (comma or space separated)")]
    files: Option<String>,

    #[arg(long, help = "Run all tests")]
    all: bool,

    #[arg(long, help = "Run in reflex mode (post-commit hook style)")]
    reflex: bool,
}

fn get_changed_files() -> Vec<String> {
    let output = Command::new("git")
        .args(["status", "--porcelain"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());

    match output {
        Some(out) => out
            .lines()
            .filter_map(|line| {
                let status = line.get(..2)?;
                if !status
                    .chars()
                    .any(|c| matches!(c, 'M' | 'A' | 'D' | 'R' | 'C' | '?'))
                {
                    return None;
                }
                let path = line.get(3..)?.trim();
                let path = path
                    .split_once(" -> ")
                    .map(|(_, destination)| destination)
                    .unwrap_or(path);
                (!path.is_empty()).then(|| path.to_string())
            })
            .collect(),
        None => Vec::new(),
    }
}

fn get_changed_files_from_arg(files: &str) -> Vec<String> {
    files
        .split([',', ' '])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_ignored_path(path: &str) -> bool {
    path.starts_with("target/")
        || path.starts_with("build/")
        || path.starts_with(".git/")
        || path == "Cargo.lock"
        || path == "flake.lock"
        || path.starts_with("docs/")
        || path.starts_with("constitution_embed")
        || path.starts_with(".decapod/")
        || path.starts_with("project/")
        || path.starts_with("tests/fixtures")
        || path.starts_with("tests/golden")
}

fn add_tests_for_file(file: &str, tests_to_run: &mut HashMap<String, bool>) {
    match file {
        "src/decapod/core/todo.rs" => {
            tests_to_run.insert("todo_enforcement".to_string(), true);
            tests_to_run.insert("todo_rebuild_compat".to_string(), true);
        }
        "src/decapod/core/validate.rs" => {
            tests_to_run.insert("validate_termination".to_string(), true);
            tests_to_run.insert("validate_optional_artifact_gates".to_string(), true);
        }
        "src/decapod/core/gatekeeper.rs" => {
            tests_to_run.insert("validate_termination".to_string(), true);
            tests_to_run.insert("validate_optional_artifact_gates".to_string(), true);
        }
        "src/decapod/core/workspace.rs" => {
            tests_to_run.insert("workspace_interlock".to_string(), true);
        }
        "src/decapod/core/workunit.rs" => {
            tests_to_run.insert("workunit_cli".to_string(), true);
            tests_to_run.insert("workunit_publish_gate".to_string(), true);
        }
        "src/decapod/core/obligation.rs" => {
            tests_to_run.insert("obligation".to_string(), true);
        }
        "src/decapod/core/docs.rs" => {
            tests_to_run.insert("context_capsule_cli".to_string(), true);
            tests_to_run.insert("context_capsule_rpc".to_string(), true);
            tests_to_run.insert("lcm_determinism".to_string(), true);
        }
        "src/decapod/core/context_capsule.rs" => {
            tests_to_run.insert("context_capsule_cli".to_string(), true);
            tests_to_run.insert("context_capsule_rpc".to_string(), true);
            tests_to_run.insert("context_capsule_schema".to_string(), true);
        }
        "src/decapod/core/rpc.rs" => {
            tests_to_run.insert("agent_rpc_suite".to_string(), true);
        }
        "src/decapod/core/migration.rs" => {
            tests_to_run.insert("core_tests".to_string(), true);
        }
        "src/decapod/lib.rs" => {
            tests_to_run.insert("entrypoint_correctness".to_string(), true);
            tests_to_run.insert("init_config_behavior".to_string(), true);
            tests_to_run.insert("init_validate_green_field".to_string(), true);
        }
        "src/decapod/cli.rs" => {
            tests_to_run.insert("cli_contract_enforcement".to_string(), true);
        }
        "src/decapod/plugins/selective_test.rs" => {
            tests_to_run.insert("cli_contract_enforcement".to_string(), true);
        }
        s if s.starts_with("src/decapod/plugins/") => {
            if let Some(rest) = s.strip_prefix("src/decapod/plugins/") {
                let plugin_name = rest.strip_suffix(".rs").unwrap_or(rest);
                let test_name = format!("plugins_{plugin_name}_tests");
                tests_to_run.insert(test_name, true);
            }
        }
        "Cargo.toml" | "AGENTS.md" | "CLAUDE.md" | "CODEX.md" | "GEMINI.md"
        | "constitution.json" => {
            tests_to_run.insert("entrypoint_correctness".to_string(), true);
            tests_to_run.insert("cli_contract_enforcement".to_string(), true);
        }
        s if s.ends_with(".sql") => {
            tests_to_run.insert("core_tests".to_string(), true);
        }
        s if s.starts_with("src/decapod/core/") && s.ends_with(".rs") => {
            if let Some(rest) = s.strip_prefix("src/decapod/core/") {
                let module = rest.strip_suffix(".rs").unwrap_or(rest);
                match module {
                    "todo" => {
                        tests_to_run.insert("todo_enforcement".to_string(), true);
                        tests_to_run.insert("todo_rebuild_compat".to_string(), true);
                    }
                    "validate" => {
                        tests_to_run.insert("validate_termination".to_string(), true);
                        tests_to_run.insert("validate_optional_artifact_gates".to_string(), true);
                    }
                    "gatekeeper" => {
                        tests_to_run.insert("validate_termination".to_string(), true);
                    }
                    "workspace" => {
                        tests_to_run.insert("workspace_interlock".to_string(), true);
                    }
                    "workunit" => {
                        tests_to_run.insert("workunit_cli".to_string(), true);
                        tests_to_run.insert("workunit_publish_gate".to_string(), true);
                    }
                    "obligation" => {
                        tests_to_run.insert("obligation".to_string(), true);
                    }
                    "docs" => {
                        tests_to_run.insert("context_capsule_cli".to_string(), true);
                        tests_to_run.insert("lcm_determinism".to_string(), true);
                    }
                    "capsule" => {
                        tests_to_run.insert("context_capsule_cli".to_string(), true);
                        tests_to_run.insert("context_capsule_rpc".to_string(), true);
                    }
                    "rpc" => {
                        tests_to_run.insert("agent_rpc_suite".to_string(), true);
                    }
                    "migration" => {
                        tests_to_run.insert("core_tests".to_string(), true);
                    }
                    "schema" => {
                        tests_to_run.insert("context_capsule_schema".to_string(), true);
                    }
                    "causal_graph" | "causal_attribution" | "evidence_query"
                    | "cloud_observation" => {
                        tests_to_run.insert("causal_graph_inquisition_2446_2447".to_string(), true);
                    }
                    _ => {
                        tests_to_run.insert("entrypoint_correctness".to_string(), true);
                    }
                }
            }
        }
        s if s.starts_with("src/decapod/core/inquisition/") => {
            tests_to_run.insert("causal_graph_inquisition_2446_2447".to_string(), true);
        }
        s if s.starts_with("src/decapod/core/observability_projections/") => {
            tests_to_run.insert("observability_projections".to_string(), true);
            tests_to_run.insert("causal_graph_inquisition_2446_2447".to_string(), true);
        }
        s if s.starts_with("tests/") && s.ends_with(".rs") => {
            if let Some(rest) = s.strip_prefix("tests/") {
                let test_name = rest.strip_suffix(".rs").unwrap_or(rest);
                tests_to_run.insert(test_name.to_string(), true);
            }
        }
        _ => {}
    }
}

/// Deterministic read-only helper mapping a repository-relative source path to
/// known proof-gate integration test targets (consumed by `inquisition.impact`).
/// Returns an empty list for unmapped paths rather than fabricating test coverage.
pub fn map_path_to_selective_tests(file: &str) -> Vec<String> {
    if is_ignored_path(file) {
        return Vec::new();
    }
    let mut map = HashMap::new();
    add_tests_for_file(file, &mut map);
    let mut out: Vec<String> = map.into_keys().collect();
    out.sort();
    out
}

fn run_cargo_test(test: &str, threads: &str) -> bool {
    println!(">>> Running: {test}");
    let status = Command::new("cargo")
        .args([
            "test",
            "--all-features",
            "--test",
            test,
            "--",
            "--test-threads",
            threads,
        ])
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("✓ {test} passed");
            true
        }
        _ => {
            println!("✗ {test} FAILED");
            false
        }
    }
}

fn run_reflex_mode(changed_files: &[String]) -> bool {
    let mut failed = false;

    for file in changed_files {
        match file.as_str() {
            "src/decapod/core/todo.rs" => {
                println!("Testing: todo module");
                if !run_cargo_test("todo_enforcement", "2") {
                    failed = true;
                }
            }
            "src/decapod/core/validate.rs" => {
                println!("Testing: validate module");
                if !run_cargo_test("validate_termination", "2") {
                    failed = true;
                }
                if !run_cargo_test("validate_optional_artifact_gates", "2") {
                    failed = true;
                }
            }
            "src/decapod/plugins/selective_test.rs" => {
                println!("Testing: selective-test CLI contracts");
                if !run_cargo_test("cli_contract_enforcement", "2") {
                    failed = true;
                }
            }
            s if s.starts_with("src/decapod/plugins/") => {
                if let Some(rest) = s.strip_prefix("src/decapod/plugins/") {
                    let plugin_name = rest.strip_suffix(".rs").unwrap_or(rest);
                    println!("Testing: plugin {plugin_name}");
                    let test_name = format!("plugins_{plugin_name}_tests");
                    if !run_cargo_test(&test_name, "2") {
                        failed = true;
                    }
                }
            }
            "src/decapod/cli.rs" | "src/decapod/lib.rs" => {
                println!("Testing: CLI contracts");
                if !run_cargo_test("cli_contract_enforcement", "2") {
                    failed = true;
                }
                if !run_cargo_test("entrypoint_correctness", "2") {
                    failed = true;
                }
            }
            _ => {}
        }
    }

    failed
}

fn all_tests() -> Vec<&'static str> {
    vec![
        "todo_enforcement",
        "validate_termination",
        "workspace_interlock",
        "workunit_cli",
        "context_capsule_cli",
        "agent_rpc_suite",
        "entrypoint_correctness",
        "cli_contract_enforcement",
        "init_config_behavior",
        "init_validate_green_field",
        "plugins_todo_tests",
        "plugins_policy_tests",
        "plugins_health_tests",
        "plugins_aptitude_tests",
        "plugins_internalize_tests",
        "plugins_federation_tests",
        "plugins_decide_tests",
        "plugins_obligation_tests",
    ]
}

pub fn run_selective_test_cli(args: SelectiveTestCli) -> Result<(), DecapodError> {
    let changed_files: Vec<String> = if args.reflex {
        get_changed_files()
    } else if args.all {
        println!("Mode: all tests");
        for test in all_tests() {
            print!("{test} ");
        }
        println!();
        vec!["--all".to_string()]
    } else if let Some(ref files_arg) = args.files {
        get_changed_files_from_arg(files_arg)
    } else {
        get_changed_files()
    };

    if changed_files.is_empty()
        || (changed_files.len() == 1 && changed_files[0] == "--all") && !args.all
    {
        println!("No changed files detected. Use --all to run all tests.");
    }

    println!("Changed files: {changed_files:?}");

    if args.reflex {
        let failed = run_reflex_mode(&changed_files);
        if failed {
            return Err(DecapodError::ValidationError(
                "Some reflex-selective tests failed".to_string(),
            ));
        } else {
            println!("✓ All affected tests passed");
        }
        return Ok(());
    }

    let mut tests_to_run: HashMap<String, bool> = HashMap::new();

    if changed_files.first().map(|s| s.as_str()) == Some("--all") {
        for test in all_tests() {
            tests_to_run.insert(test.to_string(), true);
        }
    } else {
        for file in &changed_files {
            if is_ignored_path(file) {
                continue;
            }
            add_tests_for_file(file, &mut tests_to_run);
        }
    }

    if tests_to_run.is_empty() {
        println!("(none determined - defaulting to entrypoint_correctness)");
        tests_to_run.insert("entrypoint_correctness".to_string(), true);
    }

    println!("\n=== Tests to run ===");
    let mut targets: Vec<String> = tests_to_run.keys().cloned().collect();
    targets.sort();
    println!("Target: {}", targets.join(" "));

    println!("\n=== Running selective tests ===");

    let mut failed = false;
    for test in &targets {
        if !run_cargo_test(test, "4") {
            failed = true;
        }
    }

    if failed {
        Err(DecapodError::ValidationError(
            "Some selective tests failed".to_string(),
        ))
    } else {
        println!("\n=== All selective tests passed ===");
        Ok(())
    }
}
#[cfg(test)]
#[path = "../../../tests/unit/plugins/selective_test_tests.rs"]
mod tests;
