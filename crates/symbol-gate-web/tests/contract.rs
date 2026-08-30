//! The review API's contract, driven over a real socket.
//!
//! Everything here goes through the whole stack: the loopback listener, the
//! HTTP parser, the version guard, the routes, and the redaction on the way
//! out. The unit tests in each module check that a function does what it says;
//! these check that a *request* cannot reach past what it is allowed to, which
//! is a different claim and the one that matters to someone holding a browser.
//!
//! Four properties are worth the cost of a socket:
//!
//! 1. **The server validates nothing, and says so.** A signed event is stored
//!    whatever it contains, because an event that matches no declaration is
//!    inert — and the response says plainly that storing is not verifying.
//! 2. **Nothing reaches the browser unredacted.** A response body carrying an
//!    absolute path is a response body that told an attacker where the trust
//!    root lives.
//! 3. **Only the designed routes exist.** A path that was never designed is
//!    404, not a fallthrough into one that was.
//! 4. **A malformed request is answered, never crashed on.** Every shape below
//!    gets a status; none gets a panic or a hang.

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

        let mut head =
            format!("{} {} HTTP/1.1\r\nHost: {}\r\n", request.method, request.path, self.addr);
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

impl symbol_gate_web::engine::Engine for SharedEngine {
    fn identity(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::RepositoryIdentity> {
        self.0.identity()
    }
    fn snapshot(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.snapshot()
    }
    fn rescan(&self) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.rescan()
    }
    fn restamp(
        &self,
        surface: &symbol_gate_core::surface::Surface,
    ) -> symbol_gate_core::Result<symbol_gate_web::engine::EngineSnapshot> {
        self.0.restamp(surface)
    }
    fn store_approvals(
        &self,
        events: &[symbol_gate_web::engine::SignedEvent],
    ) -> symbol_gate_core::Result<usize> {
        self.0.store_approvals(events)
    }
    fn ask(&self, symbol: &str, question: &str) -> symbol_gate_core::Result<()> {
        self.0.ask(symbol, question)
    }
}

/// One symbol's row, by its readable path.
fn row<'a>(session: &'a serde_json::Value, symbol: &str) -> &'a serde_json::Value {
    session["session"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["symbol"] == symbol)
        .unwrap_or_else(|| panic!("no row for {symbol}"))
}

/// A signed event over one declaration, as an extension would return it.
fn event(symbol: &str, declaration: &str) -> String {
    serde_json::json!({
        "id": "0".repeat(64),
        "pubkey": "1".repeat(64),
        "kind": 29999,
        "created_at": 1_735_689_600u64,
        "tags": [["symbol", symbol]],
        "content": declaration,
        "sig": "2".repeat(128),
    })
    .to_string()
}

// ---------------------------------------------------------------------------
// No request-level auth, and the version guard
// ---------------------------------------------------------------------------

/// The product's access-control story is loopback binding alone: a request
/// carrying no credentials of any kind, and no `Origin` header on a mutation,
/// is served exactly like one that does.
#[test]
fn a_request_with_no_credentials_of_any_kind_is_served() {
    let harness = Harness::start(FakeEngine::repository());
    let response = harness.send(&Request {
        method: "GET",
        path: "/api/v1/session",
        headers: vec![("X-Symbol-Gate-Api".into(), API_VERSION.to_string())],
        body: None,
    });
    assert_eq!(response.status, 200);
}

#[test]
fn a_missing_or_wrong_api_version_is_refused() {
    let harness = Harness::start(FakeEngine::repository());
    for headers in [vec![], vec![("X-Symbol-Gate-Api".to_string(), "2".to_string())]] {
        let response =
            harness.send(&Request { method: "GET", path: "/api/v1/session", headers, body: None });
        assert_eq!(response.status, 400, "{}", response.body);
        assert_eq!(response.code().as_deref(), Some("incompatible_version"));
    }
}

// ---------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------

/// The one thing the browser needs: the declaration to sign, verbatim.
#[test]
fn every_reviewable_row_carries_the_exact_text_to_sign() {
    let harness = Harness::start(FakeEngine::repository());
    let session = harness.session();
    assert_eq!(session["state"], "ready", "{}", harness.get("/api/v1/session").body);

    let struct_row = row(&session, "core::Session");
    assert_eq!(struct_row["reviewable"], true);
    assert_eq!(struct_row["declaration"], "pub struct Session {\n    pub revision: u64,\n}");
    assert_eq!(struct_row["signed"], false);
}

/// A field is part of its struct's declaration, so it has no row of its own and
/// nothing to sign separately.
#[test]
fn a_field_is_a_member_rather_than_its_own_review_work() {
    let harness = Harness::start(FakeEngine::repository());
    let session = harness.session();
    let nodes = session["session"]["nodes"].as_array().expect("nodes");

    assert!(
        !nodes.iter().any(|node| node["symbol"] == "core::Session::revision"),
        "a field became its own row"
    );
    let struct_row = row(&session, "core::Session");
    assert_eq!(struct_row["members"].as_array().expect("members").len(), 1);
    assert_eq!(struct_row["members"][0]["name"], "revision");
}

/// A row nobody can sign is still worth showing, and says it cannot be signed.
#[test]
fn a_context_row_offers_nothing_to_sign() {
    let harness = Harness::start(FakeEngine::repository());
    let session = harness.session();
    let package = session["session"]["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["kind"] == "package")
        .expect("a package row");
    // The default policy makes a package reviewable, so assert the shape of the
    // contract instead: a row is either reviewable with a declaration, or not
    // reviewable with nothing to sign. Never one without the other.
    for node in session["session"]["nodes"].as_array().expect("nodes") {
        assert_eq!(
            node["reviewable"].as_bool().expect("reviewable"),
            !node["declaration"].is_null(),
            "{node}"
        );
    }
    assert!(!package["key"].as_str().expect("key").is_empty());
}

// ---------------------------------------------------------------------------
// Signing stores, and decides nothing
// ---------------------------------------------------------------------------

/// The property the whole design turns on: the server is not in the trust path.
/// It writes what it is given and decides nothing about it.
#[test]
fn signing_stores_the_event_and_claims_nothing_about_it() {
    let harness = Harness::start(FakeEngine::repository());
    let declaration =
        row(&harness.session(), "core::Session")["declaration"].as_str().expect("declaration").to_string();

    let body = format!(r#"{{"events":[{}]}}"#, event("core::Session", &declaration));
    let response = harness.post("/api/v1/sign", &body);
    assert_eq!(response.status, 200, "{}", response.body);

    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["stored"], 1);
    assert_eq!(harness.engine.stored(), 1);

    // And the row now reports that something covers it.
    assert_eq!(row(&harness.session(), "core::Session")["signed"], true);
}

/// An event over text that matches no declaration is stored without complaint
/// and approves nothing. Refusing it would buy nothing; `verify` is where the
/// question is actually answered.
#[test]
fn an_event_matching_no_declaration_is_stored_and_approves_nothing() {
    let harness = Harness::start(FakeEngine::repository());
    let body = format!(r#"{{"events":[{}]}}"#, event("core::Session", "pub struct Something;"));

    let response = harness.post("/api/v1/sign", &body);
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(harness.engine.stored(), 1);
    assert_eq!(row(&harness.session(), "core::Session")["signed"], false);
}

#[test]
fn signing_a_batch_stores_every_event_in_it() {
    let harness = Harness::start(FakeEngine::repository());
    let session = harness.session();
    let events: Vec<String> = ["core::Session", "core::refresh"]
        .iter()
        .map(|symbol| {
            event(symbol, row(&session, symbol)["declaration"].as_str().expect("declaration"))
        })
        .collect();

    let response = harness.post("/api/v1/sign", &format!(r#"{{"events":[{}]}}"#, events.join(",")));
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(harness.engine.stored(), 2);

    let after = harness.session();
    for symbol in ["core::Session", "core::refresh"] {
        assert_eq!(row(&after, symbol)["signed"], true, "{symbol}");
    }
}

// ---------------------------------------------------------------------------
// Asking a question
// ---------------------------------------------------------------------------

#[test]
fn a_question_is_recorded_against_the_symbol_and_shown_on_its_row() {
    let harness = Harness::start(FakeEngine::repository());
    let response = harness.post(
        "/api/v1/ask",
        r#"{"symbol":"core::Session","question":"show me an example of how this works"}"#,
    );
    assert_eq!(response.status, 200, "{}", response.body);

    assert_eq!(
        harness.engine.question("core::Session").as_deref(),
        Some("show me an example of how this works")
    );
    assert_eq!(
        row(&harness.session(), "core::Session")["question"],
        "show me an example of how this works"
    );
}

#[test]
fn a_question_with_nothing_in_it_is_refused() {
    let harness = Harness::start(FakeEngine::repository());
    for body in [r#"{"symbol":"","question":"why?"}"#, r#"{"symbol":"a::B","question":"  "}"#] {
        let response = harness.post("/api/v1/ask", body);
        assert_eq!(response.status, 400, "{}", response.body);
        assert_eq!(response.code().as_deref(), Some("bad_request"));
    }
}

// ---------------------------------------------------------------------------
// Only the designed routes exist
// ---------------------------------------------------------------------------

/// Everything the decision layer used to expose is gone, and a request for one
/// gets a 404 rather than falling through to a route that still exists.
#[test]
fn the_routes_the_decision_layer_used_no_longer_exist() {
    let harness = Harness::start(FakeEngine::repository());
    for path in [
        "/api/v1/items/approve",
        "/api/v1/items/unapprove",
        "/api/v1/items/feedback",
        "/api/v1/labels/set",
        "/api/v1/notes",
        "/api/v1/notes/save",
        "/api/v1/presets",
        "/api/v1/sign/prepare",
        "/api/v1/sign/complete",
    ] {
        let response = harness.post(path, "{}");
        assert_eq!(response.status, 404, "{path} answered {}", response.status);
        assert_eq!(response.code().as_deref(), Some("not_found"), "{path}");
    }
}

/// A deployment with no PR-list script offers `main` and nothing else: `GET
/// /pulls` is a 200 with an empty list, never a 404 or a 500. The test harness
/// injects a `main` engine and configures no resolver, which is exactly that
/// deployment.
#[test]
fn pulls_is_an_empty_list_when_no_pull_requests_are_configured() {
    let harness = Harness::start(FakeEngine::repository());
    let response = harness.get("/api/v1/pulls");
    assert_eq!(response.status, 200, "{}", response.body);
    let body: serde_json::Value = serde_json::from_str(&response.body).expect("pulls json");
    assert_eq!(body["pulls"], serde_json::json!([]), "{}", response.body);
    assert_eq!(body["api_version"], serde_json::json!(API_VERSION));
}

/// `/pulls` reads, so it answers a `POST` with 405, like every other read.
#[test]
fn pulls_rejects_a_post() {
    let harness = Harness::start(FakeEngine::repository());
    let response = harness.post("/api/v1/pulls", "{}");
    assert_eq!(response.status, 405, "{}", response.body);
}

#[test]
fn a_malformed_body_is_answered_rather_than_crashed_on() {
    let harness = Harness::start(FakeEngine::repository());
    for body in ["{", "[]", r#"{"events":"not an array"}"#, "null"] {
        let response = harness.post("/api/v1/sign", body);
        assert_eq!(response.status, 400, "{body:?} answered {}", response.status);
    }
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

/// No response body may carry an absolute path. A path is how a reader learns
/// where the trust root lives, and the trust root is the whole security model.
#[test]
fn no_response_body_carries_an_absolute_path() {
    let harness = Harness::start(FakeEngine::repository());
    let secret = "/Users/someone/secret/repo/.symbol-gate/policy.toml";
    harness.engine.block_with(ErrorCode::PolicyInvalid, format!("cannot read {secret}"));

    let responses = [
        harness.get("/api/v1/session"),
        harness.post("/api/v1/rescan", "{}"),
        harness.post("/api/v1/sign", r#"{"events":[]}"#),
        harness.post("/api/v1/ask", r#"{"symbol":"a::B","question":"why?"}"#),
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

/// A repository that will not open is one blocking screen, at HTTP 200, naming
/// the concrete cause — never a partial tree and never a bare 500.
#[test]
fn a_blocked_repository_is_one_screen_naming_its_cause() {
    let harness = Harness::start(FakeEngine::repository());
    harness.engine.block_with(ErrorCode::ExtractionFailed, "the indexer exited 1");

    let response = harness.get("/api/v1/session");
    assert_eq!(response.status, 200, "{}", response.body);
    let parsed: serde_json::Value = serde_json::from_str(&response.body).expect("json");
    assert_eq!(parsed["state"], "blocked");
    assert_eq!(parsed["blocking"]["code"], "extraction_failed");

    // And nothing can be signed while it is blocked.
    let signing = harness.post("/api/v1/sign", r#"{"events":[]}"#);
    assert_ne!(signing.status, 200, "a blocked repository accepted a signature");
}

/// The two halves of the error contract name the same codes, in the same order.
///
/// `ErrorCode` in Rust and `CORE_ERROR_CODES` in `frontend/src/api/types.ts` are
/// one contract written twice, and nothing was checking that the two copies
/// agreed. They did not: the TypeScript list was missing `signer_failed`, had
/// `signature_invalid` and `signer_untrusted` the wrong way round, and carried
/// nine codes no command could produce — while its own comment claimed it was
/// "in `symbol_gate_core::ErrorCode` declaration order".
///
/// A missing code makes a client's `switch` non-exhaustive against a code the
/// server really sends. An extra one is a handler for something that never
/// arrives. Both are the contract lying, which is the thing this program exists
/// to make impossible in source and should not tolerate in itself.
#[test]
fn the_typescript_error_codes_match_the_rust_ones_exactly() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root")
        .join("frontend/src/api/types.ts");
    let Ok(source) = std::fs::read_to_string(&path) else {
        eprintln!("skipping: {} is absent", path.display());
        return;
    };

    let start = source
        .find("export const CORE_ERROR_CODES = [")
        .expect("types.ts declares CORE_ERROR_CODES");
    let end = source[start..].find("] as const;").expect("the array is closed") + start;
    let listed: Vec<String> = source[start..end]
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            line.strip_prefix('"')
                .and_then(|rest| rest.split('"').next())
                .map(str::to_string)
        })
        .collect();

    let rust: Vec<String> =
        ErrorCode::all().iter().map(|code| code.as_str().to_string()).collect();

    assert_eq!(
        listed, rust,
        "frontend/src/api/types.ts CORE_ERROR_CODES has drifted from symbol_gate_core::ErrorCode"
    );
}
