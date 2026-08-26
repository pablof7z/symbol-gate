//! Symbol Gate command-line interface.
//!
//! `main` parses, dispatches, renders, and exits. Every command's machine-
//! readable result travels through the envelopes in [`json`], and every failure
//! exits with [`ErrorCode::exit_code`], which CI depends on.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

mod cli;
mod commands;
mod json;

use clap::Parser;
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::{Cli, Command};
use crate::commands::Ctx;
use crate::json::{render_detail, FailureEnvelope, Outcome, SuccessEnvelope};

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(err) => std::process::exit(usage_exit(&err, &argv)),
    };

    let command = cli.command_name();
    let ctx = Ctx::new(cli.json);
    let code = match run(&ctx, &cli) {
        Ok(outcome) => emit_success(&command, outcome, cli.json),
        Err(error) => emit_failure(&command, &error, cli.json),
    };
    std::process::exit(code);
}

/// Apply the global flags and dispatch one command.
fn run(ctx: &Ctx, cli: &Cli) -> Result<Outcome> {
    if let Some(directory) = &cli.directory {
        std::env::set_current_dir(directory).map_err(|e| Error::io(directory, e))?;
    }
    match &cli.command {
        Command::Init(args) => commands::init::run(ctx, args),
        Command::Scan => commands::scan::run(ctx),
        Command::Status => commands::status::run(ctx),
        Command::Review(args) => match &args.command {
            Some(command) => commands::review::run(ctx, command),
            // A bare `review` is the interactive entry point, not a usage error.
            None => commands::serve::serve(ctx, None, true),
        },
        Command::Feedback(args) => commands::feedback::run(ctx, &args.command),
        Command::Notes(args) => commands::notes::run(ctx, &args.command),
        Command::Verify(args) => commands::verify::run(ctx, args),
        Command::Trust(args) => commands::trust::run(ctx, &args.command),
        Command::Signer(args) => commands::signer::run(ctx, &args.command),
        Command::Label(args) => commands::label::run(ctx, &args.command),
        Command::Serve(args) => commands::serve::run(ctx, args),
    }
}

/// Print a successful result and return the process exit code.
fn emit_success(command: &str, outcome: Outcome, json: bool) -> i32 {
    if !json {
        if !outcome.human.is_empty() {
            println!("{}", outcome.human);
        }
        return 0;
    }
    match serde_json::to_string(&SuccessEnvelope::new(command, outcome.result)) {
        Ok(text) => {
            println!("{text}");
            0
        }
        // Unreachable in practice: every result is built from a serializable
        // value. Failing loudly beats printing a truncated envelope.
        Err(err) => emit_failure(
            command,
            &Error::new(ErrorCode::Malformed, format!("cannot render result as JSON: {err}")),
            true,
        ),
    }
}

/// Print a failure and return the process exit code.
fn emit_failure(command: &str, error: &Error, json: bool) -> i32 {
    let envelope = FailureEnvelope::new(command, error);
    let code = envelope.exit_code();
    if json {
        match serde_json::to_string(&envelope) {
            Ok(text) => println!("{text}"),
            Err(err) => eprintln!("error: cannot render the failure envelope: {err}"),
        }
    } else {
        eprintln!("error [{}]: {}", error.code.as_str(), error.message);
        for detail in &error.details {
            eprintln!("  {}", render_detail(detail));
        }
    }
    code
}

/// Render a `clap` parse failure and return the process exit code.
///
/// Usage errors are ordinary `invalid_argument` failures so that a `--json`
/// caller never has to parse a help screen, and so no argument mistake can be
/// confused with the exit codes that carry meaning in CI.
fn usage_exit(err: &clap::Error, argv: &[String]) -> i32 {
    use clap::error::ErrorKind;

    if matches!(err.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
        let _ = err.print();
        return 0;
    }

    let json = argv.iter().any(|arg| arg == "--json");
    if !json {
        let _ = err.print();
        return ErrorCode::InvalidArgument.exit_code();
    }
    let error = Error::new(ErrorCode::InvalidArgument, err.to_string().trim().to_string());
    emit_failure(&guess_command(argv), &error, true)
}

/// The command name to report when parsing failed before one was resolved.
///
/// Leading global flags are stepped over, then at most two command words are
/// taken. Anything after the first flag that follows a command word is an
/// argument, not a name.
fn guess_command(argv: &[String]) -> String {
    let mut words: Vec<&str> = Vec::new();
    let mut remaining = argv.iter().skip(1);
    while let Some(arg) = remaining.next() {
        if arg.starts_with('-') {
            if !words.is_empty() {
                break;
            }
            if arg == "-C" || arg == "--directory" {
                remaining.next();
            }
            continue;
        }
        words.push(arg);
        if words.len() == 2 {
            break;
        }
    }
    if words.is_empty() {
        "symbol-gate".to_string()
    } else {
        words.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_name_is_guessed_from_the_leading_words() {
        let argv = |args: &[&str]| -> Vec<String> {
            std::iter::once("symbol-gate")
                .chain(args.iter().copied())
                .map(str::to_string)
                .collect()
        };
        assert_eq!(guess_command(&argv(&[])), "symbol-gate");
        assert_eq!(guess_command(&argv(&["--json"])), "symbol-gate");
        assert_eq!(guess_command(&argv(&["review", "approve", "item-x"])), "review approve");
        assert_eq!(guess_command(&argv(&["--json", "review", "approve"])), "review approve");
        assert_eq!(guess_command(&argv(&["verify", "--trusted-key", "k.pub"])), "verify");
        assert_eq!(guess_command(&argv(&["--json", "-C", "/repo", "init"])), "init");
        assert_eq!(guess_command(&argv(&["--directory=/repo", "scan"])), "scan");
        assert_eq!(guess_command(&argv(&["notes", "path", "rust::x"])), "notes path");
    }
}
