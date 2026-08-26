//! NIP-29 group identity.

use crate::relay::RelayUrl;

/// A group identifier scoped to the relay that hosts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupId {
    /// Relay-local group name.
    pub name: String,
    /// Relay that owns this group's state.
    pub home: RelayUrl,
}
