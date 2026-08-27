//! The review server over a *real* repository, driven across a real socket.
//!
//! The contract suite in `contract.rs` drives every route, but always against
//! `FakeEngine`, whose mutators hand back a prepared snapshot. Nothing there can
//! observe how much work a request costs, because the fake does none: a
//! `POST /items/approve` that re-extracts the whole repository behind the
//! reviewer's click looks exactly like one that does not.
//!
//! So this file trades route coverage for engine realism. It runs
//! `WorkspaceEngine` over a temporary repository whose extractor is a `/bin/sh`
//! script that records every invocation, and asserts what each request costs in
//! extractions. That is the property the review UI actually depends on: a
//! decision is a session-file write, and putting a scan behind it makes every
//! approval take as long as a full scan of the repository — on a real codebase,
//! long enough that the browser looks hung.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::extractor::native::NativeExtractorDocument;
use symbol_gate_core::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
use symbol_gate_core::policy::{
    default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
    GeneratedCodePolicy, Policy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
};
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
};
use symbol_gate_core::workspace::Workspace;
use symbol_gate_web::engine::workspace::WorkspaceEngine;
use symbol_gate_web::state::ReviewServer;
use symbol_gate_web::{ReviewServerOptions, API_VERSION};

/// The one source file the scripted extractor claims.
const SOURCE_FILE: &str = "src/lib.rs";

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// A temporary repository, its counting extractor, and a server in front of it.
struct Fixture {
    _repo: tempfile::TempDir,
    _user: tempfile::TempDir,
    _tools: tempfile::TempDir,
    /// Every extractor run appends one line here.
    tally: PathBuf,
    addr: SocketAddr,
    handle: symbol_gate_web::http::ServerHandle,
}

impl Fixture {
    /// Build the repository, open it, and serve it on an ephemeral port.
    fn start() -> Fixture {
        let repo = tempfile::tempdir().expect("repository temp dir");
        let user = tempfile::tempdir().expect("user temp dir");
        let tools = tempfile::tempdir().expect("tools temp dir");

        write_file(&repo.path().join(SOURCE_FILE), "// placeholder\n");

        let document = tools.path().join("candidates.json");
        write_file(&document, &serde_json::to_string(&extractor_document()).expect("document"));

        // The tally is what makes this suite different from the contract one:
        // the script records that it ran before it answers, so a test can say
        // exactly how many extractions a request cost.
        let tally = tools.path().join("extractions");
        let script = tools.path().join("extract.sh");
        write_file(
            &script,
            &format!(
                "#!/bin/sh\necho ran >> {}\nexec cat {}\n",
                shell_quote(&tally),
                shell_quote(&document)
            ),
        );
        make_executable(&script);

        policy_for(&script).save(&RepoPaths::new(repo.path()).policy()).expect("save policy");

        let workspace = Workspace::open_at(repo.path())
            .expect("open workspace")
            .with_user(UserPaths { root: user.path().to_path_buf() });
        let engine = WorkspaceEngine::new(workspace).expect("engine");

        let options = ReviewServerOptions {
            repo_root: repo.path().to_path_buf(),
            open_browser: false,
            port: None,
        };
        let server = ReviewServer::bind_for_test(Box::new(engine), &options).expect("bind");
        let addr = server.local_addr();
        let handle = server.handle();
        std::thread::spawn(move || {
            let _ = server.run();
        });

        Fixture { _repo: repo, _user: user, _tools: tools, tally, addr, handle }
    }

    /// How many times the extractor has run since the repository was created.
    fn extractions(&self) -> usize {
        match std::fs::read_to_string(&self.tally) {
            Ok(text) => text.lines().count(),
            // Absent until the first run, which is zero runs.
            Err(_) => 0,
        }
    }

    /// Send one request and read its status and body.
    fn send(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let mut stream = TcpStream::connect(self.addr).expect("connect");
        // Generous: a scan of this repository is milliseconds, but a machine
        // under load must fail on the assertion rather than on the clock.
        stream.set_read_timeout(Some(Duration::from_secs(60))).ok();

        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\n", self.addr);
        head.push_str(&format!("X-Symbol-Gate-Api: {API_VERSION}\r\n"));
        if let Some(body) = body {
            head.push_str("Content-Type: application/json\r\n");
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).expect("write head");
        if let Some(body) = body {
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
        let mut text = String::new();
        reader.read_to_string(&mut text).ok();
        (status, text)
    }

    /// The session document, parsed.
    fn session(&self) -> serde_json::Value {
        let (status, body) = self.send("GET", "/api/v1/session", None);
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<serde_json::Value>(&body).expect("session json")["session"].clone()
    }

    /// The first review item's id and digest, with the revision it sits at.
    fn first_item(&self) -> (String, String, u64) {
        let session = self.session();
        let revision = session["revision"].as_u64().expect("revision");
        let item = session["items"].get(0).cloned().expect("at least one review item");
        let id = item["id"].as_str().expect("item id").to_string();
        let digest = item["digest"].as_str().expect("item digest").to_string();
        (id, digest, revision)
    }

    /// One item's recorded decision.
    fn decision(&self, item_id: &str) -> String {
        let session = self.session();
        let items = session["items"].as_array().expect("items");
        let item = items
            .iter()
            .find(|item| item["id"].as_str() == Some(item_id))
            .unwrap_or_else(|| panic!("{item_id} is not in the session"));
        item["decision"].as_str().expect("decision").to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.handle.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Repository construction
// ---------------------------------------------------------------------------

/// A policy whose only extractor is `script`, claiming the one source file.
fn policy_for(script: &Path) -> Policy {
    Policy {
        format_version: POLICY_FORMAT_VERSION,
        repository_id: "sg-workspace-engine-test".into(),
        normalization_version: NORMALIZATION_VERSION,
        roots: vec!["src".into()],
        exclude: default_exclude_globs(),
        source_globs: default_source_globs(),
        extractors: vec![ExtractorConfig {
            id: "rust".into(),
            language: "rust".into(),
            preset: None,
            protocol: ExtractorProtocol::Native,
            command: vec![script.display().to_string()],
            // Empty so `resolve_version` reports the pinned string verbatim and
            // no external tool is consulted.
            version_command: Vec::new(),
            pinned_version: "scripted-native 1.0.0".into(),
            output_path: None,
            claims: vec!["**/*.rs".into()],
            timeout_secs: 60,
            unindexed_files: UnindexedFilePolicy::Fail,
            env: Vec::new(),
        }],
        symbol_kinds: SymbolKindPolicy::default(),
        generated_code: GeneratedCodePolicy::Exclude,
        reviewable: Default::default(),
        include_test_code: false,
        labels: Vec::new(),
    }
    .normalized()
}

/// The fixed document the scripted extractor prints on every run.
fn extractor_document() -> NativeExtractorDocument {
    NativeExtractorDocument {
        contract_version: EXTRACTOR_CONTRACT_VERSION,
        tool_version: "scripted-native 1.0.0".into(),
        processed_files: vec![SOURCE_FILE.to_string()],
        candidates: vec![
            candidate(node("rust::pkg:demo", SymbolKind::Package)),
            candidate(node("rust::pkg:demo/fn:run", SymbolKind::Function)),
        ],
        diagnostics: Vec::new(),
        supports_generated_origin: true,
        fatal_errors: Vec::new(),
    }
}

fn candidate(node: CanonicalNode) -> SymbolCandidate {
    SymbolCandidate { node, location: None, is_test: false }
}

/// Build a candidate node from its canonical key.
fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
    let key = SymbolKey::new(key);
    // `CanonicalNode::validate` re-renders `<kind-tag>:<name>` from the node's
    // own fields, so the name has to be derived from the key the same way.
    let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let name = segment.split_once(':').map_or("", |(_, name)| name).to_string();
    let form = match kind {
        SymbolKind::Package => ShapeForm::Container,
        _ => ShapeForm::Callable,
    };
    CanonicalNode {
        language: "rust".into(),
        parent_key: key.parent(),
        name,
        key,
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        // Context-bearing kinds owe a summary; without one every item is
        // incomplete and nothing in the session is approvable.
        summary: kind.is_context_bearing().then(|| format!("{kind:?} summary.")),
        extended_documentation: None,
        doc_links: Vec::new(),
        shape: Shape { form, ..Shape::default() },
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

fn write_file(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create dirs");
    std::fs::write(path, contents).expect("write file");
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Single-quote a path for `/bin/sh`.
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// A decision must cost no extraction at all.
///
/// This is the regression. `approve` writes one field in the user-local session
/// file; the surface it was derived from cannot have moved. Re-extracting to
/// rebuild the response put a full scan behind every click, which on a real
/// repository is tens of seconds — the request does answer, eventually, but no
/// client waits that long and the app reads as hung.
#[test]
fn approving_an_item_runs_no_extractor() {
    let fixture = Fixture::start();
    let (item_id, digest, revision) = fixture.first_item();
    let before = fixture.extractions();
    assert!(before > 0, "the session must have been derived from a real scan");

    let (status, body) = fixture.send(
        "POST",
        "/api/v1/items/approve",
        Some(&format!(
            r#"{{"item_id":"{item_id}","item_digest":"{digest}","session_revision":{revision}}}"#
        )),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        fixture.extractions(),
        before,
        "approving re-extracted the repository; a decision must not scan"
    );
    assert_eq!(fixture.decision(&item_id), "approved");
}

/// Withdrawing a decision costs no extraction either.
#[test]
fn unapproving_an_item_runs_no_extractor() {
    let fixture = Fixture::start();
    let (item_id, digest, revision) = fixture.first_item();
    let approve = format!(
        r#"{{"item_id":"{item_id}","item_digest":"{digest}","session_revision":{revision}}}"#
    );
    let (status, body) = fixture.send("POST", "/api/v1/items/approve", Some(&approve));
    assert_eq!(status, 200, "{body}");

    let revision = fixture.session()["revision"].as_u64().expect("revision");
    let before = fixture.extractions();
    let (status, body) = fixture.send(
        "POST",
        "/api/v1/items/unapprove",
        Some(&format!(
            r#"{{"item_id":"{item_id}","item_digest":"{digest}","session_revision":{revision}}}"#
        )),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(fixture.extractions(), before, "unapproving re-extracted the repository");
    assert_eq!(fixture.decision(&item_id), "pending");
}

/// Reading the session again costs no extraction.
///
/// The first read is the cold start and does extract — there is no session and
/// no surface until something builds them. Every read after it must be free.
#[test]
fn rereading_the_session_runs_no_extractor() {
    let fixture = Fixture::start();
    fixture.session();
    let before = fixture.extractions();
    assert!(before > 0, "the first read must have extracted");
    fixture.session();
    assert_eq!(fixture.extractions(), before, "a repeated read re-extracted the repository");
}

/// `rescan` is the one request that must extract, because that is what it means.
///
/// Pinned beside the others so the reuse above can never be widened into
/// "nothing ever scans again": freshness has to stay exactly one explicit
/// request away, and `/sign`'s mandatory pre-sign rescan goes through here.
#[test]
fn rescan_runs_the_extractor() {
    let fixture = Fixture::start();
    let before = fixture.extractions();
    let (status, body) = fixture.send("POST", "/api/v1/rescan", Some("{}"));
    assert_eq!(status, 200, "{body}");
    assert!(
        fixture.extractions() > before,
        "rescan did not re-extract: {before} extractions before and after"
    );
}
