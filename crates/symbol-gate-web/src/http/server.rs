//! The loopback listener, its connection thread pool, and request dispatch.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen.

use std::net::SocketAddr;
use std::time::Duration;

use symbol_gate_core::Result;

use super::request::Request;
use super::response::Response;
use super::sse::EventStream;

/// What a handler decided to do with one request.
pub enum Outcome {
    /// Send this response and continue with the connection.
    Respond(Response),
    /// Hand the connection to a long-lived event stream.
    ///
    /// The connection leaves the pool: it belongs to the stream until the client
    /// disconnects or the server shuts down.
    Stream(EventStream),
}

/// Application logic for one request.
///
/// `Send + Sync` because every connection thread calls the same handler.
pub trait Handler: Send + Sync {
    /// Handle one request.
    ///
    /// Returning an `Err` is a bug, not a client error: a handler renders client
    /// errors as responses so that no failure path can leak an internal message
    /// to the browser unshaped.
    fn handle(&self, request: &Request) -> Result<Outcome>;
}

/// How the listener is configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// A fixed port, or `None` for an ephemeral one.
    pub port: Option<u16>,
    /// Largest request body accepted, in bytes.
    pub max_body_bytes: usize,
    /// Connection threads kept for ordinary requests.
    ///
    /// Bounded so a client that opens connections without sending anything
    /// cannot exhaust the machine; event streams are counted separately because
    /// they are long-lived by design.
    pub worker_threads: usize,
    /// Largest number of concurrent event streams.
    pub max_streams: usize,
    /// How long a connection may stay idle between requests.
    pub idle_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: None,
            max_body_bytes: 4 * 1024 * 1024,
            worker_threads: 16,
            max_streams: 8,
            idle_timeout: Duration::from_secs(120),
        }
    }
}

/// A bound loopback HTTP server.
pub struct Server {
    /// The address actually bound, including the resolved ephemeral port.
    local_addr: SocketAddr,
}

impl Server {
    /// Bind `127.0.0.1` and prepare to serve.
    ///
    /// Loopback only, never `0.0.0.0`: a review session is for the person at this
    /// machine, and binding a routable interface would expose it to the network.
    pub fn bind(config: ServerConfig) -> Result<Server> {
        let _ = config;
        todo!("W-HTTP: bind 127.0.0.1 and record the resolved port")
    }

    /// The bound address, whose port the review URL is built from.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The origin string a same-origin request must present.
    pub fn origin(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// Accept and serve connections until the process is interrupted.
    pub fn run(self, handler: Box<dyn Handler>) -> Result<()> {
        let _ = handler;
        todo!("W-HTTP: accept loop, bounded worker pool, keep-alive, stream handoff")
    }
}
