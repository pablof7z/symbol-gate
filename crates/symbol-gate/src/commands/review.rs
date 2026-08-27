//! `symbol-gate review`.
//!
//! Two subcommands, because there are only two things to do without a browser:
//! see what has no signature yet, and sign it.
//!
//! There is no `approve`, no `unapprove`, and no session to start. Signing *is*
//! approval, and what is approved is derived from the events in the repository
//! rather than recorded in a decision somewhere.

use serde::Serialize;
use symbol_gate_core::signing::{self, Signer, SignerConfig, DEFAULT_SIGNER_TIMEOUT_SECS};
use symbol_gate_core::store::UserPaths;
use symbol_gate_core::workspace::{SignOutcome, SymbolDeclaration};
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::{ReviewCommand, SignArgs};
use crate::commands::{plural, workspace, Ctx};
use crate::json::Outcome;

/// Dispatch one `review` subcommand.
pub fn run(ctx: &Ctx, command: &ReviewCommand) -> Result<Outcome> {
    match command {
        ReviewCommand::List => list(ctx),
        ReviewCommand::Sign(args) => sign(ctx, args),
    }
}

/// The declarations that have no stored signature, and what they say.
#[derive(Debug, Serialize)]
struct PendingResult {
    /// Whether the extraction policy itself is signed.
    policy_signed: bool,
    /// Every declaration no stored event covers.
    unsigned: Vec<SymbolDeclaration>,
    /// How many declarations some stored event covers.
    signed: usize,
    /// What a listing does and does not establish.
    note: &'static str,
}

/// The honest limit of what a listing establishes.
const EVIDENCE_NOTE: &str = "this lists declarations no stored event covers; it checks no \
signature and consults no key. Run `symbol-gate verify --trusted-key <path>` for an answer that \
means something.";

/// Show every declaration that has no signature yet, with its text.
fn list(ctx: &Ctx) -> Result<Outcome> {
    let workspace = workspace()?;
    ctx.progress("running extractors");
    let scan = workspace.scan()?;
    let store = workspace.approvals()?;
    let policy_document = workspace.policy_document()?;

    let mut unsigned: Vec<SymbolDeclaration> = Vec::new();
    let mut signed = 0usize;
    for entry in workspace.declarations(&scan) {
        let covered = store
            .for_symbol(&entry.symbol)
            .iter()
            .any(|stored| stored.event.content == entry.declaration);
        if covered {
            signed += 1;
        } else {
            unsigned.push(entry);
        }
    }
    unsigned.sort_by(|a, b| a.symbol.cmp(&b.symbol));

    let policy_signed =
        store.policy().iter().any(|stored| stored.event.content == policy_document);

    let mut lines = vec![format!(
        "{} without a signature, {signed} with one",
        plural(unsigned.len(), "declaration", "declarations")
    )];
    if !policy_signed {
        lines.push("the extraction policy is not signed".to_string());
    }
    for entry in &unsigned {
        lines.push(String::new());
        lines.push(entry.symbol.clone());
        for line in entry.declaration.lines() {
            lines.push(format!("    {line}"));
        }
    }
    lines.push(String::new());
    lines.push(EVIDENCE_NOTE.to_string());

    Outcome::lines(
        &PendingResult { policy_signed, unsigned, signed, note: EVIDENCE_NOTE },
        lines,
    )
}

/// Sign every declaration that has no signature yet.
///
/// Signs only what is not already covered, so running it twice is not running
/// it twice. There is no baseline and nothing to grandfather: a repository
/// where nothing is signed is just a repository where every declaration is
/// waiting for its first signature.
fn sign(ctx: &Ctx, args: &SignArgs) -> Result<Outcome> {
    let workspace = workspace()?;
    let signer = resolve_signer(args, workspace.user())?;
    ctx.progress("rescanning before signing");
    let outcome: SignOutcome = workspace.sign(signer.as_ref())?;

    let mut lines = vec![format!(
        "signed {}",
        plural(outcome.symbols, "declaration", "declarations")
    )];
    if outcome.policy {
        lines.push("signed the extraction policy".to_string());
    }
    if let Some(fingerprint) = &outcome.signer_fingerprint {
        lines.push(format!("key {fingerprint}"));
    }
    if outcome.symbols == 0 && !outcome.policy {
        lines.push("nothing needed signing".to_string());
    }

    Outcome::lines(&outcome, lines)
}

/// Build the signer this invocation should use.
fn resolve_signer(args: &SignArgs, user: &UserPaths) -> Result<Box<dyn Signer>> {
    signing::signer_for(&signer_config(args, user)?)
}

/// Choose the signer configuration for one `review sign`.
///
/// Command line first, then user-local configuration. Nothing in the repository
/// may choose how an approval is signed, and no form of this reads a private
/// key: the key stays with the signer, which is a browser extension on the
/// primary path and an external command on the headless one.
fn signer_config(args: &SignArgs, user: &UserPaths) -> Result<SignerConfig> {
    if !args.signer_command.is_empty() {
        return Ok(SignerConfig::Command {
            argv: args.signer_command.clone(),
            timeout_secs: DEFAULT_SIGNER_TIMEOUT_SECS,
        });
    }
    signing::load_signer_config(user)?.ok_or_else(|| {
        Error::new(
            ErrorCode::InvalidArgument,
            "no signer is configured, and there is no command-line signing path without one: \
             approval is signed with a Nostr key that Symbol Gate never holds. Run `symbol-gate \
             serve` and sign with a NIP-07 browser extension, or configure a headless signer \
             with `symbol-gate signer set --command <argv>...` and re-run.",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signer_command_becomes_an_argv_with_the_default_timeout() {
        let args = SignArgs {
            signer_command: vec!["sg-sign".into(), "--profile".into(), "ci".into()],
        };
        let user = UserPaths { root: "/nonexistent-symbol-gate-home".into() };
        let SignerConfig::Command { argv, timeout_secs } = signer_config(&args, &user).unwrap();
        assert_eq!(argv, vec!["sg-sign", "--profile", "ci"]);
        assert_eq!(timeout_secs, DEFAULT_SIGNER_TIMEOUT_SECS);
    }

    #[test]
    fn no_signer_anywhere_points_at_the_two_real_signing_paths() {
        let args = SignArgs { signer_command: Vec::new() };
        // A user root that does not exist stands in for "nothing configured".
        let user = UserPaths { root: "/nonexistent-symbol-gate-home".into() };
        let err = signer_config(&args, &user).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("serve"), "{}", err.message);
        assert!(err.message.contains("signer set"), "{}", err.message);
        // The refusal must not imply a key path would work; there is none.
        assert!(!err.message.contains("--signer-key"), "{}", err.message);
    }
}
