//! Integration tests for agent-initiated authenticated checkout & durable
//! recovery across Pro, paid plugins, and approved service quotes.
//!
//! Exercises the extended `MarketplaceClient` authenticated handoff against an
//! isolated local loopback mock HTTP server, covering:
//! - Authoritative principal-bound offers (item, scope, repo seats, currency,
//!   amount, recurrence, discounts, tax determination)
//! - Explicit human confirmation gating (decline & silence -> zero checkout)
//! - Re-quote & re-confirmation on account change or price/terms drift
//! - Durable opaque operation persistence outside Git (zero URL/token/card leak)
//! - Verified HTTPS continuation URL acceptance (including Stripe `/g/pay/` and
//!   `/c/pay/` and authenticated site URLs) & non-HTTPS/placeholder rejection
//! - Headless short-lived browser handoff
//! - Service qualification gate & device-token quote-approval rejection
//! - Fresh-process recovery against provider-backed state (no success on
//!   browser redirect alone; no plugin auto-activation)
//! - Idempotent order preservation on duplicate prompts, cancellation, and
//!   offline retry (preventing double billing)

use decapod::core::marketplace::{
    CheckoutDiscount, CheckoutInitiationOutcome, CheckoutItemKind, CheckoutOfferRequest,
    CheckoutOperationState, CheckoutQuoteApprovalState, CheckoutTaxDisclosure,
    HumanConfirmationDecision, MarketplaceClient, MarketplaceConfig, PaidPluginEntitlementEvidence,
    ProAllocationEvidence, ServicePaymentEvidence,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
struct MockCheckoutOrder {
    operation_ref: String,
    idempotency_key: String,
    principal_user_id: u64,
    item_kind: CheckoutItemKind,
    item_id: String,
    scope: String,
    repository_seat_quantity: Option<u32>,
    engagement_id: Option<String>,
    invoice_id: Option<String>,
    status: CheckoutOperationState,
    provider_verified: bool,
    verification_source: String,
    plugin_project_activated: bool,
    continuation_url: String,
}

struct MockServerState {
    tokens_to_users: BTreeMap<String, (u64, String)>,
    orders_by_idempotency: BTreeMap<String, MockCheckoutOrder>,
    orders_by_ref: BTreeMap<String, MockCheckoutOrder>,
    checkout_post_count: AtomicUsize,
    next_order_seq: AtomicUsize,
    override_continuation_url: Option<String>,
    override_quote_state: Option<CheckoutQuoteApprovalState>,
    override_quote_issuer: Option<String>,
    override_pro_amount_minor: Option<u64>,
}

impl MockServerState {
    fn new() -> Self {
        let mut tokens_to_users = BTreeMap::new();
        tokens_to_users.insert(
            "tok_principal_alice_secret_999".to_string(),
            (1001, "alice".to_string()),
        );
        tokens_to_users.insert(
            "tok_principal_bob_secret_888".to_string(),
            (2002, "bob".to_string()),
        );
        Self {
            tokens_to_users,
            orders_by_idempotency: BTreeMap::new(),
            orders_by_ref: BTreeMap::new(),
            checkout_post_count: AtomicUsize::new(0),
            next_order_seq: AtomicUsize::new(1),
            override_continuation_url: None,
            override_quote_state: None,
            override_quote_issuer: None,
            override_pro_amount_minor: None,
        }
    }
}

struct MockCheckoutServer {
    endpoint: String,
    state: Arc<Mutex<MockServerState>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockCheckoutServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let state = Arc::new(Mutex::new(MockServerState::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let st = Arc::clone(&state);
        let stop_flag = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        handle_connection(&mut stream, &st);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            endpoint: format!("http://{addr}"),
            state,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockCheckoutServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[allow(clippy::disallowed_types)]
fn handle_connection(stream: &mut std::net::TcpStream, state: &Arc<Mutex<MockServerState>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut expected_total: Option<usize> = None;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if expected_total.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdr = String::from_utf8_lossy(&buf[..pos]);
                    let content_len = hdr
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    expected_total = Some(pos + 4 + content_len);
                }
                if let Some(total) = expected_total
                    && buf.len() >= total
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return;
    };
    let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
    let mut lines = hdr_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let bearer = lines.find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("authorization") {
            v.trim().strip_prefix("Bearer ").map(str::to_string)
        } else {
            None
        }
    });
    let body_bytes = &buf[hdr_end + 4..];

    let (status, resp_json) = dispatch_request(method, path, bearer.as_deref(), body_bytes, state);
    let body = serde_json::to_vec(&resp_json).unwrap();
    let response = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn dispatch_request(
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: &[u8],
    state: &Arc<Mutex<MockServerState>>,
) -> (u16, Value) {
    let mut guard = state.lock().unwrap();

    if method == "POST" && path == "/v1/marketplace/auth/device/start" {
        return (
            200,
            json!({
                "device_code": "dev_code_alice",
                "user_code": "ABCD-1234",
                "verification_url": "https://decapodlabs.com/device",
                "expires_in_secs": 600
            }),
        );
    }

    if method == "POST" && path == "/v1/marketplace/auth/device/exchange" {
        let req: Value = serde_json::from_slice(body).unwrap_or_default();
        let code = req["device_code"].as_str().unwrap_or("");
        if code == "dev_code_bob" {
            return (
                200,
                json!({
                    "github_user_id": 2002,
                    "github_login": "bob",
                    "access_token": "tok_principal_bob_secret_888",
                    "expires_at": now_secs() + 3600
                }),
            );
        }
        return (
            200,
            json!({
                "github_user_id": 1001,
                "github_login": "alice",
                "access_token": "tok_principal_alice_secret_999",
                "expires_at": now_secs() + 3600
            }),
        );
    }

    let Some(token) = bearer else {
        return (401, json!({ "error": "unauthorized" }));
    };
    let Some((uid, login)) = guard.tokens_to_users.get(token).cloned() else {
        return (401, json!({ "error": "invalid_token" }));
    };

    if method == "POST" && path == "/v1/marketplace/checkout/offers" {
        let req: CheckoutOfferRequest = match serde_json::from_slice(body) {
            Ok(r) => r,
            Err(_) => return (400, json!({ "error": "invalid_offer_request" })),
        };
        let now = now_secs();
        match req.item_kind {
            CheckoutItemKind::Pro => {
                let seats = req.repository_seat_quantity.unwrap_or(1);
                let amount = guard
                    .override_pro_amount_minor
                    .unwrap_or_else(|| (seats as u64) * 2900);
                return (
                    200,
                    json!({
                        "offer_id": format!("off_pro_{uid}_{seats}"),
                        "principal_user_id": uid,
                        "principal_login": login,
                        "item_kind": "pro",
                        "item_id": req.item_id,
                        "item_title": "Decapod Pro Repository Seats",
                        "scope": req.scope,
                        "repository_seat_quantity": seats,
                        "currency": "USD",
                        "amount_minor": amount,
                        "recurrence": "monthly",
                        "discounts": [
                            CheckoutDiscount {
                                code: Some("ANNUAL10".to_string()),
                                label: "Volume seat discount".to_string(),
                                amount_minor: Some(500),
                                percent_off: None,
                            }
                        ],
                        "tax_disclosure": CheckoutTaxDisclosure {
                            determination: "calculated_at_checkout_by_billing_address".to_string(),
                            estimated_tax_minor: None,
                            tax_included: false,
                            note: "Final tax is calculated at checkout based on verified billing address.".to_string(),
                        },
                        "quote_state": "not_applicable",
                        "expires_at": now + 900
                    }),
                );
            }
            CheckoutItemKind::PaidPlugin => {
                return (
                    200,
                    json!({
                        "offer_id": format!("off_plugin_{uid}_{}", req.item_id),
                        "principal_user_id": uid,
                        "principal_login": login,
                        "item_kind": "paid_plugin",
                        "item_id": req.item_id,
                        "item_title": "Verified Governance Audit Plugin",
                        "scope": req.scope,
                        "currency": "USD",
                        "amount_minor": 4900,
                        "recurrence": "one_time",
                        "discounts": [],
                        "tax_disclosure": CheckoutTaxDisclosure {
                            determination: "calculated_at_checkout_by_billing_address".to_string(),
                            estimated_tax_minor: None,
                            tax_included: false,
                            note: "Final tax is determined by payment provider at checkout.".to_string(),
                        },
                        "quote_state": "not_applicable",
                        "expires_at": now + 900
                    }),
                );
            }
            CheckoutItemKind::ServiceQuote => {
                let q_state = guard
                    .override_quote_state
                    .unwrap_or(CheckoutQuoteApprovalState::Approved);
                let q_issuer = guard
                    .override_quote_issuer
                    .clone()
                    .unwrap_or_else(|| "server_billing_authority".to_string());
                return (
                    200,
                    json!({
                        "offer_id": format!("off_svc_{uid}_{}", req.item_id),
                        "principal_user_id": uid,
                        "principal_login": login,
                        "item_kind": "service_quote",
                        "item_id": req.item_id,
                        "item_title": "Architecture & Governance Advisory Engagement",
                        "scope": req.scope,
                        "currency": "USD",
                        "amount_minor": 250_000,
                        "recurrence": "one_time",
                        "discounts": [],
                        "tax_disclosure": CheckoutTaxDisclosure {
                            determination: "invoice_tax_jurisdiction".to_string(),
                            estimated_tax_minor: Some(0),
                            tax_included: false,
                            note: "Tax is determined on the approved service invoice by jurisdiction.".to_string(),
                        },
                        "quote_state": q_state,
                        "quote_issuer": q_issuer,
                        "engagement_id": "eng_advisory_2026_01",
                        "invoice_id": "inv_advisory_2026_01",
                        "expires_at": now + 900
                    }),
                );
            }
        }
    }

    if method == "POST" && path == "/v1/marketplace/checkout/operations" {
        guard.checkout_post_count.fetch_add(1, Ordering::SeqCst);
        let req: Value = serde_json::from_slice(body).unwrap_or_default();
        let idem = req["idempotency_key"].as_str().unwrap_or("").to_string();
        let item_kind: CheckoutItemKind =
            serde_json::from_value(req["item_kind"].clone()).unwrap_or(CheckoutItemKind::Pro);
        let item_id = req["item_id"].as_str().unwrap_or("").to_string();
        let scope = req["scope"].as_str().unwrap_or("").to_string();
        let seats = req["repository_seat_quantity"].as_u64().map(|v| v as u32);
        let engagement_id = req["engagement_id"].as_str().map(str::to_string);
        let invoice_id = req["invoice_id"].as_str().map(str::to_string);

        if let Some(existing) = guard.orders_by_idempotency.get(&idem).cloned() {
            return (
                200,
                json!({
                    "operation_ref": existing.operation_ref,
                    "principal_user_id": existing.principal_user_id,
                    "status": existing.status,
                    "continuation_url": existing.continuation_url,
                    "handoff_expires_at": now_secs() + 900,
                    "resumed_existing_operation": true
                }),
            );
        }

        let seq = guard.next_order_seq.fetch_add(1, Ordering::SeqCst);
        let op_ref = format!("op_durable_{seq:04}");
        let continuation_url =
            guard
                .override_continuation_url
                .clone()
                .unwrap_or_else(|| match item_kind {
                    CheckoutItemKind::Pro => {
                        format!("https://checkout.stripe.com/g/pay/cs_test_pro_{seq:04}")
                    }
                    CheckoutItemKind::PaidPlugin => {
                        format!("https://checkout.stripe.com/c/pay/cs_test_plugin_{seq:04}")
                    }
                    CheckoutItemKind::ServiceQuote => {
                        format!("https://decapodlabs.com/checkout/continue/{op_ref}")
                    }
                });

        let order = MockCheckoutOrder {
            operation_ref: op_ref.clone(),
            idempotency_key: idem.clone(),
            principal_user_id: uid,
            item_kind,
            item_id,
            scope,
            repository_seat_quantity: seats,
            engagement_id,
            invoice_id,
            status: CheckoutOperationState::PendingPayment,
            provider_verified: false,
            verification_source: "pending".to_string(),
            plugin_project_activated: false,
            continuation_url: continuation_url.clone(),
        };
        guard.orders_by_idempotency.insert(idem, order.clone());
        guard.orders_by_ref.insert(op_ref.clone(), order);

        return (
            201,
            json!({
                "operation_ref": op_ref,
                "principal_user_id": uid,
                "status": "pending_payment",
                "continuation_url": continuation_url,
                "handoff_expires_at": now_secs() + 900,
                "resumed_existing_operation": false
            }),
        );
    }

    if method == "GET"
        && let Some(op_ref) = path.strip_prefix("/v1/marketplace/checkout/operations/")
    {
        let Some(order) = guard.orders_by_ref.get(op_ref).cloned() else {
            return (404, json!({ "error": "operation_not_found" }));
        };
        if order.principal_user_id != uid {
            return (403, json!({ "error": "forbidden_principal" }));
        }

        let pro_allocation = if order.item_kind == CheckoutItemKind::Pro
            && order.status == CheckoutOperationState::Paid
            && order.provider_verified
        {
            Some(ProAllocationEvidence {
                plan_tier: "pro".to_string(),
                allocated: true,
                organization_id: Some("org_acme".to_string()),
                scope: order.scope.clone(),
                repository_seat_quantity: order.repository_seat_quantity.unwrap_or(1),
            })
        } else {
            None
        };

        let plugin_entitlement = if order.item_kind == CheckoutItemKind::PaidPlugin
            && order.status == CheckoutOperationState::Paid
            && order.provider_verified
        {
            Some(PaidPluginEntitlementEvidence {
                listing_id: order.item_id.clone(),
                version: Some("1.2.0".to_string()),
                restorable: true,
                project_activated: order.plugin_project_activated,
            })
        } else {
            None
        };

        let service_payment = if order.item_kind == CheckoutItemKind::ServiceQuote
            && order.status == CheckoutOperationState::Paid
            && order.provider_verified
        {
            Some(ServicePaymentEvidence {
                engagement_id: order
                    .engagement_id
                    .clone()
                    .unwrap_or_else(|| "eng_advisory_2026_01".to_string()),
                invoice_id: order
                    .invoice_id
                    .clone()
                    .unwrap_or_else(|| "inv_advisory_2026_01".to_string()),
                quote_id: order.item_id.clone(),
                quote_approved: true,
                paid: true,
            })
        } else {
            None
        };

        return (
            200,
            json!({
                "operation_ref": order.operation_ref,
                "idempotency_key": order.idempotency_key,
                "principal_user_id": order.principal_user_id,
                "item_kind": order.item_kind,
                "item_id": order.item_id,
                "scope": order.scope,
                "status": order.status,
                "provider_verified": order.provider_verified,
                "verification_source": order.verification_source,
                "pro_allocation": pro_allocation,
                "plugin_entitlement": plugin_entitlement,
                "service_payment": service_payment
            }),
        );
    }

    (404, json!({ "error": "not_found" }))
}

fn new_client(store_dir: &std::path::Path, endpoint: &str) -> MarketplaceClient {
    let cfg =
        MarketplaceConfig::for_local_registry(store_dir.to_path_buf(), endpoint.to_string(), None)
            .expect("valid test marketplace config");
    MarketplaceClient::new(cfg).expect("client")
}

fn confirm_offer(offer: &decapod::core::marketplace::CheckoutOffer) -> HumanConfirmationDecision {
    HumanConfirmationDecision::Confirmed {
        confirmed_offer_id: offer.offer_id.clone(),
        confirmed_offer_digest: offer.offer_digest.clone(),
        confirmed_principal_user_id: offer.principal_user_id,
        confirmed_amount_minor: offer.amount_minor,
        confirmed_currency: offer.currency.clone(),
    }
}

#[test]
fn pro_checkout_headless_g_pay_and_fresh_process_provider_verification() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    let sess = client.login_exchange("dev_code_alice").unwrap();
    assert_eq!(sess.github_user_id, 1001);

    let offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::Pro,
            item_id: "pro".to_string(),
            scope: "organization:org_acme".to_string(),
            repository_seat_quantity: Some(5),
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap();

    // Authoritative offer disclosure checks.
    assert_eq!(offer.principal_user_id, 1001);
    assert_eq!(offer.repository_seat_quantity, Some(5));
    assert_eq!(offer.currency, "USD");
    assert_eq!(offer.amount_minor, 14_500);
    assert_eq!(offer.recurrence, "monthly");
    assert!(!offer.discounts.is_empty());
    assert!(!offer.tax_disclosure.determination.is_empty());
    let prompt = offer.render_confirmation_prompt();
    assert!(prompt.contains("Repository seats: 5"));
    assert!(prompt.contains("14500 USD (monthly)"));
    assert!(prompt.contains("calculated_at_checkout_by_billing_address"));

    // Confirm and initiate headless checkout -> Stripe /g/pay/ HTTPS continuation URL accepted.
    let outcome = client
        .initiate_checkout(&offer, confirm_offer(&offer), true)
        .unwrap();
    let (op_ref, handoff_url, telemetry_json) = match outcome {
        CheckoutInitiationOutcome::HandoffReady {
            operation_ref,
            handoff_mode,
            human_handoff_url,
            telemetry_summary,
            headless,
            ..
        } => {
            assert!(headless);
            assert_eq!(handoff_mode, "headless_short_lived_browser_handoff");
            assert!(human_handoff_url.starts_with("https://checkout.stripe.com/g/pay/"));
            assert!(telemetry_summary.continuation_url_redacted);
            (
                operation_ref,
                human_handoff_url,
                serde_json::to_string(&telemetry_summary).unwrap(),
            )
        }
        other => panic!("expected HandoffReady, got {other:?}"),
    };

    // Zero leakage of continuation URL or auth token in telemetry or persisted local store.
    assert!(!telemetry_json.contains(&handoff_url));
    assert!(!telemetry_json.contains("tok_principal_alice_secret_999"));
    let persisted_file = store_dir
        .join("checkout-operations")
        .join(format!("{op_ref}.json"));
    let persisted_raw = std::fs::read_to_string(&persisted_file).unwrap();
    assert!(persisted_raw.contains(&op_ref));
    assert!(!persisted_raw.contains(&handoff_url));
    assert!(!persisted_raw.contains("checkout.stripe.com"));
    assert!(!persisted_raw.contains("tok_principal_alice_secret_999"));

    // Browser redirect alone MUST NOT mark purchase verified_complete.
    {
        let mut st = server.state.lock().unwrap();
        let ord = st.orders_by_ref.get_mut(&op_ref).unwrap();
        ord.status = CheckoutOperationState::Paid;
        ord.provider_verified = false;
        ord.verification_source = "browser_redirect".to_string();
    }
    let fresh_client_redirect = new_client(&store_dir, &server.endpoint);
    let redirect_status = fresh_client_redirect
        .verify_checkout_operation(&op_ref)
        .unwrap();
    assert!(!redirect_status.verified_complete);

    // Provider-backed webhook settlement -> fresh process verifies Pro allocation.
    {
        let mut st = server.state.lock().unwrap();
        let ord = st.orders_by_ref.get_mut(&op_ref).unwrap();
        ord.status = CheckoutOperationState::Paid;
        ord.provider_verified = true;
        ord.verification_source = "provider_webhook".to_string();
    }
    let fresh_client = new_client(&store_dir, &server.endpoint);
    let final_status = fresh_client.verify_checkout_operation(&op_ref).unwrap();
    assert!(final_status.verified_complete);
    assert!(final_status.provider_verified);
    let alloc = final_status.pro_allocation.expect("pro allocation");
    assert!(alloc.allocated);
    assert_eq!(alloc.repository_seat_quantity, 5);
}

#[test]
fn paid_plugin_checkout_verifies_restorable_without_project_auto_activation() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    client.login_exchange("dev_code_alice").unwrap();

    let offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::PaidPlugin,
            item_id: "official.audit-pack".to_string(),
            scope: "account".to_string(),
            repository_seat_quantity: None,
            version: Some("1.2.0".to_string()),
            organization_id: None,
        })
        .unwrap();

    let outcome = client
        .initiate_checkout(&offer, confirm_offer(&offer), false)
        .unwrap();
    let op_ref = match outcome {
        CheckoutInitiationOutcome::HandoffReady {
            operation_ref,
            human_handoff_url,
            ..
        } => {
            assert!(human_handoff_url.starts_with("https://checkout.stripe.com/c/pay/"));
            operation_ref
        }
        other => panic!("expected HandoffReady, got {other:?}"),
    };

    // Settle as paid + restorable with project_activated = false.
    {
        let mut st = server.state.lock().unwrap();
        let ord = st.orders_by_ref.get_mut(&op_ref).unwrap();
        ord.status = CheckoutOperationState::Paid;
        ord.provider_verified = true;
        ord.verification_source = "provider_webhook".to_string();
        ord.plugin_project_activated = false;
    }

    let fresh_client = new_client(&store_dir, &server.endpoint);
    let status = fresh_client.verify_checkout_operation(&op_ref).unwrap();
    assert!(status.verified_complete);
    let ent = status.plugin_entitlement.expect("plugin entitlement");
    assert_eq!(ent.listing_id, "official.audit-pack");
    assert!(ent.restorable);
    assert!(!ent.project_activated);

    // Negative control: if backend ever reports auto-activation, fail closed!
    {
        let mut st = server.state.lock().unwrap();
        let ord = st.orders_by_ref.get_mut(&op_ref).unwrap();
        ord.plugin_project_activated = true;
    }
    let err = fresh_client.verify_checkout_operation(&op_ref).unwrap_err();
    assert!(err.contains("CHECKOUT_PLUGIN_AUTO_ACTIVATION_FORBIDDEN"));
}

#[test]
fn approved_service_quote_checkout_and_unapproved_or_device_token_rejection() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    client.login_exchange("dev_code_alice").unwrap();

    // 1. Unapproved service quote stays in qualification with zero checkout.
    {
        let mut st = server.state.lock().unwrap();
        st.override_quote_state = Some(CheckoutQuoteApprovalState::QualificationRequired);
    }
    let qual_offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::ServiceQuote,
            item_id: "quote_unapproved_01".to_string(),
            scope: "engagement:eng_advisory_2026_01".to_string(),
            repository_seat_quantity: None,
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap();
    let qual_outcome = client
        .initiate_checkout(&qual_offer, confirm_offer(&qual_offer), true)
        .unwrap();
    match qual_outcome {
        CheckoutInitiationOutcome::QualificationRequired {
            checkout_created,
            purchase_created,
            ..
        } => {
            assert!(!checkout_created);
            assert!(!purchase_created);
        }
        other => panic!("expected QualificationRequired, got {other:?}"),
    }
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .checkout_post_count
            .load(Ordering::SeqCst),
        0
    );

    // 2. Device token CANNOT issue an approved quote.
    {
        let mut st = server.state.lock().unwrap();
        st.override_quote_state = Some(CheckoutQuoteApprovalState::Approved);
        st.override_quote_issuer = Some("device_token".to_string());
    }
    let dev_err = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::ServiceQuote,
            item_id: "quote_forged_device_01".to_string(),
            scope: "engagement:eng_advisory_2026_01".to_string(),
            repository_seat_quantity: None,
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap_err();
    assert!(dev_err.contains("CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE"));

    // 3. Server-approved service quote succeeds and verifies exact engagement/invoice.
    {
        let mut st = server.state.lock().unwrap();
        st.override_quote_state = Some(CheckoutQuoteApprovalState::Approved);
        st.override_quote_issuer = Some("server_billing_authority".to_string());
    }
    let approved_offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::ServiceQuote,
            item_id: "quote_approved_01".to_string(),
            scope: "engagement:eng_advisory_2026_01".to_string(),
            repository_seat_quantity: None,
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap();
    let outcome = client
        .initiate_checkout(&approved_offer, confirm_offer(&approved_offer), true)
        .unwrap();
    let op_ref = match outcome {
        CheckoutInitiationOutcome::HandoffReady {
            operation_ref,
            human_handoff_url,
            ..
        } => {
            assert!(human_handoff_url.starts_with("https://decapodlabs.com/checkout/continue/"));
            operation_ref
        }
        other => panic!("expected HandoffReady, got {other:?}"),
    };

    {
        let mut st = server.state.lock().unwrap();
        let ord = st.orders_by_ref.get_mut(&op_ref).unwrap();
        ord.status = CheckoutOperationState::Paid;
        ord.provider_verified = true;
        ord.verification_source = "provider_api".to_string();
    }

    let fresh_client = new_client(&store_dir, &server.endpoint);
    let status = fresh_client.verify_checkout_operation(&op_ref).unwrap();
    assert!(status.verified_complete);
    let svc = status.service_payment.expect("service payment");
    assert_eq!(svc.engagement_id, "eng_advisory_2026_01");
    assert_eq!(svc.invoice_id, "inv_advisory_2026_01");
    assert!(svc.quote_approved);
    assert!(svc.paid);
}

#[test]
fn decline_silence_account_change_and_price_drift_negative_controls() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    client.login_exchange("dev_code_alice").unwrap();

    let offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::Pro,
            item_id: "pro".to_string(),
            scope: "organization:org_acme".to_string(),
            repository_seat_quantity: Some(2),
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap();

    // Decline -> zero checkout, zero purchase, zero network calls.
    let declined = client
        .initiate_checkout(&offer, HumanConfirmationDecision::Declined, true)
        .unwrap();
    assert!(matches!(
        declined,
        CheckoutInitiationOutcome::NotInitiated {
            checkout_created: false,
            purchase_created: false,
            ..
        }
    ));

    // Silence -> zero checkout, zero purchase, zero network calls.
    let silent = client
        .initiate_checkout(&offer, HumanConfirmationDecision::Silence, true)
        .unwrap();
    assert!(matches!(
        silent,
        CheckoutInitiationOutcome::NotInitiated {
            checkout_created: false,
            purchase_created: false,
            ..
        }
    ));
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .checkout_post_count
            .load(Ordering::SeqCst),
        0
    );
    assert!(client.list_checkout_operations().is_empty());

    // Price drift -> must re-quote and confirm again.
    let stale_decision = HumanConfirmationDecision::Confirmed {
        confirmed_offer_id: offer.offer_id.clone(),
        confirmed_offer_digest: offer.offer_digest.clone(),
        confirmed_principal_user_id: offer.principal_user_id,
        confirmed_amount_minor: offer.amount_minor + 100,
        confirmed_currency: offer.currency.clone(),
    };
    let drift_err = client
        .initiate_checkout(&offer, stale_decision, true)
        .unwrap_err();
    assert!(drift_err.contains("CHECKOUT_REQUOTE_REQUIRED:price_or_terms_changed"));

    // Sign-in changes account (Alice -> Bob) -> must re-quote and confirm again.
    client.login_exchange("dev_code_bob").unwrap();
    let acct_err = client
        .initiate_checkout(&offer, confirm_offer(&offer), true)
        .unwrap_err();
    assert!(acct_err.contains("CHECKOUT_REQUOTE_REQUIRED:account_changed"));
    assert_eq!(
        server
            .state
            .lock()
            .unwrap()
            .checkout_post_count
            .load(Ordering::SeqCst),
        0
    );
}

#[test]
fn duplicate_prompt_cancellation_and_offline_retry_preserve_single_order() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    client.login_exchange("dev_code_alice").unwrap();

    let offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::Pro,
            item_id: "pro".to_string(),
            scope: "organization:org_acme".to_string(),
            repository_seat_quantity: Some(3),
            version: None,
            organization_id: Some("org_acme".to_string()),
        })
        .unwrap();

    // First initiation creates ONE order.
    let first = client
        .initiate_checkout(&offer, confirm_offer(&offer), true)
        .unwrap();
    let op_ref_1 = match first {
        CheckoutInitiationOutcome::HandoffReady {
            operation_ref,
            resumed_existing_operation,
            ..
        } => {
            assert!(!resumed_existing_operation);
            operation_ref
        }
        other => panic!("expected HandoffReady, got {other:?}"),
    };

    // Simulate user cancelling browser checkout, then duplicate prompt / retry.
    {
        let mut st = server.state.lock().unwrap();
        st.orders_by_ref.get_mut(&op_ref_1).unwrap().status = CheckoutOperationState::Cancelled;
    }
    let second = client
        .initiate_checkout(&offer, confirm_offer(&offer), true)
        .unwrap();
    let op_ref_2 = match second {
        CheckoutInitiationOutcome::HandoffReady {
            operation_ref,
            resumed_existing_operation,
            ..
        } => {
            assert!(resumed_existing_operation);
            operation_ref
        }
        other => panic!("expected HandoffReady, got {other:?}"),
    };

    // Exact same order reference, only 1 order created on server -> zero double billing.
    assert_eq!(op_ref_1, op_ref_2);
    assert_eq!(server.state.lock().unwrap().orders_by_ref.len(), 1);
    assert_eq!(client.list_checkout_operations().len(), 1);
}

#[test]
fn rejects_non_https_and_placeholder_continuation_urls_without_persisting_operation() {
    let server = MockCheckoutServer::start();
    let tmp = tempfile::tempdir().unwrap();
    let store_dir = tmp.path().join("marketplace-home");

    let client = new_client(&store_dir, &server.endpoint);
    client.login_exchange("dev_code_alice").unwrap();

    let offer = client
        .request_checkout_offer(&CheckoutOfferRequest {
            item_kind: CheckoutItemKind::PaidPlugin,
            item_id: "official.audit-pack".to_string(),
            scope: "account".to_string(),
            repository_seat_quantity: None,
            version: None,
            organization_id: None,
        })
        .unwrap();

    for bad_url in [
        "http://checkout.stripe.com/g/pay/cs_test_123",
        "https://example.com/checkout/cs_test_123",
        "https://checkout.stripe.com/g/pay/PLACEHOLDER_TOKEN",
        "https://checkout.stripe.com/g/pay/cs_test_123?access_token=leaked",
    ] {
        {
            let mut st = server.state.lock().unwrap();
            st.orders_by_idempotency.clear();
            st.orders_by_ref.clear();
            st.override_continuation_url = Some(bad_url.to_string());
        }
        let err = client
            .initiate_checkout(&offer, confirm_offer(&offer), true)
            .unwrap_err();
        assert!(
            err.contains("CHECKOUT_INVALID_CONTINUATION_URL"),
            "expected invalid continuation URL error for `{bad_url}`, got `{err}`"
        );
        assert!(client.list_checkout_operations().is_empty());
    }
}
