//! A self-contained blocking HTTP/1.1 and server-sent-event server.
//!
//! Deliberately dependency-free. The product's promise is a local review tool
//! that needs no daemon, no hosted service, and no network access; pulling an
//! async runtime and a framework in to serve one loopback origin to one browser
//! would cost far more than it buys. The traffic is a handful of same-origin
//! connections from a client this crate also ships.
//!
//! Nothing here knows what Symbol Gate is. It parses requests, writes responses,
//! and streams events.

pub mod request;
pub mod response;
pub mod server;
pub mod sse;

pub use request::{Method, Request};
pub use response::{Response, Status};
pub use server::{Handler, Outcome, Server, ServerConfig, ServerHandle};
pub use sse::{Event, EventSink, EventStream};
