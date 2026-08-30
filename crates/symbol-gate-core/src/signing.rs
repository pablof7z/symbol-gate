//! Signing and signature verification.
//!
//! Verification is in-process. Signing is usually NIP-07 in the review web
//! application, where the key stays in the reviewer's extension and never
//! reaches Symbol Gate. The one exception is a headless agent, which hands its
//! `nsec` to [`sign_event`] to sign the declarations it reviewed on the command
//! line — the key lives only for that process. Trusted public keys come from
//! `.symbol-gate/trusted_keys` and nowhere else.

use k256::schnorr::SigningKey;
use serde::{Deserialize, Serialize};

use crate::nostr::{Event, PublicKey, UnsignedEvent};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};

/// Decode an `nsec` secret key into a signer.
///
/// The inverse of [`crate::nostr::reject_secret_key`], and used only where a
/// secret key is deliberately supplied — an agent's `AGENT_NSEC`. The key is
/// returned, never logged and never stored; the caller holds it for exactly as
/// long as it signs and no longer.
pub fn signing_key_from_nsec(nsec: &str) -> Result<SigningKey> {
    let (hrp, data) = bech32::decode(nsec.trim())
        .map_err(|_| Error::new(ErrorCode::InvalidArgument, "not a bech32-encoded key"))?;
    if hrp.as_str() != "nsec" {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("expected an `nsec` secret key, got `{}`", hrp.as_str()),
        ));
    }
    let bytes: [u8; 32] = data
        .try_into()
        .map_err(|_| Error::new(ErrorCode::InvalidArgument, "an nsec must decode to 32 bytes"))?;
    SigningKey::from_bytes(&bytes.into())
        .map_err(|_| Error::new(ErrorCode::InvalidArgument, "the nsec is not a valid secret key"))
}

/// Sign an unsigned approval event with `key`, producing the stored event.
///
/// The signature covers the event id, which is recomputed here from the exact
/// content — so, like a browser extension, this can only ever sign the
/// declaration it was handed. Nothing about `key` is kept beyond this call.
pub fn sign_event(key: &SigningKey, unsigned: &UnsignedEvent) -> Event {
    let pubkey = hex::encode(key.verifying_key().to_bytes());
    let id = unsigned.id_for(&pubkey);
    let signature = key
        .sign_raw(&hex::decode(&id).expect("id_for emits hex"), &[0u8; 32])
        .expect("signing a 32-byte id never fails");
    Event {
        id,
        pubkey,
        created_at: unsigned.created_at,
        kind: unsigned.kind,
        tags: unsigned.tags.clone(),
        content: unsigned.content.clone(),
        sig: hex::encode(signature.to_bytes()),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::{Event, UnsignedEvent};
    use k256::schnorr::SigningKey;

    /// A throwaway `nsec` and the key it decodes to, from gen-auth-vector.mjs.
    const TEST_NSEC: &str = "nsec1zj63k9674hzdzln66qle9kh8ylrjpd348z7xyc9729tx88cjhfnq4pp0f9";
    const TEST_PUBKEY: &str = "11ab19baef184f08d6bb5dc9d3cb8beba0c2862e3233a074d5784b0d2cefb632";

    #[test]
    fn an_nsec_signs_an_event_a_trusted_key_verifies() {
        let key = signing_key_from_nsec(TEST_NSEC).expect("a valid nsec");
        let event = sign_event(&key, &UnsignedEvent::approval("fava::Fava", "pub struct Fava", 1));

        // The public key it names is the one the nsec belongs to.
        assert_eq!(event.pubkey, TEST_PUBKEY);
        // It is internally sound, and it covers exactly the declaration it was given.
        assert_eq!(event.verify_integrity().expect("verifies").to_hex(), TEST_PUBKEY);
        assert_eq!(event.content, "pub struct Fava");
        // And it verifies against a trusted set naming that key.
        let trusted =
            TrustedKeys::parse(format!("{TEST_PUBKEY}\n").as_bytes()).expect("one trusted key");
        assert!(verify_event(&event, &trusted).is_ok());
    }

    #[test]
    fn only_an_nsec_is_accepted_as_a_secret_key() {
        assert!(signing_key_from_nsec(TEST_NSEC).is_ok());
        // An npub is a public key, not a secret one.
        assert!(signing_key_from_nsec("npub18a5dah5p2jwvppz04ljj3u2hfdg7p908fy05dz7edz0cwaumhqwsqjpzjs").is_err());
        assert!(signing_key_from_nsec("not a key").is_err());
        assert!(signing_key_from_nsec("").is_err());
    }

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

}
