//! Nostr keys, events, and BIP-340 Schnorr signatures.
//!
//! Approval evidence is a NIP-01 event whose `content` is **one symbol's
//! declaration, verbatim** — the text a reviewer read — and whose `symbol` tag
//! names the declaration it is about. The event is signed with a Nostr key,
//! through NIP-07 in the review web application or through an external signer
//! command headlessly. Symbol Gate never handles a private key.

use k256::schnorr::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};

/// Event kind Symbol Gate signs approvals under.
///
/// In the ephemeral range (20000–29999), which relays are specified not to
/// store. That is the intent: Symbol Gate never publishes this event and it is
/// not a message to anyone. The Nostr event is a signing envelope, and the
/// artifact is the signature proving a key committed to one exact canonical
/// surface. Choosing a kind relays discard means an approval that does leak
/// cannot quietly become part of someone's feed.
pub const APPROVAL_KIND: u32 = 29999;

/// Tag naming the declaration an approval event is about.
pub const MARKER_TAG: &str = "symbol";

/// A Nostr x-only public key.
///
/// Stored as 32 raw bytes so that the hex and `npub` spellings of one key cannot
/// compare unequal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// Parse a key from 64 lowercase hex characters or a NIP-19 `npub`.
    ///
    /// An `nsec` is refused by [`reject_secret_key`] before any parsing.
    pub fn parse(text: &str) -> Result<PublicKey> {
        let trimmed = text.trim();
        reject_secret_key(trimmed)?;
        if trimmed.starts_with("npub1") {
            return Self::from_bech32(trimmed);
        }
        let bytes = hex::decode(trimmed).map_err(|_| {
            Error::new(
                ErrorCode::InvalidArgument,
                "not a Nostr public key: expected 64 hex characters or an npub1 key",
            )
        })?;
        Self::from_bytes(&bytes)
    }

    /// Build a key from raw x-only bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<PublicKey> {
        let array: [u8; 32] = bytes.try_into().map_err(|_| {
            Error::new(
                ErrorCode::InvalidArgument,
                format!("a Nostr public key is 32 bytes, got {}", bytes.len()),
            )
        })?;
        // Reject a key that is not a valid curve point here rather than at
        // verification time, so a malformed trust store fails when it is read.
        VerifyingKey::from_bytes(&array.into()).map_err(|_| {
            Error::new(ErrorCode::InvalidArgument, "not a valid secp256k1 x-only public key")
        })?;
        Ok(PublicKey(array))
    }

    fn from_bech32(text: &str) -> Result<PublicKey> {
        let (hrp, data) = bech32::decode(text)
            .map_err(|e| Error::new(ErrorCode::InvalidArgument, format!("malformed npub: {e}")))?;
        if hrp.as_str() != "npub" {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!("expected an `npub` key, got `{}`", hrp.as_str()),
            ));
        }
        Self::from_bytes(&data)
    }

    /// The raw x-only bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The 64-character lowercase hex spelling, as it appears in an event.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// The NIP-19 `npub` spelling, which is what a human recognizes.
    pub fn to_npub(&self) -> String {
        let hrp = bech32::Hrp::parse("npub").expect("npub is a valid human-readable part");
        bech32::encode::<bech32::Bech32>(hrp, &self.0).expect("32 bytes always encode")
    }

    /// The verifying key for signature checks.
    pub fn verifying_key(&self) -> Result<VerifyingKey> {
        VerifyingKey::from_bytes(&self.0.into()).map_err(|_| {
            Error::new(ErrorCode::InvalidArgument, "not a valid secp256k1 x-only public key")
        })
    }
}

impl std::fmt::Display for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_npub())
    }
}

/// Refuse a private key where a public key was expected.
///
/// An `nsec` is a bearer secret in plain text. Someone who pastes one into a
/// trust store or a command line has exposed it to shell history and backups, so
/// the message says to rotate rather than only to correct the argument.
pub fn reject_secret_key(text: &str) -> Result<()> {
    if text.trim_start().starts_with("nsec1") {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            "that is a Nostr private key (nsec), not a public key. Symbol Gate never accepts a \
             private key. Treat this one as compromised and rotate it: it has been in your shell \
             history and possibly your backups. Use the matching npub instead.",
        ));
    }
    Ok(())
}

/// A NIP-01 event carrying approval evidence.
///
/// Signed, stored in the repository, and never transmitted. Symbol Gate has no
/// network code and no relay configuration: the event exists so that a standard
/// Nostr signer can produce a signature over the statement, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Event id: SHA-256 of the NIP-01 serialization. Always recomputed, never trusted.
    pub id: String,
    /// Signing key, 64 lowercase hex.
    pub pubkey: String,
    /// Event creation time. Envelope metadata: never enters a digest or the surface.
    pub created_at: u64,
    /// Event kind.
    pub kind: u32,
    /// Event tags.
    pub tags: Vec<Vec<String>>,
    /// One symbol's declaration, verbatim.
    pub content: String,
    /// BIP-340 Schnorr signature over the event id, 128 lowercase hex.
    pub sig: String,
}

/// An event assembled but not yet signed.
///
/// This is what a NIP-07 browser extension or an external signer command is
/// handed. It carries no `id` and no `sig`, because both are the signer's to
/// produce and neither would be trusted if supplied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedEvent {
    /// Event creation time.
    pub created_at: u64,
    /// Event kind; always [`APPROVAL_KIND`].
    pub kind: u32,
    /// Event tags, carrying the `symbol` tag and nothing else.
    pub tags: Vec<Vec<String>>,
    /// One symbol's declaration, verbatim.
    pub content: String,
}

impl UnsignedEvent {
    /// Build the approval event for one symbol's declaration.
    ///
    /// The `symbol` tag is the readable path — `fava::builder::BuildError` — and is what
    /// makes a stored event findable. It carries no protocol meaning at this
    /// kind; it is a plain tag, covered by the signature.
    ///
    /// There is deliberately no repository tag. A signature says a trusted key
    /// approved this declaration text, and that is true wherever the text
    /// appears. Scoping it to a repository would be claiming something the
    /// signature does not establish.
    pub fn approval(symbol: &str, declaration: &str, created_at: u64) -> UnsignedEvent {
        UnsignedEvent {
            created_at,
            kind: APPROVAL_KIND,
            tags: vec![vec![MARKER_TAG.to_string(), symbol.to_string()]],
            content: declaration.to_string(),
        }
    }

    /// The id this event will carry once signed by `pubkey`.
    pub fn id_for(&self, pubkey: &str) -> String {
        crate::canonical::sha256_hex(&serialize_for_id(
            pubkey,
            self.created_at,
            self.kind,
            &self.tags,
            &self.content,
        ))
    }
}

impl Event {
    /// Parse an event from its stored JSON bytes.
    pub fn parse(bytes: &[u8]) -> Result<Event> {
        serde_json::from_slice(bytes).map_err(|e| {
            Error::new(ErrorCode::SignatureInvalid, format!("malformed approval event: {e}"))
        })
    }

    /// Serialize the event for storage.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(Into::into)
    }

    /// The signing key.
    pub fn public_key(&self) -> Result<PublicKey> {
        let bytes = hex::decode(&self.pubkey)
            .map_err(|_| Error::new(ErrorCode::SignatureInvalid, "event pubkey is not hex"))?;
        PublicKey::from_bytes(&bytes)
            .map_err(|e| Error::new(ErrorCode::SignatureInvalid, e.message))
    }

    /// The value of the first tag with this name.
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|tag| tag.first().is_some_and(|n| n == name))
            .and_then(|tag| tag.get(1))
            .map(String::as_str)
    }

    /// Recompute the NIP-01 event id from the event's own fields.
    pub fn computed_id(&self) -> String {
        crate::canonical::sha256_hex(&serialize_for_id(
            &self.pubkey,
            self.created_at,
            self.kind,
            &self.tags,
            &self.content,
        ))
    }

    /// Check the event's structure, id, and signature.
    ///
    /// Does not consult the trusted key set; [`crate::signing::verify_event`]
    /// does that. Splitting them keeps "this event is internally sound" separate
    /// from "this signer is authorized", so an untrusted signer is never
    /// reported as a malformed signature.
    pub fn check_self_consistent(&self) -> Result<PublicKey> {
        if self.kind != APPROVAL_KIND {
            return Err(Error::new(
                ErrorCode::SignatureInvalid,
                format!(
                    "event kind {} is not a Symbol Gate approval (kind {APPROVAL_KIND}); a Nostr \
                     event signed for another purpose is not approval evidence",
                    self.kind
                ),
            ));
        }
        self.verify_integrity()
    }

    /// Verify the id and signature, whatever the kind.
    ///
    /// This is [`check_self_consistent`](Self::check_self_consistent) without the
    /// approval-kind gate: it proves the event is internally sound and names the
    /// key that signed it, and says nothing about what the event is for. An
    /// approval checks the kind before calling this; a NIP-98 HTTP-auth event
    /// (kind 27235) checks its own kind and tags around it. Neither the id nor
    /// the signature means anything the other does not, so both paths share this.
    pub fn verify_integrity(&self) -> Result<PublicKey> {
        // The stored id is attacker-controlled data. Recomputing it is what
        // binds the signature to this exact content rather than to whatever
        // 32 bytes the file happens to name.
        let computed = self.computed_id();
        if computed != self.id.to_ascii_lowercase() {
            return Err(Error::new(
                ErrorCode::SignatureInvalid,
                format!("event id {} does not match its content (recomputed {computed})", self.id),
            ));
        }

        let public = self.public_key()?;
        let id_bytes = hex::decode(&computed).expect("sha256_hex emits hex");
        let sig_bytes = hex::decode(&self.sig)
            .map_err(|_| Error::new(ErrorCode::SignatureInvalid, "event signature is not hex"))?;
        let signature = Signature::from_slice(&sig_bytes).map_err(|_| {
            Error::new(ErrorCode::SignatureInvalid, "event signature is not a BIP-340 signature")
        })?;
        public.verifying_key()?.verify_raw(&id_bytes, &signature).map_err(|_| {
            Error::new(ErrorCode::SignatureInvalid, "event signature does not verify")
                .with_detail(ErrorDetail::Note(format!("signer {}", public.to_npub())))
        })?;
        Ok(public)
    }
}

/// Serialize an event into its NIP-01 id preimage.
///
/// The array is positional and its field order is part of the protocol, so this
/// deliberately does not reuse canonical JSON, which sorts object members.
/// Escaping follows `JSON.stringify`, which is what NIP-07 browser extensions
/// use to compute the same id.
pub fn serialize_for_id(
    pubkey: &str,
    created_at: u64,
    kind: u32,
    tags: &[Vec<String>],
    content: &str,
) -> Vec<u8> {
    let mut out = String::from("[0,");
    escape_into(pubkey, &mut out);
    out.push(',');
    out.push_str(&created_at.to_string());
    out.push(',');
    out.push_str(&kind.to_string());
    out.push_str(",[");
    for (i, tag) in tags.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        for (j, value) in tag.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            escape_into(value, &mut out);
        }
        out.push(']');
    }
    out.push_str("],");
    escape_into(content, &mut out);
    out.push(']');
    out.into_bytes()
}

/// Append a JSON string literal, escaped as `JSON.stringify` would.
fn escape_into(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use k256::schnorr::SigningKey;

    /// A deterministic key, so the suite needs no external tool and no randomness.
    fn test_key(seed: u8) -> SigningKey {
        let mut bytes = [seed; 32];
        // Keep the scalar in range and non-zero regardless of the seed byte.
        bytes[0] = 0x01;
        SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    fn sign(key: &SigningKey, unsigned: &UnsignedEvent) -> Event {
        let pubkey = hex::encode(key.verifying_key().to_bytes());
        let id = unsigned.id_for(&pubkey);
        let id_bytes = hex::decode(&id).unwrap();
        let sig = key.sign_raw(&id_bytes, &[0u8; 32]).unwrap();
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

    fn approval_event(seed: u8) -> Event {
        let unsigned = UnsignedEvent::approval("sg-abc", "{\"a\":1}", 1_735_689_600);
        sign(&test_key(seed), &unsigned)
    }

    #[test]
    fn a_signed_event_verifies() {
        let event = approval_event(7);
        assert!(event.check_self_consistent().is_ok());
    }

    #[test]
    fn npub_and_hex_spell_the_same_key() {
        let key = test_key(3);
        let hex_form = hex::encode(key.verifying_key().to_bytes());
        let parsed = PublicKey::parse(&hex_form).unwrap();
        assert_eq!(PublicKey::parse(&parsed.to_npub()).unwrap(), parsed);
        assert!(parsed.to_npub().starts_with("npub1"));
    }

    #[test]
    fn an_nsec_is_refused_with_advice_to_rotate() {
        let err = PublicKey::parse("nsec1qqqqqqqqqqqqqqqqqqqqqqqq").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("rotate"), "{}", err.message);
    }

    #[test]
    fn a_forged_id_is_rejected() {
        let mut event = approval_event(9);
        event.id = "0".repeat(64);
        let err = event.check_self_consistent().unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(err.message.contains("does not match its content"), "{}", err.message);
    }

    #[test]
    fn editing_content_breaks_the_id() {
        let mut event = approval_event(11);
        event.content = "{\"a\":2}".to_string();
        assert!(event.check_self_consistent().is_err());
    }

    #[test]
    fn a_note_signed_for_another_purpose_is_not_approval() {
        let key = test_key(13);
        let mut unsigned = UnsignedEvent::approval("sg-abc", "hello", 1);
        unsigned.kind = 1;
        let event = sign(&key, &unsigned);
        let err = event.check_self_consistent().unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(err.message.contains("another purpose"), "{}", err.message);
    }

    /// There is no protocol marker and no repository binding. Both were
    /// considered and rejected: a signature says a trusted key approved this
    /// declaration text, which is true wherever the text appears, and the kind
    /// alone separates an approval from an ordinary note.
    #[test]
    fn an_approval_carries_the_symbol_tag_and_nothing_else() {
        let event = approval_event(17);
        assert_eq!(event.tags, vec![vec!["symbol".to_string(), "sg-abc".to_string()]]);
        assert_eq!(event.tag("d"), None);
        assert_eq!(event.tag("symbol-gate"), None);
        event.check_self_consistent().expect("a kind 29999 event with a symbol tag is an approval");
    }

    #[test]
    fn a_flipped_signature_byte_fails() {
        let mut event = approval_event(19);
        let mut sig = hex::decode(&event.sig).unwrap();
        sig[0] ^= 0x01;
        event.sig = hex::encode(sig);
        assert_eq!(event.check_self_consistent().unwrap_err().code, ErrorCode::SignatureInvalid);
    }

    #[test]
    fn the_symbol_tag_is_readable() {
        assert_eq!(approval_event(23).tag("symbol"), Some("sg-abc"));
    }

    #[test]
    fn id_serialization_escapes_like_json_stringify() {
        let bytes = serialize_for_id("ab", 1, 1, &[], "a\"b\\c\nd\te\u{1}f");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.ends_with("\"a\\\"b\\\\c\\nd\\te\\u0001f\"]"), "{text}");
    }

    #[test]
    fn id_serialization_is_positional_not_sorted() {
        // Canonical JSON would sort object members; the NIP-01 preimage is an
        // array whose order is fixed by the protocol.
        let text = String::from_utf8(serialize_for_id("ff", 42, 30388, &[], "x")).unwrap();
        assert_eq!(text, "[0,\"ff\",42,30388,[],\"x\"]");
    }

    #[test]
    fn a_non_curve_public_key_is_refused_when_read() {
        assert!(PublicKey::from_bytes(&[0xff; 32]).is_err());
    }
}
