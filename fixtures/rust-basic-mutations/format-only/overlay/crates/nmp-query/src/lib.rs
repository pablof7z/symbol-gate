//! Query planning over NIP-29 groups.
//!
//! Every context-bearing declaration in this fixture carries a doc comment so
//! that summary extraction has something to find, except the one deliberate
//! omission in [`missing_summary`].

pub mod missing_summary;

pub mod query;

use nmp_nip29::relay::RelayUrl;

// Declaration order below differs from the pristine fixture on purpose: only
// line positions move, never the declarations themselves.

/// Largest number of relays a single plan may fan out to.
pub const MAX_FANOUT: usize = 8;

/// Name reported to relays in the client tag.
pub static CLIENT_NAME: &str = "nmp-query";

/// A relay set carried through planning, kept as an alias so the extractor has
/// a named type alias to report.
pub type RelaySet = Vec<RelayUrl>;

/// Public entry point: expand a relay set to
/// the fanout limit.
///
/// The body declares local variables
/// and a closure.
/// Neither may become a review item.
pub fn plan_fanout(relays: RelaySet) -> RelaySet
{
    let limit = effective_limit(relays.len());
    let mut chosen: Vec<RelayUrl> = Vec::new();
    let is_secure = |candidate: &RelayUrl| candidate.secure;

    for relay in relays {
        if chosen.len() >= limit { break; }
        if is_secure(&relay) { chosen.push(relay); }
    }

    chosen
}

/// Public wrapper so the private helper is not dead code.
pub fn describe_client() -> String { client_tag() }

/// Module-private helper, exercising a third visibility level.
fn client_tag() -> String {
    format!(
        "{CLIENT_NAME}/{}",
        nmp_nip29::PROTOCOL_VERSION,
    )
}

/// Crate-internal helper, visible to sibling modules but not to dependents.
pub(crate) fn effective_limit(
    requested: usize,
) -> usize {
    if requested < MAX_FANOUT { requested } else { MAX_FANOUT }
}
