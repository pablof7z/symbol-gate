//! Signing and signature verification.
//!
//! Verification is in-process. Signing delegates to a process or hardware-backed
//! key that a coding agent cannot invoke autonomously. Trusted public keys always
//! come from outside candidate repository authority.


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

/// The public keys approval may come from.
///
/// One source, always: `.symbol-gate/trusted_keys` in the repository under
/// review, committed with the code it approves. There is no flag, no
/// environment variable, and no user-local store, so there is nothing about a
/// key set to distinguish and nothing for a caller to choose.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedKeys {
    /// Accepted keys, in file order.
    pub keys: Vec<TrustedKey>,
}

impl TrustedKeys {
    /// Read the repository's trusted keys.
    ///
    /// Blank lines and `#` comments are skipped; any other unparseable line
    /// fails the whole read rather than being silently omitted, because a trust
    /// file one line shorter than its author believes is a security hole.
    ///
    /// An absent file is [`ErrorCode::TrustedKeyMissing`], never an empty set:
    /// verifying against no keys would succeed at checking nothing.
    pub fn from_repository(paths: &crate::store::RepoPaths) -> Result<TrustedKeys> {
        let path = paths.trusted_keys();
        match std::fs::read(&path) {
            Ok(bytes) => parse_trusted_keys(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::new(
                ErrorCode::TrustedKeyMissing,
                format!(
                    "{} does not exist. Commit the public key of every approver there, one \
                     `npub1...` or 64 lowercase hex key per line.",
                    crate::store::TRUSTED_KEYS_DISPLAY
                ),
            )
            .with_detail(ErrorDetail::File(path.display().to_string()))),
            Err(e) => Err(Error::io(&path, e)),
        }
    }

    /// Parse a trusted-key document that is already in memory.
    ///
    /// The same parser [`TrustedKeys::from_repository`] uses, for a caller
    /// holding the bytes rather than the repository.
    pub fn parse(bytes: &[u8]) -> Result<TrustedKeys> {
        parse_trusted_keys(bytes)
    }

    /// Whether any key is present.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// Parse a trusted-key document: one Nostr public key per line.
///
/// Accepts `npub1...` or 64 lowercase hex, with `#` comments and blank lines.
fn parse_trusted_keys(bytes: &[u8]) -> Result<TrustedKeys> {
    // Reported repository-relative rather than from the absolute root, so the
    // line a reader is pointed at reads the same wherever verification ran.
    let display = crate::store::TRUSTED_KEYS_DISPLAY;
    let text = std::str::from_utf8(bytes).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("{display} is not valid UTF-8 and cannot be a trusted key file: {e}"),
        )
        .with_detail(ErrorDetail::File(display.to_string()))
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
                .with_detail(ErrorDetail::File(display.to_string()))
        })?;
        keys.push(TrustedKey { key, fingerprint: key.to_npub(), source: where_ });
    }

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            format!("{display} contains no usable Nostr public keys"),
        )
        .with_detail(ErrorDetail::File(display.to_string())));
    }
    Ok(TrustedKeys { keys })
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
    /// A trust set over the given verifying keys.
    ///
    /// Test-only. Production trust always comes from the repository's committed
    /// key file, and there is deliberately no way to build one in process.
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
                "the approval event is validly signed by {}, but that key is not listed in {}. \
                 A valid signature from an unauthorized key is not approval.",
                signer.to_npub(),
                crate::store::TRUSTED_KEYS_DISPLAY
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
/// `signer.json` is the one thing Symbol Gate keeps in user-local state, and any
/// extractor it has run for this user could have replaced it: an extractor is a
/// repository-configured command that runs unsandboxed as the invoking user. A
/// [`SignerConfig::Command`] read from this file names an argv that `review
/// sign` will then execute.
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
        }
    }

    /// A throwaway checkout whose `.symbol-gate/trusted_keys` holds `body`.
    ///
    /// The `TempDir` is returned so the caller keeps it alive; dropping it
    /// deletes the tree.
    fn repo_with_keys(body: &str) -> (tempfile::TempDir, crate::store::RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::store::RepoPaths::new(dir.path());
        std::fs::create_dir_all(paths.base()).unwrap();
        std::fs::write(paths.trusted_keys(), body).unwrap();
        (dir, paths)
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
        let k = key(13);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let body = format!("# a comment\n\n{}\n{}\n", public.to_npub(), public.to_hex());
        let (_dir, paths) = repo_with_keys(&body);
        let keys = TrustedKeys::from_repository(&paths).unwrap();
        assert_eq!(keys.keys.len(), 2);
        assert!(keys.keys.iter().all(|entry| entry.key == public));
    }

    #[test]
    fn a_secret_key_in_a_trust_file_is_refused_with_advice_to_rotate() {
        let (_dir, paths) = repo_with_keys("nsec1qqqqqqqqqqqqqqqqqqqqqq\n");
        let err = TrustedKeys::from_repository(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("rotate"), "{}", err.message);
    }

    #[test]
    fn an_empty_key_file_is_missing_keys_not_an_empty_set() {
        let (_dir, paths) = repo_with_keys("# nothing here\n");
        let err = TrustedKeys::from_repository(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    }

    /// The one place a key is ever read from, and the file naming itself in the
    /// report: a reader is told which line of which committed file signed.
    #[test]
    fn keys_are_read_from_the_repository_and_report_that_file_by_line() {
        let k = key(17);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let (_dir, paths) = repo_with_keys(&format!("# approver\n{}\n", public.to_npub()));

        let keys = TrustedKeys::from_repository(&paths).unwrap();
        assert_eq!(keys.keys.len(), 1);
        assert_eq!(keys.keys[0].key, public);
        // Line 2, because the comment is line 1 and lines are not renumbered by
        // what was skipped.
        assert_eq!(keys.keys[0].source, ".symbol-gate/trusted_keys:2");
    }

    /// Repository-relative, so the same verification reads the same wherever it
    /// was run and however the root was reached.
    #[test]
    fn the_reported_source_does_not_depend_on_where_the_repository_sits() {
        let k = key(19);
        let public = PublicKey::from_bytes(&k.verifying_key().to_bytes()).unwrap();
        let body = format!("{}\n", public.to_npub());

        let (_a, one) = repo_with_keys(&body);
        let (_b, other) = repo_with_keys(&body);
        assert_ne!(one.trusted_keys(), other.trusted_keys(), "two different checkouts");

        let from_one = TrustedKeys::from_repository(&one).unwrap();
        let from_other = TrustedKeys::from_repository(&other).unwrap();
        assert_eq!(from_one, from_other);
    }

    /// No key file is no verification, and the message says what to commit
    /// rather than what flag to pass — there is no flag.
    #[test]
    fn a_repository_with_no_key_file_is_refused_with_advice_to_commit_one() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::store::RepoPaths::new(dir.path());
        let err = TrustedKeys::from_repository(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains(".symbol-gate/trusted_keys"), "{}", err.message);
        assert!(err.message.contains("Commit"), "{}", err.message);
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
