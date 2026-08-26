//! The process-scoped session token that authorizes every API request.

use std::time::Duration;

use symbol_gate_core::{Error, ErrorCode, Result};

/// Bytes of entropy in a session token.
///
/// 256 bits so that guessing is not a strategy even for a local process that can
/// try continuously for the lifetime of a review session.
const TOKEN_BYTES: usize = 32;

/// A high-entropy secret that authorizes one review process's API surface.
///
/// Deliberately not `Clone` or `Debug`-printable as its text: a token that
/// reaches a log line, a panic message, or a repository file has already
/// escaped the one process it was scoped to.
pub struct SessionToken {
    /// Lowercase hex rendering, the exact form the client sends back.
    rendered: String,
}

impl SessionToken {
    /// Mint a fresh token from the operating system's randomness.
    ///
    /// A randomness failure is an error, never a fallback to something weaker:
    /// a predictable token would silently remove the only thing standing between
    /// another local process and this review session.
    pub fn generate() -> Result<Self> {
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::getrandom(&mut bytes).map_err(|e| {
            Error::new(
                ErrorCode::Io,
                format!("cannot obtain operating-system randomness for a session token: {e}"),
            )
        })?;
        Ok(Self { rendered: hex::encode(bytes) })
    }

    /// The token text to place in the review URL fragment.
    pub fn as_str(&self) -> &str {
        &self.rendered
    }

    /// Whether a presented token matches, compared in constant time.
    ///
    /// Length is compared first and then every byte unconditionally, so the
    /// number of matching leading characters cannot be recovered from how long
    /// the comparison took.
    pub fn matches(&self, presented: &str) -> bool {
        let expected = self.rendered.as_bytes();
        let actual = presented.as_bytes();
        if expected.len() != actual.len() {
            return false;
        }
        let mut difference = 0u8;
        for (a, b) in expected.iter().zip(actual.iter()) {
            difference |= a ^ b;
        }
        difference == 0
    }
}

impl std::fmt::Debug for SessionToken {
    /// Redacts the secret so no diagnostic path can print it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionToken(<redacted>)")
    }
}

/// How long a request may take to present credentials before it is dropped.
///
/// Bounds how many connections an unauthenticated caller can hold open.
pub const AUTH_READ_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_unique_and_full_length() {
        let a = SessionToken::generate().unwrap();
        let b = SessionToken::generate().unwrap();
        assert_eq!(a.as_str().len(), TOKEN_BYTES * 2);
        assert!(a.as_str().chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a.as_str(), b.as_str());
    }

    #[test]
    fn only_the_exact_token_matches() {
        let token = SessionToken::generate().unwrap();
        assert!(token.matches(token.as_str()));
        assert!(!token.matches(""));
        assert!(!token.matches(&token.as_str()[..TOKEN_BYTES]));
        assert!(!token.matches(&format!("{}0", token.as_str())));

        let mut wrong = token.as_str().to_string();
        // Flip the last character so only one byte differs.
        let last = wrong.pop().unwrap();
        wrong.push(if last == 'a' { 'b' } else { 'a' });
        assert!(!token.matches(&wrong));
    }

    #[test]
    fn debug_never_reveals_the_secret() {
        let token = SessionToken::generate().unwrap();
        let rendered = format!("{token:?}");
        assert!(!rendered.contains(token.as_str()));
    }
}
