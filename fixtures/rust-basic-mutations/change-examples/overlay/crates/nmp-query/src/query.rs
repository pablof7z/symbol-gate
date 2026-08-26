//! Read requests, cursors, and the planner contract.

pub mod filters;

use nmp_nip29::group::GroupId;
use nmp_nip29::relay::RelayUrl;

/// A request to read events from one group across a relay set.
///
/// # Examples
///
/// ```
/// let limit = 10;
/// assert!(limit > 0);
/// ```
///
/// Building one against a live network connection is not exercised as a
/// doctest:
///
/// ```no_run
/// # use nmp_query::query::ReadRequest;
/// # use nmp_nip29::group::GroupId;
/// # use nmp_nip29::relay::RelayUrl;
/// let group = GroupId { name: "root".into(), home: RelayUrl::new("example.test".into(), true) };
/// let request = ReadRequest::new(group, RelayUrl::new("example.test".into(), true), 10);
/// ```
#[derive(Debug, Clone)]
pub struct ReadRequest {
    /// Group whose events are being read.
    ///
    /// Typed by a struct declared in the `nmp-nip29` package, which is what
    /// makes this a cross-package type reference.
    pub group: GroupId,
    /// Relay the request originated from.
    pub origin: RelayUrl,
    /// Largest number of events to accept.
    pub limit: u32,
}

/// An opaque, monotonically increasing query identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryId(pub u64);

/// A borrowed position inside a page of results.
///
/// Declares both a lifetime parameter and a type parameter so that generic
/// declaration parameters can be checked in the extracted surface.
#[derive(Debug)]
pub struct Cursor<'a, T> {
    /// Items still to be yielded.
    pub remaining: &'a [T],
    /// Zero-based index of the next item.
    pub offset: usize,
}

/// The contract a query planner must satisfy.
pub trait Planner {
    /// The plan representation this planner produces.
    type Plan;

    /// Highest fanout this planner will ever request.
    const PLANNER_MAX_FANOUT: usize = 8;

    /// Produce a plan for this request against the given relays.
    fn plan(&self, destination_relays: Vec<RelayUrl>, budget: u32) -> Self::Plan;
}

impl Planner for ReadRequest {
    type Plan = Vec<RelayUrl>;

    fn plan(&self, destination_relays: Vec<RelayUrl>, budget: u32) -> Self::Plan {
        let cap = budget.min(self.limit) as usize;
        destination_relays.into_iter().take(cap).collect()
    }
}

impl ReadRequest {
    /// Build a request for one group.
    pub fn new(group: GroupId, origin: RelayUrl, limit: u32) -> Self {
        Self {
            group,
            origin,
            limit,
        }
    }

    /// Route this request, honouring the caller's relay set and page size.
    pub fn route(
        &self,
        destination_relays: Vec<RelayUrl>,
        page_size: u32,
        include_origin: bool,
    ) -> Vec<RelayUrl> {
        let mut out = destination_relays;
        if include_origin {
            out.push(self.origin.clone());
        }
        let keep = crate::effective_limit(page_size as usize);
        out.truncate(keep);
        out
    }
}
