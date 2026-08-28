//! Argument-surface tests.
//!
//! The grammar and the envelopes are included by path rather than through a
//! library target, so this suite exercises exactly the modules the binary uses
//! without giving the crate a second public API.

#![allow(dead_code)]

#[path = "../src/cli.rs"]
mod cli;

#[path = "../src/json.rs"]
mod json;

use clap::{CommandFactory, Parser};

use cli::{
    Cli, Command, SignerCommand,

};
use json::{FailureEnvelope, SuccessEnvelope};
use symbol_gate_core::{Error, ErrorCode, ErrorDetail};

/// Parse an argument vector as the CLI would.
fn parse(args: &[&str]) -> Cli {
    Cli::try_parse_from(std::iter::once("symbol-gate").chain(args.iter().copied()))
        .unwrap_or_else(|err| panic!("failed to parse {args:?}: {err}"))
}

/// The parsed command name, which is what the JSON envelope reports.
fn name(args: &[&str]) -> String {
    parse(args).command_name()
}

#[test]
fn the_grammar_is_internally_consistent() {
    Cli::command().debug_assert();
}

#[test]
fn every_command_parses_to_its_reported_name() {
    let expected = [
        (vec!["init"], "init"),
        (vec!["scan"], "scan"),
        (vec!["status"], "status"),
        (vec!["review"], "review"),
        (vec!["review", "list"], "review list"),
        (vec!["review", "sign"], "review sign"),
        (vec!["feedback"], "feedback"),
        (vec!["verify"], "verify"),
        (vec!["signer", "set", "--command", "sg-sign"], "signer set"),
        (vec!["serve"], "serve"),
    ];
    for (args, expected_name) in expected {
        assert_eq!(name(&args), expected_name, "{args:?}");
    }
}

#[test]
fn init_takes_repeatable_presets_and_roots() {
    let cli = parse(&[
        "init",
        "--root",
        "/repo",
        "--preset",
        "rust-analyzer-scip",
        "--preset",
        "scip-typescript",
        "--source-root",
        "crates",
        "--source-root",
        "packages",
        "--force",
    ]);
    let Command::Init(args) = cli.command else { panic!("expected init") };
    assert_eq!(args.root.unwrap().to_str().unwrap(), "/repo");
    assert_eq!(args.preset, vec!["rust-analyzer-scip", "scip-typescript"]);
    assert_eq!(args.source_root, vec!["crates", "packages"]);
    assert!(args.force);
}




#[test]
fn there_is_no_private_key_signing_flag_anywhere() {
    // Approval is signed with a Nostr key Symbol Gate never holds. A flag that
    // took a key path would be a standing invitation to put an nsec on a
    // command line, so neither command has one.
    for argv in [
        vec!["review", "sign", "--signer-key", "/keys/id_ed25519"],
        vec!["signer", "set", "--key", "/keys/id_ed25519"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("symbol-gate").chain(argv.iter().copied()))
                .is_err(),
            "accepted {argv:?}"
        );
    }
}


/// `verify` takes no arguments: the keys are the ones the repository commits,
/// and there is nothing to name. A flag that once did is now a usage error, so
/// an old script fails loudly rather than appearing to still choose a key.
#[test]
fn verify_takes_no_trust_argument_at_all() {
    let cli = parse(&["verify"]);
    assert!(matches!(cli.command, Command::Verify), "{:?}", cli.command);

    for argv in [
        vec!["verify", "--trusted-key", "k.pub"],
        vec!["verify", "--trusted-store"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("symbol-gate").chain(argv.iter().copied()))
                .is_err(),
            "accepted {argv:?}"
        );
    }
}






#[test]
fn signer_set_with_no_command_parses_and_is_refused_at_run_time() {
    // Parsing succeeds so the refusal can explain the two real signing paths
    // rather than printing a usage screen.
    let cli = parse(&["signer", "set"]);
    let Command::Signer(signer) = cli.command else { panic!("expected signer") };
    let SignerCommand::Set(args) = signer.command;
    assert!(args.command.is_empty());
}

#[test]
fn the_global_flags_parse_on_either_side_of_the_subcommand() {
    for args in [
        vec!["--json", "-C", "/repo", "status"],
        vec!["status", "--json", "-C", "/repo"],
        vec!["--directory", "/repo", "--json", "review", "list"],
        vec!["review", "list", "--json", "--directory", "/repo"],
    ] {
        let cli = parse(&args);
        assert!(cli.json, "{args:?}");
        assert_eq!(cli.directory.unwrap().to_str().unwrap(), "/repo", "{args:?}");
    }
}




#[test]
fn a_bare_review_parses_as_the_interactive_entry_point() {
    let cli = parse(&["review"]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    assert!(review.command.is_none());
}

#[test]
fn serve_takes_a_port_and_a_no_open_flag() {
    let cli = parse(&["serve"]);
    let Command::Serve(args) = cli.command else { panic!("expected serve") };
    assert!(args.port.is_none());
    assert!(!args.no_open);

    let cli = parse(&["serve", "--port", "4173", "--no-open"]);
    let Command::Serve(args) = cli.command else { panic!("expected serve") };
    assert_eq!(args.port, Some(4173));
    assert!(args.no_open);
}

#[test]
fn every_error_code_has_a_wire_string_and_a_documented_exit_code() {
    // Exhaustive rather than sampled: the exit code is a CI contract, so a code
    // added to the core must not reach the CLI with an unreviewed exit class.
    for code in ErrorCode::all() {
        let envelope = FailureEnvelope::new("verify", &Error::new(*code, "x"));
        let value = serde_json::to_value(&envelope).unwrap();
        assert_eq!(value["error"]["code"], code.as_str(), "{code:?}");
        assert!(
            (1..=5).contains(&envelope.exit_code()),
            "{code:?} exits {}",
            envelope.exit_code()
        );
        assert_ne!(envelope.exit_code(), 0, "{code:?} must not exit successfully");
    }

    // Exit 2 means exactly one thing now: a human must read and sign something.
    assert_eq!(
        FailureEnvelope::new("x", &Error::new(ErrorCode::SurfaceMismatch, "x")).exit_code(),
        2
    );
}

#[test]
fn the_success_envelope_carries_exactly_schema_version_command_and_result() {
    let envelope = SuccessEnvelope::new("review list", serde_json::json!({"items": []}));
    let value = serde_json::to_value(&envelope).unwrap();
    let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["command", "result", "schema_version"]);
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "review list");
    assert_eq!(value["result"], serde_json::json!({"items": []}));
}

#[test]
fn the_failure_envelope_carries_the_wire_code_and_the_ci_exit_code() {
    // One representative code per exit class, plus the one that gates CI.
    for (code, wire, exit) in [
        (ErrorCode::SurfaceMismatch, "surface_mismatch", 2),
        (ErrorCode::CoverageUncovered, "coverage_uncovered", 3),
        (ErrorCode::CoverageUnindexed, "coverage_unindexed", 3),
        (ErrorCode::SignerUntrusted, "signer_untrusted", 4),
        (ErrorCode::TrustedKeyMissing, "trusted_key_missing", 4),
        (ErrorCode::ApprovalEvidenceInvalid, "approval_evidence_invalid", 4),
        (ErrorCode::NotInitialized, "not_initialized", 5),
        (ErrorCode::AlreadyInitialized, "already_initialized", 5),
        (ErrorCode::PolicyChanged, "policy_changed", 5),
        (ErrorCode::InvalidArgument, "invalid_argument", 1),
        (ErrorCode::SignerFailed, "signer_failed", 1),
    ] {
        let error = Error::new(code, "something went wrong")
            .with_detail(ErrorDetail::Symbol("rust::struct:A".into()));
        let envelope = FailureEnvelope::new("verify", &error);
        assert_eq!(envelope.exit_code(), exit, "{code:?}");

        let value = serde_json::to_value(&envelope).unwrap();
        let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["command", "error", "schema_version"], "{code:?}");
        assert_eq!(value["error"]["code"], wire, "{code:?}");
        assert_eq!(value["error"]["message"], "something went wrong");
        assert_eq!(
            value["error"]["details"],
            serde_json::json!([{"symbol": "rust::struct:A"}])
        );
    }
}

#[test]
fn success_and_failure_envelopes_never_share_a_shape() {
    let success = serde_json::to_value(SuccessEnvelope::new("scan", serde_json::json!({}))).unwrap();
    let failure = serde_json::to_value(FailureEnvelope::new(
        "scan",
        &Error::new(ErrorCode::ExtractionFailed, "boom"),
    ))
    .unwrap();
    assert!(success.get("result").is_some() && success.get("error").is_none());
    assert!(failure.get("error").is_some() && failure.get("result").is_none());
}

/// Run the real binary with a private user-local state root.
fn symbol_gate(cwd: &std::path::Path, home: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_symbol-gate"))
        .args(args)
        .current_dir(cwd)
        .env("SYMBOL_GATE_HOME", home)
        .output()
        .expect("failed to run symbol-gate")
}

#[test]
fn init_creates_a_scaffold_and_reports_that_it_created_no_approval() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();

    let out = symbol_gate(&repo, &home, &["--json", "init"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // Under `--json`, stdout is exactly one JSON value and stderr stays quiet.
    assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
    let value: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stdout is not one JSON value");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["command"], "init");
    assert_eq!(value["result"]["created_approval"], false);
    assert_eq!(value["result"]["policy_path"], ".symbol-gate/policy.toml");
    assert!(value.get("error").is_none());

    assert!(repo.join(".symbol-gate/policy.toml").is_file());
    // Both directories exist and are committed, so an agent handed a note
    // path can write to it without first having to create anything.
    assert!(repo.join(".symbol-gate/notes").is_dir());
    assert!(repo.join(".symbol-gate/approved/events").is_dir());
    assert_eq!(
        std::fs::read_to_string(repo.join(".symbol-gate/.gitignore")).unwrap(),
        "work/\n"
    );
    // `init` scaffolds the store; it never puts an approval in it.
    assert_eq!(
        std::fs::read_dir(repo.join(".symbol-gate/approved/events")).unwrap().count(),
        0
    );
}

#[test]
fn re_initializing_reports_the_existing_identity_and_exits_five() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();

    let first = symbol_gate(&repo, &home, &["--json", "init"]);
    assert!(first.status.success());
    let created: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    let repository_id = created["result"]["repository_id"].as_str().unwrap().to_string();

    let second = symbol_gate(&repo, &home, &["--json", "init"]);
    assert_eq!(second.status.code(), Some(ErrorCode::AlreadyInitialized.exit_code()));
    let failure: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(failure["schema_version"], 1);
    assert_eq!(failure["command"], "init");
    assert_eq!(failure["error"]["code"], "already_initialized");
    assert!(failure.get("result").is_none());
    assert!(
        failure["error"]["message"].as_str().unwrap().contains(&repository_id),
        "{failure}"
    );

    // `--force` keeps the repository identity: a new one would orphan every
    // existing approval and the user-local session.
    let forced = symbol_gate(&repo, &home, &["--json", "init", "--force"]);
    assert!(forced.status.success(), "{}", String::from_utf8_lossy(&forced.stderr));
    let value: serde_json::Value = serde_json::from_slice(&forced.stdout).unwrap();
    assert_eq!(value["result"]["repository_id"], repository_id);
}

#[test]
fn a_usage_error_is_an_invalid_argument_envelope_not_a_help_screen() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");

    let out = symbol_gate(dir.path(), &home, &["--json", "review", "approve"]);
    assert_eq!(out.status.code(), Some(ErrorCode::InvalidArgument.exit_code()));
    let value: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("stdout is not one JSON value");
    assert_eq!(value["error"]["code"], "invalid_argument");
    assert_eq!(value["command"], "review approve");
}

#[test]
fn without_json_the_result_is_human_text_on_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();

    let out = symbol_gate(&repo, &home, &["init"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("initialized sg-"), "{stdout}");
    assert!(serde_json::from_str::<serde_json::Value>(&stdout).is_err(), "{stdout}");
    assert!(stdout.contains("no approval was created"), "{stdout}");
}

/// Every command `init` tells the user to run next must be a command that exists.
///
/// This line is the last thing printed by the first command anyone runs, and it
/// spent the removal of the review-session model naming `review start` and
/// `review sign --baseline` — a subcommand and a flag that were both deleted.
/// Nothing failed, because no test read the words. So this one does: it pulls
/// every backticked token out of `init`'s output and asks the grammar to parse
/// it. A hint that names a command the binary does not have is a broken hint,
/// and the person reading it is by definition new.
#[test]
fn init_only_suggests_commands_that_exist() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();

    let out = symbol_gate(&repo, &home, &["init"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();

    // Taken from the grammar, not written down, so a renamed command narrows or
    // widens what this test polices without anyone remembering to edit it.
    let ours: Vec<String> =
        Cli::command().get_subcommands().map(|c| c.get_name().to_string()).collect();

    let mut checked = 0;
    for token in stdout.split('`').skip(1).step_by(2) {
        let argv: Vec<&str> = token
            .split_whitespace()
            .skip_while(|word| *word == "symbol-gate")
            .collect();
        // `init` also suggests shell commands that are not ours — installing an
        // indexer, say. Those are not this test's business.
        let Some(first) = argv.first() else { continue };
        if !ours.iter().any(|name| name == first) {
            continue;
        }
        checked += 1;
        Cli::try_parse_from(std::iter::once("symbol-gate").chain(argv.iter().copied()))
            .unwrap_or_else(|err| {
                panic!("init suggests `{token}`, which the CLI does not accept: {err}")
            });
    }
    assert!(checked > 0, "init suggests no next command at all:\n{stdout}");
}

#[test]
fn the_directory_flag_relocates_the_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();

    let out = symbol_gate(
        dir.path(),
        &home,
        &["--json", "-C", repo.to_str().unwrap(), "init"],
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(repo.join(".symbol-gate/policy.toml").is_file());
    assert!(!dir.path().join(".symbol-gate").exists());
}
