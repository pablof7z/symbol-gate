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

/// Port `symbol-gate serve` binds when `--port` is not given.
///
/// Reuses [`symbol_gate_core::nostr::APPROVAL_KIND`] rather than picking an
/// arbitrary number: `29999` already means "this is Symbol Gate" everywhere
/// else in this project, so the default review URL is self-documenting. A
/// fixed default also means that URL survives a restart, so it can be
/// bookmarked or wired into a shell alias instead of hunting the terminal for
/// whatever port the kernel picked this time.
const DEFAULT_PORT: u16 = symbol_gate_core::nostr::APPROVAL_KIND as u16;

/// What `serve` reports once the server has stopped.
#[derive(Debug, Serialize)]
struct ServeResult {
    /// Absolute repository root the application was served for.
    repo_root: String,
    /// The port that was bound: [`DEFAULT_PORT`] unless `--port` said
    /// otherwise, or `0` for an explicitly requested ephemeral port.
    port: u16,
    /// Whether a browser window was opened.
    opened_browser: bool,
}

/// Serve the review application for this repository.
pub fn run(ctx: &Ctx, args: &ServeArgs) -> Result<Outcome> {
    serve(ctx, args.port, !args.no_open)
}

/// Resolve what `--port` means for one invocation.
///
/// An explicit choice always stands, including `0`, which is how a caller
/// asks for an ephemeral port on purpose; an absent flag becomes the fixed
/// default instead of an ephemeral port, so the review URL does not change on
/// every restart.
fn resolve_port(port: Option<u16>) -> u16 {
    port.unwrap_or(DEFAULT_PORT)
}

/// Serve with an explicit browser choice, shared with the bare `review` command.
pub fn serve(ctx: &Ctx, port: Option<u16>, open_browser: bool) -> Result<Outcome> {
    let repo_root = RepoPaths::discover(std::path::Path::new("."))?.root;
    ctx.progress(format!("serving {}", repo_root.display()));

    let port = resolve_port(port);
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
fn launch_review_server(repo_root: PathBuf, open_browser: bool, port: u16) -> anyhow::Result<()> {
    symbol_gate_web::serve(symbol_gate_web::ReviewServerOptions {
        repo_root,
        open_browser,
        port: Some(port),
    })?;
    Ok(())
}

#[cfg(not(feature = "web"))]
fn launch_review_server(repo_root: PathBuf, open_browser: bool, port: u16) -> anyhow::Result<()> {
    let _ = (repo_root, open_browser, port);
    anyhow::bail!(
        "this symbol-gate was built without the `web` feature, so it cannot serve the review \
         application; rebuild the Bazel target `//crates/symbol-gate:symbol-gate`, which enables \
         `web`, or drive the \
         review from the command line with `symbol-gate review list`"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_absent_port_resolves_to_the_fixed_default() {
        assert_eq!(resolve_port(None), DEFAULT_PORT);
        assert_eq!(DEFAULT_PORT, 29999, "the default is meant to be the project's own kind");
    }

    #[test]
    fn an_explicit_port_overrides_the_default() {
        assert_eq!(resolve_port(Some(4173)), 4173);
    }

    #[test]
    fn an_explicit_zero_still_asks_for_an_ephemeral_port() {
        // `--port 0` is how a caller opts back into "let the kernel pick",
        // e.g. to avoid clashing with a `serve` already on the default port.
        assert_eq!(resolve_port(Some(0)), 0);
    }
}
