//! The review server's authoritative state, its guards, and its event fan-out.
//!
//! Everything the browser is allowed to do passes through this module. It owns
//! three things a route handler must not own for itself:
//!
//! 1. **The version guard.** API version is checked before routing, so no route
//!    can be reached by a client speaking a protocol this build does not.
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
//! # Access control
//!
//! There is none beyond the loopback bind: no request-level token, no `Origin`
//! check. Anything that can reach the bound port is served. See `crate` docs
//! and `docs/REVIEW-API.md` § Transport.

use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use symbol_gate_core::signing::TrustedKeys;
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::auth::{self, Login, Sessions};
use crate::engine::{Engine, EngineSnapshot, RepositoryIdentity};
use crate::http::{
    Event, EventSink, Handler, Method, Outcome, Request, Response, Server,
    ServerConfig, ServerHandle, Status,
};
use crate::projection;
use crate::wire::{self, WebErrorCode};
use crate::{assets, browser, ReviewServerOptions, API_VERSION};

/// The header the frontend states the protocol version in, lowercased.
const API_VERSION_HEADER: &str = "x-symbol-gate-api";

/// The query parameter the event stream may state the protocol version in.
///
/// See [`ServerState::check_version`] for why that one route needs it.
const API_VERSION_PARAM: &str = "api";

/// The one route that may present the API version by query rather than header.
const EVENTS_PATH: &str = "/api/v1/events";

/// The login route, which never requires a token — it is how one is obtained.
const AUTH_PATH: &str = "/api/v1/auth";

/// The query parameter the event stream carries its session token in.
///
/// `EventSource` cannot set an `Authorization` header, so the one long-lived
/// read states its token here instead, the same exception the version makes.
const AUTH_TOKEN_PARAM: &str = "token";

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
    /// The reviewer asked a question about a symbol.
    Feedback,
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
            EventCategory::Feedback => "feedback",
            EventCategory::Rescan => "rescan",
            EventCategory::Signing => "signing",
            EventCategory::Extraction => "extraction",
            EventCategory::Blocked => "blocked",
        }
    }

    /// Every category, in the order `docs/REVIEW-API.md` lists them.
    pub fn all() -> &'static [EventCategory] {
        &[
            EventCategory::Feedback,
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
    // No revision: there is no session to be a revision of. An event is an
    // instruction to refetch and nothing else.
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
    /// The surface and the per-symbol review state.
    pub snapshot: EngineSnapshot,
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
    fn derive(identity: &RepositoryIdentity, snapshot: EngineSnapshot) -> ReadySnapshot {
        let session_view = session_view(identity, &snapshot);
        ReadySnapshot { snapshot, session_view }
    }

    /// Build from a snapshot the engine has already produced.
    fn from_snapshot(engine: &dyn Engine, snapshot: EngineSnapshot) -> CachedSnapshot {
        let derived =
            engine.identity().map(|identity| CachedSnapshot::derive(&identity, snapshot));
        CachedSnapshot::from_result(derived)
    }

    /// Ask the engine for a snapshot and build from it.
    fn build(engine: &dyn Engine) -> CachedSnapshot {
        let derived = engine
            .identity()
            .and_then(|identity| Ok((identity, engine.snapshot()?)))
            .map(|(identity, snapshot)| CachedSnapshot::derive(&identity, snapshot));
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

    /// The surface the last scan produced, when this snapshot is ready.
    ///
    /// Reused after a sign so the view is rebuilt without scanning again.
    fn surface(&self) -> Option<&symbol_gate_core::surface::Surface> {
        match &self.state {
            SnapshotState::Ready(ready) => Some(&ready.snapshot.surface),
            SnapshotState::Blocked(_) => None,
        }
    }
}

impl fmt::Debug for CachedSnapshot {
    /// Names the state and a count only.
    ///
    /// A derived `Debug` would print every summary, every label, and every line
    /// of reviewer feedback in the session into whatever captured it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.state {
            SnapshotState::Ready(ready) => f
                .debug_struct("CachedSnapshot")
                .field("state", &"ready")
                .field("nodes", &ready.session_view.nodes.len())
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

/// Build the complete wire session view for one snapshot.
fn session_view(identity: &RepositoryIdentity, snapshot: &EngineSnapshot) -> wire::SessionView {
    wire::SessionView {
        repository: wire::RepositoryView::from_identity(identity),
        policy: wire::PolicyState {
            digest: snapshot.policy_digest.clone(),
            signed: snapshot.policy_signed,
            review: wire::ReviewPolicyState::from_core(&snapshot.reviewable),
        },
        nodes: projection::project(snapshot),
    }
}

/// The default review target: the repository's own `main`.
pub const MAIN_TARGET: &str = "main";

/// Turns a review-target name into an engine over that target's checkout.
///
/// `main` is the primary checkout. A `pr-<n>` is a git worktree of that pull
/// request's head, prepared by an external script so the git handling — fetch,
/// worktree, branch — stays out of the server, the way the extractor does. The
/// script prints the worktree path; the engine opens it.
struct TargetResolver {
    /// The main repository checkout.
    main_root: std::path::PathBuf,
    /// A script that, given a PR number, prepares its worktree and prints the path.
    prepare: std::path::PathBuf,
    /// A script that prints the open pull requests as JSON, for the index page.
    ///
    /// `None` leaves the index with only `main` to offer — a deployment can
    /// resolve PR targets by number without also listing them.
    list: Option<std::path::PathBuf>,
}

impl TargetResolver {
    /// Open an engine for `target`, or a blocked engine explaining why not.
    fn open(&self, target: &str) -> Box<dyn Engine> {
        let opened = if target == MAIN_TARGET {
            crate::engine::workspace::WorkspaceEngine::open(&self.main_root)
                .map(|engine| Box::new(engine) as Box<dyn Engine>)
        } else {
            self.prepare_pr(target)
        };
        opened.unwrap_or_else(|err| {
            Box::new(crate::engine::blocked::BlockedEngine::new(&self.main_root, err))
        })
    }

    /// Prepare `pr-<n>`'s worktree and open it.
    fn prepare_pr(&self, target: &str) -> Result<Box<dyn Engine>> {
        let number = target
            .strip_prefix("pr-")
            .and_then(|rest| rest.parse::<u64>().ok())
            .ok_or_else(|| {
                Error::new(ErrorCode::InvalidArgument, format!("not a review target: {target}"))
            })?;
        let argv = [self.prepare.display().to_string(), number.to_string()];
        let run = symbol_gate_core::process::run(&symbol_gate_core::process::Invocation {
            argv: &argv,
            cwd: Some(&self.main_root),
            env: &[],
            stdin: None,
            timeout_secs: 300,
            failure_code: ErrorCode::ExtractionFailed,
            role: "pr-worktree",
            spawn_hint: None,
        })?;
        if run.status != Some(0) {
            return Err(Error::new(
                ErrorCode::ExtractionFailed,
                format!("could not prepare pull request #{number}"),
            ));
        }
        let path = String::from_utf8_lossy(&run.stdout).trim().to_string();
        let engine = crate::engine::workspace::WorkspaceEngine::open_at(std::path::Path::new(&path))?;
        Ok(Box::new(engine))
    }

    /// Run the PR-list script and parse its JSON into review-target entries.
    ///
    /// No script configured is not a failure: it means this deployment lists no
    /// pull requests, and the index shows only `main`. A script that fails, or
    /// prints something that is not the agreed array, *is* a failure the caller
    /// turns into an empty list rather than a broken index — the pull requests
    /// are a convenience, and `verify` never depends on them.
    fn list_pulls(&self) -> Result<Vec<wire::PullView>> {
        let Some(list) = &self.list else {
            return Ok(Vec::new());
        };
        let argv = [list.display().to_string()];
        let run = symbol_gate_core::process::run(&symbol_gate_core::process::Invocation {
            argv: &argv,
            cwd: Some(&self.main_root),
            env: &[],
            stdin: None,
            timeout_secs: 30,
            failure_code: ErrorCode::ExtractionFailed,
            role: "pr-list",
            spawn_hint: None,
        })?;
        if run.status != Some(0) {
            return Err(Error::new(ErrorCode::ExtractionFailed, "could not list pull requests"));
        }
        let raw: Vec<RawPull> = serde_json::from_slice(&run.stdout)
            .map_err(|err| Error::new(ErrorCode::Malformed, format!("pull request list: {err}")))?;
        Ok(raw
            .into_iter()
            .map(|pull| wire::PullView::new(pull.number, &pull.title, &pull.author, &pull.updated_at))
            .collect())
    }
}

/// One pull request as the PR-list script prints it, before sanitizing.
///
/// The agreed contract with the script: a JSON array of exactly these fields.
/// Kept private because nothing outside this module sees an unsanitized title.
#[derive(serde::Deserialize)]
struct RawPull {
    number: u64,
    title: String,
    author: String,
    updated_at: String,
}

/// Everything a route handler may reach.
///
/// Holds the workspaces (one per review target), the trusted keys, and the live
/// login sessions. Route handlers resolve their target to a [`Workspace`] and go
/// through its mutators, which keep that target's cache and event stream
/// consistent with each other.
pub struct ServerState {
    /// One [`Workspace`] per review target — `main`, and a `pr-<n>` for each
    /// pull request opened for review. Created on demand and kept, so a target
    /// is scanned once and reused across every request that names it.
    workspaces: Mutex<std::collections::HashMap<String, Arc<Workspace>>>,
    /// How a target name becomes a workspace: the main checkout, and where PR
    /// worktrees live. `None` in tests, which inject a `main` workspace directly
    /// and never resolve another target.
    resolver: Option<TargetResolver>,
    /// The keys a login is checked against — the repository's own trusted keys.
    trusted: TrustedKeys,
    /// The live bearer tokens issued since this process started.
    sessions: Sessions,
    /// Whether a request must carry a session token.
    ///
    /// True when the repository names any trusted key: a login is possible, so
    /// it is required. False when it names none, where requiring a login nobody
    /// could pass would lock the repository shut — that repository has no signing
    /// configured yet and is served the way the loopback tool always was.
    auth_required: bool,
}

/// One review target: its engine, its cache, and its own event stream.
///
/// Everything that is per-repository lives here, so `main` and each `pr-<n>`
/// are independent — a scan of one, a signature on one, a viewer of one, never
/// touches another. What is global — the trusted keys and the login sessions —
/// stays on [`ServerState`].
pub struct Workspace {
    /// The only path to `symbol-gate-core` for this target.
    engine: Box<dyn Engine>,
    /// The fan-out point for this target's advisory change events.
    events: EventSink,
    /// This target's derived view, or `None` when it must be recomputed.
    cache: Mutex<Option<Arc<CachedSnapshot>>>,
    /// Serializes recomputation for this target.
    ///
    /// Always taken before `cache`, never after; `cache` is held only long
    /// enough to read or replace an `Arc`.
    refresh: Mutex<()>,
}

impl ServerState {
    /// Assemble the state for one review process.
    fn new(engine: Box<dyn Engine>, events: EventSink, trusted: TrustedKeys) -> ServerState {
        let auth_required = !trusted.is_empty();
        let mut workspaces = std::collections::HashMap::new();
        workspaces.insert(MAIN_TARGET.to_string(), Arc::new(Workspace::new(engine, events)));
        ServerState {
            workspaces: Mutex::new(workspaces),
            resolver: None,
            trusted,
            sessions: Sessions::new(),
            auth_required,
        }
    }

    /// Set how PR targets are resolved into workspaces. Production only.
    fn with_resolver(mut self, resolver: TargetResolver) -> ServerState {
        self.resolver = Some(resolver);
        self
    }

    /// The workspace for a target name, creating it if this is its first use.
    ///
    /// `main` always exists. A `pr-<n>` is prepared on demand — its worktree
    /// checked out and its engine opened — the first time it is named, then
    /// cached. A target that cannot be prepared becomes a blocked workspace, so
    /// the reviewer sees why on the same screen the surface would have used.
    pub fn workspace(&self, target: &str) -> Arc<Workspace> {
        if let Some(existing) = lock(&self.workspaces).get(target).map(Arc::clone) {
            return existing;
        }
        let engine = match &self.resolver {
            Some(resolver) => resolver.open(target),
            // No resolver (tests, or a build with no repository root): only the
            // injected `main` exists, and it was returned above. Anything else
            // is blocked rather than a panic.
            None => Box::new(crate::engine::blocked::BlockedEngine::new(
                std::path::Path::new(target),
                Error::new(ErrorCode::NotInitialized, format!("no such review target: {target}")),
            )),
        };
        let workspace = Arc::new(Workspace::new(engine, EventSink::new()));
        lock(&self.workspaces)
            .entry(target.to_string())
            .or_insert_with(|| Arc::clone(&workspace));
        // Re-read under the lock so a racing creation wins consistently.
        lock(&self.workspaces).get(target).map(Arc::clone).unwrap_or(workspace)
    }

    /// Turn a signed NIP-98 login event into a session token.
    ///
    /// The one place a request becomes a session. The method is `POST` because
    /// that is what the login request is; a token minted here does not authorise
    /// any other method by itself — the guard only asks that a token be live.
    pub fn login(&self, event: &symbol_gate_core::nostr::Event) -> Result<Login> {
        auth::login(event, "POST", auth::now_secs(), &self.trusted, &self.sessions)
    }

    /// The open pull requests to offer on the index page, newest listing first.
    ///
    /// Global, like login: a pull request is a property of the repository, not
    /// of any one review target. Empty whenever no PR-list script is configured
    /// or the listing failed — the index falls back to offering only `main`,
    /// and no failure here blocks a review that is already open.
    pub fn pull_requests(&self) -> Vec<wire::PullView> {
        self.resolver
            .as_ref()
            .map(|resolver| resolver.list_pulls().unwrap_or_default())
            .unwrap_or_default()
    }
}

impl Workspace {
    /// A workspace over one engine, with a fresh cache and event stream.
    fn new(engine: Box<dyn Engine>, events: EventSink) -> Workspace {
        Workspace { engine, events, cache: Mutex::new(None), refresh: Mutex::new(()) }
    }

    /// The engine every route reads and writes the repository through.
    pub fn engine(&self) -> &dyn Engine {
        self.engine.as_ref()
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

    /// Force a fresh scan and replace the cache.
    ///
    /// Publishing is the caller's, because only the caller knows what caused
    /// the rescan — a signature, a question, or the reviewer asking.
    pub fn rescan(&self) -> Result<Arc<CachedSnapshot>> {
        let _single_flight = lock(&self.refresh);
        let snapshot = self.engine().rescan()?;
        Ok(self.replace(CachedSnapshot::from_snapshot(self.engine(), snapshot)))
    }

    /// Rebuild the view after a sign, reusing the current surface.
    ///
    /// Signing changed which declarations are signed, not the declarations, so
    /// the last scan's surface is still current: reuse it and re-read only the
    /// approvals, which is a handful of file reads rather than a fresh
    /// extraction. Without a surface to reuse — a blocked or never-loaded
    /// repository — this scans, since there is no shortcut to a first view.
    pub fn restamp_after_sign(&self) -> Result<Arc<CachedSnapshot>> {
        let _single_flight = lock(&self.refresh);
        let current = lock(&self.cache).clone();
        let snapshot = match current.as_ref().and_then(|cached| cached.surface()) {
            Some(surface) => self.engine().restamp(surface)?,
            // The refresh lock is already held, so call the engine directly
            // rather than `rescan`, which would try to take it again.
            None => self.engine().rescan()?,
        };
        Ok(self.replace(CachedSnapshot::from_snapshot(self.engine(), snapshot)))
    }

    /// Open the advisory event stream.
    ///
    /// A blocked engine still gets a stream: the stream is how the browser
    /// finds out the block cleared.
    pub fn open_events(&self) -> Outcome {
        match self.events().subscribe(Event::new("hello", "{}".to_string())) {
            Some(stream) => Outcome::Stream(stream),
            None => Outcome::Respond(
                Response::new(Status::ServiceUnavailable)
                    .header("Cache-Control", "no-store")
                    .close(),
            ),
        }
    }

    /// Broadcast one event to every connected browser.
    pub fn publish(&self, event: &Event) {
        self.events.publish(event);
    }

    /// Tell every attached browser that the session moved, and why.
    ///
    /// Advisory. The client never applies an incremental patch from an event;
    /// it refetches the complete session, so an event is only ever a nudge.
    pub fn publish_session_change(&self, category: EventCategory) {
        let cached = self.cached();
        let category = match cached.as_ref().and_then(|cached| cached.blocking_code()) {
            None => category,
            Some(code) if is_extraction_failure(code) => EventCategory::Extraction,
            Some(_) => EventCategory::Blocked,
        };
        self.publish(&Event::new(
            "session",
            encode(&SessionEvent { category: category.as_str() }),
        ));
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
}

impl ServerState {
    // -----------------------------------------------------------------------
    // Guards
    // -----------------------------------------------------------------------

    /// Reject a request that may not reach a route, or `None` to let it through.
    ///
    /// Two guards: the protocol version, then — for a repository that names any
    /// trusted key — a live session token. The `Origin` check is deliberately
    /// still absent; a bearer token a page cannot read cross-origin is the
    /// access-control story now, in place of the loopback bind.
    fn guard(&self, request: &Request) -> Option<Response> {
        self.check_version(request).or_else(|| self.check_auth(request))
    }

    /// Require a live session token for a repository that has trusted keys.
    ///
    /// The login route is exempt: it is how a token is obtained, so it cannot
    /// require one. The event stream reads its token from the query, not a
    /// header, for the same reason `check_version` does — `EventSource` cannot
    /// set request headers.
    fn check_auth(&self, request: &Request) -> Option<Response> {
        if !self.auth_required || request.path == AUTH_PATH {
            return None;
        }
        let token = if is_event_stream(request) {
            request.query_param(AUTH_TOKEN_PARAM)
        } else {
            auth::bearer(request.header("authorization"))
        };
        match token.and_then(|token| self.sessions.resolve(token, auth::now_secs())) {
            Some(_) => None,
            None => Some(web_error(
                WebErrorCode::Unauthorized,
                "sign in with a key in this repository's trusted_keys to open it",
            )),
        }
    }

    /// A version other than this build's is a hard failure, never a degradation.
    ///
    /// The version normally arrives in `X-Symbol-Gate-Api`. The event stream is
    /// the one exception, and it has to be: `EventSource` cannot set request
    /// headers at all, so a strict header requirement would make the stream
    /// unreachable from the client the contract tells the frontend to use.
    /// There it may arrive as `?api=`, and if it arrives in neither place the
    /// request is accepted, because the path itself names `v1` and an event
    /// carries no payload the client could misrender: `{revision, category}` is
    /// an instruction to refetch, and the refetch is version-checked like
    /// everything else.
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
}

impl fmt::Debug for ServerState {
    /// Redacts everything derived from the repository.
    ///
    /// Written by hand so that deriving `Debug` later — which would print the
    /// engine, the cache, and every summary in the session — is a deliberate
    /// act rather than an accident.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerState")
            .field("targets", &lock(&self.workspaces).len())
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

/// Whether this request is the one route that may state its API version by
/// query rather than header.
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
/// The bundle is the application, not review work — it holds no symbol, no
/// decision, and no repository content — so it is served the same way as
/// every API byte the shell then calls: to anything that can reach the bound
/// loopback port.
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

/// A bound review server with its engine and event sink.
pub struct ReviewServer {
    server: Server,
    state: Arc<ServerState>,
    /// The plain review URL: this build's origin, followed by `/`. No token,
    /// no fragment, no query — nothing here is a secret.
    url: String,
}

impl ReviewServer {
    /// Bind the loopback listener.
    ///
    /// Prints the review URL to stdout and, unless disabled, opens the platform
    /// browser at it.
    pub fn bind(engine: Box<dyn Engine>, options: &ReviewServerOptions) -> Result<ReviewServer> {
        ReviewServer::bind_inner(engine, options, true)
    }

    /// Bind, optionally announcing the session.
    ///
    /// Tests bind without announcing: a captured test log naming a running
    /// server's URL is noise nobody asked for, and headless test runs must
    /// never try to open a platform browser.
    fn bind_inner(
        engine: Box<dyn Engine>,
        options: &ReviewServerOptions,
        announce: bool,
    ) -> Result<ReviewServer> {
        let config = ServerConfig { port: options.port, ..ServerConfig::default() };
        let max_streams = config.max_streams;
        let server = Server::bind(config)?;
        // Read back from the listener rather than from the options: with an
        // ephemeral port the kernel chose, the URL must name the port that is
        // actually bound.
        let url = format!("{}/", server.origin());
        // The keys a login is checked against are the repository's own
        // trusted_keys. A repository that names none has no login to require, so
        // an empty set — including one from a repository whose file is absent —
        // simply leaves the server open, as the loopback tool has always been.
        let trusted = TrustedKeys::from_repository(&RepoPaths::new(&options.repo_root))
            .unwrap_or_else(|_| TrustedKeys { keys: Vec::new() });
        let mut state =
            ServerState::new(engine, EventSink::with_max_streams(max_streams), trusted);
        // Pull requests become review targets only when a preparation script is
        // configured — the one piece of git handling the server shells out to,
        // like the extractor. Without it, `main` is the only target.
        if let Some(prepare) = std::env::var_os("SYMBOL_GATE_PR_PREPARE") {
            state = state.with_resolver(TargetResolver {
                main_root: options.repo_root.clone(),
                prepare: std::path::PathBuf::from(prepare),
                list: std::env::var_os("SYMBOL_GATE_PR_LIST").map(std::path::PathBuf::from),
            });
        }
        let state = Arc::new(state);

        if announce {
            // stdout, alone on its line and with nothing beside it: this is how
            // a reviewer whose browser did not open joins the session by hand.
            println!("{url}");
            if options.open_browser {
                if let Err(error) = browser::open(&url) {
                    // Never fatal. A reviewer who opens the printed URL by hand
                    // gets exactly the same session, so failing here would
                    // discard a working review over a missing launcher.
                    eprintln!(
                        "could not open a browser automatically: {}",
                        wire::sanitize_message(&error.message)
                    );
                }
            }
        }

        Ok(ReviewServer { server, state, url })
    }

    /// Bind without printing or opening anything.
    ///
    /// For the contract suite, which has to drive the complete HTTP surface
    /// from outside the process — the routes and the redaction are only worth
    /// what an end-to-end request proves about them.
    ///
    /// `#[doc(hidden)]` rather than `#[cfg(test)]`: an integration test in
    /// `tests/` links this crate as an ordinary dependency, where `cfg(test)`
    /// is false.
    #[doc(hidden)]
    pub fn bind_for_test(
        engine: Box<dyn Engine>,
        options: &ReviewServerOptions,
    ) -> Result<ReviewServer> {
        ReviewServer::bind_inner(engine, options, false)
    }

    /// The address actually bound, including the resolved ephemeral port.
    pub fn local_addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    /// The review URL: this build's origin, with no auth of any kind.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// A handle that stops this server from another thread.
    ///
    /// Taken before [`ReviewServer::run`] consumes the server; no signal handler
    /// is installed here, because the process owner decides what a signal means.
    pub fn handle(&self) -> ServerHandle {
        self.server.handle()
    }

    /// Serve until the process is interrupted.
    pub fn run(self) -> Result<()> {
        let ReviewServer { server, state, .. } = self;
        server.run(Box::new(ReviewHandler { state }))
    }
}

impl fmt::Debug for ReviewServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReviewServer")
            .field("local_addr", &self.server.local_addr())
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}
