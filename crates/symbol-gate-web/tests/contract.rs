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

/// A running server, its token, and the thread serving it.
struct Harness {
    addr: SocketAddr,
    origin: String,
    token: String,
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
        let (server, token) =
            ReviewServer::bind_for_test(Box::new(SharedEngine(Arc::clone(&engine))), &options)
                .expect("bind");
        let addr = server.local_addr();
        let origin = server.origin().to_string();
        let handle = server.handle();
        std::thread::spawn(move || {
            let _ = server.run();
        });
        Harness { addr, origin, token, engine, handle }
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

    /// A GET carrying the right token and version.
    fn get(&self, path: &str) -> Response {
        self.send(&Request {
            method: "GET",
            path,
            headers: vec![
                ("Authorization".into(), format!("Bearer {}", self.token)),
                ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
            ],
            body: None,
        })
    }

    /// A POST carrying the right token, version, and origin.
    fn post(&self, path: &str, body: &str) -> Response {
        self.send(&Request {
            method: "POST",
            path,
            headers: vec![
                ("Authorization".into(), format!("Bearer {}", self.token)),
                ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
                ("Origin".into(), self.origin.clone()),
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
    fn prepare_sign(&self, baseline: bool, policy: bool) -> symbol_gate_core::Result<symbol_gate_web::engine::UnsignedEvent> {
        self.0.prepare_sign(baseline, policy)
    }
    fn complete_sign(&self, event: &symbol_gate_web::engine::SignedEvent) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSignOutcome> {
        self.0.complete_sign(event)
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
// Authentication and the guards
// ---------------------------------------------------------------------------

#[test]
fn a_request_with_no_token_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());
    let response = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![("X-Symbol-Gate-Api".into(), API_VERSION.to_string())],
        body: None,
    });
    assert_eq!(response.status, 401);
    assert_eq!(response.code().as_deref(), Some("unauthorized"));
}

#[test]
fn a_request_with_the_wrong_token_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());
    let response = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![
            ("Authorization".into(), format!("Bearer {}", "0".repeat(64))),
            ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
        ],
        body: None,
    });
    assert_eq!(response.status, 401);
}

/// Two repositories can be reviewed at once, each with its own process and its
/// own token. Neither token may open the other's session.
#[test]
fn a_token_valid_for_another_server_is_refused() {
    let first = Harness::start(FakeEngine::change_repository());
    let second = Harness::start(FakeEngine::change_repository());
    assert_ne!(first.token, second.token);

    let response = first.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![
            ("Authorization".into(), format!("Bearer {}", second.token)),
            ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
        ],
        body: None,
    });
    assert_eq!(response.status, 401);
}

#[test]
fn a_missing_or_wrong_api_version_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());

    let missing = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![("Authorization".into(), format!("Bearer {}", harness.token))],
        body: None,
    });
    assert_eq!(missing.status, 400);
    assert_eq!(missing.code().as_deref(), Some("incompatible_version"));

    let wrong = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![
            ("Authorization".into(), format!("Bearer {}", harness.token)),
            ("X-Symbol-Gate-Api".into(), "2".into()),
        ],
        body: None,
    });
    assert_eq!(wrong.status, 400);
    assert_eq!(wrong.code().as_deref(), Some("incompatible_version"));
}

#[test]
fn a_mutation_without_a_same_origin_header_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());
    let (id, digest) = first_pending(&harness);
    let body = format!(
        r#"{{"item_id":"{id}","item_digest":"{digest}","session_revision":1}}"#
    );

    for origin in [None, Some("http://evil.example")] {
        let mut headers = vec![
            ("Authorization".into(), format!("Bearer {}", harness.token)),
            ("X-Symbol-Gate-Api".into(), API_VERSION.to_string()),
        ];
        if let Some(origin) = origin {
            headers.push(("Origin".into(), origin.to_string()));
        }
        let response = harness.send(&Request {
            method: "POST",
            path: "/api/v1/items/approve",
            headers,
            body: Some(&body),
        });
        assert_eq!(response.status, 403, "origin {origin:?} was accepted");
        assert_eq!(response.code().as_deref(), Some("origin_rejected"));
    }

    // And a GET still needs none.
    assert_eq!(harness.get("/api/v1/session").status, 200);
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

#[test]
fn signing_a_pending_session_is_refused_and_issues_no_event() {
    let harness = Harness::start(FakeEngine::change_repository());
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");

    let response = harness.post(
        "/api/v1/sign/prepare",
        &format!(
            r#"{{"session_revision":{revision},"accept_baseline":false,"accept_policy_change":false}}"#
        ),
    );
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "blocked", "{}", response.body);
    assert!(parsed["unsigned_event"].is_null(), "an event was issued for a pending session");
}

/// The property that makes browser-side signing safe: the server signs nothing
/// it did not ask for. A browser that could choose the bytes being signed could
/// approve a surface nobody reviewed.
#[test]
fn completing_with_an_event_the_server_never_issued_is_refused() {
    let harness = Harness::start(FakeEngine::change_repository());
    let revision = harness.session()["session"]["revision"].as_u64().expect("revision");

    let forged = format!(
        r#"{{"session_revision":{revision},"event":{{"id":"{id}","pubkey":"{pk}","kind":29999,"created_at":1735689600,"tags":[["d","forged"]],"content":"whatever I like","sig":"{sig}"}}}}"#,
        id = "0".repeat(64),
        pk = "1".repeat(64),
        sig = "2".repeat(128),
    );
    let response = harness.post("/api/v1/sign/complete", &forged);
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "signature_invalid", "{}", response.body);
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
            "/api/v1/sign/prepare",
            r#"{"session_revision":1,"accept_baseline":false,"accept_policy_change":false}"#,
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

/// The token authorizes everything; it must appear in nothing it authorizes.
#[test]
fn no_response_body_carries_the_session_token() {
    let harness = Harness::start(FakeEngine::change_repository());
    for path in ["/api/v1/session", "/api/v1/presets", "/", "/index.html"] {
        let response = harness.get(path);
        assert!(
            !response.body.contains(&harness.token),
            "the session token appeared in the body of {path}"
        );
    }
}
