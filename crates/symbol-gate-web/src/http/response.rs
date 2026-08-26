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
    /// 422 Unprocessable Content.
    ///
    /// A well-formed request refused on the current state's merits — a missing
    /// source-owned summary, a session not ready to sign. The reviewer's move,
    /// not a client bug and not ours.
    UnprocessableContent,
    /// 500 Internal Server Error.
    InternalServerError,
    /// 502 Bad Gateway.
    ///
    /// An external process this server delegated to failed, was unavailable, or
    /// was cancelled. Neither our fault nor the client's, so it must not read as
    /// an application error.
    BadGateway,
    /// 503 Service Unavailable.
    ///
    /// The one answer to a request for an event stream when every stream slot is
    /// taken: the condition is temporary and the client may retry.
    ServiceUnavailable,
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
            Status::UnprocessableContent => 422,
            Status::InternalServerError => 500,
            Status::BadGateway => 502,
            Status::ServiceUnavailable => 503,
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
            Status::UnprocessableContent => "Unprocessable Content",
            Status::InternalServerError => "Internal Server Error",
            Status::BadGateway => "Bad Gateway",
            Status::ServiceUnavailable => "Service Unavailable",
        }
    }

    /// Whether a response with this status may carry a body at all.
    ///
    /// 204 and 304 carry neither a body nor a `Content-Length`; announcing a zero
    /// length on a 304 would tell a cache the stored body is empty.
    pub fn allows_body(self) -> bool {
        !matches!(self, Status::NoContent | Status::NotModified)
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
        self.write_inner(writer, true)
    }

    /// Write the response, optionally suppressing the body.
    ///
    /// The suppressed form is how `HEAD` is served: the length is computed from
    /// the body the handler built, so a `HEAD` and a `GET` can never disagree.
    pub(crate) fn write_inner(&self, writer: &mut impl Write, include_body: bool) -> Result<()> {
        let carries_body = self.status.allows_body();
        let mut head = Vec::with_capacity(160 + self.headers.len() * 48);
        // One buffer for the whole head so a keep-alive connection cannot leave a
        // half-written status line behind on a short write.
        write_bytes(&mut head, b"HTTP/1.1 ");
        write_bytes(&mut head, self.status.code().to_string().as_bytes());
        write_bytes(&mut head, b" ");
        write_bytes(&mut head, self.status.reason().as_bytes());
        write_bytes(&mut head, b"\r\n");

        for (name, value) in &self.headers {
            // Framing headers belong to the server, not the handler: a handler-set
            // length or connection token could desynchronize the connection.
            if is_reserved(name) || !is_token(name) {
                continue;
            }
            write_bytes(&mut head, name.as_bytes());
            write_bytes(&mut head, b": ");
            write_bytes(&mut head, sanitize_value(value).as_bytes());
            write_bytes(&mut head, b"\r\n");
        }

        if carries_body {
            write_bytes(&mut head, b"Content-Length: ");
            write_bytes(&mut head, self.body.len().to_string().as_bytes());
            write_bytes(&mut head, b"\r\n");
        }
        write_bytes(&mut head, b"Connection: ");
        write_bytes(&mut head, if self.keep_alive { b"keep-alive" } else { b"close" });
        write_bytes(&mut head, b"\r\n\r\n");

        writer.write_all(&head)?;
        if include_body && carries_body {
            // Written verbatim: a body is bytes the handler already encoded.
            writer.write_all(&self.body)?;
        }
        writer.flush()?;
        Ok(())
    }
}

/// Headers the server always writes itself.
fn is_reserved(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("transfer-encoding")
}

/// Whether a header name is a legal token, and so cannot forge a header break.
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// Strip anything from a header value that could end the header block early.
///
/// Response splitting is the whole reason: one stray CRLF in a value turns the
/// rest of the response into attacker-chosen headers.
fn sanitize_value(value: &str) -> String {
    value.chars().filter(|c| *c != '\r' && *c != '\n' && *c != '\0').collect()
}

/// Append to an in-memory head buffer, which cannot fail.
fn write_bytes(buffer: &mut Vec<u8>, bytes: &[u8]) {
    buffer.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(response: &Response, include_body: bool) -> String {
        let mut out = Vec::new();
        response.write_inner(&mut out, include_body).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn writes_status_headers_length_and_body() {
        let response = Response::json(Status::Ok, b"{\"a\":1}".to_vec());
        let text = render(&response, true);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.contains("Content-Type: application/json; charset=utf-8\r\n"));
        assert!(text.contains("Cache-Control: no-store\r\n"));
        assert!(text.contains("Content-Length: 7\r\n"));
        assert!(text.contains("Connection: keep-alive\r\n"));
        assert!(text.ends_with("\r\n\r\n{\"a\":1}"));
    }

    #[test]
    fn head_suppresses_the_body_but_not_the_length() {
        let response = Response::with_body(Status::Ok, "text/plain", b"hello".to_vec());
        let text = render(&response, false);
        assert!(text.contains("Content-Length: 5\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
        assert!(!text.contains("hello"));
    }

    #[test]
    fn close_is_reflected_in_the_connection_header() {
        let text = render(&Response::new(Status::BadRequest).close(), true);
        assert!(text.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
    }

    #[test]
    fn bodyless_statuses_carry_no_length() {
        for status in [Status::NoContent, Status::NotModified] {
            let response = Response::new(status).body(b"ignored".to_vec());
            let text = render(&response, true);
            assert!(!text.contains("Content-Length"), "{text}");
            assert!(text.ends_with("\r\n\r\n"), "{text}");
        }
    }

    #[test]
    fn handler_framing_headers_are_ignored() {
        let response = Response::new(Status::Ok)
            .header("Content-Length", "999")
            .header("Connection", "close")
            .header("Transfer-Encoding", "chunked")
            .body(b"ab".to_vec());
        let text = render(&response, true);
        assert!(text.contains("Content-Length: 2\r\n"));
        assert!(!text.contains("999"));
        assert!(!text.to_ascii_lowercase().contains("chunked"));
        assert!(text.contains("Connection: keep-alive\r\n"));
    }

    #[test]
    fn header_values_cannot_split_the_response() {
        let response = Response::new(Status::Ok)
            .header("X-Evil", "a\r\nX-Injected: yes")
            .header("Bad Name", "v");
        let text = render(&response, true);
        assert!(text.contains("X-Evil: aX-Injected: yes\r\n"), "{text}");
        assert!(!text.contains("\r\nX-Injected:"));
        assert!(!text.contains("Bad Name"));
    }

    #[test]
    fn body_bytes_are_written_verbatim() {
        let body = vec![0u8, 0xff, b'\n', 0x80];
        let mut out = Vec::new();
        Response::with_body(Status::Ok, "application/octet-stream", body.clone())
            .write_to(&mut out)
            .unwrap();
        assert!(out.ends_with(&body));
    }

    #[test]
    fn status_codes_and_reasons_are_stable() {
        for (status, code, reason) in [
            (Status::Ok, 200, "OK"),
            (Status::MethodNotAllowed, 405, "Method Not Allowed"),
            (Status::PayloadTooLarge, 413, "Payload Too Large"),
            (Status::UnprocessableContent, 422, "Unprocessable Content"),
            (Status::InternalServerError, 500, "Internal Server Error"),
            (Status::BadGateway, 502, "Bad Gateway"),
            (Status::ServiceUnavailable, 503, "Service Unavailable"),
        ] {
            assert_eq!(status.code(), code);
            assert_eq!(status.reason(), reason);
            // Every one of these carries an error envelope the frontend renders.
            assert!(status.allows_body());
        }
    }

    #[test]
    fn the_new_statuses_render_a_body_the_frontend_can_read() {
        for status in [Status::UnprocessableContent, Status::BadGateway] {
            let text = render(&Response::json(status, b"{\"error\":{}}".to_vec()), true);
            assert!(text.starts_with(&format!("HTTP/1.1 {} {}\r\n", status.code(), status.reason())));
            assert!(text.contains("Content-Length: 12\r\n"));
            assert!(text.ends_with("{\"error\":{}}"));
        }
    }
}
