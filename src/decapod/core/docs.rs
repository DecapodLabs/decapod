use crate::core::assets;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A fragment of a constitution or authority document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocFragment {
    pub kind: String,
    pub r#ref: String,
    pub title: String,
    pub excerpt: String,
    pub hash: String,
}

/// Selection evidence is separate from the stable fragment wire contract.
/// A source hash proves identity, never relevance, human approval or execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FragmentSelection {
    pub fragment_ref: String,
    pub node_id: String,
    pub authority: String,
    pub binding: String,
    pub status: String,
    pub source_layer: String,
    pub source_hash: String,
    pub fragment_hash: String,
    pub resolver_version: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextSelection {
    pub selected: Vec<FragmentSelection>,
    pub excluded: BTreeMap<String, String>,
    pub excluded_counts: BTreeMap<String, usize>,
    pub advisory_status: String,
    pub context_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_tokens: Option<AdvisoryTokens>,
}

/// Counts selected excerpts once. This is neither a wire-size nor a delivery receipt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisoryTokens {
    pub encoding: String,
    pub policy: String,
    pub budget: usize,
    pub used: usize,
    pub by_fragment: BTreeMap<String, usize>,
}

pub const ADVISORY_TOKEN_ENCODING: &str = "decapod-lex-v1";

/// Deterministic zero-dependency lexical token counter for slim-kernel advisory
/// excerpt budgeting (#2572, #2766). Counts ASCII alphanumeric runs (chunked at
/// 4 bytes for long identifiers), non-whitespace punctuation, and non-ASCII
/// scalar chunks so empty text is 0 and non-empty text is strictly positive.
pub fn estimate_advisory_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut word_bytes = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            word_bytes += 1;
            if word_bytes == 4 {
                tokens += 1;
                word_bytes = 0;
            }
        } else {
            if word_bytes > 0 {
                tokens += 1;
                word_bytes = 0;
            }
            if !ch.is_whitespace() {
                tokens += 1;
            }
        }
    }
    if word_bytes > 0 {
        tokens += 1;
    }
    tokens
}

impl ContextSelection {
    /// Both resolvers construct parallel fragment and evidence lists in rank order.
    /// Keep complete excerpts so the existing fragment hashes remain valid.
    pub fn budget_advisory(&mut self, fragments: &mut Vec<DocFragment>, budget: usize) {
        let mut receipt = AdvisoryTokens {
            encoding: ADVISORY_TOKEN_ENCODING.into(),
            policy: "advisory-excerpts-v1".into(),
            budget,
            used: 0,
            by_fragment: BTreeMap::new(),
        };
        let mut dropped = 0;
        let mut evidence = std::mem::take(&mut self.selected).into_iter();
        fragments.retain(|fragment| {
            let selection = evidence
                .next()
                .expect("each resolved fragment has evidence");
            debug_assert_eq!(fragment.r#ref, selection.fragment_ref);
            if selection.binding == "advisory" {
                let cost = estimate_advisory_tokens(&fragment.excerpt);
                if cost > budget - receipt.used {
                    dropped += 1;
                    self.context_bytes -= fragment.excerpt.len();
                    if self.excluded.len() < MAX_CONTEXT_FRAGMENTS {
                        self.excluded
                            .insert(selection.fragment_ref, "advisory_token_budget".into());
                    }
                    return false;
                }
                receipt.used += cost;
                receipt.by_fragment.insert(fragment.r#ref.clone(), cost);
            }
            self.selected.push(selection);
            true
        });
        if dropped > 0 {
            self.excluded_counts
                .insert("advisory_token_budget".into(), dropped);
            if receipt.by_fragment.is_empty() {
                self.advisory_status = "omitted_by_token_budget".into();
            }
        }
        self.advisory_tokens = Some(receipt);
    }
}

pub const MAX_CONTEXT_FRAGMENTS: usize = 12;
pub const MAX_CONTEXT_BYTES: usize = 8192;
/// Complete serialized context envelope, including duplicated fragments and metadata.
pub const MAX_CONTEXT_ENVELOPE_BYTES: usize = 256 * 1024;
pub const RESOLVER_VERSION: &str = "authority-projection-v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopedContext {
    pub fragments: Vec<DocFragment>,
    pub selection: ContextSelection,
}

/// A specific rule or mandate extracted from the constitution that governs agent behavior.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mandate {
    pub id: String,
    pub severity: String, // "non-negotiable" | "required" | "guidance"
    pub fragment: DocFragment,
    pub check_tag: String, // Link to programmatic validation gate
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bindings {
    pub ops: std::collections::HashMap<String, String>,
    pub paths: std::collections::HashMap<String, String>,
    pub tags: std::collections::HashMap<String, String>,
    pub mandates: std::collections::HashMap<String, Vec<String>>, // op -> [mandate_ids]
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

/// Resolve a scoped constitution context package for a concrete problem/query.
///
/// This function is intentionally deterministic:
/// - same query + same repo state => same ordered fragment list
/// - ordering is score-desc, then ref asc
///
/// It combines:
/// - explicit control-plane bindings (op/path/tag)
/// - lexical matching across embedded/merged constitution documents
pub fn resolve_scoped_fragments(
    repo_root: &Path,
    query: Option<&str>,
    op: Option<&str>,
    touched_paths: &[String],
    intent_tags: &[String],
    limit: usize,
) -> Vec<DocFragment> {
    resolve_scoped_context(
        repo_root,
        query,
        op,
        touched_paths,
        intent_tags,
        limit,
        None,
    )
    .fragments
}

fn normalize_binding_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| {
            b == 0 || b < 0x20 || b == 0x7f || matches!(b, b'*' | b'?' | b'[' | b']' | b'{' | b'}')
        })
    {
        return None;
    }
    let replaced = trimmed.replace('\\', "/");
    if replaced.starts_with('/')
        || (replaced.len() >= 2
            && replaced.as_bytes()[0].is_ascii_alphabetic()
            && replaced.as_bytes()[1] == b':')
    {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop()?;
            continue;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Filter the namespace before ranking, so unrelated high scores cannot starve
/// an applicable in-scope reference. Explicit bindings precede lexical matches.
pub fn resolve_scoped_context(
    repo_root: &Path,
    query: Option<&str>,
    op: Option<&str>,
    touched_paths: &[String],
    intent_tags: &[String],
    limit: usize,
    scope: Option<&str>,
) -> ScopedContext {
    if let Some(spec_scope @ ("specs" | "operations" | "runbooks")) = scope {
        return resolve_authored_spec_scoped_context(repo_root, query, limit, spec_scope);
    }
    let bindings = get_bindings(repo_root);
    let mut reasons: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut preferred_anchors = BTreeMap::new();

    if let Some(op_name) = op
        && let Some(doc_ref) = bindings.ops.get(op_name)
    {
        let (path, anchor) = split_doc_ref(doc_ref);
        reasons
            .entry(path.to_string())
            .or_default()
            .insert(format!("operation:{op_name}"));
        if let Some(a) = anchor {
            preferred_anchors.insert(path.to_string(), a.to_string());
        }
    }

    for touched in touched_paths {
        let Some(norm_touched) = normalize_binding_path(touched) else {
            continue;
        };
        for (prefix, doc_ref) in &bindings.paths {
            let clean_prefix = prefix.trim().trim_matches('/');
            if clean_prefix.is_empty() {
                continue;
            }
            let matched = if clean_prefix.contains('/') {
                norm_touched == clean_prefix
                    || norm_touched.starts_with(&format!("{clean_prefix}/"))
            } else {
                norm_touched.split('/').any(|seg| {
                    seg == clean_prefix
                        || seg.strip_suffix(".rs") == Some(clean_prefix)
                        || seg.strip_suffix(".md") == Some(clean_prefix)
                })
            };
            if matched {
                let (path, anchor) = split_doc_ref(doc_ref);
                reasons
                    .entry(path.to_string())
                    .or_default()
                    .insert(format!("path:{prefix}"));
                if let Some(a) = anchor {
                    preferred_anchors.insert(path.to_string(), a.to_string());
                }
            }
        }
    }

    for tag in intent_tags {
        if let Some(doc_ref) = bindings.tags.get(tag) {
            let (path, anchor) = split_doc_ref(doc_ref);
            reasons
                .entry(path.to_string())
                .or_default()
                .insert(format!("tag:{tag}"));
            if let Some(a) = anchor {
                preferred_anchors.insert(path.to_string(), a.to_string());
            }
        }
    }

    let terms = query
        .map(tokenize)
        .unwrap_or_default()
        .into_iter()
        .filter(|term| term.len() <= 64)
        .take(32)
        .collect::<Vec<_>>();
    let exact_tokens = query
        .map(extract_exact_tokens)
        .unwrap_or_default()
        .into_iter()
        .filter(|token| token.len() <= 128)
        .take(16)
        .collect::<Vec<_>>();

    let mut candidate_paths = BTreeSet::new();
    for path in reasons.keys() {
        candidate_paths.insert(path.clone());
    }
    if !terms.is_empty() || !exact_tokens.is_empty() {
        for path in crate::core::constitution_provider::list_doc_ids_for_repo(repo_root)
            .unwrap_or_else(|_| assets::list_docs())
        {
            candidate_paths.insert(path);
        }
    }

    let mut selection = ContextSelection::default();
    // Invalid overrides or tampered/conflicting organization overlays must never
    // be silently treated as absent. Fallible CLI/RPC owners return the typed
    // error; this legacy Vec API emits no authority on malformed input.
    let authority_result = match crate::core::org_overlay::resolve_authority_chain(repo_root) {
        Ok(res) => res,
        Err(err) => {
            let reason = err.to_string();
            let surface = if reason.contains("ORG_OVERLAY_") {
                "organization_overlay"
            } else {
                ".decapod/OVERRIDE.md"
            };
            selection.excluded.insert(surface.into(), reason);
            selection.advisory_status = "invalid_authority".into();
            return ScopedContext {
                fragments: vec![],
                selection,
            };
        }
    };
    for record in &authority_result.chain.directives {
        candidate_paths.insert(record.directive_id.clone());
    }
    let directive_records: BTreeMap<&str, _> = authority_result
        .chain
        .directives
        .iter()
        .map(|d| (d.directive_id.as_str(), d))
        .collect();
    let mut ranked = Vec::new();
    for path in candidate_paths {
        if scope.is_some_and(|prefix| !path.starts_with(&format!("{prefix}/"))) {
            continue;
        }
        let effective_overlay_body = authority_result.effective_bodies.get(&path);
        let overlay_record = directive_records.get(path.as_str()).copied();
        let resolved_doc =
            crate::core::constitution_provider::resolve_doc_for_repo(repo_root, &path)
                .ok()
                .flatten();
        let raw_opt = resolved_doc
            .as_ref()
            .map(|d| d.raw_json.clone())
            .or_else(|| assets::get_embedded_doc(&path));
        let (raw, node, base_source_layer) = match raw_opt {
            Some(raw) => {
                let Ok(node) = serde_json::from_str::<serde_json::Value>(&raw) else {
                    continue;
                };
                let layer = resolved_doc
                    .as_ref()
                    .map(|d| match d.provenance.source {
                        crate::core::constitution_provider::ConstitutionContentSource::AdmittedProvider => "constitution_provider",
                        crate::core::constitution_provider::ConstitutionContentSource::KernelMinimumOrientation => "kernel_minimum_orientation",
                        _ => "binary_embedded",
                    })
                    .unwrap_or("binary_embedded");
                (raw, node, layer)
            }
            None if effective_overlay_body.is_some() => {
                let synth = serde_json::json!({
                    "id": path,
                    "title": path,
                    "authority": "override",
                    "binding": "binding",
                    "status": "active",
                    "terms": []
                });
                (synth.to_string(), synth, "repository_project_override")
            }
            None => continue,
        };
        let status = node["status"].as_str().unwrap_or("active");
        if status != "active" {
            selection
                .excluded
                .insert(path, format!("inactive:{status}"));
            continue;
        }
        let section_heading = match overlay_record.map(|r| r.effective_layer.as_str()) {
            Some("organization_overlay") => "Organization Authority",
            Some("organization_plus_project_extension") => {
                "Authority Overrides (Organization -> Project)"
            }
            _ => "Project Overrides",
        };
        let Some(content) = effective_overlay_body
            .map(|body| format!("# {section_heading}\n{body}"))
            .or_else(|| assets::get_merged_doc(repo_root, &path))
        else {
            continue;
        };
        let bound = reasons.contains_key(&path);
        let mut node_reasons = reasons.remove(&path).unwrap_or_default();
        let content_terms: BTreeSet<_> = tokenize(&content).into_iter().collect();
        let metadata_terms: BTreeSet<_> =
            tokenize(&format!("{path} {} {}", node["title"], node["terms"]))
                .into_iter()
                .collect();
        let content_exact_tokens: BTreeSet<_> = if exact_tokens.is_empty() {
            BTreeSet::new()
        } else {
            extract_exact_tokens(&content).into_iter().collect()
        };
        let heading_exact_tokens: BTreeSet<_> = if exact_tokens.is_empty() {
            BTreeSet::new()
        } else {
            let headings = content
                .lines()
                .filter(|line| line.starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n");
            extract_exact_tokens(&format!(
                "{path} {} {} {}",
                node["title"], node["terms"], headings
            ))
            .into_iter()
            .collect()
        };
        let matched: Vec<_> = terms
            .iter()
            .filter(|term| content_terms.contains(*term) || metadata_terms.contains(*term))
            .collect();
        let matched_exact: Vec<_> = exact_tokens
            .iter()
            .filter(|token| {
                content_exact_tokens.contains(*token) || heading_exact_tokens.contains(*token)
            })
            .collect();
        // Presence/coverage, never raw frequency or document size. Exact-token
        // identifier matches (e.g., VALIDATE_TIMEOUT_OR_LOCK) strictly outrank
        // split sub-word overlap (#2762).
        let exact_score = matched_exact
            .iter()
            .map(|token| {
                if heading_exact_tokens.contains(*token) {
                    1000
                } else {
                    200
                }
            })
            .sum::<usize>();
        let score = exact_score
            + matched
                .iter()
                .map(|term| if metadata_terms.contains(*term) { 4 } else { 1 })
                .sum::<usize>();
        if !bound && score == 0 && overlay_record.is_none() {
            *selection
                .excluded_counts
                .entry("no_relevant_advisory_fragment".into())
                .or_default() += 1;
            continue;
        }
        if !matched_exact.is_empty() {
            node_reasons.insert(format!(
                "exact_tokens:{}",
                matched_exact
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if !matched.is_empty() {
            node_reasons.insert(format!(
                "unique_terms:{}",
                matched
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        let fragment = if effective_overlay_body.is_some() {
            if let Some(rec) = overlay_record {
                for r in &rec.reasons {
                    node_reasons.insert(r.clone());
                }
                node_reasons.insert(format!("precedence:{}", rec.precedence_decision));
            }
            fragment_from_section(&path, section_heading, &content)
        } else if let Some(anchor) = preferred_anchors.get(&path) {
            get_fragment(repo_root, &path, Some(anchor))
                .or_else(|| get_fragment(repo_root, &path, None))
        } else if !terms.is_empty() || !exact_tokens.is_empty() {
            get_best_fragment_for_terms_and_exact(&path, &content, &terms, &exact_tokens)
                .or_else(|| get_fragment(repo_root, &path, None))
        } else {
            get_fragment(repo_root, &path, None)
        };
        if let Some(f) = fragment {
            let (authority, source_layer, source_hash) = match overlay_record {
                Some(rec) => (
                    match rec.effective_layer.as_str() {
                        "organization_overlay" => "organization",
                        "organization_plus_project_extension" => "organization+override",
                        _ => "override",
                    }
                    .to_string(),
                    rec.effective_layer.clone(),
                    rec.effective_body_hash.clone(),
                ),
                None => (
                    node["authority"].as_str().unwrap_or("unknown").to_string(),
                    base_source_layer.to_string(),
                    format!("{:x}", Sha256::digest(raw.as_bytes())),
                ),
            };
            let evidence = FragmentSelection {
                fragment_ref: f.r#ref.clone(),
                node_id: path,
                authority,
                binding: node["binding"].as_str().unwrap_or("advisory").into(),
                status: status.into(),
                source_layer,
                source_hash,
                fragment_hash: f.hash.clone(),
                resolver_version: RESOLVER_VERSION.into(),
                reasons: node_reasons.into_iter().collect(),
            };
            ranked.push((bound, score, f, evidence));
        }
    }

    ranked.sort_by(|(ba, sa, fa, _), (bb, sb, fb, _)| {
        bb.cmp(ba)
            .then_with(|| sb.cmp(sa))
            .then_with(|| fa.r#ref.cmp(&fb.r#ref))
    });
    let mut fragments = Vec::new();
    for (_, _, fragment, evidence) in ranked {
        if fragments.len() >= limit.clamp(1, MAX_CONTEXT_FRAGMENTS)
            || selection.context_bytes + fragment.excerpt.len() > MAX_CONTEXT_BYTES
        {
            *selection
                .excluded_counts
                .entry("context_budget".into())
                .or_default() += 1;
            if selection.excluded.len() < MAX_CONTEXT_FRAGMENTS {
                selection
                    .excluded
                    .insert(evidence.node_id, "context_budget".into());
            }
            continue;
        }
        selection.context_bytes += fragment.excerpt.len();
        selection.selected.push(evidence);
        fragments.push(fragment);
    }
    selection.advisory_status = if fragments.is_empty() {
        "no_relevant_advisory_fragment"
    } else {
        "selected"
    }
    .into();
    ScopedContext {
        fragments,
        selection,
    }
}

const MAX_SPEC_SECTION_EXCERPT_CHARS: usize = 2000;

fn resolve_authored_spec_scoped_context(
    repo_root: &Path,
    query: Option<&str>,
    limit: usize,
    scope: &str,
) -> ScopedContext {
    let mut selection = ContextSelection::default();
    if let Err(err) = crate::core::org_overlay::resolve_authority_chain(repo_root) {
        let reason = err.to_string();
        let surface = if reason.contains("ORG_OVERLAY_") {
            "organization_overlay"
        } else {
            ".decapod/OVERRIDE.md"
        };
        selection.excluded.insert(surface.into(), reason);
        selection.advisory_status = "invalid_authority".into();
        return ScopedContext {
            fragments: vec![],
            selection,
        };
    }

    let terms = query
        .map(tokenize)
        .unwrap_or_default()
        .into_iter()
        .filter(|term| term.len() <= 64)
        .take(32)
        .collect::<Vec<_>>();

    let sections =
        crate::core::project_specs::load_authored_spec_sections_for_scope(repo_root, scope);
    let spec_input = crate::core::project_specs::spec_input_hash(repo_root).unwrap_or_default();
    let repo_fp =
        crate::core::project_specs::repo_signal_fingerprint(repo_root).unwrap_or_default();

    let mut ranked = Vec::new();
    for section in sections {
        let heading_terms: BTreeSet<_> = tokenize(&format!(
            "{} {} {}",
            section.heading, section.anchor, section.spec_path
        ))
        .into_iter()
        .collect();
        let body_terms: BTreeSet<_> = tokenize(&section.content).into_iter().collect();

        let matched: Vec<_> = terms
            .iter()
            .filter(|term| heading_terms.contains(*term) || body_terms.contains(*term))
            .collect();
        let score = matched
            .iter()
            .map(|term| if heading_terms.contains(*term) { 4 } else { 1 })
            .sum::<usize>();
        if !terms.is_empty() && score == 0 {
            *selection
                .excluded_counts
                .entry("no_relevant_spec_section".into())
                .or_default() += 1;
            continue;
        }

        let excerpt = if section.content.chars().count() > MAX_SPEC_SECTION_EXCERPT_CHARS {
            truncate_chars(&section.content, MAX_SPEC_SECTION_EXCERPT_CHARS - 3)
        } else {
            section.content.clone()
        };
        let fragment_ref = format!("{}#{}", section.spec_path, section.anchor);
        let fragment = DocFragment {
            kind: section.context_kind.clone(),
            r#ref: fragment_ref.clone(),
            title: section.heading.clone(),
            excerpt,
            hash: section.section_hash.clone(),
        };

        let mut reasons = BTreeSet::new();
        reasons.insert(format!("scope:{scope}"));
        reasons.insert(format!("section:{}", section.anchor));
        reasons.insert(format!("material_hash:{}", section.material_body_hash));
        if !spec_input.is_empty() {
            reasons.insert(format!("spec_input_hash:{spec_input}"));
        }
        if !repo_fp.is_empty() {
            reasons.insert(format!("repo_signal_fingerprint:{repo_fp}"));
        }
        if !matched.is_empty() {
            reasons.insert(format!(
                "unique_terms:{}",
                matched
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }

        let evidence = FragmentSelection {
            fragment_ref: fragment_ref.clone(),
            node_id: section.spec_path.clone(),
            authority: "authored_repository_context".to_string(),
            binding: "advisory".to_string(),
            status: "active".to_string(),
            source_layer: section.context_kind,
            source_hash: section.material_body_hash,
            fragment_hash: section.section_hash,
            resolver_version: RESOLVER_VERSION.into(),
            reasons: reasons.into_iter().collect(),
        };
        ranked.push((score, section.spec_path, section.anchor, fragment, evidence));
    }

    ranked.sort_by(|(sa, pa, aa, _, _), (sb, pb, ab, _, _)| {
        sb.cmp(sa).then_with(|| pa.cmp(pb)).then_with(|| aa.cmp(ab))
    });

    let mut fragments = Vec::new();
    for (_, _, _, fragment, evidence) in ranked {
        if fragments.len() >= limit.clamp(1, MAX_CONTEXT_FRAGMENTS)
            || selection.context_bytes + fragment.excerpt.len() > MAX_CONTEXT_BYTES
        {
            *selection
                .excluded_counts
                .entry("context_budget".into())
                .or_default() += 1;
            if selection.excluded.len() < MAX_CONTEXT_FRAGMENTS {
                selection
                    .excluded
                    .insert(evidence.fragment_ref, "context_budget".into());
            }
            continue;
        }
        selection.context_bytes += fragment.excerpt.len();
        selection.selected.push(evidence);
        fragments.push(fragment);
    }

    selection.advisory_status = if fragments.is_empty() {
        "no_relevant_advisory_fragment"
    } else {
        "selected"
    }
    .into();
    ScopedContext {
        fragments,
        selection,
    }
}

pub fn get_bindings(_repo_root: &Path) -> Bindings {
    let mut ops = std::collections::HashMap::new();
    ops.insert(
        "workspace.ensure".to_string(),
        "docs/agent/contribution-conventions.md#Current-PR sequence".to_string(),
    );
    ops.insert(
        "workspace.status".to_string(),
        "docs/agent/contribution-conventions.md#Current-PR sequence".to_string(),
    );
    ops.insert(
        "validate".to_string(),
        "docs/agent/command-contracts.md#`decapod validate`".to_string(),
    );

    let mut paths = std::collections::HashMap::new();
    paths.insert(
        "rpc".to_string(),
        if assets::get_embedded_doc("interfaces/CONTROL_PLANE").is_some() {
            "interfaces/CONTROL_PLANE".to_string()
        } else {
            "docs/agent/api-index.md".to_string()
        },
    );

    let mut tags = std::collections::HashMap::new();
    tags.insert(
        "security".to_string(),
        if assets::get_embedded_doc("specs/SECURITY").is_some() {
            "specs/SECURITY".to_string()
        } else {
            assets::KERNEL_ORIENTATION_ID.to_string()
        },
    );

    let mut mandates = std::collections::HashMap::new();
    mandates.insert(
        "agent.init".to_string(),
        vec!["mandatory-init".to_string(), "mandatory-todo".to_string()],
    );
    mandates.insert(
        "workspace.ensure".to_string(),
        vec!["isolated-worktree".to_string()],
    );
    mandates.insert(
        "any".to_string(),
        vec!["no-master".to_string(), "validate-before-done".to_string()],
    );

    Bindings {
        ops,
        paths,
        tags,
        mandates,
    }
}

/// Resolve formal mandates for a given operation.
pub fn resolve_mandates(repo_root: &Path, op: &str) -> Vec<Mandate> {
    let bindings = get_bindings(repo_root);
    let mut mandate_ids = bindings.mandates.get("any").cloned().unwrap_or_default();
    if let Some(specific) = bindings.mandates.get(op) {
        mandate_ids.extend(specific.clone());
    }

    mandate_ids
        .into_iter()
        .filter_map(|id| get_mandate_by_id(repo_root, &id))
        .collect()
}

fn get_mandate_by_id(repo_root: &Path, id: &str) -> Option<Mandate> {
    match id {
        "no-master" => Some(Mandate {
            id: id.to_string(),
            severity: "non-negotiable".to_string(),
            fragment: get_fragment(
                repo_root,
                "docs/agent/contribution-conventions.md",
                Some("Current-PR sequence"),
            )?,
            check_tag: "gate.worktree.no_master".to_string(),
        }),
        "mandatory-init" => Some(Mandate {
            id: id.to_string(),
            severity: "non-negotiable".to_string(),
            fragment: get_fragment(
                repo_root,
                "docs/agent/api-index.md",
                Some("Before Any Agent Action"),
            )?,
            check_tag: "gate.session.active".to_string(),
        }),
        "mandatory-todo" => Some(Mandate {
            id: id.to_string(),
            severity: "required".to_string(),
            fragment: get_fragment(
                repo_root,
                "docs/agent/api-index.md",
                Some("Before Any Agent Action"),
            )?,
            check_tag: "gate.todo.active_task".to_string(),
        }),
        "validate-before-done" => Some(Mandate {
            id: id.to_string(),
            severity: "required".to_string(),
            fragment: get_fragment(
                repo_root,
                "docs/agent/command-contracts.md",
                Some("`decapod validate`"),
            )?,
            check_tag: "gate.validation.pass".to_string(),
        }),
        "isolated-worktree" => Some(Mandate {
            id: id.to_string(),
            severity: "required".to_string(),
            fragment: get_fragment(
                repo_root,
                "docs/agent/contribution-conventions.md",
                Some("Current-PR sequence"),
            )?,
            check_tag: "gate.worktree.isolated".to_string(),
        }),
        _ => None,
    }
}

/// Extract a markdown fragment by anchor (heading).
/// If anchor is None, returns the whole file.
pub fn get_fragment(repo_root: &Path, path: &str, anchor: Option<&str>) -> Option<DocFragment> {
    let content = assets::get_merged_doc(repo_root, path)?;

    let (fragment_content, title) = if let Some(a) = anchor {
        extract_section(&content, a)?
    } else {
        let title = content
            .lines()
            .next()
            .unwrap_or("Untitled")
            .trim_start_matches("# ")
            .to_string();
        (content.clone(), title)
    };

    let mut hasher = Sha256::new();
    hasher.update(fragment_content.as_bytes());
    let hash = format!("{:x}", hasher.finalize());

    let excerpt = fragment_content
        .lines()
        .take(10)
        .collect::<Vec<_>>()
        .join("\n");
    let excerpt = if excerpt.len() > 500 {
        truncate_chars(&excerpt, 497)
    } else {
        excerpt
    };

    Some(DocFragment {
        kind: "constitution".to_string(),
        r#ref: if let Some(a) = anchor {
            format!("{path}#{a}")
        } else {
            path.to_string()
        },
        title,
        excerpt,
        hash,
    })
}

fn extract_section(content: &str, anchor: &str) -> Option<(String, String)> {
    let slug = anchor.to_lowercase().replace(' ', "-");
    let lines = content.lines();
    let mut section_lines = Vec::new();
    let mut in_section = false;
    let mut section_title = String::new();
    let mut section_level = 0;

    for line in lines {
        if line.starts_with('#') {
            let level = line.chars().take_while(|&c| c == '#').count();
            let title = line.trim_start_matches('#').trim();
            let current_slug = title.to_lowercase().replace(' ', "-");

            if in_section {
                if level <= section_level {
                    break;
                }
            } else if current_slug == slug || title.to_lowercase() == anchor.to_lowercase() {
                in_section = true;
                section_title = title.to_string();
                section_level = level;
            }
        }

        if in_section {
            section_lines.push(line);
        }
    }

    if in_section {
        Some((section_lines.join("\n"), section_title))
    } else {
        None
    }
}

fn split_doc_ref(doc_ref: &str) -> (&str, Option<&str>) {
    let parts: Vec<&str> = doc_ref.split('#').collect();
    (parts[0], parts.get(1).copied())
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            if current.len() >= 3 {
                tokens.push(current.clone());
            }
            current.clear();
        }
    }
    if !current.is_empty() && current.len() >= 3 {
        tokens.push(current);
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

/// Extract exact compound identifier tokens (preserving `_`, `-`, `.`) such as
/// error codes (`VALIDATE_TIMEOUT_OR_LOCK`), rule IDs (`decapod.policy.accepted_repository_contract`),
/// and CLI flags (`refresh-specs`) so exact matches outrank split sub-word hits (#2762).
fn extract_exact_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            let trimmed = current.trim_matches(|c| matches!(c, '_' | '-' | '.'));
            if trimmed.len() >= 3 && trimmed.contains(['_', '-', '.']) {
                tokens.push(trimmed.to_string());
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        let trimmed = current.trim_matches(|c| matches!(c, '_' | '-' | '.'));
        if trimmed.len() >= 3 && trimmed.contains(['_', '-', '.']) {
            tokens.push(trimmed.to_string());
        }
    }
    tokens.sort();
    tokens.dedup();
    tokens
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    usize::from(tokenize(haystack).iter().any(|term| term == needle))
}

#[cfg(test)]
fn get_best_fragment_for_terms(path: &str, content: &str, terms: &[String]) -> Option<DocFragment> {
    get_best_fragment_for_terms_and_exact(path, content, terms, &[])
}

fn get_best_fragment_for_terms_and_exact(
    path: &str,
    content: &str,
    terms: &[String],
    exact_tokens: &[String],
) -> Option<DocFragment> {
    let mut current_title: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut in_project_override = false;

    for line in content.lines() {
        if line == "## Project Overrides" {
            if let Some(title) = current_title.take() {
                sections.push((title, current_lines.join("\n")));
                current_lines.clear();
            }
            current_title = Some("Project Overrides".to_string());
            in_project_override = true;
        } else if !in_project_override && line.starts_with('#') {
            if let Some(title) = current_title.take() {
                sections.push((title, current_lines.join("\n")));
                current_lines.clear();
            }
            current_title = Some(line.trim_start_matches('#').trim().to_string());
        }
        if current_title.is_some() {
            current_lines.push(line.to_string());
        }
    }
    if let Some(title) = current_title.take() {
        sections.push((title, current_lines.join("\n")));
    }

    let mut best: Option<(i64, String, String)> = None;
    for (title, section) in sections {
        let lc = section.to_lowercase();
        let mut score = 0_i64;
        if !exact_tokens.is_empty() {
            let title_exact: BTreeSet<_> = extract_exact_tokens(&title).into_iter().collect();
            let body_exact: BTreeSet<_> = extract_exact_tokens(&section).into_iter().collect();
            for token in exact_tokens {
                if title_exact.contains(token) {
                    score += 1000;
                } else if body_exact.contains(token) {
                    score += 200;
                }
            }
        }
        for term in terms {
            score += count_occurrences(&lc, term) as i64;
        }
        if score <= 0 {
            continue;
        }
        match &best {
            Some((best_score, best_title, _)) => {
                if score > *best_score || (score == *best_score && title < *best_title) {
                    best = Some((score, title, section));
                }
            }
            None => best = Some((score, title, section)),
        }
    }

    let (_, title, section) = best?;
    fragment_from_section(path, &title, &section)
}

fn fragment_from_section(path: &str, title: &str, section: &str) -> Option<DocFragment> {
    let mut hasher = Sha256::new();
    hasher.update(section.as_bytes());
    let hash = format!("{:x}", hasher.finalize());
    let excerpt = section.lines().take(12).collect::<Vec<_>>().join("\n");
    let excerpt = if excerpt.len() > 700 {
        truncate_chars(&excerpt, 697)
    } else {
        excerpt
    };

    Some(DocFragment {
        kind: "constitution".to_string(),
        r#ref: format!("{path}#{title}"),
        title: title.to_string(),
        excerpt,
        hash,
    })
}
#[cfg(test)]
#[path = "../../../tests/unit/core/docs_tests.rs"]
mod tests;
