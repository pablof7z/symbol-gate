//! Relay addresses.

/// A validated relay websocket address.
///
/// Held by value everywhere so that a relay set is a plain `Vec<RelayUrl>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayUrl {
    /// Host portion of the relay address, without a scheme.
    pub host: String,
    /// Whether the connection must be TLS.
    pub secure: bool,
}

impl RelayUrl {
    /// Build a relay address from its host and transport security flag.
    pub fn new(host: String, secure: bool) -> Self {
        Self { host, secure }
    }

    /// Render the address as a websocket URL.
    pub fn as_url(&self) -> String {
        let prefix = match self.secure {
            true => "wss",
            false => "ws",
        };
        format!("{prefix}://{}", self.host)
    }
}
