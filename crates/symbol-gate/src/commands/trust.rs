//! `symbol-gate trust`.
//!
//! Operates on the user-local trust store only. Repository contents never name a
//! trusted key.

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
    /// The key's OpenSSH SHA-256 fingerprint.
    fingerprint: String,
    /// Where the key was loaded from.
    source: String,
}

/// What `trust add` changed.
#[derive(Debug, Serialize)]
struct TrustAddResult {
    /// Absolute path of the user-local trust store.
    trust_store: String,
    /// Fingerprints newly added by this invocation.
    added: Vec<String>,
    /// Fingerprints already present, which were left alone.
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

/// Add a public key to the user-local trust store.
fn add(ctx: &Ctx, user: &UserPaths, pubkey_path: &std::path::Path) -> Result<Outcome> {
    let text = std::fs::read_to_string(pubkey_path).map_err(|e| Error::io(pubkey_path, e))?;
    let incoming = parse_key_lines(&text, &pubkey_path.display().to_string())?;
    if incoming.is_empty() {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("no OpenSSH public key in {}", pubkey_path.display()),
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

/// Parse `authorized_keys`-style text into (line, fingerprint) pairs.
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
        let fingerprint = signing::fingerprint(line).map_err(|err| {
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
