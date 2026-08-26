//! The review server's authoritative state, its guards, and its event fan-out.
//!
//! Everything the browser is allowed to do passes through this module. It owns
//! three things a route handler must not own for itself:
//!
//! 1. **The guards.** API version, then bearer authentication, then `Origin` on
//!    every mutation. They run before routing, in that order, so no route can
//!    be reached by forgetting to call them and no route can weaken them.
//! 2. **One consistent snapshot.** A rescan runs real extractor processes over a
//!    repository that may hold forty thousand symbols. The snapshot, the
//!    projection built from it, and the [`wire::SessionView`] sent to the
//!    browser are computed once, together, and cached as a unit — a session view
//!    built from one scan beside a projection built from another would render
//!    review work that does not exist.
//! 3. **The event fan-out.** Events are advisory: they say *something changed*
//!    and never carry the change. That is what makes broadcasting them safe, and
//!    it is why publishing can never block the mutation that caused it.
//!
//! # What must never leave this process
//!
//! The session token appears in exactly two places: the URL printed to stdout,
//! and the constant-time comparison in [`ServerState::guard`]. Not a log line,
//! not an error body, not an event, not a `Debug` rendering. `SessionToken`
//! redacts itself; the manual `Debug` implementations here exist so that
//! deriving one later cannot quietly undo that.

use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::engine::{Engine, EngineSnapshot, RepositoryIdentity};
use crate::http::{
    Event, EventSink, Handler, Method, Outcome, Request, Response, Server,
    ServerConfig, ServerHandle, Status,
};
use crate::projection::{self, Projection};
use crate::token::SessionToken;
use crate::wire::{self, WebErrorCode};
use crate::{assets, browser, ReviewServerOptions, API_VERSION};

/// The header the frontend states the protocol version in, lowercased.
const API_VERSION_HEADER: &str = "x-symbol-gate-api";

/// The query parameter the event stream may state the protocol version in.
///
/// See [`ServerState::check_version`] for why that one route needs it.
const API_VERSION_PARAM: &str = "api";

/// The query parameter the event stream may present its token in.
const TOKEN_PARAM: &str = "token";

/// The one route where a token may appear in a URL.
const EVENTS_PATH: &str = "/api/v1/events";

/// The path namespace the guards apply to.
const API_PREFIX: &str = "/api";

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Why the session changed, as carried by a `session` event.
///
/// An enum rather than a string because the set is fixed by
/// `docs/REVIEW-API.md` § Event stream and the frontend branches on it: a
/// mistyped category would be a silently broken client contract that no test on
/// this side would notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventCategory {
    /// An item was approved or unapproved.
    Approval,
    /// Feedback was attached to or cleared from an item.
    Feedback,
    /// A symbol's labels were replaced, regenerating the surface.
    Labels,
    /// The surface was rescanned.
    Rescan,
    /// A signing attempt started, succeeded, or failed.
    Signing,
    /// Extraction or source coverage failed, so there is no session.
    Extraction,
    /// The engine could not produce a session for some other concrete reason.
    Blocked,
}

impl EventCategory {
    /// The stable wire string for this category.
    pub fn as_str(self) -> &'static str {
        match self {
            EventCategory::Approval => "approval",
            EventCategory::Feedback => "feedback",
            EventCategory::Labels => "labels",
            EventCategory::Rescan => "rescan",
            EventCategory::Signing => "signing",
            EventCategory::Extraction => "extraction",
            EventCategory::Blocked => "blocked",
        }
    }

    /// Every category, in the order `docs/REVIEW-API.md` lists them.
    pub fn all() -> &'static [EventCategory] {
        &[
            EventCategory::Approval,
            EventCategory::Feedback,
            EventCategory::Labels,
            EventCategory::Rescan,
            EventCategory::Signing,
            EventCategory::Extraction,
            EventCategory::Blocked,
        ]
    }
}

/// The payload of a `session` event.
///
/// The only event this module publishes. `hello`, `note`, and `signing` belong
/// to the routes that know what caused them; a `session` event is published by
/// whatever replaced the cache, which is always here.
#[derive(Serialize)]
struct SessionEvent {
    revision: u64,
    category: &'static str,
}

/// Encode one event payload.
///
/// A payload that cannot be encoded is sent as `{}` rather than dropped: an
/// event is only ever a nudge to refetch, so the nudge is worth more than the
/// fields, and a `panic!` here would take down a connection thread.
fn encode<T: Serialize>(payload: &T) -> String {
    serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string())
}

// ---------------------------------------------------------------------------
// The cached snapshot
// ---------------------------------------------------------------------------

/// One engine snapshot and everything derived from it, computed once.
///
/// The three fields are always the same scan. Nothing constructs this except
/// [`CachedSnapshot::derive`], which takes one [`EngineSnapshot`] and builds
/// both derived values from that one value.
pub struct ReadySnapshot {
    /// The session, the current surface, and the approved surface.
    pub snapshot: EngineSnapshot,
    /// The deterministic tree projected from `snapshot`.
    pub projection: Projection,
    /// The complete wire view sent to the browser for `snapshot`.
    pub session_view: wire::SessionView,
}

/// Why no session could be produced.
struct BlockedSnapshot {
    /// The concrete core code, kept so a refused mutation reports *this* cause.
    code: ErrorCode,
    /// The original message, sanitized again on its way to any envelope.
    message: String,
    /// What the browser renders on its one blocking screen.
    view: wire::BlockingView,
}

/// A ready snapshot or the reason there is none. Never both, never neither.
enum SnapshotState {
    /// A complete, reviewable session.
    ///
    /// Behind an `Arc` so a route can take an owned handle to the derived views
    /// and keep reading a coherent one while a mutation replaces the cache.
    Ready(Arc<ReadySnapshot>),
    /// No session, and the concrete reason.
    Blocked(BlockedSnapshot),
}

/// The server's cached view of the repository, ready or blocked.
///
/// Shared behind an [`Arc`], so a reader that took a handle keeps a coherent
/// view for as long as it holds it even while a mutation replaces the cache.
pub struct CachedSnapshot {
    state: SnapshotState,
}

impl CachedSnapshot {
    /// Derive everything from one engine snapshot.
    ///
    /// A projection failure lands in the same blocking screen as an extraction
    /// failure, and for the same reason: the session cannot be rendered
    /// honestly, and the alternative — a partial tree, or a 500 the reviewer
    /// cannot act on — is worse than one screen naming the concrete code.
    fn derive(identity: &RepositoryIdentity, snapshot: EngineSnapshot) -> Result<ReadySnapshot> {
        let projection = projection::project(&snapshot)?;
        let session_view = session_view(identity, &snapshot, &projection);
        Ok(ReadySnapshot { snapshot, projection, session_view })
    }

    /// Build from a snapshot the engine has already produced.
    fn from_snapshot(engine: &dyn Engine, snapshot: EngineSnapshot) -> CachedSnapshot {
        let derived = engine
            .identity()
            .and_then(|identity| CachedSnapshot::derive(&identity, snapshot));
        CachedSnapshot::from_result(derived)
    }

    /// Ask the engine for a snapshot and build from it.
    fn build(engine: &dyn Engine) -> CachedSnapshot {
        let derived = engine
            .identity()
            .and_then(|identity| Ok((identity, engine.snapshot()?)))
            .and_then(|(identity, snapshot)| CachedSnapshot::derive(&identity, snapshot));
        CachedSnapshot::from_result(derived)
    }

    /// Wrap either outcome. Every failure to produce a session becomes the one
    /// blocking screen, never a transport error and never a partial tree.
    fn from_result(derived: Result<ReadySnapshot>) -> CachedSnapshot {
        match derived {
            Ok(ready) => CachedSnapshot { state: SnapshotState::Ready(Arc::new(ready)) },
            Err(error) => CachedSnapshot {
                state: SnapshotState::Blocked(BlockedSnapshot {
                    code: error.code,
                    message: error.message.clone(),
                    view: wire::BlockingView {
                        code: error.code.as_str().to_string(),
                        message: wire::sanitize_message(&error.message),
                        remedy: remedy_for(error.code),
                    },
                }),
            },
        }
    }

    /// Whether the engine could not produce a session.
    pub fn is_blocked(&self) -> bool {
        matches!(self.state, SnapshotState::Blocked(_))
    }

    /// The derived views, or the blocking condition as an error.
    ///
    /// The `?` at a mutating route's call site *is* the rule that a blocked
    /// session refuses every mutation, and the error carries the concrete
    /// blocking code so the browser is told why rather than being handed a
    /// `500` it cannot act on.
    pub fn ready(&self) -> Result<Arc<ReadySnapshot>> {
        match &self.state {
            SnapshotState::Ready(ready) => Ok(Arc::clone(ready)),
            SnapshotState::Blocked(blocked) => {
                Err(Error::new(blocked.code, blocked.message.clone()))
            }
        }
    }

    /// What blocks review, or `None` when a session exists.
    pub fn blocking(&self) -> Option<&wire::BlockingView> {
        match &self.state {
            SnapshotState::Ready(_) => None,
            SnapshotState::Blocked(blocked) => Some(&blocked.view),
        }
    }

    /// The blocking core code, for classifying an event category.
    fn blocking_code(&self) -> Option<ErrorCode> {
        match &self.state {
            SnapshotState::Ready(_) => None,
            SnapshotState::Blocked(blocked) => Some(blocked.code),
        }
    }

    /// The session revision, or `0` when blocked.
    ///
    /// Zero is not a session revision — the core starts at one — so a client
    /// cannot mistake it for one, and an event carrying it is still a valid
    /// instruction to refetch, which is all an event ever is.
    pub fn revision(&self) -> u64 {
        match &self.state {
            SnapshotState::Ready(ready) => ready.session_view.revision,
            SnapshotState::Blocked(_) => 0,
        }
    }

    /// The complete `GET /session` body for this snapshot.
    pub fn session_response(&self) -> wire::SessionResponse {
        match &self.state {
            SnapshotState::Ready(ready) => wire::SessionResponse::ready(ready.session_view.clone()),
            SnapshotState::Blocked(blocked) => wire::SessionResponse::blocked(
                blocked.code,
                &blocked.message,
                blocked.view.remedy.clone(),
            ),
        }
    }

    /// One review item by id.
    ///
    /// `ItemNotFound` rather than `SessionStale` for an unknown id: the client
    /// named something this session never had, and re-reading will not conjure
    /// it. A blocked session reports its blocking cause instead.
    pub fn item(&self, item_id: &str) -> Result<wire::ReviewItemView> {
        let ready = self.ready()?;
        ready
            .session_view
            .items
            .iter()
            .find(|item| item.id == item_id)
            .cloned()
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::ItemNotFound,
                    format!("no review item {item_id} in the current session"),
                )
                .with_detail(ErrorDetail::Item(item_id.to_string()))
            })
    }
}

impl fmt::Debug for CachedSnapshot {
    /// Names the state and the revision only.
    ///
    /// A derived `Debug` would print every summary, every label, and every line
    /// of reviewer feedback in the session into whatever captured it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.state {
            SnapshotState::Ready(ready) => f
                .debug_struct("CachedSnapshot")
                .field("state", &"ready")
                .field("revision", &ready.session_view.revision)
                .field("nodes", &ready.session_view.nodes.len())
                .field("items", &ready.session_view.items.len())
                .finish(),
            SnapshotState::Blocked(blocked) => f
                .debug_struct("CachedSnapshot")
                .field("state", &"blocked")
                .field("code", &blocked.code)
                .finish(),
        }
    }
}

/// A runnable command that clears a blocking condition, when one exists.
///
/// Deliberately sparse. A remedy that does not actually clear the condition is
/// worse than none: it sends the reviewer around a loop and teaches them the
/// blocking screen lies. Only `not_initialized` has a command whose whole job is
/// to clear it; a coverage or policy failure is fixed by editing the policy, and
/// no single command does that.
fn remedy_for(code: ErrorCode) -> Option<String> {
    match code {
        ErrorCode::NotInitialized => Some("symbol-gate init".to_string()),
        _ => None,
    }
}

/// Whether a blocking code came from extraction or source coverage.
///
/// `docs/REVIEW-API.md` gives `extraction` and `blocked` as separate event
/// categories, so something has to tell them apart; this is the split, and the
/// client uses it only to word its blocking screen.
fn is_extraction_failure(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::ExtractionFailed
            | ErrorCode::ExtractionIncomplete
            | ErrorCode::CoverageUncovered
            | ErrorCode::CoverageDuplicateClaim
            | ErrorCode::CoverageUnindexed
            | ErrorCode::CoverageUnsupported
    )
}

/// Build the complete wire session view for one snapshot and its projection.
fn session_view(
    identity: &RepositoryIdentity,
    snapshot: &EngineSnapshot,
    projection: &Projection,
) -> wire::SessionView {
    let nodes = projection
        .nodes
        .iter()
        .map(|projected| wire::TreeNode {
            // The *row* parent, not the declared one. The contract promises that
            // every non-root row's parent is itself in `nodes`, and a symbol
            // whose declared parent is outside the projection would break that
            // promise and leave the frontend inventing a row to satisfy it.
            parent_key: projected.parent_key.clone(),
            ..wire::TreeNode::from_node(
                &projected.node,
                wire_presence(projected.presence),
                projected.item_id.clone(),
                projected.has_children,
            )
        })
        .collect();
    let items = snapshot.session.items.iter().map(wire::ReviewItemView::from_item).collect();

    wire::SessionView {
        repository: wire::RepositoryView::from_identity(identity),
        mode: snapshot.session.approval_kind.into(),
        revision: snapshot.session.revision,
        surface_digest: snapshot.session.current_surface_digest.clone(),
        policy: policy_state(snapshot),
        readiness: wire::Readiness::from_core(&snapshot.session.readiness()),
        nodes,
        items,
    }
}

/// Project the policy in force onto the wire.
///
/// Taken from the engine's own `PolicyStatus` rather than inferred from the
/// session's policy digest: a digest says only *which* policy produced this
/// scan, never whether it is the one the last signature bound, and a reviewer
/// looking at an otherwise empty diff has no other way to learn that the policy
/// moved under them.
fn policy_state(snapshot: &EngineSnapshot) -> wire::PolicyState {
    wire::PolicyState {
        digest: snapshot.policy.digest.clone(),
        changed_since_signed: snapshot.policy.changed_since_signed,
        changed_fields: snapshot.policy.changed_fields.clone(),
    }
}

/// Map the projection's presence onto the wire's.
///
/// Two enums on purpose: the projection is pure and the wire is a protocol, and
/// a shared type would let a protocol rename reach into the projection.
fn wire_presence(presence: projection::Presence) -> wire::Presence {
    match presence {
        projection::Presence::Current => wire::Presence::Current,
        projection::Presence::Removed => wire::Presence::Removed,
    }
}

// ---------------------------------------------------------------------------
// Server state
// ---------------------------------------------------------------------------

/// Everything a route handler may reach.
///
/// Holds the engine, the session token, the cached snapshot, and the event
/// sink. Route handlers never touch the engine's mutators directly: they go
/// through [`ServerState::mutate`], which is what keeps the cache, the event
/// stream, and the signing window consistent with each other.
pub struct ServerState {
    /// The only path to `symbol-gate-core`.
    engine: Box<dyn Engine>,
    /// This process's session token. Compared, never rendered.
    token: SessionToken,
    /// The exact origin a mutating request must present.
    origin: String,
    /// The fan-out point for advisory change events.
    events: EventSink,
    /// The current derived view, or `None` when it must be recomputed.
    cache: Mutex<Option<Arc<CachedSnapshot>>>,
    /// Serializes recomputation so a browser opening three requests at once
    /// does not run three scans of the same repository.
    ///
    /// Always taken before `cache`, never after; `cache` is held only long
    /// enough to read or replace an `Arc`.
    refresh: Mutex<()>,
    /// Whether a signing attempt currently holds the session.
    ///
    /// **An approval may not proceed during signing.** `/sign` rescans and
    /// revalidates before the signer is invoked, and a decision landing between
    /// that rescan and the signature would be a decision on an item set the
    /// signature does not cover: either the reviewer believes they approved
    /// something the signature silently excluded, or the rescan discards a
    /// decision made moments earlier and leaves no trace of it.
    ///
    /// A flag rather than a lock, and refusal rather than waiting. The signer
    /// can block for minutes on a hardware key touch, so a mutation queued
    /// behind it would look to the reviewer like a hung browser; and a lock the
    /// signing thread must itself re-enter to run its mandatory rescan would
    /// deadlock. The window is opened by [`ServerState::begin_signing`], which
    /// hands back the only object that may mutate while it is open, and closes
    /// when that object is dropped — including by an unwind.
    ///
    /// The refusal is `not_ready_to_sign`: well-formed, and refused on the
    /// current state's merits, which is exactly what it is.
    signing: Mutex<bool>,
}

impl ServerState {
    /// Assemble the state for one review process.
    fn new(
        engine: Box<dyn Engine>,
        token: SessionToken,
        origin: String,
        events: EventSink,
    ) -> ServerState {
        ServerState {
            engine,
            token,
            origin,
            events,
            cache: Mutex::new(None),
            refresh: Mutex::new(()),
            signing: Mutex::new(false),
        }
    }

    /// The engine every route reads and writes the repository through.
    pub fn engine(&self) -> &dyn Engine {
        self.engine.as_ref()
    }

    /// The exact origin string a mutating request must present.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The fan-out point for advisory change events.
    pub fn events(&self) -> &EventSink {
        &self.events
    }

    /// The cached consistent snapshot, computed on first use.
    ///
    /// Never fails on a blocked engine: the blocking condition is part of the
    /// answer, not an error, because `GET /session` answers it with HTTP 200.
    pub fn snapshot(&self) -> Result<Arc<CachedSnapshot>> {
        if let Some(cached) = self.cached() {
            return Ok(cached);
        }
        let _single_flight = lock(&self.refresh);
        // Another thread may have filled the cache while this one waited.
        if let Some(cached) = self.cached() {
            return Ok(cached);
        }
        Ok(self.replace(CachedSnapshot::build(self.engine())))
    }

    /// Force a fresh scan, replace the cache, and publish a `session` event.
    pub fn rescan(&self) -> Result<Arc<CachedSnapshot>> {
        self.mutate(EventCategory::Rescan, |engine| engine.rescan())
    }

    /// Run one engine mutation, replace the cache, and publish a `session` event.
    ///
    /// The replacement is derived from the snapshot the mutation itself
    /// returned, so the cache describes the state the caller is about to be
    /// told about rather than whatever a second call to the engine would find.
    ///
    /// A failed mutation invalidates the cache without publishing anything. The
    /// failing client already learns of the failure from its own response, and
    /// after a refusal this process no longer knows what the engine holds — the
    /// usual reason for one is that a concurrent writer moved the session — so
    /// it stops asserting the view it had.
    pub fn mutate<F>(&self, category: EventCategory, f: F) -> Result<Arc<CachedSnapshot>>
    where
        F: FnOnce(&dyn Engine) -> Result<EngineSnapshot>,
    {
        self.check_signing_window()?;
        self.mutate_unguarded(category, f)
    }

    /// Open the signing window, excluding review decisions until it closes.
    ///
    /// The returned guard is the only object that may mutate the session while
    /// the window is open, which is what makes `/sign`'s mandatory rescan
    /// possible without also letting an approval through beside it. Dropping it
    /// closes the window; a panic between here and the drop closes it too.
    ///
    /// Fails with `not_ready_to_sign` when a signature is already in flight.
    pub fn begin_signing(&self) -> Result<SigningGuard<'_>> {
        let mut signing = lock(&self.signing);
        if *signing {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                "a signature is already in progress for this review session",
            ));
        }
        *signing = true;
        Ok(SigningGuard { state: self })
    }

    /// Whether a signature currently holds the session.
    pub fn is_signing(&self) -> bool {
        *lock(&self.signing)
    }

    /// Run a mutation without checking the signing window.
    ///
    /// Private, and reachable from outside only through [`SigningGuard`]: the
    /// window's whole purpose is that nothing else can call this while it is
    /// open.
    fn mutate_unguarded<F>(&self, category: EventCategory, f: F) -> Result<Arc<CachedSnapshot>>
    where
        F: FnOnce(&dyn Engine) -> Result<EngineSnapshot>,
    {
        let _single_flight = lock(&self.refresh);
        let snapshot = match f(self.engine()) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.invalidate();
                return Err(error);
            }
        };
        let cached = self.replace(CachedSnapshot::from_snapshot(self.engine(), snapshot));
        // Published outside the recomputation lock: `EventSink::publish` cannot
        // block, but nothing is gained by holding a lock across a fan-out.
        drop(_single_flight);
        self.publish_session(&cached, category);
        Ok(cached)
    }

    /// Drop the cache, rebuild it, and announce the replacement.
    ///
    /// Used after an operation that changed the repository without handing back
    /// a snapshot — a completed signature is the only one — where the engine is
    /// the sole remaining authority on what the session now holds.
    fn refresh_unguarded(&self, category: EventCategory) -> Result<Arc<CachedSnapshot>> {
        self.invalidate();
        let cached = self.snapshot()?;
        self.publish_session(&cached, category);
        Ok(cached)
    }

    /// Refuse a mutation while a signature holds the session.
    fn check_signing_window(&self) -> Result<()> {
        if *lock(&self.signing) {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                "a signature is in progress; this session is being rescanned and revalidated, \
                 so review decisions are refused until it finishes",
            ));
        }
        Ok(())
    }

    /// Reject a mutation whose item digest is not the one the session holds.
    ///
    /// The digest, not the revision, is what an approval binds to: a revision
    /// says only that *something* moved, while a digest says this exact item is
    /// no longer the one the reviewer looked at. The revision is checked too,
    /// by the core, on the way through [`ServerState::mutate`].
    pub fn check_item_digest(
        &self,
        snapshot: &CachedSnapshot,
        item_id: &str,
        digest: &str,
    ) -> Result<()> {
        let item = snapshot.item(item_id)?;
        if item.digest == digest {
            return Ok(());
        }
        Err(Error::new(
            ErrorCode::SessionStale,
            format!(
                "review item {item_id} changed since it was read; refresh the session and \
                 look at the replacement before deciding it"
            ),
        )
        .with_detail(ErrorDetail::Item(item_id.to_string())))
    }

    /// Broadcast one event to every connected browser.
    pub fn publish(&self, event: &Event) {
        self.events.publish(event);
    }

    /// Publish the `session` event for a replacement snapshot.
    ///
    /// A blocked replacement overrides the requested category: the client is
    /// about to be shown a blocking screen, and telling it the change was an
    /// `approval` would be describing work that no longer exists.
    fn publish_session(&self, cached: &CachedSnapshot, category: EventCategory) {
        let category = match cached.blocking_code() {
            None => category,
            Some(code) if is_extraction_failure(code) => EventCategory::Extraction,
            Some(_) => EventCategory::Blocked,
        };
        let payload = SessionEvent { revision: cached.revision(), category: category.as_str() };
        self.publish(&Event::new("session", encode(&payload)));
    }

    /// The cached snapshot, if one is current.
    fn cached(&self) -> Option<Arc<CachedSnapshot>> {
        lock(&self.cache).as_ref().map(Arc::clone)
    }

    /// Install a freshly derived snapshot and hand it back.
    fn replace(&self, cached: CachedSnapshot) -> Arc<CachedSnapshot> {
        let cached = Arc::new(cached);
        *lock(&self.cache) = Some(Arc::clone(&cached));
        cached
    }

    /// Drop the cache so the next read recomputes it.
    fn invalidate(&self) {
        *lock(&self.cache) = None;
    }

    // -----------------------------------------------------------------------
    // Guards
    // -----------------------------------------------------------------------

    /// Reject a request that may not reach a route, or `None` to let it through.
    ///
    /// Order is the contract: version, then authentication, then `Origin` on
    /// mutations. Version first because a client speaking another protocol
    /// should be told that rather than told its credentials are wrong; `Origin`
    /// last because it only matters once the caller is known.
    fn guard(&self, request: &Request) -> Option<Response> {
        self.check_version(request)
            .or_else(|| self.check_auth(request))
            .or_else(|| self.check_origin(request))
    }

    /// A version other than this build's is a hard failure, never a degradation.
    ///
    /// The version normally arrives in `X-Symbol-Gate-Api`. The event stream is
    /// the one exception, and it has to be: `EventSource` cannot set request
    /// headers at all — not `Authorization`, and not this one either — so a
    /// strict header requirement would make the stream unreachable from the
    /// client the contract tells the frontend to use. There it may arrive as
    /// `?api=`, and if it arrives in neither place the request is accepted,
    /// because the path itself names `v1` and an event carries no payload the
    /// client could misrender: `{revision, category}` is an instruction to
    /// refetch, and the refetch is version-checked like everything else.
    fn check_version(&self, request: &Request) -> Option<Response> {
        let presented = request.header(API_VERSION_HEADER).or_else(|| {
            is_event_stream(request).then(|| request.query_param(API_VERSION_PARAM)).flatten()
        });
        match presented {
            Some(value) if value.trim().parse::<u32>() == Ok(API_VERSION) => None,
            None if is_event_stream(request) => None,
            _ => Some(web_error(
                WebErrorCode::IncompatibleVersion,
                &format!(
                    "this review server speaks review API version {API_VERSION}; reload the \
                     page to pick up the matching application"
                ),
            )),
        }
    }

    /// Every API request needs this process's token, compared in constant time.
    ///
    /// The event stream may present it as `?token=` because `EventSource` cannot
    /// send an `Authorization` header. That is the only place a token may appear
    /// in a URL, and it is checked exactly as strictly as the header form.
    fn check_auth(&self, request: &Request) -> Option<Response> {
        let presented = request.bearer_token().or_else(|| {
            is_event_stream(request).then(|| request.query_param(TOKEN_PARAM)).flatten()
        });
        match presented {
            Some(token) if self.token.matches(token) => None,
            // The response says nothing about what was presented: a rejection
            // that echoed the credential would write it into whatever logged it.
            _ => Some(web_error(
                WebErrorCode::Unauthorized,
                "this request carried no valid session token for this review process",
            )),
        }
    }

    /// A mutation must come from this exact origin.
    ///
    /// Whole-string equality. A prefix match would accept
    /// `http://127.0.0.1:8080.attacker.example`, and a missing header is
    /// rejected rather than trusted: a request that declines to say where it
    /// came from has not earned the benefit of the doubt.
    fn check_origin(&self, request: &Request) -> Option<Response> {
        if !request.method.is_mutating() {
            return None;
        }
        match request.header("origin") {
            Some(origin) if origin == self.origin => None,
            _ => Some(web_error(
                WebErrorCode::OriginRejected,
                "a mutating request must come from this review session's own origin",
            )),
        }
    }
}

/// The open signing window, and the only thing that may mutate during it.
///
/// `/sign` must rescan and revalidate before the signer is invoked, so the
/// signing route needs a way through the very exclusion it just established.
/// Making that way an object it has to be holding — rather than a flag it could
/// forget to set, or a lock it would have to re-enter — means no other route can
/// take it by accident and none can be written that does.
///
/// Dropping this closes the window. Nothing else does, so an unwind out of the
/// signing route cannot leave a review session permanently refusing decisions.
pub struct SigningGuard<'a> {
    state: &'a ServerState,
}

impl SigningGuard<'_> {
    /// Rescan inside the signing window, as `/sign` must before it signs.
    ///
    /// Publishes a `session` event with the `rescan` category, because that is
    /// what it is from every other browser's point of view: the item set may
    /// have moved, and they must refetch whether or not a signature follows.
    pub fn rescan(&self) -> Result<Arc<CachedSnapshot>> {
        self.state.mutate_unguarded(EventCategory::Rescan, |engine| engine.rescan())
    }

    /// Rebuild the cache after the signer returned, and announce it.
    ///
    /// A signature replaces the approved surface, so the cached session is a
    /// description of work that no longer exists. Warmed here rather than on
    /// the next request so the refetch this event triggers does not pay for the
    /// rescan.
    pub fn refresh(&self) -> Result<Arc<CachedSnapshot>> {
        self.state.refresh_unguarded(EventCategory::Signing)
    }
}

impl Drop for SigningGuard<'_> {
    fn drop(&mut self) {
        *lock(&self.state.signing) = false;
    }
}

impl fmt::Debug for SigningGuard<'_> {
    /// Names the window, never the state behind it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SigningGuard(open)")
    }
}

impl fmt::Debug for ServerState {
    /// Redacts the token and everything derived from the repository.
    ///
    /// Written by hand so that deriving `Debug` later — which would print the
    /// engine, the cache, and every summary in the session — is a deliberate
    /// act rather than an accident.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerState")
            .field("origin", &self.origin)
            .field("token", &self.token)
            .field("streams", &self.events.subscriber_count())
            .finish_non_exhaustive()
    }
}

/// Take a mutex, recovering from a panicked holder rather than poisoning.
///
/// A thread that panicked while holding the cache lock left an `Option`, not a
/// half-written snapshot, and refusing to serve the rest of the session over it
/// would turn one panic into a dead review process.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether this request is the one route that may authenticate by query.
fn is_event_stream(request: &Request) -> bool {
    request.method == Method::Get && request.path == EVENTS_PATH
}

/// Whether a path belongs to the guarded API namespace.
fn is_api_path(path: &str) -> bool {
    path == API_PREFIX || path.starts_with("/api/")
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

/// The status a wire error code is returned with.
///
/// Both wire modules answer in numbers, and this is the one place they become
/// a status. An unrecognized number is a bug on this side, so it becomes 500
/// rather than a plausible-looking 400.
fn status_for(code: u16) -> Status {
    match code {
        200 => Status::Ok,
        400 => Status::BadRequest,
        401 => Status::Unauthorized,
        403 => Status::Forbidden,
        404 => Status::NotFound,
        405 => Status::MethodNotAllowed,
        409 => Status::Conflict,
        413 => Status::PayloadTooLarge,
        422 => Status::UnprocessableContent,
        502 => Status::BadGateway,
        503 => Status::ServiceUnavailable,
        _ => Status::InternalServerError,
    }
}

/// Render an already-built error envelope.
fn error_response(status: u16, body: &wire::ErrorResponse) -> Response {
    let encoded = serde_json::to_vec(body).unwrap_or_else(|_| {
        // Cannot happen for these types, and if it somehow did, an unshaped 500
        // body would be worse than a shaped one the client can still parse.
        br#"{"schema_version":1,"api_version":1,"error":{"code":"internal","message":"the review server could not render this failure","details":[]}}"#
            .to_vec()
    });
    Response::json(status_for(status), encoded)
}

/// The envelope for a failure this layer classified itself.
fn web_error(code: WebErrorCode, message: &str) -> Response {
    let (status, body) = wire::ErrorResponse::from_web(code, message);
    error_response(status, &body)
}

/// The envelope for a core failure that escaped a route.
fn core_error(error: &Error) -> Response {
    let (status, body) = wire::ErrorResponse::from_core(error);
    error_response(status, &body)
}

/// Add the security headers every response carries, without overriding one a
/// builder already set.
fn harden(mut response: Response) -> Response {
    for (name, value) in [("X-Content-Type-Options", "nosniff"), ("Referrer-Policy", "no-referrer")]
    {
        response.headers.entry(name.to_string()).or_insert_with(|| value.to_string());
    }
    response
}

/// Serve one static asset, or answer that there is none.
///
/// No token is required: the shell has to load before any JavaScript exists to
/// present one. The bundle is the application, not review work — it holds no
/// symbol, no decision, and no repository content — and the token still guards
/// every byte of the API the shell then calls.
fn static_response(request: &Request) -> Response {
    if !matches!(request.method, Method::Get | Method::Head) {
        return Response::new(Status::MethodNotAllowed).header("Allow", "GET, HEAD");
    }
    match assets::get(&request.path) {
        Some(asset) => assets::response(asset, request.header("if-none-match")),
        // A fixed body: echoing the requested path would reflect client-chosen
        // text back into a response.
        None => Response::with_body(
            Status::NotFound,
            "text/plain; charset=utf-8",
            b"not found\n".to_vec(),
        )
        .header("Cache-Control", "no-store"),
    }
}

/// The application logic behind the loopback listener.
struct ReviewHandler {
    state: Arc<ServerState>,
}

impl Handler for ReviewHandler {
    /// Guard, then route, then harden — in that order, for every request.
    fn handle(&self, request: &Request) -> Result<Outcome> {
        if !is_api_path(&request.path) {
            return Ok(Outcome::Respond(harden(static_response(request))));
        }
        if let Some(rejection) = self.state.guard(request) {
            return Ok(Outcome::Respond(harden(rejection)));
        }
        match crate::api::route(&self.state, request) {
            Ok(Outcome::Respond(response)) => Ok(Outcome::Respond(harden(response))),
            Ok(stream) => Ok(stream),
            // A route that returned `Err` gets its error shaped here rather than
            // reaching the transport, which answers a handler error with a bare
            // 500 the browser cannot act on.
            Err(error) => Ok(Outcome::Respond(harden(core_error(&error)))),
        }
    }
}

// ---------------------------------------------------------------------------
// The bound server
// ---------------------------------------------------------------------------

/// A bound review server with its engine, token, and event sink.
pub struct ReviewServer {
    server: Server,
    state: Arc<ServerState>,
    /// The review URL, token fragment included.
    ///
    /// The one string in this process that holds the token in renderable form.
    /// Private, never logged, and absent from `Debug`.
    url: String,
}

impl ReviewServer {
    /// Bind the loopback listener and mint this process's session token.
    ///
    /// Prints the review URL to stdout and, unless disabled, opens the platform
    /// browser at it.
    pub fn bind(engine: Box<dyn Engine>, options: &ReviewServerOptions) -> Result<ReviewServer> {
        ReviewServer::bind_inner(engine, options, true)
    }

    /// Bind, optionally announcing the session.
    ///
    /// Tests bind without announcing: printing a session token to a captured
    /// test log is exactly the leak the rest of this module exists to prevent.
    fn bind_inner(
        engine: Box<dyn Engine>,
        options: &ReviewServerOptions,
        announce: bool,
    ) -> Result<ReviewServer> {
        let token = SessionToken::generate()?;
        let config = ServerConfig { port: options.port, ..ServerConfig::default() };
        let max_streams = config.max_streams;
        let server = Server::bind(config)?;
        // Read back from the listener rather than from the options: with an
        // ephemeral port the kernel chose, and the origin every mutation is
        // compared against must be the port that is actually bound.
        let origin = server.origin();
        let url = format!("{origin}/#t={}", token.as_str());
        let state = Arc::new(ServerState::new(
            engine,
            token,
            origin,
            EventSink::with_max_streams(max_streams),
        ));

        if announce {
            // stdout, alone on its line and with nothing beside it: this is how
            // a reviewer whose browser did not open joins the session by hand.
            println!("{url}");
            if options.open_browser {
                if let Err(error) = browser::open(&url) {
                    // Never fatal. A reviewer who opens the printed URL by hand
                    // gets exactly the same session, so failing here would
                    // discard a working review over a missing launcher. The
                    // note goes to stderr, sanitized, and without the URL.
                    eprintln!(
                        "could not open a browser automatically: {}",
                        wire::sanitize_message(&error.message)
                    );
                }
            }
        }

        Ok(ReviewServer { server, state, url })
    }

    /// Bind without printing or opening anything, and hand back the token.
    ///
    /// For the contract suite, which has to drive the complete HTTP surface
    /// from outside the process — the guards, the routes, and the redaction are
    /// only worth what an end-to-end request proves about them.
    ///
    /// `#[doc(hidden)]` rather than `#[cfg(test)]`: an integration test in
    /// `tests/` links this crate as an ordinary dependency, where `cfg(test)`
    /// is false. Returning the token is exactly what production must never do,
    /// which is why this is the one function that does it and why it says so.
    #[doc(hidden)]
    pub fn bind_for_test(
        engine: Box<dyn Engine>,
        options: &ReviewServerOptions,
    ) -> Result<(ReviewServer, String)> {
        let server = ReviewServer::bind_inner(engine, options, false)?;
        let token = server
            .url
            .rsplit_once("#t=")
            .map(|(_, token)| token.to_string())
            .ok_or_else(|| {
                Error::new(ErrorCode::Io, "the review URL carried no session token")
            })?;
        Ok((server, token))
    }

    /// The address actually bound, including the resolved ephemeral port.
    pub fn local_addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    /// The origin a mutating request must present.
    pub fn origin(&self) -> &str {
        self.state.origin()
    }

    /// A handle that stops this server from another thread.
    ///
    /// Taken before [`ReviewServer::run`] consumes the server; no signal handler
    /// is installed here, because the process owner decides what a signal means.
    pub fn handle(&self) -> ServerHandle {
        self.server.handle()
    }

    /// Serve until the process is interrupted.
    ///
    /// The token and every stream it authorized die with the values dropped
    /// here: nothing was written to disk, to the environment, or to a cookie,
    /// so there is nothing left to invalidate.
    pub fn run(self) -> Result<()> {
        let ReviewServer { server, state, url } = self;
        drop(url);
        server.run(Box::new(ReviewHandler { state }))
    }
}

impl fmt::Debug for ReviewServer {
    /// Redacts the review URL, which carries the token in its fragment.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReviewServer")
            .field("local_addr", &self.server.local_addr())
            .field("url", &"<redacted>")
            .finish_non_exhaustive()
    }
}
