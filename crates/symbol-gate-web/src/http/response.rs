//! HTTP/1.1 response building and writing.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen.

use std::collections::BTreeMap;
use std::io::Write;

use symbol_gate_core::Result;

/// The status codes this server emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// 200 OK.
    Ok,
    /// 204 No Content.
    NoContent,
    /// 304 Not Modified.
    NotModified,
    /// 400 Bad Request.
    BadRequest,
    /// 401 Unauthorized.
    Unauthorized,
    /// 403 Forbidden.
    Forbidden,
    /// 404 Not Found.
    NotFound,
    /// 405 Method Not Allowed.
    MethodNotAllowed,
    /// 409 Conflict.
    Conflict,
    /// 413 Payload Too Large.
    PayloadTooLarge,
    /// 500 Internal Server Error.
    InternalServerError,
}

impl Status {
    /// The numeric status code.
    pub fn code(self) -> u16 {
        match self {
            Status::Ok => 200,
            Status::NoContent => 204,
            Status::NotModified => 304,
            Status::BadRequest => 400,
            Status::Unauthorized => 401,
            Status::Forbidden => 403,
            Status::NotFound => 404,
            Status::MethodNotAllowed => 405,
            Status::Conflict => 409,
            Status::PayloadTooLarge => 413,
            Status::InternalServerError => 500,
        }
    }

    /// The conventional reason phrase.
    pub fn reason(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::NoContent => "No Content",
            Status::NotModified => "Not Modified",
            Status::BadRequest => "Bad Request",
            Status::Unauthorized => "Unauthorized",
            Status::Forbidden => "Forbidden",
            Status::NotFound => "Not Found",
            Status::MethodNotAllowed => "Method Not Allowed",
            Status::Conflict => "Conflict",
            Status::PayloadTooLarge => "Payload Too Large",
            Status::InternalServerError => "Internal Server Error",
        }
    }
}

/// One complete response, or the decision to hand the socket to an event stream.
#[derive(Debug, Clone)]
pub struct Response {
    /// The status line status.
    pub status: Status,
    /// Response headers, names as written.
    pub headers: BTreeMap<String, String>,
    /// The response body.
    pub body: Vec<u8>,
    /// Whether the connection may be reused after this response.
    pub keep_alive: bool,
}

impl Response {
    /// An empty response with the given status.
    pub fn new(status: Status) -> Self {
        Self { status, headers: BTreeMap::new(), body: Vec::new(), keep_alive: true }
    }

    /// A response with a body and an explicit content type.
    pub fn with_body(status: Status, content_type: &str, body: Vec<u8>) -> Self {
        Self::new(status).header("Content-Type", content_type).body(body)
    }

    /// A `application/json; charset=utf-8` response carrying already-encoded JSON.
    pub fn json(status: Status, body: Vec<u8>) -> Self {
        Self::with_body(status, "application/json; charset=utf-8", body)
            .header("Cache-Control", "no-store")
    }

    /// Set one header, replacing any existing value.
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.insert(name.to_string(), value.into());
        self
    }

    /// Replace the body.
    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    /// Mark the connection as not reusable.
    pub fn close(mut self) -> Self {
        self.keep_alive = false;
        self
    }

    /// Write the complete response to a connection.
    pub fn write_to(&self, writer: &mut impl Write) -> Result<()> {
        let _ = writer;
        todo!("W-HTTP: status line, headers, Content-Length, blank line, body")
    }
}
