//! Fail-closed inventory and runtime catalog conformance checks on source-controlled logical schema.
use decapod::core::{
    action_admission, cloud_parity_matrix, db, db::Connection, events, migration, obligation,
    schemas, storage_compaction, storage_scope, todo,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn canonical_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for key in keys {
                sorted.insert(key.clone(), canonical_json_value(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_json_value).collect()),
        other => other.clone(),
    }
}

fn compute_inventory_digest(contract: &Value) -> String {
    let mut stripped = contract.as_object().expect("contract root object").clone();
    stripped.remove("inventory_digest");
    let canonical = canonical_json_value(&Value::Object(stripped));
    let bytes = serde_json::to_vec(&canonical).expect("canonical contract serialization");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn initialize_full_runtime_catalog(scratch_root: &std::path::Path) -> std::path::PathBuf {
    let decapod_root = scratch_root.join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();

    // Run migration fold first (as on fresh repository startup) so plugin initializers
    // then establish the complete post-migration runtime schema including health_cache & summaries.
    todo::initialize_todo_db(&data).unwrap();
    migration::check_and_migrate(&decapod_root).unwrap();

    // Initialize active local subsystems.
    todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::health::initialize_health_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    {
        decapod::plugins::decide::initialize_decide_db(&data).unwrap();
        decapod::plugins::cron::initialize_cron_db(&data).unwrap();
        decapod::plugins::reflex::initialize_reflex_db(&data).unwrap();
        decapod::plugins::lcm::initialize_lcm_db(&data).unwrap();
        decapod::plugins::aptitude::initialize_aptitude_db(&data).unwrap();
        decapod::plugins::archive::initialize_archive_db(&data).unwrap();
        decapod::plugins::feedback::initialize_feedback_db(&data).unwrap();
    }
    decapod::plugins::policy::initialize_policy_db(&data).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    db::initialize_knowledge_db(&data).unwrap();

    // Ensure repository_scope, events + legacy_event_imports + triggers, lazy causal_graph tables, and compaction tables.
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
        decapod::core::causal_graph::ensure_causal_graph_tables(&conn).unwrap();
    }
    storage_compaction::compact_datastore_lossless(&data, false, false).unwrap();

    // Exercise the live lazy request_dedupe initializer via kernel action admission.
    let ctx = action_admission::KernelCustodyContext {
        project_root: scratch_root.to_path_buf(),
        store_root: data.clone(),
        agent_id: "contract-audit".to_string(),
        active_session_token: None,
        task_id: None,
        now_epoch: 1_796_000_000,
    };
    let _ = action_admission::execute_mediated_workspace_write(
        &ctx,
        "audit_probe.txt",
        "probe",
        "initialize lazy request_dedupe table for schema audit",
        None,
    );

    data
}

#[test]
fn logical_schema_inventory_is_structurally_valid_and_matches_runtime_core() {
    let contract: Value = serde_json::from_str(include_str!(
        "../docs/datastore-v2/logical_contract_v1.json"
    ))
    .expect("reviewed JSON contract");
    assert_eq!(contract["schema"], "decapod.logical-storage-inventory.v1");
    assert_eq!(
        contract["status"],
        "local_runtime_catalog_verified_remote_postgres_catalog_pending"
    );
    let contract_release = contract["release"].as_str().expect("contract release");
    let pinned_sha = contract["pinned_source_sha"]
        .as_str()
        .expect("pinned_source_sha");
    // This tuple identifies the source and release that qualified the inventory.
    assert_eq!(
        (contract_release, pinned_sha),
        ("0.194.1", "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261"),
        "release-bound inventory must identify its reviewed source"
    );
    assert_eq!(pinned_sha.len(), 40);
    assert!(pinned_sha.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(contract["abi_version"], "decapod.logical_storage_abi.v1");
    assert_eq!(
        contract["storage_format_version"],
        schemas::STORAGE_FORMAT_VERSION
    );
    assert_eq!(
        contract["storage_min_reader_version"],
        schemas::STORAGE_MIN_READER_VERSION
    );
    assert_eq!(
        contract["storage_min_writer_version"],
        schemas::STORAGE_MIN_WRITER_VERSION
    );
    assert_eq!(
        contract["schema_versions"]["todo"],
        schemas::TODO_SCHEMA_VERSION
    );
    assert_eq!(
        contract["schema_versions"]["events_storage"],
        schemas::EVENTS_STORAGE_VERSION
    );
    assert_eq!(
        contract["schema_versions"]["memory"],
        schemas::MEMORY_SCHEMA_VERSION
    );
    assert_eq!(
        contract["schema_versions"]["federation"],
        schemas::FEDERATION_SCHEMA_VERSION
    );
    assert_eq!(
        contract["schema_versions"]["decide"],
        schemas::DECIDE_SCHEMA_VERSION
    );
    assert_eq!(
        contract["inventory_digest"].as_str(),
        Some(compute_inventory_digest(&contract).as_str()),
        "logical_contract_v1.json inventory_digest mismatch — recompute canonical SHA-256"
    );
    assert_eq!(
        contract["qualification_boundary"]["new_graph_db_introduced"],
        Value::Bool(false)
    );
    assert_eq!(
        contract["qualification_boundary"]["new_event_store_introduced"],
        Value::Bool(false)
    );
    assert_eq!(
        contract["qualification_boundary"]["fifth_invariant_introduced"],
        Value::Bool(false)
    );

    // Keep reviewed JSON limits exactly aligned with runtime storage_contracts::contract_manifest().
    let runtime_manifest = decapod::core::storage_contracts::contract_manifest();
    let limits = &contract["field_contracts"]["limits"];
    assert_eq!(
        limits["id_bytes"],
        runtime_manifest["field_classes"]["id"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["digest_bytes"],
        runtime_manifest["field_classes"]["digest"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["principal_bytes"],
        runtime_manifest["field_classes"]["principal"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["repository_id_bytes"],
        runtime_manifest["field_classes"]["repository_id"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["stream_bytes"],
        runtime_manifest["field_classes"]["stream"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["event_type_bytes"],
        runtime_manifest["field_classes"]["event_type"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["timestamp_bytes"],
        runtime_manifest["field_classes"]["timestamp"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["enum_token_bytes"],
        runtime_manifest["field_classes"]["enum_token"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["category_bytes"],
        runtime_manifest["field_classes"]["category_or_component"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["tag_bytes"],
        runtime_manifest["field_classes"]["tag"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["title_bytes"],
        runtime_manifest["field_classes"]["title"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["scope_bytes"],
        runtime_manifest["field_classes"]["scope"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["path_or_ref_bytes"],
        runtime_manifest["field_classes"]["path_or_ref"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["description_bytes"],
        runtime_manifest["field_classes"]["description_or_notes"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["proof_plan_bytes"],
        runtime_manifest["field_classes"]["proof_plan_json"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["verification_artifacts_bytes"],
        runtime_manifest["field_classes"]["verification_artifacts_json"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["body_prose_bytes"],
        runtime_manifest["field_classes"]["body_prose"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["event_payload_bytes"],
        runtime_manifest["field_classes"]["event_payload_json"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["transfer_event_payload_bytes"],
        runtime_manifest["field_classes"]["transfer_event_payload_json"]["max_utf8_bytes"]
    );
    assert_eq!(
        limits["json_max_depth"],
        runtime_manifest["field_classes"]["event_payload_json"]["max_json_depth"]
    );
    assert_eq!(
        limits["tags_per_task"],
        runtime_manifest["collection_bounds"]["tags_per_task"]
    );
    assert_eq!(
        limits["owners_per_task"],
        runtime_manifest["collection_bounds"]["owners_per_task"]
    );
    assert_eq!(
        limits["dependencies_per_task"],
        runtime_manifest["collection_bounds"]["dependencies_per_task"]
    );
    assert_eq!(
        limits["evidence_refs_per_record"],
        runtime_manifest["collection_bounds"]["evidence_refs_per_record"]
    );
    assert_eq!(
        contract["field_contracts"]["sql_boundary_parity"],
        runtime_manifest["sql_boundary_parity"]
    );

    let tables = contract["tables"].as_array().expect("tables");
    let mut contract_names = BTreeSet::new();
    let mut entity_kinds = BTreeSet::new();
    let mixed_tables: BTreeSet<&str> = [
        "meta",
        "agents",
        "tasks",
        "task_verification",
        "request_dedupe",
        "events",
    ]
    .into_iter()
    .collect();

    for table in tables {
        let name = table["logical_name"].as_str().expect("table name");
        assert!(
            contract_names.insert(name.to_string()),
            "duplicate table {name}"
        );
        assert!(
            table["authority"]
                .as_str()
                .is_some_and(|x| x != "unclassified"),
            "unclassified authority: {name}"
        );
        let columns = table["columns"].as_array().expect("columns");
        let declared: BTreeSet<&str> = columns
            .iter()
            .map(|column| column["name"].as_str().expect("column name"))
            .collect();
        assert_eq!(declared.len(), columns.len(), "duplicate field in {name}");
        for key in table["primary_key"].as_array().expect("primary key") {
            assert!(
                declared.contains(key.as_str().expect("key name")),
                "{name}: invalid PK"
            );
        }
        for fk in table["foreign_keys"].as_array().expect("foreign keys") {
            let target = fk["ref_table"].as_str().expect("reference");
            assert!(
                tables.iter().any(|t| t["logical_name"] == target),
                "{name}: unknown FK target {target}"
            );
        }

        // Validate semantic entity descriptors.
        let semantic = table["semantic"]
            .as_object()
            .unwrap_or_else(|| panic!("{name}: missing semantic entity descriptor"));
        let entity_kind = semantic["entity_kind"]
            .as_str()
            .expect("semantic.entity_kind");
        assert!(
            entity_kinds.insert(entity_kind.to_string()),
            "duplicate entity_kind {entity_kind}"
        );
        assert!(
            semantic["scope_kind"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{name}: missing scope_kind"
        );
        assert_eq!(
            semantic["key_columns"], table["primary_key"],
            "{name}: semantic.key_columns must match primary_key"
        );
        assert_eq!(
            semantic["authority_class"], table["authority"],
            "{name}: semantic.authority_class must match table authority"
        );
        let overrides = semantic["field_authority_overrides"]
            .as_object()
            .expect("field_authority_overrides");
        if mixed_tables.contains(name) {
            assert!(
                !overrides.is_empty(),
                "{name}: mixed-semantics table must declare per-field authority overrides"
            );
        }
        assert!(
            semantic["codec"]["encoding"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{name}: missing codec.encoding"
        );
        assert!(
            semantic["temporal_and_revision_coordinates"].is_array(),
            "{name}: missing temporal_and_revision_coordinates"
        );
        assert!(
            semantic["visibility_and_redaction_policy"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{name}: missing visibility_and_redaction_policy"
        );
        let read_ops = semantic["supported_read_operations"]
            .as_array()
            .expect("supported_read_operations");
        assert!(
            !read_ops.is_empty(),
            "{name}: supported_read_operations must be non-empty"
        );
    }

    // Initialize every active + lazy runtime table in a fresh SQLite datastore and verify exact catalog equality.
    let scratch = tempfile::tempdir().unwrap();
    let data = initialize_full_runtime_catalog(scratch.path());
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();

    let runtime_tables: BTreeSet<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    #[cfg(feature = "legacy-bundled-plugins")]
    assert_eq!(
        runtime_tables, contract_names,
        "live initialized SQLite table catalog must match logical_contract_v1.json exactly"
    );
    #[cfg(not(feature = "legacy-bundled-plugins"))]
    {
        assert!(
            runtime_tables.is_subset(&contract_names),
            "slim kernel SQLite tables must be a strict subset of logical_contract_v1.json; unexpected: {:?}",
            runtime_tables
                .difference(&contract_names)
                .collect::<Vec<_>>()
        );
        let omitted: BTreeSet<String> = contract_names
            .difference(&runtime_tables)
            .cloned()
            .collect();
        let expected_extracted: BTreeSet<String> = [
            "cron_jobs",
            "originals_index",
            "reflexes",
            "summaries",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            omitted, expected_extracted,
            "slim kernel should omit only the extracted optional-plugin tables"
        );
    }

    for table in tables {
        let name = table["logical_name"].as_str().unwrap();
        #[cfg(not(feature = "legacy-bundled-plugins"))]
        if !runtime_tables.contains(name) {
            continue;
        }

        // 1. Exact PRAGMA table_info verification: column names, types, not_null, pk_ordinal, default_sql.
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info(\"{name}\")"))
            .unwrap();
        let observed_cols: Vec<(String, String, bool, i64, Option<String>)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let declared_cols: Vec<(String, String, bool, i64, Option<String>)> = table["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["name"].as_str().unwrap().to_string(),
                    c["sqlite_type"].as_str().unwrap().to_string(),
                    c["not_null"].as_bool().unwrap(),
                    c["pk_ordinal"].as_i64().unwrap(),
                    c["default_sql"].as_str().map(str::to_string),
                )
            })
            .collect();
        assert_eq!(
            observed_cols, declared_cols,
            "{name}: PRAGMA table_info drift (name, type, not_null, pk_ordinal, default_sql)"
        );

        let mut pk_pairs: Vec<(i64, String)> = observed_cols
            .iter()
            .filter(|(_, _, _, pk, _)| *pk > 0)
            .map(|(col, _, _, pk, _)| (*pk, col.clone()))
            .collect();
        pk_pairs.sort_by_key(|(pk, _)| *pk);
        let observed_pk: Vec<String> = pk_pairs.into_iter().map(|(_, col)| col).collect();
        let declared_pk: Vec<String> = table["primary_key"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(observed_pk, declared_pk, "{name}: primary key drift");

        // 2. Exact PRAGMA foreign_key_list verification.
        type ForeignKeyGroup = (String, String, Vec<(i64, String, String)>);
        let mut fk_stmt = conn
            .prepare(&format!("PRAGMA foreign_key_list(\"{name}\")"))
            .unwrap();
        let mut fk_groups: BTreeMap<i64, ForeignKeyGroup> = BTreeMap::new();
        let fk_rows = fk_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .unwrap();
        for row in fk_rows {
            let (id, seq, ref_table, from_col, to_col, on_delete) = row.unwrap();
            let norm_del = on_delete.to_ascii_lowercase().replace(' ', "_");
            fk_groups
                .entry(id)
                .or_insert_with(|| (ref_table, norm_del, Vec::new()))
                .2
                .push((seq, from_col, to_col));
        }
        let mut observed_fks: BTreeSet<(Vec<String>, String, Vec<String>, String)> =
            BTreeSet::new();
        for (_id, (ref_table, on_delete, mut cols)) in fk_groups {
            cols.sort_by_key(|(seq, _, _)| *seq);
            let from: Vec<String> = cols.iter().map(|(_, f, _)| f.clone()).collect();
            let to: Vec<String> = cols.iter().map(|(_, _, t)| t.clone()).collect();
            observed_fks.insert((from, ref_table, to, on_delete));
        }
        let declared_fks: BTreeSet<(Vec<String>, String, Vec<String>, String)> =
            table["foreign_keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|fk| {
                    (
                        fk["from"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_str().unwrap().to_string())
                            .collect(),
                        fk["ref_table"].as_str().unwrap().to_string(),
                        fk["ref_columns"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_str().unwrap().to_string())
                            .collect(),
                        fk["on_delete"].as_str().unwrap().to_string(),
                    )
                })
                .collect();
        assert_eq!(observed_fks, declared_fks, "{name}: foreign key drift");

        // 3. Exact PRAGMA index_list + index_info + UNIQUE constraint + partial WHERE predicate verification.
        let mut idx_stmt = conn
            .prepare(&format!("PRAGMA index_list(\"{name}\")"))
            .unwrap();
        let idx_rows: Vec<(String, bool, String, bool)> = idx_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)? != 0,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();

        let mut observed_explicit_indexes: BTreeMap<String, (Vec<String>, bool, bool)> =
            BTreeMap::new();
        let mut observed_uniques: BTreeSet<Vec<String>> = BTreeSet::new();
        for (idx_name, unique, origin, partial) in idx_rows {
            let mut info_stmt = conn
                .prepare(&format!("PRAGMA index_info(\"{idx_name}\")"))
                .unwrap();
            let mut idx_cols: Vec<(i64, String)> = info_stmt
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(2)?))
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            idx_cols.sort_by_key(|(seqno, _)| *seqno);
            let cols: Vec<String> = idx_cols.into_iter().map(|(_, col)| col).collect();
            if origin == "c" {
                observed_explicit_indexes.insert(idx_name, (cols.clone(), unique, partial));
            }
            if unique && (origin == "u" || origin == "c") {
                observed_uniques.insert(cols);
            }
        }

        let mut declared_explicit_indexes: BTreeMap<String, (Vec<String>, bool, bool)> =
            BTreeMap::new();
        for idx in table["indexes"].as_array().unwrap() {
            let idx_name = idx["name"].as_str().unwrap().to_string();
            let cols: Vec<String> = idx["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let unique = idx["unique"].as_bool().unwrap();
            let partial = idx.get("partial").and_then(Value::as_bool).unwrap_or(false);
            if partial {
                let expected_where = idx["where_sql"].as_str().expect("partial index where_sql");
                let ddl: String = conn
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type='index' AND name=?1",
                        [&idx_name],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert!(
                    ddl.contains(expected_where),
                    "{name}.{idx_name}: partial WHERE predicate mismatch in DDL: {ddl}"
                );
            }
            declared_explicit_indexes.insert(idx_name, (cols, unique, partial));
        }
        assert_eq!(
            observed_explicit_indexes, declared_explicit_indexes,
            "{name}: runtime index catalog drift"
        );

        let declared_uniques: BTreeSet<Vec<String>> = table["unique"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| {
                u.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect()
            })
            .collect();
        assert_eq!(
            observed_uniques, declared_uniques,
            "{name}: UNIQUE constraint set drift"
        );
    }

    // 4. Exact live SQLite trigger verification.
    let observed_triggers: BTreeSet<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='trigger' ORDER BY name")
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let declared_triggers: BTreeSet<String> = contract["sqlite_triggers"]
        .as_array()
        .expect("sqlite_triggers")
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        observed_triggers, declared_triggers,
        "live SQLite write-boundary triggers must match logical_contract_v1.json"
    );

    // 5. Typed directed multigraph relationship descriptors validation.
    let valid_bases: BTreeSet<&str> = [
        "explicit_fk",
        "validated_ref",
        "recorded_assertion",
        "advisory_link",
        "witnessed_effect",
    ]
    .into_iter()
    .collect();
    let rels = contract["relationships"].as_array().expect("relationships");
    assert!(rels.len() >= 15);
    let mut rel_ids = BTreeSet::new();
    for rel in rels {
        let id = rel["id"].as_str().expect("rel id");
        assert!(rel_ids.insert(id), "duplicate relationship id {id}");
        let from_table = rel["from_table"].as_str().expect("from_table");
        let to_table = rel["to_table"].as_str().expect("to_table");
        assert!(
            contract_names.contains(from_table),
            "{id}: unknown from_table {from_table}"
        );
        assert!(
            to_table == "*" || contract_names.contains(to_table),
            "{id}: unknown to_table {to_table}"
        );
        let basis = rel["relationship_basis"]
            .as_str()
            .expect("relationship_basis");
        assert!(
            valid_bases.contains(basis),
            "{id}: invalid relationship_basis {basis}"
        );
        assert_eq!(
            rel["cross_namespace_auto_link"],
            Value::Bool(false),
            "{id}: cross-namespace auto-linking must be forbidden"
        );
        let td = rel["traversal_directionality"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: missing traversal_directionality"));
        assert!(
            matches!(
                td,
                "reverse_traversable" | "directional_only" | "unsupported"
            ),
            "{id}: invalid traversal_directionality {td}"
        );
        assert!(
            rel["granularity"].as_str().is_some_and(|s| !s.is_empty()),
            "{id}: missing granularity"
        );
        assert!(
            rel["effective_time_coordinate"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{id}: missing effective_time_coordinate"
        );
        assert!(
            rel["pagination_coverage_disclosure"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{id}: missing pagination_coverage_disclosure"
        );
    }
    assert_eq!(
        rels.iter()
            .find(|r| r["id"] == "task_dependency_resolved_fk")
            .unwrap()["relationship_basis"],
        "explicit_fk"
    );
    assert_eq!(
        rels.iter()
            .find(|r| r["id"] == "task_depends_on_authored_ref")
            .unwrap()["relationship_basis"],
        "recorded_assertion"
    );
    assert_eq!(
        rels.iter()
            .find(|r| r["id"] == "obligation_dependency_edge")
            .unwrap()["relationship_basis"],
        "explicit_fk"
    );
    assert_eq!(
        rels.iter()
            .find(|r| r["id"] == "federation_node_edge_advisory")
            .unwrap()["relationship_basis"],
        "advisory_link"
    );

    // 6. Non-DB authoritative artifacts, machine-private exclusions, and canonical paths.
    let artifacts = contract["non_db_artifacts_and_exclusions"]["authoritative_artifacts"]
        .as_array()
        .expect("authoritative_artifacts");
    let artifact_ids: BTreeSet<&str> = artifacts
        .iter()
        .map(|a| a["artifact_id"].as_str().unwrap())
        .collect();
    for required_art in [
        "governance_document",
        "project_config",
        "living_specs_and_manifest",
        "action_admission_durable_records",
        "observe_read_only_projections",
    ] {
        assert!(
            artifact_ids.contains(required_art),
            "missing non-DB artifact descriptor {required_art}"
        );
    }
    let exclusions = contract["non_db_artifacts_and_exclusions"]["machine_private_exclusions"]
        .as_array()
        .expect("machine_private_exclusions");
    let exclusion_ids: BTreeSet<&str> = exclusions
        .iter()
        .map(|e| e["exclusion_id"].as_str().unwrap())
        .collect();
    assert!(exclusion_ids.contains("cloud_sessions"));
    assert!(exclusion_ids.contains("workspace_leases"));

    let paths = contract["canonical_relationship_paths"]
        .as_array()
        .expect("canonical_relationship_paths");
    let path_ids: BTreeSet<&str> = paths
        .iter()
        .map(|p| p["path_id"].as_str().unwrap())
        .collect();
    for required_path in [
        "intent_to_proof_lifecycle",
        "decision_and_supersession",
        "advisory_context_graph",
        "historical_evidence_after_workspace_retirement",
        "supervisory_reentry_delta",
        "source_led_reverse_provenance_2394",
        "adopted_decision_reverse_trace_2494",
    ] {
        assert!(
            path_ids.contains(required_path),
            "missing canonical relationship path {required_path}"
        );
    }

    // Verify Dec 17 #2277 / #2494 5-step adopted-decision reverse chain & unsupported hops.
    let decision_path = paths
        .iter()
        .find(|p| p["path_id"] == "adopted_decision_reverse_trace_2494")
        .expect("adopted_decision_reverse_trace_2494 path");
    assert_eq!(decision_path["starts_without_task_ids"], Value::Bool(true));
    let step_nodes: Vec<&str> = decision_path["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|s| s["node"].as_str().unwrap())
        .collect();
    assert_eq!(
        step_nodes,
        vec![
            "external_source_version",
            "retrieval",
            "explicit_repository_adoption",
            "bound_check",
            "dependent_obligation",
        ]
    );
    assert!(
        !decision_path["unsupported_hops"]
            .as_array()
            .expect("unsupported_hops")
            .is_empty()
    );
    assert_eq!(
        decision_path["pagination_and_coverage_contract"]["empty_partial_page_concludes_no_dependents"],
        Value::Bool(false)
    );
    let source_path = paths
        .iter()
        .find(|p| p["path_id"] == "source_led_reverse_provenance_2394")
        .expect("source_led_reverse_provenance_2394 path");
    assert_eq!(source_path["starts_without_task_ids"], Value::Bool(true));
    assert!(
        !source_path["unsupported_hops"]
            .as_array()
            .expect("source unsupported_hops")
            .is_empty()
    );

    // 6b. Verify #2277 Phase 2 read-side semantic observation operation coverage matches runtime allowlist 1-to-1.
    let read_side = contract["read_side_observation_operations"]
        .as_object()
        .expect("missing Phase 2 read_side_observation_operations section");
    assert_eq!(
        read_side["schema_version"],
        "decapod.read-side-observation-coverage.v1"
    );
    assert_eq!(
        read_side["blanket_cloud_parity_claimed"],
        Value::Bool(false)
    );
    let read_side_ops = read_side["operations"]
        .as_array()
        .expect("read_side_observation_operations.operations");
    let contract_observe_ops: BTreeSet<String> = read_side_ops
        .iter()
        .map(|o| {
            let op_id = o["operation_id"]
                .as_str()
                .expect("operation_id")
                .to_string();
            assert_eq!(
                o["read_only"],
                Value::Bool(true),
                "{op_id} must be read_only"
            );
            assert_eq!(
                o["authoritative"],
                Value::Bool(false),
                "{op_id} must be non-authoritative"
            );
            assert_eq!(
                o["session_required"],
                Value::Bool(false),
                "{op_id} must not require a mutating session"
            );
            assert_eq!(
                o["local_support"], "implemented_operational",
                "{op_id} must record local_support"
            );
            assert_ne!(
                o["cloud_support"], "implemented_operational",
                "{op_id} must not overclaim hosted operational parity without verified hosted proof"
            );
            for tbl in o["canonical_tables_read"]
                .as_array()
                .expect("canonical_tables_read")
            {
                let tbl_name = tbl.as_str().expect("table name");
                assert!(
                    contract_names.contains(tbl_name),
                    "{op_id} references unknown canonical table {tbl_name}"
                );
            }
            op_id
        })
        .collect();
    let runtime_observe_ops: BTreeSet<String> =
        decapod::core::observability_projections::ALLOWLISTED_OBSERVE_RPC_OPS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
    assert_eq!(
        contract_observe_ops, runtime_observe_ops,
        "read_side_observation_operations must match ALLOWLISTED_OBSERVE_RPC_OPS 1-to-1"
    );

    // 7. Cross-check local_cloud_coverage_matrix against live core::cloud_parity_matrix.
    let matrix = cloud_parity_matrix::build_parity_matrix();
    assert!(!matrix.summary.blanket_parity_claimed);
    for op in &matrix.operations {
        assert!(
            !op.local_carrier.contains(".decapod/data/todo.db"),
            "stale todo.db local_carrier in cloud_parity_matrix for {}",
            op.operation_id
        );
    }
    let contract_supported: BTreeSet<String> =
        contract["local_cloud_coverage_matrix"]["supported_operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["operation_id"].as_str().unwrap().to_string())
            .collect();
    let runtime_supported: BTreeSet<String> = matrix
        .operations
        .iter()
        .map(|o| o.operation_id.clone())
        .collect();
    assert_eq!(
        contract_supported, runtime_supported,
        "local_cloud_coverage_matrix supported_operations drift"
    );
    let contract_unsupported: BTreeSet<String> =
        contract["local_cloud_coverage_matrix"]["unsupported_cloud_operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
    let runtime_unsupported: BTreeSet<String> = matrix
        .unsupported_cloud_operations
        .iter()
        .map(|o| o.operation_id.clone())
        .collect();
    assert_eq!(
        contract_unsupported, runtime_unsupported,
        "local_cloud_coverage_matrix unsupported_cloud_operations drift"
    );
}

#[test]
fn write_admission_enforces_utf8_byte_bounds_nul_freedom_json_depth_and_collection_limits() {
    use decapod::core::{events, storage_contracts};
    #[cfg(feature = "legacy-bundled-plugins")]
    use decapod::plugins::aptitude;
    use serde_json::json;

    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    #[cfg(feature = "legacy-bundled-plugins")]
    aptitude::initialize_aptitude_db(&data).unwrap();

    // 1. Multi-byte UTF-8 boundary: 256 4-byte scalars = 1024 UTF-8 bytes (exact MAX_TITLE_BYTES)
    let exact_title = "🦀".repeat(256);
    assert_eq!(exact_title.len(), storage_contracts::MAX_TITLE_BYTES);
    let ok_task = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: exact_title.clone(),
            description: "bounded multibyte check".into(),
            priority: "high".into(),
            tags: "utf8,contract".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .expect("exact 1024 UTF-8 byte title must pass without truncation");
    let task_id = ok_task["id"].as_str().unwrap().to_owned();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let stored_title: String = conn
        .query_row("SELECT title FROM tasks WHERE id = ?1", [&task_id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(stored_title, exact_title);

    // 1025 UTF-8 bytes (257 chars << 1024 chars, but > 1024 UTF-8 bytes) must fail closed.
    let over_title = format!("{exact_title}a");
    let err = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: over_title,
            description: String::new(),
            priority: "medium".into(),
            tags: String::new(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{err}"
    );

    // 2. Embedded NUL (0x00) rejection across task, comment, event value/key, and aptitude prompt.
    let nul_task_err = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "bad\0title".into(),
            description: String::new(),
            priority: "medium".into(),
            tags: String::new(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap_err();
    assert!(nul_task_err.to_string().contains("NUL"));

    let nul_comment_err = todo::comment_task(&data, &task_id, "comment\0nul").unwrap_err();
    assert!(nul_comment_err.to_string().contains("NUL"));

    let nul_val_err = events::append_on_conn(
        &conn,
        "todo",
        &json!({"event_id": "nul-val", "event_type": "task.comment", "actor": "tester", "payload": {"note": "a\0b"}}),
    )
    .unwrap_err();
    assert!(nul_val_err.to_string().contains("NUL"));

    let nul_key_err = events::append_on_conn(
        &conn,
        "todo",
        &json!({"event_id": "nul-key", "event_type": "task.comment", "actor": "tester", "payload": {"bad\0key": "ok"}}),
    )
    .unwrap_err();
    assert!(nul_key_err.to_string().contains("NUL"));

    #[cfg(feature = "legacy-bundled-plugins")]
    {
        let store = decapod::core::store::Store {
            kind: decapod::core::store::StoreKind::Repo,
            root: data.clone(),
        };
        let nul_prompt_err =
            aptitude::add_agent_prompt(&store, "git_commit", "prompt\0body", Some(50)).unwrap_err();
        assert!(nul_prompt_err.to_string().contains("NUL"));
    }

    // 3. JSON nesting depth > MAX_JSON_DEPTH rejected in verification and event append.
    let mut deep = json!("leaf");
    for _ in 0..(storage_contracts::MAX_JSON_DEPTH + 2) {
        deep = json!({"n": deep});
    }
    let deep_str = serde_json::to_string(&deep).unwrap();
    let ver_err = storage_contracts::validate_verification_write(
        &task_id,
        "[]",
        Some(&deep_str),
        Some("passed"),
        None,
    )
    .unwrap_err();
    assert!(ver_err.to_string().contains("JSON nesting depth"));

    let ev_depth_err = events::append_on_conn(
        &conn,
        "todo",
        &json!({"event_id": "deep-ev", "event_type": "task.comment", "actor": "tester", "payload": deep}),
    )
    .unwrap_err();
    assert!(ev_depth_err.to_string().contains("JSON nesting depth"));

    // 4. Collection cardinality bounds (tags > 64, owners > 32, dependencies > 128).
    let too_many_tags = (0..=storage_contracts::MAX_TAGS_PER_TASK)
        .map(|i| format!("t{i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(
        todo::add_task(
            &data,
            &todo::TodoCommand::Add {
                title: "tags".into(),
                description: String::new(),
                priority: "low".into(),
                tags: too_many_tags,
                owner: String::new(),
                due: None,
                r#ref: String::new(),
                scope: "root".into(),
                dir: Some(scratch.path().to_string_lossy().into_owned()),
                depends_on: String::new(),
                blocks: String::new(),
                parent: None,
                one_shot: 0,
            },
        )
        .is_err()
    );

    let too_many_owners = (0..=storage_contracts::MAX_OWNERS_PER_TASK)
        .map(|i| format!("owner-{i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(todo::edit_task(&data, &task_id, None, None, Some(&too_many_owners), None,).is_err());

    let too_many_deps = (0..=storage_contracts::MAX_DEPENDENCIES_PER_TASK)
        .map(|i| format!("dep_{i:04}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(
        todo::add_task(
            &data,
            &todo::TodoCommand::Add {
                title: "deps".into(),
                description: String::new(),
                priority: "low".into(),
                tags: String::new(),
                owner: String::new(),
                due: None,
                r#ref: String::new(),
                scope: "root".into(),
                dir: Some(scratch.path().to_string_lossy().into_owned()),
                depends_on: too_many_deps,
                blocks: String::new(),
                parent: None,
                one_shot: 0,
            },
        )
        .is_err()
    );
}

#[test]
fn historical_oversized_task_field_remains_losslessly_readable_and_patchable_on_unrelated_columns()
{
    use decapod::core::storage_contracts;

    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let created = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Legacy task".into(),
            description: "initial".into(),
            priority: "medium".into(),
            tags: "legacy".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();

    // Simulate a pre-0.142 historical row whose description exceeds MAX_DESCRIPTION_BYTES (64 KiB)
    // and re-baseline it so journal custody agrees with the historical row.
    let historical_oversized = "H".repeat(storage_contracts::MAX_DESCRIPTION_BYTES + 34_464);
    assert_eq!(historical_oversized.len(), 100_000);
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute("DELETE FROM events WHERE stream = 'todo'", [])
            .unwrap();
        conn.execute("DROP TRIGGER IF EXISTS trg_decapod_tasks_upd_contract", [])
            .unwrap();
        conn.execute(
            "UPDATE tasks SET description = ?1 WHERE id = ?2",
            decapod::params![historical_oversized, id],
        )
        .unwrap();
    }
    todo::initialize_todo_db(&data).unwrap();
    todo::task_journal_checkpoint(&data, None).unwrap();

    // Direct SQL overwrite of bounded description must fail closed inside SQLite once triggers are active.
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        let sql_err = conn
            .execute(
                "UPDATE tasks SET description = ?1 WHERE id = ?2",
                decapod::params!["J".repeat(storage_contracts::MAX_DESCRIPTION_BYTES + 1), id],
            )
            .unwrap_err();
        assert!(
            sql_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
            "expected SQLite trigger STORAGE_CONTRACT_VIOLATION, got {sql_err}"
        );
    }

    // Updating unrelated columns (title + owner) must succeed and preserve all 100,000 bytes.
    let patched = todo::edit_task(
        &data,
        &id,
        Some("Retitled without touching oversized description"),
        None,
        Some("patched-owner"),
        None,
    )
    .expect("unrelated patch on historical oversized task must succeed");
    assert_eq!(patched["status"], "ok");

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let (title, desc, owner): (String, String, String) = conn
        .query_row(
            "SELECT title, description, owner FROM tasks WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(title, "Retitled without touching oversized description");
    assert_eq!(desc.len(), 100_000);
    assert_eq!(desc, historical_oversized);
    assert_eq!(owner, "patched-owner");
}

#[test]
fn authority_convergence_contract_preserves_unresolved_dependencies_and_detects_drift() {
    use decapod::core::storage_contracts;

    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let dep = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Upstream prerequisite".into(),
            description: String::new(),
            priority: "high".into(),
            tags: " zeta , alpha , zeta ".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let dep_id = dep["id"].as_str().unwrap().to_owned();

    let downstream = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Downstream consumer".into(),
            description: String::new(),
            priority: "medium".into(),
            tags: "beta,alpha".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: format!("{dep_id},future_planned_task_001"),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let down_id = downstream["id"].as_str().unwrap().to_owned();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let report = storage_contracts::audit_task_authority_convergence(&conn).unwrap();
    assert!(report.is_converged(), "{report:?}");
    assert!(report.noncanonical_tag_csv_tasks.is_empty(), "{report:?}");
    assert_eq!(
        report.unresolved_declared_dependencies.get(&down_id),
        Some(&vec!["future_planned_task_001".to_owned()])
    );

    // Injecting an unreflected tag row must be flagged by the authority convergence audit.
    conn.execute(
        "INSERT INTO task_tags(task_id, tag) VALUES(?1, 'orphan-tag')",
        [&dep_id],
    )
    .unwrap();
    let drifted = storage_contracts::audit_task_authority_convergence(&conn).unwrap();
    assert!(!drifted.is_converged());
    assert_eq!(drifted.tag_set_divergences, vec![dep_id]);
}

#[test]
fn events_read_and_write_paths_enforce_storage_format_compatibility_boundaries() {
    use decapod::core::{events, storage_compaction};
    use serde_json::json;

    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let added = todo::add_task(
        &data,
        &todo::TodoCommand::Add {
            title: "Compatibility contract task".into(),
            description: "Verifies storage format floor on event boundary".into(),
            priority: "medium".into(),
            tags: "compat".into(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".into(),
            dir: Some(scratch.path().to_string_lossy().into_owned()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task_id = added["id"].as_str().unwrap().to_owned();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let subject_event = json!({
        "event_id": "compat-subject-1",
        "event_type": "workunit.checkpoint",
        "task_id": task_id,
        "ts": "2026-11-18T00:00:00Z",
        "actor": "tester",
        "payload": {"step": 1}
    });
    events::append_on_conn(&conn, events::WORKUNIT, &subject_event).unwrap();

    // Confirm advertised compatibility floor is 0.144.2 (rejecting 0.141.0 and 0.144.1).
    assert!(
        storage_compaction::check_storage_format_compatibility_for_version(&conn, "0.144.1", false)
            .is_err()
    );
    storage_compaction::check_storage_format_compatibility_for_version(&conn, "0.144.2", true)
        .unwrap();

    // Higher min_writer_version allows reads while blocking event writes & capacity reservations.
    conn.execute(
        "UPDATE meta SET value = '99.0.0' WHERE namespace = 'storage' AND key = 'min_writer_version'",
        [],
    )
    .unwrap();
    assert!(!events::query(&data, events::TODO, 10).unwrap().is_empty());
    assert!(
        !events::query_all_on_conn(&conn, events::TODO)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        events::query_subject_on_conn(&conn, events::WORKUNIT, "task", &task_id, 10)
            .unwrap()
            .len(),
        1
    );
    assert!(
        events::query_subject_event_on_conn(
            &conn,
            events::WORKUNIT,
            "task",
            &task_id,
            "compat-subject-1"
        )
        .unwrap()
        .is_some()
    );

    let next_event = json!({
        "event_id": "compat-subject-2",
        "event_type": "workunit.checkpoint",
        "task_id": task_id,
        "ts": "2026-11-18T00:01:00Z",
        "actor": "tester",
        "payload": {"step": 2}
    });
    assert!(
        events::append_on_conn(&conn, events::WORKUNIT, &next_event)
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let cap_err = events::check_subject_append_capacity(
        &conn,
        events::WORKUNIT,
        "task",
        &task_id,
        &next_event,
        10,
    )
    .unwrap_err()
    .to_string();
    conn.execute_batch("ROLLBACK").unwrap();
    assert!(cap_err.contains("STORAGE_FORMAT_INCOMPATIBLE"));
    assert!(
        events::ensure_tables(&conn)
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );

    // Higher min_reader_version blocks both reads and writes fail-closed.
    conn.execute(
        "UPDATE meta SET value = '99.0.0' WHERE namespace = 'storage' AND key = 'min_reader_version'",
        [],
    )
    .unwrap();
    assert!(
        events::query(&data, events::TODO, 10)
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
    assert!(
        events::query_all_on_conn(&conn, events::TODO)
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
    assert!(
        events::query_subject_on_conn(&conn, events::WORKUNIT, "task", &task_id, 10)
            .unwrap_err()
            .to_string()
            .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
    assert!(
        events::query_subject_event_on_conn(
            &conn,
            events::WORKUNIT,
            "task",
            &task_id,
            "compat-subject-1"
        )
        .unwrap_err()
        .to_string()
        .contains("STORAGE_FORMAT_INCOMPATIBLE")
    );
}

#[cfg(feature = "legacy-bundled-plugins")]
#[test]
fn non_task_plugin_stores_enforce_utf8_byte_and_collection_bounds() {
    use decapod::core::{
        storage_contracts,
        store::{Store, StoreKind},
    };
    use decapod::plugins::{
        aptitude, archive, cron, decide, federation, feedback, health, knowledge, lcm,
    };

    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    health::initialize_health_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    decide::initialize_decide_db(&data).unwrap();
    cron::initialize_cron_db(&data).unwrap();
    archive::initialize_archive_db(&data).unwrap();
    aptitude::initialize_aptitude_db(&data).unwrap();
    lcm::initialize_lcm_db(&data).unwrap();

    let store = Store {
        kind: StoreKind::Repo,
        root: data.clone(),
    };

    let over_title = format!("{}a", "🦀".repeat(256)); // 1025 UTF-8 bytes
    let over_id = "x".repeat(storage_contracts::MAX_ID_BYTES + 1);
    let over_body = "b".repeat(storage_contracts::MAX_BODY_PROSE_BYTES + 1);
    let over_ref = "r".repeat(storage_contracts::MAX_PATH_OR_REF_BYTES + 1);
    let over_desc = "d".repeat(storage_contracts::MAX_DESCRIPTION_BYTES + 1);

    // 1. knowledge write + promotion evidence ref bounds
    let k_err = knowledge::add_scoped_knowledge(
        &store,
        knowledge::AddKnowledgeParams {
            id: "k_ok",
            title: &over_title,
            content: "valid",
            provenance: "docs/a.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: knowledge::KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "none",
            expires_ts: None,
        },
        "root",
    )
    .unwrap_err();
    assert!(
        k_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{k_err}"
    );

    let too_many_refs: Vec<String> = (0..=storage_contracts::MAX_EVIDENCE_REFS_PER_RECORD)
        .map(|i| format!("ref-{i}"))
        .collect();
    let promo_err = knowledge::record_promotion_event(
        &store,
        knowledge::KnowledgePromotionEventInput {
            source_entry_id: "k_src",
            evidence_refs: &too_many_refs,
            approved_by: "reviewer",
            actor: "tester",
            reason: "excess refs boundary check",
        },
    )
    .unwrap_err();
    assert!(
        promo_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{promo_err}"
    );

    // 2. federation node + edge bounds (UTF-8 title + NUL rejection + sources collection cap)
    let fed_err = federation::add_node(
        &store,
        &over_title,
        "decision",
        "notable",
        "agent_inferred",
        "body",
        "",
        "",
        "repo",
        None,
        "tester",
    )
    .unwrap_err();
    assert!(
        fed_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{fed_err}"
    );

    let edge_err = federation::add_edge(&store, "n\0src", "n_dst", "depends_on").unwrap_err();
    assert!(edge_err.to_string().contains("NUL"), "{edge_err}");

    // 3. health claim + proof bounds
    let hc_err = health::add_claim(&store, &over_id, "subj", "assertion", "prov").unwrap_err();
    assert!(
        hc_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{hc_err}"
    );
    let hp_err = health::record_proof(&store, "claim-1", "surface", "bad\0result", 60).unwrap_err();
    assert!(hp_err.to_string().contains("NUL"), "{hp_err}");

    // 4. decide session + decision bounds
    let ds_err = decide::start_session(&store, "tree", &over_title, "desc", "tester").unwrap_err();
    assert!(
        ds_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{ds_err}"
    );
    let dd_err =
        decide::record_decision(&store, "sess-1", "q1", "opt", &over_desc, "tester").unwrap_err();
    assert!(
        dd_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{dd_err}"
    );

    // 5. cron write bounds: run_cron_cli logs and rejects write (0 rows inserted); validator fails closed.
    cron::run_cron_cli(
        &store,
        cron::CronCli {
            command: cron::CronCommand::Add {
                name: over_title.clone(),
                description: "desc".into(),
                schedule: "* * * * *".into(),
                command: "echo ok".into(),
                status: "active".into(),
                tags: String::new(),
                dir: Some(scratch.path().to_string_lossy().into_owned()),
            },
        },
    )
    .unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let cron_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM cron_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cron_count, 0, "oversized cron write must not persist");
    let cron_err = storage_contracts::validate_cron_write(
        Some(&over_title),
        Some("desc"),
        Some("* * * * *"),
        Some("echo ok"),
        Some("active"),
        Some(""),
        None,
        None,
    )
    .unwrap_err();
    assert!(
        cron_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{cron_err}"
    );

    // 6. reflex contract validator (direct validator parity for private add_reflex/update_reflex)
    storage_contracts::validate_reflex_write(
        Some("reflex-name"),
        Some("Command reflex"),
        Some("event"),
        Some("{}"),
        Some("command"),
        Some("echo done"),
        Some("active"),
        Some(""),
    )
    .expect("command-style action_config string should be admitted when bounded");
    let reflex_err = storage_contracts::validate_reflex_write(
        Some("reflex-name"),
        Some(&over_desc),
        Some("event"),
        Some("{}"),
        Some("command"),
        Some("{}"),
        Some("active"),
        Some(""),
    )
    .unwrap_err();
    assert!(
        reflex_err
            .to_string()
            .contains("STORAGE_CONTRACT_VIOLATION"),
        "{reflex_err}"
    );
    let over_cfg = "x".repeat(storage_contracts::MAX_PROOF_PLAN_BYTES + 1);
    let reflex_cfg_err = storage_contracts::validate_reflex_write(
        Some("reflex-name"),
        Some("desc"),
        Some("event"),
        Some("{}"),
        Some("command"),
        Some(&over_cfg),
        Some("active"),
        Some(""),
    )
    .unwrap_err();
    assert!(
        reflex_cfg_err
            .to_string()
            .contains("STORAGE_CONTRACT_VIOLATION"),
        "{reflex_cfg_err}"
    );

    // 7. feedback + archive + aptitude + lcm bounds
    let fb_err = feedback::add_feedback(&store, "user", &over_desc, None).unwrap_err();
    assert!(
        fb_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{fb_err}"
    );

    let arch_err = archive::register_archive(
        &store,
        "arch-1",
        std::path::Path::new(&over_ref),
        "content",
        "summary",
    )
    .unwrap_err();
    assert!(
        arch_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{arch_err}"
    );

    let apt_pat_err = aptitude::add_pattern(
        &store,
        aptitude::PatternInput {
            name: over_title.clone(),
            category: "cli".into(),
            regex_pattern: "git .*".into(),
            preference_category: None,
            preference_key: None,
            description: None,
        },
    )
    .unwrap_err();
    assert!(
        apt_pat_err
            .to_string()
            .contains("STORAGE_CONTRACT_VIOLATION"),
        "{apt_pat_err}"
    );

    let apt_obs_err = aptitude::record_observation(&store, &over_desc, None).unwrap_err();
    assert!(
        apt_obs_err
            .to_string()
            .contains("STORAGE_CONTRACT_VIOLATION"),
        "{apt_obs_err}"
    );

    let lcm_err = lcm::ingest(&store, &over_body, "event", "tester", None, None).unwrap_err();
    assert!(
        lcm_err.to_string().contains("STORAGE_CONTRACT_VIOLATION"),
        "{lcm_err}"
    );
}
