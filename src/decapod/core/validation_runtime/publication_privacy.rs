use super::{CONFIG, Options, RuntimeBudget, git, invalid};
use crate::core::{
    detector_qualification::{
        CandidateBinding, ControlRunResult, DetectorEvaluationInput, DetectorEvidenceRecord,
        DetectorExecutionOutcome, QualificationControlReceipt, QualificationKey, ScopeAccounting,
        default_cache_path, qualify_or_reuse, sha256_prefixed,
    },
    fs_permissions,
    readiness_evidence::MaterialIdentity,
    store,
};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::path::Path;

pub const PUBLICATION_PRIVACY_DETECTOR_ID: &str = "validation.publication_privacy";
pub const PUBLICATION_PRIVACY_DETECTOR_VERSION: &str = "1.1.0";
const POLICY_FILE: &str = ".decapod/data/publication-deny.txt";
const MAX_POLICY_BYTES: usize = 16 * 1024;
const MAX_RULES: usize = 128;
const MAX_RULE_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleSource {
    LocalPolicy,
    Config,
}

#[derive(Debug, Clone)]
struct Rule {
    source: RuleSource,
    line: usize,
    literal: String,
}

#[derive(Deserialize, Default)]
struct PartialPrivacyConfig {
    #[serde(default)]
    governance: PartialGovernancePrivacy,
}

#[derive(Deserialize, Default)]
struct PartialGovernancePrivacy {
    #[serde(default)]
    publication_deny_identifiers: Vec<String>,
}

fn ruleset_digest(rules: &[Rule]) -> String {
    let mut payload = format!(
        "detector={PUBLICATION_PRIVACY_DETECTOR_ID}\nversion={PUBLICATION_PRIVACY_DETECTOR_VERSION}\ncount={}\n",
        rules.len()
    );
    for rule in rules {
        let source = match rule.source {
            RuleSource::LocalPolicy => "local_policy",
            RuleSource::Config => "config",
        };
        let literal_hash = sha256_prefixed(rule.literal.as_bytes());
        payload.push_str(&format!("{source}:{}:{literal_hash}\n", rule.line));
    }
    sha256_prefixed(payload.as_bytes())
}

fn coverage_mode_digest(rules: &[Rule]) -> String {
    let has_local = rules.iter().any(|r| r.source == RuleSource::LocalPolicy);
    let has_config = rules.iter().any(|r| r.source == RuleSource::Config);
    sha256_prefixed(
        format!("commit_messages=true;per_commit_patch=true;cumulative_diff=true;local={has_local};config={has_config}")
            .as_bytes(),
    )
}

fn qualify_detector(
    rules: &[Rule],
    cache_path: Option<&Path>,
) -> Result<QualificationControlReceipt, String> {
    let r_digest = ruleset_digest(rules);
    let c_digest = coverage_mode_digest(rules);
    let key = QualificationKey::new(
        PUBLICATION_PRIVACY_DETECTOR_ID,
        PUBLICATION_PRIVACY_DETECTOR_VERSION,
        r_digest.clone(),
        c_digest,
    );
    qualify_or_reuse(cache_path, &key, || {
        // Runtime-generated synthetic identifier never derived from any real
        // user rule literal, exercising the exact check_patch/check_match path.
        let synthetic_marker = format!(
            "decapod-synth-privacy-control-{}",
            r_digest
                .strip_prefix("sha256:")
                .unwrap_or(&r_digest)
                .chars()
                .take(12)
                .collect::<String>()
        );
        let control_rules = [Rule {
            source: RuleSource::Config,
            line: 1,
            literal: synthetic_marker.clone(),
        }];

        let bad_patch = format!(
            "diff --git a/src/control.rs b/src/control.rs\n@@ -0,0 +1 @@\n+const CTRL: &str = \"{synthetic_marker}\";\n"
        );
        let bad_result = check_patch_with_accounting(&control_rules, bad_patch.as_bytes());
        let positive_detected = match bad_result {
            Err(err) => {
                let text = err.to_string();
                text.contains("PUBLICATION_PRIVATE_IDENTIFIER") && !text.contains(&synthetic_marker)
            }
            Ok(_) => false,
        };

        let config_self_def = format!(
            "diff --git a/.decapod/config.toml b/.decapod/config.toml\n@@ -0,0 +1 @@\n+publication_deny_identifiers = [\"{synthetic_marker}\"]\n"
        );
        let config_excluded_ok =
            check_patch_with_accounting(&control_rules, config_self_def.as_bytes()).is_ok();

        let clean_patch = "diff --git a/src/clean.rs b/src/clean.rs\n@@ -0,0 +1 @@\n+pub fn ok() -> bool { true }\n";
        let clean_ok = match check_patch_with_accounting(&control_rules, clean_patch.as_bytes()) {
            Ok(stats) => stats.inspected_lines > 0 && config_excluded_ok,
            Err(_) => false,
        };

        Ok(ControlRunResult {
            positive_control_detected: positive_detected,
            clean_control_clean: clean_ok,
            positive_control_observed_units: 1,
            clean_control_observed_units: 1,
            control_summary: format!(
                "positive_detected_redacted={positive_detected}, clean_passed={clean_ok}"
            ),
        })
    })
}

pub(super) fn check(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    identity: &MaterialIdentity,
) -> (Option<DetectorEvidenceRecord>, io::Result<()>) {
    let binding = CandidateBinding::from_material_identity(identity);
    let policy_path = store::find_governance_root(&options.root).join(POLICY_FILE);
    let mut rules = match read_local_rules(&policy_path) {
        Ok(rules) => rules,
        Err(err) => return (None, Err(err)),
    };
    match read_config_rules(options, budget, identity) {
        Ok(config_rules) => rules.extend(config_rules),
        Err(err) => return (None, Err(err)),
    }
    let r_digest = ruleset_digest(&rules);
    let c_digest = coverage_mode_digest(&rules);
    let range = format!(
        "{}..{}",
        identity.accepted_base_revision, identity.head_revision
    );

    if rules.is_empty() {
        let mut scope = ScopeAccounting::new(format!("git_range:{range}"), 0);
        scope.genuinely_empty_subject = true;
        scope.empty_subject_reason = Some(
            "no governance.publication_deny_identifiers or local publication-deny.txt rules configured"
                .to_string(),
        );
        let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
            detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
            ruleset_digest: r_digest,
            coverage_mode_digest: c_digest,
            required: true,
            safety_critical: true,
            candidate_binding: binding,
            qualification: None,
            scope,
            raw_outcome: DetectorExecutionOutcome::NotApplicable {
                reason: "no publication privacy deny rules configured".to_string(),
            },
        });
        return (Some(record), Ok(()));
    }

    let cache_path = default_cache_path(&options.root);
    let qualification = match qualify_detector(&rules, Some(&cache_path)) {
        Ok(receipt) => receipt,
        Err(err) => {
            let mut scope = ScopeAccounting::new(format!("git_range:{range}"), 0);
            scope.push_unknown(
                range.clone(),
                "qualification_error",
                format!("publication privacy control qualification failed: {err}"),
            );
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: None,
                scope,
                raw_outcome: DetectorExecutionOutcome::QualificationFailed {
                    reason: err.clone(),
                },
            });
            return (
                Some(record),
                Err(invalid(format!(
                    "DETECTOR_QUALIFICATION_FAILED: publication privacy detector failed controls: {err}"
                ))),
            );
        }
    };

    if let Err(err) = budget.remaining() {
        let mut scope = ScopeAccounting::new(format!("git_range:{range}"), 0);
        scope.push_unchecked(
            range.clone(),
            "interrupted_budget",
            "validation budget expired or cancelled before publication privacy scan",
        );
        let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
            detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
            ruleset_digest: r_digest,
            coverage_mode_digest: c_digest,
            required: true,
            safety_critical: true,
            candidate_binding: binding,
            qualification: Some(qualification),
            scope,
            raw_outcome: DetectorExecutionOutcome::Interrupted {
                reason: err.to_string(),
            },
        });
        return (Some(record), Err(err));
    }

    let commit_count = match git(options, budget, &["rev-list", "--count", &range]) {
        Ok(bytes) => String::from_utf8_lossy(&bytes)
            .trim()
            .parse::<usize>()
            .unwrap_or(0),
        Err(err) => {
            let mut scope = ScopeAccounting::new(format!("git_range:{range}"), 0);
            scope.push_unchecked(
                range.clone(),
                "git_enumeration_failed",
                format!("could not enumerate commits in range: {err}"),
            );
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::Interrupted {
                    reason: format!("git commit enumeration failed: {err}"),
                },
            });
            return (Some(record), Err(err));
        }
    };

    let mut scope = ScopeAccounting::new(format!("git_range:{range}"), commit_count);
    if commit_count == 0 {
        scope.genuinely_empty_subject = true;
        scope.empty_subject_reason =
            Some("candidate revision has zero authored commits beyond accepted base".to_string());
    }

    let history = match git(
        options,
        budget,
        &[
            "log",
            "--no-notes",
            "--no-show-signature",
            "--format=%B",
            &range,
            "--",
        ],
    ) {
        Ok(bytes) => bytes,
        Err(err) => {
            scope.push_unchecked(
                "commit_messages",
                "interrupted_git_log",
                format!("git log failed: {err}"),
            );
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::Interrupted {
                    reason: format!("git log interrupted: {err}"),
                },
            });
            return (Some(record), Err(err));
        }
    };
    if !history.is_empty() {
        scope.observed_unit_count += commit_count.max(1);
        scope.observed_bytes += history.len() as u64;
    }
    if let Err(err) = check_match(&rules, &history, false) {
        let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
            detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
            detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
            ruleset_digest: r_digest,
            coverage_mode_digest: c_digest,
            required: true,
            safety_critical: true,
            candidate_binding: binding,
            qualification: Some(qualification),
            scope,
            raw_outcome: DetectorExecutionOutcome::ViolationDetected {
                finding_count: 1,
                summary: err.to_string(),
            },
        });
        return (Some(record), Err(err));
    }

    let patch_flags = [
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--ignore-submodules=none",
        "--text",
        "--unified=0",
    ];
    let mut arguments = vec![
        "-c",
        "core.quotePath=false",
        "log",
        "--no-notes",
        "--no-show-signature",
        "--format=",
        "--no-merges",
        "--patch",
    ];
    arguments.extend(patch_flags);
    arguments.extend([&range, "--"]);
    let history_patch = match git(options, budget, &arguments) {
        Ok(bytes) => bytes,
        Err(err) => {
            scope.push_unchecked(
                "commit_patches",
                "interrupted_git_patch",
                format!("git log --patch failed: {err}"),
            );
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::Interrupted {
                    reason: format!("git patch scan interrupted: {err}"),
                },
            });
            return (Some(record), Err(err));
        }
    };
    match check_patch_with_accounting(&rules, &history_patch) {
        Ok(stats) => {
            scope.observed_unit_count += stats.inspected_files;
            scope.observed_bytes += history_patch.len() as u64;
            if stats.excluded_config_self_defs > 0 {
                scope.push_excluded(
                    CONFIG,
                    "config_self_definition_excluded",
                    format!(
                        "excluded {} config.toml self-definition line(s) for config-sourced deny rules",
                        stats.excluded_config_self_defs
                    ),
                );
            }
            if stats.excluded_deleted_headers > 0 {
                scope.push_excluded(
                    "deleted_files",
                    "deleted_file_diff_excluded",
                    format!(
                        "excluded {} deleted-file path header(s) from leak check",
                        stats.excluded_deleted_headers
                    ),
                );
            }
        }
        Err(err) => {
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::ViolationDetected {
                    finding_count: 1,
                    summary: err.to_string(),
                },
            });
            return (Some(record), Err(err));
        }
    }

    // The cumulative patch includes merge conflict resolutions that are absent
    // from the non-merge history scan.
    let cumulative = format!(
        "{}...{}",
        identity.accepted_base_revision, identity.head_revision
    );
    let mut arguments = vec!["-c", "core.quotePath=false", "diff"];
    arguments.extend(patch_flags);
    arguments.extend([&cumulative, "--"]);
    let cumulative_patch = match git(options, budget, &arguments) {
        Ok(bytes) => bytes,
        Err(err) => {
            scope.push_unchecked(
                "cumulative_diff",
                "interrupted_git_diff",
                format!("git diff failed: {err}"),
            );
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::Interrupted {
                    reason: format!("git cumulative diff scan interrupted: {err}"),
                },
            });
            return (Some(record), Err(err));
        }
    };
    match check_patch_with_accounting(&rules, &cumulative_patch) {
        Ok(stats) => {
            scope.observed_unit_count += stats.inspected_files;
            scope.observed_bytes += cumulative_patch.len() as u64;
        }
        Err(err) => {
            let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
                detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
                detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
                ruleset_digest: r_digest,
                coverage_mode_digest: c_digest,
                required: true,
                safety_critical: true,
                candidate_binding: binding,
                qualification: Some(qualification),
                scope,
                raw_outcome: DetectorExecutionOutcome::ViolationDetected {
                    finding_count: 1,
                    summary: err.to_string(),
                },
            });
            return (Some(record), Err(err));
        }
    }

    let record = DetectorEvidenceRecord::evaluate(DetectorEvaluationInput {
        detector_id: PUBLICATION_PRIVACY_DETECTOR_ID.to_string(),
        detector_version: PUBLICATION_PRIVACY_DETECTOR_VERSION.to_string(),
        ruleset_digest: r_digest,
        coverage_mode_digest: c_digest,
        required: true,
        safety_critical: true,
        candidate_binding: binding,
        qualification: Some(qualification),
        scope,
        raw_outcome: DetectorExecutionOutcome::Clean,
    });
    if !record.permits_clean_readiness {
        let detail =
            record.blockers.first().cloned().unwrap_or_else(|| {
                "DETECTOR_READINESS_BLOCKED: publication privacy incomplete".into()
            });
        return (Some(record), Err(invalid(detail)));
    }
    (Some(record), Ok(()))
}

fn read_local_rules(path: &Path) -> io::Result<Vec<Rule>> {
    if let Err(error) = path.symlink_metadata() {
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(Vec::new());
        }
        return Err(error);
    }
    let input = fs_permissions::open_private_file(path, OpenOptions::new().read(true))?;
    let mut text = String::new();
    input
        .take(MAX_POLICY_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_POLICY_BYTES {
        return Err(invalid(
            "PUBLICATION_PRIVACY_POLICY_INVALID: local deny list exceeds its size limit",
        ));
    }

    let mut rules = Vec::new();
    for (line_number, literal) in text.lines().enumerate() {
        if literal.is_empty() {
            continue;
        }
        if rules.len() == MAX_RULES || literal.len() > MAX_RULE_BYTES || literal.contains('\0') {
            return Err(invalid(
                "PUBLICATION_PRIVACY_POLICY_INVALID: local deny list exceeds its rule limits",
            ));
        }
        rules.push(Rule {
            source: RuleSource::LocalPolicy,
            line: line_number + 1,
            literal: literal.to_owned(),
        });
    }
    Ok(rules)
}

fn parse_config_rules(bytes: &[u8]) -> io::Result<Vec<String>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| invalid("PUBLICATION_PRIVACY_POLICY_INVALID: config.toml is not UTF-8"))?;
    let parsed: PartialPrivacyConfig = toml::from_str(text).map_err(|_| {
        invalid("PUBLICATION_PRIVACY_POLICY_INVALID: could not parse governance.publication_deny_identifiers")
    })?;
    Ok(parsed.governance.publication_deny_identifiers)
}

fn read_config_rules(
    options: &Options,
    budget: &RuntimeBudget<'_>,
    identity: &MaterialIdentity,
) -> io::Result<Vec<Rule>> {
    let mut combined = BTreeSet::new();
    // Always enforce accepted-target config rules so a candidate cannot weaken them.
    let accepted_entries = git(
        options,
        budget,
        &[
            "ls-tree",
            "-z",
            &identity.accepted_base_revision,
            "--",
            CONFIG,
        ],
    )?;
    if !accepted_entries.is_empty() {
        let accepted_bytes = git(
            options,
            budget,
            &[
                "show",
                &format!("{}:{CONFIG}", identity.accepted_base_revision),
            ],
        )?;
        for item in parse_config_rules(&accepted_bytes)? {
            combined.insert(item);
        }
    }
    // Also honor newly added candidate config rules.
    let candidate_path = options.root.join(CONFIG);
    if let Ok(candidate_bytes) = std::fs::read(&candidate_path) {
        for item in parse_config_rules(&candidate_bytes)? {
            combined.insert(item);
        }
    }
    let mut rules = Vec::new();
    for (index, literal) in combined.into_iter().enumerate() {
        if literal.is_empty() {
            continue;
        }
        if rules.len() == MAX_RULES || literal.len() > MAX_RULE_BYTES || literal.contains('\0') {
            return Err(invalid(
                "PUBLICATION_PRIVACY_POLICY_INVALID: governance.publication_deny_identifiers exceeds its rule limits",
            ));
        }
        rules.push(Rule {
            source: RuleSource::Config,
            line: index + 1,
            literal,
        });
    }
    Ok(rules)
}

#[derive(Debug, Default, Clone, Copy)]
struct PatchScanStats {
    inspected_files: usize,
    inspected_lines: usize,
    excluded_config_self_defs: usize,
    excluded_deleted_headers: usize,
}

#[cfg(test)]
fn check_patch(rules: &[Rule], patch: &[u8]) -> io::Result<()> {
    check_patch_with_accounting(rules, patch).map(|_| ())
}

fn check_patch_with_accounting(rules: &[Rule], patch: &[u8]) -> io::Result<PatchScanStats> {
    let mut lines = patch.split(|byte| *byte == b'\n').peekable();
    let mut in_config_file = false;
    let mut stats = PatchScanStats::default();
    while let Some(line) = lines.next() {
        if line.starts_with(b"diff --git ") {
            in_config_file = line == b"diff --git a/.decapod/config.toml b/.decapod/config.toml";
            if lines
                .peek()
                .is_some_and(|next| next.starts_with(b"deleted file mode "))
            {
                stats.excluded_deleted_headers += 1;
            } else {
                stats.inspected_files += 1;
            }
        }
        let path_is_retained = line.starts_with(b"diff --git ")
            && !lines
                .peek()
                .is_some_and(|next| next.starts_with(b"deleted file mode "));
        if line.starts_with(b"+") || path_is_retained {
            if in_config_file && rules.iter().any(|r| r.source == RuleSource::Config) {
                stats.excluded_config_self_defs += 1;
            }
            stats.inspected_lines += 1;
            check_match(rules, line, in_config_file)?;
        }
    }
    Ok(stats)
}

fn check_match(rules: &[Rule], bytes: &[u8], in_config_file: bool) -> io::Result<()> {
    let text = String::from_utf8_lossy(bytes);
    if let Some(rule) = rules.iter().find(|rule| {
        !(in_config_file && rule.source == RuleSource::Config) && text.contains(&rule.literal)
    }) {
        let origin = match rule.source {
            RuleSource::LocalPolicy => format!("local deny rule on line {}", rule.line),
            RuleSource::Config => format!(
                "governance.publication_deny_identifiers rule #{}",
                rule.line
            ),
        };
        return Err(invalid(format!(
            "PUBLICATION_PRIVATE_IDENTIFIER: authored Git material matched {origin}. Inspect the privacy policy and remove the match from the authored history before publication."
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/core/publication_privacy_tests.rs"]
mod tests;
