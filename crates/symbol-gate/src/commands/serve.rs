//! `symbol-gate serve`, and the bare `symbol-gate review`.
//!
//! Both open the review application against this repository. The CLI itself
//! carries no server: the web crate is optional, and a binary built without it
//! says so rather than pretending to serve.

use std::path::PathBuf;

use serde::Serialize;
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::{Error, ErrorCode, Result};

use crate::cli::ServeArgs;
use crate::commands::Ctx;
use crate::json::Outcome;

/// What `serve` reports once the server has stopped.
#[derive(Debug, Serialize)]
struct ServeResult {
    /// Absolute repository root the application was served for.
    repo_root: String,
    /// The requested port, absent when an ephemeral port was chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    /// Whether a browser window was opened.
    opened_browser: bool,
}

/// Serve the review application for this repository.
pub fn run(ctx: &Ctx, args: &ServeArgs) -> Result<Outcome> {
    serve(ctx, args.port, !args.no_open)
}

/// Serve with an explicit browser choice, shared with the bare `review` command.
pub fn serve(ctx: &Ctx, port: Option<u16>, open_browser: bool) -> Result<Outcome> {
    let repo_root = RepoPaths::discover(std::path::Path::new("."))?.root;
    ctx.progress(format!("serving {}", repo_root.display()));

    launch_review_server(repo_root.clone(), open_browser, port).map_err(|err| {
        Error::new(ErrorCode::InvalidArgument, format!("{err:#}"))
    })?;

    Outcome::lines(
        &ServeResult {
            repo_root: repo_root.display().to_string(),
            port,
            opened_browser: open_browser,
        },
        vec![format!("served {}", repo_root.display())],
    )
}

// The `web` feature's dependency is declared by the symbol-gate-web change.
//
// `serve` returns `symbol_gate_core::Result`, not `anyhow::Result`: letting the
// core error survive the boundary keeps its `ErrorCode` intact for the exit-code
// mapping instead of flattening it into a string. `?` coerces it here.
#[cfg(feature = "web")]
fn launch_review_server(
    repo_root: PathBuf,
    open_browser: bool,
    port: Option<u16>,
) -> anyhow::Result<()> {
    symbol_gate_web::serve(symbol_gate_web::ReviewServerOptions {
        repo_root,
        open_browser,
        port,
    })?;
    Ok(())
}

#[cfg(not(feature = "web"))]
fn launch_review_server(
    repo_root: PathBuf,
    open_browser: bool,
    port: Option<u16>,
) -> anyhow::Result<()> {
    let _ = (repo_root, open_browser, port);
    anyhow::bail!(
        "this symbol-gate was built without the `web` feature, so it cannot serve the review \
         application; rebuild with `cargo build -p symbol-gate --features web`, or drive the \
         review from the command line with `symbol-gate review list`"
    )
}
