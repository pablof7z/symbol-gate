//! Who is allowed to open the review server.
//!
//! The server binds to loopback and, behind a reverse proxy, to whoever can
//! reach the proxy. That is not an access-control story, so this is: a caller
//! proves possession of a key by signing a NIP-98 HTTP-auth event (kind 27235),
//! the server checks that key against the repository's `trusted_keys` — the same
//! keys whose signatures count as approval — and hands back a bearer token to
//! use for the rest of the session.
//!
//! The token is opaque and server-held, not a signed JWT. For one server the
//! difference is nil and the token is the simpler, revocable choice: there is no
//! signing secret to manage, and a restart clears every session, which is a
//! cheap re-login rather than a security event. Sessions live in memory only.
//!
//! The signing key never reaches this module. NIP-98 proves possession by a
//! signature over the request, exactly as approval does over a declaration.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use symbol_gate_core::error::{Error, ErrorCode, Result};
use symbol_gate_core::nostr::{Event, PublicKey};
use symbol_gate_core::signing::TrustedKeys;

/// NIP-98 HTTP Auth event kind.
pub const NIP98_KIND: u32 = 27235;

/// How long a bearer token is honoured after login.
const SESSION_TTL_SECS: u64 = 12 * 60 * 60;

/// How far a login event's timestamp may sit from now, in seconds.
///
/// A NIP-98 event authorises one request at one moment. A minute's tolerance
/// covers clock skew between a browser and this host; beyond it, a login event
/// captured off the wire is refused rather than replayed.
const NIP98_MAX_AGE_SECS: u64 = 60;

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A login that succeeded: the bearer token and who it belongs to.
#[derive(Debug, Clone)]
pub struct Login {
    /// The opaque bearer token to send as `Authorization: Bearer <token>`.
    pub token: String,
    /// The trusted key that logged in.
    pub pubkey: PublicKey,
    /// Unix time the token stops being honoured.
    pub expires: u64,
}

/// The live bearer tokens, in memory.
#[derive(Default)]
pub struct Sessions {
    inner: Mutex<HashMap<String, Session>>,
}

struct Session {
    pubkey: PublicKey,
    expires: u64,
}

impl Sessions {
    /// An empty session store.
    pub fn new() -> Self {
        Sessions { inner: Mutex::new(HashMap::new()) }
    }

    /// Mint a token for `pubkey`, dropping any that have expired.
    pub fn issue(&self, pubkey: PublicKey, now: u64) -> String {
        let mut bytes = [0u8; 32];
        getrandom::getrandom(&mut bytes).expect("the OS random source is available");
        let token = hex::encode(bytes);
        let mut map = self.inner.lock().expect("sessions lock");
        map.retain(|_, s| s.expires > now);
        map.insert(token.clone(), Session { pubkey, expires: now + SESSION_TTL_SECS });
        token
    }

    /// The key a live token belongs to, or `None` if unknown or expired.
    ///
    /// An expired token is removed as it is checked, so a store never keeps a
    /// token past its life just because nobody logged in again.
    pub fn resolve(&self, token: &str, now: u64) -> Option<PublicKey> {
        let mut map = self.inner.lock().expect("sessions lock");
        match map.get(token) {
            Some(session) if session.expires > now => Some(session.pubkey),
            Some(_) => {
                map.remove(token);
                None
            }
            None => None,
        }
    }
}

/// Prove a NIP-98 event authorises a request by this method, right now.
///
/// Returns the key that signed it. It says nothing about whether that key is
/// trusted — [`login`] decides that — only that the event is a sound NIP-98
/// authorisation for `method` and is not stale.
pub fn verify_nip98(event: &Event, method: &str, now: u64) -> Result<PublicKey> {
    if event.kind != NIP98_KIND {
        return Err(Error::new(
            ErrorCode::SignatureInvalid,
            format!(
                "login event kind {} is not a NIP-98 HTTP auth event (kind {NIP98_KIND})",
                event.kind
            ),
        ));
    }

    // Same id-and-signature check an approval gets: the id is recomputed from
    // the content and the BIP-340 signature is verified against it, so a
    // tampered event names no key.
    let signer = event.verify_integrity()?;

    // The event authorises one HTTP method. Honouring it for another would let a
    // token minted to read be replayed to write.
    match event.tag("method") {
        Some(tag_method) if tag_method.eq_ignore_ascii_case(method) => {}
        _ => {
            return Err(Error::new(
                ErrorCode::SignatureInvalid,
                format!("login event does not authorise a {method} request"),
            ));
        }
    }

    if now.abs_diff(event.created_at) > NIP98_MAX_AGE_SECS {
        return Err(Error::new(
            ErrorCode::SignatureInvalid,
            "login event is stale: its timestamp is more than a minute from now".to_string(),
        ));
    }

    Ok(signer)
}

/// Turn a signed login event into a session, if the key is trusted.
///
/// The trusted set is the repository's own `trusted_keys`. A valid signature by
/// a key not in it is refused with the same reason a stored approval by that key
/// would be: a real signature from an unauthorised key is not authority.
pub fn login(
    event: &Event,
    method: &str,
    now: u64,
    trusted: &TrustedKeys,
    sessions: &Sessions,
) -> Result<Login> {
    let signer = verify_nip98(event, method, now)?;
    if !trusted.keys.iter().any(|trusted_key| trusted_key.key == signer) {
        return Err(Error::new(
            ErrorCode::SignerUntrusted,
            format!(
                "{} is not a trusted key for this repository; only a key in \
                 .symbol-gate/trusted_keys may sign in",
                signer.to_npub()
            ),
        ));
    }
    let token = sessions.issue(signer, now);
    Ok(Login { token, pubkey: signer, expires: now + SESSION_TTL_SECS })
}

/// Read a bearer token out of an `Authorization` header value.
///
/// `Authorization: Bearer <token>` and nothing else; a missing or differently
/// shaped header is simply no token.
pub fn bearer(header: Option<&str>) -> Option<&str> {
    let value = header?.trim();
    let rest = value.strip_prefix("Bearer ").or_else(|| value.strip_prefix("bearer "))?;
    let token = rest.trim();
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k256::schnorr::SigningKey;
    use symbol_gate_core::nostr::UnsignedEvent;

    fn key(seed: u8) -> SigningKey {
        let mut bytes = [seed; 32];
        bytes[0] = 0x01;
        SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    /// Sign a NIP-98 event the way a browser extension would.
    fn login_event(signing: &SigningKey, method: &str, created_at: u64) -> Event {
        let pubkey = hex::encode(signing.verifying_key().to_bytes());
        let unsigned = UnsignedEvent {
            created_at,
            kind: NIP98_KIND,
            tags: vec![
                vec!["u".into(), "https://sign.example/api/v1/auth".into()],
                vec!["method".into(), method.into()],
            ],
            content: String::new(),
        };
        let id = unsigned.id_for(&pubkey);
        let sig = signing.sign_raw(&hex::decode(&id).unwrap(), &[0u8; 32]).unwrap();
        Event {
            id,
            pubkey,
            created_at,
            kind: NIP98_KIND,
            tags: unsigned.tags,
            content: unsigned.content,
            sig: hex::encode(sig.to_bytes()),
        }
    }

    fn public_of(signing: &SigningKey) -> PublicKey {
        PublicKey::from_bytes(&signing.verifying_key().to_bytes()).unwrap()
    }

    fn trusted_with(signing: &SigningKey) -> TrustedKeys {
        let line = format!("{}\n", hex::encode(signing.verifying_key().to_bytes()));
        TrustedKeys::parse(line.as_bytes()).expect("one trusted key")
    }

    #[test]
    fn a_trusted_key_signing_the_method_logs_in() {
        let k = key(7);
        let sessions = Sessions::new();
        let event = login_event(&k, "POST", 1_000);
        let out = login(&event, "POST", 1_000, &trusted_with(&k), &sessions).expect("logs in");
        assert_eq!(sessions.resolve(&out.token, 1_000), Some(out.pubkey));
    }

    #[test]
    fn an_untrusted_key_is_refused_even_with_a_valid_signature() {
        let k = key(7);
        let stranger = key(99);
        let event = login_event(&stranger, "POST", 1_000);
        let err = login(&event, "POST", 1_000, &trusted_with(&k), &Sessions::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerUntrusted);
    }

    #[test]
    fn a_login_for_one_method_does_not_authorise_another() {
        let k = key(7);
        let event = login_event(&k, "GET", 1_000);
        let err = login(&event, "POST", 1_000, &trusted_with(&k), &Sessions::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
    }

    #[test]
    fn a_stale_login_event_is_refused() {
        let k = key(7);
        let event = login_event(&k, "POST", 1_000);
        let err = login(&event, "POST", 1_200, &trusted_with(&k), &Sessions::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
    }

    #[test]
    fn the_wrong_kind_is_not_a_login() {
        let k = key(7);
        let mut event = login_event(&k, "POST", 1_000);
        event.kind = 1;
        let err = verify_nip98(&event, "POST", 1_000).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
    }

    #[test]
    fn an_expired_token_stops_resolving() {
        let k = key(7);
        let sessions = Sessions::new();
        let token = sessions.issue(public_of(&k), 1_000);
        assert!(sessions.resolve(&token, 1_000 + SESSION_TTL_SECS - 1).is_some());
        assert!(sessions.resolve(&token, 1_000 + SESSION_TTL_SECS + 1).is_none());
    }

    #[test]
    fn an_event_signed_in_the_browser_verifies_here() {
        // Produced by frontend/scripts/gen-auth-vector.mjs with the in-browser
        // @noble primitives the private-key login uses. Hardcoded so this test
        // proves the server verifies exactly what that signer emits — if the id
        // serialization or the Schnorr signing ever drift apart, this fails.
        let event = Event {
            id: "835d4654bc36064e8404a5088b2f70191da026bddcaf6ee404c1f7885cccb335".into(),
            pubkey: "11ab19baef184f08d6bb5dc9d3cb8beba0c2862e3233a074d5784b0d2cefb632".into(),
            created_at: 1_700_000_000,
            kind: 27235,
            tags: vec![
                vec!["u".into(), "https://sign.example/api/v1/auth".into()],
                vec!["method".into(), "POST".into()],
            ],
            content: String::new(),
            sig: "42df301a8f372cb88c224e56447726290f17d0281448a57d08dce84d97a2098a\
                  a6915c8567aff831e2b3b690b32015de901a9b81c273cf8cfa9699af5e26ba7b"
                .into(),
        };
        let signer = verify_nip98(&event, "POST", 1_700_000_000).expect("browser event verifies");
        assert_eq!(
            signer.to_hex(),
            "11ab19baef184f08d6bb5dc9d3cb8beba0c2862e3233a074d5784b0d2cefb632"
        );
    }

    #[test]
    fn bearer_reads_only_a_bearer_header() {
        assert_eq!(bearer(Some("Bearer abc")), Some("abc"));
        assert_eq!(bearer(Some("bearer abc")), Some("abc"));
        assert_eq!(bearer(Some("Basic abc")), None);
        assert_eq!(bearer(Some("Bearer   ")), None);
        assert_eq!(bearer(None), None);
    }
}
