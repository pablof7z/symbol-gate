//! HTTP/1.1 request parsing.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen; other workers are
//! compiling against them.

use std::collections::BTreeMap;
use std::io::{BufRead, Read};

use symbol_gate_core::{Error, ErrorCode, Result};

/// Largest request line accepted, in bytes.
///
/// Every limit in this file bounds the read itself rather than checking a buffer
/// afterwards, so a client that never sends a terminator cannot make the server
/// allocate on its behalf.
const MAX_REQUEST_LINE: usize = 8 * 1024;

/// Largest single header line accepted, in bytes.
const MAX_HEADER_LINE: usize = 8 * 1024;

/// Largest total header block accepted, in bytes.
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Largest number of header fields accepted.
const MAX_HEADERS: usize = 100;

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
        match read_request(reader, max_body) {
            ReadOutcome::Parsed(request) => Ok(Some(request)),
            ReadOutcome::Closed => Ok(None),
            ReadOutcome::Failed(failure) => Err(failure.into_error()),
        }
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
        let raw = self.header("authorization")?;
        let (scheme, credential) = raw.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        let credential = credential.trim_matches(|c| c == ' ' || c == '\t');
        // An empty credential is not a credential: `Some("")` would compare equal
        // to an empty expected token and authorize the request.
        if credential.is_empty() {
            None
        } else {
            Some(credential)
        }
    }

    /// Whether the client asked to keep the connection open.
    ///
    /// HTTP/1.0 requests are normalized at parse time by synthesizing
    /// `Connection: close`, so the version need not be carried in this frozen shape.
    pub fn wants_keep_alive(&self) -> bool {
        match self.header("connection") {
            Some(value) => {
                !value.split(',').any(|token| token.trim().eq_ignore_ascii_case("close"))
            }
            None => true,
        }
    }
}

/// Percent-decode one URL component into UTF-8.
///
/// Rejects rather than replaces: a component that cannot be decoded exactly is a
/// client error, and a lossy `U+FFFD` would silently turn a target the caller
/// cannot have meant into one that resolves.
pub fn percent_decode(raw: &str) -> Result<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex_value);
            let low = bytes.get(index + 2).copied().and_then(hex_value);
            match (high, low) {
                (Some(high), Some(low)) => {
                    out.push((high << 4) | low);
                    index += 3;
                }
                _ => return Err(malformed("malformed percent escape in request target")),
            }
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| malformed("request target is not valid UTF-8"))
}

/// What one read attempt produced.
///
/// Richer than the public `Result<Option<Request>>` because the server has to
/// answer a bad request with a *specific* status, and a status cannot be
/// recovered from an `ErrorCode` alone.
pub(crate) enum ReadOutcome {
    /// A complete, validated request.
    Parsed(Request),
    /// The peer closed cleanly at a request boundary.
    Closed,
    /// The request is unusable.
    Failed(ParseFailure),
}

/// Why a request could not be parsed.
#[derive(Debug)]
pub(crate) enum ParseFailure {
    /// The socket failed, or went idle past its read timeout.
    Io(std::io::Error),
    /// The declared body is larger than the configured limit.
    TooLarge,
    /// A method this server does not implement.
    UnsupportedMethod,
    /// Anything else malformed.
    ///
    /// The reason is a fixed string, never client bytes: an echoed reason is a
    /// reflection primitive into whatever reads the response.
    Malformed(&'static str),
}

impl ParseFailure {
    /// Convert to the crate-wide error type with the most specific code.
    pub(crate) fn into_error(self) -> Error {
        match self {
            ParseFailure::Io(err) => Error::new(ErrorCode::Io, err.to_string()).with_source(err),
            ParseFailure::TooLarge => {
                Error::new(ErrorCode::InvalidArgument, "request body exceeds the configured limit")
            }
            ParseFailure::UnsupportedMethod => {
                Error::new(ErrorCode::InvalidArgument, "unsupported request method")
            }
            ParseFailure::Malformed(reason) => malformed(reason),
        }
    }
}

/// Read and validate one request, distinguishing every failure the server must
/// answer differently.
pub(crate) fn read_request(reader: &mut impl BufRead, max_body: usize) -> ReadOutcome {
    let line = match read_line(reader, MAX_REQUEST_LINE) {
        Line::Text(text) => text,
        // Zero bytes at a request boundary is the only clean end of a connection.
        Line::Eof => return ReadOutcome::Closed,
        Line::Truncated => {
            return ReadOutcome::Failed(ParseFailure::Malformed("truncated request line"))
        }
        Line::TooLong => {
            return ReadOutcome::Failed(ParseFailure::Malformed("request line too long"))
        }
        Line::NotUtf8 => {
            return ReadOutcome::Failed(ParseFailure::Malformed("request line is not valid UTF-8"))
        }
        Line::Io(err) => return ReadOutcome::Failed(ParseFailure::Io(err)),
    };

    let (method, target, version) = match split_request_line(&line) {
        Ok(parts) => parts,
        Err(failure) => return ReadOutcome::Failed(failure),
    };

    let (path, query) = match split_target(target) {
        Ok(parts) => parts,
        Err(failure) => return ReadOutcome::Failed(failure),
    };

    let mut headers = match read_headers(reader) {
        Ok(headers) => headers,
        Err(failure) => return ReadOutcome::Failed(failure),
    };

    // HTTP/1.0 defaults to closing. Normalizing here keeps the version out of the
    // frozen `Request` shape while still giving `wants_keep_alive` the right answer.
    if version == Version::Http10 {
        headers.map.entry("connection".to_string()).or_insert_with(|| "close".to_string());
    }

    let body = match read_body(reader, &headers, max_body) {
        Ok(body) => body,
        Err(failure) => return ReadOutcome::Failed(failure),
    };

    ReadOutcome::Parsed(Request { method, path, query, headers: headers.map, body })
}

/// The HTTP versions this server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Version {
    Http10,
    Http11,
}

/// Split `METHOD SP TARGET SP HTTP/1.x` into its three exact tokens.
fn split_request_line(line: &str) -> std::result::Result<(Method, &str, Version), ParseFailure> {
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ParseFailure::Malformed("malformed request line"));
    };
    if target.is_empty() {
        return Err(ParseFailure::Malformed("empty request target"));
    }
    let version = match version {
        "HTTP/1.1" => Version::Http11,
        "HTTP/1.0" => Version::Http10,
        _ => return Err(ParseFailure::Malformed("unsupported HTTP version")),
    };
    // Checked last so that an unknown method on an otherwise well-formed line is
    // answered with 405 rather than 400.
    let method = Method::parse(method).ok_or(ParseFailure::UnsupportedMethod)?;
    Ok((method, target, version))
}

/// Split the target on its first `?`, then decode and validate both halves.
fn split_target(
    target: &str,
) -> std::result::Result<(String, BTreeMap<String, String>), ParseFailure> {
    let (raw_path, raw_query) = match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    };

    let path =
        percent_decode(raw_path).map_err(|_| ParseFailure::Malformed("undecodable request path"))?;
    validate_path(&path)?;

    let mut query = BTreeMap::new();
    for pair in raw_query.split('&').filter(|pair| !pair.is_empty()) {
        let (raw_key, raw_value) = match pair.split_once('=') {
            Some((key, value)) => (key, value),
            None => (pair, ""),
        };
        let key = percent_decode(raw_key)
            .map_err(|_| ParseFailure::Malformed("undecodable query parameter"))?;
        let value = percent_decode(raw_value)
            .map_err(|_| ParseFailure::Malformed("undecodable query parameter"))?;
        // First occurrence wins: with a duplicated key, a later value must never be
        // able to override the token or key the server already read from the first.
        query.entry(key).or_insert(value);
    }
    Ok((path, query))
}

/// Reject any decoded path that could escape the intended root.
///
/// Decoding happens exactly once, so a re-encoded escape (`%252e%252e`) survives
/// as a literal `%2e%2e` and is rejected here rather than decoded again. Decoding
/// twice is how a traversal filter gets defeated.
fn validate_path(path: &str) -> std::result::Result<(), ParseFailure> {
    if !path.starts_with('/') {
        return Err(ParseFailure::Malformed("request path is not origin-form"));
    }
    if path.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(ParseFailure::Malformed("control character in request path"));
    }
    if path.contains('\\') {
        return Err(ParseFailure::Malformed("backslash in request path"));
    }
    if path.split('/').any(|segment| segment == "..") {
        return Err(ParseFailure::Malformed("parent segment in request path"));
    }
    let lowered = path.to_ascii_lowercase();
    for encoded in ["%2e", "%2f", "%5c", "%00"] {
        if lowered.contains(encoded) {
            return Err(ParseFailure::Malformed("re-encoded escape in request path"));
        }
    }
    Ok(())
}

/// Headers plus the one field the body length depends on.
struct Headers {
    map: BTreeMap<String, String>,
    content_length: Option<usize>,
}

/// Read header lines until the blank line, enforcing every bound.
fn read_headers(reader: &mut impl BufRead) -> std::result::Result<Headers, ParseFailure> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    let mut content_length: Option<usize> = None;
    let mut total = 0usize;
    let mut count = 0usize;

    loop {
        let line = match read_line(reader, MAX_HEADER_LINE) {
            Line::Text(text) => text,
            Line::Eof | Line::Truncated => {
                return Err(ParseFailure::Malformed("truncated header block"))
            }
            Line::TooLong => return Err(ParseFailure::Malformed("header line too long")),
            Line::NotUtf8 => return Err(ParseFailure::Malformed("header is not valid UTF-8")),
            Line::Io(err) => return Err(ParseFailure::Io(err)),
        };
        if line.is_empty() {
            return Ok(Headers { map, content_length });
        }

        total = total.saturating_add(line.len() + 2);
        if total > MAX_HEADER_BYTES {
            return Err(ParseFailure::Malformed("header block too large"));
        }
        count += 1;
        if count > MAX_HEADERS {
            return Err(ParseFailure::Malformed("too many headers"));
        }
        // An obs-fold continuation is a smuggling shape, and nothing this server
        // speaks to emits one.
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(ParseFailure::Malformed("folded header line"));
        }

        let Some((name, value)) = line.split_once(':') else {
            return Err(ParseFailure::Malformed("header without a colon"));
        };
        // Whitespace before the colon is the classic request-smuggling shape.
        if name.is_empty() || name.ends_with(' ') || name.ends_with('\t') {
            return Err(ParseFailure::Malformed("malformed header name"));
        }
        if !name.bytes().all(is_token_byte) {
            return Err(ParseFailure::Malformed("invalid character in header name"));
        }
        let name = name.to_ascii_lowercase();
        let value = value.trim_matches(|c| c == ' ' || c == '\t').to_string();

        match name.as_str() {
            "transfer-encoding" => {
                // We ship the only client and it never chunks. Accepting one next to
                // a `Content-Length` is exactly how a request gets smuggled.
                return Err(ParseFailure::Malformed("transfer-encoding is not accepted"));
            }
            "content-length" => {
                let parsed = parse_content_length(&value)?;
                if let Some(existing) = content_length {
                    if existing != parsed {
                        return Err(ParseFailure::Malformed("conflicting content-length headers"));
                    }
                }
                content_length = Some(parsed);
                map.insert(name, parsed.to_string());
            }
            _ => match map.get_mut(&name) {
                // Repeated fields are comma-combined, which is what a list-valued
                // header such as `Connection` means anyway.
                Some(existing) => {
                    existing.push_str(", ");
                    existing.push_str(&value);
                }
                None => {
                    map.insert(name, value);
                }
            },
        }
    }
}

/// Parse a `Content-Length` value, accepting only bare digits.
fn parse_content_length(value: &str) -> std::result::Result<usize, ParseFailure> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseFailure::Malformed("malformed content-length"));
    }
    value.parse::<usize>().map_err(|_| ParseFailure::Malformed("content-length out of range"))
}

/// Read exactly `Content-Length` body bytes, refusing an oversized one unread.
fn read_body(
    reader: &mut impl BufRead,
    headers: &Headers,
    max_body: usize,
) -> std::result::Result<Vec<u8>, ParseFailure> {
    let Some(length) = headers.content_length else {
        return Ok(Vec::new());
    };
    // Checked before a single body byte is buffered, so the limit bounds memory
    // and not merely which requests are accepted.
    if length > max_body {
        return Err(ParseFailure::TooLarge);
    }
    let mut body = Vec::with_capacity(length);
    match reader.take(length as u64).read_to_end(&mut body) {
        Ok(read) if read == length => Ok(body),
        Ok(_) => Err(ParseFailure::Malformed("truncated request body")),
        Err(err) => Err(ParseFailure::Io(err)),
    }
}

/// One line read attempt.
enum Line {
    /// A complete line with its terminator stripped.
    Text(String),
    /// Zero bytes were available; the peer closed at a boundary.
    Eof,
    /// Bytes arrived but the line never terminated.
    Truncated,
    /// The line exceeded its limit.
    TooLong,
    /// The line was not valid UTF-8.
    NotUtf8,
    /// The socket failed or timed out.
    Io(std::io::Error),
}

/// Read one CRLF-terminated line, never buffering more than `limit` bytes.
fn read_line(reader: &mut impl BufRead, limit: usize) -> Line {
    let mut buffer = Vec::new();
    // `take` bounds the read itself, so a client that never sends a CRLF cannot
    // grow this buffer past the limit.
    let read = match reader.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut buffer) {
        Ok(read) => read,
        Err(err) => return Line::Io(err),
    };
    if read == 0 {
        return Line::Eof;
    }
    if !buffer.ends_with(b"\n") {
        return if read > limit { Line::TooLong } else { Line::Truncated };
    }
    buffer.pop();
    if buffer.ends_with(b"\r") {
        buffer.pop();
    }
    match String::from_utf8(buffer) {
        Ok(text) => Line::Text(text),
        Err(_) => Line::NotUtf8,
    }
}

/// Whether a byte is legal in a header field name (RFC 9110 `token`).
fn is_token_byte(byte: u8) -> bool {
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
}

/// One hex digit's value.
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A malformed-input error with a fixed, non-echoing message.
fn malformed(reason: &str) -> Error {
    Error::new(ErrorCode::Malformed, reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn parse(raw: &str) -> Result<Option<Request>> {
        let mut cursor = Cursor::new(raw.as_bytes().to_vec());
        Request::read_from(&mut cursor, 1024)
    }

    fn parse_bytes(raw: Vec<u8>, max_body: usize) -> Result<Option<Request>> {
        let mut cursor = Cursor::new(raw);
        Request::read_from(&mut cursor, max_body)
    }

    fn request_with(headers: &[(&str, &str)]) -> Request {
        Request {
            method: Method::Get,
            path: "/".to_string(),
            query: BTreeMap::new(),
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body: Vec::new(),
        }
    }

    #[test]
    fn parses_a_get_with_query() {
        let request = parse("GET /api/v1/symbol?key=a%20b&flag HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(request.method, Method::Get);
        assert_eq!(request.path, "/api/v1/symbol");
        assert_eq!(request.query_param("key"), Some("a b"));
        assert_eq!(request.query_param("flag"), Some(""));
        assert_eq!(request.header("host"), Some("x"));
        assert!(request.body.is_empty());
    }

    #[test]
    fn parses_a_post_body_and_lowercases_header_names() {
        let request = parse("POST /api/v1/sign HTTP/1.1\r\nContent-Length: 5\r\nX-Odd:  \tv \r\n\r\nhello")
            .unwrap()
            .unwrap();
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.body, b"hello");
        assert_eq!(request.header("x-odd"), Some("v"));
    }

    #[test]
    fn clean_close_at_a_boundary_is_none() {
        assert!(parse("").unwrap().is_none());
    }

    #[test]
    fn truncated_request_is_an_error() {
        assert!(parse("GET / HTTP/1.1\r\nHost: x\r\n").is_err());
        assert!(parse("GET / HTTP/1.1").is_err());
        assert!(parse("POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhi").is_err());
    }

    #[test]
    fn duplicate_content_length_conflict_is_rejected() {
        assert!(parse("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello")
            .is_err());
        // Identical duplicates are consistent and therefore usable.
        let request = parse("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5\r\n\r\nhello")
            .unwrap()
            .unwrap();
        assert_eq!(request.body, b"hello");
    }

    #[test]
    fn transfer_encoding_is_rejected_alone_and_alongside_content_length() {
        assert!(parse("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n").is_err());
        assert!(parse(
            "POST / HTTP/1.1\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\nhello"
        )
        .is_err());
    }

    #[test]
    fn body_over_the_limit_is_rejected() {
        let mut raw = b"POST / HTTP/1.1\r\nContent-Length: 40\r\n\r\n".to_vec();
        raw.extend(std::iter::repeat_n(b'x', 40));
        let err = parse_bytes(raw, 8).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn oversized_request_line_is_rejected() {
        let mut raw = b"GET /".to_vec();
        raw.extend(std::iter::repeat_n(b'a', MAX_REQUEST_LINE * 2));
        raw.extend_from_slice(b" HTTP/1.1\r\n\r\n");
        assert!(parse_bytes(raw, 1024).is_err());
    }

    #[test]
    fn oversized_header_block_is_rejected() {
        let mut raw = b"GET / HTTP/1.1\r\n".to_vec();
        // Each line is individually legal; the block as a whole is not.
        let line = format!("X-Pad: {}\r\n", "a".repeat(1000));
        for _ in 0..90 {
            raw.extend_from_slice(line.as_bytes());
        }
        raw.extend_from_slice(b"\r\n");
        assert!(parse_bytes(raw, 1024).is_err());
    }

    #[test]
    fn too_many_headers_is_rejected() {
        let mut raw = b"GET / HTTP/1.1\r\n".to_vec();
        for index in 0..MAX_HEADERS + 5 {
            raw.extend_from_slice(format!("X-P{index}: v\r\n").as_bytes());
        }
        raw.extend_from_slice(b"\r\n");
        assert!(parse_bytes(raw, 1024).is_err());
    }

    #[test]
    fn oversized_single_header_line_is_rejected() {
        let mut raw = b"GET / HTTP/1.1\r\nX-Pad: ".to_vec();
        raw.extend(std::iter::repeat_n(b'a', MAX_HEADER_LINE * 2));
        raw.extend_from_slice(b"\r\n\r\n");
        assert!(parse_bytes(raw, 1024).is_err());
    }

    #[test]
    fn non_numeric_content_length_is_rejected_rather_than_defaulted() {
        // Defaulting any of these to zero would leave the declared bytes in the
        // stream, and the next keep-alive read would parse them as a request line.
        for header in [
            "Content-Length: +5",
            "Content-Length: -5",
            "Content-Length: 5.0",
            "Content-Length: 0x5",
            "Content-Length: five",
            "Content-Length: 1a",
            "Content-Length: 5 5",
            "Content-Length:",
            "Content-Length: 99999999999999999999999999",
        ] {
            let raw = format!("POST /x HTTP/1.1\r\n{header}\r\n\r\nhello");
            let err = parse(&raw).unwrap_err();
            assert_eq!(err.code, ErrorCode::Malformed, "accepted {header}");
        }
        // Leading zeros are still bare digits, so they parse as the length they are.
        let request = parse("POST /x HTTP/1.1\r\nContent-Length: 005\r\n\r\nhello").unwrap().unwrap();
        assert_eq!(request.body, b"hello");
    }

    #[test]
    fn smuggling_shaped_headers_are_rejected() {
        assert!(parse("GET / HTTP/1.1\r\nContent-Length : 0\r\n\r\n").is_err());
        assert!(parse("GET / HTTP/1.1\r\nHost: a\r\n b\r\n\r\n").is_err());
        assert!(parse("GET / HTTP/1.1\r\nno-colon\r\n\r\n").is_err());
        assert!(parse("GET / HTTP/1.1\r\nContent-Length: 1a\r\n\r\n").is_err());
    }

    #[test]
    fn adversarial_paths_never_escape_the_root() {
        for target in [
            "/../etc/passwd",
            "/%2e%2e/x",
            "/a/../../b",
            "/a%00b",
            "/a\\b",
            "/%252e%252e/x",
            "/%2E%2E/x",
            "/a/%2e%2e/b",
            "http://evil.example/x",
            "/%5c..%5c",
        ] {
            let raw = format!("GET {target} HTTP/1.1\r\n\r\n");
            let outcome = parse(&raw);
            let rejected = match outcome {
                Err(_) => true,
                Ok(Some(request)) => {
                    // Anything accepted must be a literal, root-anchored path.
                    request.path.starts_with('/')
                        && !request.path.split('/').any(|segment| segment == "..")
                        && !request.path.contains('\\')
                        && !request.path.contains('\0')
                }
                Ok(None) => false,
            };
            assert!(rejected, "target escaped validation: {target}");
        }
    }

    #[test]
    fn safe_encoded_paths_still_decode() {
        let request = parse("GET /assets/a%20b.js HTTP/1.1\r\n\r\n").unwrap().unwrap();
        assert_eq!(request.path, "/assets/a b.js");
        // A single dot segment is not traversal and is left as the literal it is.
        let request = parse("GET /a/./b HTTP/1.1\r\n\r\n").unwrap().unwrap();
        assert_eq!(request.path, "/a/./b");
    }

    #[test]
    fn percent_decode_rejects_malformed_escapes_and_invalid_utf8() {
        assert!(percent_decode("%").is_err());
        assert!(percent_decode("%A").is_err());
        assert!(percent_decode("%ZZ").is_err());
        assert!(percent_decode("%GG").is_err());
        assert!(percent_decode("ok%2Fok").is_ok());
        // Lone continuation byte: not valid UTF-8, and never replaced lossily.
        assert!(percent_decode("%FF").is_err());
        assert!(percent_decode("%C3%28").is_err());
        assert_eq!(percent_decode("%C3%A9").unwrap(), "é");
    }

    #[test]
    fn malformed_escapes_in_a_target_are_a_parse_error() {
        assert!(parse("GET /%ZZ HTTP/1.1\r\n\r\n").is_err());
        assert!(parse("GET /%FF HTTP/1.1\r\n\r\n").is_err());
        assert!(parse("GET /ok?k=%A HTTP/1.1\r\n\r\n").is_err());
    }

    #[test]
    fn unknown_method_and_version_are_distinguished() {
        let mut cursor = Cursor::new(b"DELETE / HTTP/1.1\r\n\r\n".to_vec());
        assert!(matches!(
            read_request(&mut cursor, 1024),
            ReadOutcome::Failed(ParseFailure::UnsupportedMethod)
        ));
        let mut cursor = Cursor::new(b"GET / HTTP/2.0\r\n\r\n".to_vec());
        assert!(matches!(
            read_request(&mut cursor, 1024),
            ReadOutcome::Failed(ParseFailure::Malformed(_))
        ));
    }

    #[test]
    fn bearer_token_accepts_only_the_bearer_scheme() {
        assert_eq!(request_with(&[("authorization", "Bearer x")]).bearer_token(), Some("x"));
        assert_eq!(request_with(&[("authorization", "bearer x")]).bearer_token(), Some("x"));
        assert_eq!(request_with(&[("authorization", "BEARER  x ")]).bearer_token(), Some("x"));
        assert_eq!(request_with(&[("authorization", "Basic x")]).bearer_token(), None);
        assert_eq!(request_with(&[("authorization", "Bearer")]).bearer_token(), None);
        assert_eq!(request_with(&[("authorization", "Bearer ")]).bearer_token(), None);
        assert_eq!(request_with(&[]).bearer_token(), None);
    }

    #[test]
    fn keep_alive_defaults_by_version_and_honors_close() {
        assert!(request_with(&[]).wants_keep_alive());
        assert!(!request_with(&[("connection", "close")]).wants_keep_alive());
        assert!(!request_with(&[("connection", "CLOSE")]).wants_keep_alive());
        assert!(!request_with(&[("connection", "keep-alive, close")]).wants_keep_alive());
        assert!(request_with(&[("connection", "keep-alive")]).wants_keep_alive());

        let request = parse("GET / HTTP/1.0\r\n\r\n").unwrap().unwrap();
        assert!(!request.wants_keep_alive());
        let request = parse("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n").unwrap().unwrap();
        assert!(request.wants_keep_alive());
    }

    #[test]
    fn repeated_headers_are_comma_combined() {
        let request = parse("GET / HTTP/1.1\r\nConnection: keep-alive\r\nConnection: close\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(request.header("connection"), Some("keep-alive, close"));
        assert!(!request.wants_keep_alive());
    }

    #[test]
    fn duplicate_query_keys_keep_the_first() {
        let request = parse("GET /x?token=good&token=evil HTTP/1.1\r\n\r\n").unwrap().unwrap();
        assert_eq!(request.query_param("token"), Some("good"));
    }

    #[test]
    fn two_requests_parse_from_one_buffer() {
        let mut cursor =
            Cursor::new(b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\n\r\n".to_vec());
        assert_eq!(Request::read_from(&mut cursor, 64).unwrap().unwrap().path, "/a");
        assert_eq!(Request::read_from(&mut cursor, 64).unwrap().unwrap().path, "/b");
        assert!(Request::read_from(&mut cursor, 64).unwrap().is_none());
    }
}
