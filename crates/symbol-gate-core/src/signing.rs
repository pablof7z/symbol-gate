//! Signing and signature verification.
//!
//! Verification is in-process. Signing delegates to a process or hardware-backed
//! key that a coding agent cannot invoke autonomously. Trusted public keys always
//! come from outside candidate repository authority.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use crate::nostr::{Event, PublicKey, UnsignedEvent};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::store::{write_atomic, UserPaths};

/// How Symbol Gate obtains a signed approval event.
///
/// There is no "sign with this private key" variant. Symbol Gate never reads,
/// stores, or transmits a Nostr secret key: signing is NIP-07 in the review web
/// application, or an external command that owns the key itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignerConfig {
    /// A caller-supplied command conforming to the external-signer contract.
    ///
    /// The command receives the unsigned NIP-01 event as JSON on stdin, with
    /// `SYMBOL_GATE_SIGNER_CONTRACT` in its environment, and writes the signed
    /// event to stdout. That covers a NIP-46 bunker, a hardware signer, or a CI
    /// signer holding an `nsec` — none of which Symbol Gate itself can read.
    Command {
        /// Argv of the signer command.
        argv: Vec<String>,
        /// Seconds before the signer is killed and signing fails.
        #[serde(default = "default_signer_timeout")]
        timeout_secs: u64,
    },
}

fn default_signer_timeout() -> u64 {
    DEFAULT_SIGNER_TIMEOUT_SECS
}

/// Seconds an external signer may take before it is killed and signing fails.
///
/// Generous on purpose: a hardware-backed key may wait on a physical touch.
pub const DEFAULT_SIGNER_TIMEOUT_SECS: u64 = 300;

/// Version of the external-signer contract this build implements.
pub const SIGNER_CONTRACT_VERSION: u32 = 1;

/// A source of signed approval events.
pub trait Signer {
    /// Sign an unsigned approval event, returning the signed event.
    ///
    /// The implementation must not alter `content`, `tags`, `kind`, or
    /// `created_at`: the signature binds the event id, which is computed from
    /// all of them, so a single re-serialization invalidates it.
    fn sign(&self, unsigned: &UnsignedEvent) -> Result<Event>;

    /// Informational identity of the signing key, for `signer_hint`.
    fn hint(&self) -> Option<String>;
}

/// Build a signer from configuration.
pub fn signer_for(config: &SignerConfig) -> Result<Box<dyn Signer>> {
    match config {
        SignerConfig::Command { argv, timeout_secs } => {
            Ok(Box::new(CommandSigner::new(argv, *timeout_secs)?))
        }
    }
}

struct CommandSigner {
    argv: Vec<String>,
    timeout_secs: u64,
}

impl CommandSigner {
    fn new(argv: &[String], timeout_secs: u64) -> Result<Self> {
        if argv.is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "external signer argv is empty",
            ));
        }
        Ok(Self { argv: argv.to_vec(), timeout_secs })
    }
}

impl Signer for CommandSigner {
    fn sign(&self, unsigned: &UnsignedEvent) -> Result<Event> {
        let request = serde_json::to_vec(unsigned)?;
        let env = [(
            "SYMBOL_GATE_SIGNER_CONTRACT".to_string(),
            SIGNER_CONTRACT_VERSION.to_string(),
        )];
        let run = run_with_stdin(&self.argv, &request, &env, self.timeout_secs)?;
        require_signer_success(&self.argv, &run)?;

        let event = Event::parse(&run.stdout).map_err(|e| {
            Error::new(
                ErrorCode::SignerFailed,
                format!("signer did not return a Nostr event: {}", e.message),
            )
        })?;
        check_own_output(&event, unsigned)?;
        Ok(event)
    }

    fn hint(&self) -> Option<String> {
        self.argv.first().cloned()
    }
}

/// Reject a signer run that did not exit cleanly.
fn require_signer_success(argv: &[String], run: &CommandRun) -> Result<()> {
    let program = argv.first().map(String::as_str).unwrap_or("signer");
    if run.timed_out {
        return Err(Error::new(
            ErrorCode::SignerFailed,
            format!(
                "signer `{program}` was killed for exceeding its timeout{}",
                stderr_suffix(&run.stderr)
            ),
        ));
    }
    match run.status {
        Some(0) => Ok(()),
        Some(code) => Err(Error::new(
            ErrorCode::SignerFailed,
            format!("signer `{program}` exited {code}{}", stderr_suffix(&run.stderr)),
        )),
        None => Err(Error::new(
            ErrorCode::SignerFailed,
            format!(
                "signer `{program}` was terminated by a signal{}",
                stderr_suffix(&run.stderr)
            ),
        )),
    }
}

/// Render captured stderr for an error message, or nothing when it is empty.
fn stderr_suffix(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(": {trimmed}")
    }
}

/// Check that a signer's own output is a usable approval event.
///
/// A signer runs outside this process and may be handed different bytes than it
/// reports signing, or may reshape the event before signing it. Verifying the
/// result before storing it means a stored event that fails verification is
/// always a tampering finding, never a signing accident.
fn check_own_output(event: &Event, unsigned: &UnsignedEvent) -> Result<()> {
    if event.content != unsigned.content
        || event.kind != unsigned.kind
        || event.tags != unsigned.tags
        || event.created_at != unsigned.created_at
    {
        return Err(Error::new(
            ErrorCode::SignerFailed,
            "signer returned an event that differs from the one it was given; the signature \
             would not cover the approval that was requested",
        ));
    }
    event.check_self_consistent().map_err(|e| {
        Error::new(
            ErrorCode::SignerFailed,
            format!("signer returned an event that does not verify: {}", e.message),
        )
    })?;
    Ok(())
}

/// Captured result of a signer process.
///
/// The same capture the extractor boundary uses: one implementation of pipe
/// draining, deadline enforcement, and bounded capture serves both, so a fix to
/// either cannot land in one copy and miss the other.
type CommandRun = crate::process::CommandOutput;

/// Run a command with bytes on stdin, capturing output under a timeout.
///
/// Signers are fed the statement on stdin and extractors are run with stdin
/// closed, and the two fail with different codes; both differences are arguments
/// to the shared runner rather than a second implementation of it.
fn run_with_stdin(
    argv: &[String],
    stdin_bytes: &[u8],
    env: &[(String, String)],
    timeout_secs: u64,
) -> Result<CommandRun> {
    crate::process::run(&crate::process::Invocation {
        argv,
        cwd: None,
        env,
        stdin: Some(stdin_bytes),
        timeout_secs,
        failure_code: ErrorCode::SignerFailed,
        role: "signer",
        spawn_hint: None,
    })
}

/// A public key Symbol Gate will accept approvals from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    /// The Nostr public key.
    pub key: PublicKey,
    /// The key's `npub` spelling, which is what a human recognizes.
    pub fingerprint: String,
    /// Where the key was loaded from, for honest reporting.
    pub source: String,
}

/// Where a trusted key set came from, and therefore what authority it carries.
///
/// Provenance is part of the trust decision, not decoration on it. Two
/// byte-identical key sets can differ in whether they may authorize anything:
/// one an operator named on this invocation is authority, and one Symbol Gate
/// found on its own in a directory the repository under review can write is not.
/// Keeping the origin attached to the keys is what lets [`crate::verify::verify`]
/// tell them apart no matter which loader produced them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TrustSource {
    /// Built directly by a caller that vouches for the keys itself.
    ///
    /// Carries no path, so `verify` has nothing to resolve and does not try: an
    /// embedder constructing this is asserting the provenance on its own behalf,
    /// and this is the one way to hand `verify` keys it will not question. Every
    /// loader in this module records a real path instead, so a set with this
    /// provenance did not come from one of them. `TrustedKeys::default()` also
    /// carries it and is empty, which `verify` refuses on emptiness first.
    #[default]
    Caller,
    /// A file the operator named on this invocation.
    Named {
        /// The file the keys were read from.
        path: PathBuf,
    },
    /// The user-local trust store, consulted because nothing else was named.
    ///
    /// Not authority. Every extractor Symbol Gate has ever run for this user
    /// could have written this file; see [`TrustedKeys::from_user_store`].
    UnnamedUserStore {
        /// The trust store the keys were read from.
        path: PathBuf,
    },
}

impl TrustSource {
    /// The file the keys were read from, when they were read from one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            TrustSource::Caller => None,
            TrustSource::Named { path } | TrustSource::UnnamedUserStore { path } => Some(path),
        }
    }

    /// A short phrase naming where this trust source came from.
    pub fn describe(&self) -> String {
        match self {
            TrustSource::Caller => "keys supplied directly by the caller".to_string(),
            TrustSource::Named { path } => path.display().to_string(),
            TrustSource::UnnamedUserStore { path } => {
                format!("the user trust store at {}", path.display())
            }
        }
    }

    /// Whether the operator named this source on this invocation.
    pub fn is_named(&self) -> bool {
        !matches!(self, TrustSource::UnnamedUserStore { .. })
    }
}

/// The set of externally supplied keys approval may come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedKeys {
    /// Accepted keys, in load order.
    pub keys: Vec<TrustedKey>,
    /// Where the set came from, and therefore what authority it carries.
    pub source: TrustSource,
}

impl TrustedKeys {
    /// Load keys from an explicit path, which may be a single key or an
    /// `authorized_keys`-style list.
    ///
    /// Blank lines and `#` comments are skipped; any other unparseable line is a
    /// failure rather than a silent omission, because a trust file one line
    /// shorter than its author believes is a security hole.
    ///
    /// The operator named this path, so the result is [`TrustSource::Named`].
    /// Naming a path is not the same as the path being outside the repository
    /// under review — `verify` still checks that, because `--trusted-key
    /// .symbol-gate/reviewer.pub` is a mistake anyone can make.
    pub fn from_path(path: &Path) -> Result<TrustedKeys> {
        let bytes = crate::store::read_file(path)?;
        parse_trusted_keys(&bytes, path, TrustSource::Named { path: path.to_path_buf() })
    }

    /// Load keys from the user-local trust store, *without* the operator naming it.
    ///
    /// The result is [`TrustSource::UnnamedUserStore`], which
    /// [`crate::verify::verify`] refuses. Use
    /// [`TrustedKeys::from_named_user_store`] when the operator asked for this
    /// store by name.
    ///
    /// # This store is not outside the attacker's reach
    ///
    /// The store lives under `SYMBOL_GATE_HOME` or the platform data directory,
    /// so no repository *file* names it — but that is a weaker property than it
    /// looks. `SYMBOL_GATE_HOME` is an environment variable, and whoever
    /// configures the CI job that runs Symbol Gate sets it. And running `scan`,
    /// `status`, `review start`, or `review sign` on a repository executes that
    /// repository's configured extractor commands as the invoking user, with no
    /// sandbox — so any repository that has ever been scanned could have appended
    /// its own key to this file. The compromise then outlives that repository:
    /// every later verification of every *other* repository would accept it.
    ///
    /// A check whose trust root can be written by the code it is checking is not
    /// a check. That is why this loader marks its result unnamed and `verify`
    /// declines it.
    ///
    /// A missing store is [`ErrorCode::TrustedKeyMissing`], never an empty set:
    /// verifying against no keys would succeed at checking nothing.
    pub fn from_user_store(user: &crate::store::UserPaths) -> Result<TrustedKeys> {
        Self::read_user_store(user, |path| TrustSource::UnnamedUserStore { path })
    }

    /// Load keys from the user-local trust store because the operator asked for it.
    ///
    /// Identical parsing to [`TrustedKeys::from_user_store`], but the result is
    /// [`TrustSource::Named`] and `verify` will accept it. Everything that doc
    /// comment says about who can write this file is still true — the operator
    /// has simply been given the chance to say they accept it, which is the whole
    /// difference between a default and a decision.
    pub fn from_named_user_store(user: &crate::store::UserPaths) -> Result<TrustedKeys> {
        Self::read_user_store(user, |path| TrustSource::Named { path })
    }

    /// Read and parse the user-local trust store under a caller-chosen provenance.
    fn read_user_store(
        user: &crate::store::UserPaths,
        source: impl FnOnce(PathBuf) -> TrustSource,
    ) -> Result<TrustedKeys> {
        let path = user.trust_store();
        match std::fs::read(&path) {
            Ok(bytes) => parse_trusted_keys(&bytes, &path, source(path.clone())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::new(
                ErrorCode::TrustedKeyMissing,
                format!(
                    "no user-local trust store at {}; add an approver's public key there or pass \
                     --trusted-key",
                    path.display()
                ),
            )
            .with_detail(ErrorDetail::File(path.display().to_string()))),
            Err(e) => Err(Error::io(&path, e)),
        }
    }

    /// Refuse a trust source the operator did not name.
    ///
    /// See [`TrustedKeys::from_user_store`] for why an unnamed user store is not
    /// authority.
    pub fn ensure_named(&self) -> Result<()> {
        let TrustSource::UnnamedUserStore { path } = &self.source else {
            return Ok(());
        };
        Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            format!(
                "no trusted key was named for this verification. The user-local trust store at \
                 {} is not consulted by default: running any Symbol Gate command on a repository \
                 executes that repository's configured extractors as you, so a repository you \
                 have scanned could have added a key to it. Pass `--trusted-key <path>` to name \
                 the key you mean.",
                path.display()
            ),
        )
        .with_detail(ErrorDetail::File(path.display().to_string())))
    }

    /// Refuse a trust source that resolves inside the repository under review.
    ///
    /// A repository that can supply the key its own approval is checked against
    /// is not audited: an agent with write access would generate a keypair, drop
    /// the public half in the tree, sign whatever surface it liked, and every
    /// check would pass. It does not matter whether the repository *names* the
    /// key — pointing at a directory the repository controls is the same
    /// circularity one level up, which is exactly what a relocated
    /// `SYMBOL_GATE_HOME` does.
    ///
    /// Both sides are canonicalized before comparison. A textual check would walk
    /// straight past a symlink from outside the repository to a file inside it,
    /// and would also disagree with itself when the repository root is reached
    /// through a symlink (`/var` against `/private/var` on macOS). A path that
    /// cannot be resolved is an error, never a pass: "I could not tell" and "it
    /// is outside" are different answers and only one of them is safe.
    pub fn ensure_outside_repository(&self, repository_root: &Path) -> Result<()> {
        let Some(path) = self.source.path() else {
            return Ok(());
        };
        let resolved = resolve_for_containment(path)?;
        let root = resolve_for_containment(repository_root)?;
        if !resolved.starts_with(&root) {
            return Ok(());
        }
        Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            format!(
                "the trusted key source {} resolves to {}, inside the repository under review at \
                 {}. A key inside the repository under review carries no authority, because the \
                 repository controls it: it could generate its own keypair, put the public half \
                 there, and approve itself. Name a key outside the repository with \
                 `--trusted-key <path>`.",
                path.display(),
                resolved.display(),
                root.display()
            ),
        )
        .with_detail(ErrorDetail::File(path.display().to_string()))
        .with_detail(ErrorDetail::Note(format!("resolved to {}", resolved.display()))))
    }

    /// Whether any key is present.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// Resolve a path for a containment decision, failing rather than guessing.
///
/// Symlinks and `..` must be gone before the comparison, so this is a real
/// `canonicalize` and not a lexical cleanup. A path that does not exist, or that
/// cannot be resolved for any other reason, produces
/// [`ErrorCode::TrustedKeyMissing`] — never a silent "assume it is outside".
fn resolve_for_containment(path: &Path) -> Result<PathBuf> {
    path.canonicalize().map_err(|e| {
        Error::new(
            ErrorCode::TrustedKeyMissing,
            format!(
                "cannot resolve {} to decide whether it lies inside the repository under review: \
                 {e}",
                path.display()
            ),
        )
        .with_detail(ErrorDetail::File(path.display().to_string()))
        .with_source(e)
    })
}

/// Parse a trusted-key document: one Nostr public key per line.
///
/// Accepts `npub1...` or 64 lowercase hex, with `#` comments and blank lines.
fn parse_trusted_keys(bytes: &[u8], path: &Path, source: TrustSource) -> Result<TrustedKeys> {
    let display = path.display().to_string();
    let text = std::str::from_utf8(bytes).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("{display} is not valid UTF-8 and cannot be a trusted key file: {e}"),
        )
        .with_detail(ErrorDetail::File(display.clone()))
        .with_source(e)
    })?;

    let mut keys = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let where_ = format!("{display}:{}", index + 1);
        // A secret key here is a caller mistake with an expensive failure mode,
        // so the message says to rotate rather than only to correct the file.
        let key = PublicKey::parse(line).map_err(|e| {
            Error::new(ErrorCode::InvalidArgument, format!("{where_}: {}", e.message))
                .with_detail(ErrorDetail::File(display.clone()))
        })?;
        keys.push(TrustedKey { key, fingerprint: key.to_npub(), source: where_ });
    }

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            format!("{display} contains no usable Nostr public keys"),
        )
        .with_detail(ErrorDetail::File(display)));
    }
    Ok(TrustedKeys { keys, source })
}

/// The outcome of checking an approval event's signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureCheck {
    /// The signing key's `npub`.
    ///
    /// An identifier for a key, not a claim about a person: a valid signature
    /// proves possession of the secret key, nothing more.
    pub fingerprint: String,
    /// The event kind and marker the signature was made under.
    pub namespace: String,
    /// Where the trusted key came from.
    pub trusted_key_source: String,
}

#[cfg(test)]
impl TrustedKeys {
    /// A named, outside-the-repository trust set over the given verifying keys.
    ///
    /// Test-only. Production trust always comes from a file an operator named,
    /// and there is deliberately no way to build one in process.
    pub fn for_test(keys: &[&k256::schnorr::VerifyingKey]) -> TrustedKeys {
        TrustedKeys {
            keys: keys
                .iter()
                .map(|key| {
                    let key = crate::nostr::PublicKey::from_bytes(&key.to_bytes())
                        .expect("a verifying key is a valid public key");
                    TrustedKey {
                        fingerprint: key.to_npub(),
                        key,
                        source: "test".to_string(),
                    }
                })
                .collect(),
            source: TrustSource::Named {
                path: std::path::PathBuf::from("/nonexistent/test-keys"),
            },
        }
    }
}

/// Verify an approval event against externally trusted keys.
///
/// Enforces the Symbol Gate event kind, recomputes the event id rather than
/// trusting the stored one, and accepts only keys in `trusted`. A
/// cryptographically valid event from an untrusted key fails as untrusted, not
/// as invalid.
pub fn verify_event(event: &Event, trusted: &TrustedKeys) -> Result<SignatureCheck> {
    if trusted.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "no trusted public key was supplied; verification against an empty trusted set \
             would check nothing",
        ));
    }

    // Structure, id, and signature first, so a broken event never reports as an
    // untrusted signer and an untrusted signer never reports as a broken event.
    let signer = event.check_self_consistent()?;

    match trusted.keys.iter().find(|candidate| candidate.key == signer) {
        Some(trusted_key) => Ok(SignatureCheck {
            fingerprint: signer.to_npub(),
            namespace: format!("kind {}", crate::nostr::APPROVAL_KIND),
            trusted_key_source: trusted_key.source.clone(),
        }),
        None => Err(Error::new(
            ErrorCode::SignerUntrusted,
            format!(
                "the approval event is validly signed by {}, but that key is not in the trusted \
                 set from {}. A valid signature from an unauthorized key is not approval.",
                signer.to_npub(),
                trusted.source.describe()
            ),
        )
        .with_detail(ErrorDetail::Note(signer.to_npub()))),
    }
}

/// Read the persisted signer configuration from user-local state.
///
/// Absence is `Ok(None)`; a file that exists but cannot be understood is an
/// error, because silently falling back to "no signer configured" would hide a
/// hardware-key configuration the user believes is in force.
///
/// # This file is not trustworthy input
///
/// `signer.json` sits beside the trust store described on
/// [`TrustedKeys::from_user_store`], and everything said there about who can
/// write it applies here too: any extractor Symbol Gate has run for this user
/// could have replaced it, and a [`SignerConfig::Command`] read from it names an
/// argv that `review sign` will then execute.
///
/// That cannot forge an approval. [`Signer::sign`] verifies its own output
/// before returning it — the signature must be over the exact bytes the signer
/// was handed, under the `symbol-gate-v1` namespace — and
/// [`verify_detached`] afterwards requires a key in the operator's trusted set.
/// A substituted signer therefore fails closed, as `SignerFailed` at signing
/// time or `SignerUntrusted` at verification time.
///
/// What it does buy an attacker is *timing*. The substituted command runs at the
/// one moment the reviewer is deliberately authorizing a signature, when an
/// agent-held or hardware key is unlocked and a touch is expected — so a touch
/// the reviewer intends for a symbol surface can be spent on something else
/// entirely. A caller that cares should name its signer on the command line
/// rather than inheriting one from this file.
pub fn load_signer_config(user: &crate::store::UserPaths) -> Result<Option<SignerConfig>> {
    let path = user.signer_config();
    match std::fs::read(&path) {
        Ok(bytes) => {
            let config: SignerConfig = serde_json::from_slice(&bytes).map_err(|e| {
                Error::new(
                    ErrorCode::Malformed,
                    format!("{}: malformed signer configuration: {e}", path.display()),
                )
                .with_detail(ErrorDetail::File(path.display().to_string()))
                .with_source(e)
            })?;
            Ok(Some(config))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(&path, e)),
    }
}

/// Persist signer configuration to user-local state.
pub fn save_signer_config(user: &UserPaths, config: &SignerConfig) -> Result<()> {
    let bytes = crate::canonical::to_canonical_bytes(config)?;
    write_atomic(&user.signer_config(), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::{Event, UnsignedEvent};
    use k256::schnorr::SigningKey;

    /// A deterministic key: reproducible, and entirely public by construction.
    fn key(seed: u8) -> SigningKey {
        let mut bytes = [seed; 32];
        bytes[0] = 0x01;
        SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    fn npub_of(k: &SigningKey) -> String {
        PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap().to_npub()
    }

    fn sign_with(k: &SigningKey, unsigned: &UnsignedEvent) -> Event {
        let pubkey = hex::encode(k.verifying_key().to_bytes());
        let id = unsigned.id_for(&pubkey);
        let sig = k.sign_raw(&hex::decode(&id).unwrap(), &[0u8; 32]).unwrap();
        Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags.clone(),
            content: unsigned.content.clone(),
            sig: hex::encode(sig.to_bytes()),
        }
    }

    fn approval(k: &SigningKey) -> Event {
        sign_with(k, &UnsignedEvent::approval("sg-1", "{\"a\":1}", 1))
    }

    fn trusted_from(k: &SigningKey, source: &str) -> TrustedKeys {
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        TrustedKeys {
            keys: vec![TrustedKey {
                key: public,
                fingerprint: public.to_npub(),
                source: source.to_string(),
            }],
            source: TrustSource::Named { path: PathBuf::from(source) },
        }
    }

    fn write_keys(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn a_trusted_signer_verifies() {
        let k = key(3);
        let check = verify_event(&approval(&k), &trusted_from(&k, "t")).unwrap();
        assert_eq!(check.fingerprint, npub_of(&k));
    }

    #[test]
    fn a_valid_signature_from_an_untrusted_key_is_untrusted_not_invalid() {
        // The distinction matters: reporting this as a malformed signature would
        // send an operator hunting corruption instead of an unauthorized signer.
        let signer = key(5);
        let other = key(9);
        let err = verify_event(&approval(&signer), &trusted_from(&other, "t")).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerUntrusted);
        assert!(err.message.contains(&npub_of(&signer)), "{}", err.message);
    }

    #[test]
    fn an_empty_trusted_set_checks_nothing_and_says_so() {
        let err = verify_event(&approval(&key(7)), &TrustedKeys::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    }

    #[test]
    fn a_tampered_event_is_invalid_before_the_trust_check() {
        let k = key(11);
        let mut event = approval(&k);
        event.content = "{\"a\":2}".into();
        let err = verify_event(&event, &trusted_from(&k, "t")).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
    }

    #[test]
    fn a_key_file_accepts_npub_and_hex_and_skips_comments() {
        let dir = tempfile::tempdir().unwrap();
        let k = key(13);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let body = format!("# a comment\n\n{}\n{}\n", public.to_npub(), public.to_hex());
        let path = write_keys(dir.path(), "keys", &body);
        let keys = TrustedKeys::from_path(&path).unwrap();
        assert_eq!(keys.keys.len(), 2);
        assert!(keys.keys.iter().all(|entry| entry.key == public));
    }

    #[test]
    fn a_secret_key_in_a_trust_file_is_refused_with_advice_to_rotate() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_keys(dir.path(), "keys", "nsec1qqqqqqqqqqqqqqqqqqqqqq\n");
        let err = TrustedKeys::from_path(&path).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("rotate"), "{}", err.message);
    }

    #[test]
    fn an_empty_key_file_is_missing_keys_not_an_empty_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_keys(dir.path(), "keys", "# nothing here\n");
        assert_eq!(TrustedKeys::from_path(&path).unwrap_err().code, ErrorCode::TrustedKeyMissing);
    }

    #[test]
    fn a_trust_source_inside_the_repository_carries_no_authority() {
        let repo = tempfile::tempdir().unwrap();
        let k = key(17);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let path = write_keys(repo.path(), "keys", &format!("{}\n", public.to_npub()));
        let keys = TrustedKeys::from_path(&path).unwrap();
        let err = keys.ensure_outside_repository(repo.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("no authority"), "{}", err.message);
    }

    #[test]
    fn a_trust_source_outside_the_repository_is_accepted() {
        let repo = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let k = key(19);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let path = write_keys(elsewhere.path(), "keys", &format!("{}\n", public.to_npub()));
        let keys = TrustedKeys::from_path(&path).unwrap();
        assert!(keys.ensure_outside_repository(repo.path()).is_ok());
    }

    #[test]
    fn a_signer_that_reshapes_the_event_is_refused() {
        // The stored signature must cover the approval that was requested, so a
        // signer returning a different event is a signing failure, not evidence.
        let k = key(23);
        let unsigned = UnsignedEvent::approval("sg-1", "{\"a\":1}", 1);
        let mut altered = unsigned.clone();
        altered.content = "{\"a\":999}".into();
        let event = sign_with(&k, &altered);
        let err = check_own_output(&event, &unsigned).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
    }

    #[test]
    fn a_signer_returning_a_faithful_event_is_accepted() {
        let k = key(29);
        let unsigned = UnsignedEvent::approval("sg-1", "{\"a\":1}", 1);
        assert!(check_own_output(&sign_with(&k, &unsigned), &unsigned).is_ok());
    }

    #[test]
    fn signer_config_round_trips_through_user_state() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().to_path_buf() };
        let config = SignerConfig::Command { argv: vec!["s".into()], timeout_secs: 30 };
        save_signer_config(&user, &config).unwrap();
        assert_eq!(load_signer_config(&user).unwrap(), Some(config));
    }

    #[test]
    fn an_absent_signer_config_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().to_path_buf() };
        assert_eq!(load_signer_config(&user).unwrap(), None);
    }
}
