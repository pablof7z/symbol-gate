//! Nested module: the scope a read request applies to.

use nmp_nip29::relay::RelayUrl;

/// An opaque, monotonically increasing query identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryId(pub u64);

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
}
