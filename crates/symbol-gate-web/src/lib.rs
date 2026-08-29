//! The Symbol Gate local review application.
//!
//! `symbol-gate review` launches a loopback HTTP server that serves an embedded
//! browser application and a versioned same-origin JSON API over the Symbol Gate
//! engine. The browser is a review surface, never an authority: every decision,
//! every note, and every signature is applied by the core in this process, and
//! the private signing key never reaches browser JavaScript.
//!
//! # Trust model
//!
//! The server binds `127.0.0.1`, on a fixed port by default (`--port` overrides
//! it, and `--port 0` asks for an ephemeral one instead), and that binding is
//! this product's entire access-control story: there is no request-level token, no
//! `Origin` check, and no other gate on the API or the static bundle. Anything
//! that can reach the bound loopback port is served. A reviewer who needs more
//! than "only processes on this machine can reach it" is expected to front the
//! server with their own reverse proxy. No repository file, browser storage
//! entry, or API payload ever holds a trusted key or private key material.
//!
//! # Layering
//!
//! [`http`] is a self-contained blocking HTTP/1.1 and server-sent-event server
//! with no knowledge of Symbol Gate. [`engine`] is the only boundary to
//! `symbol-gate-core`. [`projection`] turns surfaces and a session into the
//! deterministic symbol tree, [`wire`] carries the protocol types documented in
//! `docs/REVIEW-API.md`, [`state`] holds the server's authoritative snapshot and
//! broadcasts changes, and [`api`] routes requests over it.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

pub mod api;
pub mod auth;
pub mod assets;
pub mod browser;
pub mod engine;
pub mod http;
pub mod projection;
pub mod state;
pub mod wire;

use std::path::PathBuf;

use symbol_gate_core::Result;

/// The API version this build speaks. See `docs/REVIEW-API.md`.
pub const API_VERSION: u32 = 1;

/// The payload schema version carried alongside [`API_VERSION`].
pub const SCHEMA_VERSION: u32 = 1;

/// How to run one local review session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewServerOptions {
    /// Repository root, or any directory inside it.
    pub repo_root: PathBuf,
    /// Whether to open the platform browser at the review URL.
    pub open_browser: bool,
    /// A fixed port, or `None` for an ephemeral one.
    ///
    /// This crate has no opinion of its own about what "unspecified" should
    /// mean — that policy (a fixed default port, so the review URL survives a
    /// restart instead of changing every time) belongs to `symbol-gate serve`,
    /// which resolves an absent `--port` before ever constructing these
    /// options. Here, `None` binds an ephemeral port exactly like `Some(0)`.
    pub port: Option<u16>,
}

impl ReviewServerOptions {
    /// Options for a repository root, opening the browser on an ephemeral port.
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        Self { repo_root: repo_root.into(), open_browser: true, port: None }
    }
}

/// Run the local review server until the process is interrupted.
///
/// Blocks. Returns only on a fatal error or a clean shutdown; every stream this
/// process opened dies with the returned value.
pub fn serve(options: ReviewServerOptions) -> Result<()> {
    // A repository whose policy will not load is still worth serving. The
    // reviewer opened a browser expecting to be told what is wrong, and a
    // process that exits to a terminal they may not be looking at tells them
    // nothing — so an unopenable repository becomes the one blocking screen
    // rather than an early return.
    let engine: Box<dyn engine::Engine> =
        match engine::workspace::WorkspaceEngine::open(&options.repo_root) {
            Ok(engine) => Box::new(engine),
            Err(err) => Box::new(engine::blocked::BlockedEngine::new(&options.repo_root, err)),
        };
    serve_with_engine(engine, &options)
}

/// Run the review server over an already-constructed engine.
///
/// Split out so integration tests can drive the complete HTTP surface without a
/// repository, an extractor, or a signing key.
pub fn serve_with_engine(
    engine: Box<dyn engine::Engine>,
    options: &ReviewServerOptions,
) -> Result<()> {
    let server = state::ReviewServer::bind(engine, options)?;
    server.run()
}
