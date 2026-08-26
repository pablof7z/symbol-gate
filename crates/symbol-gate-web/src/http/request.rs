//! HTTP/1.1 request parsing.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen; other workers are
//! compiling against them.

use std::collections::BTreeMap;
use std::io::BufRead;

use symbol_gate_core::Result;

/// The request methods this server accepts. Anything else is rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    /// A safe read.
    Get,
    /// A mutating request, which additionally requires a same-origin `Origin`.
    Post,
    /// A preflight or capability probe.
    Options,
    /// A read whose body is discarded.
    Head,
}

impl Method {
    /// Parse a method token, or `None` when this server does not accept it.
    pub fn parse(token: &str) -> Option<Method> {
        match token {
            "GET" => Some(Method::Get),
            "POST" => Some(Method::Post),
            "OPTIONS" => Some(Method::Options),
            "HEAD" => Some(Method::Head),
            _ => None,
        }
    }

    /// Whether this method may change server state.
    pub fn is_mutating(self) -> bool {
        matches!(self, Method::Post)
    }
}

/// One parsed request.
#[derive(Debug, Clone)]
pub struct Request {
    /// The request method.
    pub method: Method,
    /// Percent-decoded path with no query string, always beginning with `/`.
    pub path: String,
    /// Parsed query parameters, percent-decoded.
    pub query: BTreeMap<String, String>,
    /// Header names lowercased; values trimmed.
    pub headers: BTreeMap<String, String>,
    /// The request body, empty for methods that carry none.
    pub body: Vec<u8>,
}

impl Request {
    /// Read one request from a buffered connection.
    ///
    /// `Ok(None)` means the peer closed the connection cleanly between requests.
    pub fn read_from(reader: &mut impl BufRead, max_body: usize) -> Result<Option<Request>> {
        let _ = (reader, max_body);
        todo!("W-HTTP: parse request line, headers, and a Content-Length body")
    }

    /// One header value by lowercase name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// One query parameter by name.
    pub fn query_param(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }

    /// The bearer credential from `Authorization`, when the scheme is `Bearer`.
    pub fn bearer_token(&self) -> Option<&str> {
        let _ = self;
        todo!("W-HTTP: split the Authorization header on the Bearer scheme")
    }

    /// Whether the client asked to keep the connection open.
    pub fn wants_keep_alive(&self) -> bool {
        let _ = self;
        todo!("W-HTTP: HTTP/1.1 defaults to keep-alive unless Connection: close")
    }
}

/// Percent-decode one URL component into UTF-8.
pub fn percent_decode(raw: &str) -> Result<String> {
    let _ = raw;
    todo!("W-HTTP: percent-decode, rejecting malformed escapes and invalid UTF-8")
}
