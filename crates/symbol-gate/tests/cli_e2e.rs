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

/// The compiled binary under test.
const BIN: &str = env!("CARGO_BIN_EXE_symbol-gate");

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

    /// Run the binary with the repository as its working directory.
    fn run(&self, args: &[&str]) -> Run {
        self.run_in(self.root(), args)
    }

    fn run_in(&self, cwd: &Path, args: &[&str]) -> Run {
        let output = Command::new(BIN)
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

    /// The reproducible test signer and the public key that accepts it.
    ///
    /// Returns the signer command and a trusted-key file **outside** the
    /// repository, since a key inside it carries no authority. No external tool
    /// and no randomness, so these tests never skip.
    fn keypair(&self, name: &str) -> Option<(PathBuf, PathBuf)> {
        let signer = test_signer_binary();
        if !signer.is_file() {
            eprintln!("skipping: build the test-signer example first ({})", signer.display());
            return None;
        }
        // A name other than "id" gets a genuinely different key, so a test
        // asking for a stranger gets one rather than the same key twice.
        let npub = if name == "id" { TEST_SIGNER_NPUB } else { STRANGER_NPUB };
        let public = self.tool(&format!("{name}.npub"));
        std::fs::write(&public, format!("{npub}\n")).expect("write trusted key");
        Some((signer, public))
    }

    /// Approve every item in the current session, driven entirely by JSON.
    fn approve_everything(&self) {
        self.run(&["--json", "review", "start"]).expect_ok();
        let listed = self.run(&["--json", "review", "list"]).expect_ok().result();
        let items = listed["items"].as_array().expect("items array").clone();
        assert!(!items.is_empty(), "nothing to approve");
        for item in items {
            let id = item["id"].as_str().expect("an item id");
            self.run(&["--json", "review", "approve", id]).expect_ok();
        }
    }

    /// The full happy path up to and including a signed baseline.
    fn sign_baseline(&self, private: &Path) -> Value {
        self.approve_everything();
        self.run(&[
            "--json",
            "review",
            "sign",
            "--baseline",
            "--signer-command",
            &private.display().to_string(),
        ])
        .expect_ok()
        .result()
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
    let mut path = PathBuf::from(env!("CARGO_BIN_EXE_symbol-gate"));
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
    let Some((private, public)) = repo.keypair("id") else { return };
    let public = public.display().to_string();

    // Commands that succeed before any approval exists.
    for args in [
        vec!["--json", "scan"],
        vec!["--json", "status"],
        vec!["--json", "review", "start"],
        vec!["--json", "review", "list"],
        vec!["--json", "feedback", "list"],
        vec!["--json", "feedback", "export"],
        vec!["--json", "notes", "path", READER],
        vec!["--json", "notes", "show", READER],
        vec!["--json", "trust", "list"],
    ] {
        let run = repo.run(&args);
        run.expect_ok().result();
        assert!(run.stderr.is_empty(), "progress leaked under --json{}", run.describe());
    }

    repo.sign_baseline(&private);
    for args in [
        vec!["--json", "verify", "--trusted-key", &public],
        vec!["--json", "status"],
        vec!["--json", "trust", "add", &public],
        vec!["--json", "trust", "list"],
    ] {
        let run = repo.run(&args);
        run.expect_ok().result();
        assert!(run.stderr.is_empty(), "progress leaked under --json{}", run.describe());
    }
}

#[test]
fn a_failure_envelope_is_one_json_value_with_a_typed_error() {
    let repo = Repo::new();
    // No trusted key anywhere: a failure every build can reproduce.
    let run = repo.run(&["--json", "verify"]);
    let error = run.error();
    assert_eq!(error["code"], "trusted_key_missing");
    assert!(!error["message"].as_str().unwrap().is_empty());
    assert!(run.stderr.is_empty(), "human text leaked under --json{}", run.describe());
}

#[test]
fn human_output_goes_to_stdout_and_progress_goes_to_stderr_without_json() {
    let repo = Repo::new();
    let run = repo.run(&["scan"]);
    run.expect_ok();
    assert!(run.stdout.contains("surface "), "{}", run.describe());
    assert!(run.stderr.contains("running extractors"), "{}", run.describe());
    // Human mode is not JSON, and must not accidentally look like it.
    assert!(serde_json::from_str::<Value>(&run.stdout).is_err(), "{}", run.describe());
}

#[test]
fn a_human_failure_writes_nothing_to_stdout() {
    let repo = Repo::new();
    let run = repo.run(&["verify"]);
    run.expect_code(4);
    assert!(run.stdout.is_empty(), "{}", run.describe());
    assert!(run.stderr.contains("trusted_key_missing"), "{}", run.describe());
}

#[test]
fn a_usage_error_is_an_ordinary_failure_envelope_not_a_help_screen() {
    let repo = Repo::new();
    let run = repo.run(&["--json", "review", "approve"]);
    let error = run.error();
    assert_eq!(error["code"], "invalid_argument");
    run.expect_code(1);
    assert_eq!(run.envelope()["command"], "review approve");
}

// ---------------------------------------------------------------------------
// The happy path, through JSON only
// ---------------------------------------------------------------------------

#[test]
fn the_whole_review_loop_runs_from_json_output_alone() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };

    let scanned = repo.run(&["--json", "scan"]).expect_ok().result();
    assert_eq!(scanned["repository_id"], repo.repository_id.as_str());
    assert_eq!(scanned["symbols"], base_nodes().len());
    assert_eq!(scanned["files"], SOURCE_FILES.len());
    assert_eq!(scanned["resolved_versions"]["rust"], "scripted-native 1.0.0");
    let surface_digest = scanned["surface_digest"].as_str().unwrap().to_string();

    let started = repo.run(&["--json", "review", "start"]).expect_ok().result();
    assert_eq!(started["approval_kind"], "baseline");
    assert_eq!(started["current_surface_digest"], surface_digest.as_str());
    // One fewer item than nodes: the parameter is extracted, signed, and
    // navigable, but it is not separately approvable — it is folded into the
    // callable that declares it, where it is what makes that callable judgeable.
    assert_eq!(started["items"].as_array().unwrap().len(), base_nodes().len() - 1);
    let folded: Vec<&str> = started["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["members"].as_array())
        .flatten()
        .filter_map(|member| member["name"].as_str())
        .collect();
    assert_eq!(folded, vec!["input"], "the parameter must arrive on its callable, not vanish");
    assert_eq!(started["readiness"]["ready"], false);

    let listed = repo.run(&["--json", "review", "list"]).expect_ok().result();
    let items = listed["items"].as_array().unwrap().clone();
    for item in &items {
        // Everything an automation client needs is on the item itself.
        for field in ["id", "operation", "symbol_key", "digest", "note_path"] {
            assert!(item.get(field).is_some(), "item is missing `{field}`: {item}");
        }
        assert_eq!(item["decision"], "pending");
        assert_eq!(item["operation"], "added");
    }

    for item in &items {
        let id = item["id"].as_str().unwrap();
        let decided = repo.run(&["--json", "review", "approve", id]).expect_ok().result();
        assert_eq!(decided["item_id"], id);
        assert_eq!(decided["decision"], "approved");
        assert_eq!(decided["item_digest"], item["digest"]);
    }
    let ready = repo.run(&["--json", "review", "list"]).expect_ok().result();
    assert_eq!(ready["readiness"]["ready"], true);

    let signed = repo
        .run(&[
            "--json",
            "review",
            "sign",
            "--baseline",
            "--signer-command",
            &private.display().to_string(),
        ])
        .expect_ok()
        .result();
    assert_eq!(signed["surface_digest"], surface_digest.as_str());
    assert_eq!(signed["sequence"], 1);
    assert_eq!(signed["statement"]["approval_kind"], "baseline");
    // A key is named by its npub, which identifies a key and not a person.
    assert!(signed["signer_fingerprint"].as_str().unwrap().starts_with("npub1"));

    let verified = repo
        .run(&["--json", "verify", "--trusted-key", &public.display().to_string()])
        .expect_ok()
        .result();
    assert_eq!(verified["surface_digest"], surface_digest.as_str());
    assert_eq!(verified["sequence"], 1);
    assert_eq!(verified["repository_id"], repo.repository_id.as_str());
    // The namespace defense is the event kind plus the marker tag now.
    assert_eq!(verified["signature"]["namespace"], "kind 29999 / symbol-gate");
    assert_eq!(verified["covered_files"], SOURCE_FILES.len());
    // The proof note claims key possession and nothing about a person.
    let note = verified["proof_note"].as_str().unwrap();
    assert!(note.contains("not that any particular person"), "{note}");

    let status = repo.run(&["--json", "status"]).expect_ok().result();
    assert_eq!(status["approved"], true);
    assert_eq!(status["surface_digest"], surface_digest.as_str());
    assert_eq!(status["added"], 0);
    // `status` is honest that it checked no signature.
    assert!(
        status["note"].as_str().unwrap().contains("does not check a signature"),
        "{}",
        status["note"]
    );
}

// ---------------------------------------------------------------------------
// Exit codes
// ---------------------------------------------------------------------------

#[test]
fn an_unapproved_surface_change_exits_two() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    // Add a symbol nobody approved.
    let mut nodes = base_nodes();
    nodes.push(node("rust::pkg:demo/mod:core/trait:Sink", "trait", "contract_decl"));
    repo.set_nodes(nodes);

    let run = repo.run(&["--json", "verify", "--trusted-key", &public.display().to_string()]);
    assert_eq!(run.error_code(), "surface_mismatch");
    run.expect_code(2);
}

#[test]
fn an_uncovered_source_file_exits_three() {
    let repo = Repo::new();
    write_file(&repo.root().join("src/tool.py"), "def a(): pass\n");

    let run = repo.run(&["--json", "scan"]);
    assert_eq!(run.error_code(), "coverage_uncovered");
    run.expect_code(3);
    let details = run.error()["details"].as_array().unwrap().clone();
    assert!(
        details.iter().any(|d| d["file"] == "src/tool.py"),
        "{details:?}"
    );
}

#[test]
fn a_tampered_signature_exits_four() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    // Flip one hex character of the signature, leaving the event well-formed so
    // the failure is a signature check and not a parse error.
    let event_path = repo.root().join(".symbol-gate/approved/statement.event.json");
    let mut event: Value =
        serde_json::from_str(&std::fs::read_to_string(&event_path).unwrap()).unwrap();
    let sig = event["sig"].as_str().unwrap().to_string();
    let flipped = if sig.starts_with('a') { 'b' } else { 'a' };
    event["sig"] = Value::String(format!("{flipped}{}", &sig[1..]));
    std::fs::write(&event_path, serde_json::to_string(&event).unwrap()).unwrap();

    let run = repo.run(&["--json", "verify", "--trusted-key", &public.display().to_string()]);
    let code = run.error_code();
    assert!(
        code == "signature_invalid" || code == "signer_untrusted",
        "{}",
        run.describe()
    );
    run.expect_code(4);
}

#[test]
fn a_missing_trusted_key_exits_four() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    let run = repo.run(&["--json", "verify"]);
    assert_eq!(run.error_code(), "trusted_key_missing");
    run.expect_code(4);
}

#[test]
fn an_untrusted_signer_exits_four() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    let Some((_, stranger)) = repo.keypair("stranger") else { return };
    repo.sign_baseline(&private);

    let run = repo.run(&["--json", "verify", "--trusted-key", &stranger.display().to_string()]);
    assert_eq!(run.error_code(), "signer_untrusted");
    run.expect_code(4);
}

#[test]
fn a_changed_policy_exits_five() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    // A signed label is part of the policy digest.
    repo.write_policy(&PolicyOverrides {
        labels: vec![(READER.to_string(), vec!["public-api".to_string()])],
    });

    let run = repo.run(&["--json", "verify", "--trusted-key", &public.display().to_string()]);
    assert_eq!(run.error_code(), "policy_changed");
    run.expect_code(5);
}

#[test]
fn an_uninitialized_repository_exits_five() {
    let repo = Repo::new();
    let empty = tempfile::tempdir().unwrap();
    for args in [
        vec!["--json", "scan"],
        vec!["--json", "status"],
        vec!["--json", "review", "start"],
        vec!["--json", "verify"],
    ] {
        let run = repo.run_in(empty.path(), &args);
        assert_eq!(run.error_code(), "not_initialized", "{}", run.describe());
        run.expect_code(5);
    }
}

// ---------------------------------------------------------------------------
// Agent-facing surface
// ---------------------------------------------------------------------------

#[test]
fn feedback_list_carries_everything_an_agent_needs_to_act() {
    let repo = Repo::new();
    repo.run(&["--json", "review", "start"]).expect_ok();
    let listed = repo.run(&["--json", "review", "list"]).expect_ok().result();
    let target = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["symbol_key"] == READER)
        .expect("Reader is under review")
        .clone();
    let id = target["id"].as_str().unwrap();

    let decided = repo
        .run(&["--json", "review", "feedback", id, "Name", "the", "units."])
        .expect_ok()
        .result();
    assert_eq!(decided["decision"], "feedback_requested");
    assert_eq!(decided["readiness"]["ready"], false);
    assert_eq!(
        decided["readiness"]["feedback_requested"],
        serde_json::json!([id])
    );

    let records = repo.run(&["--json", "feedback", "list"]).expect_ok().result();
    let records = records["records"].as_array().unwrap().clone();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record["item_id"], id);
    assert_eq!(record["symbol_key"], READER);
    assert_eq!(record["message"], "Name the units.");
    assert_eq!(record["item_digest"], target["digest"]);
    assert_eq!(record["current"], true);
    assert_eq!(
        record["ancestors"],
        serde_json::json!([CORE, PKG]),
        "ancestors must be the real source hierarchy"
    );
    let note_path = record["note_path"].as_str().unwrap();
    assert!(note_path.starts_with(".symbol-gate/notes/"), "{note_path}");
    assert!(note_path.ends_with(".md"), "{note_path}");

    // Clearing returns the item to pending, never to approved.
    let cleared = repo
        .run(&["--json", "review", "clear-feedback", id])
        .expect_ok()
        .result();
    assert_eq!(cleared["decision"], "pending");
    let empty = repo.run(&["--json", "feedback", "list"]).expect_ok().result();
    assert_eq!(empty["records"].as_array().unwrap().len(), 0);
}

#[test]
fn feedback_export_writes_the_file_and_reports_its_path() {
    let repo = Repo::new();
    repo.run(&["--json", "review", "start"]).expect_ok();
    let listed = repo.run(&["--json", "review", "list"]).expect_ok().result();
    let id = listed["items"][0]["id"].as_str().unwrap().to_string();
    repo.run(&["--json", "review", "feedback", &id, "Explain", "this."])
        .expect_ok();

    let exported = repo.run(&["--json", "feedback", "export"]).expect_ok().result();
    assert_eq!(exported["path"], ".symbol-gate/feedback/current.json");
    assert_eq!(exported["record_count"], 1);
    assert!(exported["surface_digest"].as_str().unwrap().len() == 64);
    assert!(exported["note"].as_str().unwrap().contains("never approves anything"));

    let written = repo.root().join(".symbol-gate/feedback/current.json");
    let document: Value =
        serde_json::from_slice(&std::fs::read(&written).unwrap()).expect("export is JSON");
    assert_eq!(document["records"].as_array().unwrap().len(), 1);
    assert_eq!(document["repository_id"], repo.repository_id.as_str());
}

#[test]
fn notes_path_is_repository_relative_and_honest_about_unknown_symbols() {
    let repo = Repo::new();
    repo.run(&["--json", "review", "start"]).expect_ok();

    let known = repo.run(&["--json", "notes", "path", READER]).expect_ok().result();
    let path = known["path"].as_str().unwrap();
    assert!(path.starts_with(".symbol-gate/notes/"), "{path}");
    assert!(!Path::new(path).is_absolute(), "{path}");
    assert_eq!(known["known_symbol"], true);
    assert_eq!(known["symbol_key"], READER);
    assert!(known["known_symbol_evidence"].is_string());

    let unknown = repo
        .run(&["--json", "notes", "path", "rust::pkg:demo/struct:NotReal"])
        .expect_ok()
        .result();
    assert_eq!(unknown["known_symbol"], false);
    // A note still resolves to a path: notes are keyed by the string as given.
    assert!(unknown["path"].as_str().unwrap().starts_with(".symbol-gate/notes/"));
    assert_eq!(unknown["exists"], false);
}

#[test]
fn notes_edit_writes_a_body_and_refuses_a_stale_digest() {
    let repo = Repo::new();
    repo.run(&["--json", "review", "start"]).expect_ok();

    let body = repo.tool("body.md");
    write_file(&body, "Counts records, not bytes.\n");
    let written = repo
        .run(&["--json", "notes", "edit", READER, "--body-file", &body.display().to_string()])
        .expect_ok()
        .result();
    let digest = written["content_digest"].as_str().unwrap().to_string();
    assert_eq!(written["body_bytes"], "Counts records, not bytes.\n".len());

    let shown = repo.run(&["--json", "notes", "show", READER]).expect_ok().result();
    assert_eq!(shown["body"], "Counts records, not bytes.\n");
    assert_eq!(shown["content_digest"], digest.as_str());
    assert_eq!(shown["exists"], true);

    // A matching digest is accepted.
    write_file(&body, "Counts records. Units are records.\n");
    repo.run(&[
        "--json",
        "notes",
        "edit",
        READER,
        "--body-file",
        &body.display().to_string(),
        "--if-unchanged",
        &digest,
    ])
    .expect_ok();

    // The same digest is now stale, and the write is refused rather than
    // silently clobbering whatever the other writer put there.
    write_file(&body, "A third writer.\n");
    let run = repo.run(&[
        "--json",
        "notes",
        "edit",
        READER,
        "--body-file",
        &body.display().to_string(),
        "--if-unchanged",
        &digest,
    ]);
    assert_eq!(run.error_code(), "note_stale");
    run.expect_code(2);
    let still = repo.run(&["--json", "notes", "show", READER]).expect_ok().result();
    assert_eq!(still["body"], "Counts records. Units are records.\n");
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

#[test]
fn init_refuses_to_clobber_and_still_names_the_repository() {
    let repo = Repo::new();
    let run = repo.run(&["--json", "init"]);
    let error = run.error();
    assert_eq!(error["code"], "already_initialized");
    run.expect_code(5);
    // The identity is recoverable from the refusal itself: an operator must be
    // able to tell which repository they are standing in.
    let message = error["message"].as_str().unwrap();
    assert!(message.contains(&repo.repository_id), "{message}");
    let details = error["details"].as_array().unwrap();
    assert!(
        details.iter().any(|d| d["note"] == repo.repository_id.as_str()),
        "{details:?}"
    );

    // `--force` replaces the configuration and keeps the identity: a new id
    // would orphan every existing approval.
    let forced = repo.run(&["--json", "init", "--force"]).expect_ok().result();
    assert_eq!(forced["repository_id"], repo.repository_id.as_str());
    assert_eq!(forced["created_approval"], false);
}

#[test]
fn signing_a_fresh_repository_requires_an_explicit_baseline() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    repo.approve_everything();

    let run = repo.run(&[
        "--json",
        "review",
        "sign",
        "--signer-command",
        &private.display().to_string(),
    ]);
    assert_eq!(run.error_code(), "no_baseline");
    run.expect_code(4);
    assert!(!repo.root().join(".symbol-gate/approved/statement.sig").exists());
}

#[test]
fn a_second_baseline_is_refused() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    let run = repo.run(&[
        "--json",
        "review",
        "sign",
        "--baseline",
        "--signer-command",
        &private.display().to_string(),
    ]);
    assert_eq!(run.error_code(), "invalid_argument");
    run.expect_code(1);
    assert!(run.error()["message"].as_str().unwrap().contains("baseline"));
}

#[test]
fn signing_refuses_while_anything_is_undecided_and_names_the_blockers() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    let key = private.display().to_string();

    // Nothing decided at all.
    repo.run(&["--json", "review", "start"]).expect_ok();
    let listed = repo.run(&["--json", "review", "list"]).expect_ok().result();
    let items = listed["items"].as_array().unwrap().clone();
    let run = repo.run(&["--json", "review", "sign", "--baseline", "--signer-command", &key]);
    assert_eq!(run.error_code(), "not_ready_to_sign");
    run.expect_code(2);

    // Everything approved except one item carrying feedback: the message must
    // name the item, or an operator cannot find what is blocking them.
    let blocked = items[0]["id"].as_str().unwrap().to_string();
    for item in &items {
        repo.run(&["--json", "review", "approve", item["id"].as_str().unwrap()])
            .expect_ok();
    }
    repo.run(&["--json", "review", "feedback", &blocked, "Not", "yet."])
        .expect_ok();

    let run = repo.run(&["--json", "review", "sign", "--baseline", "--signer-command", &key]);
    assert_eq!(run.error_code(), "not_ready_to_sign");
    run.expect_code(2);
    let error = run.error();
    let rendered = format!("{} {}", error["message"], error["details"]);
    assert!(rendered.contains(&blocked), "the blocking item is not named: {rendered}");
    assert!(!repo.root().join(".symbol-gate/approved/statement.sig").exists());
}

#[test]
fn approving_a_symbol_with_no_source_summary_is_refused() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    // Baseline first: only the very first approval grandfathers a pre-existing
    // missing summary, so the refusal needs a signed surface to diff against.
    repo.sign_baseline(&private);

    let mut nodes = base_nodes();
    let mut undocumented = node("rust::pkg:demo/mod:core/struct:Writer", "struct", "type_decl");
    undocumented.as_object_mut().unwrap().remove("summary");
    nodes.push(undocumented);
    repo.set_nodes(nodes);

    repo.run(&["--json", "review", "start"]).expect_ok();
    let listed = repo.run(&["--json", "review", "list"]).expect_ok().result();
    let item = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["symbol_key"] == "rust::pkg:demo/mod:core/struct:Writer")
        .expect("the undocumented struct is an item")
        .clone();
    assert_eq!(item["completeness"]["state"], "missing_summary");

    let run = repo.run(&["--json", "review", "approve", item["id"].as_str().unwrap()]);
    assert_eq!(run.error_code(), "summary_missing");
    run.expect_code(2);
    assert!(run.error()["message"]
        .as_str()
        .unwrap()
        .contains("struct:Writer"));
}

// ---------------------------------------------------------------------------
// Trust boundary
// ---------------------------------------------------------------------------

#[test]
fn verify_refuses_before_running_the_extractor_when_no_key_is_supplied() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    // The extractor script touches this marker on every run.
    let marker = repo.extractor_marker();
    assert!(marker.exists(), "the harness marker should exist after signing");
    std::fs::remove_file(&marker).unwrap();

    let run = repo.run(&["--json", "verify"]);
    assert_eq!(run.error_code(), "trusted_key_missing");
    run.expect_code(4);
    assert!(
        !marker.exists(),
        "verify ran the extractor before deciding it had no authority to believe the result"
    );
}

#[test]
fn a_private_key_is_refused_as_a_trusted_key_rather_than_crashing() {
    let repo = Repo::new();
    let Some((private, _)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    let run = repo.run(&["--json", "verify", "--trusted-key", &private.display().to_string()]);
    assert_eq!(run.error_code(), "invalid_argument");
    run.expect_code(1);
    // Refused before the key material could be handed anywhere else.
    assert!(!run.stdout.contains("PRIVATE KEY"), "{}", run.describe());
}

#[test]
fn verification_is_offline_and_no_repository_file_can_substitute_the_trusted_key() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    let Some((_, attacker)) = repo.keypair("attacker") else { return };
    repo.sign_baseline(&private);

    let baseline = repo
        .run(&["--json", "verify", "--trusted-key", &public.display().to_string()])
        .expect_ok()
        .result();

    // Plant an attacker key everywhere a repository could plausibly name one.
    let attacker_key = std::fs::read_to_string(&attacker).unwrap();
    for planted in [
        ".symbol-gate/trusted_keys",
        ".symbol-gate/approved/trusted_keys",
        "trusted_keys",
        ".symbol-gate/signer.json",
    ] {
        write_file(&repo.root().join(planted), &attacker_key);
    }

    // With the real key, the outcome is byte-identical to before.
    let after = repo
        .run(&["--json", "verify", "--trusted-key", &public.display().to_string()])
        .expect_ok()
        .result();
    assert_eq!(after, baseline);

    // With no key on the command line, the planted files grant nothing.
    let run = repo.run(&["--json", "verify"]);
    assert_eq!(run.error_code(), "trusted_key_missing");
    run.expect_code(4);

    // The same evidence at a completely different filesystem path verifies
    // identically: nothing is bound to a location, a clock, or a network.
    let moved = tempfile::tempdir().unwrap();
    let destination = moved.path().join("elsewhere");
    let copied = Command::new("cp")
        .arg("-R")
        .arg(repo.root())
        .arg(&destination)
        .status()
        .expect("copy the repository");
    assert!(copied.success());

    let relocated = repo.run_in(
        &destination,
        &["--json", "verify", "--trusted-key", &public.display().to_string()],
    );
    let relocated = relocated.expect_ok().result();
    assert_eq!(relocated["surface_digest"], baseline["surface_digest"]);
    assert_eq!(relocated["signature"], baseline["signature"]);
    assert_eq!(relocated["sequence"], baseline["sequence"]);
}

#[test]
fn trust_list_reports_zero_keys_before_anything_is_trusted() {
    // Reporting what is trusted is how a user discovers that nothing is, so an
    // absent store lists as zero keys rather than failing. Only a command that
    // must *rely* on a trusted key refuses when none exists — see
    // `a_missing_trusted_key_exits_four`.
    let repo = Repo::new();
    let Some((_, public)) = repo.keypair("id") else { return };

    let empty = repo.run(&["--json", "trust", "list"]).expect_ok().result();
    assert_eq!(empty["keys"].as_array().unwrap().len(), 0);
    assert!(empty["trust_store"].as_str().unwrap().ends_with("trusted_keys"));

    let added = repo
        .run(&["--json", "trust", "add", &public.display().to_string()])
        .expect_ok()
        .result();
    assert_eq!(added["added"].as_array().unwrap().len(), 1);
    assert_eq!(added["already_trusted"].as_array().unwrap().len(), 0);

    let listed = repo.run(&["--json", "trust", "list"]).expect_ok().result();
    let keys = listed["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0]["fingerprint"].as_str().unwrap().starts_with("npub1"));

    // Adding the same key again is idempotent, not a duplicate row.
    let again = repo
        .run(&["--json", "trust", "add", &public.display().to_string()])
        .expect_ok()
        .result();
    assert_eq!(again["added"].as_array().unwrap().len(), 0);
    assert_eq!(again["already_trusted"].as_array().unwrap().len(), 1);
    let listed = repo.run(&["--json", "trust", "list"]).expect_ok().result();
    assert_eq!(listed["keys"].as_array().unwrap().len(), 1);
}

#[test]
fn the_user_trust_store_is_an_alternative_to_the_command_line() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    repo.sign_baseline(&private);

    repo.run(&["--json", "verify"]).expect_code(4);

    let added = repo
        .run(&["--json", "trust", "add", &public.display().to_string()])
        .expect_ok()
        .result();
    assert!(added.is_object(), "{added}");

    // A populated store is still not consulted implicitly. The store is shared
    // by every repository on this machine and an extractor runs unsandboxed as
    // the user, so reviewing one hostile repository could leave a key there that
    // a later verify of an unrelated repository would accept.
    repo.run(&["--json", "verify"]).expect_code(4);

    let verified = repo
        .run(&["--json", "verify", "--trusted-store"])
        .expect_ok()
        .result();
    assert_eq!(verified["sequence"], 1);
    // The outcome says where the authority came from.
    assert!(verified["signature"]["trusted_key_source"].is_string());
}

// ---------------------------------------------------------------------------
// Working directory, help, version
// ---------------------------------------------------------------------------

#[test]
fn every_command_works_from_outside_the_repository_with_dash_c() {
    let repo = Repo::new();
    let Some((private, public)) = repo.keypair("id") else { return };
    let outside = tempfile::tempdir().unwrap();
    let root = repo.root().display().to_string();

    // Signing from outside, entirely through -C.
    repo.run_in(outside.path(), &["--json", "-C", &root, "review", "start"])
        .expect_ok();
    let listed = repo
        .run_in(outside.path(), &["--json", "-C", &root, "review", "list"])
        .expect_ok()
        .result();
    for item in listed["items"].as_array().unwrap() {
        repo.run_in(
            outside.path(),
            &["--json", "-C", &root, "review", "approve", item["id"].as_str().unwrap()],
        )
        .expect_ok();
    }
    repo.run_in(
        outside.path(),
        &[
            "--json",
            "-C",
            &root,
            "review",
            "sign",
            "--baseline",
            "--signer-command",
            &private.display().to_string(),
        ],
    )
    .expect_ok();

    for args in [
        vec!["--json", "-C", &root, "scan"],
        vec!["--json", "-C", &root, "status"],
        vec!["--json", "-C", &root, "feedback", "list"],
        vec!["--json", "-C", &root, "notes", "path", READER],
    ] {
        repo.run_in(outside.path(), &args).expect_ok().result();
    }
    repo.run_in(
        outside.path(),
        &["--json", "-C", &root, "verify", "--trusted-key", &public.display().to_string()],
    )
    .expect_ok()
    .result();

    // Without -C, the same directory has no repository at all.
    let run = repo.run_in(outside.path(), &["--json", "scan"]);
    assert_eq!(run.error_code(), "not_initialized");
}

#[test]
fn commands_find_the_repository_from_a_nested_subdirectory() {
    let repo = Repo::new();
    let nested = repo.root().join("src/deep/deeper");
    std::fs::create_dir_all(&nested).unwrap();

    let scanned = repo.run_in(&nested, &["--json", "scan"]).expect_ok().result();
    assert_eq!(scanned["repository_id"], repo.repository_id.as_str());

    let status = repo.run_in(&nested, &["--json", "status"]).expect_ok().result();
    assert_eq!(status["repository_id"], repo.repository_id.as_str());

    // Paths stay repository-relative regardless of where the command was run.
    let note = repo
        .run_in(&nested, &["--json", "notes", "path", READER])
        .expect_ok()
        .result();
    assert!(note["path"].as_str().unwrap().starts_with(".symbol-gate/notes/"));
}

#[test]
fn help_and_version_exit_zero() {
    let repo = Repo::new();
    for args in [
        vec!["--help"],
        vec!["-h"],
        vec!["init", "--help"],
        vec!["scan", "--help"],
        vec!["status", "--help"],
        vec!["review", "--help"],
        vec!["review", "sign", "--help"],
        vec!["feedback", "--help"],
        vec!["notes", "--help"],
        vec!["notes", "edit", "--help"],
        vec!["verify", "--help"],
        vec!["trust", "--help"],
        vec!["signer", "--help"],
    ] {
        let run = repo.run(&args);
        run.expect_ok();
        assert!(!run.stdout.is_empty(), "{}", run.describe());
    }

    let version = repo.run(&["--version"]);
    version.expect_ok();
    assert!(
        version.stdout.contains(env!("CARGO_PKG_VERSION")),
        "{}",
        version.describe()
    );
}
