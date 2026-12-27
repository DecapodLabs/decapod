#[cfg(feature = "supabase-cloud")]
#[path = "common/cloud_managed.rs"]
mod managed;

use decapod::core::action_admission::verify_security_readiness_for_candidate;
use decapod::core::schemas::LOCAL_DB_NAME;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("fixture Git command");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn config(backend: &str, required: bool) -> String {
    format!("[repo]\nbackend = \"{backend}\"\n\n[security]\nrequire_causal_witness = {required}\n")
}

#[test]
fn linked_cloud_checkout_keeps_retained_local_evidence_out_of_readiness() {
    for required in [false, true] {
        let fixture = TempDir::new().expect("isolated test fixture");
        let main = fixture.path().join("repo");
        let checkout = fixture.path().join("linked-cloud");
        let store = main.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        git(&main, &["init", "-q", "-b", "master"]);
        git(&main, &["config", "user.name", "Decapod Fixture"]);
        git(&main, &["config", "user.email", "fixture@example.invalid"]);
        let main_config = main.join(".decapod/config.toml");
        fs::write(&main_config, config("local", required)).unwrap();
        git(&main, &["add", ".decapod/config.toml"]);
        git(
            &main,
            &["commit", "-qm", "Establish Local security profile"],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-b",
                "cloud-cutover",
                checkout.to_str().unwrap(),
            ],
        );
        fs::write(
            checkout.join(".decapod/config.toml"),
            config("cloud", required),
        )
        .unwrap();
        let historical_data = store.join(LOCAL_DB_NAME);
        let retained = b"inactive Local fixture evidence";
        fs::write(&historical_data, retained).unwrap();

        let report = verify_security_readiness_for_candidate(&checkout, &store, None)
            .expect("evaluate Cloud policy without opening retained Local evidence");
        assert!(report.cloud_evidence_unavailable);
        assert_eq!(report.evidence_source.as_deref(), Some("cloud_unavailable"));
        assert!(report.reconciled_receipt_digests.is_empty());
        assert_eq!(fs::read(&historical_data).unwrap(), retained);
        assert_eq!(
            report
                .blockers
                .iter()
                .any(|blocker| blocker.code == "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE"),
            required,
        );
        if required {
            assert!(!report.ready);
        }
    }
}

#[test]
fn local_negative_controls_preserve_sqlite_evidence_and_fail_on_corrupt_or_missing_witness() {
    use decapod::core::action_admission::{
        ActionAdmissionDecision, ActionClass, ActionEffectReceipt, AdmissionCauseCode,
        AdmissionProvenance, AdmissionVerdict, BoundaryQualification, EnforcementMode,
        KernelExecutionWitness, ObservedEffectStatus, PersistedAdmissionRecord, ProvenanceSource,
        ReconciliationStatus, compute_kernel_execution_witness_digest, derive_kernel_repo_identity,
        derive_kernel_worktree_id,
    };
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    // 1. Corrupt Local SQLite fails explicitly on a Local repository.
    {
        let fixture = TempDir::new().expect("isolated local corrupt fixture");
        let repo = fixture.path().join("local-repo");
        let store = repo.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        git(&repo, &["init", "-q", "-b", "master"]);
        git(&repo, &["config", "user.name", "Decapod Fixture"]);
        git(&repo, &["config", "user.email", "fixture@example.invalid"]);
        fs::write(
            repo.join(".decapod/config.toml"),
            "[repo]\nbackend = \"local\"\n\n[security]\nenforcement_profile = \"host_mediated\"\nrequire_causal_witness = true\n",
        )
        .unwrap();
        git(&repo, &["add", ".decapod/config.toml"]);
        git(
            &repo,
            &["commit", "-qm", "Establish Local security profile"],
        );
        fs::write(store.join(LOCAL_DB_NAME), b"not-a-valid-sqlite-database").unwrap();

        let err = verify_security_readiness_for_candidate(&repo, &store, None)
            .expect_err("Local backend must still open and fail on corrupt Local SQLite");
        assert!(
            !err.to_string().is_empty(),
            "expected explicit Local SQLite read error"
        );
    }

    // 2. Local repository preserves valid Local SQLite witness/receipt evidence
    //    and rejects missing witness / adverse receipt negative controls.
    {
        let fixture = TempDir::new().expect("isolated local evidence fixture");
        let main = fixture.path().join("repo");
        let worktree = fixture.path().join("local-wt");
        let store = main.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        git(&main, &["init", "-q", "-b", "master"]);
        git(&main, &["config", "user.name", "Decapod Fixture"]);
        git(&main, &["config", "user.email", "fixture@example.invalid"]);
        fs::write(
            main.join(".decapod/config.toml"),
            "[repo]\nbackend = \"local\"\n\n[security]\nenforcement_profile = \"host_mediated\"\nrequire_causal_witness = true\n",
        )
        .unwrap();
        git(&main, &["add", ".decapod/config.toml"]);
        git(
            &main,
            &["commit", "-qm", "Establish Local security profile"],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "agent/local/task-1",
                worktree.to_str().unwrap(),
            ],
        );

        let target_rel = "src/local_feature.rs";
        fs::create_dir_all(worktree.join("src")).unwrap();
        let target_bytes = b"pub fn local_feature() -> u32 { 42 }\n";
        fs::write(worktree.join(target_rel), target_bytes).unwrap();
        git(&worktree, &["add", target_rel]);
        git(&worktree, &["commit", "-qm", "Add local feature"]);

        // Missing witness in Local SQLite fails closed.
        let missing = verify_security_readiness_for_candidate(&worktree, &store, Some("task-1"))
            .expect("evaluate Local readiness without SQLite evidence");
        assert!(!missing.cloud_evidence_unavailable);
        assert_eq!(missing.evidence_source.as_deref(), Some("local_sqlite"));
        assert!(!missing.ready);
        assert!(
            missing
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_UNWITNESSED_MUTATION"),
            "expected SECURITY_UNWITNESSED_MUTATION, got {:?}",
            missing.blockers
        );

        // Seed valid Local SQLite admission + witness + reconciled receipt -> ready!
        let canonical_wt = fs::canonicalize(&worktree).unwrap();
        let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_wt);
        let worktree_id = derive_kernel_worktree_id(&canonical_wt);
        let file_sha = format!("sha256:{:x}", Sha256::digest(target_bytes));
        let admitted_digest =
            "sha256:1111111111111111111111111111111111111111111111111111111111111111";

        let prov = AdmissionProvenance {
            policy_provenance: ProvenanceSource::KernelDerived,
            custody_provenance: ProvenanceSource::KernelDerived,
            replay_state_provenance: ProvenanceSource::KernelDerived,
            decision_provenance: ProvenanceSource::KernelDerived,
            observation_provenance: ProvenanceSource::IndependentHostObserved,
            boundary_qualification: BoundaryQualification::ObservedHostMediated,
            authoritative: true,
            simulated_profile: false,
            qualification_notes: vec!["local test witness".to_string()],
        };
        let decision = ActionAdmissionDecision {
            schema_version: "decapod.action-admission-decision.v1".to_string(),
            operation_id: "op-local-1".to_string(),
            verdict: AdmissionVerdict::Allow,
            cause: AdmissionCauseCode::Admitted,
            reason: "allowed".to_string(),
            policy_version: "policy-v1".to_string(),
            effective_enforcement_mode: EnforcementMode::Enforced,
            admitted_digest: Some(admitted_digest.to_string()),
            expires_at_epoch: Some(1_900_000_000),
            custody_generation: 3,
            intent_revision: "intent-rev-local-1".to_string(),
            obligation_revision: "obl-rev-1".to_string(),
            override_applied: None,
            downgrade_flags_detected: Vec::new(),
            corrective_next_action: String::new(),
            is_completion_proof: false,
            provenance: prov.clone(),
        };
        let admission = PersistedAdmissionRecord {
            schema_version: "decapod.persisted-admission.v1".to_string(),
            decision_id: "adm_local_1".to_string(),
            scope_hash: "scope-local-1".to_string(),
            nonce: "nonce-local-1".to_string(),
            org_id,
            repo_id,
            principal_id: "agent-local".to_string(),
            session_id: "sess-local".to_string(),
            worktree_id: worktree_id.clone(),
            task_id: Some("task-1".to_string()),
            custody_generation: 3,
            intent_revision: "intent-rev-local-1".to_string(),
            obligation_revision: "obl-rev-1".to_string(),
            operation_id: "op-local-1".to_string(),
            policy_version: "policy-v1".to_string(),
            action_class: ActionClass::WorkspaceWrite,
            canonical_workspace_root: canonical_wt.clone(),
            canonical_cwd: canonical_wt.clone(),
            canonical_targets: vec![target_rel.to_string()],
            normalized_argument_digest: "sha256:aaaa".to_string(),
            admitted_digest: admitted_digest.to_string(),
            issued_at_epoch: 1_800_000_000,
            expires_at_epoch: 1_900_000_000,
            effective_enforcement_mode: EnforcementMode::Enforced,
            boundary_qualification: BoundaryQualification::ObservedHostMediated,
            baseline_target_hashes: BTreeMap::new(),
            baseline_git_head: None,
            decision,
        };
        let mut post_hashes = BTreeMap::new();
        post_hashes.insert(target_rel.to_string(), Some(file_sha));
        let mut witness = KernelExecutionWitness {
            schema_version: "decapod.kernel-execution-witness.v1".to_string(),
            witness_id: "wit_local_1".to_string(),
            admitted_digest: admitted_digest.to_string(),
            operation_id: "op-local-1".to_string(),
            principal_id: "agent-local".to_string(),
            session_id: "sess-local".to_string(),
            worktree_id: worktree_id.clone(),
            custody_generation: 3,
            canonical_workspace_root: canonical_wt.clone(),
            canonical_targets: vec![target_rel.to_string()],
            boundary_qualification: BoundaryQualification::ObservedHostMediated,
            oci_runtime: None,
            oci_image_ref: None,
            oci_container_id: None,
            oci_network_none_verified: false,
            oci_cap_drop_all_verified: false,
            oci_readonly_rootfs_verified: false,
            oci_mounts_confined_verified: false,
            oci_labels_verified: false,
            oci_started_at: None,
            oci_finished_at: None,
            oci_cleanup_verified: false,
            oci_cleanup_uncertainty: None,
            exit_code: 0,
            pre_launch_target_hashes: BTreeMap::new(),
            post_exec_target_hashes: post_hashes,
            post_effect_digest:
                "sha256:2222222222222222222222222222222222222222222222222222222222222222"
                    .to_string(),
            executed_at_epoch: 1_800_000_010,
            witness_digest: String::new(),
        };
        witness.witness_digest = compute_kernel_execution_witness_digest(&witness);
        let receipt = ActionEffectReceipt {
            schema_version: "decapod.action-effect-receipt.v1".to_string(),
            operation_id: "op-local-1".to_string(),
            principal_id: "agent-local".to_string(),
            worktree_id,
            policy_version: "policy-v1".to_string(),
            admitted_digest: Some(admitted_digest.to_string()),
            executed_digest: admitted_digest.to_string(),
            enforcement_mode: EnforcementMode::Enforced,
            reconciliation_status: ReconciliationStatus::GovernedVerified,
            agent_claimed_complete: true,
            host_observed_status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "decapod-kernel-witness".to_string(),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            governed_ready: true,
            reason: "verified".to_string(),
            corrective_next_action: String::new(),
            receipt_digest:
                "sha256:3333333333333333333333333333333333333333333333333333333333333333"
                    .to_string(),
            provenance: prov,
            lease_receipts: Vec::new(),
            crypto_agility: None,
            boundary_observability: None,
            residual_trust_assumptions: None,
        };

        let db_path = store.join(LOCAL_DB_NAME);
        let conn = decapod::core::db::db_connect(&db_path.to_string_lossy()).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS request_dedupe (
                request_id TEXT PRIMARY KEY,
                payload_hash TEXT NOT NULL,
                status TEXT NOT NULL,
                commit_marker TEXT,
                result_envelope TEXT NOT NULL,
                retry_after_ms_hint INTEGER,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO request_dedupe VALUES (?1, 'h1', 'admitted_decision', 'adm_local_1', ?2, NULL, '2026-12-10T00:00:00Z')",
            decapod::core::db::params![
                format!("action_admission_decision:{admitted_digest}"),
                serde_json::to_string(&admission).unwrap()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO request_dedupe VALUES (?1, 'h2', 'witnessed', 'wit_local_1', ?2, NULL, '2026-12-10T00:00:00Z')",
            decapod::core::db::params![
                format!("action_execution_witness:{admitted_digest}"),
                serde_json::to_string(&witness).unwrap()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO request_dedupe VALUES (?1, 'h3', 'reconciled', 'adm_local_1', ?2, NULL, '2026-12-10T00:00:00Z')",
            decapod::core::db::params![
                format!("action_reconcile_receipt:{admitted_digest}"),
                serde_json::to_string(&receipt).unwrap()
            ],
        )
        .unwrap();

        let satisfied = verify_security_readiness_for_candidate(&worktree, &store, Some("task-1"))
            .expect("evaluate Local readiness with valid SQLite evidence");
        assert!(!satisfied.cloud_evidence_unavailable);
        assert_eq!(satisfied.evidence_source.as_deref(), Some("local_sqlite"));
        assert!(
            satisfied.ready,
            "expected Local SQLite evidence to satisfy readiness, blockers={:?}",
            satisfied.blockers
        );
        assert_eq!(satisfied.witnessed_files, vec![target_rel.to_string()]);
        assert!(satisfied.unwitnessed_files.is_empty());
    }
}

#[cfg(feature = "supabase-cloud")]
#[allow(clippy::disallowed_types)]
mod cloud_receipt_stream_tests {
    use super::managed;
    use super::*;
    use decapod::core::action_admission::{
        ActionAdmissionDecision, ActionClass, ActionEffectReceipt, AdmissionCauseCode,
        AdmissionProvenance, AdmissionVerdict, BoundaryQualification,
        CLOUD_SECURITY_EVIDENCE_SCHEMA, CloudSecurityEvidencePayload, DurableFlowTaintRecord,
        EnforcementMode, KernelExecutionWitness, ObservedEffectStatus, PersistedAdmissionRecord,
        ProvenanceSource, ReconciliationStatus, action_receipt_stream_id,
        compute_kernel_execution_witness_digest, derive_kernel_repo_identity,
        derive_kernel_worktree_id,
    };
    use decapod::core::cloud_session::Session;
    use memoria_core::data_handler::{
        ACTION_RECEIPT_ENVELOPE_VERSION, ActionReceiptAppendRequest, ActionReceiptEnvelope,
        ActionReceiptPage, ActionReceiptStatus, GENESIS_RECEIPT_CHAIN_HASH, ReceiptCursor,
    };
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use time::OffsetDateTime;

    const TEST_ORG: &str = "example";
    const TEST_REPO_NAME: &str = "cloud-sec-2179";
    const TEST_REPO: &str = "example/cloud-sec-2179";
    const TEST_TASK_ID: &str = "feat_01cloudsec2179";

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[derive(Clone, Default)]
    enum StreamBehavior {
        #[default]
        Normal,
        HttpError(u16, String),
        TamperPrevHash,
    }

    #[derive(Default)]
    struct GatewayState {
        envelopes: Vec<ActionReceiptEnvelope>,
        page_size: usize,
        stream_calls: usize,
        behavior: StreamBehavior,
    }

    struct SecurityEvidenceMockGateway {
        origin: String,
        state: Arc<Mutex<GatewayState>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl SecurityEvidenceMockGateway {
        fn start(page_size: usize) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback gateway");
            listener.set_nonblocking(true).expect("nonblocking");
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let state = Arc::new(Mutex::new(GatewayState {
                envelopes: Vec::new(),
                page_size: page_size.max(1),
                stream_calls: 0,
                behavior: StreamBehavior::Normal,
            }));
            let stop = Arc::new(AtomicBool::new(false));
            let origin_c = origin.clone();
            let state_c = Arc::clone(&state);
            let stop_c = Arc::clone(&stop);

            let handle = std::thread::spawn(move || {
                while !stop_c.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => Self::serve(&mut stream, &origin_c, &state_c),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });

            Self {
                origin,
                state,
                stop,
                handle: Some(handle),
            }
        }

        fn push_request(&self, req: ActionReceiptAppendRequest) -> ActionReceiptEnvelope {
            let mut st = self.state.lock().unwrap();
            let seq = (st.envelopes.len() as u64) + 1;
            let prev = st
                .envelopes
                .last()
                .map(|e| e.envelope_digest.clone())
                .unwrap_or_else(|| GENESIS_RECEIPT_CHAIN_HASH.to_string());
            let env = ActionReceiptEnvelope::from_request(&req, seq, &prev)
                .expect("build valid hash-chained ActionReceiptEnvelope");
            st.envelopes.push(env.clone());
            env
        }

        fn set_behavior(&self, behavior: StreamBehavior) {
            self.state.lock().unwrap().behavior = behavior;
        }

        fn serve(stream: &mut TcpStream, origin: &str, state: &Arc<Mutex<GatewayState>>) {
            stream
                .set_nonblocking(false)
                .expect("blocking accepted socket");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("read timeout");
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;

            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let head = String::from_utf8_lossy(&raw[..pos]);
                    for line in head.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_length
                {
                    break;
                }
            }
            let Some(end) = header_end else {
                return;
            };
            let head = String::from_utf8_lossy(&raw[..end - 4]);
            let mut lines = head.lines();
            let req_line = lines.next().unwrap_or_default();
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap_or("GET");
            let path = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
            let mut headers = BTreeMap::new();
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            let body: Value = if content_length > 0 && raw.len() >= end + content_length {
                serde_json::from_slice(&raw[end..end + content_length]).unwrap_or(Value::Null)
            } else {
                Value::Null
            };

            let (status, payload) = Self::route(origin, state, method, path, &headers, &body);
            let encoded = serde_json::to_string(&payload).unwrap();
            let status_text = match status {
                200 => "OK",
                401 => "Unauthorized",
                403 => "Forbidden",
                404 => "Not Found",
                503 => "Service Unavailable",
                _ => "Error",
            };
            let reply = format!(
                "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
                encoded.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }

        fn route(
            origin: &str,
            state: &Arc<Mutex<GatewayState>>,
            method: &str,
            path: &str,
            headers: &BTreeMap<String, String>,
            body: &Value,
        ) -> (u16, Value) {
            if path.ends_with("/config") && method == "GET" {
                return (
                    200,
                    json!({
                        "version": 1,
                        "project_origin": origin,
                        "publishable_key": "sb_publishable_sec2179",
                        "schema": "dactyl_api",
                    }),
                );
            }

            let token = headers
                .get("authorization")
                .and_then(|v| {
                    v.strip_prefix("Bearer ")
                        .or_else(|| v.strip_prefix("bearer "))
                })
                .unwrap_or("")
                .trim();
            if token != managed::ACCESS {
                return (
                    401,
                    json!({"code": "authentication_required", "message": "missing or invalid bearer"}),
                );
            }

            if path.ends_with("/account-status") || path.ends_with("/account-register") {
                return (
                    200,
                    json!({
                        "version": 1,
                        "account_id": "00000000-0000-0000-0000-000000000219",
                        "project_id": TEST_REPO,
                        "organization_id": "org-sec-2179",
                        "cloud_org_id": "org-sec-2179",
                        "status": "active",
                        "authorization_state": "active",
                        "admin": true,
                        "repo_assigned": true,
                        "backend_authorized": true
                    }),
                );
            }

            if path == "/rest/v1/rpc/dactyl_receipt_stream_v1"
                || path.ends_with("/cloud-receipt-stream")
            {
                let mut st = state.lock().unwrap();
                st.stream_calls += 1;
                match st.behavior.clone() {
                    StreamBehavior::HttpError(code, msg) => {
                        return (code, json!({"code": "service_unavailable", "message": msg}));
                    }
                    StreamBehavior::Normal | StreamBehavior::TamperPrevHash => {}
                }
                let cursor_val = body
                    .pointer("/request/cursor")
                    .or_else(|| body.get("cursor"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let cursor: ReceiptCursor = match serde_json::from_value(cursor_val) {
                    Ok(c) => c,
                    Err(e) => {
                        return (
                            400,
                            json!({"code": "invalid_request", "message": format!("bad cursor: {e}")}),
                        );
                    }
                };
                let matching: Vec<ActionReceiptEnvelope> = st
                    .envelopes
                    .iter()
                    .filter(|e| e.stream_id == cursor.stream_id)
                    .cloned()
                    .collect();
                let high_water = matching.last().map(|e| e.sequence).unwrap_or(0);
                let remaining: Vec<ActionReceiptEnvelope> = matching
                    .into_iter()
                    .filter(|e| e.sequence > cursor.after_sequence)
                    .collect();
                let limit = st.page_size.min(cursor.max_items);
                let has_more = remaining.len() > limit;
                let mut items: Vec<ActionReceiptEnvelope> =
                    remaining.into_iter().take(limit).collect();
                if matches!(st.behavior, StreamBehavior::TamperPrevHash)
                    && let Some(first) = items.first_mut()
                {
                    first.prev_chain_hash =
                        "sha256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                            .to_string();
                }
                let next_cursor = if has_more {
                    items.last().map(|last| ReceiptCursor {
                        stream_id: cursor.stream_id.clone(),
                        after_sequence: last.sequence,
                        last_envelope_digest: Some(last.envelope_digest.clone()),
                        max_items: cursor.max_items,
                        max_bytes: cursor.max_bytes,
                    })
                } else {
                    None
                };
                let page = ActionReceiptPage {
                    stream_id: cursor.stream_id,
                    items,
                    next_cursor,
                    has_more,
                    high_water_sequence: high_water,
                };
                return (200, serde_json::to_value(page).unwrap());
            }

            (404, json!({"code": "not_found", "path": path}))
        }
    }

    impl Drop for SecurityEvidenceMockGateway {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn with_cloud_env<T>(machine: &Path, origin: &str, f: impl FnOnce() -> T) -> T {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let vars = [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "DECAPOD_CLOUD_TEST_ORIGIN",
            "DECAPOD_CLOUD_AUTH_SCHEME",
            "DECAPOD_TEST_MODE",
            "GIT_TERMINAL_PROMPT",
        ];
        let prev: Vec<(&str, Option<std::ffi::OsString>)> =
            vars.iter().map(|&k| (k, std::env::var_os(k))).collect();
        unsafe {
            std::env::set_var("HOME", machine);
            std::env::set_var("XDG_CONFIG_HOME", machine.join("config"));
            std::env::set_var("XDG_DATA_HOME", machine.join("data"));
            std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", origin);
            std::env::remove_var("DECAPOD_CLOUD_AUTH_SCHEME");
            std::env::set_var("DECAPOD_TEST_MODE", "1");
            std::env::set_var("GIT_TERMINAL_PROMPT", "0");
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        unsafe {
            for (k, v) in prev {
                if let Some(val) = v {
                    std::env::set_var(k, val);
                } else {
                    std::env::remove_var(k);
                }
            }
        }
        match result {
            Ok(v) => v,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    fn seed_session(project: &Path, machine: &Path, origin: &str) {
        managed::seed_ready(
            project,
            machine,
            origin,
            TEST_REPO,
            Session {
                access_token: managed::ACCESS.into(),
                refresh_token: Some(managed::REFRESH.into()),
                expires_at: OffsetDateTime::now_utc().unix_timestamp() + 900,
            },
        );
    }

    struct LinkedCloudFixture {
        _tmp: TempDir,
        machine: TempDir,
        checkout: PathBuf,
        store: PathBuf,
        historical_db: PathBuf,
        retained_bytes: Vec<u8>,
        target_rel: String,
        target_sha: String,
        config_sha: String,
    }

    fn setup_linked_cloud_candidate(
        main_profile: &str,
        main_require_witness: bool,
        wt_profile: &str,
        wt_require_witness: bool,
    ) -> LinkedCloudFixture {
        let tmp = TempDir::new().expect("isolated cloud fixture");
        let machine = TempDir::new().expect("isolated machine state");
        let main = tmp.path().join("repo");
        let checkout = tmp.path().join("linked-cloud");
        let store = main.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();

        git(&main, &["init", "-q", "-b", "master"]);
        git(&main, &["config", "user.name", "Decapod Fixture"]);
        git(&main, &["config", "user.email", "fixture@example.invalid"]);
        git(
            &main,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/{TEST_REPO}.git"),
            ],
        );
        fs::write(
            main.join(".decapod/config.toml"),
            format!(
                "[repo]\nbackend = \"local\"\n\n[security]\nenforcement_profile = \"{main_profile}\"\nrequire_causal_witness = {main_require_witness}\n"
            ),
        )
        .unwrap();
        git(&main, &["add", ".decapod/config.toml"]);
        git(
            &main,
            &["commit", "-qm", "Establish Local main security profile"],
        );

        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "agent/cloud/feat_01cloudsec2179-cutover",
                checkout.to_str().unwrap(),
            ],
        );
        let wt_config_bytes = format!(
            "[repo]\nbackend = \"cloud\"\n\n[security]\nenforcement_profile = \"{wt_profile}\"\nrequire_causal_witness = {wt_require_witness}\n"
        );
        fs::write(checkout.join(".decapod/config.toml"), &wt_config_bytes).unwrap();
        let config_sha = format!("sha256:{:x}", Sha256::digest(wt_config_bytes.as_bytes()));
        let target_rel = "src/cloud_feature.rs".to_string();
        fs::create_dir_all(checkout.join("src")).unwrap();
        let target_bytes = b"pub fn cloud_feature() -> &'static str { \"verified\" }\n";
        fs::write(checkout.join(&target_rel), target_bytes).unwrap();
        git(&checkout, &["add", ".decapod/config.toml", &target_rel]);
        git(
            &checkout,
            &[
                "commit",
                "-qm",
                "Cut over worktree to Cloud with authored change",
            ],
        );

        let retained_bytes = b"CORRUPT RETAINED LOCAL SQLITE SHADOW BYTES #2179".to_vec();
        let historical_db = store.join(LOCAL_DB_NAME);
        fs::write(&historical_db, &retained_bytes).unwrap();
        let target_sha = format!("sha256:{:x}", Sha256::digest(target_bytes));

        LinkedCloudFixture {
            _tmp: tmp,
            machine,
            checkout,
            store,
            historical_db,
            retained_bytes,
            target_rel,
            target_sha,
            config_sha,
        }
    }

    fn make_evidence_records(
        checkout: &Path,
        target_rel: &str,
        target_sha: &str,
        admitted_digest: &str,
        boundary_qual: BoundaryQualification,
        reconciliation_status: ReconciliationStatus,
        governed_ready: bool,
    ) -> (
        PersistedAdmissionRecord,
        KernelExecutionWitness,
        ActionEffectReceipt,
    ) {
        let canonical = fs::canonicalize(checkout).unwrap();
        let (org_id, repo_id) = derive_kernel_repo_identity(&canonical);
        assert_eq!(org_id, TEST_ORG);
        assert_eq!(repo_id, TEST_REPO_NAME);
        let worktree_id = derive_kernel_worktree_id(&canonical);
        let prov = AdmissionProvenance {
            policy_provenance: ProvenanceSource::KernelDerived,
            custody_provenance: ProvenanceSource::KernelDerived,
            replay_state_provenance: ProvenanceSource::KernelDerived,
            decision_provenance: ProvenanceSource::KernelDerived,
            observation_provenance: ProvenanceSource::IndependentHostObserved,
            boundary_qualification: boundary_qual,
            authoritative: true,
            simulated_profile: false,
            qualification_notes: vec!["cloud stream test".to_string()],
        };
        let decision = ActionAdmissionDecision {
            schema_version: "decapod.action-admission-decision.v1".to_string(),
            operation_id: "op-cloud-1".to_string(),
            verdict: AdmissionVerdict::Allow,
            cause: AdmissionCauseCode::Admitted,
            reason: "allowed".to_string(),
            policy_version: "policy-v1".to_string(),
            effective_enforcement_mode: EnforcementMode::Enforced,
            admitted_digest: Some(admitted_digest.to_string()),
            expires_at_epoch: Some(1_900_000_000),
            custody_generation: 5,
            intent_revision: "intent-rev-cloud-2179".to_string(),
            obligation_revision: "obl-rev-1".to_string(),
            override_applied: None,
            downgrade_flags_detected: Vec::new(),
            corrective_next_action: String::new(),
            is_completion_proof: false,
            provenance: prov.clone(),
        };
        let admission = PersistedAdmissionRecord {
            schema_version: "decapod.persisted-admission.v1".to_string(),
            decision_id: "adm_cloud_1".to_string(),
            scope_hash: "scope-cloud-1".to_string(),
            nonce: "nonce-cloud-1".to_string(),
            org_id,
            repo_id,
            principal_id: "agent-cloud-2179".to_string(),
            session_id: "sess-cloud-1".to_string(),
            worktree_id: worktree_id.clone(),
            task_id: Some(TEST_TASK_ID.to_string()),
            custody_generation: 5,
            intent_revision: "intent-rev-cloud-2179".to_string(),
            obligation_revision: "obl-rev-1".to_string(),
            operation_id: "op-cloud-1".to_string(),
            policy_version: "policy-v1".to_string(),
            action_class: ActionClass::WorkspaceWrite,
            canonical_workspace_root: canonical.clone(),
            canonical_cwd: canonical.clone(),
            canonical_targets: vec![target_rel.to_string()],
            normalized_argument_digest: "sha256:bbbb".to_string(),
            admitted_digest: admitted_digest.to_string(),
            issued_at_epoch: 1_800_000_000,
            expires_at_epoch: 1_900_000_000,
            effective_enforcement_mode: EnforcementMode::Enforced,
            boundary_qualification: boundary_qual,
            baseline_target_hashes: BTreeMap::new(),
            baseline_git_head: None,
            decision,
        };
        let mut post_hashes = BTreeMap::new();
        post_hashes.insert(target_rel.to_string(), Some(target_sha.to_string()));
        let mut witness = KernelExecutionWitness {
            schema_version: "decapod.kernel-execution-witness.v1".to_string(),
            witness_id: "wit_cloud_1".to_string(),
            admitted_digest: admitted_digest.to_string(),
            operation_id: "op-cloud-1".to_string(),
            principal_id: "agent-cloud-2179".to_string(),
            session_id: "sess-cloud-1".to_string(),
            worktree_id: worktree_id.clone(),
            custody_generation: 5,
            canonical_workspace_root: canonical,
            canonical_targets: vec![target_rel.to_string()],
            boundary_qualification: boundary_qual,
            oci_runtime: None,
            oci_image_ref: None,
            oci_container_id: None,
            oci_network_none_verified: false,
            oci_cap_drop_all_verified: false,
            oci_readonly_rootfs_verified: false,
            oci_mounts_confined_verified: false,
            oci_labels_verified: false,
            oci_started_at: None,
            oci_finished_at: None,
            oci_cleanup_verified: false,
            oci_cleanup_uncertainty: None,
            exit_code: 0,
            pre_launch_target_hashes: BTreeMap::new(),
            post_exec_target_hashes: post_hashes,
            post_effect_digest:
                "sha256:4444444444444444444444444444444444444444444444444444444444444444"
                    .to_string(),
            executed_at_epoch: 1_800_000_010,
            witness_digest: String::new(),
        };
        witness.witness_digest = compute_kernel_execution_witness_digest(&witness);
        let receipt = ActionEffectReceipt {
            schema_version: "decapod.action-effect-receipt.v1".to_string(),
            operation_id: "op-cloud-1".to_string(),
            principal_id: "agent-cloud-2179".to_string(),
            worktree_id,
            policy_version: "policy-v1".to_string(),
            admitted_digest: Some(admitted_digest.to_string()),
            executed_digest: admitted_digest.to_string(),
            enforcement_mode: EnforcementMode::Enforced,
            reconciliation_status,
            agent_claimed_complete: true,
            host_observed_status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "decapod-kernel-witness".to_string(),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            governed_ready,
            reason: "cloud test receipt".to_string(),
            corrective_next_action: String::new(),
            receipt_digest:
                "sha256:5555555555555555555555555555555555555555555555555555555555555555"
                    .to_string(),
            provenance: prov,
            lease_receipts: Vec::new(),
            crypto_agility: None,
            boundary_observability: None,
            residual_trust_assumptions: None,
        };
        (admission, witness, receipt)
    }

    fn append_req(
        nonce: &str,
        attempt: &str,
        decision_ref: &str,
        status: ActionReceiptStatus,
        payload: Value,
    ) -> ActionReceiptAppendRequest {
        ActionReceiptAppendRequest {
            schema_version: ACTION_RECEIPT_ENVELOPE_VERSION,
            stream_id: action_receipt_stream_id(TEST_ORG, TEST_REPO_NAME),
            action_nonce: nonce.to_string(),
            attempt_id: attempt.to_string(),
            source_custody: format!("agent-cloud-2179:{TEST_ORG}:{TEST_REPO_NAME}:gen=5"),
            policy_decision_ref: decision_ref.to_string(),
            input_digest: "sha256:aaaa".to_string(),
            effect_digest: Some(
                "sha256:4444444444444444444444444444444444444444444444444444444444444444"
                    .to_string(),
            ),
            status,
            causal_parents: vec![decision_ref.to_string()],
            timestamp_basis: "utc_rfc3339_host".to_string(),
            producer_identity: "decapod-kernel-test".to_string(),
            payload,
            expected_custody_generation: Some(5),
        }
    }

    #[test]
    fn cloud_candidate_on_local_main_reads_multipage_cloud_evidence_without_opening_corrupt_sqlite()
    {
        let fx = setup_linked_cloud_candidate("host_mediated", true, "host_mediated", true);
        let gw = SecurityEvidenceMockGateway::start(2); // force 3 pages across 5 envelopes
        seed_session(&fx.checkout, fx.machine.path(), &gw.origin);

        let digest = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let (mut admission, mut witness, receipt) = make_evidence_records(
            &fx.checkout,
            &fx.target_rel,
            &fx.target_sha,
            digest,
            BoundaryQualification::ObservedHostMediated,
            ReconciliationStatus::GovernedVerified,
            true,
        );
        admission
            .canonical_targets
            .push(".decapod/config.toml".to_string());
        witness
            .canonical_targets
            .push(".decapod/config.toml".to_string());
        witness.post_exec_target_hashes.insert(
            ".decapod/config.toml".to_string(),
            Some(fx.config_sha.clone()),
        );
        witness.witness_digest = compute_kernel_execution_witness_digest(&witness);
        let canonical = fs::canonicalize(&fx.checkout).unwrap();
        let taint = DurableFlowTaintRecord {
            schema_version: "decapod.durable-flow-taint.v1".to_string(),
            org_id: TEST_ORG.to_string(),
            repo_id: TEST_REPO_NAME.to_string(),
            worktree_id: derive_kernel_worktree_id(&canonical),
            labels: BTreeSet::from(["credential_material".to_string()]),
            source_operation_ids: vec!["op-taint-1".to_string()],
            updated_at_epoch: 1_800_000_005,
        };

        gw.push_request(append_req(
            "n-adm",
            "att-adm",
            digest,
            ActionReceiptStatus::Admitted,
            CloudSecurityEvidencePayload::ActionAdmission {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                admission: Box::new(admission),
            }
            .to_json_value()
            .unwrap(),
        ));
        gw.push_request(append_req(
            "n-claim",
            "att-claim",
            digest,
            ActionReceiptStatus::Started,
            CloudSecurityEvidencePayload::ExecutionClaim {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                admitted_digest: digest.to_string(),
                worktree_id: Some(derive_kernel_worktree_id(&canonical)),
                task_id: Some(TEST_TASK_ID.to_string()),
                operation_id: Some("op-cloud-1".to_string()),
            }
            .to_json_value()
            .unwrap(),
        ));
        gw.push_request(append_req(
            "n-wit",
            "att-wit",
            digest,
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::ExecutionWitness {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                witness: Box::new(witness.clone()),
            }
            .to_json_value()
            .unwrap(),
        ));
        gw.push_request(append_req(
            "n-rec",
            "att-rec",
            digest,
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                receipt: Box::new(receipt.clone()),
                admission: None,
                witness: None,
            }
            .to_json_value()
            .unwrap(),
        ));
        gw.push_request(append_req(
            "n-taint",
            "att-taint",
            "taint-scope",
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::FlowTaint {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                taint: Box::new(taint),
                task_id: Some(TEST_TASK_ID.to_string()),
            }
            .to_json_value()
            .unwrap(),
        ));

        let report = with_cloud_env(fx.machine.path(), &gw.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .expect("Cloud security readiness should succeed without touching corrupt SQLite");

        assert!(
            report.ready,
            "expected Cloud readiness to pass, blockers={:?}",
            report.blockers
        );
        assert!(!report.cloud_evidence_unavailable);
        assert_eq!(
            report.evidence_source.as_deref(),
            Some("cloud_receipt_stream")
        );
        assert_eq!(
            report.witnessed_files,
            vec![".decapod/config.toml".to_string(), fx.target_rel.clone()]
        );
        assert!(report.unwitnessed_files.is_empty());
        assert_eq!(
            report.reconciled_receipt_digests,
            vec![receipt.receipt_digest]
        );
        assert_eq!(report.witness_digests, vec![witness.witness_digest]);
        assert_eq!(
            report.active_flow_taint_labels,
            vec!["credential_material".to_string()]
        );
        assert!(
            report
                .four_question_audit
                .as_ref()
                .is_some_and(|v| v.aggregate_admissible)
        );
        assert_eq!(gw.state.lock().unwrap().stream_calls, 3);
        assert_eq!(fs::read(&fx.historical_db).unwrap(), fx.retained_bytes);
    }

    #[test]
    fn cloud_stale_missing_and_underqualified_evidence_fail_closed() {
        // 1. Missing required evidence (empty Cloud stream)
        let fx = setup_linked_cloud_candidate("host_mediated", true, "host_mediated", true);
        let gw = SecurityEvidenceMockGateway::start(16);
        seed_session(&fx.checkout, fx.machine.path(), &gw.origin);

        let missing = with_cloud_env(fx.machine.path(), &gw.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(!missing.cloud_evidence_unavailable);
        assert_eq!(
            missing.evidence_source.as_deref(),
            Some("cloud_receipt_stream")
        );
        assert!(!missing.ready);
        assert!(
            missing
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_UNWITNESSED_MUTATION")
        );
        assert_eq!(fs::read(&fx.historical_db).unwrap(), fx.retained_bytes);

        // 2. Stale Cloud witness (target bytes changed on disk after witness)
        let digest = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let (admission, witness, receipt) = make_evidence_records(
            &fx.checkout,
            &fx.target_rel,
            "sha256:0000000000000000000000000000000000000000000000000000000000000001",
            digest,
            BoundaryQualification::ObservedHostMediated,
            ReconciliationStatus::GovernedVerified,
            true,
        );
        gw.push_request(append_req(
            "n-stale",
            "att-stale",
            digest,
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                receipt: Box::new(receipt),
                admission: Some(Box::new(admission)),
                witness: Some(Box::new(witness)),
            }
            .to_json_value()
            .unwrap(),
        ));
        let stale = with_cloud_env(fx.machine.path(), &gw.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(!stale.ready);
        assert!(
            stale
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_UNWITNESSED_MUTATION")
        );
        assert!(stale.witnessed_files.is_empty());

        // 3. Under-qualified witness (CooperativeAdapterOnly under host_mediated profile)
        let gw2 = SecurityEvidenceMockGateway::start(16);
        seed_session(&fx.checkout, fx.machine.path(), &gw2.origin);
        let (adm2, wit2, rec2) = make_evidence_records(
            &fx.checkout,
            &fx.target_rel,
            &fx.target_sha,
            digest,
            BoundaryQualification::CooperativeAdapterOnly,
            ReconciliationStatus::GovernedVerified,
            true,
        );
        gw2.push_request(append_req(
            "n-coop",
            "att-coop",
            digest,
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                receipt: Box::new(rec2),
                admission: Some(Box::new(adm2)),
                witness: Some(Box::new(wit2)),
            }
            .to_json_value()
            .unwrap(),
        ));
        let underqual = with_cloud_env(fx.machine.path(), &gw2.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(!underqual.ready);
        assert!(
            underqual
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_UNWITNESSED_MUTATION")
        );
    }

    #[test]
    fn cloud_adverse_unresolved_and_status_spoofed_receipts_block_readiness() {
        // Cooperative profile still blocks on adverse & unresolved Cloud receipts!
        let fx = setup_linked_cloud_candidate("cooperative", false, "cooperative", false);
        let gw = SecurityEvidenceMockGateway::start(16);
        seed_session(&fx.checkout, fx.machine.path(), &gw.origin);

        // 1. Raw unresolved Cloud receipt (Interrupted) -> SECURITY_UNRECONCILED_EXECUTION
        gw.push_request(append_req(
            "n-int",
            "att-int",
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            ActionReceiptStatus::Interrupted,
            json!({"note": "interrupted container execution"}),
        ));
        let unresolved = with_cloud_env(fx.machine.path(), &gw.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(!unresolved.ready);
        assert!(
            unresolved
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_UNRECONCILED_EXECUTION"),
            "expected SECURITY_UNRECONCILED_EXECUTION, got {:?}",
            unresolved.blockers
        );

        // 2. Status-spoofed receipt (claims GovernedVerified but envelope status is Failed)
        //    MUST be rejected and emit SECURITY_ADVERSE_RECEIPT without manufacturing proof.
        let gw2 = SecurityEvidenceMockGateway::start(16);
        seed_session(&fx.checkout, fx.machine.path(), &gw2.origin);
        let digest = "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
        let (adm, wit, rec) = make_evidence_records(
            &fx.checkout,
            &fx.target_rel,
            &fx.target_sha,
            digest,
            BoundaryQualification::ObservedHostMediated,
            ReconciliationStatus::GovernedVerified,
            true,
        );
        gw2.push_request(append_req(
            "n-spoof",
            "att-spoof",
            digest,
            ActionReceiptStatus::Failed,
            CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                receipt: Box::new(rec),
                admission: Some(Box::new(adm)),
                witness: Some(Box::new(wit)),
            }
            .to_json_value()
            .unwrap(),
        ));
        let spoofed = with_cloud_env(fx.machine.path(), &gw2.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(!spoofed.ready);
        assert!(spoofed.reconciled_receipt_digests.is_empty());
        assert!(spoofed.witnessed_files.is_empty());
        assert!(
            spoofed
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_ADVERSE_RECEIPT"),
            "expected SECURITY_ADVERSE_RECEIPT, got {:?}",
            spoofed.blockers
        );
    }

    #[test]
    fn cloud_unloadable_tampered_and_policy_downgrade_fail_closed() {
        // 1. Cloud stream 503 outage -> explicit SECURITY_CLOUD_EVIDENCE_UNAVAILABLE refusal
        let fx = setup_linked_cloud_candidate("host_mediated", true, "host_mediated", true);
        let gw = SecurityEvidenceMockGateway::start(16);
        gw.set_behavior(StreamBehavior::HttpError(
            503,
            "receipt stream temporarily unavailable".to_string(),
        ));
        seed_session(&fx.checkout, fx.machine.path(), &gw.origin);

        let outage = with_cloud_env(fx.machine.path(), &gw.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(outage.cloud_evidence_unavailable);
        assert_eq!(outage.evidence_source.as_deref(), Some("cloud_unavailable"));
        assert!(!outage.ready);
        assert!(
            outage
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE")
        );
        assert_eq!(fs::read(&fx.historical_db).unwrap(), fx.retained_bytes);

        // 2. Tampered hash chain in Cloud receipt stream -> Dactyl rejects -> explicit refusal
        let gw_tamper = SecurityEvidenceMockGateway::start(16);
        let digest = "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        let (adm, wit, rec) = make_evidence_records(
            &fx.checkout,
            &fx.target_rel,
            &fx.target_sha,
            digest,
            BoundaryQualification::ObservedHostMediated,
            ReconciliationStatus::GovernedVerified,
            true,
        );
        gw_tamper.push_request(append_req(
            "n-tamp",
            "att-tamp",
            digest,
            ActionReceiptStatus::Completed,
            CloudSecurityEvidencePayload::ReconcileReceipt {
                schema_version: CLOUD_SECURITY_EVIDENCE_SCHEMA.to_string(),
                receipt: Box::new(rec),
                admission: Some(Box::new(adm)),
                witness: Some(Box::new(wit)),
            }
            .to_json_value()
            .unwrap(),
        ));
        gw_tamper.set_behavior(StreamBehavior::TamperPrevHash);
        seed_session(&fx.checkout, fx.machine.path(), &gw_tamper.origin);

        let tampered = with_cloud_env(fx.machine.path(), &gw_tamper.origin, || {
            verify_security_readiness_for_candidate(&fx.checkout, &fx.store, Some(TEST_TASK_ID))
        })
        .unwrap();
        assert!(tampered.cloud_evidence_unavailable);
        assert!(!tampered.ready);
        assert!(tampered.witnessed_files.is_empty());
        assert!(
            tampered
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE")
        );

        // 3. Accepted security profile anti-downgrade preserved on Cloud cutover candidate
        let fx_down = setup_linked_cloud_candidate("host_mediated", true, "cooperative", false);
        let downgraded = verify_security_readiness_for_candidate(
            &fx_down.checkout,
            &fx_down.store,
            Some(TEST_TASK_ID),
        )
        .unwrap();
        assert!(!downgraded.ready);
        assert!(downgraded.require_causal_witness);
        assert!(
            downgraded
                .blockers
                .iter()
                .any(|b| b.code == "SECURITY_POLICY_DOWNGRADE"),
            "expected SECURITY_POLICY_DOWNGRADE, got {:?}",
            downgraded.blockers
        );
        assert_eq!(
            fs::read(&fx_down.historical_db).unwrap(),
            fx_down.retained_bytes
        );
    }
}
