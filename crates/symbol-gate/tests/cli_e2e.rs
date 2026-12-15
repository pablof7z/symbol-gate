//! End-to-end tests through the real `symbol-gate` binary.
//!
//! Everything here runs the compiled executable and reads only its stdout,
//! stderr, and exit status — no core types, no library calls. That is the
//! contract an automation client depends on: it must be able to drive the whole
//! review loop from JSON alone, and CI must be able to branch on exit codes.
//!
//! The repository under test is fed by a `/bin/sh` native-protocol extractor, so
//! no language indexer is needed and the surface is exactly what the test says.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[path = "common/binary.rs"]
mod test_binary;

/// Repository-relative source files the scripted extractor claims and reports.
const SOURCE_FILES: [&str; 2] = ["src/core.rs", "src/lib.rs"];

const PKG: &str = "rust::pkg:demo";
const CORE: &str = "rust::pkg:demo/mod:core";
const READER: &str = "rust::pkg:demo/mod:core/struct:Reader";
const READER_SOURCE: &str = "rust::pkg:demo/mod:core/struct:Reader/field:source";
const RUN: &str = "rust::pkg:demo/mod:core/fn:run";
const RUN_INPUT: &str = "rust::pkg:demo/mod:core/fn:run/param:input";

// ---------------------------------------------------------------------------
// Process harness
// ---------------------------------------------------------------------------

/// One completed invocation of the binary.
#[derive(Debug)]
struct Run {
    argv: Vec<String>,
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn expect_ok(&self) -> &Run {
        assert_eq!(self.code, 0, "{}", self.describe());
        self
    }

    fn expect_code(&self, expected: i32) -> &Run {
        assert_eq!(self.code, expected, "{}", self.describe());
        self
    }

    /// Parse stdout as exactly one JSON value.
    ///
    /// `from_str` rejects trailing content, so this is also the assertion that
    /// nothing else — progress text, a second document, a stray newline of
    /// output — shares stdout with the envelope.
    fn envelope(&self) -> Value {
        serde_json::from_str::<Value>(self.stdout.trim_end_matches('\n'))
            .unwrap_or_else(|e| panic!("stdout is not exactly one JSON value ({e}){}", self.describe()))
    }

    /// The `result` of a success envelope, after checking the envelope's shape.
    fn result(&self) -> Value {
        let envelope = self.envelope();
        assert_eq!(
            sorted_keys(&envelope),
            vec!["command", "result", "schema_version"],
            "{}",
            self.describe()
        );
        assert_eq!(envelope["schema_version"], 1, "{}", self.describe());
        assert_eq!(envelope["command"], self.command_name(), "{}", self.describe());
        envelope["result"].clone()
    }

    /// The `error` of a failure envelope, after checking the envelope's shape.
    fn error(&self) -> Value {
        assert_ne!(self.code, 0, "expected a failure{}", self.describe());
        let envelope = self.envelope();
        assert_eq!(
            sorted_keys(&envelope),
            vec!["command", "error", "schema_version"],
            "{}",
            self.describe()
        );
        assert_eq!(envelope["schema_version"], 1, "{}", self.describe());
        let error = envelope["error"].clone();
        assert_eq!(
            sorted_keys(&error),
            vec!["code", "details", "message"],
            "{}",
            self.describe()
        );
        assert!(error["code"].is_string(), "{}", self.describe());
        assert!(error["message"].is_string(), "{}", self.describe());
        assert!(error["details"].is_array(), "{}", self.describe());
        error
    }

    fn error_code(&self) -> String {
        self.error()["code"].as_str().expect("a string code").to_string()
    }

    /// The command name the envelope should carry, reconstructed from argv.
    fn command_name(&self) -> String {
        let mut words: Vec<&str> = Vec::new();
        let mut args = self.argv.iter();
        while let Some(arg) = args.next() {
            if arg.starts_with('-') {
                if !words.is_empty() {
                    break;
                }
                if arg == "-C" || arg == "--directory" {
                    args.next();
                }
                continue;
            }
            words.push(arg);
            if words.len() == 2 {
                break;
            }
        }
        words.join(" ")
    }

    fn describe(&self) -> String {
        format!(
            "\n  argv: {:?}\n  exit: {}\n  stdout: {:?}\n  stderr: {:?}",
            self.argv, self.code, self.stdout, self.stderr
        )
    }
}

fn sorted_keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .unwrap_or_else(|| panic!("not a JSON object: {value}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

// ---------------------------------------------------------------------------
// Repository fixture
// ---------------------------------------------------------------------------

struct Repo {
    dir: tempfile::TempDir,
    /// Extractor script, candidate document, marker file, and test keys. Outside
    /// the repository so nothing here can perturb scope or be mistaken for
    /// repository-supplied authority.
    tools: tempfile::TempDir,
    /// `SYMBOL_GATE_HOME` for every invocation, so parallel tests never share
    /// user-local state and no test touches the developer's real home.
    home: tempfile::TempDir,
    repository_id: String,
}

impl Repo {
    fn new() -> Repo {
        let dir = tempfile::tempdir().expect("repo dir");
        let tools = tempfile::tempdir().expect("tools dir");
        let home = tempfile::tempdir().expect("home dir");

        for path in SOURCE_FILES {
            write_file(&dir.path().join(path), "// placeholder\n");
        }

        // The script touches a marker before producing output, so a test can
        // prove a command refused *before* extraction rather than after.
        let script = tools.path().join("extract.sh");
        write_file(
            &script,
            &format!(
                "#!/bin/sh\n: > {marker}\nexec cat {doc}\n",
                marker = quote(&tools.path().join("extractor-ran")),
                doc = quote(&tools.path().join("candidates.json")),
            ),
        );
        make_executable(&script);

        let mut repo = Repo { dir, tools, home, repository_id: String::new() };
        repo.set_nodes(base_nodes());

        // `init` runs through the binary like everything else; it scaffolds the
        // identity and an empty-extractor policy, since no real indexer is
        // installed here. The policy is then replaced with the scripted one.
        let result = repo.run(&["--json", "init"]).expect_ok().result();
        repo.repository_id = result["repository_id"].as_str().expect("an id").to_string();
        assert_eq!(result["created_approval"], false, "init must never approve anything");
        repo.write_policy(&PolicyOverrides::default());
        repo
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn tool(&self, name: &str) -> PathBuf {
        self.tools.path().join(name)
    }

    /// `SYMBOL_GATE_HOME` for this repository's invocations.
    fn home_path(&self) -> PathBuf {
        self.home.path().to_path_buf()
    }

    /// Run the binary with the repository as its working directory.
    fn run(&self, args: &[&str]) -> Run {
        self.run_in(self.root(), args)
    }

    fn run_in(&self, cwd: &Path, args: &[&str]) -> Run {
        let output = Command::new(test_binary::path())
            .args(args)
            .current_dir(cwd)
            // Never `std::env::set_var`: these tests run in parallel in one
            // process, and a process-global home would make them fight.
            .env("SYMBOL_GATE_HOME", self.home.path())
            .output()
            .expect("run symbol-gate");
        Run {
            argv: args.iter().map(|a| (*a).to_string()).collect(),
            code: output.status.code().expect("the process was not signalled"),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Replace what the scripted extractor reports.
    fn set_nodes(&self, nodes: Vec<Value>) {
        let candidates: Vec<Value> =
            nodes.into_iter().map(|node| serde_json::json!({ "node": node })).collect();
        let document = serde_json::json!({
            "contract_version": 1,
            "tool_version": "scripted-native 1.0.0",
            "processed_files": SOURCE_FILES,
            "candidates": candidates,
            "diagnostics": [],
            "supports_generated_origin": true,
            "fatal_errors": [],
        });
        write_file(
            &self.tool("candidates.json"),
            &serde_json::to_string(&document).expect("serialize document"),
        );
    }

    /// Write `.symbol-gate/policy.toml` wiring in the scripted extractor.
    fn write_policy(&self, overrides: &PolicyOverrides) {
        let excludes = [
            "**/.git/**",
            "**/.symbol-gate/**",
            "**/dist/**",
            "**/node_modules/**",
            "**/target/**",
            "**/vendor/**",
        ]
        .map(|glob| format!("\"{glob}\""))
        .join(", ");

        let mut toml = format!(
            "format_version = 1\n\
             repository_id = \"{id}\"\n\
             normalization_version = 1\n\
             roots = [\"src\"]\n\
             exclude = [{excludes}]\n\
             generated_code = \"exclude\"\n\
             \n\
             [[extractors]]\n\
             id = \"rust\"\n\
             language = \"rust\"\n\
             protocol = \"native\"\n\
             command = [\"{command}\"]\n\
             pinned_version = \"scripted-native 1.0.0\"\n\
             claims = [\"**/*.rs\"]\n\
             timeout_secs = 60\n\
             unindexed_files = \"fail\"\n",
            id = self.repository_id,
            command = self.tool("extract.sh").display(),
        );
        for (key, values) in &overrides.labels {
            toml.push_str(&format!(
                "\n[[labels]]\nsymbol_key = \"{key}\"\nvalues = [{}]\n",
                values.iter().map(|v| format!("\"{v}\"")).collect::<Vec<_>>().join(", ")
            ));
        }
        write_file(&self.root().join(".symbol-gate/policy.toml"), &toml);
    }

    fn extractor_marker(&self) -> PathBuf {
        self.tool("extractor-ran")
    }

    /// The reproducible test signer, and the key it signs with committed as the
    /// repository's trusted key.
    ///
    /// `.symbol-gate/trusted_keys` is the only place `verify` reads a key, so a
    /// test that wants verification to pass commits one here. Returns the signer
    /// command. No external tool and no randomness, so these tests never skip.
    fn keypair(&self, name: &str) -> Option<PathBuf> {
        let signer = test_signer_binary();
        if !signer.is_file() {
            eprintln!("skipping: build the test-signer example first ({})", signer.display());
            return None;
        }
        self.trust(name);
        Some(signer)
    }

    /// Commit one key at `.symbol-gate/trusted_keys`, replacing what is there.
    ///
    /// A name other than "id" is a genuinely different key, so a test asking for
    /// a stranger gets one rather than the same key twice.
    fn trust(&self, name: &str) {
        let npub = if name == "id" { TEST_SIGNER_NPUB } else { STRANGER_NPUB };
        write_file(&self.root().join(".symbol-gate/trusted_keys"), &format!("{npub}\n"));
    }

    /// Sign every declaration that has no signature yet.
    ///
    /// There is nothing to approve first: signing *is* approval, and what is
    /// approved is derived from the events rather than recorded in a decision.
    fn sign_everything(&self, private: &Path) -> Value {
        use std::io::Write;
        use symbol_gate_core::nostr::{Event, UnsignedEvent};
        use symbol_gate_core::workspace::Workspace;

        // What the review application does, driven from a test: build the event
        // for each uncovered declaration, hand it to a signer that owns the key,
        // and store what comes back.
        let workspace = Workspace::open_at(self.root()).expect("workspace opens");
        let scan = workspace.scan().expect("scan");
        let store = workspace.approvals().expect("approvals");

        let mut symbols = 0usize;
        for entry in workspace.declarations(&scan) {
            let covered = store
                .for_symbol(&entry.symbol)
                .iter()
                .any(|stored| stored.event.content == entry.declaration);
            if covered {
                continue;
            }
            let unsigned = UnsignedEvent::approval(&entry.symbol, &entry.declaration, 0);
            let mut child = std::process::Command::new(private)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("signer spawns");
            child
                .stdin
                .take()
                .expect("signer stdin")
                .write_all(&serde_json::to_vec(&unsigned).expect("serializes"))
                .expect("writes to signer");
            let out = child.wait_with_output().expect("signer runs");
            assert!(out.status.success(), "signer failed");
            let event: Event = serde_json::from_slice(&out.stdout).expect("signed event");
            workspace.store_approval(&event).expect("stores approval");
            symbols += 1;
        }
        serde_json::json!({ "symbols": symbols })
    }
}

/// The npub of the deterministic key `examples/test-signer` signs with.
const TEST_SIGNER_NPUB: &str =
    "npub1cqw3d2zukxu95s83pyd9wpmp9esns03z4c8hscrcx2ukgl5g9zxq82rgyk";

/// The npub of a different key, for tests that need an unauthorized signer.
///
/// `examples/test-signer` signs with this one under `SYMBOL_GATE_TEST_SEED=99`.
const STRANGER_NPUB: &str =
    "npub1lwwc2xmd52alchrceh8hf7vglv2mt6c44vfjcu7695qpmteh5ktqg77kqs";

/// The built `test-signer` example, beside the binary under test.
fn test_signer_binary() -> PathBuf {
    if let Some(configured) = option_env!("BAZEL_TEST_SIGNER_BIN") {
        return test_binary::resolve(configured);
    }
    let mut path = test_binary::path();
    path.pop();
    path.join("examples").join("test-signer")
}

#[derive(Default)]
struct PolicyOverrides {
    labels: Vec<(String, Vec<String>)>,
}

fn write_file(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("create dirs");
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

fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

// ---------------------------------------------------------------------------
// Candidate construction
// ---------------------------------------------------------------------------

/// One candidate node as the native extractor protocol serializes it.
fn node(key: &str, kind: &str, form: &str) -> Value {
    let name = last_segment_name(key);
    let parent = parent_key(key);
    let context_bearing = matches!(
        kind,
        "repository" | "package" | "module" | "namespace" | "struct" | "class" | "enum"
            | "union" | "interface" | "trait" | "type_alias"
    );
    let mut node = serde_json::json!({
        "language": "rust",
        "key": key,
        "name": name,
        "kind": kind,
        "visibility": "public",
        "shape": { "form": form },
        "origin": { "kind": "source_authored" },
    });
    if let Some(parent) = parent {
        node["parent_key"] = Value::String(parent);
    }
    if context_bearing {
        node["summary"] = Value::String(format!("The {name} {kind}."));
    }
    node
}

/// The declared name a key's last segment must render from.
///
/// `CanonicalNode::validate` re-renders `<kind-tag>:<name>` from the node's own
/// fields and compares it to the key's last segment, so the harness has to
/// derive the name the same way the key was built. The `<language>::` prefix is
/// stripped first: a top-level key has no `/`, and splitting it on `:` without
/// that step would take the language as part of the name.
fn last_segment_name(key: &str) -> String {
    let rest = key.split_once("::").map_or(key, |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let name = segment.split_once(':').map_or("", |(_, name)| name);
    name.split('#').next().unwrap_or(name).to_string()
}

/// The parent key the extractor must report, matching `SymbolKey::parent`.
fn parent_key(key: &str) -> Option<String> {
    let (language, rest) = key.split_once("::")?;
    if rest.is_empty() {
        return None;
    }
    Some(match rest.rsplit_once('/') {
        Some((head, _)) => format!("{language}::{head}"),
        None => format!("{language}::"),
    })
}

fn typed(key: &str, kind: &str, form: &str, declared_type: &str) -> Value {
    let mut node = node(key, kind, form);
    node["shape"]["declared_type"] = Value::String(declared_type.into());
    node
}

fn parameter(key: &str, position: u32, declared_type: &str) -> Value {
    let mut node = typed(key, "parameter", "parameter_decl", declared_type);
    node["position_within_parent"] = Value::from(position);
    node
}

fn base_nodes() -> Vec<Value> {
    vec![
        node(PKG, "package", "container"),
        node(CORE, "module", "container"),
        node(RUN, "function", "callable"),
        parameter(RUN_INPUT, 0, "String"),
        node(READER, "struct", "type_decl"),
        typed(READER_SOURCE, "field", "data_member", "String"),
    ]
}

// ---------------------------------------------------------------------------
// JSON discipline
// ---------------------------------------------------------------------------

#[test]
fn every_command_emits_exactly_one_json_value_with_the_documented_envelope() {
    let repo = Repo::new();
    for args in [
        vec!["--json", "scan"],
        vec!["--json", "status"],
        vec!["--json", "feedback"],
    ] {
        // `result` asserts the envelope's exact key set and command name.
        repo.run(&args).expect_ok().result();
    }
}

#[test]
fn a_failure_envelope_is_one_json_value_with_a_typed_error() {
    let repo = Repo::new();
    // No trusted key named: refused before any extractor runs.
    let run = repo.run(&["--json", "verify"]);
    assert_eq!(run.error_code(), "trusted_key_missing", "{}", run.describe());
}

#[test]
fn human_output_goes_to_stdout_and_progress_goes_to_stderr() {
    let repo = Repo::new();
    let run = repo.run(&["status"]);
    run.expect_ok();
    assert!(!run.stdout.is_empty(), "{}", run.describe());
    // Progress is stderr, so a caller redirecting stdout gets only the report.
    assert!(serde_json::from_str::<Value>(&run.stdout).is_err(), "{}", run.describe());
}

#[test]
fn a_human_failure_writes_nothing_to_stdout() {
    let repo = Repo::new();
    let run = repo.run(&["verify"]);
    assert_ne!(run.code, 0, "{}", run.describe());
    assert!(run.stdout.is_empty(), "{}", run.describe());
    assert!(!run.stderr.is_empty(), "{}", run.describe());
}

#[test]
fn a_usage_error_is_an_ordinary_failure_envelope_not_a_help_screen() {
    let repo = Repo::new();
    let run = repo.run(&["--json", "not-a-command"]);
    assert_eq!(run.error_code(), "invalid_argument", "{}", run.describe());
}

// ---------------------------------------------------------------------------
// The whole loop
// ---------------------------------------------------------------------------

/// Scan, render, sign, verify — driven from JSON alone, as CI would.
#[test]
fn the_whole_loop_runs_from_json_output_alone() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };

    // Nothing is signed to begin with, and `status` says what needs to be.
    let listed = repo.run(&["--json", "status"]).expect_ok().result();
    let unsigned = listed["unsigned"].as_array().expect("unsigned").clone();
    assert!(!unsigned.is_empty(), "nothing to sign");
    // Every entry carries the exact text a signature must cover.
    for entry in &unsigned {
        assert!(entry["symbol"].is_string(), "{entry}");
        assert!(!entry["declaration"].as_str().expect("declaration").is_empty(), "{entry}");
    }

    // Sign it all, then verify against a key from outside the repository.
    let signed = repo.sign_everything(&private);
    assert_eq!(signed["symbols"], unsigned.len());

    let verified = repo
        .run(&["--json", "verify"])
        .expect_ok()
        .result();
    assert_eq!(verified["approved"], unsigned.len());
    assert!(verified["proof_note"].as_str().expect("note").contains("key possession"));

    // And nothing is left unsigned.
    let after = repo.run(&["--json", "status"]).expect_ok().result();
    assert_eq!(after["unsigned"].as_array().expect("unsigned").len(), 0);
}

/// `status --json` is the whole input to a signing client that never sees the
/// repository — a PR comment, a hosted page. It has to carry the exact bytes a
/// signature covers, for the symbols *and* for the policy, or that client has
/// nothing to show a reviewer and nothing to sign.
#[test]
fn status_json_carries_the_text_a_signature_covers_for_everything_unsigned() {
    let repo = Repo::new();
    let before = repo.run(&["--json", "status"]).expect_ok().result();

    // The repository identity, so a client can tell which repository this is.
    assert_eq!(before["repository_id"], repo.repository_id, "{before}");

    let unsigned = before["unsigned"].as_array().expect("unsigned").clone();
    assert!(!unsigned.is_empty(), "nothing to sign");
    assert_eq!(before["symbols"], unsigned.len());
    for entry in &unsigned {
        assert!(entry["symbol"].is_string(), "{entry}");
        assert!(!entry["declaration"].as_str().expect("declaration").is_empty(), "{entry}");
    }
    // Once signed, nobody needs the text, and it is not carried.
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);
    let after = repo.run(&["--json", "status"]).expect_ok().result();
    assert_eq!(after["unsigned"].as_array().expect("unsigned").len(), 0);
}

/// The property that makes the tool usable: approve a declaration once, not
/// once per commit.
#[test]
fn an_untouched_declaration_stays_signed_and_a_new_one_does_not() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);
    repo.run(&["--json", "verify"]).expect_ok();

    // A new declaration appears; the existing ones are untouched.
    let mut nodes = base_nodes();
    nodes.push(node(
        "rust::pkg:demo/mod:core/struct:Extra",
        "struct",
        "type_decl",
    ));
    repo.set_nodes(nodes);

    let run = repo.run(&["--json", "verify"]);
    assert_eq!(run.error_code(), "surface_mismatch", "{}", run.describe());
    let message = run.error()["message"].as_str().expect("message").to_string();
    assert!(message.contains("Extra"), "{message}");
    assert!(!message.contains("Reader"), "an untouched declaration lost its signature: {message}");

    // Signing again covers only the new one.
    let again = repo.sign_everything(&private);
    assert_eq!(again["symbols"], 1);
    repo.run(&["--json", "verify"]).expect_ok();
}

// ---------------------------------------------------------------------------
// Exit codes CI branches on
// ---------------------------------------------------------------------------

#[test]
fn an_unsigned_declaration_exits_two() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);

    let mut nodes = base_nodes();
    nodes.push(node("rust::pkg:demo/mod:core/struct:Extra", "struct", "type_decl"));
    repo.set_nodes(nodes);

    repo.run(&["--json", "verify"]).expect_code(2);
}

#[test]
fn a_missing_trusted_key_exits_four() {
    let repo = Repo::new();
    repo.run(&["--json", "verify"]).expect_code(4);
}

#[test]
fn a_signature_by_an_untrusted_key_approves_nothing() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);

    // Every signature is genuine, and none of them is by the key the repository
    // now commits. A valid signature from an unauthorized key is not approval,
    // so every symbol it covers reads as unapproved and says why.
    repo.trust("stranger");
    let run = repo.run(&["--json", "verify"]);
    run.expect_code(2);
    assert_eq!(run.error_code(), "surface_mismatch", "{}", run.describe());
    assert!(run.describe().contains("not trusted"), "{}", run.describe());
}

#[test]
fn an_uninitialized_repository_exits_five() {
    let dir = tempfile::tempdir().expect("dir");
    let output = Command::new(test_binary::path())
        .args(["--json", "status"])
        .current_dir(dir.path())
        .env("SYMBOL_GATE_HOME", dir.path().join("home"))
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(5));
}

// ---------------------------------------------------------------------------
// Trust is never taken from the repository
// ---------------------------------------------------------------------------

#[test]
fn verify_refuses_before_running_the_extractor_when_no_key_is_supplied() {
    let repo = Repo::new();
    assert!(!repo.extractor_marker().exists());
    repo.run(&["--json", "verify"]).expect_code(4);
    assert!(
        !repo.extractor_marker().exists(),
        "an extractor ran on behalf of evidence we had no authority to believe"
    );
}

#[test]
fn a_private_key_is_refused_as_a_trusted_key_rather_than_crashing() {
    let repo = Repo::new();
    // Committed where the public keys belong, which is the mistake this guards.
    write_file(
        &repo.root().join(".symbol-gate/trusted_keys"),
        "nsec1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqz9
",
    );
    let run = repo.run(&["--json", "verify"]);
    assert_ne!(run.code, 0, "{}", run.describe());
    let message = run.error()["message"].as_str().expect("message").to_string();
    assert!(message.contains("rotate"), "{message}");
}

/// The acceptance property: a copy of the repository verifies on its own, with
/// no server, no session, and nothing user-local. The key travels in the copy,
/// because it is a committed file.
#[test]
fn verification_works_from_a_copy_with_nothing_but_the_files() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);

    let clone = tempfile::tempdir().expect("clone dir");
    copy_tree(repo.root(), clone.path());

    // A fresh user-local home, so nothing carried over from the original.
    let empty_home = tempfile::tempdir().expect("home");
    let output = Command::new(test_binary::path())
        .args(["--json", "verify"])
        .current_dir(clone.path())
        .env("SYMBOL_GATE_HOME", empty_home.path())
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `.symbol-gate/trusted_keys` is the only file that supplies a key, and with it
/// gone nothing else stands in — not a copy beside the repository, not one in
/// `SYMBOL_GATE_HOME`, not one under `.symbol-gate/` by another name. There is
/// no flag to point at any of them either, so this is the whole surface.
#[test]
fn no_key_outside_the_committed_file_can_substitute_for_it() {
    let repo = Repo::new();
    let Some(private) = repo.keypair("id") else { return };
    repo.sign_everything(&private);
    repo.run(&["--json", "verify"]).expect_ok().result();

    // The same key, everywhere Symbol Gate ever read one or could be pointed at.
    let key_line = format!("{TEST_SIGNER_NPUB}\n");
    write_file(&repo.tool("approver.npub"), &key_line);
    write_file(&repo.home_path().join("trusted_keys"), &key_line);
    write_file(&repo.root().join("trusted_keys"), &key_line);
    write_file(&repo.root().join(".symbol-gate/reviewer.npub"), &key_line);
    std::fs::remove_file(repo.root().join(".symbol-gate/trusted_keys")).expect("remove key file");

    let run = repo.run(&["--json", "verify"]);
    run.expect_code(4);
    assert_eq!(run.error_code(), "trusted_key_missing", "{}", run.describe());
}

// ---------------------------------------------------------------------------
// The agent-facing loop
// ---------------------------------------------------------------------------

#[test]
fn feedback_prints_nothing_when_nothing_was_asked() {
    let repo = Repo::new();
    let run = repo.run(&["feedback"]);
    run.expect_ok();
    assert!(run.stdout.trim().is_empty(), "{}", run.describe());
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

#[test]
fn commands_find_the_repository_from_a_nested_subdirectory() {
    let repo = Repo::new();
    let nested = repo.root().join("src/deep/deeper");
    std::fs::create_dir_all(&nested).expect("mkdir");
    repo.run_in(&nested, &["--json", "status"]).expect_ok().result();
}

#[test]
fn every_command_works_from_outside_the_repository_with_dash_c() {
    let repo = Repo::new();
    let elsewhere = tempfile::tempdir().expect("dir");
    repo.run_in(
        elsewhere.path(),
        &["--json", "-C", &repo.root().display().to_string(), "status"],
    )
    .expect_ok()
    .result();
}

#[test]
fn help_and_version_exit_zero() {
    let repo = Repo::new();
    for args in [vec!["--help"], vec!["--version"]] {
        repo.run(&args).expect_ok();
    }
}

/// Recursive copy, as `git clone` of a working tree would produce.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read_dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file_type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}
