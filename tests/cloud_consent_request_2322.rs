//! Integration proofs for #2322 (related to #1949 and #2294):
//! Complete sender-bound Cloud consent requests and readback in the released CLI.
//!
//! Verifies against a clean loopback authorized service fixture implementing the
//! merged Propodus #570 (`102`/`103`/`104` + `device-sessions.ts` + `governance.ts`)
//! wire contract:
//! - Agent-initiated consent request over signed DPoP Cloud transport
//!   (`propodus_governance_agent_v1` `action="request_exception"`), returning a
//!   bounded confirmation link and stable operation identifier (`request_id` /
//!   `operation_id`) carrying NO grant.
//! - Lost-response `uncertain` outcome and idempotent reconciliation using the
//!   identical operation identifier.
//! - Distinct requesting agent sessions vs distinct human maintainer decision-making
//!   session (requesting session cannot self-authorize; cross-account sessions cannot
//!   poll or resolve another agent's consent request).
//! - All 5 adversarial non-live outcomes (`pending`, `denied`, `expired`, `superseded`,
//!   `uncertain`) plus revoked live authority, candidate-binding tampering, and
//!   confirmation-link tampering.
//! - Preservation of Local approval / Ed25519 receipts and historical Cloud receipt
//!   verification (`verify_decision`), with ZERO human CLI commands.
#![cfg(feature = "supabase-cloud")]
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

use decapod::core::cloud_client::connect_control;
use decapod::core::cloud_dpop::verify_dpop_proof;
use decapod::core::cloud_session::{Phase, Session, SessionState, SessionStore};
use decapod::core::proof::{ProjectProofConfig, ProofDef};
use decapod::core::readiness_profile::ProfileDeclaration;
use decapod::core::repo_identity::resolve_repository_identity;
use decapod::core::repository_profile::{
    self, RepositoryContract, RepositoryExecution, SourceCoverage,
};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tempfile::TempDir;

const PROJECT: &str = "DecapodLabs/cloud-consent-2322";
const ORG_ID: &str = "00000000-0000-4000-8000-000000000001";
const GITHUB_REPO_ID: i64 = 987_654_321;
const GITHUB_OWNER_ID: i64 = 123_456;

const AGENT_A_BOOTSTRAP_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.agent_a_bootstrap.sig";
const AGENT_B_BOOTSTRAP_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.agent_b_bootstrap.sig";
const MAINTAINER_HUMAN_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.maintainer_aal2.sig";

const ACCOUNT_AGENT_A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const ACCOUNT_AGENT_B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const ACCOUNT_MAINTAINER: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const MAINTAINER_GH_ID: i64 = 4242;

const CAPABILITY: &str = "governance.exception.authorize";

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn decapod_bin() -> PathBuf {
    let raw = env!("CARGO_BIN_EXE_decapod");
    Path::new(raw)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(raw))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("/usr/bin/git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Consent Fixture")
        .env("GIT_COMMITTER_NAME", "Consent Fixture")
        .env("GIT_AUTHOR_EMAIL", "consent@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "consent@example.invalid")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?} failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn rfc3339_offset(delta_secs: i64) -> String {
    use time::format_description::well_known::Rfc3339;
    let ts = time::OffsetDateTime::now_utc() + time::Duration::seconds(delta_secs);
    ts.format(&Rfc3339).expect("format rfc3339")
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug)]
struct DevicePrincipal {
    account_id: String,
    jkt: String,
    access_token: String,
}

#[derive(Clone, Debug)]
struct ConsentRequestRow {
    request_id: String,
    requested_by_account_id: String,
    capability: String,
    obligation_id: String,
    base_commit: String,
    candidate_commit: String,
    affected_commit: String,
    tree_oid: String,
    rationale: String,
    consequences: String,
    status: String,
    decision_event_id: Option<String>,
    created_at: String,
    updated_at: String,
    expires_at: String,
    authority_generation: i64,
}

#[derive(Clone, Debug)]
struct DecisionEventRow {
    event_id: String,
    event_kind: String, // "exception_authorize" | "exception_deny"
    authority_generation: i64,
    actor_account_id: String,
    actor_github_user_id: i64,
    authority_basis: String,
    obligation_id: String,
    base_commit: String,
    candidate_commit: String,
    affected_commit: String,
    tree_oid: String,
    reason: String,
    created_at: String,
    decision_expires_at: Option<String>,
    authority_expires_at: String,
}

#[derive(Clone, Debug)]
struct GovernanceFixtureState {
    origin: String,
    authority_generation: i64,
    authority_revoked: bool,
    pending_enroll_account: BTreeMap<String, String>, // challenge_id -> account_id
    enrolled_by_jkt: BTreeMap<String, String>,        // jkt -> account_id
    sessions_by_token: BTreeMap<String, DevicePrincipal>,
    requests: BTreeMap<String, ConsentRequestRow>,
    decisions: BTreeMap<String, DecisionEventRow>,
    request_create_count: usize,
    drop_next_request_after_commit: bool,
    drop_next_poll_response: bool,
    drop_next_resolve_response: bool,
    tamper_next_consent_url: Option<String>,
    tamper_next_poll_candidate: Option<String>,
    control_calls: Vec<(String, String, String)>, // (account_id, rpc, action)
}

impl GovernanceFixtureState {
    fn new(origin: String) -> Self {
        Self {
            origin,
            authority_generation: 1,
            authority_revoked: false,
            pending_enroll_account: BTreeMap::new(),
            enrolled_by_jkt: BTreeMap::new(),
            sessions_by_token: BTreeMap::new(),
            requests: BTreeMap::new(),
            decisions: BTreeMap::new(),
            request_create_count: 0,
            drop_next_request_after_commit: false,
            drop_next_poll_response: false,
            drop_next_resolve_response: false,
            tamper_next_consent_url: None,
            tamper_next_poll_candidate: None,
            control_calls: Vec::new(),
        }
    }

    fn consent_url(&self, request_id: &str) -> String {
        format!(
            "https://decapodlabs.ai/darkmatter/?governance_request={request_id}&project_id={}",
            PROJECT.replace('/', "%2F")
        )
    }

    fn decision_is_live(&self, ev: &DecisionEventRow) -> bool {
        if self.authority_revoked || ev.authority_generation != self.authority_generation {
            return false;
        }
        use time::format_description::well_known::Rfc3339;
        let now = time::OffsetDateTime::now_utc();
        let dec_live = ev
            .decision_expires_at
            .as_deref()
            .and_then(|s| time::OffsetDateTime::parse(s, &Rfc3339).ok())
            .is_some_and(|ts| ts > now);
        let auth_live = time::OffsetDateTime::parse(&ev.authority_expires_at, &Rfc3339)
            .ok()
            .is_some_and(|ts| ts > now);
        dec_live && auth_live
    }
}

struct CloudConsentServer {
    origin: String,
    state: Arc<Mutex<GovernanceFixtureState>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CloudConsentServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(GovernanceFixtureState::new(origin.clone())));
        let stop = Arc::new(AtomicBool::new(false));
        let st_clone = Arc::clone(&state);
        let stop_clone = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => Self::serve(&mut stream, &st_clone),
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

    /// Invoke the distinct human maintainer endpoint (`POST /functions/v1/decapod-onboarding/governance-decisions`)
    /// directly over HTTP using `MAINTAINER_HUMAN_JWT` (proving distinct decision-making session and
    /// zero human CLI commands).
    fn human_decide(&self, bearer: &str, payload: Value) -> (u16, Value) {
        let addr = self
            .origin
            .strip_prefix("http://")
            .expect("http loopback origin");
        let mut stream = TcpStream::connect(addr).expect("connect loopback");
        let body = payload.to_string();
        let req = format!(
            "POST /functions/v1/decapod-onboarding/governance-decisions HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Authorization: {bearer}\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).expect("write request");
        let mut resp = String::new();
        stream.read_to_string(&mut resp).expect("read response");
        let (head, body_raw) = resp.split_once("\r\n\r\n").expect("http response");
        let status: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .expect("http status");
        let parsed: Value = serde_json::from_str(body_raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    fn account_for_bootstrap_bearer(auth: Option<&str>) -> Option<&'static str> {
        match auth {
            Some(a) if a == format!("Bearer {AGENT_A_BOOTSTRAP_JWT}") => Some(ACCOUNT_AGENT_A),
            Some(a) if a == format!("Bearer {AGENT_B_BOOTSTRAP_JWT}") => Some(ACCOUNT_AGENT_B),
            Some(a) if a == format!("Bearer {MAINTAINER_HUMAN_JWT}") => Some(ACCOUNT_MAINTAINER),
            _ => None,
        }
    }

    fn serve(stream: &mut TcpStream, state: &Arc<Mutex<GovernanceFixtureState>>) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut bytes = Vec::new();
        let body_start = loop {
            let mut buf = [0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            bytes.extend_from_slice(&buf[..n]);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_raw = String::from_utf8_lossy(&bytes[..body_start]).to_string();
        let mut headers = BTreeMap::new();
        for line in header_raw.lines().skip(1) {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        while bytes.len() < body_start + len {
            let mut buf = [0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            bytes.extend_from_slice(&buf[..n]);
        }
        let mut req_line = header_raw.lines().next().unwrap_or("").split_whitespace();
        let method = req_line.next().unwrap_or("POST").to_string();
        let path = req_line.next().unwrap_or("").to_string();
        let body: Value = if len == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&bytes[body_start..body_start + len]).unwrap_or(Value::Null)
        };
        let auth = headers.get("authorization").cloned();
        let dpop = headers.get("dpop").cloned();
        let now_secs = time::OffsetDateTime::now_utc().unix_timestamp();

        let mut st = state.lock().unwrap();
        let origin = st.origin.clone();

        let (status, resp): (u16, Value) = match path.as_str() {
            "/functions/v1/decapod-onboarding/config" => (
                200,
                json!({
                    "version": 1,
                    "project_origin": origin,
                    "publishable_key": "sb_publishable_2322",
                    "schema": "dactyl_api",
                }),
            ),
            "/functions/v1/decapod-onboarding/account-status"
            | "/functions/v1/decapod-onboarding/account-register" => {
                if let Some(acc) = Self::account_for_bootstrap_bearer(auth.as_deref()) {
                    (
                        200,
                        json!({
                            "version": 1,
                            "account_id": acc,
                            "project_id": PROJECT,
                            "repository": PROJECT,
                            "organization_id": ORG_ID,
                            "status": "active",
                            "backend_authorized": true,
                            "resource_limits": {
                                "plan_tier": "pro",
                                "paid_overages": {"status": "healthy"}
                            }
                        }),
                    )
                } else {
                    (401, json!({"error": {"code": "invalid_token"}}))
                }
            }
            "/functions/v1/decapod-onboarding/device-challenge" => {
                if let Some(acc) = Self::account_for_bootstrap_bearer(auth.as_deref()) {
                    let cid = format!(
                        "11111111-1111-4111-8111-{:012x}",
                        st.pending_enroll_account.len() + 1
                    );
                    st.pending_enroll_account
                        .insert(cid.clone(), acc.to_string());
                    (
                        200,
                        json!({
                            "version": 1,
                            "challenge_id": cid,
                            "nonce": "nonce-2322",
                            "audience": origin,
                        }),
                    )
                } else {
                    (401, json!({"error": {"code": "invalid_token"}}))
                }
            }
            "/functions/v1/decapod-onboarding/device-enroll" => {
                let Some(acc) = Self::account_for_bootstrap_bearer(auth.as_deref()) else {
                    drop(st);
                    Self::write_json(stream, 401, &json!({"error": {"code": "invalid_token"}}));
                    return;
                };
                let bearer_tok = auth.as_deref().unwrap().strip_prefix("Bearer ").unwrap();
                let jwt = dpop.as_deref().expect("DPoP header on device-enroll");
                let full_url = format!("{origin}{path}");
                let verified = verify_dpop_proof(
                    jwt,
                    &method,
                    &full_url,
                    Some(bearer_tok),
                    Some("nonce-2322"),
                    Some(&origin),
                    now_secs,
                )
                .expect("valid device-enroll DPoP proof");
                st.enrolled_by_jkt
                    .insert(verified.jkt.clone(), acc.to_string());
                (
                    200,
                    json!({
                        "version": 1,
                        "device_key_id": format!("22222222-2222-4222-8222-{:012x}", st.enrolled_by_jkt.len()),
                        "jkt": verified.jkt,
                        "status": "enrolled",
                    }),
                )
            }
            "/functions/v1/decapod-onboarding/device-session" => {
                let Some(acc) = Self::account_for_bootstrap_bearer(auth.as_deref()) else {
                    drop(st);
                    Self::write_json(stream, 401, &json!({"error": {"code": "invalid_token"}}));
                    return;
                };
                let bearer_tok = auth.as_deref().unwrap().strip_prefix("Bearer ").unwrap();
                let jwt = dpop.as_deref().expect("DPoP header on device-session");
                let full_url = format!("{origin}{path}");
                let verified = verify_dpop_proof(
                    jwt,
                    &method,
                    &full_url,
                    Some(bearer_tok),
                    None,
                    None,
                    now_secs,
                )
                .expect("valid device-session DPoP proof");
                assert_eq!(
                    st.enrolled_by_jkt.get(&verified.jkt).map(String::as_str),
                    Some(acc)
                );
                let idx = st.sessions_by_token.len() + 1;
                let at = format!("dpc_at_2322_session_{idx}");
                let rt = format!("dpc_rt_2322_session_{idx}");
                let dkid = format!("22222222-2222-4222-8222-{idx:012x}");
                st.sessions_by_token.insert(
                    at.clone(),
                    DevicePrincipal {
                        account_id: acc.to_string(),
                        jkt: verified.jkt,
                        access_token: at.clone(),
                    },
                );
                (
                    200,
                    json!({
                        "version": 1,
                        "token_type": "DPoP",
                        "access_token": at,
                        "refresh_token": rt,
                        "expires_in": 3600,
                        "device_key_id": dkid,
                    }),
                )
            }
            "/functions/v1/decapod-onboarding/cloud-control" => {
                // Enforce real DPoP proof + device session binding!
                let Some(token) = auth.as_deref().and_then(|a| a.strip_prefix("DPoP ")) else {
                    drop(st);
                    Self::write_json(stream, 401, &json!({"error": {"code": "invalid_token"}}));
                    return;
                };
                let Some(principal) = st.sessions_by_token.get(token).cloned() else {
                    drop(st);
                    Self::write_json(stream, 401, &json!({"error": {"code": "invalid_token"}}));
                    return;
                };
                let Some(jwt) = dpop.as_deref() else {
                    drop(st);
                    Self::write_json(
                        stream,
                        401,
                        &json!({"error": {"code": "invalid_dpop_proof"}}),
                    );
                    return;
                };
                let full_url = format!("{origin}{path}");
                let verified = match verify_dpop_proof(
                    jwt,
                    &method,
                    &full_url,
                    Some(&principal.access_token),
                    None,
                    None,
                    now_secs,
                ) {
                    Ok(v) if v.jkt == principal.jkt => v,
                    _ => {
                        drop(st);
                        Self::write_json(
                            stream,
                            401,
                            &json!({"error": {"code": "invalid_dpop_proof"}}),
                        );
                        return;
                    }
                };
                let _ = verified;

                let target_fn = body["function"].as_str().unwrap_or("");
                let req = &body["request"];
                let action = req["action"].as_str().unwrap_or("");
                st.control_calls.push((
                    principal.account_id.clone(),
                    target_fn.to_string(),
                    action.to_string(),
                ));

                // Mirror Propodus device-sessions.ts: propodus_governance_v1 is BLOCKED over DPoP!
                if target_fn != "propodus_governance_agent_v1" {
                    (
                        403,
                        json!({"error": {"code": "authorization_denied", "message": "rpc not allowed on DPoP cloud-control"}}),
                    )
                } else {
                    Self::handle_governance_agent(&mut st, &principal, req)
                }
            }
            "/functions/v1/decapod-onboarding/governance-decisions" => {
                // Mirror Propodus governance.ts: strictly human maintainer JWT; rejects DPoP!
                if auth
                    .as_deref()
                    .is_some_and(|a| a.starts_with("DPoP ") || a.contains("dpc_at_"))
                    || dpop.is_some()
                {
                    (
                        403,
                        json!({"error": {"code": "mfa_step_up_required", "message": "DPoP device session cannot make governance decisions"}}),
                    )
                } else if auth.as_deref() != Some(&format!("Bearer {MAINTAINER_HUMAN_JWT}")) {
                    (
                        403,
                        json!({"error": {"code": "governance_authority_denied", "message": "maintainer authority required"}}),
                    )
                } else {
                    Self::handle_human_governance_decision(&mut st, &body)
                }
            }
            "/rest/v1/rpc/propodus_governance_v1" => {
                // Legacy human bearer JWT surface (historical receipt verify_decision).
                if auth.as_deref() != Some(&format!("Bearer {MAINTAINER_HUMAN_JWT}"))
                    && auth.as_deref() != Some(&format!("Bearer {AGENT_A_BOOTSTRAP_JWT}"))
                {
                    (
                        401,
                        json!({"code": "invalid_token", "message": "unauthorized"}),
                    )
                } else {
                    let req = body.get("request").unwrap_or(&body);
                    Self::handle_verify_decision(&st, req)
                }
            }
            _ => (404, json!({"error": {"code": "not_found", "path": path}})),
        };

        drop(st);
        Self::write_json(stream, status, &resp);
    }

    fn handle_governance_agent(
        st: &mut GovernanceFixtureState,
        principal: &DevicePrincipal,
        req: &Value,
    ) -> (u16, Value) {
        let action = req["action"].as_str().unwrap_or("");
        if matches!(
            action,
            "authorize_exception"
                | "deny_exception"
                | "grant_lead"
                | "revoke_lead"
                | "reconcile"
                | "bind_repo"
                | "refresh_repo"
                | "suspend_repo"
                | "verify_admin"
                | "revoke_admin"
        ) {
            return (
                403,
                json!({"error": {"code": "authorization_denied", "message": "DPoP agent session cannot authorize or deny"}}),
            );
        }
        if req["project_id"].as_str() != Some(PROJECT) {
            return (403, json!({"error": {"code": "authorization_denied"}}));
        }

        match action {
            "request_exception" => {
                let req_id = req["request_id"].as_str().unwrap_or("").to_string();
                let obligation = req["obligation_id"].as_str().unwrap_or("").to_string();
                let base = req["base_commit"].as_str().unwrap_or("").to_string();
                let cand = req["candidate_commit"].as_str().unwrap_or("").to_string();
                let aff = req["affected_commit"].as_str().unwrap_or("").to_string();
                let tree = req["tree_oid"].as_str().unwrap_or("").to_string();
                let rationale = req["rationale"].as_str().unwrap_or("").to_string();
                let consequences = req["consequences"].as_str().unwrap_or("").to_string();
                let ttl = req["expires_in_seconds"].as_i64().unwrap_or(3600);

                let (row, reused) = if let Some(existing) = st.requests.get(&req_id).cloned() {
                    if existing.requested_by_account_id != principal.account_id
                        || existing.obligation_id != obligation
                        || existing.base_commit != base
                        || existing.candidate_commit != cand
                        || existing.affected_commit != aff
                        || existing.tree_oid != tree
                        || existing.rationale != rationale
                        || existing.consequences != consequences
                    {
                        return (409, json!({"error": {"code": "request_conflict"}}));
                    }
                    (existing, true)
                } else if let Some(existing) = st.requests.values().find(|r| {
                    r.status == "pending"
                        && r.obligation_id == obligation
                        && r.base_commit == base
                        && r.candidate_commit == cand
                        && r.affected_commit == aff
                        && r.tree_oid == tree
                }) {
                    if existing.requested_by_account_id != principal.account_id {
                        return (409, json!({"error": {"code": "request_conflict"}}));
                    }
                    (existing.clone(), true)
                } else {
                    let now_iso = rfc3339_offset(0);
                    let exp_iso = rfc3339_offset(ttl);
                    let row = ConsentRequestRow {
                        request_id: req_id.clone(),
                        requested_by_account_id: principal.account_id.clone(),
                        capability: CAPABILITY.to_string(),
                        obligation_id: obligation,
                        base_commit: base,
                        candidate_commit: cand,
                        affected_commit: aff,
                        tree_oid: tree,
                        rationale,
                        consequences,
                        status: "pending".to_string(),
                        decision_event_id: None,
                        created_at: now_iso.clone(),
                        updated_at: now_iso,
                        expires_at: exp_iso,
                        authority_generation: st.authority_generation,
                    };
                    st.requests.insert(req_id.clone(), row.clone());
                    st.request_create_count += 1;
                    (row, false)
                };

                if st.drop_next_request_after_commit {
                    st.drop_next_request_after_commit = false;
                    return (
                        502,
                        json!({"error": {"code": "outcome_unknown", "message": "simulated lost response after commit"}}),
                    );
                }

                let consent_url = st
                    .tamper_next_consent_url
                    .take()
                    .unwrap_or_else(|| st.consent_url(&row.request_id));

                (
                    200,
                    json!({
                        "version": 1,
                        "status": row.status,
                        "request_id": row.request_id,
                        "organization_id": ORG_ID,
                        "project_id": PROJECT,
                        "github_repository_id": GITHUB_REPO_ID,
                        "authority_generation": row.authority_generation,
                        "capability": row.capability,
                        "obligation_id": row.obligation_id,
                        "base_commit": row.base_commit,
                        "candidate_commit": row.candidate_commit,
                        "affected_commit": row.affected_commit,
                        "tree_oid": row.tree_oid,
                        "rationale": row.rationale,
                        "consequences": row.consequences,
                        "expires_at": row.expires_at,
                        "consent_url": consent_url,
                        "reused_existing": reused,
                    }),
                )
            }
            "poll_request" => {
                if st.drop_next_poll_response {
                    st.drop_next_poll_response = false;
                    return (
                        502,
                        json!({"error": {"code": "outcome_unknown", "message": "simulated lost poll response"}}),
                    );
                }
                let req_id = req["request_id"].as_str().unwrap_or("");
                let Some(row) = st.requests.get(req_id).cloned() else {
                    return (404, json!({"error": {"code": "request_not_found"}}));
                };
                // Sender-bound readback: only requesting account can observe its request!
                if row.requested_by_account_id != principal.account_id {
                    return (404, json!({"error": {"code": "request_not_found"}}));
                }
                let mut decision_payload = Value::Null;
                let mut denial_payload = Value::Null;
                if row.status == "authorized"
                    && let Some(dec_id) = &row.decision_event_id
                    && let Some(ev) = st.decisions.get(dec_id)
                {
                    let live = st.decision_is_live(ev);
                    let dec_status = if live || !st.authority_revoked {
                        use time::format_description::well_known::Rfc3339;
                        let not_expired = ev
                            .decision_expires_at
                            .as_deref()
                            .and_then(|s| time::OffsetDateTime::parse(s, &Rfc3339).ok())
                            .is_some_and(|ts| ts > time::OffsetDateTime::now_utc());
                        if not_expired {
                            "valid_historical_exception"
                        } else {
                            "expired_historical_exception"
                        }
                    } else {
                        "valid_historical_exception"
                    };
                    decision_payload = json!({
                        "status": dec_status,
                        "decision_id": ev.event_id,
                        "capability": CAPABILITY,
                        "github_repository_id": GITHUB_REPO_ID,
                        "github_owner_id": GITHUB_OWNER_ID,
                        "authority_generation": ev.authority_generation,
                        "current_generation_matches": ev.authority_generation == st.authority_generation,
                        "live_valid": live,
                        "actor_account_id": ev.actor_account_id,
                        "actor_github_user_id": ev.actor_github_user_id,
                        "authority_basis": ev.authority_basis,
                        "delegation_grant_id": Value::Null,
                        "obligation_id": ev.obligation_id,
                        "base_commit": ev.base_commit,
                        "candidate_commit": ev.candidate_commit,
                        "affected_commit": ev.affected_commit,
                        "tree_oid": ev.tree_oid,
                        "reason": ev.reason,
                        "issued_at": ev.created_at,
                        "expires_at": ev.decision_expires_at,
                        "proof_status": "not_established_by_exception",
                        "history_proven": false,
                    });
                } else if row.status == "denied"
                    && let Some(dec_id) = &row.decision_event_id
                    && let Some(ev) = st.decisions.get(dec_id)
                {
                    denial_payload = json!({
                        "decision_id": ev.event_id,
                        "actor_account_id": ev.actor_account_id,
                        "actor_github_user_id": ev.actor_github_user_id,
                        "authority_basis": ev.authority_basis,
                        "reason": ev.reason,
                        "decided_at": ev.created_at,
                    });
                }
                let candidate = st
                    .tamper_next_poll_candidate
                    .take()
                    .unwrap_or_else(|| row.candidate_commit.clone());
                let consent_url = st.consent_url(&row.request_id);
                (
                    200,
                    json!({
                        "version": 1,
                        "status": row.status,
                        "request_id": row.request_id,
                        "organization_id": ORG_ID,
                        "project_id": PROJECT,
                        "github_repository_id": GITHUB_REPO_ID,
                        "authority_generation": row.authority_generation,
                        "capability": row.capability,
                        "obligation_id": row.obligation_id,
                        "base_commit": row.base_commit,
                        "candidate_commit": candidate,
                        "affected_commit": row.affected_commit,
                        "tree_oid": row.tree_oid,
                        "rationale": row.rationale,
                        "consequences": row.consequences,
                        "decision_event_id": row.decision_event_id,
                        "created_at": row.created_at,
                        "updated_at": row.updated_at,
                        "expires_at": row.expires_at,
                        "consent_url": consent_url,
                        "decision": decision_payload,
                        "denial": denial_payload,
                    }),
                )
            }
            "resolve_live_decision" => {
                if st.drop_next_resolve_response {
                    st.drop_next_resolve_response = false;
                    return (
                        502,
                        json!({"error": {"code": "outcome_unknown", "message": "simulated lost resolve response"}}),
                    );
                }
                let obligation = req["obligation_id"].as_str().unwrap_or("");
                let base = req["base_commit"].as_str().unwrap_or("");
                let cand = req["candidate_commit"].as_str().unwrap_or("");
                let tree = req["tree_oid"].as_str().unwrap_or("");
                // Sender-bound live resolution (matches Propodus 103 lines 924-955):
                let found = st.requests.values().find_map(|r| {
                    if r.requested_by_account_id != principal.account_id || r.status != "authorized"
                    {
                        return None;
                    }
                    let dec_id = r.decision_event_id.as_deref()?;
                    let ev = st.decisions.get(dec_id)?;
                    if ev.event_kind == "exception_authorize"
                        && ev.obligation_id == obligation
                        && ev.base_commit == base
                        && ev.candidate_commit == cand
                        && ev.tree_oid == tree
                        && st.decision_is_live(ev)
                    {
                        Some((r.request_id.clone(), ev.clone()))
                    } else {
                        None
                    }
                });
                let Some((req_id, ev)) = found else {
                    return (404, json!({"error": {"code": "decision_not_found"}}));
                };
                (
                    200,
                    json!({
                        "version": 1,
                        "status": "valid_historical_exception",
                        "decision_id": ev.event_id,
                        "request_id": req_id,
                        "capability": CAPABILITY,
                        "organization_id": ORG_ID,
                        "project_id": PROJECT,
                        "github_repository_id": GITHUB_REPO_ID,
                        "github_owner_id": GITHUB_OWNER_ID,
                        "authority_generation": ev.authority_generation,
                        "current_generation_matches": true,
                        "actor_account_id": ev.actor_account_id,
                        "actor_github_user_id": ev.actor_github_user_id,
                        "authority_basis": ev.authority_basis,
                        "delegation_grant_id": Value::Null,
                        "authority_observed_at": ev.created_at,
                        "authority_expires_at": ev.authority_expires_at,
                        "obligation_id": ev.obligation_id,
                        "base_commit": ev.base_commit,
                        "candidate_commit": ev.candidate_commit,
                        "affected_commit": ev.affected_commit,
                        "tree_oid": ev.tree_oid,
                        "reason": ev.reason,
                        "issued_at": ev.created_at,
                        "expires_at": ev.decision_expires_at,
                        "proof_status": "not_established_by_exception",
                        "history_proven": false,
                    }),
                )
            }
            "verify_decision" => Self::handle_verify_decision(st, req),
            _ => (400, json!({"error": {"code": "invalid_request"}})),
        }
    }

    fn handle_verify_decision(st: &GovernanceFixtureState, req: &Value) -> (u16, Value) {
        let dec_id = req["decision_id"].as_str().unwrap_or("");
        let Some(ev) = st
            .decisions
            .get(dec_id)
            .filter(|e| e.event_kind == "exception_authorize")
        else {
            return (404, json!({"error": {"code": "decision_not_found"}}));
        };
        if req
            .get("candidate_commit")
            .and_then(Value::as_str)
            .is_some_and(|c| c != ev.candidate_commit)
            || req
                .get("tree_oid")
                .and_then(Value::as_str)
                .is_some_and(|t| t != ev.tree_oid)
        {
            return (409, json!({"error": {"code": "decision_binding_mismatch"}}));
        }
        use time::format_description::well_known::Rfc3339;
        let not_expired = ev
            .decision_expires_at
            .as_deref()
            .and_then(|s| time::OffsetDateTime::parse(s, &Rfc3339).ok())
            .is_some_and(|ts| ts > time::OffsetDateTime::now_utc());
        (
            200,
            json!({
                "version": 1,
                "status": if not_expired { "valid_historical_exception" } else { "expired_historical_exception" },
                "decision_id": ev.event_id,
                "capability": CAPABILITY,
                "organization_id": ORG_ID,
                "project_id": PROJECT,
                "github_repository_id": GITHUB_REPO_ID,
                "github_owner_id": GITHUB_OWNER_ID,
                "authority_generation": ev.authority_generation,
                "current_generation_matches": ev.authority_generation == st.authority_generation,
                "actor_account_id": ev.actor_account_id,
                "actor_github_user_id": ev.actor_github_user_id,
                "authority_basis": ev.authority_basis,
                "delegation_grant_id": Value::Null,
                "authority_observed_at": ev.created_at,
                "authority_expires_at": ev.authority_expires_at,
                "obligation_id": ev.obligation_id,
                "base_commit": ev.base_commit,
                "candidate_commit": ev.candidate_commit,
                "affected_commit": ev.affected_commit,
                "tree_oid": ev.tree_oid,
                "reason": ev.reason,
                "issued_at": ev.created_at,
                "expires_at": ev.decision_expires_at,
                "proof_status": "not_established_by_exception",
                "history_proven": false,
            }),
        )
    }

    fn handle_human_governance_decision(
        st: &mut GovernanceFixtureState,
        body: &Value,
    ) -> (u16, Value) {
        let action = body["action"].as_str().unwrap_or("");
        let req_id = body["request_id"].as_str().unwrap_or("");
        let reason = body["reason"].as_str().unwrap_or("maintainer decision");
        let Some(mut row) = st.requests.get(req_id).cloned() else {
            return (404, json!({"error": {"code": "request_not_found"}}));
        };
        if row.status != "pending" {
            return (409, json!({"error": {"code": "request_conflict"}}));
        }
        let now_iso = rfc3339_offset(0);
        let dec_id = body["decision_id"]
            .as_str()
            .unwrap_or("dddddddd-dddd-4ddd-8ddd-dddddddddddd")
            .to_string();
        let ttl = body["expires_in_seconds"].as_i64().unwrap_or(3600);
        match action {
            "authorize" => {
                let exp_iso = rfc3339_offset(ttl);
                let ev = DecisionEventRow {
                    event_id: dec_id.clone(),
                    event_kind: "exception_authorize".to_string(),
                    authority_generation: st.authority_generation,
                    actor_account_id: ACCOUNT_MAINTAINER.to_string(),
                    actor_github_user_id: MAINTAINER_GH_ID,
                    authority_basis: "verified_repo_admin".to_string(),
                    obligation_id: row.obligation_id.clone(),
                    base_commit: row.base_commit.clone(),
                    candidate_commit: row.candidate_commit.clone(),
                    affected_commit: row.affected_commit.clone(),
                    tree_oid: row.tree_oid.clone(),
                    reason: reason.to_string(),
                    created_at: now_iso.clone(),
                    decision_expires_at: Some(exp_iso.clone()),
                    authority_expires_at: rfc3339_offset(7200),
                };
                row.status = "authorized".to_string();
                row.decision_event_id = Some(dec_id.clone());
                row.updated_at = now_iso;
                st.decisions.insert(dec_id.clone(), ev);
                st.requests.insert(req_id.to_string(), row);
                (
                    200,
                    json!({
                        "version": 1,
                        "status": "authorized",
                        "request_id": req_id,
                        "decision_id": dec_id,
                        "expires_at": exp_iso,
                    }),
                )
            }
            "deny" => {
                let ev = DecisionEventRow {
                    event_id: dec_id.clone(),
                    event_kind: "exception_deny".to_string(),
                    authority_generation: st.authority_generation,
                    actor_account_id: ACCOUNT_MAINTAINER.to_string(),
                    actor_github_user_id: MAINTAINER_GH_ID,
                    authority_basis: "verified_repo_admin".to_string(),
                    obligation_id: row.obligation_id.clone(),
                    base_commit: row.base_commit.clone(),
                    candidate_commit: row.candidate_commit.clone(),
                    affected_commit: row.affected_commit.clone(),
                    tree_oid: row.tree_oid.clone(),
                    reason: reason.to_string(),
                    created_at: now_iso.clone(),
                    decision_expires_at: None,
                    authority_expires_at: rfc3339_offset(7200),
                };
                row.status = "denied".to_string();
                row.decision_event_id = Some(dec_id.clone());
                row.updated_at = now_iso;
                st.decisions.insert(dec_id.clone(), ev);
                st.requests.insert(req_id.to_string(), row);
                (
                    200,
                    json!({
                        "version": 1,
                        "status": "denied",
                        "request_id": req_id,
                        "decision_id": dec_id,
                        "reason": reason,
                    }),
                )
            }
            _ => (400, json!({"error": {"code": "invalid_request"}})),
        }
    }

    fn write_json(stream: &mut TcpStream, status: u16, body: &Value) {
        let encoded = body.to_string();
        let reason = match status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            409 => "Conflict",
            502 => "Bad Gateway",
            _ => "Error",
        };
        let reply = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{encoded}",
            encoded.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    }
}

impl Drop for CloudConsentServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn build_policy_config(backend: &str, sources_digest: &str, proof: &ProjectProofConfig) -> String {
    let mut proof_clone = proof.clone();
    proof_clone.required_profile = Some(ProfileDeclaration {
        id: repository_profile::REQUIRED_PROFILE.to_string(),
        reviewed_sources_digest: sources_digest.to_string(),
    });
    let proof_toml = toml::Value::try_from(&proof_clone).expect("serialize proof config");
    let mut doc = toml::map::Map::new();
    doc.insert("schema_version".into(), toml::Value::String("1.0.0".into()));
    let mut init = toml::map::Map::new();
    init.insert(
        "diagram_style".into(),
        toml::Value::String("mermaid".into()),
    );
    init.insert("entrypoints".into(), toml::Value::Array(Vec::new()));
    doc.insert("init".into(), toml::Value::Table(init));
    let mut repo = toml::map::Map::new();
    repo.insert(
        "product_name".into(),
        toml::Value::String("cloud-consent-fixture".into()),
    );
    repo.insert(
        "product_summary".into(),
        toml::Value::String("Sender-bound Cloud consent fixture".into()),
    );
    repo.insert(
        "architecture_direction".into(),
        toml::Value::String("cli".into()),
    );
    repo.insert("base_branch".into(), toml::Value::String("master".into()));
    repo.insert("backend".into(), toml::Value::String(backend.into()));
    repo.insert("container_workspaces".into(), toml::Value::Boolean(false));
    doc.insert("repo".into(), toml::Value::Table(repo));
    doc.insert("proof".into(), proof_toml);
    toml::to_string_pretty(&toml::Value::Table(doc)).expect("encode config.toml")
}

fn build_proof_contract() -> (ProjectProofConfig, String) {
    let def = ProofDef {
        name: "check-script".to_string(),
        command: "/usr/bin/python3".to_string(),
        args: vec!["scripts/check.py".to_string()],
        description: "Run repo check".to_string(),
        required: true,
    };
    let mut contract = RepositoryContract {
        canonical_local_target: true,
        reviewed_commands_digest: String::new(),
        source_coverage: vec![SourceCoverage {
            source: ".github/workflows/decapod-validate.yml".to_string(),
            commands: vec![def.name.clone()],
            ci_only: false,
            reason: None,
        }],
        executions: BTreeMap::from([(
            def.name.clone(),
            RepositoryExecution {
                program: "/usr/bin/python3".to_string(),
                toolchain_files: BTreeMap::new(),
                platforms: BTreeMap::new(),
                environment: BTreeMap::new(),
                directory: ".".to_string(),
                timeout_seconds: 15,
            },
        )]),
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    };
    let cmd_digest =
        repository_profile::command_contract_digest(std::slice::from_ref(&def), &contract)
            .expect("command contract digest");
    contract.reviewed_commands_digest = cmd_digest.clone();
    let proof = ProjectProofConfig {
        validation_github_actions_preflights: false,
        commands: vec![def],
        required_profile: None,
        repository_contract: Some(contract),
        ..ProjectProofConfig::default()
    };
    (proof, cmd_digest)
}

struct ConsentRepoFixture {
    _temp: TempDir,
    repo: PathBuf,
    base_sha: String,
    head_sha: String,
    tree_oid: String,
    transition_id: String,
}

impl ConsentRepoFixture {
    fn create(backend: &str) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("scripts")).unwrap();
        fs::create_dir_all(repo.join(".decapod")).unwrap();
        fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        fs::write(repo.join("README.md"), "# Cloud Consent Fixture\n").unwrap();
        fs::write(repo.join("scripts/check.py"), "print('v1')\n").unwrap();
        fs::write(
            repo.join(".github/workflows/decapod-validate.yml"),
            "name: Validate\non: [pull_request]\njobs:\n  validate:\n    runs-on: ubuntu-latest\n    steps:\n      - run: decapod validate\n",
        )
        .unwrap();
        fs::write(repo.join(".gitignore"), ".decapod/data/\n").unwrap();

        git(&repo, &["init", "-b", "master"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/{PROJECT}.git"),
            ],
        );

        let (proof, commands_digest) = build_proof_contract();
        let base_sources =
            "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        let cand_sources =
            "sha256:2222222222222222222222222222222222222222222222222222222222222222";

        fs::write(
            repo.join(".decapod/config.toml"),
            build_policy_config(backend, base_sources, &proof),
        )
        .unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-m", "accepted base policy"]);
        let base_sha = git(&repo, &["rev-parse", "HEAD"]);
        git(
            &repo,
            &["update-ref", "refs/remotes/origin/master", &base_sha],
        );

        // Candidate branch changing proof-relevant script & source digest.
        git(&repo, &["checkout", "-b", "agent/req/feat-consent"]);
        fs::write(repo.join("scripts/check.py"), "print('v2-candidate')\n").unwrap();
        fs::write(
            repo.join(".decapod/config.toml"),
            build_policy_config(backend, cand_sources, &proof),
        )
        .unwrap();
        git(&repo, &["add", "scripts/check.py", ".decapod/config.toml"]);
        git(&repo, &["commit", "-m", "candidate policy transition"]);

        let head_sha = git(&repo, &["rev-parse", "HEAD"]);
        let tree_oid = git(&repo, &["rev-parse", "HEAD^{tree}"]);
        let transition_id = repository_profile::repo_policy_transition_id(
            &base_sha,
            &head_sha,
            base_sources,
            cand_sources,
            &commands_digest,
            &commands_digest,
        )
        .expect("transition_id");

        Self {
            _temp: temp,
            repo: repo.canonicalize().unwrap(),
            base_sha,
            head_sha,
            tree_oid,
            transition_id,
        }
    }
}

fn enroll_agent_dpop_session(origin: &str, repo: &Path, home: &Path, bootstrap_jwt: &str) {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Seed bootstrap session in this agent's isolated HOME/XDG, then invoke
    // `connect_control` once to enroll its real Ed25519 DPoP device key & mint `dpc_at_...`.
    let prev_home = std::env::var_os("HOME");
    let prev_xdg = std::env::var_os("XDG_DATA_HOME");
    let prev_test = std::env::var_os("DECAPOD_TEST_MODE");
    let prev_origin = std::env::var_os("DECAPOD_CLOUD_TEST_ORIGIN");
    let prev_scheme = std::env::var_os("DECAPOD_CLOUD_AUTH_SCHEME");
    let prev_sock = std::env::var_os("DECAPOD_CONTAINER_SIGNER_SOCKET");

    unsafe {
        std::env::set_var("HOME", home);
        std::env::set_var("XDG_DATA_HOME", home);
        std::env::set_var("DECAPOD_TEST_MODE", "1");
        std::env::set_var("DECAPOD_CLOUD_TEST_ORIGIN", origin);
        std::env::remove_var("DECAPOD_CLOUD_AUTH_SCHEME");
        std::env::remove_var("DECAPOD_CONTAINER_SIGNER_SOCKET");
    }

    let store = SessionStore::for_project(origin, PROJECT, repo).expect("session store");
    {
        let mut guard = store.lock(Duration::from_secs(3)).expect("lock");
        guard
            .replace(SessionState {
                phase: Phase::Ready,
                session: Some(Session {
                    access_token: bootstrap_jwt.to_string(),
                    refresh_token: Some("bootstrap_rt".to_string()),
                    expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
                }),
                bootstrap: None,
            })
            .expect("seed bootstrap session");
    }
    let identity = resolve_repository_identity(repo).expect("identity");
    let (_connector, _routed, bearer) =
        connect_control(repo, &identity).expect("enroll DPoP device session");
    assert!(
        bearer.starts_with("dpc_at_"),
        "expected DPoP access token, got {bearer}"
    );

    unsafe {
        for (k, v) in [
            ("HOME", prev_home),
            ("XDG_DATA_HOME", prev_xdg),
            ("DECAPOD_TEST_MODE", prev_test),
            ("DECAPOD_CLOUD_TEST_ORIGIN", prev_origin),
            ("DECAPOD_CLOUD_AUTH_SCHEME", prev_scheme),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", prev_sock),
        ] {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn run_cli(repo: &Path, home: &Path, origin: &str, agent_id: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(decapod_bin());
    for k in [
        "DECAPOD_SESSION_PASSWORD",
        "DECAPOD_CLOUD_AUTH_SCHEME",
        "DECAPOD_CONTAINER_SIGNER_SOCKET",
        "DECAPOD_REPO_TRANSITION_APPROVAL",
        "DECAPOD_REPO_TRANSITION_DECISION_ID",
        "GITHUB_ACTIONS",
        "BUILDKITE",
    ] {
        cmd.env_remove(k);
    }
    cmd.current_dir(repo)
        .args(args)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("DECAPOD_TEST_MODE", "1")
        .env("DECAPOD_CLOUD_TEST_ORIGIN", origin)
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .output()
        .expect("run decapod cli")
}

fn assert_no_human_cli_or_operator_hints(text: &str) {
    for forbidden in [
        "DECAPOD_AGENT_ID=operator",
        "decapod govern policy approve",
        "ask the human to run",
        "run in terminal",
    ] {
        assert!(
            !text
                .to_ascii_lowercase()
                .contains(&forbidden.to_ascii_lowercase()),
            "output must never contain human CLI command or operator hint '{forbidden}':\n{text}"
        );
    }
}

#[test]
fn agent_consent_request_lost_response_reconciliation_and_sender_bound_consumption() {
    let server = CloudConsentServer::start();
    let fixture = ConsentRepoFixture::create("cloud");
    let homes = TempDir::new().expect("homes");
    let home_a = homes.path().join("agent-a");
    let home_b = homes.path().join("agent-b");
    fs::create_dir_all(&home_a).unwrap();
    fs::create_dir_all(&home_b).unwrap();

    // Enroll two distinct requesting agent DPoP sessions.
    enroll_agent_dpop_session(
        &server.origin,
        &fixture.repo,
        &home_a,
        AGENT_A_BOOTSTRAP_JWT,
    );
    enroll_agent_dpop_session(
        &server.origin,
        &fixture.repo,
        &home_b,
        AGENT_B_BOOTSTRAP_JWT,
    );

    // 1. Distinct session boundary: requesting DPoP token CANNOT authorize via human endpoint!
    let agent_a_dpop_token = server
        .state
        .lock()
        .unwrap()
        .sessions_by_token
        .values()
        .find(|p| p.account_id == ACCOUNT_AGENT_A)
        .unwrap()
        .access_token
        .clone();
    let (self_auth_status, self_auth_body) = server.human_decide(
        &format!("DPoP {agent_a_dpop_token}"),
        json!({"version": 1, "action": "authorize", "project_id": PROJECT, "request_id": "11111111-1111-4111-8111-111111111111"}),
    );
    assert_eq!(self_auth_status, 403, "{self_auth_body}");
    assert_eq!(self_auth_body["error"]["code"], "mfa_step_up_required");

    // 2. Lost-response `uncertain` outcome on agent-initiated consent request!
    server.state.lock().unwrap().drop_next_request_after_commit = true;
    let uncertain_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &["govern", "policy", "request", "--format", "json"],
    );
    assert!(
        uncertain_out.status.success(),
        "request command failed: stdout={} stderr={}",
        String::from_utf8_lossy(&uncertain_out.stdout),
        String::from_utf8_lossy(&uncertain_out.stderr)
    );
    let uncertain_stdout = String::from_utf8_lossy(&uncertain_out.stdout);
    assert_no_human_cli_or_operator_hints(&uncertain_stdout);
    let uncertain_json: Value = serde_json::from_str(&uncertain_stdout).expect("uncertain json");
    assert_eq!(uncertain_json["status"], "uncertain");
    assert_eq!(uncertain_json["grant_carried"], false);
    assert_eq!(uncertain_json["reconcilable"], true);
    assert!(uncertain_json["consent_url"].is_null());
    let op_id = uncertain_json["operation_id"]
        .as_str()
        .expect("stable operation_id")
        .to_string();
    assert_eq!(uncertain_json["request_id"], op_id);
    assert_eq!(server.state.lock().unwrap().request_create_count, 1);

    // 3. Reconcile lost response idempotently using identical operation_id (`--request-id`).
    let reconciled_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "request",
            "--request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(
        reconciled_out.status.success(),
        "reconcile failed: stdout={} stderr={}",
        String::from_utf8_lossy(&reconciled_out.stdout),
        String::from_utf8_lossy(&reconciled_out.stderr)
    );
    let reconciled_stdout = String::from_utf8_lossy(&reconciled_out.stdout);
    assert_no_human_cli_or_operator_hints(&reconciled_stdout);
    let reconciled_json: Value = serde_json::from_str(&reconciled_stdout).expect("reconciled json");
    assert_eq!(reconciled_json["status"], "pending");
    assert_eq!(reconciled_json["request_id"], op_id);
    assert_eq!(reconciled_json["operation_id"], op_id);
    assert_eq!(reconciled_json["reused_existing"], true);
    assert_eq!(reconciled_json["grant_carried"], false);
    assert_eq!(reconciled_json["base_commit"], fixture.base_sha);
    assert_eq!(reconciled_json["candidate_commit"], fixture.head_sha);
    assert_eq!(reconciled_json["tree_oid"], fixture.tree_oid);
    assert_eq!(
        reconciled_json["obligation_id"],
        format!("repo.pr-readiness.v1:{}", fixture.transition_id)
    );
    let consent_url = reconciled_json["consent_url"]
        .as_str()
        .expect("bounded confirmation link");
    assert!(consent_url.starts_with("https://decapodlabs.ai/darkmatter/?governance_request="));
    assert!(consent_url.contains(&op_id));
    // Must not have created a duplicate row on server!
    assert_eq!(server.state.lock().unwrap().request_create_count, 1);

    // 4. Verify `pending` poll and fail-closed consume while pending.
    let poll_pending_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(poll_pending_out.status.success());
    let poll_pending_stdout = String::from_utf8_lossy(&poll_pending_out.stdout);
    assert_no_human_cli_or_operator_hints(&poll_pending_stdout);
    let poll_pending: Value = serde_json::from_str(&poll_pending_stdout).unwrap();
    assert_eq!(poll_pending["status"], "pending");
    assert_eq!(poll_pending["live_valid"], false);
    assert_eq!(poll_pending["grant_carried"], false);

    let consume_pending = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(!consume_pending.status.success());
    let err_pending = String::from_utf8_lossy(&consume_pending.stderr);
    assert!(
        err_pending.contains("CLOUD_CONSENT_PENDING"),
        "expected CLOUD_CONSENT_PENDING, got: {err_pending}"
    );
    assert_no_human_cli_or_operator_hints(&err_pending);

    // 5. Distinct human maintainer session authorizes the exact request (zero human CLI commands).
    let decision_id = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let (auth_status, auth_resp) = server.human_decide(
        &format!("Bearer {MAINTAINER_HUMAN_JWT}"),
        json!({
            "version": 1,
            "action": "authorize",
            "project_id": PROJECT,
            "request_id": op_id,
            "decision_id": decision_id,
            "reason": "Verified proof script transition in Cloud review UI",
            "expires_in_seconds": 3600,
        }),
    );
    assert_eq!(auth_status, 200, "{auth_resp}");
    assert_eq!(auth_resp["status"], "authorized");

    // 6. Sender-bound isolation: Agent B (different requesting session) CANNOT poll or consume Agent A's decision!
    let other_poll = run_cli(
        &fixture.repo,
        &home_b,
        &server.origin,
        "agent-b",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(!other_poll.status.success());
    assert!(
        String::from_utf8_lossy(&other_poll.stderr).contains("CLOUD_CONSENT_REQUEST_NOT_FOUND")
    );
    let other_lookup = run_cli(
        &fixture.repo,
        &home_b,
        &server.origin,
        "agent-b",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-lookup",
            "--format",
            "json",
        ],
    );
    assert!(!other_lookup.status.success());
    assert!(
        String::from_utf8_lossy(&other_lookup.stderr).contains("CLOUD_POLICY_APPROVAL_NOT_FOUND")
    );

    // 7. Original Requesting Agent A polls -> `authorized` + `live_valid: true` (via independent resolve_live_decision).
    let poll_auth_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(poll_auth_out.status.success());
    let poll_auth: Value =
        serde_json::from_slice(&poll_auth_out.stdout).expect("poll authorized json");
    assert_eq!(poll_auth["status"], "authorized");
    assert_eq!(poll_auth["live_valid"], true);
    assert_eq!(poll_auth["decision_id"], decision_id);
    assert_eq!(poll_auth["grant_carried"], false);

    // 8. Requesting Agent A consumes via `--cloud-request-id` AND via `--cloud-lookup`,
    //    without touching local SQLite (`.decapod/data/decapod.db` must not exist on Cloud repo!).
    let consume_req = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(
        consume_req.status.success(),
        "consume --cloud-request-id failed: stdout={} stderr={}",
        String::from_utf8_lossy(&consume_req.stdout),
        String::from_utf8_lossy(&consume_req.stderr)
    );
    let consumed_json: Value = serde_json::from_slice(&consume_req.stdout).unwrap();
    assert_eq!(consumed_json["requesting_agent"], "agent-a");
    assert_eq!(
        consumed_json["authority_basis"],
        "cloud_governance_decision"
    );
    assert_eq!(consumed_json["cloud_decision_id"], decision_id);
    assert_eq!(
        consumed_json["human_decision_maker"],
        format!("cloud:{ACCOUNT_MAINTAINER}(verified_repo_admin)")
    );
    assert_eq!(
        consumed_json["decision_subject"]["transition_id"],
        fixture.transition_id
    );
    assert!(
        !fixture.repo.join(".decapod/data/decapod.db").exists(),
        "Cloud policy consume must not create local SQLite fallback"
    );

    let consume_lookup = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-lookup",
            "--format",
            "json",
        ],
    );
    assert!(consume_lookup.status.success());
    let lookup_json: Value = serde_json::from_slice(&consume_lookup.stdout).unwrap();
    assert_eq!(lookup_json["cloud_decision_id"], decision_id);

    // Confirm all DPoP agent control calls used `propodus_governance_agent_v1` (never `propodus_governance_v1`).
    {
        let calls = &server.state.lock().unwrap().control_calls;
        assert!(
            calls
                .iter()
                .all(|(_, rpc, _)| rpc == "propodus_governance_agent_v1")
        );
        assert!(calls.iter().any(|(_, _, a)| a == "request_exception"));
        assert!(calls.iter().any(|(_, _, a)| a == "poll_request"));
        assert!(calls.iter().any(|(_, _, a)| a == "resolve_live_decision"));
    }

    // 9. Provider authority revoked after authorization -> live_valid flips false & consume fails closed!
    server.state.lock().unwrap().authority_revoked = true;
    let poll_revoked_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(poll_revoked_out.status.success());
    let poll_revoked: Value = serde_json::from_slice(&poll_revoked_out.stdout).unwrap();
    assert_eq!(poll_revoked["live_valid"], false);

    let consume_revoked = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            &op_id,
            "--format",
            "json",
        ],
    );
    assert!(!consume_revoked.status.success());
    assert!(
        String::from_utf8_lossy(&consume_revoked.stderr)
            .contains("CLOUD_CONSENT_AUTHORITY_INVALID")
    );
}

#[test]
fn adversarial_outcomes_denied_expired_superseded_uncertain_and_tampering() {
    let server = CloudConsentServer::start();
    let fixture = ConsentRepoFixture::create("cloud");
    let homes = TempDir::new().expect("homes");
    let home_a = homes.path().join("agent-a");
    fs::create_dir_all(&home_a).unwrap();
    enroll_agent_dpop_session(
        &server.origin,
        &fixture.repo,
        &home_a,
        AGENT_A_BOOTSTRAP_JWT,
    );

    // Helper to submit a fresh consent request with explicit UUID.
    let submit = |req_id: &str| {
        let out = run_cli(
            &fixture.repo,
            &home_a,
            &server.origin,
            "agent-a",
            &[
                "govern",
                "policy",
                "request",
                "--request-id",
                req_id,
                "--format",
                "json",
            ],
        );
        assert!(
            out.status.success(),
            "request failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };

    // 1. DENIED outcome (distinct human maintainer denies via /governance-decisions).
    let req_denied = "10000000-0000-4000-8000-000000000001";
    let created = submit(req_denied);
    assert_eq!(created["status"], "pending");
    let (deny_status, _) = server.human_decide(
        &format!("Bearer {MAINTAINER_HUMAN_JWT}"),
        json!({
            "version": 1,
            "action": "deny",
            "project_id": PROJECT,
            "request_id": req_denied,
            "decision_id": "20000000-0000-4000-8000-000000000001",
            "reason": "Rejected: missing rollback benchmark",
        }),
    );
    assert_eq!(deny_status, 200);

    let poll_denied_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            req_denied,
            "--format",
            "json",
        ],
    );
    assert!(poll_denied_out.status.success());
    let poll_denied: Value = serde_json::from_slice(&poll_denied_out.stdout).unwrap();
    assert_eq!(poll_denied["status"], "denied");
    assert_eq!(poll_denied["live_valid"], false);
    assert_eq!(
        poll_denied["denial_reason"],
        "Rejected: missing rollback benchmark"
    );
    let consume_denied = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            req_denied,
        ],
    );
    assert!(!consume_denied.status.success());
    assert!(String::from_utf8_lossy(&consume_denied.stderr).contains("CLOUD_CONSENT_DENIED"));

    // 2. EXPIRED outcome (request expiry timestamp passed).
    let req_expired = "10000000-0000-4000-8000-000000000002";
    submit(req_expired);
    {
        let mut st = server.state.lock().unwrap();
        let row = st.requests.get_mut(req_expired).unwrap();
        row.status = "expired".to_string();
        row.expires_at = rfc3339_offset(-60);
    }
    let poll_exp_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            req_expired,
            "--format",
            "json",
        ],
    );
    assert!(poll_exp_out.status.success());
    let poll_exp: Value = serde_json::from_slice(&poll_exp_out.stdout).unwrap();
    assert_eq!(poll_exp["status"], "expired");
    assert_eq!(poll_exp["live_valid"], false);
    let consume_exp = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            req_expired,
        ],
    );
    assert!(!consume_exp.status.success());
    assert!(String::from_utf8_lossy(&consume_exp.stderr).contains("CLOUD_CONSENT_EXPIRED"));

    // 3. SUPERSEDED outcome (explicit superseded + authority generation rotation).
    let req_superseded = "10000000-0000-4000-8000-000000000003";
    submit(req_superseded);
    {
        let mut st = server.state.lock().unwrap();
        st.requests.get_mut(req_superseded).unwrap().status = "superseded".to_string();
    }
    let poll_sup_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            req_superseded,
            "--format",
            "json",
        ],
    );
    assert!(poll_sup_out.status.success());
    let poll_sup: Value = serde_json::from_slice(&poll_sup_out.stdout).unwrap();
    assert_eq!(poll_sup["status"], "superseded");
    assert_eq!(poll_sup["live_valid"], false);
    let consume_sup = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            req_superseded,
        ],
    );
    assert!(!consume_sup.status.success());
    assert!(String::from_utf8_lossy(&consume_sup.stderr).contains("CLOUD_CONSENT_SUPERSEDED"));

    // 4. Authority generation rotation on an already-authorized request -> SUPERSEDED!
    let req_gen_rotated = "10000000-0000-4000-8000-000000000004";
    submit(req_gen_rotated);
    let (st_ok, _) = server.human_decide(
        &format!("Bearer {MAINTAINER_HUMAN_JWT}"),
        json!({
            "version": 1,
            "action": "authorize",
            "project_id": PROJECT,
            "request_id": req_gen_rotated,
            "decision_id": "20000000-0000-4000-8000-000000000004",
            "reason": "Approved before repo transfer",
            "expires_in_seconds": 3600,
        }),
    );
    assert_eq!(st_ok, 200);
    server.state.lock().unwrap().authority_generation += 1;
    let poll_rot_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            req_gen_rotated,
            "--format",
            "json",
        ],
    );
    assert!(poll_rot_out.status.success());
    let poll_rot: Value = serde_json::from_slice(&poll_rot_out.stdout).unwrap();
    assert_eq!(poll_rot["status"], "superseded");
    assert_eq!(poll_rot["live_valid"], false);

    // 5. UNCERTAIN outcome on poll & consume (lost poll response).
    server.state.lock().unwrap().drop_next_poll_response = true;
    let poll_uncertain_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "poll",
            "--request-id",
            req_gen_rotated,
            "--format",
            "json",
        ],
    );
    assert!(poll_uncertain_out.status.success());
    let poll_uncertain: Value = serde_json::from_slice(&poll_uncertain_out.stdout).unwrap();
    assert_eq!(poll_uncertain["status"], "uncertain");
    assert_eq!(poll_uncertain["live_valid"], false);
    assert_eq!(poll_uncertain["grant_carried"], false);

    server.state.lock().unwrap().drop_next_poll_response = true;
    let consume_uncertain = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-request-id",
            req_gen_rotated,
        ],
    );
    assert!(!consume_uncertain.status.success());
    assert!(String::from_utf8_lossy(&consume_uncertain.stderr).contains("CLOUD_CONSENT_UNCERTAIN"));

    // 6. Tampered candidate commit in poll response fails closed!
    server.state.lock().unwrap().tamper_next_poll_candidate = Some("f".repeat(40));
    let tampered_poll = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &["govern", "policy", "poll", "--request-id", req_gen_rotated],
    );
    assert!(!tampered_poll.status.success());
    assert!(
        String::from_utf8_lossy(&tampered_poll.stderr).contains("CLOUD_CONSENT_BINDING_MISMATCH")
    );

    // 7. Tampered credential-bearing consent_url fails closed!
    let req_bad_url = "10000000-0000-4000-8000-000000000005";
    server.state.lock().unwrap().tamper_next_consent_url = Some(format!(
        "https://decapodlabs.ai/darkmatter/?governance_request={req_bad_url}&token=leaked"
    ));
    let bad_url_out = run_cli(
        &fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &["govern", "policy", "request", "--request-id", req_bad_url],
    );
    assert!(!bad_url_out.status.success());
    assert!(String::from_utf8_lossy(&bad_url_out.stderr).contains("CLOUD_CONSENT_LINK_INVALID"));
}

#[test]
fn preserves_local_approval_and_historical_receipt_behavior() {
    // 1. Historical Cloud receipt verification (`--cloud-decision-id` via `verify_decision`)
    //    continues working over DPoP `propodus_governance_agent_v1`.
    let server = CloudConsentServer::start();
    let cloud_fixture = ConsentRepoFixture::create("cloud");
    let homes = TempDir::new().expect("homes");
    let home_a = homes.path().join("agent-a");
    fs::create_dir_all(&home_a).unwrap();
    enroll_agent_dpop_session(
        &server.origin,
        &cloud_fixture.repo,
        &home_a,
        AGENT_A_BOOTSTRAP_JWT,
    );

    let historical_decision_id = "30000000-0000-4000-8000-000000000001";
    {
        let mut st = server.state.lock().unwrap();
        st.decisions.insert(
            historical_decision_id.to_string(),
            DecisionEventRow {
                event_id: historical_decision_id.to_string(),
                event_kind: "exception_authorize".to_string(),
                authority_generation: 1,
                actor_account_id: ACCOUNT_MAINTAINER.to_string(),
                actor_github_user_id: MAINTAINER_GH_ID,
                authority_basis: "verified_repo_admin".to_string(),
                obligation_id: format!("repo.pr-readiness.v1:{}", cloud_fixture.transition_id),
                base_commit: cloud_fixture.base_sha.clone(),
                candidate_commit: cloud_fixture.head_sha.clone(),
                affected_commit: cloud_fixture.head_sha.clone(),
                tree_oid: cloud_fixture.tree_oid.clone(),
                reason: "Historical decision receipt".to_string(),
                created_at: rfc3339_offset(-10),
                decision_expires_at: Some(rfc3339_offset(3600)),
                authority_expires_at: rfc3339_offset(7200),
            },
        );
    }
    let hist_out = run_cli(
        &cloud_fixture.repo,
        &home_a,
        &server.origin,
        "agent-a",
        &[
            "govern",
            "policy",
            "consume",
            "--cloud-decision-id",
            historical_decision_id,
            "--format",
            "json",
        ],
    );
    assert!(
        hist_out.status.success(),
        "historical --cloud-decision-id failed: {}",
        String::from_utf8_lossy(&hist_out.stderr)
    );
    let hist_json: Value = serde_json::from_slice(&hist_out.stdout).unwrap();
    assert_eq!(hist_json["cloud_decision_id"], historical_decision_id);

    // 2. Local backend Ed25519 signed receipt approval remains completely intact.
    let local_fixture = ConsentRepoFixture::create("local");
    let signer = Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
    let signers_json = json!({
        "schema": "decapod.repository-policy-signers.v1",
        "keys": {
            "maintainer": hex_bytes(signer.public_key().as_ref())
        }
    });
    fs::write(
        local_fixture
            .repo
            .join(".decapod/repository-policy-signers.json"),
        serde_json::to_string_pretty(&signers_json).unwrap(),
    )
    .unwrap();
    // Commit signers on base and cherry-pick candidate so base has signers.
    let cand_tree_script = fs::read_to_string(local_fixture.repo.join("scripts/check.py")).unwrap();
    let _ = cand_tree_script;
    git(&local_fixture.repo, &["checkout", "master"]);
    fs::write(
        local_fixture
            .repo
            .join(".decapod/repository-policy-signers.json"),
        serde_json::to_string_pretty(&signers_json).unwrap(),
    )
    .unwrap();
    let (local_proof, local_cmd_digest) = build_proof_contract();
    let base_sources = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    let cand_sources = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
    fs::write(
        local_fixture.repo.join(".decapod/config.toml"),
        build_policy_config("local", base_sources, &local_proof),
    )
    .unwrap();
    git(
        &local_fixture.repo,
        &[
            "add",
            ".decapod/repository-policy-signers.json",
            ".decapod/config.toml",
        ],
    );
    git(
        &local_fixture.repo,
        &["commit", "--amend", "-m", "base with signers"],
    );
    let new_base = git(&local_fixture.repo, &["rev-parse", "HEAD"]);
    git(
        &local_fixture.repo,
        &["update-ref", "refs/remotes/origin/master", &new_base],
    );

    git(&local_fixture.repo, &["checkout", "-b", "local-cand"]);
    fs::write(local_fixture.repo.join("scripts/check.py"), "print('v2')\n").unwrap();
    fs::write(
        local_fixture.repo.join(".decapod/config.toml"),
        build_policy_config("local", cand_sources, &local_proof),
    )
    .unwrap();
    git(
        &local_fixture.repo,
        &["add", "scripts/check.py", ".decapod/config.toml"],
    );
    git(&local_fixture.repo, &["commit", "-m", "local candidate"]);
    let new_head = git(&local_fixture.repo, &["rev-parse", "HEAD"]);
    let local_tid = repository_profile::repo_policy_transition_id(
        &new_base,
        &new_head,
        base_sources,
        cand_sources,
        &local_cmd_digest,
        &local_cmd_digest,
    )
    .unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let issued_at = now - 5;
    let expires_at = now + 1800;
    let msg = serde_json::to_vec(&(
        "decapod.repository-policy-approval.v1",
        "maintainer",
        &local_tid,
        issued_at,
        expires_at,
    ))
    .unwrap();
    let envelope = json!({
        "schema": "decapod.repository-policy-approval.v1",
        "key_id": "maintainer",
        "transition_id": local_tid,
        "issued_at": issued_at,
        "expires_at": expires_at,
        "signature": hex_bytes(signer.sign(&msg).as_ref()),
    });
    let envelope_path = homes.path().join("local-receipt.json");
    fs::write(&envelope_path, envelope.to_string()).unwrap();

    // Acquire local basic-trust agent session and consume the Ed25519 receipt.
    let local_home = homes.path().join("local-agent");
    fs::create_dir_all(&local_home).unwrap();
    let acq = Command::new(decapod_bin())
        .current_dir(&local_fixture.repo)
        .args(["session", "acquire"])
        .env("HOME", &local_home)
        .env("XDG_CONFIG_HOME", &local_home)
        .env("DECAPOD_AGENT_ID", "local-agent")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .output()
        .unwrap();
    assert!(acq.status.success());
    let acq_out = String::from_utf8_lossy(&acq.stdout);
    let pw = acq_out
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix("Password:")
                .map(|s| s.trim().to_string())
        })
        .expect("local session password");

    let local_consume = Command::new(decapod_bin())
        .current_dir(&local_fixture.repo)
        .args([
            "govern",
            "policy",
            "consume",
            "--receipt",
            envelope_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .env("HOME", &local_home)
        .env("XDG_CONFIG_HOME", &local_home)
        .env("DECAPOD_AGENT_ID", "local-agent")
        .env("DECAPOD_SESSION_PASSWORD", &pw)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .output()
        .unwrap();
    assert!(
        local_consume.status.success(),
        "local Ed25519 receipt consume failed: stdout={} stderr={}",
        String::from_utf8_lossy(&local_consume.stdout),
        String::from_utf8_lossy(&local_consume.stderr)
    );
    let local_json: Value = serde_json::from_slice(&local_consume.stdout).unwrap();
    assert_eq!(local_json["authority_basis"], "ed25519_signed_receipt");
    assert_eq!(local_json["decision_subject"]["transition_id"], local_tid);
    assert!(local_fixture.repo.join(".decapod/data/decapod.db").exists());
}
