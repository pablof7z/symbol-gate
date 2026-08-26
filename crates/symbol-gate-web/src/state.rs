//! The review server's authoritative state and its event fan-out.
//!
//! Owned by worker W-STATE. Placeholder: W-STATE replaces this file wholesale.

use symbol_gate_core::Result;

use crate::engine::Engine;
use crate::ReviewServerOptions;

/// A bound review server with its engine, token, and event sink.
pub struct ReviewServer {
    _private: (),
}

impl ReviewServer {
    /// Bind the loopback listener and mint this process's session token.
    pub fn bind(engine: Box<dyn Engine>, options: &ReviewServerOptions) -> Result<ReviewServer> {
        let _ = (engine, options);
        todo!("W-STATE: bind, mint the token, build the handler, open the browser")
    }

    /// Serve until the process is interrupted.
    pub fn run(self) -> Result<()> {
        todo!("W-STATE: run the HTTP server")
    }
}
