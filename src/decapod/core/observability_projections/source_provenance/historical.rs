use super::*;
use crate::core::{governance_document as governance, validate::ValidationReceipt};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReceiptObservation {
    pub state: String,
    pub recorded_status: Option<String>,
    pub candidate: Option<String>,
    pub integrity: Option<bool>,
    pub run_matches: Option<bool>,
    /// Exact scope from the bound run. Legacy receipts carry no scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub outcome: Option<bool>,
}

fn receipt(raw: &Value, doc: Option<&governance::GovernanceDocument>) -> ReceiptObservation {
    let mut out = ReceiptObservation {
        state: "absent".into(),
        ..Default::default()
    };
    let Some(section) = raw.pointer("/sections/validation") else {
        return out;
    };
    out.state = "malformed".into();
    out.recorded_status = section["status"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "passed" | "pass" | "ok" | "failed" | "fail" | "verified" | "error"
            )
        })
        .map(String::from);
    if section.get("kind").is_none() && out.recorded_status.is_some() {
        out.state = "status_only".into();
        return out;
    }
    let Some(doc) = doc else { return out };
    let Ok(Some(value)) = governance::get_section(doc, "validation") else {
        out.state = "invalid_reference".into();
        return out;
    };
    let Ok(r) = serde_json::from_value::<ValidationReceipt>(value) else {
        return out;
    };
    if r.kind != "validation_receipt"
        || r.schema_version != "1.0.0"
        || !is_valid_full_commit_oid(&r.git_revision)
    {
        return out;
    }
    out.candidate = Some(r.git_revision.clone());
    let valid = r
        .with_recomputed_hash()
        .is_ok_and(|expected| expected.receipt_hash == r.receipt_hash);
    out.integrity = Some(valid);
    if !valid {
        out.state = "invalid_hash".into();
        return out;
    }
    if let Some(run) = r.trajectory_run_id.as_ref() {
        let trajectory = governance::get_section(doc, "trajectory")
            .ok()
            .flatten()
            .and_then(|v| {
                serde_json::from_value::<crate::core::trajectory::TrajectoryArtifact>(v).ok()
            });
        let bound = trajectory.filter(|t| {
            t.run_id == *run
                && r.trajectory_artifact_hash.as_ref() == Some(&t.artifact_hash)
                && t.computed_hash_hex().is_ok_and(|h| h == t.artifact_hash)
        });
        out.run_matches = Some(bound.is_some());
        if let Some(t) = bound
            && r.pass_count > 0
            && r.status == "ok"
            && r.fail_count == 0
            && crate::matches_project_check(&t, &r.validation_epoch.epoch_id)
        {
            out.scope = t.current_phase;
        }
    }
    if r.validate_integrity().is_ok() {
        out.outcome = Some(true);
        out.state = "passed".into()
    } else if matches!(r.status.as_str(), "failed" | "fail" | "error") && r.fail_count > 0 {
        out.outcome = Some(false);
        out.state = "failed".into()
    } else {
        out.state = "inconsistent".into()
    }
    out
}

#[derive(Default)]
pub(super) struct History {
    pub links: Vec<SourceProvenanceLink>,
    pub notes: Vec<String>,
    pub receipt: ReceiptObservation,
    pub present: bool,
    pub count: usize,
}

impl History {
    pub fn collect(
        &mut self,
        root: &Path,
        commit: &str,
        path: &str,
        depth: usize,
        body: Option<&str>,
        target: bool,
    ) {
        let spec = format!("{commit}:{GOVERNANCE_PATH}");
        let Some(bytes) = run_git_readonly(root, &["show", &spec]) else {
            self.notes
                .push(format!("Governance absent or inaccessible at {commit}"));
            return;
        };
        if target {
            self.present = true
        }
        let Ok(raw) = serde_json::from_slice::<Value>(&bytes) else {
            self.notes
                .push(format!("Invalid governance JSON at {commit}"));
            return;
        };
        if raw["schema_version"] != governance::SCHEMA_VERSION {
            self.notes
                .push(format!("Unsupported governance schema at {commit}"));
            return;
        }
        let doc = governance::parse(&bytes).ok();
        if target {
            // Keep typed-but-invalid receipt diagnostics separate from the trusted document.
            let decoded = serde_json::from_value(raw.clone()).ok();
            self.receipt = receipt(&raw, decoded.as_ref());
            if doc.is_none() {
                self.receipt.scope = None;
            }
            self.count = doc.as_ref().map_or(0, |d| d.checkpoints.len());
            if self.receipt.run_matches == Some(false)
                || self
                    .receipt
                    .candidate
                    .as_deref()
                    .is_some_and(|c| c != commit)
            {
                self.notes
                    .push("Receipt has a different run or evaluated revision".into());
            }
        }
        let trailers: Vec<String> =
            governance::parse_commit_checkpoint_trailers(body.unwrap_or_default())
                .into_iter()
                .map(|t| t.checkpoint_id)
                .collect();
        let mut link = |kind: &str,
                        id: &str,
                        bound: bool,
                        basis: &str,
                        roles: Option<ActorRoleAttribution>| {
            if id.is_empty()
                || id.len() > 160
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:.@".contains(&b))
            {
                return;
            }
            self.links.push(SourceProvenanceLink {
                link_id: format!("{kind}:{id}:{commit}"),
                link_class: if bound {
                    ProvenanceLinkClass::Explicit
                } else {
                    ProvenanceLinkClass::Candidate
                },
                relationship_kind: kind.into(),
                target_id: id.into(),
                basis: basis.into(),
                observation_scope: if bound {
                    "checkpoint_material"
                } else {
                    "historical_context"
                }
                .into(),
                granularity: if bound {
                    "file_level_only"
                } else {
                    "commit_level_only"
                }
                .into(),
                commit_sha: Some(commit.into()),
                commit_depth_from_target: depth,
                roles: roles.unwrap_or_default(),
                is_revert: false,
                summary: basis.into(),
            });
        };
        if target && let Some(candidate) = &self.receipt.candidate {
            link(
                "proof_evidence",
                candidate,
                false,
                "Receipt target recorded in the containing revision. See integrity and applicability.",
                None,
            );
        }
        let Some(doc) = doc else {
            self.notes.push(format!(
                "Invalid governance at {commit}. Legacy declarations are unverified."
            ));
            if let Some(cps) = raw["checkpoints"].as_array() {
                for cp in cps {
                    if let Some(id) = cp["id"].as_str()
                        && trailers.iter().any(|t| t == id)
                        && cp["proof_refs"]
                            .as_array()
                            .is_some_and(|refs| refs.iter().any(|p| p == path))
                    {
                        let role = |key: &str| {
                            raw["change"][key]
                                .as_str()
                                .map(|s| redact_provenance_text(root, s, 96).0)
                        };
                        link(
                            "checkpoint",
                            id,
                            false,
                            "Legacy trailer and path declaration without validated material",
                            Some(ActorRoleAttribution {
                                executor: role("agent_id"),
                                custody_holder: role("custody_holder"),
                                ..Default::default()
                            }),
                        );
                    }
                }
            }
            return;
        };
        let mut bound = false;
        if body.is_some()
            && (!trailers.is_empty()
                || doc
                    .checkpoints
                    .iter()
                    .any(|cp| cp.proof_refs.iter().any(|p| p == path)))
        {
            match governance::observed_edit_checkpoints(root, commit, &doc, path) {
                Ok(ids) => {
                    for id in ids {
                        link(
                            "checkpoint",
                            &id,
                            true,
                            "Fresh checkpoint binds the file and material digest",
                            None,
                        );
                        bound = true;
                    }
                }
                Err(_) => self
                    .notes
                    .push(format!("Unverified checkpoint material at {commit}")),
            }
        }
        if !target && !bound {
            return;
        }
        let trajectory = governance::get_section(&doc, "trajectory").ok().flatten();
        let mut run_bound = false;
        if let Some(t) = &trajectory {
            let intent = t["intent_id"].as_str();
            let resolved = intent.is_none_or(|id| doc.intents.contains_key(id));
            if !resolved {
                self.notes
                    .push(format!("Missing trajectory intent at {commit}"))
            }
            run_bound = resolved
                && bound
                && t["modified_files"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|p| p == path));
            for (key, kind) in [("run_id", "trajectory"), ("task_id", "task")] {
                if let Some(id) = t[key].as_str() {
                    link(
                        kind,
                        id,
                        run_bound,
                        if run_bound {
                            "Validated trajectory lists the file in checkpoint material"
                        } else {
                            "Trajectory context without edit binding"
                        },
                        None,
                    )
                }
            }
        }
        for (id, intent) in &doc.intents {
            let selected = trajectory.as_ref().is_some_and(|t| t["intent_id"] == *id);
            let basis = format!(
                "Keyed intent, original recorded={}, derived recorded={}",
                intent["raw_intent"].is_string(),
                intent["refined_intent"].is_string()
            );
            link("intent", id, run_bound && selected, &basis, None);
        }
        for (id, c) in &doc.claims {
            let direct = bound && c.proof_refs.iter().any(|p| p == path);
            link(
                "claim",
                id,
                direct,
                if direct {
                    "Checkpoint-bound claim names file"
                } else {
                    "Keyed claim in historical context"
                },
                None,
            );
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct DecisionCoverage {
    pub state: String,
    pub scanned: usize,
    pub bound: usize,
    pub truncated: bool,
    pub continuation_supported: bool,
    pub malformed: usize,
}

fn mentions(text: &str, id: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || "_-/.".contains(c);
    text.match_indices(id)
        .any(|(i, _)| !text[..i].ends_with(part) && !text[i + id.len()..].starts_with(part))
}

pub(super) fn decisions(
    root: &Path,
    data: &Path,
    commit: &str,
    path: &str,
    h: &mut History,
) -> (DecisionCoverage, String) {
    let mut coverage = DecisionCoverage {
        state: "unavailable".into(),
        bound: MAX_DECISIONS_SCANNED,
        ..Default::default()
    };
    if is_cloud_backend(root) {
        coverage.state = "unsupported_backend".into();
        return (coverage, String::new());
    }
    let conn = match open_sqlite_readonly(data) {
        Ok(Some(c)) => c,
        Ok(None) => {
            coverage.state = "absent".into();
            return (coverage, String::new());
        }
        Err(_) => return (coverage, String::new()),
    };
    if matches!(conn.has_table("decisions"), Ok(false)) {
        coverage.state = "missing_table".into();
        return (coverage, String::new());
    }
    coverage.state = "query_failed".into();
    let sql = "SELECT id, question_text, chosen_label, COALESCE(rationale, ''),
                      COALESCE(user_note, ''), COALESCE(actor, ''), created_at
               FROM decisions ORDER BY created_at ASC, id ASC LIMIT ?1";
    let Ok(mut stmt) = conn.prepare(sql) else {
        return (coverage, String::new());
    };
    let Ok(rows) = stmt.query_map(
        crate::core::db::params![(MAX_DECISIONS_SCANNED + 1) as i64],
        |r| {
            Ok([
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ])
        },
    ) else {
        return (coverage, String::new());
    };
    let refs: Vec<_> = h
        .links
        .iter()
        .filter(|l| {
            l.link_class == ProvenanceLinkClass::Explicit
                && matches!(l.relationship_kind.as_str(), "checkpoint" | "task")
        })
        .map(|l| l.target_id.clone())
        .collect();
    let mut fingerprints = Vec::new();
    for row in rows.take(MAX_DECISIONS_SCANNED + 1) {
        if coverage.scanned == MAX_DECISIONS_SCANNED {
            coverage.truncated = true;
            break;
        }
        coverage.scanned += 1;
        let Ok(values) = row else {
            coverage.malformed += 1;
            continue;
        };
        fingerprints.push(sha256_hex(&serde_json::to_vec(&values).unwrap_or_default()));
        let [id, question, label, rationale, note, actor, _] = values;
        let text = format!("{question}\n{label}\n{rationale}\n{note}");
        let matched_commit = mentions(&text, commit);
        if !matched_commit && !mentions(&text, path) && !refs.iter().any(|id| mentions(&text, id)) {
            continue;
        }
        h.links.push(SourceProvenanceLink {
            link_id: format!("decision:{id}"),
            link_class: ProvenanceLinkClass::Candidate,
            relationship_kind: "decision".into(),
            target_id: id,
            basis: "Textual reference only. No independent decision binding.".into(),
            observation_scope: "local_sqlite_readonly".into(),
            granularity: "task_level_only".into(),
            commit_sha: matched_commit.then(|| commit.into()),
            commit_depth_from_target: 0,
            roles: ActorRoleAttribution {
                author: (!actor.is_empty()).then(|| redact_provenance_text(root, &actor, 96).0),
                ..Default::default()
            },
            is_revert: false,
            summary: redact_provenance_text(root, &format!("{question} => {label}"), 180).0,
        });
    }
    coverage.state = if coverage.malformed > 0 {
        "incomplete_decode"
    } else if coverage.truncated {
        "bounded_partial"
    } else {
        "complete"
    }
    .into();
    (coverage, sha256_hex(fingerprints.join("").as_bytes()))
}
