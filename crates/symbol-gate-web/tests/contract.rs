//! The review API's contract, driven over a real socket.
//!
//! Everything here goes through the whole stack: the loopback listener, the
//! HTTP parser, the guards, the routes, and the redaction on the way out. The
//! unit tests in each module check that a function does what it says; these
//! check that a *request* cannot reach past what it is allowed to, which is a
//! different claim and the one that matters to someone holding a browser.
//!
//! Four properties are worth the cost of a socket:
//!
//! 1. **A stale write changes nothing.** Not "is rejected" — *changes nothing*,
//!    asserted by comparing every item before and after.
//! 2. **Nothing reaches the browser unredacted.** A response body carrying an
//!    absolute path is a response body that told an attacker where the trust
//!    root lives.
//! 3. **No decision is ever inherited.** One approve request moves exactly one
//!    item digest and leaves every other item byte-identical.
//! 4. **A malformed request is answered, never crashed on.** Every shape below
//!    gets a status; none gets a panic or a hang.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use symbol_gate_core::ErrorCode;
use symbol_gate_web::engine::fake::FakeEngine;
use symbol_gate_web::state::ReviewServer;
use symbol_gate_web::{ReviewServerOptions, API_VERSION};

/// A running server and the thread serving it.
struct Harness {
    addr: SocketAddr,
    engine: Arc<FakeEngine>,
    handle: symbol_gate_web::http::ServerHandle,
}

impl Harness {
    /// Serve `engine` on an ephemeral loopback port.
    fn start(engine: FakeEngine) -> Harness {
        let engine = Arc::new(engine);
        let options = ReviewServerOptions {
            repo_root: std::path::PathBuf::from("/nonexistent"),
            open_browser: false,
            port: None,
        };
        let server =
            ReviewServer::bind_for_test(Box::new(SharedEngine(Arc::clone(&engine))), &options)
                .expect("bind");
        let addr = server.local_addr();
        let handle = server.handle();
        std::thread::spawn(move || {
            let _ = server.run();
        });
        Harness { addr, engine, handle }
    }

    /// Send one request and read its response.
    fn send(&self, request: &Request<'_>) -> Response {
        let mut stream = TcpStream::connect(self.addr).expect("connect");
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();

        let mut head = format!("{} {} HTTP/1.1\r\nHost: {}\r\n", request.method, request.path, self.addr);
        for (name, value) in &request.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = request.body {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");

        stream.write_all(head.as_bytes()).expect("write head");
        if let Some(body) = request.body {
            stream.write_all(body.as_bytes()).expect("write body");
        }
        stream.flush().ok();

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).expect("status line");
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_else(|| panic!("unparseable status line: {status_line:?}"));

        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("header");
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let mut body = String::new();
        reader.read_to_string(&mut body).ok();
        Response { status, body }
    }

    /// A GET carrying the right version.
    fn get(&self, path: &str) -> Response {
        self.send(&Request {
            method: "GET",
            path,
            headers: vec![("X-Symbol-Gate-Api".into(), API_VERSION.to_string())],
            body: None,
        })
    }

    /// A POST carrying the right version.
    fn post(&self, path: &str, body: &str) -> Response {
        self.send(&Request {
            method: "POST",
            path,
            headers: vec![
                ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
                ("Content-Type".into(), "application/json".into()),
            ],
            body: Some(body),
        })
    }

    /// The current session, parsed.
    fn session(&self) -> serde_json::Value {
        serde_json::from_str(&self.get("/api/v1/session").body).expect("session json")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.handle.shutdown();
    }
}

/// One request to build by hand, so a malformed one is expressible.
struct Request<'a> {
    method: &'a str,
    path: &'a str,
    headers: Vec<(String, String)>,
    body: Option<&'a str>,
}

/// A parsed response.
struct Response {
    status: u16,
    body: String,
}

impl Response {
    /// The `error.code` field, when the body is an error envelope.
    fn code(&self) -> Option<String> {
        serde_json::from_str::<serde_json::Value>(&self.body)
            .ok()?
            .get("error")?
            .get("code")?
            .as_str()
            .map(str::to_string)
    }
}

/// An `Engine` that forwards to a shared `FakeEngine`, so a test can inspect
/// the same engine the server is driving.
struct SharedEngine(Arc<FakeEngine>);

macro_rules! forward {
    ($( fn $name:ident (&self $(, $arg:ident : $ty:ty)* ) -> $ret:ty; )*) => {
        $( fn $name(&self $(, $arg: $ty)*) -> $ret { self.0.$name($($arg),*) } )*
    };
}

impl symbol_gate_web::engine::Engine for SharedEngine {
    forward! {
        fn identity(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::RepositoryIdentity>;
        fn snapshot(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot>;
        fn rescan(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot>;
        fn presets(&self) -> symbol_gate_core::Result<Vec<symbol_gate_web::engine::FeedbackPreset>>;
    }

    fn approve(&self, id: &str, rev: u64) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.approve(id, rev)
    }
    fn unapprove(&self, id: &str, rev: u64) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.unapprove(id, rev)
    }
    fn request_feedback(&self, id: &str, msg: &str, rev: u64) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.request_feedback(id, msg, rev)
    }
    fn clear_feedback(&self, id: &str, rev: u64) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.clear_feedback(id, rev)
    }
    fn set_labels(&self, key: &symbol_gate_core::symbol::SymbolKey, values: &[String]) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.set_labels(key, values)
    }
    fn note(&self, key: &symbol_gate_core::symbol::SymbolKey) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineNote> {
        self.0.note(key)
    }
    fn write_note(&self, key: &symbol_gate_core::symbol::SymbolKey, body: &str, digest: Option<&str>) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineNote> {
        self.0.write_note(key, body, digest)
    }
    fn save_presets(&self, presets: &[symbol_gate_web::engine::FeedbackPreset]) -> symbol_gate_core::Result<Vec<symbol_gate_web::engine::FeedbackPreset>> {
        self.0.save_presets(presets)
    }
    fn sign(&self, event: &symbol_gate_web::engine::SignedEvent, baseline: bool, policy: bool) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSignOutcome> {
        self.0.sign(event, baseline, policy)
    }
}

/// Every item's decision, for a before/after comparison.
fn decisions(harness: &Harness) -> BTreeMap<String, String> {
    harness
        .session()["session"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| {
            (
                item["id"].as_str().unwrap_or_default().to_string(),
                item["decision"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// The first pending item, as `(id, digest)`.
fn first_pending(harness: &Harness) -> (String, String) {
    let session = harness.session();
    let item = session["session"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["decision"] == "pending")
        .expect("a pending item");
    (
        item["id"].as_str().expect("id").to_string(),
        item["digest"].as_str().expect("digest").to_string(),
    )
}

// ---------------------------------------------------------------------------
// No request-level auth, and the version guard
// ---------------------------------------------------------------------------

/// The product's access-control story is loopback binding alone: a request
/// carrying no credentials of any kind, and no `Origin` header on a mutation,
/// is served exactly like one that does.
#[test]
fn a_request_with_no_credentials_of_any_kind_is_served() {
    let harness = Harness::start(FakeEngine::change_repository());
    let response = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![("X-Symbol-Gate-Api".into(), API_VERSION.to_string())],
        body: None,
    });
    assert_eq!(response.status, 200);
}

#[test]
fn a_mutation_with_no_origin_header_is_served() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let body = format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":1}}"#);

    for origin in [None, Some("http://evil.example")] {
        let mut headers = vec![("X-Symbol-Gate-Api".into(), API_VERSION.to_string())];
        if let Some(origin) = origin {
            headers.push(("Origin".into(), origin.to_string()));
        }
        let response = harness.send(&Request {
            method: "POST",
            path: "/api/v1/items/approve",
            headers,
            body: Some(&body),
        });
        assert_ne!(response.status, 403, "origin {origin:?} was rejected");
    }
}

#[test]
fn a_missing_or_wrong_api_version_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());

    let missing = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![],
        body: None,
    });
    assert_eq!(missing.status, 400);
    assert_eq!(missing.code().as_deref(), Some("incompatible_version"));

    let wrong = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![("X-Symbol-Gate-Api".into(), "2".into())],
        body: None,
    });
    assert_eq!(wrong.status, 400);
    assert_eq!(wrong.code().as_deref(), Some("incompatible_version"));
}

// ---------------------------------------------------------------------------
// Stale writes change nothing
// ---------------------------------------------------------------------------

#[test]
fn a_stale_revision_changes_nothing() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let before = decisions(&harness);

    let response = harness.post(
        "/api/v1/items/approve",
        &format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":9999}}"#),
    );
    assert_eq!(response.status, 409);
    assert_eq!(response.code().as_deref(), Some("session_stale"));
    assert_eq!(decisions(&harness), before, "a refused write moved something");
}

#[test]
fn a_stale_item_digest_changes_nothing() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, _) = first_pending(&harness);
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");
    let before = decisions(&harness);

    let response = harness.post(
        "/api/v1/items/approve",
        &format!(
            r#"{{"item_id":"{id}","item_digest":"{}","session_revision":{revision}}}"#,
            "0".repeat(64)
        ),
    );
    assert_eq!(response.status, 409);
    assert_eq!(response.code().as_deref(), Some("session_stale"));
    assert_eq!(decisions(&harness), before);
}

// ---------------------------------------------------------------------------
// No inherited approval
// ---------------------------------------------------------------------------

/// The product's core invariant, over the wire: one request, one item.
#[test]
fn approving_one_item_leaves_every_other_item_untouched() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");
    let before = decisions(&harness);

    let response = harness.post(
        "/api/v1/items/approve",
        &format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":{revision}}}"#),
    );
    assert_eq!(response.status, 200, "{}", response.body);

    let after = decisions(&harness);
    assert_eq!(after.get(&id).map(String::as_str), Some("approved"));
    assert_eq!(after.len(), before.len());
    for (other, decision) in &before {
        if other == &id {
            continue;
        }
        assert_eq!(after.get(other), Some(decision), "{other} changed");
    }
}

#[test]
fn clearing_feedback_returns_an_item_to_pending_and_never_to_approved() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");

    let feedback = harness.post(
        "/api/v1/items/feedback",
        &format!(
            r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":{revision},"message":"rename this"}}"#
        ),
    );
    assert_eq!(feedback.status, 200, "{}", feedback.body);
    assert_eq!(decisions(&harness).get(&id).map(String::as_str), Some("feedback_requested"));

    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");
    let cleared = harness.post(
        "/api/v1/items/feedback/clear",
        &format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":{revision}}}"#),
    );
    assert_eq!(cleared.status, 200, "{}", cleared.body);
    assert_eq!(
        decisions(&harness).get(&id).map(String::as_str),
        Some("pending"),
        "clearing feedback must never approve"
    );
}

// ---------------------------------------------------------------------------
// Malformed requests are answered, not crashed on
// ---------------------------------------------------------------------------

#[test]
fn malformed_requests_are_answered_with_a_status() {
    let harness = Harness::start(FakeEngine::change_repository());

    // Invalid JSON, missing fields, and wrong types all reach a route that must
    // refuse them rather than deserialize something it then trusts.
    for body in [
        "{",
        "{}",
        r#"{"item_id":123,"item_digest":true,"session_revision":"x"}"#,
        r#"{"item_id":"a","item_digest":"b"}"#,
        "null",
        "[]",
    ] {
        let response = harness.post("/api/v1/items/approve", body);
        assert!(
            (400..500).contains(&response.status),
            "body {body:?} answered {}",
            response.status
        );
    }

    // An unknown route, and a known route with the wrong method.
    assert_eq!(harness.get("/api/v1/nope").status, 404);
    assert_eq!(harness.get("/api/v1/items/approve").status, 405);
}

#[test]
fn an_unknown_symbol_key_invents_nothing() {
    let harness = Harness::start(FakeEngine::change_repository());
    let response = harness.get("/api/v1/symbol?key=rust%3A%3Apkg%3Anot-a-real-symbol");
    assert_eq!(response.status, 404);
    assert!(!response.body.contains("not-a-real-symbol\",\"name\""), "{}", response.body);
}

// ---------------------------------------------------------------------------
// Blocking, and refusing to mutate while blocked
// ---------------------------------------------------------------------------

#[test]
fn a_blocked_engine_serves_a_blocking_screen_and_refuses_every_mutation() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");

    harness
        .engine
        .block_with(ErrorCode::ExtractionFailed, "the indexer exited 1");

    // The cached snapshot is held until something invalidates it, so the
    // failure surfaces the way it does in production: on the next rescan.
    let rescan = harness.post("/api/v1/rescan", "{}");
    assert_ne!(rescan.status, 200, "a rescan onto a failed extractor reported success");

    // `blocked` is an application state, not a transport error: the reviewer
    // gets one screen naming the cause, never a partial tree.
    let session = harness.get("/api/v1/session");
    assert_eq!(session.status, 200);
    let parsed: serde_json::Value = serde_json::from_str(&session.body).expect("json");
    assert_eq!(parsed["state"], "blocked");
    assert_eq!(parsed["blocking"]["code"], "extraction_failed");

    let approve = harness.post(
        "/api/v1/items/approve",
        &format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":{revision}}}"#),
    );
    assert_ne!(approve.status, 200, "a blocked session accepted an approval");
}

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------
//
// Signing is one round trip and the browser composes what it signs. So these
// tests do what the browser does: read `GET /session`, build the approval
// statement out of it, sign that with a real key, and post it. Nothing is
// borrowed from the server about *what* to sign — that is the whole property
// under test, because a statement the server dictated would be a statement the
// reviewer could not check.

/// A deterministic Nostr key, so the suite needs no external tool.
fn test_key() -> k256::schnorr::SigningKey {
    let mut bytes = [11u8; 32];
    bytes[0] = 0x01;
    k256::schnorr::SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
}

/// Build the approval statement from a `GET /session` body, as the page does.
///
/// Every value here comes off the wire. The material is read out of `nodes`,
/// which is what the page renders from, so what gets signed is what a reviewer
/// looking at that page was shown.
fn statement_from_session(session: &serde_json::Value) -> String {
    let view = &session["session"];
    let nodes = view["nodes"].as_array().expect("nodes");

    let mut approved: Vec<serde_json::Value> = view["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|item| item["decision"] == "approved")
        .map(|item| {
            let key = item["symbol_key"].as_str().expect("symbol_key");
            let node = nodes
                .iter()
                .find(|node| node["key"] == key)
                .unwrap_or_else(|| panic!("no row for reviewable item {key}"));
            let mut entry = serde_json::json!({
                "key": key,
                "name": node["name"],
                "kind": node["kind"],
                "operation": item["operation"],
                "shape": statement_shape(&node["shape"]),
            });
            if !node["summary"].is_null() {
                entry["summary"] = node["summary"].clone();
            }
            entry
        })
        .collect();
    approved.sort_by(|a, b| a["key"].as_str().unwrap().cmp(b["key"].as_str().unwrap()));

    let mut statement = serde_json::json!({
        "format_version": 1,
        "repository_id": view["repository"]["id"],
        "approval_kind": view["mode"],
        "policy_sha256": view["policy"]["digest"],
        "surface_sha256": view["surface_digest"],
        "sequence": view["approval"]["next_sequence"],
        "approved": approved,
    });
    let previous = &view["approval"]["previous_surface_digest"];
    if !previous.is_null() {
        statement["previous_surface_sha256"] = previous.clone();
    }

    String::from_utf8(
        symbol_gate_core::canonical::to_canonical_indented_bytes(&statement)
            .expect("a statement canonicalizes"),
    )
    .expect("canonical JSON is UTF-8")
}

/// The canonical spelling of a wire shape.
///
/// The wire makes `modifiers` and `bounds` always-present arrays for the
/// renderer's convenience; the canonical form omits them when empty, so that an
/// empty list cannot alter a digest. The page has to undo that convenience
/// before it signs.
fn statement_shape(shape: &serde_json::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    out.insert("form".into(), shape["form"].clone());
    for field in ["declared_type", "return_type", "payload", "default_value"] {
        if !shape[field].is_null() {
            out.insert(field.into(), shape[field].clone());
        }
    }
    for field in ["modifiers", "bounds"] {
        let values = shape[field].as_array().cloned().unwrap_or_default();
        if !values.is_empty() {
            out.insert(field.into(), serde_json::Value::Array(values));
        }
    }
    serde_json::Value::Object(out)
}

/// Sign one statement the way a NIP-07 extension would, and render the request.
fn sign_request(repository_id: &str, revision: u64, content: &str, baseline: bool) -> String {
    let key = test_key();
    let pubkey = hex::encode(key.verifying_key().to_bytes());
    let unsigned =
        symbol_gate_core::nostr::UnsignedEvent::approval(repository_id, content, 1_735_689_600);
    let id = unsigned.id_for(&pubkey);
    let sig = key
        .sign_raw(&hex::decode(&id).expect("hex id"), &[0u8; 32])
        .expect("signs");
    let event = serde_json::json!({
        "id": id,
        "pubkey": pubkey,
        "kind": unsigned.kind,
        "created_at": unsigned.created_at,
        "tags": unsigned.tags,
        "content": content,
        "sig": hex::encode(sig.to_bytes()),
    });
    serde_json::json!({
        "session_revision": revision,
        "event": event,
        "accept_baseline": baseline,
        "accept_policy_change": false,
    })
    .to_string()
}

/// The session must carry everything the statement needs, or the page cannot
/// compose one and signing goes back to trusting whatever the server hands out.
#[test]
fn the_session_carries_everything_needed_to_compose_the_statement() {
    let harness = Harness::start(FakeEngine::change_repository());
    harness.engine.approve_all().expect("approves");

    let composed = statement_from_session(&harness.session());
    assert_eq!(
        composed,
        harness.engine.statement_to_sign(),
        "the wire session does not determine the statement the engine expects"
    );
    // And it is readable: the symbols are in it by name and description, not
    // as a digest a person cannot check.
    assert!(composed.contains("\"name\": \"Session\""), "{composed}");
    assert!(composed.contains("\"summary\": \"The reviewer's session, rewritten.\""), "{composed}");
}

#[test]
fn a_signed_session_stores_the_approval() {
    let harness = Harness::start(FakeEngine::change_repository());
    harness.engine.approve_all().expect("approves");

    let session = harness.session();
    let revision = session["session"]["revision"].as_u64().expect("revision");
    let repository = session["session"]["repository"]["id"].as_str().expect("id").to_string();
    let body = sign_request(&repository, revision, &statement_from_session(&session), false);

    let response = harness.post("/api/v1/sign", &body);
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "signed", "{}", response.body);
    assert!(harness.engine.last_sign_outcome().is_some(), "nothing was stored");
}

#[test]
fn signing_a_pending_session_is_refused_and_stores_nothing() {
    let harness = Harness::start(FakeEngine::change_repository());
    let session = harness.session();
    let revision = session["session"]["revision"].as_u64().expect("revision");
    let repository = session["session"]["repository"]["id"].as_str().expect("id").to_string();

    // A statement over no approved symbols at all: the reviewer signed nothing,
    // which is exactly what an undecided session has to offer.
    let body = sign_request(&repository, revision, &statement_from_session(&session), false);
    let response = harness.post("/api/v1/sign", &body);
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "blocked", "{}", response.body);
    assert!(harness.engine.last_sign_outcome().is_none(), "a pending session was stored");
}

/// The finding this whole design exists to produce.
///
/// The signature is genuine and the key is whatever the reviewer's is; only the
/// material differs from what the repository holds. That is not a protocol
/// error to retry — it is someone having read one thing and the repository
/// containing another — so it comes back named.
#[test]
fn signing_material_the_repository_does_not_contain_is_reported_as_a_mismatch() {
    let harness = Harness::start(FakeEngine::change_repository());
    harness.engine.approve_all().expect("approves");

    let session = harness.session();
    let revision = session["session"]["revision"].as_u64().expect("revision");
    let repository = session["session"]["repository"]["id"].as_str().expect("id").to_string();

    // One summary substituted between what was displayed and what is declared.
    let mut statement: serde_json::Value =
        serde_json::from_str(&statement_from_session(&session)).expect("statement json");
    statement["approved"][0]["summary"] =
        serde_json::json!("Something the repository never said.");
    let substituted = String::from_utf8(
        symbol_gate_core::canonical::to_canonical_indented_bytes(&statement).expect("canonical"),
    )
    .expect("utf-8");

    let response =
        harness.post("/api/v1/sign", &sign_request(&repository, revision, &substituted, false));
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "mismatch", "{}", response.body);
    assert!(
        !parsed["symbols"].as_array().expect("symbols").is_empty(),
        "a mismatch that names no symbol tells the reviewer nothing: {}",
        response.body
    );
    assert!(harness.engine.last_sign_outcome().is_none(), "a mismatch was stored");
}

/// An event whose signature does not verify is refused as a signature problem,
/// never as a mismatch: the reviewer needs to know which of the two it is.
#[test]
fn an_event_with_an_invented_signature_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());
    harness.engine.approve_all().expect("approves");
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");

    let forged = format!(
        r#"{{"session_revision":{revision},"accept_baseline":false,"accept_policy_change":false,"event":{{"id":"{id}","pubkey":"{pk}","kind":29999,"created_at":1735689600,"tags":[["d","forged"],["symbol-gate","v1"]],"content":"whatever I like","sig":"{sig}"}}}}"#,
        id = "0".repeat(64),
        pk = "1".repeat(64),
        sig = "2".repeat(128),
    );
    let response = harness.post("/api/v1/sign", &forged);
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "signature_invalid", "{}", response.body);
    assert!(harness.engine.last_sign_outcome().is_none());
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

/// No response body may carry an absolute path. A path is how a reader learns
/// where the trust root lives, and the trust root is the whole security model.
#[test]
fn no_response_body_carries_an_absolute_path() {
    let harness = Harness::start(FakeEngine::change_repository());
    // Read the item while the session is still readable; the point of the test
    // is what comes back once every route is failing.
    let (id, digest) = first_pending(&harness);
    let item_body =
        format!(r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":1}}"#);

    let secret = "/Users/someone/secret/repo/.symbol-gate/policy.toml";
    harness
        .engine
        .block_with(ErrorCode::PolicyInvalid, format!("cannot read {secret}"));

    let responses = [
        harness.post("/api/v1/rescan", "{}"),
        harness.get("/api/v1/session"),
        harness.get("/api/v1/presets"),
        harness.get("/api/v1/symbol?key=rust%3A%3Apkg%3Aa"),
        harness.post("/api/v1/items/approve", &item_body),
        harness.post("/api/v1/rescan", "{}"),
        harness.post(
            "/api/v1/sign",
            r#"{"session_revision":1,"accept_baseline":false,"accept_policy_change":false,
                "event":{"id":"aa","pubkey":"bb","kind":29999,"created_at":1,
                         "tags":[["d","x"]],"content":"{}","sig":"cc"}}"#,
        ),
    ];

    for response in &responses {
        assert!(
            !response.body.contains(secret),
            "an absolute path reached the browser: {}",
            response.body
        );
        assert!(
            !response.body.contains("/Users/someone"),
            "part of an absolute path reached the browser: {}",
            response.body
        );
    }
}
