//! Route handlers for the versioned review API.
//!
//! This module is the exact surface the browser is allowed to reach: the table
//! in `docs/REVIEW-API.md` § Endpoints and nothing else. An unknown path under
//! `/api/` is [`WebErrorCode::NotFound`] rather than a fallthrough, and a known
//! path with the wrong method is `405`, so a route that was never designed
//! cannot be reached by guessing at one that was.
//!
//! # The routes, and how little any of them decides
//!
//! Read the symbols. Store what was signed. Record a question. Look again.
//! Watch for changes. List the pull requests to review, and mint a session
//! token from a signed login. That is the whole server.
//!
//! Only `POST /auth` weighs anything — a login's signature against the
//! repository's trusted keys — and even that decides who may *reach* the review
//! surface, never what is approved. Approval is decided nowhere in this process:
//! `POST /sign` stores evidence and `symbol-gate verify` judges it, from a key
//! outside the repository, later.
//!
//! `POST /sign` **validates nothing** — not the signature, not the key, not
//! whether the content matches any declaration. That is the design rather than
//! an omission: an event whose content matches no declaration approves nothing,
//! so refusing it here would buy nothing, and a check at this point would be
//! one whose result a reader has to take on faith. `symbol-gate verify` decides,
//! from the repository and a key outside it, with no reason to believe this
//! process behaved.
//!
//! # What this module does not do
//!
//! The API version check belongs to [`crate::state`] and has already run by the
//! time [`route`] is called. There is no request-level authentication or
//! `Origin` check anywhere in this process — loopback binding is this product's
//! entire access-control story, see `docs/REVIEW-API.md` § Transport.
//!
//! **Nothing reaches the browser unredacted.** Every message on the wire is
//! built by a [`crate::wire`] constructor that runs it through
//! [`sanitize_message`], which collapses it to one bounded line and replaces
//! every absolute filesystem path with [`crate::wire::REDACTED_PATH`].

use serde::de::DeserializeOwned;

use symbol_gate_core::{Error, ErrorCode, Result};

use crate::http::{Method, Outcome, Request, Response, Status};
use crate::state::{EventCategory, ServerState, Workspace};
use crate::wire::{
    AskRequest, AskResult, ErrorResponse, RescanRequest, SignRequest, SignResult, WebErrorCode,
};

/// The path prefix every route in this module lives under.
pub const API_PREFIX: &str = "/api/v1";

/// The query parameter that names a review target; absent means `main`.
pub const TARGET_PARAM: &str = "target";

/// Largest JSON body an ordinary API route accepts, in bytes.
pub const MAX_JSON_BODY: usize = 64 * 1024;

/// Largest body `POST /sign` accepts, in bytes.
///
/// The signed events carry one declaration each, verbatim, so the body scales
/// with how much the reviewer approved in one sitting. Generous on purpose:
/// a limit that made the material too big to send would be a limit that pushed
/// somebody back towards signing a digest.
pub const MAX_SIGN_BODY: usize = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Route one version-matched API request.
///
/// Never returns `Err`. [`crate::http::Handler`] treats an `Err` as a handler
/// bug and answers it with a bare `500`, so every condition this module can
/// reach — including every core failure — is rendered as a response with a
/// stable code instead.
pub fn route(state: &ServerState, request: &Request) -> Result<Outcome> {
    match resolve(&request.path, request.method) {
        Resolution::Handle(route) => Ok(dispatch(state, request, route)),
        Resolution::NotFound => {
            Ok(respond(web_error(WebErrorCode::NotFound, "no such API route")))
        }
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
///
/// Login is global — it is checked against the repository's trusted keys, which
/// no target changes. Every other route acts on one review target's workspace,
/// resolved from `?target=` (`main` when absent), so a sign on a pull request
/// lands on that pull request's checkout, not on `main`.
fn dispatch(state: &ServerState, request: &Request, route: Route) -> Outcome {
    if route == Route::Auth {
        return respond(post_auth(state, request));
    }
    // Pull requests are a property of the repository, not of any one target, so
    // this route reads global state and never resolves a workspace.
    if route == Route::Pulls {
        return respond(get_pulls(state));
    }
    let workspace = state.workspace(target_of(request));
    match route {
        Route::Session => respond(get_session(&workspace)),
        Route::Sign => respond(post_sign(&workspace, request)),
        Route::Ask => respond(post_ask(&workspace, request)),
        Route::Rescan => respond(post_rescan(&workspace, request)),
        Route::Events => workspace.open_events(),
        Route::Auth | Route::Pulls => unreachable!("handled above"),
    }
}

/// The review target a request names, defaulting to `main`.
fn target_of(request: &Request) -> &str {
    request
        .query_param(TARGET_PARAM)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(crate::state::MAIN_TARGET)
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
    /// `POST /sign`
    Sign,
    /// `POST /ask`
    Ask,
    /// `POST /rescan`
    Rescan,
    /// `GET /events`
    Events,
    /// `POST /auth`
    Auth,
    /// `GET /pulls`
    Pulls,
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
            "/sign" => Some(Route::Sign),
            "/ask" => Some(Route::Ask),
            "/rescan" => Some(Route::Rescan),
            "/events" => Some(Route::Events),
            "/auth" => Some(Route::Auth),
            "/pulls" => Some(Route::Pulls),
            _ => None,
        }
    }

    /// The single method this route accepts.
    fn method(self) -> Method {
        match self {
            Route::Session | Route::Events | Route::Pulls => Method::Get,
            Route::Sign | Route::Ask | Route::Rescan | Route::Auth => Method::Post,
        }
    }

    /// The body limit this route enforces before parsing.
    fn body_limit(self) -> usize {
        match self {
            Route::Sign => MAX_SIGN_BODY,
            _ => MAX_JSON_BODY,
        }
    }
}

/// What resolving a path and a method produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resolution {
    /// The request may reach this route.
    Handle(Route),
    /// No such route.
    NotFound,
    /// The route exists but not for this method.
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
    // `HEAD` reads like `GET` everywhere the transport can suppress the body.
    // The event stream is not such a place: a stream is not a body.
    let reads_like_get = method == Method::Head && allowed == Method::Get;
    if method == allowed || (reads_like_get && route != Route::Events) {
        Resolution::Handle(route)
    } else {
        Resolution::MethodNotAllowed(allowed)
    }
}

/// The `Allow` header value for a route that accepts one method.
fn allowed_header(method: Method) -> String {
    match method {
        Method::Get => "GET, HEAD".to_string(),
        other => format!("{other:?}").to_uppercase(),
    }
}

// ---------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------

/// `GET /session` — every symbol, with the exact text to sign for each.
fn get_session(workspace: &Workspace) -> Response {
    match workspace.snapshot() {
        Ok(cached) => encode(Status::Ok, &cached.session_response()),
        Err(err) => core_error(&err),
    }
}

/// `GET /pulls` — the open pull requests to offer on the index page.
///
/// Global, not per-target: a pull request belongs to the repository. Always a
/// 200 with a (possibly empty) list — a deployment that lists no pull requests,
/// or one whose listing tool failed, offers only `main` rather than an error the
/// index cannot act on.
fn get_pulls(state: &ServerState) -> Response {
    encode(Status::Ok, &crate::wire::PullsResponse::new(state.pull_requests()))
}

/// `POST /sign` — write the signed events into the repository.
///
/// The entire write path for an approval, and it decides nothing. See this
/// module's documentation for why that is the design: an event that matches no
/// declaration is inert, so there is nothing here worth refusing, and a check
/// at this point would be one a reader has to trust.
fn post_sign(workspace: &Workspace, request: &Request) -> Response {
    let body: SignRequest = match parse_body(request, Route::Sign.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };

    let events: Vec<crate::engine::SignedEvent> =
        body.events.into_iter().map(|event| event.into_engine()).collect();

    match workspace.engine().store_approvals(&events) {
        Ok(stored) => {
            // The `signed` flags have moved, so the cached view is stale — but
            // the declarations have not, so this reuses the current surface and
            // re-reads only the approvals. Re-scanning here is what made a sign
            // take as long as an extraction.
            let _ = workspace.restamp_after_sign();
            workspace.publish_session_change(EventCategory::Signing);
            encode(Status::Ok, &SignResult::stored(stored))
        }
        Err(err) => core_error(&err),
    }
}

/// `POST /ask` — record the reviewer's question about one symbol.
///
/// The other write endpoint, and as small as signing. It writes a question into
/// the index; it never writes a note. An agent answers by writing the Markdown
/// file `symbol-gate feedback` names, with an ordinary file write that nothing
/// in this codebase mediates.
fn post_ask(workspace: &Workspace, request: &Request) -> Response {
    let body: AskRequest = match parse_body(request, Route::Ask.body_limit()) {
        Ok(body) => body,
        Err(response) => return response,
    };
    if body.symbol.trim().is_empty() || body.question.trim().is_empty() {
        return web_error(
            WebErrorCode::BadRequest,
            "a question needs both a symbol and something to ask about it",
        );
    }

    match workspace.engine().ask(&body.symbol, &body.question) {
        Ok(()) => {
            let _ = workspace.rescan();
            workspace.publish_session_change(EventCategory::Feedback);
            encode(Status::Ok, &AskResult::recorded())
        }
        Err(err) => core_error(&err),
    }
}

/// `POST /rescan` — look at the source again.
fn post_rescan(workspace: &Workspace, request: &Request) -> Response {
    if let Err(response) = parse_body::<RescanRequest>(request, Route::Rescan.body_limit()) {
        return response;
    }
    match workspace.rescan() {
        Ok(cached) => {
            workspace.publish_session_change(EventCategory::Rescan);
            encode(Status::Ok, &cached.session_response())
        }
        Err(err) => core_error(&err),
    }
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Parse a JSON body, refusing one that is too large or malformed.
/// `POST /auth` — a NIP-98 login that returns a bearer token.
///
/// The body is one signed NIP-98 event (kind 27235). The server checks the
/// signature and that the key is one of the repository's trusted keys, then
/// mints a session token. It never sees a private key: possession is proven by
/// the signature, exactly as an approval proves it over a declaration.
///
/// Every failure is one 401. Telling a caller which key is untrusted, or that a
/// login was merely stale, hands an attacker nothing, so the reason is carried
/// as text for a real reviewer and the status stays the same.
fn post_auth(state: &ServerState, request: &Request) -> Response {
    if request.body.len() > MAX_JSON_BODY {
        return web_error(WebErrorCode::PayloadTooLarge, "the login event is too large");
    }
    let event = match symbol_gate_core::nostr::Event::parse(&request.body) {
        Ok(event) => event,
        Err(_) => return web_error(WebErrorCode::BadRequest, "the login body is not a Nostr event"),
    };
    match state.login(&event) {
        Ok(login) => encode(Status::Ok, &crate::wire::AuthResult::from_login(&login)),
        Err(err) => web_error(WebErrorCode::Unauthorized, &crate::wire::sanitize_message(&err.message)),
    }
}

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
    // An empty body reads as the empty object: `POST /rescan` carries no
    // arguments, and requiring `{}` from a caller with nothing to say is
    // pedantry. A route whose body is not optional rejects `{}` on its own
    // terms, through its missing fields.
    let bytes: &[u8] = if request.body.is_empty() { b"{}" } else { &request.body };
    serde_json::from_slice(bytes).map_err(|err| {
        web_error(WebErrorCode::BadRequest, &format!("malformed request body: {err}"))
    })
}

/// Serialize one value as a JSON response.
fn encode<T: serde::Serialize>(status: Status, body: &T) -> Response {
    match serde_json::to_vec(body) {
        Ok(bytes) => Response::json(status, bytes),
        // Cannot happen for these types. Failing loudly beats a truncated body.
        Err(err) => web_error(
            WebErrorCode::Internal,
            &format!("cannot render this response as JSON: {err}"),
        ),
    }
}

/// Render a failure the web layer classified itself.
fn web_error(code: WebErrorCode, message: &str) -> Response {
    let (status, body) = ErrorResponse::from_web(code, message);
    encode(status_of(status), &body)
}

/// Render a failure the core classified.
fn core_error(error: &Error) -> Response {
    let (status, body) = ErrorResponse::from_core(error);
    encode(status_of(status), &body)
}

/// Map a numeric status onto the transport's enum.
fn status_of(code: u16) -> Status {
    match code {
        200 => Status::Ok,
        400 => Status::BadRequest,
        404 => Status::NotFound,
        405 => Status::MethodNotAllowed,
        409 => Status::Conflict,
        413 => Status::PayloadTooLarge,
        422 => Status::UnprocessableContent,
        502 => Status::BadGateway,
        _ => Status::InternalServerError,
    }
}

/// Turn any core error into a blocking screen code, for the session route.
///
/// Exported so `state` and this module agree on what a blocking cause is.
pub fn is_blocking(code: ErrorCode) -> bool {
    !matches!(code, ErrorCode::InvalidArgument | ErrorCode::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_route_table_is_exactly_the_documented_endpoints() {
        for (tail, method, expected) in [
            ("/session", Method::Get, Route::Session),
            ("/sign", Method::Post, Route::Sign),
            ("/ask", Method::Post, Route::Ask),
            ("/rescan", Method::Post, Route::Rescan),
            ("/events", Method::Get, Route::Events),
            ("/pulls", Method::Get, Route::Pulls),
        ] {
            let path = format!("{API_PREFIX}{tail}");
            assert_eq!(resolve(&path, method), Resolution::Handle(expected), "{method:?} {path}");
        }
    }

    #[test]
    fn a_path_that_was_never_designed_is_not_found_rather_than_guessed_at() {
        for path in ["/api/v1/items/approve", "/api/v1/notes", "/api/v1/presets", "/api/v2/session"]
        {
            assert_eq!(resolve(path, Method::Get), Resolution::NotFound, "{path}");
        }
    }

    #[test]
    fn a_known_path_with_the_wrong_method_is_405() {
        assert_eq!(
            resolve("/api/v1/session", Method::Post),
            Resolution::MethodNotAllowed(Method::Get)
        );
        assert_eq!(
            resolve("/api/v1/sign", Method::Get),
            Resolution::MethodNotAllowed(Method::Post)
        );
    }

    #[test]
    fn head_reads_like_get_everywhere_but_the_event_stream() {
        assert_eq!(resolve("/api/v1/session", Method::Head), Resolution::Handle(Route::Session));
        // A stream is not a body the transport can suppress.
        assert_eq!(
            resolve("/api/v1/events", Method::Head),
            Resolution::MethodNotAllowed(Method::Get)
        );
    }

    /// The one body whose size scales with the repository is the one carrying
    /// declarations. Everything else is a handful of identifiers.
    #[test]
    fn only_signing_accepts_a_large_body() {
        assert!(Route::Sign.body_limit() > Route::Ask.body_limit());
        assert_eq!(Route::Rescan.body_limit(), MAX_JSON_BODY);
    }

    #[test]
    fn a_message_reaching_the_browser_carries_no_absolute_path() {
        let response = core_error(&Error::new(ErrorCode::Io, "cannot read /Users/x/secret"));
        let body = String::from_utf8(response.body.clone()).expect("utf-8");
        assert!(!body.contains("/Users"), "{body}");
        assert!(body.contains(crate::wire::REDACTED_PATH), "{body}");
    }

}
