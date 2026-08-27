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
    Cli, Command, FeedbackCommand, LabelCommand, NotesCommand, ReviewCommand, SignerCommand,
    TrustCommand,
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
        (vec!["review", "start"], "review start"),
        (vec!["review", "list"], "review list"),
        (vec!["review", "approve", "item-0123456789abcdef"], "review approve"),
        (vec!["review", "unapprove", "item-0123456789abcdef"], "review unapprove"),
        (vec!["review", "feedback", "item-x", "say", "why"], "review feedback"),
        (vec!["review", "clear-feedback", "item-x"], "review clear-feedback"),
        (vec!["review", "sign"], "review sign"),
        (vec!["feedback", "list"], "feedback list"),
        (vec!["feedback", "export"], "feedback export"),
        (vec!["notes", "path", "rust::pkg:a/struct:B"], "notes path"),
        (vec!["notes", "show", "rust::pkg:a/struct:B"], "notes show"),
        (
            vec!["notes", "edit", "rust::pkg:a/struct:B", "--body-file", "body.md"],
            "notes edit",
        ),
        (vec!["verify", "--trusted-key", "key.pub"], "verify"),
        (
            vec!["notes", "migrate", "rust::struct:Old", "rust::struct:New"],
            "notes migrate",
        ),
        (vec!["trust", "add", "key.pub"], "trust add"),
        (vec!["trust", "list"], "trust list"),
        (vec!["signer", "set", "--command", "sg-sign"], "signer set"),
        (vec!["serve"], "serve"),
        (vec!["label", "set", "rust::struct:A", "public-api"], "label set"),
        (vec!["label", "clear", "rust::struct:A"], "label clear"),
        (vec!["label", "list"], "label list"),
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
fn review_feedback_takes_a_multi_word_message() {
    let cli = parse(&[
        "review",
        "feedback",
        "item-0123456789abcdef",
        "Name",
        "this",
        "after",
        "what",
        "it",
        "holds.",
    ]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    let Some(ReviewCommand::Feedback { item_id, message }) = review.command else {
        panic!("expected review feedback")
    };
    assert_eq!(item_id, "item-0123456789abcdef");
    assert_eq!(message.join(" "), "Name this after what it holds.");
}

#[test]
fn review_feedback_requires_a_message() {
    assert!(Cli::try_parse_from(["symbol-gate", "review", "feedback", "item-x"]).is_err());
}

#[test]
fn review_sign_takes_a_signer_command_and_a_baseline_flag() {
    let cli = parse(&["review", "sign", "--baseline"]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    let Some(ReviewCommand::Sign(args)) = review.command else { panic!("expected review sign") };
    assert!(args.baseline);
    assert!(args.signer_command.is_empty());

    // `--signer-command` consumes the rest of the line, flags included.
    let cli = parse(&["review", "sign", "--baseline", "--signer-command", "sg-sign", "--profile", "ci"]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    let Some(ReviewCommand::Sign(args)) = review.command else { panic!("expected review sign") };
    assert_eq!(args.signer_command, vec!["sg-sign", "--profile", "ci"]);
    assert!(args.baseline);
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

#[test]
fn verify_takes_the_full_ci_argument_set() {
    let cli = parse(&[
        "verify",
        "--trusted-key",
        "/etc/symbol-gate/ci.pub",
        "--min-sequence",
        "7",
        "--expect-surface",
        "abc123",
    ]);
    let Command::Verify(args) = cli.command else { panic!("expected verify") };
    assert_eq!(args.trusted_key.unwrap().to_str().unwrap(), "/etc/symbol-gate/ci.pub");
    assert_eq!(args.min_sequence, Some(7));
    assert_eq!(args.expect_surface.as_deref(), Some("abc123"));
}

#[test]
fn verify_names_its_trust_source_explicitly() {
    // Parsing allows neither flag; the refusal happens at run time so the
    // message can explain why the user store is not a fallback.
    let cli = parse(&["verify"]);
    let Command::Verify(args) = cli.command else { panic!("expected verify") };
    assert!(args.trusted_key.is_none());
    assert!(!args.trusted_store);

    let cli = parse(&["verify", "--trusted-store"]);
    let Command::Verify(args) = cli.command else { panic!("expected verify") };
    assert!(args.trusted_store);
    assert!(args.trusted_key.is_none());
}

#[test]
fn notes_migrate_takes_two_symbol_keys() {
    let cli = parse(&["notes", "migrate", "rust::struct:Old", "rust::struct:New"]);
    let Command::Notes(notes) = cli.command else { panic!("expected notes") };
    let NotesCommand::Migrate { from_symbol_key, to_symbol_key } = notes.command else {
        panic!("expected notes migrate")
    };
    assert_eq!(from_symbol_key.as_str(), "rust::struct:Old");
    assert_eq!(to_symbol_key.as_str(), "rust::struct:New");

    for argv in [
        vec!["notes", "migrate", "not-a-key", "rust::struct:New"],
        vec!["notes", "migrate", "rust::struct:Old", "not-a-key"],
        vec!["notes", "migrate", "rust::struct:Old"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("symbol-gate").chain(argv.iter().copied()))
                .is_err(),
            "accepted {argv:?}"
        );
    }
}

#[test]
fn review_sign_takes_a_policy_change_flag() {
    let cli = parse(&["review", "sign"]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    let Some(ReviewCommand::Sign(args)) = review.command else { panic!("expected sign") };
    assert!(!args.policy_change);

    let cli = parse(&["review", "sign", "--policy-change", "--baseline"]);
    let Command::Review(review) = cli.command else { panic!("expected review") };
    let Some(ReviewCommand::Sign(args)) = review.command else { panic!("expected sign") };
    assert!(args.policy_change);
    assert!(args.baseline);
}

#[test]
fn notes_commands_carry_a_parsed_symbol_key() {
    let cli = parse(&["notes", "path", "rust::pkg:a/struct:B"]);
    let Command::Notes(notes) = cli.command else { panic!("expected notes") };
    let NotesCommand::Path { symbol_key } = notes.command else { panic!("expected notes path") };
    assert_eq!(symbol_key.as_str(), "rust::pkg:a/struct:B");

    let cli = parse(&[
        "notes",
        "edit",
        "rust::pkg:a/struct:B",
        "--body-file",
        "note.md",
        "--if-unchanged",
        "deadbeef",
    ]);
    let Command::Notes(notes) = cli.command else { panic!("expected notes") };
    let NotesCommand::Edit { symbol_key, body_file, if_unchanged } = notes.command else {
        panic!("expected notes edit")
    };
    assert_eq!(symbol_key.as_str(), "rust::pkg:a/struct:B");
    assert_eq!(body_file.to_str().unwrap(), "note.md");
    assert_eq!(if_unchanged.as_deref(), Some("deadbeef"));

    // Without the flag the write is unconditional.
    let cli = parse(&["notes", "edit", "rust::pkg:a/struct:B", "--body-file", "note.md"]);
    let Command::Notes(notes) = cli.command else { panic!("expected notes") };
    let NotesCommand::Edit { if_unchanged, .. } = notes.command else {
        panic!("expected notes edit")
    };
    assert!(if_unchanged.is_none());
}

#[test]
fn a_malformed_symbol_key_is_a_usage_error() {
    for bad in ["not-a-key", "::orphan", "rust:pkg:a"] {
        assert!(
            Cli::try_parse_from(["symbol-gate", "notes", "path", bad]).is_err(),
            "accepted `{bad}`"
        );
    }
}

#[test]
fn feedback_and_trust_and_signer_subcommands_parse() {
    let cli = parse(&["feedback", "export"]);
    let Command::Feedback(feedback) = cli.command else { panic!("expected feedback") };
    assert!(matches!(feedback.command, FeedbackCommand::Export));

    let cli = parse(&["trust", "add", "/keys/ci.pub"]);
    let Command::Trust(trust) = cli.command else { panic!("expected trust") };
    let TrustCommand::Add { pubkey_path } = trust.command else { panic!("expected trust add") };
    assert_eq!(pubkey_path.to_str().unwrap(), "/keys/ci.pub");

    let cli = parse(&["signer", "set", "--command", "sg-sign", "--profile", "ci"]);
    let Command::Signer(signer) = cli.command else { panic!("expected signer") };
    let SignerCommand::Set(args) = signer.command;
    assert_eq!(args.command, vec!["sg-sign", "--profile", "ci"]);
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
fn label_set_takes_repeated_values_and_clear_takes_none() {
    let cli = parse(&["label", "set", "rust::pkg:a/struct:B", "public-api", "security-sensitive"]);
    let Command::Label(label) = cli.command else { panic!("expected label") };
    let LabelCommand::Set { symbol_key, value } = label.command else {
        panic!("expected label set")
    };
    assert_eq!(symbol_key.as_str(), "rust::pkg:a/struct:B");
    assert_eq!(value, vec!["public-api", "security-sensitive"]);

    // `set` with no values is the documented equivalent of `clear`.
    let cli = parse(&["label", "set", "rust::pkg:a/struct:B"]);
    let Command::Label(label) = cli.command else { panic!("expected label") };
    let LabelCommand::Set { value, .. } = label.command else { panic!("expected label set") };
    assert!(value.is_empty());

    let cli = parse(&["label", "clear", "rust::pkg:a/struct:B"]);
    let Command::Label(label) = cli.command else { panic!("expected label") };
    assert!(matches!(label.command, LabelCommand::Clear { .. }));
}

#[test]
fn label_list_filters_by_exact_symbol() {
    let cli = parse(&["label", "list"]);
    let Command::Label(label) = cli.command else { panic!("expected label") };
    let LabelCommand::List { symbol } = label.command else { panic!("expected label list") };
    assert!(symbol.is_none());

    let cli = parse(&["label", "list", "--symbol", "rust::pkg:a/struct:B"]);
    let Command::Label(label) = cli.command else { panic!("expected label") };
    let LabelCommand::List { symbol } = label.command else { panic!("expected label list") };
    assert_eq!(symbol.unwrap().as_str(), "rust::pkg:a/struct:B");
}

#[test]
fn label_commands_refuse_a_malformed_symbol_key() {
    for argv in [
        vec!["label", "set", "not-a-key", "public-api"],
        vec!["label", "clear", "not-a-key"],
        vec!["label", "list", "--symbol", "not-a-key"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("symbol-gate").chain(argv.iter().copied()))
                .is_err(),
            "accepted {argv:?}"
        );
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

    // The two codes added after the CLI was written share the "not ready" class.
    for code in [ErrorCode::SessionStale, ErrorCode::NoteStale] {
        assert_eq!(FailureEnvelope::new("x", &Error::new(code, "x")).exit_code(), 2);
    }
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
    // One representative code per exit class, plus the two that gate CI.
    for (code, wire, exit) in [
        (ErrorCode::SurfaceMismatch, "surface_mismatch", 2),
        (ErrorCode::NotReadyToSign, "not_ready_to_sign", 2),
        (ErrorCode::CoverageUncovered, "coverage_uncovered", 3),
        (ErrorCode::SignerUntrusted, "signer_untrusted", 4),
        (ErrorCode::TrustedKeyMissing, "trusted_key_missing", 4),
        (ErrorCode::NoBaseline, "no_baseline", 4),
        (ErrorCode::NotInitialized, "not_initialized", 5),
        (ErrorCode::AlreadyInitialized, "already_initialized", 5),
        (ErrorCode::SessionStale, "session_stale", 2),
        (ErrorCode::NoteStale, "note_stale", 2),
        (ErrorCode::InvalidArgument, "invalid_argument", 1),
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
    assert!(repo.join(".symbol-gate/notes").is_dir());
    assert!(repo.join(".symbol-gate/feedback").is_dir());
    assert_eq!(
        std::fs::read_to_string(repo.join(".symbol-gate/.gitignore")).unwrap(),
        "work/\n"
    );
    // `init` never produces approval evidence, whatever it found.
    assert!(!repo.join(".symbol-gate/approved").exists());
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
