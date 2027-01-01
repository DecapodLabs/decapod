//! Doctor: Read-only preflight health checks.
//!
//! Performs non-destructive diagnostic checks on the Decapod workspace:
//! - Git status and configuration
//! - Required files and directories
//! - Database presence and accessibility
//! - Configuration validation
//! - Version and toolchain checks

use crate::core::error::DecapodError;
use crate::core::migration;
use crate::core::store::Store;
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::path::Path;

#[derive(Parser, Debug)]
pub struct DoctorCli {
    #[clap(subcommand)]
    pub command: DoctorCommand,
}

#[derive(Subcommand, Debug)]
pub enum DoctorCommand {
    /// Run all preflight checks
    Check {
        /// Output format: 'text' or 'json'
        #[clap(long, default_value = "text")]
        format: String,
    },
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub checks: Vec<CheckResult>,
    pub passed: usize,
    pub failed: usize,
    pub warnings: usize,
}

#[derive(Debug, Serialize)]
pub struct CheckResult {
    pub name: String,
    pub status: CheckStatus,
    pub message: String,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Pass,
    Fail,
    Warn,
}

pub fn run_doctor_cli(
    store: &Store,
    project_root: &Path,
    cli: DoctorCli,
) -> Result<(), DecapodError> {
    match cli.command {
        DoctorCommand::Check { format } => {
            let report = run_preflight_checks(store, project_root)?;

            if format == "json" {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report)
                        .map_err(|e| DecapodError::ValidationError(e.to_string()))?
                );
            } else {
                println!("Decapod Doctor — Preflight Checks\n");
                for check in &report.checks {
                    let icon = match check.status {
                        CheckStatus::Pass => "PASS",
                        CheckStatus::Fail => "FAIL",
                        CheckStatus::Warn => "WARN",
                    };
                    println!("  [{}] {}: {}", icon, check.name, check.message);
                }
                println!(
                    "\nSummary: {} passed, {} failed, {} warnings",
                    report.passed, report.failed, report.warnings
                );
            }

            if report.failed > 0 {
                return Err(DecapodError::ValidationError(format!(
                    "Doctor: {} check(s) failed",
                    report.failed
                )));
            }
        }
    }
    Ok(())
}

fn run_preflight_checks(store: &Store, project_root: &Path) -> Result<DoctorReport, DecapodError> {
    let governance_root = crate::core::store::find_governance_root(project_root);
    let decapod_root = store
        .root
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| governance_root.join(".decapod"));
    let mut checks = Vec::new();

    // 1. Git status
    checks.push(check_git_status(project_root));

    // 2. Required files
    checks.extend(check_required_files(project_root));

    // 3. .decapod directory
    checks.push(check_decapod_dir_for_store(project_root, &store.root));

    // 4. Database files
    checks.extend(check_databases(&store.root));

    // 5. Migrations (read-only)
    checks.push(check_migrations(
        project_root,
        &governance_root,
        &decapod_root,
    ));

    // 6. Version check
    checks.push(check_version());

    // 7. Rust toolchain
    checks.push(check_rust_toolchain(project_root));

    // 8. Config validation
    checks.push(check_config(project_root));

    // 9. Open file descriptor limits (RLIMIT_NOFILE)
    checks.push(check_nofile_limit());

    let passed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Pass)
        .count();
    let failed = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Fail)
        .count();
    let warnings = checks
        .iter()
        .filter(|c| c.status == CheckStatus::Warn)
        .count();

    Ok(DoctorReport {
        checks,
        passed,
        failed,
        warnings,
    })
}

fn check_git_status(project_root: &Path) -> CheckResult {
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(project_root)
        .output();

    match output {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            let changed_files = stdout.lines().count();
            if changed_files == 0 {
                CheckResult {
                    name: "Git Status".to_string(),
                    status: CheckStatus::Pass,
                    message: "Working tree clean".to_string(),
                }
            } else {
                CheckResult {
                    name: "Git Status".to_string(),
                    status: CheckStatus::Warn,
                    message: format!("{changed_files} uncommitted change(s)"),
                }
            }
        }
        Ok(o) => CheckResult {
            name: "Git Status".to_string(),
            status: CheckStatus::Fail,
            message: format!(
                "git status failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
        },
        Err(e) => CheckResult {
            name: "Git Status".to_string(),
            status: CheckStatus::Fail,
            message: format!("git not available: {e}"),
        },
    }
}

fn check_required_files(project_root: &Path) -> Vec<CheckResult> {
    let required = [
        ("AGENTS.md", true),
        ("CLAUDE.md", true),
        ("Cargo.toml", false), // Only required for Rust projects
    ];

    required
        .iter()
        .map(|(file, is_required)| {
            let path = project_root.join(file);
            if path.is_file() {
                CheckResult {
                    name: format!("File: {file}"),
                    status: CheckStatus::Pass,
                    message: "Present".to_string(),
                }
            } else if *is_required {
                CheckResult {
                    name: format!("File: {file}"),
                    status: CheckStatus::Fail,
                    message: "Missing (required)".to_string(),
                }
            } else {
                CheckResult {
                    name: format!("File: {file}"),
                    status: CheckStatus::Warn,
                    message: "Missing (optional)".to_string(),
                }
            }
        })
        .collect()
}

#[cfg_attr(not(test), allow(dead_code))]
fn check_decapod_dir(project_root: &Path) -> CheckResult {
    check_decapod_dir_for_store(project_root, &project_root.join(".decapod").join("data"))
}

fn check_decapod_dir_for_store(project_root: &Path, store_root: &Path) -> CheckResult {
    let decapod_dir = project_root.join(".decapod");
    if decapod_dir.is_dir() {
        if store_root.is_dir() {
            let local_data = decapod_dir.join("data");
            let message = if store_root == local_data {
                ".decapod/data directory present".to_string()
            } else {
                format!("{} directory present", store_root.display())
            };
            CheckResult {
                name: ".decapod".to_string(),
                status: CheckStatus::Pass,
                message,
            }
        } else if crate::core::state_runtime::is_state_project(project_root) {
            CheckResult {
                name: ".decapod".to_string(),
                status: CheckStatus::Pass,
                message: "Local sidecar mode active (.decapod/data absent; state stored in sibling <project>.decapod)"
                    .to_string(),
            }
        } else {
            CheckResult {
                name: ".decapod".to_string(),
                status: CheckStatus::Warn,
                message: format!(
                    ".decapod exists; {} not yet initialized (run an initializing command)",
                    store_root.display()
                ),
            }
        }
    } else {
        CheckResult {
            name: ".decapod".to_string(),
            status: CheckStatus::Fail,
            message: "Not initialized (run `decapod init`)".to_string(),
        }
    }
}

fn check_migrations(
    workspace_root: &Path,
    governance_root: &Path,
    decapod_root: &Path,
) -> CheckResult {
    if !decapod_root.is_dir() {
        return CheckResult {
            name: "Migrations".to_string(),
            status: CheckStatus::Warn,
            message: format!(
                "No .decapod directory at {}; run `decapod init` first",
                decapod_root.display()
            ),
        };
    }

    match migration::inspect_migration_state_at(workspace_root, governance_root, decapod_root) {
        Ok(report) if report.has_blocking_or_corrupt_artifact() => {
            let headline = report
                .instructions
                .first()
                .map(String::as_str)
                .unwrap_or("Corrupt or unreadable migration artifact");
            CheckResult {
                name: "Migrations".to_string(),
                status: CheckStatus::Fail,
                message: format!(
                    "{headline} (decapod_root: {}; reasons: {}; run `decapod system migrations --format json`)",
                    report.decapod_root,
                    report.reason_codes.join(", "),
                ),
            }
        }
        Ok(report) if report.action_required => CheckResult {
            name: "Migrations".to_string(),
            status: CheckStatus::Warn,
            message: format!(
                "Action required at {} ({} pending migration(s), reasons: {}); run `decapod system migrations --format json`",
                report.decapod_root,
                report.pending_migrations.len(),
                report.reason_codes.join(", "),
            ),
        },
        Ok(report) => CheckResult {
            name: "Migrations".to_string(),
            status: CheckStatus::Pass,
            message: format!(
                "Up to date at v{} ({} applied, 0 pending; decapod_root: {})",
                report.current_binary_version, report.applied.count, report.decapod_root,
            ),
        },
        Err(e) => CheckResult {
            name: "Migrations".to_string(),
            status: CheckStatus::Fail,
            message: format!("Migration inspection failed: {e}"),
        },
    }
}

fn check_databases(data_root: &Path) -> Vec<CheckResult> {
    use crate::core::witness_store::{WitnessDbHealthStatus, inspect_witness_db};

    if crate::core::state_runtime::is_state_store_root(data_root) {
        let witness_db = crate::core::state_runtime::witness_db_path_for_store(data_root);
        let integrity = inspect_witness_db(&witness_db);
        let check = match integrity.status {
            WitnessDbHealthStatus::Missing => CheckResult {
                name: "DB: local-sidecar".to_string(),
                status: CheckStatus::Pass,
                message: "Local sidecar mode active (no legacy decapod.db required; Plane 4 witnesses.db not yet initialized)".to_string(),
            },
            WitnessDbHealthStatus::Healthy => {
                let journal_mode = integrity.journal_mode.as_deref().unwrap_or("unknown");
                if journal_mode.eq_ignore_ascii_case("wal") {
                    CheckResult {
                        name: "DB: local-sidecar".to_string(),
                        status: CheckStatus::Warn,
                        message: format!(
                            "Plane 4 host witness store at {} uses legacy SQLite WAL mode (unsafe over virtiofs bind mounts); reopen or write to transition cleanly to DELETE mode",
                            witness_db.display()
                        ),
                    }
                } else {
                    CheckResult {
                        name: "DB: local-sidecar".to_string(),
                        status: CheckStatus::Pass,
                        message: format!(
                            "Local sidecar mode active (Plane 4 host witness store healthy at {}, journal_mode={}, witnesses={})",
                            witness_db.display(),
                            journal_mode,
                            integrity.witness_count.unwrap_or(0)
                        ),
                    }
                }
            }
            WitnessDbHealthStatus::Corrupt | WitnessDbHealthStatus::Unreadable => {
                let code = integrity
                    .reason_code
                    .as_deref()
                    .unwrap_or("WITNESS_DB_CORRUPT");
                let recover = integrity
                    .recovery_command
                    .as_deref()
                    .unwrap_or("decapod state witness recover");
                CheckResult {
                    name: "DB: local-sidecar".to_string(),
                    status: CheckStatus::Fail,
                    message: format!(
                        "CORRUPT Plane 4 host witness store at {} [{code}]: {} (run `{recover}`)",
                        witness_db.display(),
                        integrity.detail
                    ),
                }
            }
        };
        return vec![check];
    }
    let expected_dbs = [("decapod.db", true)];

    let mut checks: Vec<CheckResult> = expected_dbs
        .iter()
        .map(|(db_name, is_required)| {
            let db_path = data_root.join(db_name);
            if db_path.is_file() {
                // Try opening the DB to verify it's accessible
                match crate::db::db_connect_for_validate(&db_path.to_string_lossy()) {
                    Ok(_) => CheckResult {
                        name: format!("DB: {db_name}"),
                        status: CheckStatus::Pass,
                        message: "Present and accessible".to_string(),
                    },
                    Err(e) => CheckResult {
                        name: format!("DB: {db_name}"),
                        status: CheckStatus::Fail,
                        message: format!("Present but not accessible: {e}"),
                    },
                }
            } else if *is_required {
                CheckResult {
                    name: format!("DB: {db_name}"),
                    status: CheckStatus::Warn,
                    message: "Not found (will be created on first use)".to_string(),
                }
            } else {
                CheckResult {
                    name: format!("DB: {db_name}"),
                    status: CheckStatus::Pass,
                    message: "Not found (optional)".to_string(),
                }
            }
        })
        .collect();

    let legacy_witness_db = data_root.join(crate::core::witness_store::WITNESS_DB_NAME);
    if legacy_witness_db.exists() {
        let integrity = inspect_witness_db(&legacy_witness_db);
        if matches!(
            integrity.status,
            WitnessDbHealthStatus::Corrupt | WitnessDbHealthStatus::Unreadable
        ) {
            let code = integrity
                .reason_code
                .as_deref()
                .unwrap_or("WITNESS_DB_CORRUPT");
            let recover = integrity
                .recovery_command
                .as_deref()
                .unwrap_or("decapod state witness recover");
            checks.push(CheckResult {
                name: "DB: witnesses.db".to_string(),
                status: CheckStatus::Fail,
                message: format!(
                    "CORRUPT Plane 4 host witness store at {} [{code}]: {} (run `{recover}`)",
                    legacy_witness_db.display(),
                    integrity.detail
                ),
            });
        }
    }
    checks
}

fn check_version() -> CheckResult {
    CheckResult {
        name: "Version".to_string(),
        status: CheckStatus::Pass,
        message: format!("decapod v{}", migration::DECAPOD_VERSION),
    }
}

fn check_rust_toolchain(project_root: &Path) -> CheckResult {
    if !project_root.join("Cargo.toml").exists() {
        return CheckResult {
            name: "Rust Toolchain".to_string(),
            status: CheckStatus::Pass,
            message: "Not a Rust project (skipped)".to_string(),
        };
    }

    let output = std::process::Command::new("rustc")
        .arg("--version")
        .output();

    match output {
        Ok(o) if o.status.success() => {
            let version = String::from_utf8_lossy(&o.stdout).trim().to_string();
            CheckResult {
                name: "Rust Toolchain".to_string(),
                status: CheckStatus::Pass,
                message: version,
            }
        }
        _ => CheckResult {
            name: "Rust Toolchain".to_string(),
            status: CheckStatus::Fail,
            message: "rustc not available".to_string(),
        },
    }
}

fn check_config(project_root: &Path) -> CheckResult {
    let config_path = project_root.join(".decapod").join("config.toml");
    if config_path.is_file() {
        match std::fs::read_to_string(&config_path) {
            Ok(content) => match content.parse::<toml::Table>() {
                Ok(_) => CheckResult {
                    name: "Config".to_string(),
                    status: CheckStatus::Pass,
                    message: ".decapod/config.toml is valid TOML".to_string(),
                },
                Err(e) => CheckResult {
                    name: "Config".to_string(),
                    status: CheckStatus::Fail,
                    message: format!("Invalid TOML: {e}"),
                },
            },
            Err(e) => CheckResult {
                name: "Config".to_string(),
                status: CheckStatus::Fail,
                message: format!("Cannot read config: {e}"),
            },
        }
    } else {
        CheckResult {
            name: "Config".to_string(),
            status: CheckStatus::Pass,
            message: "No config file (using defaults)".to_string(),
        }
    }
}

fn check_nofile_limit() -> CheckResult {
    match crate::core::bounded_process::current_nofile_limits() {
        Ok(limits) => evaluate_nofile_limit(limits),
        Err(err) => CheckResult {
            name: "Open File Limit (RLIMIT_NOFILE)".to_string(),
            status: CheckStatus::Pass,
            message: format!("Skipped on this platform ({err})"),
        },
    }
}

fn evaluate_nofile_limit(limits: crate::core::bounded_process::NofileLimits) -> CheckResult {
    let hard_display = limits.hard_display();
    if limits.soft < crate::core::bounded_process::LOW_NOFILE_WARNING_THRESHOLD {
        CheckResult {
            name: "Open File Limit (RLIMIT_NOFILE)".to_string(),
            status: CheckStatus::Warn,
            message: format!(
                "Soft limit is {} (hard={}); below recommended {}. `decapod validate` and `project-check` raise child harness soft RLIMIT_NOFILE toward min(hard, {}); run `ulimit -n {}` before manual high-concurrency suites.",
                limits.soft,
                hard_display,
                crate::core::bounded_process::LOW_NOFILE_WARNING_THRESHOLD,
                crate::core::bounded_process::RECOMMENDED_NOFILE_CEILING,
                crate::core::bounded_process::RECOMMENDED_NOFILE_CEILING,
            ),
        }
    } else {
        CheckResult {
            name: "Open File Limit (RLIMIT_NOFILE)".to_string(),
            status: CheckStatus::Pass,
            message: format!("soft={} (hard={})", limits.soft, hard_display),
        }
    }
}
#[cfg(test)]
#[path = "../../../tests/unit/plugins/doctor_tests.rs"]
mod tests;
