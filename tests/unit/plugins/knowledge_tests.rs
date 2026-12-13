use super::*;
use crate::core::{db, store::StoreKind};

fn fixture() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: temp.path().join(".decapod/data"),
    };
    db::initialize_knowledge_db(&store.root).unwrap();
    crate::plugins::federation::initialize_federation_db(&store.root).unwrap();
    // Isolated fixture writer; this label does not authenticate a human decision.
    DbBroker::new(&store.root).with_conn(&knowledge_db_path(&store.root), "decapod", None,
        "policy.init", |conn| {
        conn.execute("INSERT INTO agents(agent_id, trust_level, updated_at) VALUES('fixture', 'verified', '1Z')", [])?;
        Ok(())
    }).unwrap();
    (temp, store)
}

fn packet(store: &Store, root: &Path) -> KnowledgeContext {
    resolve_context(store, root, Some("design"), Some("fixture-task"), &[], None).unwrap()
}

#[test]
fn explicit_queries_without_searchable_terms_keep_advisory_results_empty() {
    let (temp, store) = fixture();
    add_knowledge(&store, add("record", "accepted design guidance")).unwrap();

    for query in ["", "?!", "an"] {
        let context = resolve_context(&store, temp.path(), Some(query), None, &[], None).unwrap();
        assert_eq!(
            context.status, "no_relevant_advisory_knowledge",
            "{query:?}"
        );
        assert!(context.records.is_empty(), "{query:?}");
        assert_eq!(context.excluded.get("irrelevant"), Some(&1), "{query:?}");
        assert_eq!(context.content_bytes, 0);
    }

    for query in [None, Some("design")] {
        let context = resolve_context(&store, temp.path(), query, None, &[], None).unwrap();
        assert_eq!(context.status, "advisory_knowledge_selected");
        assert_eq!(context.records.len(), 1);
        assert_eq!(context.records[0].id, "record");
    }
}

#[test]
fn fresh_session_projects_the_correction_and_preserves_rejected_history() {
    let (temp, store) = fixture();
    add_knowledge(&store, add("B", &"rejected design B ".repeat(20))).unwrap();
    add_knowledge(&store, add("A", "current design A")).unwrap();
    let fresh = Store {
        kind: store.kind.clone(),
        root: store.root.clone(),
    };
    let context = packet(&fresh, temp.path());
    assert_eq!(context.records.len(), 1);
    assert_eq!(context.records[0].excerpt, "current design A");
    assert!(
        context.records[0]
            .authority
            .starts_with("advisory_below_current_intent")
    );
    let old = get_knowledge(&fresh, "B").unwrap().unwrap();
    assert_eq!(old.status, "superseded");
    assert_eq!(old.content.matches("design B").count(), 20);
    assert_eq!(packet(&fresh, temp.path()), context);
}

#[test]
fn merge_rejection_changes_the_next_packet_and_records_the_prior_body() {
    let (temp, store) = fixture();
    add_knowledge(&store, add("B", "previous design B")).unwrap();
    let mut correction = add("correction", "rejected design B");
    correction.conflict_policy = KnowledgeConflictPolicy::Merge;
    correction.status = "rejected";
    add_knowledge(&store, correction).unwrap();
    assert!(packet(&store, temp.path()).records.is_empty());
    assert_eq!(
        get_knowledge(&store, "B").unwrap().unwrap().status,
        "rejected"
    );
    let history = events::query_serialized_lines(&store.root, events::KNOWLEDGE).unwrap();
    assert!(history.contains("knowledge.before_correction"));
    assert!(history.contains("previous design B"));
    let audit = knowledge_history(&store, "B").unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0]["entry"]["content"], "previous design B");
}

#[test]
fn private_unrelated_and_expired_records_never_enter_the_packet() {
    let (temp, store) = fixture();
    for (id, scope) in [
        ("private", "private"),
        ("other", "task:other-task"),
        ("path", "path:unrelated"),
    ] {
        add_scoped_knowledge(&store, add(id, "private design B"), scope).unwrap();
    }
    let mut expired = add("expired", "expired design B");
    expired.expires_ts = Some("1Z");
    add_knowledge(&store, expired).unwrap();
    add_scoped_knowledge(&store, add("A", "task design A"), "task:fixture-task").unwrap();
    let context = packet(&store, temp.path());
    assert_eq!(context.records.len(), 1);
    assert_eq!(context.records[0].excerpt, "task design A");
    assert_eq!(context.excluded.get("expired_or_invalid_expiry"), Some(&1));
    assert!(
        !serde_json::to_string(&context)
            .unwrap()
            .contains("private design")
    );
}

#[test]
fn typed_decision_window_caps_advisory_context_freshness() {
    let (temp, store) = fixture();
    let mut entry = add("legacy", "existing design advice");
    entry.expires_ts = Some("1893456020Z");
    add_knowledge(&store, entry).unwrap();
    for (scope, effective_from) in [
        ("root", "2030-01-01T05:00:10+05:00"),
        ("task:unrelated", "2030-01-01T00:00:05Z"),
    ] {
        crate::plugins::federation::add_node(
            &store,
            "new design choice",
            "decision",
            "notable",
            "human_confirmed",
            "scheduled design advice",
            "cmd:fixture",
            "accepted",
            scope,
            Some(effective_from),
            "fixture",
        )
        .unwrap();
    }
    let at = |as_of| {
        resolve_context(
            &store,
            temp.path(),
            Some("design"),
            Some("fixture-task"),
            &[],
            Some(as_of),
        )
        .unwrap()
    };
    let before = at("1893456000Z");
    assert_eq!(before.valid_until.as_deref(), Some("1893456010Z"));
    assert_eq!(before.records.len(), 1);
    assert_eq!(before.records[0].id, "legacy");

    let after = at("1893456010Z");
    assert_eq!(after.valid_until.as_deref(), Some("1893456020Z"));
    assert_eq!(after.records.len(), 2);
    let scheduled = after
        .records
        .iter()
        .find(|record| record.id.starts_with("federation:"))
        .unwrap();
    assert_eq!(scheduled.scope, "root");
    assert_eq!(
        scheduled.authority,
        "advisory_below_current_intent_and_policy"
    );
}

#[test]
fn equally_applicable_typed_decisions_surface_conflict_without_their_bodies() {
    let (temp, store) = fixture();
    let mut ids = Vec::new();
    for body in ["design A", "design B design B design B"] {
        let node = crate::plugins::federation::add_node(
            &store,
            "design choice",
            "decision",
            "notable",
            "human_confirmed",
            body,
            "cmd:fixture",
            "accepted",
            "root",
            None,
            "fixture",
        )
        .unwrap();
        ids.push(format!("federation:{}", node.id));
    }
    let context = packet(&store, temp.path());
    ids.sort();
    assert_eq!(context.status, "unresolved_conflict");
    assert_eq!(context.conflicts, vec![ids]);
    assert!(context.records.is_empty());
    assert!(
        !serde_json::to_string(&context)
            .unwrap()
            .contains("design B")
    );
}

#[test]
fn output_budget_is_utf8_safe_and_declared_confidence_does_not_promote_authority() {
    let (temp, store) = fixture();
    for i in 0..12 {
        let id = format!("record-{i:02}");
        let content = "design éλ ".repeat(200);
        let mut entry = add(&id, &content);
        entry.merge_key = None;
        add_knowledge(&store, entry).unwrap();
    }
    let context = packet(&store, temp.path());
    assert_eq!(context.records.len(), 8);
    assert!(context.content_bytes <= 4096);
    assert!(
        context
            .records
            .iter()
            .all(|record| record.excerpt.len() <= 512)
    );
    assert!(serde_json::to_vec(&context).unwrap().len() < 24 * 1024);
}

#[test]
fn credentials_are_rejected_and_unversioned_sources_remain_explicit() {
    let (temp, store) = fixture();
    let secret = format!("api_key={}", "x".repeat(32));
    assert!(add_knowledge(&store, add("secret", &secret)).is_err());
    let mut source = add("source", "design advice");
    source.provenance = "file:missing.md#L1";
    add_knowledge(&store, source).unwrap();
    let context = packet(&store, temp.path());
    assert_eq!(context.records[0].freshness, "source_unavailable");
    assert_eq!(
        context.records[0].provenance_class,
        "recorded_source_unverified"
    );
}

#[test]
fn changed_sources_invalidate_identity_without_inventing_historical_freshness() {
    let (temp, store) = fixture();
    let source_path = temp.path().join("decision.md");
    std::fs::write(&source_path, "design A").unwrap();
    let mut source = add("source", "design advice");
    source.provenance = "file:decision.md";
    add_knowledge(&store, source).unwrap();
    let first = packet(&store, temp.path());
    std::fs::write(&source_path, "current correction").unwrap();
    let second = packet(&store, temp.path());
    assert_ne!(first.source_hash, second.source_hash);
    assert_eq!(second.records[0].freshness, "not_captured_at_write");
    assert_ne!(
        first.records[0].source_observation,
        second.records[0].source_observation
    );
}

fn add<'a>(id: &'a str, content: &'a str) -> AddKnowledgeParams<'a> {
    AddKnowledgeParams {
        id,
        title: "fixture decision",
        content,
        provenance: "cmd:fixture",
        claim_id: None,
        merge_key: Some("fixture-choice"),
        conflict_policy: KnowledgeConflictPolicy::Supersede,
        status: "active",
        ttl_policy: "ephemeral",
        expires_ts: None,
    }
}

#[test]
fn expired_entries_are_not_live_guidance_without_a_decay_job() {
    let (_temp, store) = fixture();
    let mut expired = add("B", "rejected design B");
    expired.expires_ts = Some("1Z");
    add_knowledge(&store, expired).unwrap();
    let result = search_knowledge(
        &store,
        "design",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert!(
        result.is_empty(),
        "expired knowledge resurfaced without running manual decay"
    );
}

#[test]
fn failed_supersession_does_not_destroy_the_previous_active_record() {
    let (_temp, store) = fixture();
    add_knowledge(&store, add("B", "original B")).unwrap();
    assert!(add_knowledge(&store, add("B", "replacement with colliding id")).is_err());
    let result = search_knowledge(
        &store,
        "original",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .unwrap();
    assert_eq!(
        result.len(),
        1,
        "failed replacement changed committed active state"
    );
    assert_eq!(result[0].id, "B");
}

#[test]
fn bundle_import_rejects_corrected_knowledge_and_legacy_omission() {
    use crate::core::{context_bundle, context_capsule};
    let (temp, store) = fixture();
    // A real repository is required for repository-signal and config identity.
    let git = std::process::Command::new("git")
        .args(["init", "-b", "master"])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(git.status.success());
    std::fs::write(
        temp.path().join(".decapod/config.toml"),
        toml::to_string_pretty(&crate::cli::DecapodProjectConfig::default()).unwrap(),
    )
    .unwrap();
    add_knowledge(&store, add("B", "previous design B")).unwrap();
    let capsule = context_capsule::query_embedded_capsule(
        temp.path(),
        "design",
        "core",
        Some("fixture-task"),
        None,
        2,
    )
    .unwrap();
    let bundle = context_bundle::build_bundle(temp.path(), capsule, None, vec![], vec![]).unwrap();
    context_bundle::validate_bundle(temp.path(), &bundle).unwrap();
    let mut legacy = bundle.clone();
    legacy.capsule.knowledge = None;
    legacy.capsule = legacy.capsule.with_recomputed_hash().unwrap();
    legacy = legacy.with_recomputed_hash().unwrap();
    assert!(
        context_bundle::validate_bundle(temp.path(), &legacy)
            .unwrap_err()
            .to_string()
            .contains("STALE_KNOWLEDGE")
    );
    add_knowledge(&store, add("A", "current design A")).unwrap();
    assert!(
        context_bundle::validate_bundle(temp.path(), &bundle)
            .unwrap_err()
            .to_string()
            .contains("STALE_KNOWLEDGE")
    );
    assert_eq!(
        get_knowledge(&store, "B").unwrap().unwrap().status,
        "superseded"
    );
}

#[test]
fn equally_authoritative_legacy_entries_without_merge_key_surface_contradiction() {
    let (temp, store) = fixture();
    let mut first = add("K_1", "Prefer synchronous WAL flush for durability");
    first.title = "Storage sync mode";
    first.merge_key = None;
    let mut second = add("K_2", "Prefer deferred background flush for latency");
    second.title = "Storage sync mode";
    second.merge_key = None;
    add_scoped_knowledge(&store, first, "root").unwrap();
    add_scoped_knowledge(&store, second, "repo").unwrap();

    let ctx = resolve_context(&store, temp.path(), Some("flush"), None, &[], None).unwrap();
    assert_eq!(ctx.status, "unresolved_conflict");
    assert_eq!(
        ctx.conflicts,
        vec![vec!["K_1".to_string(), "K_2".to_string()]]
    );
    assert!(ctx.records.is_empty());
    assert_eq!(ctx.excluded.get("unresolved_conflict"), Some(&2));
}

#[test]
fn explicit_supersede_knowledge_links_correction_and_clears_contradiction() {
    let (temp, store) = fixture();
    let mut old = add("K_OLD_SYNC", "Prefer deferred background flush");
    old.title = "Storage sync mode";
    old.merge_key = None;
    add_scoped_knowledge(&store, old, "root").unwrap();

    let mut fix = add("K_NEW_SYNC", "Prefer synchronous WAL flush");
    fix.title = "Storage sync mode";
    fix.merge_key = None;

    assert!(supersede_knowledge(&store, fix.clone(), "root", "K_MISSING").is_err());
    assert!(supersede_knowledge(&store, fix.clone(), "root", "K_NEW_SYNC").is_err());

    let res =
        add_attested_superseding_knowledge(&store, temp.path(), fix, "root", "K_OLD_SYNC").unwrap();
    assert_eq!(res.action, "superseded");
    assert_eq!(res.superseded_ids, vec!["K_OLD_SYNC".to_string()]);
    assert_eq!(
        get_knowledge(&store, "K_OLD_SYNC").unwrap().unwrap().status,
        "superseded"
    );

    let ctx = resolve_context(&store, temp.path(), Some("flush"), None, &[], None).unwrap();
    assert_eq!(ctx.status, "advisory_knowledge_selected");
    assert!(ctx.conflicts.is_empty());
    assert_eq!(ctx.records.len(), 1);
    assert_eq!(ctx.records[0].id, "K_NEW_SYNC");
    assert_eq!(ctx.records[0].supersedes_id.as_deref(), Some("K_OLD_SYNC"));
}

#[test]
fn negative_retrieval_bias_excludes_repeated_hurt_and_rejects_plaintext_non_loopback_url() {
    let (temp, store) = fixture();
    let mut insecure = add("K_HTTP", "Plain HTTP reference");
    insecure.provenance = "url:http://example.invalid/doc";
    assert!(add_knowledge(&store, insecure).is_err());

    let mut helpful = add("K_HELPFUL", "Helpful WAL guidance");
    helpful.title = "WAL guidance";
    helpful.merge_key = None;
    let mut harmful = add("K_HARMFUL", "Harmful WAL guidance");
    harmful.title = "Legacy WAL shortcut";
    harmful.merge_key = None;
    add_knowledge(&store, helpful).unwrap();
    add_knowledge(&store, harmful).unwrap();

    log_retrieval_feedback(
        &store,
        "WAL",
        &["K_HARMFUL".to_string()],
        &["K_HARMFUL".to_string()],
        "hurt",
        "manual_feedback",
    )
    .unwrap();
    log_retrieval_feedback(
        &store,
        "WAL",
        &["K_HARMFUL".to_string()],
        &["K_HARMFUL".to_string()],
        "hurt",
        "manual_feedback",
    )
    .unwrap();
    log_retrieval_feedback(
        &store,
        "WAL",
        &["K_HELPFUL".to_string()],
        &["K_HELPFUL".to_string()],
        "helped",
        "manual_feedback",
    )
    .unwrap();

    let ctx = resolve_context(&store, temp.path(), Some("WAL"), None, &[], None).unwrap();
    assert_eq!(ctx.records.len(), 1);
    assert_eq!(ctx.records[0].id, "K_HELPFUL");
    assert_eq!(
        ctx.records[0].authority,
        "advisory_below_current_intent_and_policy"
    );
    assert_eq!(ctx.excluded.get("negative_retrieval_bias"), Some(&1));
}

#[test]
fn issue_2051_preserves_distinct_temporal_facets_ambiguity_and_legacy_unknowns() {
    let (temp, store) = fixture();

    // 1. Legacy record without temporal assertion preserves unknown event_time
    //    honestly (None / Unknown), never backfilled with current time.
    let mut legacy = add("K_LEGACY", "legacy design guidance without event time");
    legacy.title = "Legacy guidance";
    legacy.merge_key = None;
    add_knowledge(&store, legacy).unwrap();

    // 2. Record with all four distinct temporal facets + evolution coordinates.
    let mut faceted = add("K_FACETED", "faceted design protocol");
    faceted.title = "Faceted protocol";
    faceted.provenance = "commit:abcdef123456";
    faceted.merge_key = None;
    add_knowledge(&store, faceted).unwrap();
    record_temporal_metadata(
        &store,
        "K_FACETED",
        &KnowledgeTemporalMetadata {
            event_time: Some("2029-12-20T08:15:00Z".into()),
            observed_at: Some("2029-12-21T09:00:00Z".into()),
            source_revision: Some("commit:abcdef123456".into()),
            decision_effective_at: Some("2029-12-22T00:00:00Z".into()),
            decision_revoked_at: Some("2035-01-01T00:00:00Z".into()),
            repository: Some("repo:decapod-2051".into()),
            task_revision: Some(7),
            custody_generation: Some(3),
            claim_evolution: Some(ClaimEvolutionKind::Original),
            claim_identity: None,
            actor_trust: Some("authorized_decision".into()),
        },
        "fixture",
    )
    .unwrap();

    // 3. Date-only, partial, and timezone-less event times stay explicitly typed.
    for (id, ev_time, expected_prec, expected_flag) in [
        (
            "K_DATE_ONLY",
            "2029-12-01",
            TemporalPrecision::DateOnly,
            "event_time_date_only_precision",
        ),
        (
            "K_PARTIAL",
            "2029-12",
            TemporalPrecision::Partial,
            "event_time_partial_precision",
        ),
        (
            "K_AMBIG_TZ",
            "2029-12-01T12:00:00",
            TemporalPrecision::Ambiguous,
            "event_time_ambiguous_timezone",
        ),
    ] {
        let mut entry = add(id, "temporal precision design note");
        entry.title = id;
        entry.merge_key = None;
        add_knowledge(&store, entry).unwrap();
        record_temporal_metadata(
            &store,
            id,
            &KnowledgeTemporalMetadata {
                event_time: Some(ev_time.into()),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
        let ctx = resolve_context(
            &store,
            temp.path(),
            Some("design"),
            None,
            &[],
            Some("2030-01-05T00:00:00Z"),
        )
        .unwrap();
        let rec = ctx.records.iter().find(|r| r.id == id).unwrap();
        assert_eq!(rec.temporal.event_time.as_deref(), Some(ev_time));
        assert_eq!(rec.temporal.event_time_precision, expected_prec);
        assert!(
            rec.temporal
                .uncertainty_flags
                .contains(&expected_flag.to_string()),
            "missing flag {expected_flag} on {id}: {:?}",
            rec.temporal.uncertainty_flags
        );
    }

    let ctx = resolve_context(
        &store,
        temp.path(),
        Some("design"),
        None,
        &[],
        Some("2030-01-05T00:00:00Z"),
    )
    .unwrap();
    let legacy_rec = ctx.records.iter().find(|r| r.id == "K_LEGACY").unwrap();
    assert_eq!(legacy_rec.temporal.event_time, None);
    assert_eq!(
        legacy_rec.temporal.event_time_precision,
        TemporalPrecision::Unknown
    );
    assert_eq!(legacy_rec.temporal.observed_at, None);
    assert!(legacy_rec.temporal.recorded_at.is_some());
    assert_eq!(legacy_rec.temporal.decision_effective_at, None);
    assert_eq!(legacy_rec.temporal.decision_revoked_at, None);
    assert!(
        legacy_rec
            .temporal
            .uncertainty_flags
            .contains(&"event_time_unknown".to_string())
    );

    let fac = ctx.records.iter().find(|r| r.id == "K_FACETED").unwrap();
    assert_eq!(
        fac.temporal.event_time.as_deref(),
        Some("2029-12-20T08:15:00Z")
    );
    assert_eq!(fac.temporal.event_time_precision, TemporalPrecision::Exact);
    assert_eq!(
        fac.temporal.observed_at.as_deref(),
        Some("2029-12-21T09:00:00Z")
    );
    assert!(fac.temporal.recorded_at.is_some());
    assert_ne!(fac.temporal.event_time, fac.temporal.observed_at);
    assert_eq!(
        fac.temporal.source_revision.as_deref(),
        Some("commit:abcdef123456")
    );
    assert_eq!(
        fac.temporal.decision_effective_at.as_deref(),
        Some("2029-12-22T00:00:00Z")
    );
    assert_eq!(
        fac.temporal.decision_revoked_at.as_deref(),
        Some("2035-01-01T00:00:00Z")
    );
    let lin = fac.lineage.as_ref().expect("lineage must be populated");
    assert_eq!(lin.repository.as_deref(), Some("repo:decapod-2051"));
    assert_eq!(lin.stream, events::KNOWLEDGE);
    assert!(lin.sequence >= 1);
    assert!(!lin.event_id.is_empty());
    assert_eq!(lin.source_revision.as_deref(), Some("commit:abcdef123456"));
    assert_eq!(lin.task_revision, Some(7));
    assert_eq!(lin.custody_generation, Some(3));
}

#[test]
fn issue_2051_day1_accepted_day2_untrusted_dispute_day3_revoked_separates_historical_from_current()
{
    let (temp, store) = fixture();

    // Day 1: Authorized human_confirmed decision A accepted.
    let decision_a = crate::plugins::federation::add_node(
        &store,
        "Release deployment policy",
        "decision",
        "notable",
        "human_confirmed",
        "Deploy design A with staged canary",
        "commit:1111aaaa",
        "accepted",
        "root",
        Some("2030-01-01T00:00:00Z"),
        "fixture",
    )
    .unwrap();
    crate::plugins::federation::record_node_temporal_metadata(
        &store,
        &decision_a.id,
        &serde_json::json!({
            "event_time": "2030-01-01T00:00:00Z",
            "observed_at": "2030-01-01T00:05:00Z",
            "source_revision": "commit:1111aaaa",
            "repository": "repo:decapod-2051",
            "task_revision": 1,
            "custody_generation": 1,
        }),
        "fixture",
    )
    .unwrap();

    // Day 2: Untrusted observation disputes Decision A.
    let dispute_obs = crate::plugins::federation::add_node(
        &store,
        "Release deployment policy",
        "observation",
        "background",
        "agent_inferred",
        "Unverified comment claiming canary deployment design failed",
        "cmd:fixture",
        "dispute",
        "root",
        None,
        "fixture",
    )
    .unwrap();
    crate::plugins::federation::record_node_temporal_metadata(
        &store,
        &dispute_obs.id,
        &serde_json::json!({
            "event_time": "2030-01-02T00:00:00Z",
            "observed_at": "2030-01-02T00:10:00Z",
            "source_revision": "commit:1111aaaa",
            "repository": "repo:decapod-2051",
            "actor_trust": "untrusted_observation",
        }),
        "fixture",
    )
    .unwrap();

    // Separate unrelated task scope to confirm zero cross-task disclosure.
    let other_task = crate::plugins::federation::add_node(
        &store,
        "Release deployment policy",
        "decision",
        "notable",
        "human_confirmed",
        "Private other-task canary design secret",
        "cmd:fixture",
        "accepted",
        "task:other-task",
        Some("2030-01-01T00:00:00Z"),
        "fixture",
    )
    .unwrap();
    let _ = other_task;

    // Day 3: Authorized revocation transition removes Decision A's authority.
    crate::plugins::federation::revoke_node_at(
        &store,
        &decision_a.id,
        Some("2030-01-03T00:00:00Z"),
        "Authorized rollback after postmortem",
        "fixture",
    )
    .unwrap();

    let fed_id = format!("federation:{}", decision_a.id);
    let obs_id = format!("federation:{}", dispute_obs.id);

    // Historical query on Day 1.5 ("what was accepted at that time?"):
    // Decision A WAS operative; Day-2 observation had not occurred yet.
    let day1 = resolve_context(
        &store,
        temp.path(),
        Some("canary"),
        Some("task-a"),
        &[],
        Some("2030-01-01T12:00:00Z"),
    )
    .unwrap();
    assert_eq!(day1.evaluation_mode.as_deref(), Some("historical_as_of"));
    assert_eq!(day1.records.len(), 1);
    assert_eq!(day1.records[0].id, fed_id);
    assert_eq!(day1.records[0].status, "active_at_as_of");
    assert_eq!(
        day1.records[0].temporal.decision_effective_at.as_deref(),
        Some("2030-01-01T00:00:00Z")
    );
    assert_eq!(
        day1.records[0].temporal.decision_revoked_at.as_deref(),
        Some("2030-01-03T00:00:00Z")
    );
    assert_eq!(day1.valid_until.as_deref(), Some("1893628800Z"));
    assert!(!serde_json::to_string(&day1).unwrap().contains("other-task"));

    // Historical query on Day 2.5: Decision A STILL takes precedence over Day-2
    // untrusted observation, while the untrusted dispute is visible in audit refs.
    let day2 = resolve_context(
        &store,
        temp.path(),
        Some("canary"),
        Some("task-a"),
        &[],
        Some("2030-01-02T12:00:00Z"),
    )
    .unwrap();
    assert_eq!(day2.records.len(), 1);
    assert_eq!(day2.records[0].id, fed_id);
    assert!(
        day2.historical_references
            .iter()
            .any(|r| r.id == obs_id && r.relation == "disputed_by_untrusted_observation")
    );

    // Day 4 operative context reflects revocation while both Decision A and
    // Day-2 untrusted observation remain distinguishable in historical refs.
    let day4 = resolve_context(
        &store,
        temp.path(),
        Some("canary"),
        Some("task-a"),
        &[],
        Some("2030-01-04T00:00:00Z"),
    )
    .unwrap();
    assert!(day4.records.is_empty());
    assert_eq!(day4.excluded.get("decision_revoked"), Some(&1));
    let rev_ref = day4
        .historical_references
        .iter()
        .find(|r| r.id == fed_id)
        .expect("revoked decision preserved in historical_references");
    assert_eq!(rev_ref.status, "revoked");
    assert_eq!(rev_ref.relation, "revoked_decision");
    assert_eq!(
        rev_ref.temporal.decision_effective_at.as_deref(),
        Some("2030-01-01T00:00:00Z")
    );
    assert_eq!(
        rev_ref.temporal.decision_revoked_at.as_deref(),
        Some("2030-01-03T00:00:00Z")
    );
    assert!(
        day4.historical_references
            .iter()
            .any(|r| r.id == obs_id && r.status == "observation_dispute")
    );
    assert!(!serde_json::to_string(&day4).unwrap().contains("other-task"));
}

#[test]
fn issue_2051_late_retelling_of_old_source_revision_cannot_override_newer_accepted_decision() {
    let (temp, store) = fixture();
    let policy_file = temp.path().join("policy.md");
    std::fs::write(&policy_file, "v1 old policy").unwrap();

    // Day 4 accepted decision.
    let mut accepted = add("K_DAY4_DECISION", "Use synchronous WAL commit design");
    accepted.title = "WAL commit mode";
    accepted.provenance = "commit:4444dddd";
    accepted.merge_key = None;
    add_knowledge(&store, accepted).unwrap();
    record_temporal_metadata(
        &store,
        "K_DAY4_DECISION",
        &KnowledgeTemporalMetadata {
            event_time: Some("2030-01-04T00:00:00Z".into()),
            observed_at: Some("2030-01-04T00:01:00Z".into()),
            source_revision: Some("commit:4444dddd".into()),
            decision_effective_at: Some("2030-01-04T00:00:00Z".into()),
            actor_trust: Some("authorized_decision".into()),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();

    // Day 5 late report retelling a Day 1 event on an older source revision.
    let mut late_report = add("K_DAY5_RETELLING", "Day 1 report claiming async WAL design");
    late_report.title = "WAL commit mode";
    late_report.provenance = "file:policy.md";
    late_report.merge_key = None;
    add_attested_knowledge(&store, temp.path(), late_report, "root").unwrap();
    record_temporal_metadata(
        &store,
        "K_DAY5_RETELLING",
        &KnowledgeTemporalMetadata {
            event_time: Some("2030-01-01T00:00:00Z".into()),
            observed_at: Some("2030-01-05T10:00:00Z".into()),
            source_revision: Some("commit:1111aaaa".into()),
            actor_trust: Some("agent_reported".into()),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();

    // Also mutate policy.md to verify attested source revision mismatch detection
    // on an active attested entry.
    let mut active_file_entry = add("K_FILE_DRIFT", "Read policy design note");
    active_file_entry.title = "Independent file note";
    active_file_entry.provenance = "file:policy.md";
    active_file_entry.merge_key = None;
    add_attested_knowledge(&store, temp.path(), active_file_entry, "root").unwrap();
    std::fs::write(&policy_file, "v2 mutated policy").unwrap();

    let ctx = resolve_context(
        &store,
        temp.path(),
        Some("design"),
        None,
        &[],
        Some("2030-01-06T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(ctx.status, "advisory_knowledge_selected");
    assert!(ctx.conflicts.is_empty());
    assert!(ctx.records.iter().any(|r| r.id == "K_DAY4_DECISION"));
    assert!(!ctx.records.iter().any(|r| r.id == "K_DAY5_RETELLING"));
    assert_eq!(
        ctx.excluded.get("historical_retelling_superseded"),
        Some(&1)
    );

    let retell_ref = ctx
        .historical_references
        .iter()
        .find(|r| r.id == "K_DAY5_RETELLING")
        .expect("late retelling preserved in historical_references");
    assert_eq!(
        retell_ref.temporal.event_time.as_deref(),
        Some("2030-01-01T00:00:00Z")
    );
    assert_eq!(
        retell_ref.temporal.observed_at.as_deref(),
        Some("2030-01-05T10:00:00Z")
    );
    assert_eq!(
        retell_ref.temporal.source_revision.as_deref(),
        Some("commit:1111aaaa")
    );
    assert_eq!(retell_ref.relation, "late_retelling_of_older_event");
    assert!(
        retell_ref
            .temporal
            .uncertainty_flags
            .contains(&"late_retelling_of_older_event".to_string())
    );

    let drifted = ctx.records.iter().find(|r| r.id == "K_FILE_DRIFT").unwrap();
    assert_eq!(drifted.freshness, "source_changed_since_write");
    assert!(
        drifted
            .temporal
            .uncertainty_flags
            .contains(&"source_revision_mismatch".to_string())
    );
}

#[test]
fn issue_2051_repeated_allegation_correction_and_recurrence_have_distinct_identity_and_authority() {
    let (temp, store) = fixture();

    // 1. Repeated allegation: 3 reports of the same Day-1 incident -> deduplicated,
    //    frequency never upgrades authority or provenance_class.
    for (id, obs_ts) in [
        ("K_ALLEG_1", "2030-01-01T01:00:00Z"),
        ("K_ALLEG_2", "2030-01-01T02:00:00Z"),
        ("K_ALLEG_3", "2030-01-01T03:00:00Z"),
    ] {
        let mut entry = add(id, "Reported timeout incident during sync");
        entry.title = "Sync timeout report";
        entry.claim_id = Some("claim-sync-timeout");
        entry.merge_key = None;
        add_knowledge(&store, entry).unwrap();
        record_temporal_metadata(
            &store,
            id,
            &KnowledgeTemporalMetadata {
                event_time: Some("2030-01-01T00:30:00Z".into()),
                observed_at: Some(obs_ts.into()),
                source_revision: Some("commit:aaaa1111".into()),
                claim_evolution: Some(ClaimEvolutionKind::RepeatedAllegation),
                claim_identity: Some("incident:sync-timeout:2030-01-01".into()),
                ..Default::default()
            },
            "fixture",
        )
        .unwrap();
    }

    // 2. Distinct recurrence on Day 5: separate auditable identity & event_time,
    //    does not overwrite Day-1 event_time or upgrade authority.
    let mut recurrence = add("K_RECURRENCE", "Second timeout incident on new revision");
    recurrence.title = "Sync timeout recurrence";
    recurrence.claim_id = Some("claim-sync-timeout");
    recurrence.merge_key = None;
    add_knowledge(&store, recurrence).unwrap();
    record_temporal_metadata(
        &store,
        "K_RECURRENCE",
        &KnowledgeTemporalMetadata {
            event_time: Some("2030-01-05T04:00:00Z".into()),
            observed_at: Some("2030-01-05T04:05:00Z".into()),
            source_revision: Some("commit:bbbb2222".into()),
            claim_evolution: Some(ClaimEvolutionKind::DistinctRecurrence),
            ..Default::default()
        },
        "fixture",
    )
    .unwrap();

    // 3. Explicit correction superseding an earlier note.
    let mut old_note = add("K_ORIG_NOTE", "Initial timeout threshold 5s");
    old_note.title = "Timeout threshold";
    old_note.merge_key = None;
    add_knowledge(&store, old_note).unwrap();
    let mut fix_note = add("K_CORR_NOTE", "Corrected timeout threshold 15s");
    fix_note.title = "Timeout threshold";
    fix_note.merge_key = None;
    supersede_knowledge(&store, fix_note, "root", "K_ORIG_NOTE").unwrap();

    let ctx = resolve_context(
        &store,
        temp.path(),
        Some("timeout"),
        None,
        &[],
        Some("2030-01-06T00:00:00Z"),
    )
    .unwrap();
    assert_eq!(ctx.status, "advisory_knowledge_selected");
    assert_eq!(
        ctx.excluded.get("repeated_allegation_deduplicated"),
        Some(&2)
    );

    let alleg = ctx
        .records
        .iter()
        .find(|r| r.id == "K_ALLEG_1")
        .expect("canonical repeated allegation retained");
    assert_eq!(alleg.allegation_count, 3);
    assert_eq!(alleg.authority, "advisory_below_current_intent_and_policy");
    assert_eq!(alleg.provenance_class, "recorded_source_unverified");
    assert_eq!(
        alleg.temporal.event_time.as_deref(),
        Some("2030-01-01T00:30:00Z")
    );

    let recur = ctx
        .records
        .iter()
        .find(|r| r.id == "K_RECURRENCE")
        .expect("distinct recurrence retained separately");
    assert_eq!(
        recur.claim_evolution,
        ClaimEvolutionKind::DistinctRecurrence
    );
    assert_eq!(
        recur.temporal.event_time.as_deref(),
        Some("2030-01-05T04:00:00Z")
    );
    assert_eq!(recur.authority, "advisory_below_current_intent_and_policy");

    let corr = ctx
        .records
        .iter()
        .find(|r| r.id == "K_CORR_NOTE")
        .expect("explicit correction active");
    assert_eq!(corr.claim_evolution, ClaimEvolutionKind::Correction);
    assert_eq!(corr.supersedes_id.as_deref(), Some("K_ORIG_NOTE"));

    let dup_refs: Vec<_> = ctx
        .historical_references
        .iter()
        .filter(|r| r.relation == "repeated_allegation_deduplicated")
        .collect();
    assert_eq!(dup_refs.len(), 2);
    assert_ne!(
        dup_refs[0].lineage.as_ref().unwrap().event_id,
        dup_refs[1].lineage.as_ref().unwrap().event_id
    );
}
