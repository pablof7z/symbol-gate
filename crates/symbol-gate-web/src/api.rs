//! Route handlers for the versioned review API.
//!
//! This module is the exact surface the browser is allowed to reach: the table
//! in `docs/REVIEW-API.md` § Endpoints and nothing else. An unknown path under
//! `/api/` is [`WebErrorCode::NotFound`] rather than a fallthrough, and a known
//! path with the wrong method is `405`, so a route that was never designed
//! cannot be reached by guessing at one that was.
//!
//! # What this module does not do
//!
//! The API version check belongs to [`crate::state`] and has already run by
//! the time [`route`] is called. There is no request-level authentication or
//! `Origin` check anywhere in this process — loopback binding is this
//! product's entire access-control story, see `docs/REVIEW-API.md` §
//! Transport. This module assumes a version-matched request and concerns
//! itself with what that request is allowed to *mean*.
//!
//! # Two invariants worth stating plainly
//!
//! **Nothing is written on a stale request.** Every item mutation checks the
//! session revision and the exact item digest *before* the engine is asked for
//! anything. Checking afterwards would mean the decision had already been
//! applied to a session the reviewer never looked at, and no undo restores the
//! reviewer's ignorance of that.
//!
//! **Nothing reaches the browser unredacted.** Every message on the wire is
//! built by a [`crate::wire`] constructor that runs it through
//! [`sanitize_message`], which collapses it to one bounded line and replaces
//! every absolute filesystem path with [`crate::wire::REDACTED_PATH`]. This
//! module never formats a string into a response body by hand. A signer's
//! stderr, a serde parse failure, and an `Error::io` message all carry absolute
//! paths, and all three can reach a route.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use symbol_gate_core::review::ReviewSession;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::CanonicalNode;
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::http::{Event, Method, Outcome, Request, Response, Status};
use crate::state::{CachedSnapshot, EventCategory, ServerState};
use crate::wire::{
    sanitize_message, AncestorView, ErrorResponse, FeedbackMutation, ItemMutation, LabelMutation,
    MutationResult, NoteView, NotesSave, Preset, PresetsResponse, PresetsSave, Readiness,
    RescanRequest, SessionMode, SessionResponse, SignRequest, SignResult, SymbolKey, SymbolSource,
    SymbolView, WebErrorCode,
};
use crate::{API_VERSION, SCHEMA_VERSION};

/// The path prefix every route in this module lives under.
pub const API_PREFIX: &str = "/api/v1";

/// Largest JSON body an ordinary API route accepts, in bytes.
///
/// Well above any legitimate request — the largest is a label set — and far
/// below the transport's own limit, so a body that is merely enormous is
/// refused by the route that knows what it should contain rather than by the
/// socket reader that does not.
pub const MAX_JSON_BODY: usize = 64 * 1024;

/// Largest body `POST /notes/save` accepts, in bytes.
///
/// Separate and larger because a note is prose a human wrote and may
/// legitimately be long, where every other body is a handful of identifiers.
pub const MAX_NOTE_BODY: usize = 1024 * 1024;

/// Largest body `POST /sign` accepts, in bytes.
///
/// The signed event carries the reviewed material verbatim — one entry per
/// approved symbol — so it is the one body whose size scales with the
/// repository. Measured against `fixtures/large-surface.json.gz`: 2,980
/// approved entries serialize to 970 KiB, about 333 bytes each. A *baseline*
/// approves every symbol, so that fixture's 41,153 would be roughly 13 MiB, and
/// a limit of 16 MiB would leave a large repository's first approval a few
/// percent from being refused.
///
/// Deliberately not a reason to sign a digest instead. A limit that made the
/// material too big to send would be a limit that made blind signing mandatory,
/// which is the thing this endpoint exists to stop, so it is set well clear of
/// any repository anyone has measured rather than snugly above one.
pub const MAX_SIGN_BODY: usize = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Route one authenticated, same-origin, version-matched API request.
///
/// Never returns `Err`. [`crate::http::Handler`] treats an `Err` as a handler
/// bug and answers it with a bare `500`, so every condition this module can
/// reach — including every core failure — is rendered as a response with a
/// stable code instead. The `Result` is kept only so the signature matches what
/// a handler must return.
pub fn route(state: &ServerState, request: &Request) -> Result<Outcome> {
    match resolve(&request.path, request.method) {
        Resolution::Handle(route) => Ok(dispatch(state, request, route)),
        Resolution::NotFound => Ok(respond(web_error(
            WebErrorCode::NotFound,
            "no such API route",
        ))),
        Resolution::MethodNotAllowed(allowed) => {
            let (_, envelope) = ErrorResponse::from_web(
                WebErrorCode::BadRequest,
                "that route does not accept this method",
            );
            Ok(respond(
                encode(Status::MethodNotAllowed, &envelope)
                    .header("Allow", allowed_header(allowed)),
            ))
        }
    }
}

/// Dispatch to the one handler a resolved route names.
fn dispatch(state: &ServerState, request: &Request, route: Route) -> Outcome {
    match route {
        Route::Session => respond(get_session(state)),
        Route::Symbol => respond(get_symbol(state, request)),
        Route::Approve => respond(item_mutation(state, request, ItemAction::Approve)),
        Route::Unapprove => respond(item_mutation(state, request, ItemAction::Unapprove)),
        Route::Feedback => respond(post_feedback(state, request)),
        Route::FeedbackClear => respond(item_mutation(state, request, ItemAction::ClearFeedback)),
        Route::Notes => respond(get_note(state, request)),
        Route::NotesSave => respond(post_note(state, request)),
        Route::LabelsSet => respond(post_labels(state, request)),
        Route::Presets => respond(get_presets(state)),
        Route::PresetsSave => respond(post_presets(state, request)),
        Route::Rescan => respond(post_rescan(state, request)),
        Route::Sign => respond(post_sign(state, request)),
        Route::Events => open_events(state),
    }
}

/// Wrap a finished response as an outcome.
fn respond(response: Response) -> Outcome {
    Outcome::Respond(response)
}

// ---------------------------------------------------------------------------
// The route table
// ---------------------------------------------------------------------------

/// Every route the browser may reach, one per row of `docs/REVIEW-API.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// `GET /session`
    Session,
    /// `GET /symbol`
    Symbol,
    /// `POST /items/approve`
    Approve,
    /// `POST /items/unapprove`
    Unapprove,
    /// `POST /items/feedback`
    Feedback,
    /// `POST /items/feedback/clear`
    FeedbackClear,
    /// `GET /notes`
    Notes,
    /// `POST /notes/save`
    NotesSave,
    /// `POST /labels/set`
    LabelsSet,
    /// `GET /presets`
    Presets,
    /// `POST /presets/save`
    PresetsSave,
    /// `POST /rescan`
    Rescan,
    /// `POST /sign`
    Sign,
    /// `GET /events`
    Events,
}

impl Route {
    /// The route named by a path tail, or `None` when there is no such route.
    ///
    /// An exhaustive literal table rather than a prefix scheme: a route that
    /// does not appear here by name does not exist, and no future path shape
    /// can accidentally resolve to a handler.
    fn parse(tail: &str) -> Option<Route> {
        match tail {
            "/session" => Some(Route::Session),
            "/symbol" => Some(Route::Symbol),
            "/items/approve" => Some(Route::Approve),
            "/items/unapprove" => Some(Route::Unapprove),
            "/items/feedback" => Some(Route::Feedback),
            "/items/feedback/clear" => Some(Route::FeedbackClear),
            "/notes" => Some(Route::Notes),
            "/notes/save" => Some(Route::NotesSave),
            "/labels/set" => Some(Route::LabelsSet),
            "/presets" => Some(Route::Presets),
            "/presets/save" => Some(Route::PresetsSave),
            "/rescan" => Some(Route::Rescan),
            "/sign" => Some(Route::Sign),
            "/events" => Some(Route::Events),
            _ => None,
        }
    }

    /// The one method this route answers.
    fn method(self) -> Method {
        match self {
            Route::Session
            | Route::Symbol
            | Route::Notes
            | Route::Presets
            | Route::Events => Method::Get,
            Route::Approve
            | Route::Unapprove
            | Route::Feedback
            | Route::FeedbackClear
            | Route::NotesSave
            | Route::LabelsSet
            | Route::PresetsSave
            | Route::Rescan
            | Route::Sign => Method::Post,
        }
    }

    /// The body limit this route enforces before parsing.
    fn body_limit(self) -> usize {
        match self {
            Route::NotesSave => MAX_NOTE_BODY,
            Route::Sign => MAX_SIGN_BODY,
            _ => MAX_JSON_BODY,
        }
    }
}

/// What routing decided about one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolution {
    /// A route accepted the request.
    Handle(Route),
    /// No route claims this path.
    NotFound,
    /// A route claims this path but not this method.
    MethodNotAllowed(Method),
}

/// Resolve one path and method against the route table.
fn resolve(path: &str, method: Method) -> Resolution {
    let Some(tail) = path.strip_prefix(API_PREFIX) else {
        return Resolution::NotFound;
    };
    let Some(route) = Route::parse(tail) else {
        return Resolution::NotFound;
    };
    let allowed = route.method();
    // `HEAD` is a `GET` whose body the transport suppresses, so it is honest on
    // any read route. Not on the event stream: that outcome hands the socket to
    // a stream thread, and there is no body left for the transport to suppress.
    let head_is_fine =
        method == Method::Head && allowed == Method::Get && route != Route::Events;
    if method == allowed || head_is_fine {
        Resolution::Handle(route)
    } else {
        Resolution::MethodNotAllowed(allowed)
    }
}

/// The `Allow` header value for a route that accepts one method.
fn allowed_header(method: Method) -> &'static str {
    match method {
        Method::Get => "GET, HEAD",
        Method::Post => "POST",
        Method::Head => "HEAD",
        Method::Options => "OPTIONS",
    }
}

// ---------------------------------------------------------------------------
// GET /session
// ---------------------------------------------------------------------------

/// `GET /session` — the complete review surface, or the one blocking screen.
///
/// Always `200`. `blocked` is an application state, not a transport error, and
/// this route has exactly two honest answers: a complete session, or a named
/// reason there is none. There is no third answer that shows a partial tree.
///
/// Every core failure lands in the second answer, whatever its code. The
/// alternative — a transport error for some codes and a blocking screen for
/// others — would give the reviewer a dead page for precisely the failures
/// nobody anticipated, which are the ones most worth naming on screen.
fn get_session(state: &ServerState) -> Response {
    match state.snapshot() {
        Ok(cached) => match cached.blocking() {
            None => match cached.ready() {
                Ok(ready) => {
                    encode(Status::Ok, &SessionResponse::ready(ready.session_view.clone()))
                }
                Err(err) => core_error(&err),
            },
            Some(blocking) => encode(
                Status::Ok,
                &SessionResponse::Blocked {
                    schema_version: SCHEMA_VERSION,
                    api_version: API_VERSION,
                    blocking: blocking.clone(),
                },
            ),
        },
        Err(err) => encode(
            Status::Ok,
            &SessionResponse::blocked(err.code, &err.message, remedy_for(err.code)),
        ),
    }
}

/// A runnable command that clears a blocking condition, when one exists.
///
/// Only commands this workspace's CLI actually defines. A remedy the reviewer
/// cannot run is worse than none: it sends them looking for a subcommand that
/// was never written.
fn remedy_for(code: ErrorCode) -> Option<String> {
    let command = match code {
        ErrorCode::NotInitialized => "symbol-gate init",
        ErrorCode::SessionMissing => "symbol-gate review start",
        ErrorCode::TrustedKeyMissing => "symbol-gate trust add",
        ErrorCode::NoBaseline => "symbol-gate review sign",
        // `scan` reproduces the failure with the per-symbol detail the blocking
        // screen has no room for, which is the reviewer's actual next step.
        ErrorCode::ExtractionFailed
        | ErrorCode::ExtractionIncomplete
        | ErrorCode::CoverageUncovered
        | ErrorCode::CoverageDuplicateClaim
        | ErrorCode::CoverageUnindexed
        | ErrorCode::CoverageUnsupported => "symbol-gate scan",
        _ => return None,
    };
    Some(command.to_string())
}

// ---------------------------------------------------------------------------
// GET /symbol
// ---------------------------------------------------------------------------

/// `GET /symbol?key=…` — one symbol by canonical key, for type navigation.
///
/// A key in neither surface is `404` carrying no symbol information at all.
/// Synthesizing a plausible shell for an unknown key would put a row on the
/// reviewer's screen that no extractor ever produced.
fn get_symbol(state: &ServerState, request: &Request) -> Response {
    let key = match require_key(request) {
        Ok(key) => key,
        Err(response) => return response,
    };
    let cached = match require_session(state) {
        Ok(cached) => cached,
        Err(response) => return response,
    };
    let ready = match cached.ready() {
        Ok(ready) => ready,
        Err(err) => return core_error(&err),
    };

    let snapshot = &ready.snapshot;
    let (node, surface, source) = match locate_symbol(&key, &snapshot.current, snapshot.approved.as_ref())
    {
        Some(found) => found,
        None => {
            return web_error_with_detail(
                WebErrorCode::NotFound,
                "no symbol with that canonical key in the current or approved surface",
                ErrorDetail::Symbol(key.to_string()),
            )
        }
    };

    let ancestors = surface
        .ancestors_of(&key)
        .into_iter()
        .map(|ancestor| AncestorView {
            key: ancestor.key.clone(),
            name: ancestor.name.clone(),
            kind: ancestor.kind,
        })
        .collect();

    // Taken from the session rather than from the projection: a symbol under
    // review has an item whether or not the tree happens to show it, and
    // `in_projection` is the separate question of where to put the selection.
    let item_id = snapshot
        .session
        .items
        .iter()
        .find(|item| item.symbol_key == key)
        .map(|item| item.id.clone());

    let view = SymbolView::from_node(
        node,
        ancestors,
        source,
        ready.projection.contains_key(&key),
        item_id,
    );
    encode(Status::Ok, &view)
}

/// Find a key in the current surface, then the approved one.
///
/// Current first: a symbol that still exists is described as it is now, and the
/// approved surface answers only for symbols that are gone.
fn locate_symbol<'a>(
    key: &SymbolKey,
    current: &'a Surface,
    approved: Option<&'a Surface>,
) -> Option<(&'a CanonicalNode, &'a Surface, SymbolSource)> {
    if let Some(node) = current.get(key) {
        return Some((node, current, SymbolSource::Current));
    }
    let approved = approved?;
    approved.get(key).map(|node| (node, approved, SymbolSource::Approved))
}

// ---------------------------------------------------------------------------
// Item mutations
// ---------------------------------------------------------------------------

/// The three item mutations that carry no payload beyond their target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemAction {
    /// `POST /items/approve`
    Approve,
    /// `POST /items/unapprove`
    Unapprove,
    /// `POST /items/feedback/clear`
    ClearFeedback,
}

impl ItemAction {
    /// The event category this action publishes under.
    fn category(self) -> EventCategory {
        match self {
            ItemAction::Approve | ItemAction::Unapprove => EventCategory::Approval,
            ItemAction::ClearFeedback => EventCategory::Feedback,
        }
    }
}

/// `POST /items/{approve,unapprove,feedback/clear}` — one item, exactly.
///
/// Exactly one item digest moves. Nothing here can address a parent, a child, a
/// sibling, a label peer, or a referenced type, because the only identifier it
/// accepts is a single `item_id` and the only engine calls it can make take one.
fn item_mutation(state: &ServerState, request: &Request, action: ItemAction) -> Response {
    let body: ItemMutation = match parse_body(request, Route::Approve.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let cached = match require_session(state) {
        Ok(cached) => cached,
        Err(response) => return response,
    };
    let ready = match cached.ready() {
        Ok(ready) => ready,
        Err(err) => return core_error(&err),
    };
    if let Err(err) =
        ensure_exact(&ready.snapshot.session, body.session_revision, &body.item_id, &body.item_digest)
    {
        return core_error(&err);
    }

    let revision = ready.snapshot.session.revision;
    let item_id = body.item_id.clone();
    let outcome = state.mutate(action.category(), move |engine| match action {
        ItemAction::Approve => engine.approve(&item_id, revision),
        ItemAction::Unapprove => engine.unapprove(&item_id, revision),
        ItemAction::ClearFeedback => engine.clear_feedback(&item_id, revision),
    });
    mutation_response(outcome, &body.item_id)
}

/// `POST /items/feedback` — attach the reviewer's own words to one item.
fn post_feedback(state: &ServerState, request: &Request) -> Response {
    let body: FeedbackMutation = match parse_body(request, Route::Feedback.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let cached = match require_session(state) {
        Ok(cached) => cached,
        Err(response) => return response,
    };
    let ready = match cached.ready() {
        Ok(ready) => ready,
        Err(err) => return core_error(&err),
    };
    if let Err(err) =
        ensure_exact(&ready.snapshot.session, body.session_revision, &body.item_id, &body.item_digest)
    {
        return core_error(&err);
    }

    let revision = ready.snapshot.session.revision;
    let item_id = body.item_id.clone();
    let message = body.message.clone();
    let outcome = state
        .mutate(EventCategory::Feedback, move |engine| engine.request_feedback(&item_id, &message, revision));
    mutation_response(outcome, &body.item_id)
}

/// Render the authoritative replacement row a single-item mutation produced.
fn mutation_response(outcome: Result<Arc<CachedSnapshot>>, item_id: &str) -> Response {
    let updated = match outcome {
        Ok(updated) => updated,
        Err(err) => return core_error(&err),
    };
    match updated.item(item_id) {
        Ok(item) => encode(
            Status::Ok,
            &MutationResult::item(updated.revision(), item.clone()),
        ),
        // The engine accepted the mutation and then did not return the item it
        // applied it to. Reported rather than papered over with an empty row.
        Err(_) => core_error(
            &Error::new(
                ErrorCode::ItemNotFound,
                "the mutation succeeded but its item is absent from the resulting session",
            )
            .with_detail(ErrorDetail::Item(item_id.to_string())),
        ),
    }
}

/// Refuse a mutation that does not name the exact session and item under review.
///
/// Both halves, before the engine is reached. `ReviewSession::ensure_revision`
/// is the core's own comparison, so a stale write is refused with the core's
/// wording rather than a web-layer imitation of it.
fn ensure_exact(
    session: &ReviewSession,
    session_revision: u64,
    item_id: &str,
    item_digest: &str,
) -> Result<()> {
    session.ensure_revision(Some(session_revision))?;

    let Some(item) = session.item(item_id) else {
        // Reached only with a current revision, so the id names nothing rather
        // than naming something the caller is too old to see.
        return Err(Error::new(
            ErrorCode::ItemNotFound,
            format!("no review item {item_id} in the current session"),
        )
        .with_detail(ErrorDetail::Item(item_id.to_string())));
    };
    if item.digest != item_digest {
        return Err(Error::new(
            ErrorCode::SessionStale,
            format!(
                "review item {item_id} is at digest {} but the caller decided on {item_digest}; \
                 re-read the session and decide again",
                item.digest
            ),
        )
        .with_detail(ErrorDetail::Item(item_id.to_string())));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

/// `GET /notes?key=…` — one symbol's Markdown note and its revision.
fn get_note(state: &ServerState, request: &Request) -> Response {
    let key = match require_key(request) {
        Ok(key) => key,
        Err(response) => return response,
    };
    match state.engine().note(&key) {
        Ok(note) => encode(Status::Ok, &NoteView::from_note(&note)),
        Err(err) => core_error(&err),
    }
}

/// `POST /notes/save` — a conditional write against the revision that was read.
///
/// The engine compares `base_revision` against the file's current digest and
/// refuses a mismatch with `note_stale`, leaving the stored bytes untouched.
/// The web layer does not second-guess that comparison: it holds no copy of the
/// file, and a check here would race the one that matters.
fn post_note(state: &ServerState, request: &Request) -> Response {
    let body: NotesSave = match parse_body(request, Route::NotesSave.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    match state.engine().write_note(&body.symbol_key, &body.body, body.base_revision.as_deref()) {
        Ok(note) => {
            publish_note(state, &note.symbol_key, note.content_digest.clone());
            encode(Status::Ok, &NoteView::from_note(&note))
        }
        Err(err) => core_error(&err),
    }
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

/// `POST /labels/set` — replace one symbol's labels through the core.
///
/// Labels are canonical content, so this regenerates the surface and the whole
/// projection changes. The response says `session_replaced` and carries the new
/// revision; it never claims the revision the caller sent is still current.
fn post_labels(state: &ServerState, request: &Request) -> Response {
    let body: LabelMutation = match parse_body(request, Route::LabelsSet.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let cached = match require_session(state) {
        Ok(cached) => cached,
        Err(response) => return response,
    };
    let ready = match cached.ready() {
        Ok(ready) => ready,
        Err(err) => return core_error(&err),
    };
    if let Err(err) = ready.snapshot.session.ensure_revision(Some(body.session_revision)) {
        return core_error(&err);
    }

    let symbol_key = body.symbol_key.clone();
    let values = body.values.clone();
    match state.mutate(EventCategory::Labels, move |engine| engine.set_labels(&symbol_key, &values)) {
        Ok(updated) => encode(
            Status::Ok,
            &MutationResult::replaced(updated.revision()),
        ),
        Err(err) => core_error(&err),
    }
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

/// `GET /presets` — the reviewer's user-local feedback presets.
///
/// User-local by construction. Presets never enter the repository, the policy,
/// the review session, or the signed surface, so no preset route touches a
/// snapshot or publishes a session event.
fn get_presets(state: &ServerState) -> Response {
    match state.engine().presets() {
        Ok(presets) => encode(Status::Ok, &PresetsResponse::from_core(&presets)),
        Err(err) => core_error(&err),
    }
}

/// `POST /presets/save` — replace the reviewer's preset set wholesale.
fn post_presets(state: &ServerState, request: &Request) -> Response {
    let body: PresetsSave = match parse_body(request, Route::PresetsSave.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let presets: Vec<_> = body.presets.into_iter().map(Preset::into_core).collect();
    match state.engine().save_presets(&presets) {
        Ok(saved) => encode(Status::Ok, &PresetsResponse::from_core(&saved)),
        Err(err) => core_error(&err),
    }
}

// ---------------------------------------------------------------------------
// Rescan
// ---------------------------------------------------------------------------

/// `POST /rescan` — re-extract, re-derive, and replace the whole projection.
fn post_rescan(state: &ServerState, request: &Request) -> Response {
    if let Err(response) = parse_rescan(request) {
        return response;
    }
    match state.mutate(EventCategory::Rescan, |engine| engine.rescan()) {
        Ok(updated) => encode(
            Status::Ok,
            &MutationResult::replaced(updated.revision()),
        ),
        Err(err) => core_error(&err),
    }
}

/// Accept `POST /rescan`'s argument-free body.
///
/// An absent body is accepted as well as `{}`: the request carries no
/// arguments, so refusing it over the difference between zero bytes and two
/// would be a rule about framing rather than about meaning.
fn parse_rescan(request: &Request) -> std::result::Result<RescanRequest, Response> {
    if request.body.iter().all(u8::is_ascii_whitespace) {
        return Ok(RescanRequest::default());
    }
    parse_body(request, Route::Rescan.body_limit())
}

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------

/// `POST /sign` — the one signing request, with a mandatory rescan.
///
/// The reviewer has already signed by the time this arrives. Their extension
/// showed them the approval statement — the actual symbols, names, kinds,
/// declaration shapes, and descriptions they approved — and they committed a key
/// to those exact bytes. So this route's job is not to hand anything out and
/// check it comes back; it is to decide whether what they signed is what this
/// repository contains.
///
/// The order is the whole point, so it is stated here rather than left to be
/// read out of the branches:
///
/// 1. the caller's session revision must be current;
/// 2. `accept_baseline` and `accept_policy_change` are checked against the
///    snapshot the reviewer actually looked at, because that is the snapshot
///    they were consenting about;
/// 3. only then is the surface rescanned;
/// 4. if the rescan moved the item set, the answer is `session_stale` and the
///    engine is never asked to store anything — the reviewer signed material
///    derived from work that no longer exists, and the page must re-read;
/// 5. if readiness refuses, the answer is `blocked`;
/// 6. only then does the engine check the signature and the material, and store.
fn post_sign(state: &ServerState, request: &Request) -> Response {
    let body: SignRequest = match parse_body(request, Route::Sign.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let cached = match require_session(state) {
        Ok(cached) => cached,
        Err(response) => return response,
    };
    let ready = match cached.ready() {
        Ok(ready) => ready,
        Err(err) => return core_error(&err),
    };

    // A revision mismatch is the same refusal every other revisioned route
    // makes, with the same remedy, so it is the same 409 rather than a fourth
    // `SignResult` state that means "refetch".
    if let Err(err) = ready.snapshot.session.ensure_revision(Some(body.session_revision)) {
        return core_error(&err);
    }

    // Both consents are read from the engine snapshot rather than from the
    // browser-facing view built beside it: they gate a signature, so they take
    // the shortest path from the engine that knows the answer.
    let mode = SessionMode::from(ready.snapshot.session.approval_kind);
    if mode == SessionMode::Baseline && !body.accept_baseline {
        return encode(
            Status::Ok,
            &SignResult::blocked(
                readiness_of(&ready.snapshot.session),
                "this repository has no signed surface yet; adopting the current one as the \
                 baseline needs an explicit confirmation",
            ),
        );
    }
    if ready.snapshot.policy.changed_since_signed && !body.accept_policy_change {
        return encode(
            Status::Ok,
            &SignResult::blocked(
                readiness_of(&ready.snapshot.session),
                "the extraction policy changed since the last signature; a signature binds the \
                 policy, so accepting that change needs an explicit confirmation",
            ),
        );
    }

    // Everything from here on is an attempt, and every exit reports its end.
    publish_signing(state, "started", "rescanning before storing the approval");

    let reviewed = digest_set(&ready.snapshot.session);
    let rescanned = match state.mutate(EventCategory::Rescan, |engine| engine.rescan()) {
        Ok(rescanned) => rescanned,
        Err(err) => {
            publish_signing(state, "failed", &err.message);
            return core_error(&err);
        }
    };
    if let Some(blocking) = rescanned.blocking() {
        publish_signing(state, "failed", &blocking.message);
        return blocking_error(&blocking.code, &blocking.message);
    }
    let fresh = match rescanned.ready() {
        Ok(ready) => ready,
        Err(err) => {
            publish_signing(state, "failed", &err.message);
            return core_error(&err);
        }
    };

    if digest_set(&fresh.snapshot.session) != reviewed {
        publish_signing(state, "failed", "the reviewed work changed during the pre-sign rescan");
        // The same 409 a stale approve gets, for the same reason: the client's
        // view is out of date and the page has to re-read. Nothing was stored,
        // and every decision the rescan could carry over has been carried over.
        return core_error(&Error::new(
            ErrorCode::SessionStale,
            "the source changed since it was reviewed; the session has been refreshed, review \
             it again before signing",
        ));
    }

    let readiness = readiness_of(&fresh.snapshot.session);
    if !readiness.ready {
        let message = readiness
            .blocking_reason
            .clone()
            .unwrap_or_else(|| "the session is not ready to sign".to_string());
        publish_signing(state, "failed", &message);
        return encode(Status::Ok, &SignResult::blocked(readiness, &message));
    }

    // The event was signed by a person this process never spoke to, over
    // material this process never issued. The engine checks the signature, the
    // repository tag, and then the material itself against a scan taken after
    // the signature arrived.
    let event = body.event.into_engine();
    match state.engine().sign(&event, body.accept_baseline, body.accept_policy_change) {
        Ok(outcome) => {
            // The approval moved the signed surface, so the cached session now
            // describes work that no longer exists.
            let revision = match state.mutate(EventCategory::Signing, |engine| engine.snapshot()) {
                Ok(signed) => signed.revision(),
                // The approval was stored. Failing to re-read afterwards is not
                // a reason to report that it was not.
                Err(_) => body.session_revision,
            };
            publish_signing(state, "succeeded", "the surface was signed");
            encode(Status::Ok, &SignResult::signed(&outcome, revision))
        }
        Err(err) => {
            publish_signing(state, "failed", &err.message);
            encode(Status::Ok, &sign_failure(&err, &readiness))
        }
    }
}

/// Render a failure out of the engine's signing as a signing outcome.
///
/// Four outcomes, and the distinctions between them are the ones a reviewer
/// needs in order to know what to do:
///
/// - **`mismatch`** — the signature is fine and the material is not this
///   repository's. This is the finding the product exists to produce, so it
///   names the symbols rather than telling the reviewer to try again.
/// - **`signer_untrusted`** — the cryptography is fine and the key is wrong.
/// - **`signature_invalid`** — the cryptography is wrong.
/// - **`blocked`** — the engine's own readiness gates, reached after this
///   module's; still a readiness refusal, not a transport error.
///
/// A reviewer who cannot tell these apart cannot tell "add this key" from
/// "something has rewritten your repository".
fn sign_failure(err: &Error, readiness: &Readiness) -> SignResult {
    match err.code {
        ErrorCode::NotReadyToSign
        | ErrorCode::SummaryMissing
        | ErrorCode::NoBaseline
        | ErrorCode::InvalidArgument => SignResult::blocked(readiness.clone(), &err.message),
        ErrorCode::SurfaceMismatch
        | ErrorCode::RepositoryMismatch
        | ErrorCode::ApprovalEvidenceInvalid => SignResult::mismatch(&err.message, symbols(err)),
        ErrorCode::SignerUntrusted => SignResult::signer_untrusted(&err.message),
        _ => SignResult::signature_invalid(&err.message),
    }
}

/// The canonical keys an error names, sorted and deduplicated.
///
/// A mismatch is only actionable if the reviewer can go and look at the symbols
/// responsible, and the message is one bounded line that cannot carry them all.
fn symbols(err: &Error) -> Vec<String> {
    let mut keys: Vec<String> = err
        .details
        .iter()
        .filter_map(|detail| match detail {
            ErrorDetail::Symbol(key) => Some(key.clone()),
            _ => None,
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// The set of item digests a session is currently reviewing.
fn digest_set(session: &ReviewSession) -> std::collections::BTreeSet<String> {
    session.item_digests().into_iter().collect()
}

/// The browser-facing readiness of one session.
///
/// Recomputed from the session rather than read off the cached view, so a
/// `SignResult` can never describe readiness the caller's own snapshot did not
/// have.
fn readiness_of(session: &ReviewSession) -> Readiness {
    Readiness::from_core(&session.readiness())
}

// ---------------------------------------------------------------------------
// GET /events
// ---------------------------------------------------------------------------

/// `GET /events` — the same-origin event stream.
///
/// Over the stream cap the answer is `503` with an empty body, which is exactly
/// what [`crate::http::server`] answers when its own registry cap is reached.
/// One condition with two response shapes would be worse than one shape with no
/// envelope, and `EventSource` never reads a failed response's body anyway.
fn open_events(state: &ServerState) -> Outcome {
    // A blocked engine still gets a stream: the stream is how the browser finds
    // out the block cleared. Revision 0 means "no session to be at".
    let revision = state.snapshot().map(|cached| cached.revision()).unwrap_or(0);
    let hello = event("hello", &HelloData { revision });
    match state.events().subscribe(hello) {
        Some(stream) => Outcome::Stream(stream),
        None => respond(
            Response::new(Status::ServiceUnavailable)
                .header("Cache-Control", "no-store")
                .close(),
        ),
    }
}

/// The `hello` event's payload.
#[derive(Debug, Serialize)]
struct HelloData {
    /// The session revision the stream opened at, or 0 when there is none.
    revision: u64,
}

/// The `note` event's payload.
#[derive(Debug, Serialize)]
struct NoteData {
    /// The symbol whose note changed.
    symbol_key: SymbolKey,
    /// The note's new content digest, `null` when the note no longer exists.
    revision: Option<String>,
}

/// The `signing` event's payload.
#[derive(Debug, Serialize)]
struct SigningData {
    /// `started`, `succeeded`, or `failed`.
    state: &'static str,
    /// One sanitized line. Never raw signer output and never a path.
    message: String,
}

/// Render one event, falling back to an empty object rather than dropping it.
///
/// A payload that will not encode is a bug in this module, not a reason for the
/// browser to miss the fact that something changed: the client refetches the
/// whole session on any event and never applies a payload incrementally.
fn event<T: Serialize>(name: &'static str, data: &T) -> Event {
    Event::new(name, serde_json::to_string(data).unwrap_or_else(|_| "{}".to_string()))
}

/// Tell every attached browser that one note changed on disk.
fn publish_note(state: &ServerState, symbol_key: &SymbolKey, revision: Option<String>) {
    state.publish(&event(
        "note",
        &NoteData { symbol_key: symbol_key.clone(), revision },
    ));
}

/// Tell every attached browser where the signing flow has got to.
fn publish_signing(state: &ServerState, sign_state: &'static str, message: &str) {
    state.publish(&event(
        "signing",
        &SigningData { state: sign_state, message: sanitize_message(message) },
    ));
}

// ---------------------------------------------------------------------------
// Shared request handling
// ---------------------------------------------------------------------------

/// The cached snapshot, or the response to send instead of using it.
///
/// A blocked engine has no session, no projection, and no surfaces, so every
/// route but `GET /session` refuses rather than answering from a shape that is
/// only nominally present.
fn require_session(state: &ServerState) -> std::result::Result<Arc<CachedSnapshot>, Response> {
    let cached = state.snapshot().map_err(|err| core_error(&err))?;
    match cached.blocking() {
        None => Ok(cached),
        Some(blocking) => Err(blocking_error(&blocking.code, &blocking.message)),
    }
}

/// The `key` query parameter, already percent-decoded by the transport.
fn require_key(request: &Request) -> std::result::Result<SymbolKey, Response> {
    match request.query_param("key") {
        Some(raw) if !raw.is_empty() => Ok(SymbolKey::new(raw)),
        _ => Err(web_error(
            WebErrorCode::BadRequest,
            "a `key` query parameter naming a canonical symbol key is required",
        )),
    }
}

/// Parse a JSON request body, or produce the response its failure earns.
///
/// The size check comes first and is a check on the bytes already read, not on
/// what parsing them would allocate: `serde_json` on a megabyte of nested
/// arrays costs a great deal more than the megabyte itself.
fn parse_body<T: DeserializeOwned>(
    request: &Request,
    limit: usize,
) -> std::result::Result<T, Response> {
    if request.body.len() > limit {
        return Err(web_error(
            WebErrorCode::PayloadTooLarge,
            "the request body is larger than this route accepts",
        ));
    }
    serde_json::from_slice(&request.body).map_err(|err| {
        // The parse failure's own words name the missing field or the wrong
        // type, which is what makes a 400 actionable. It goes through the same
        // redaction as everything else: a `serde_json` message can quote input.
        web_error(WebErrorCode::BadRequest, &format!("malformed request body: {err}"))
    })
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

/// Serialize a value into a JSON response.
///
/// A value this module built that will not serialize is a bug here, so it
/// becomes a fixed `internal` envelope written as literal bytes: falling back
/// to a second serialization would be a second chance to fail.
fn encode<T: Serialize>(status: Status, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => Response::json(status, body),
        Err(_) => Response::json(
            Status::InternalServerError,
            br#"{"schema_version":1,"api_version":1,"error":{"code":"internal","message":"the response could not be encoded","details":[]}}"#
                .to_vec(),
        ),
    }
}

/// Render a web-layer failure as its documented status and envelope.
fn web_error(code: WebErrorCode, message: &str) -> Response {
    let (status, envelope) = ErrorResponse::from_web(code, message);
    encode(status_from(status), &envelope)
}

/// Render a web-layer failure carrying one structured identifier.
fn web_error_with_detail(code: WebErrorCode, message: &str, detail: ErrorDetail) -> Response {
    let (status, mut envelope) = ErrorResponse::from_web(code, message);
    envelope.error.details.push(crate::wire::WireErrorDetail::from_core(&detail));
    encode(status_from(status), &envelope)
}

/// Render a core failure as its documented status and envelope.
///
/// [`ErrorResponse::from_core`] maps the code with the exhaustive
/// [`crate::wire::http_status_for`] and sanitizes the message and every detail,
/// so no route can choose a status for a core error or forget to redact one.
fn core_error(err: &Error) -> Response {
    let (status, envelope) = ErrorResponse::from_core(err);
    encode(status_from(status), &envelope)
}

/// Render a blocking condition as an error, for the routes that are not
/// `GET /session` and therefore have no blocking screen to show.
fn blocking_error(code: &str, message: &str) -> Response {
    let resolved = ErrorCode::all().iter().copied().find(|candidate| candidate.as_str() == code);
    match resolved {
        Some(code) => core_error(&Error::new(code, message)),
        // A code this build does not know still gets the status every blocking
        // condition shares, rather than a 500 that blames the server for a
        // condition in the repository.
        None => encode(
            Status::Conflict,
            &ErrorResponse {
                schema_version: SCHEMA_VERSION,
                api_version: API_VERSION,
                error: crate::wire::WireError {
                    code: code.to_string(),
                    message: sanitize_message(message),
                    details: Vec::new(),
                },
            },
        ),
    }
}

/// Turn a numeric status from the wire layer into a transport status.
///
/// Exhaustive over the codes `wire.rs` can produce. An unmapped number would be
/// a wire code this module has not been taught, so it becomes a 500 rather than
/// a plausible-looking guess.
fn status_from(code: u16) -> Status {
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

/// A deserializable mirror of the error envelope, for this module's own tests
/// and for `tests/contract.rs`.
///
/// [`ErrorResponse`] already round-trips; this exists so a test can name the
/// two fields it asserts on without importing the whole envelope.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
struct ParsedError {
    /// The stable machine-readable code.
    code: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;

    use crate::engine::fake::{self, FakeEngine};
    use crate::engine::Engine;

    /// A request with no body, for the routing and query tests.
    fn get(path: &str) -> Request {
        Request {
            method: Method::Get,
            path: path.to_string(),
            query: BTreeMap::new(),
            headers: BTreeMap::new(),
            body: Vec::new(),
        }
    }

    /// A `POST` carrying a body.
    fn post(path: &str, body: &str) -> Request {
        Request {
            method: Method::Post,
            path: path.to_string(),
            query: BTreeMap::new(),
            headers: BTreeMap::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    /// The error code inside a response body.
    fn error_code(response: &Response) -> String {
        #[derive(Deserialize)]
        struct Envelope {
            error: ParsedError,
        }
        let envelope: Envelope = serde_json::from_slice(&response.body)
            .unwrap_or_else(|err| panic!("not an error envelope: {err}"));
        envelope.error.code
    }

    // -- routing ----------------------------------------------------------

    #[test]
    fn every_documented_route_resolves_on_its_own_method() {
        let table = [
            ("/session", Method::Get, Route::Session),
            ("/symbol", Method::Get, Route::Symbol),
            ("/items/approve", Method::Post, Route::Approve),
            ("/items/unapprove", Method::Post, Route::Unapprove),
            ("/items/feedback", Method::Post, Route::Feedback),
            ("/items/feedback/clear", Method::Post, Route::FeedbackClear),
            ("/notes", Method::Get, Route::Notes),
            ("/notes/save", Method::Post, Route::NotesSave),
            ("/labels/set", Method::Post, Route::LabelsSet),
            ("/presets", Method::Get, Route::Presets),
            ("/presets/save", Method::Post, Route::PresetsSave),
            ("/rescan", Method::Post, Route::Rescan),
            ("/sign", Method::Post, Route::Sign),
            ("/events", Method::Get, Route::Events),
        ];
        for (tail, method, expected) in table {
            let path = format!("{API_PREFIX}{tail}");
            assert_eq!(
                resolve(&path, method),
                Resolution::Handle(expected),
                "{method:?} {path}"
            );
        }
    }

    #[test]
    fn unknown_api_paths_are_not_found() {
        for path in [
            "/api/v1/items/approve-all",
            "/api/v1/items",
            "/api/v1/session/",
            "/api/v1",
            "/api/v2/session",
            "/api/v1/sign/now",
            "/session",
            "/",
        ] {
            assert_eq!(resolve(path, Method::Get), Resolution::NotFound, "{path}");
            assert_eq!(resolve(path, Method::Post), Resolution::NotFound, "{path}");
        }
    }

    /// The invariant is a product rule, not a routing detail: there is no bulk
    /// approval endpoint, so no spelling of one may resolve.
    #[test]
    fn no_bulk_approval_route_exists() {
        for tail in [
            "/items/approve-all",
            "/items/approve_all",
            "/items/approveAll",
            "/items/bulk",
            "/items/bulk/approve",
            "/approve",
            "/approve-all",
        ] {
            assert_eq!(Route::parse(tail), None, "{tail}");
        }
    }

    #[test]
    fn a_known_path_with_the_wrong_method_is_405() {
        assert_eq!(
            resolve("/api/v1/session", Method::Post),
            Resolution::MethodNotAllowed(Method::Get)
        );
        assert_eq!(
            resolve("/api/v1/items/approve", Method::Get),
            Resolution::MethodNotAllowed(Method::Post)
        );
        assert_eq!(
            resolve("/api/v1/items/approve", Method::Head),
            Resolution::MethodNotAllowed(Method::Post)
        );
        assert_eq!(
            resolve("/api/v1/sign", Method::Options),
            Resolution::MethodNotAllowed(Method::Post)
        );
    }

    #[test]
    fn head_reads_like_get_everywhere_but_the_event_stream() {
        assert_eq!(
            resolve("/api/v1/session", Method::Head),
            Resolution::Handle(Route::Session)
        );
        assert_eq!(
            resolve("/api/v1/presets", Method::Head),
            Resolution::Handle(Route::Presets)
        );
        // A stream is not a body the transport can suppress.
        assert_eq!(
            resolve("/api/v1/events", Method::Head),
            Resolution::MethodNotAllowed(Method::Get)
        );
    }

    // -- body handling ----------------------------------------------------

    #[test]
    fn invalid_json_is_bad_request() {
        let request = post("/api/v1/items/approve", "{not json");
        let response =
            parse_body::<ItemMutation>(&request, MAX_JSON_BODY).expect_err("should refuse");
        assert_eq!(response.status, Status::BadRequest);
        assert_eq!(error_code(&response), "bad_request");
    }

    #[test]
    fn a_missing_field_is_bad_request() {
        let request = post(
            "/api/v1/items/approve",
            r#"{"item_id":"abc","item_digest":"def"}"#,
        );
        let response =
            parse_body::<ItemMutation>(&request, MAX_JSON_BODY).expect_err("should refuse");
        assert_eq!(response.status, Status::BadRequest);
        assert_eq!(error_code(&response), "bad_request");
    }

    #[test]
    fn a_wrongly_typed_field_is_bad_request() {
        let request = post(
            "/api/v1/items/approve",
            r#"{"item_id":"abc","item_digest":"def","session_revision":"one"}"#,
        );
        let response =
            parse_body::<ItemMutation>(&request, MAX_JSON_BODY).expect_err("should refuse");
        assert_eq!(error_code(&response), "bad_request");
    }

    #[test]
    fn an_oversized_body_is_refused_before_it_is_parsed() {
        // Valid JSON, so only the size can refuse it.
        let padding = "a".repeat(MAX_JSON_BODY);
        let request = post(
            "/api/v1/items/approve",
            &format!(r#"{{"item_id":"{padding}","item_digest":"d","session_revision":1}}"#),
        );
        let response =
            parse_body::<ItemMutation>(&request, MAX_JSON_BODY).expect_err("should refuse");
        assert_eq!(response.status, Status::PayloadTooLarge);
        assert_eq!(error_code(&response), "payload_too_large");
    }

    #[test]
    fn a_note_body_may_exceed_the_ordinary_limit() {
        assert!(Route::NotesSave.body_limit() > Route::Approve.body_limit());
        let body = "m".repeat(MAX_JSON_BODY * 2);
        let request = post(
            "/api/v1/notes/save",
            &format!(r#"{{"symbol_key":"rust::pkg:a","base_revision":null,"body":"{body}"}}"#),
        );
        let parsed: NotesSave =
            parse_body(&request, Route::NotesSave.body_limit()).expect("within the note limit");
        assert_eq!(parsed.body.len(), body.len());
    }

    #[test]
    fn rescan_accepts_an_absent_body_and_an_empty_object() {
        parse_rescan(&post("/api/v1/rescan", "")).expect("absent body");
        parse_rescan(&post("/api/v1/rescan", "{}")).expect("empty object");
        parse_rescan(&post("/api/v1/rescan", "  \n")).expect("whitespace");
        parse_rescan(&post("/api/v1/rescan", "[")).expect_err("malformed");
    }

    #[test]
    fn a_symbol_lookup_without_a_key_is_bad_request() {
        let response = require_key(&get("/api/v1/symbol")).expect_err("should refuse");
        assert_eq!(response.status, Status::BadRequest);
        assert_eq!(error_code(&response), "bad_request");

        let mut request = get("/api/v1/symbol");
        request.query.insert("key".to_string(), String::new());
        assert!(require_key(&request).is_err(), "an empty key names nothing");
    }

    // -- the exact-item guard --------------------------------------------

    #[test]
    fn a_stale_revision_is_session_stale() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let item_id = engine.item_ids().first().expect("an item").clone();
        let digest = engine.digest_of(&item_id).expect("a digest");

        let err = ensure_exact(&snapshot.session, snapshot.session.revision + 1, &item_id, &digest)
            .expect_err("a future revision is not current");
        assert_eq!(err.code, ErrorCode::SessionStale);

        let err = ensure_exact(&snapshot.session, 0, &item_id, &digest)
            .expect_err("revision 0 is never current");
        assert_eq!(err.code, ErrorCode::SessionStale);
    }

    #[test]
    fn a_stale_item_digest_is_session_stale() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let item_id = engine.item_ids().first().expect("an item").clone();

        let err = ensure_exact(
            &snapshot.session,
            snapshot.session.revision,
            &item_id,
            "0000000000000000000000000000000000000000000000000000000000000000",
        )
        .expect_err("a digest the reviewer never saw");
        assert_eq!(err.code, ErrorCode::SessionStale);
    }

    /// A digest belonging to a *different* item is still the wrong digest for
    /// this one. The two identifiers are checked together, not independently.
    #[test]
    fn another_items_digest_does_not_authorize_this_item() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let ids = engine.item_ids();
        let (first, second) = (&ids[0], &ids[1]);
        let other_digest = engine.digest_of(second).expect("a digest");

        let err = ensure_exact(&snapshot.session, snapshot.session.revision, first, &other_digest)
            .expect_err("a peer's digest authorizes nothing");
        assert_eq!(err.code, ErrorCode::SessionStale);
    }

    #[test]
    fn an_unknown_item_id_is_item_not_found() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let err = ensure_exact(&snapshot.session, snapshot.session.revision, "nosuchitem", "d")
            .expect_err("no such item");
        assert_eq!(err.code, ErrorCode::ItemNotFound);
    }

    #[test]
    fn the_exact_pair_is_accepted() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        for item_id in engine.item_ids() {
            let digest = engine.digest_of(&item_id).expect("a digest");
            ensure_exact(&snapshot.session, snapshot.session.revision, &item_id, &digest)
                .unwrap_or_else(|err| panic!("{item_id} should be accepted: {err}"));
        }
    }

    /// The revision is checked before the item is even looked up, so a stale
    /// caller is told its view moved rather than that its item vanished.
    #[test]
    fn the_revision_is_checked_before_the_item_id() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let err = ensure_exact(&snapshot.session, snapshot.session.revision + 5, "nosuchitem", "d")
            .expect_err("stale");
        assert_eq!(err.code, ErrorCode::SessionStale);
    }

    // -- symbol lookup ----------------------------------------------------

    #[test]
    fn a_symbol_is_found_in_the_current_surface_first() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let (node, _, source) = locate_symbol(
            &fake::key_struct(),
            &snapshot.current,
            snapshot.approved.as_ref(),
        )
        .expect("the struct is in both surfaces");
        assert_eq!(source, SymbolSource::Current);
        assert_eq!(node.key, fake::key_struct());
    }

    #[test]
    fn a_removed_symbol_is_found_in_the_approved_surface() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        let (node, _, source) = locate_symbol(
            &fake::key_field_legacy(),
            &snapshot.current,
            snapshot.approved.as_ref(),
        )
        .expect("the removed field survives in the approved surface");
        assert_eq!(source, SymbolSource::Approved);
        assert_eq!(node.key, fake::key_field_legacy());
    }

    #[test]
    fn an_unknown_symbol_is_in_neither_surface() {
        let engine = FakeEngine::change_repository();
        let snapshot = engine.snapshot().expect("snapshot");
        assert!(locate_symbol(
            &SymbolKey::new("rust::pkg:nowhere/struct:Invented"),
            &snapshot.current,
            snapshot.approved.as_ref(),
        )
        .is_none());
    }

    // -- error rendering --------------------------------------------------

    #[test]
    fn every_core_code_maps_to_a_transport_status() {
        for code in ErrorCode::all() {
            // `Io` is the one code that *should* be a 500: a local filesystem
            // or process failure is this server's problem and nobody else's.
            // Every other code has a caller-meaningful status, and a new core
            // variant landing here silently as a 500 is what this guards.
            if matches!(code, ErrorCode::Io) {
                continue;
            }
            let response = core_error(&Error::new(*code, "something happened"));
            assert_ne!(
                response.status,
                Status::InternalServerError,
                "{} fell through to 500",
                code.as_str()
            );
            assert_eq!(error_code(&response), code.as_str());
        }
    }

    #[test]
    fn every_web_code_maps_to_a_transport_status() {
        for code in WebErrorCode::all() {
            let response = web_error(*code, "something happened");
            assert_eq!(error_code(&response), code.wire_name());
            assert_eq!(response.status.code(), code.http_status());
        }
    }

    /// `io` is the one core code that is honestly a 500; nothing else may be.
    #[test]
    fn only_io_is_an_internal_error() {
        for code in ErrorCode::all() {
            let is_500 = core_error(&Error::new(*code, "x")).status == Status::InternalServerError;
            assert_eq!(is_500, *code == ErrorCode::Io, "{}", code.as_str());
        }
    }

    #[test]
    fn an_error_message_never_carries_an_absolute_path() {
        let secret = "/Users/reviewer/.config/nostr/bunker.json";
        let response = core_error(&Error::new(ErrorCode::Io, format!("cannot read {secret}")));
        let body = String::from_utf8(response.body.clone()).expect("utf-8");
        assert!(!body.contains(secret), "{body}");
        assert!(!body.contains("/Users/reviewer"), "{body}");
    }

    #[test]
    fn an_error_detail_never_carries_an_absolute_path() {
        let secret = "/private/repos/acme/src/lib.rs";
        let response = core_error(
            &Error::new(ErrorCode::ExtractionFailed, "extraction failed")
                .with_detail(ErrorDetail::File(secret.to_string())),
        );
        let body = String::from_utf8(response.body.clone()).expect("utf-8");
        assert!(!body.contains(secret), "{body}");
    }

    #[test]
    fn a_blocking_code_this_build_knows_keeps_its_status() {
        let response = blocking_error("extraction_failed", "an extractor exited non-zero");
        assert_eq!(response.status, Status::Conflict);
        assert_eq!(error_code(&response), "extraction_failed");
    }

    #[test]
    fn a_blocking_code_this_build_does_not_know_is_still_a_conflict() {
        let response = blocking_error("some_future_code", "from a newer core");
        assert_eq!(response.status, Status::Conflict);
        assert_eq!(error_code(&response), "some_future_code");
    }

    #[test]
    fn remedies_name_only_commands_this_workspace_defines() {
        let known = [
            "symbol-gate init",
            "symbol-gate scan",
            "symbol-gate review start",
            "symbol-gate review sign",
            "symbol-gate trust add",
        ];
        for code in ErrorCode::all() {
            if let Some(remedy) = remedy_for(*code) {
                assert!(known.contains(&remedy.as_str()), "{remedy} for {}", code.as_str());
            }
        }
    }

    // -- event payloads ---------------------------------------------------

    #[test]
    fn event_payloads_match_the_documented_shapes() {
        let hello = event("hello", &HelloData { revision: 7 });
        assert_eq!(hello.name, "hello");
        assert_eq!(hello.data, r#"{"revision":7}"#);

        let note = event(
            "note",
            &NoteData {
                symbol_key: fake::key_struct(),
                revision: Some("abc".to_string()),
            },
        );
        assert_eq!(note.name, "note");
        assert!(note.data.contains(r#""revision":"abc""#), "{}", note.data);
        assert!(note.data.contains(r#""symbol_key""#), "{}", note.data);

        let signing = event(
            "signing",
            &SigningData { state: "failed", message: "the signer exited 1".to_string() },
        );
        assert_eq!(signing.data, r#"{"state":"failed","message":"the signer exited 1"}"#);
    }

    #[test]
    fn a_signing_event_message_is_sanitized() {
        let data =
            SigningData { state: "failed", message: sanitize_message("approve-sign: /home/a/signer.json missing") };
        assert!(!data.message.contains("/home/a/signer.json"), "{}", data.message);
    }

    // -- the 405 and 404 responses ---------------------------------------

    #[test]
    fn the_405_response_names_the_method_the_route_accepts() {
        assert_eq!(allowed_header(Method::Get), "GET, HEAD");
        assert_eq!(allowed_header(Method::Post), "POST");
    }

    #[test]
    fn the_404_for_an_unknown_route_is_the_not_found_code() {
        let response = web_error(WebErrorCode::NotFound, "no such API route");
        assert_eq!(response.status, Status::NotFound);
        assert_eq!(error_code(&response), "not_found");
    }
}
