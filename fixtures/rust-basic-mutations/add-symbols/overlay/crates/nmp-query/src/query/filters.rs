//! Nested module: the scope a read request applies to.

use nmp_nip29::relay::RelayUrl;

/// Which relays and authors a read request covers.
#[derive(Debug, Clone)]
pub enum Scope {
    /// Every relay the client already knows about.
    Everything,
    /// Only the listed relays.
    Relays(Vec<RelayUrl>),
    /// A single author on a single relay.
    Author {
        /// Hex-encoded author public key.
        pubkey: String,
        /// Relay to ask.
        relay: RelayUrl,
    },
    /// Relays the client has muted.
    Muted,
}

/// How results are ordered.
#[derive(Debug, Clone, Copy)]
pub enum Ordering {
    /// Newest events first.
    Newest,
}
