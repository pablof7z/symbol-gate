//! `symbol-gate trust`.
//!
//! Operates on the user-local trust store only. Repository contents never name a
//! trusted key.
//!
//! Keys are Nostr x-only public keys, written as `npub1...` or 64 lowercase hex.
//! Nothing here accepts a private key: an `nsec1...` is refused loudly, because
//! unlike a private key file it is a bearer secret that travels as text and
//! lands in shell history the moment it is mistyped.

use serde::Serialize;
use symbol_gate_core::signing::{self, TrustedKeys};
use symbol_gate_core::store::{self, UserPaths};
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::cli::TrustCommand;
use crate::commands::{plural, Ctx};
use crate::json::Outcome;

/// Dispatch one `trust` subcommand.
pub fn run(ctx: &Ctx, command: &TrustCommand) -> Result<Outcome> {
    let user = UserPaths::resolve()?;
    match command {
        TrustCommand::Add { pubkey_path } => add(ctx, &user, pubkey_path),
        TrustCommand::List => list(&user),
    }
}

/// One key in the user-local trust store.
#[derive(Debug, Serialize)]
struct TrustedKeyRow {
    /// The key's `npub`, which is the form a human recognizes.
    fingerprint: String,
    /// Where the key was loaded from.
    source: String,
}

/// What `trust add` changed.
#[derive(Debug, Serialize)]
struct TrustAddResult {
    /// Absolute path of the user-local trust store.
    trust_store: String,
    /// Keys newly added by this invocation, as `npub`s.
    added: Vec<String>,
    /// Keys already present, as `npub`s, which were left alone.
    already_trusted: Vec<String>,
}

/// What `trust list` found.
#[derive(Debug, Serialize)]
struct TrustListResult {
    /// Absolute path of the user-local trust store.
    trust_store: String,
    /// Every trusted key, in load order.
    keys: Vec<TrustedKeyRow>,
}

/// The refusal for a Nostr private key where a public key belongs.
///
/// Worth its own message rather than a parse failure: an `nsec` is a bearer
/// secret in plain text, so by the time it reaches this function it has already
/// been on a command line and is very likely in a shell history file. Telling
/// the user only that the key was rejected would leave a live secret exposed.
fn private_key_pasted(line: &str, source: &str, line_number: usize) -> Option<Error> {
    if !line.starts_with("nsec1") {
        return None;
    }
    Some(
        Error::new(
            ErrorCode::InvalidArgument,
            format!(
                "{source}:{line_number} is an nsec — a Nostr *private* key — where a public key \
                 (npub1... or 64 hex) belongs. Symbol Gate never stores or transmits a private \
                 key, and it was not stored here. Treat that key as compromised: it has been in \
                 a file you named on a command line, so it is probably in your shell history \
                 too. Rotate it, and give the new npub to whoever trusts your approvals."
            ),
        )
        .with_detail(ErrorDetail::File(source.to_string()))
        // The key itself is deliberately absent from every detail: this error is
        // rendered to a terminal and may be captured into a log.
        .with_detail(ErrorDetail::Note("the key itself is not repeated here".to_string())),
    )
}

/// Add a public key to the user-local trust store.
fn add(ctx: &Ctx, user: &UserPaths, pubkey_path: &std::path::Path) -> Result<Outcome> {
    let text = std::fs::read_to_string(pubkey_path).map_err(|e| Error::io(pubkey_path, e))?;
    let incoming = parse_key_lines(&text, &pubkey_path.display().to_string())?;
    if incoming.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("no Nostr public key in {}", pubkey_path.display()),
        )
        .with_detail(ErrorDetail::File(pubkey_path.display().to_string())));
    }

    let store_path = user.trust_store();
    let existing_text = match std::fs::read_to_string(&store_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(Error::io(&store_path, err)),
    };
    // A trust store that cannot be read exactly is not silently rewritten: it is
    // the only thing standing between a repository and self-approval.
    let existing = parse_key_lines(&existing_text, &store_path.display().to_string())?;

    let mut lines: Vec<String> = existing_text.lines().map(str::to_string).collect();
    let mut added = Vec::new();
    let mut already_trusted = Vec::new();
    for (line, fingerprint) in incoming {
        if existing.iter().any(|(_, known)| known == &fingerprint) {
            already_trusted.push(fingerprint);
            continue;
        }
        lines.push(line);
        added.push(fingerprint);
    }

    if !added.is_empty() {
        let mut out = lines.join("\n");
        out.push('\n');
        store::write_atomic(&store_path, out.as_bytes())?;
        ctx.progress(format!("updated {}", store_path.display()));
    }

    let lines = vec![
        format!(
            "{} added, {} already trusted",
            added.len(),
            already_trusted.len()
        ),
        format!("store {}", store_path.display()),
    ];
    Outcome::lines(
        &TrustAddResult {
            trust_store: store_path.display().to_string(),
            added,
            already_trusted,
        },
        lines,
    )
}

/// List the keys in the user-local trust store.
fn list(user: &UserPaths) -> Result<Outcome> {
    // An absent or empty store lists as zero keys. Only a command that must
    // *rely* on a trusted key fails when none exists; reporting what is trusted
    // is exactly how a user discovers that nothing is.
    let keys = match TrustedKeys::from_user_store(user) {
        Ok(keys) => keys,
        Err(err) if err.code == ErrorCode::TrustedKeyMissing => TrustedKeys::default(),
        Err(err) => return Err(err),
    };
    let rows: Vec<TrustedKeyRow> = keys
        .keys
        .iter()
        .map(|key| TrustedKeyRow {
            fingerprint: key.fingerprint.clone(),
            source: key.source.clone(),
        })
        .collect();

    let mut lines = vec![plural(rows.len(), "trusted key", "trusted keys")];
    for row in &rows {
        lines.push(format!("{}  {}", row.fingerprint, row.source));
    }
    Outcome::lines(
        &TrustListResult {
            trust_store: user.trust_store().display().to_string(),
            keys: rows,
        },
        lines,
    )
}

/// Parse a trusted-key file into (line, npub) pairs.
///
/// A line that is not a usable public key fails the whole read rather than being
/// skipped: a trust store nobody can fully parse must not be believed.
fn parse_key_lines(text: &str, source: &str) -> Result<Vec<(String, String)>> {
    let mut keys = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(secret) = private_key_pasted(line, source, index + 1) {
            return Err(secret);
        }
        let fingerprint = symbol_gate_core::nostr::PublicKey::parse(line)
            .map(|key| key.to_npub())
            .map_err(|err| {
            Error::new(
                err.code,
                format!("{source}:{}: {}", index + 1, err.message),
            )
            .with_detail(ErrorDetail::File(source.to_string()))
            })?;
        keys.push((line.to_string(), fingerprint));
    }
    Ok(keys)
}
