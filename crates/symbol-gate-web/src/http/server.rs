//! The loopback listener, its connection thread pool, and request dispatch.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen.

use std::collections::BTreeMap;
use std::io::{BufReader, Read};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use symbol_gate_core::{Error, ErrorCode, Result};

use super::request::{read_request, Method, ParseFailure, ReadOutcome, Request};
use super::response::{Response, Status};
use super::sse::{EventStream, StreamCloser};

/// How long a write to an event-stream socket may stall before the client is
/// given up on.
///
/// A wedged browser must not be able to pin a thread for the life of the process.
const STREAM_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the shutdown nudge waits for a loopback connect.
const SHUTDOWN_NUDGE_TIMEOUT: Duration = Duration::from_millis(250);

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
    ///
    /// This transport has no opinion on what "unspecified" should mean — that
    /// policy (a fixed default so the review URL survives a restart) lives in
    /// `symbol-gate serve`, which resolves it before a `ServerConfig` is ever
    /// built. Here, `None` and `Some(0)` bind identically: the kernel picks.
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
    listener: TcpListener,
    config: ServerConfig,
    shutdown: Arc<AtomicBool>,
    streams: Arc<StreamRegistry>,
}

impl Server {
    /// Bind `127.0.0.1` and prepare to serve.
    ///
    /// Loopback only, never `0.0.0.0`: a review session is for the person at this
    /// machine, and binding a routable interface would expose it to the network.
    pub fn bind(config: ServerConfig) -> Result<Server> {
        let port = config.port.unwrap_or(0);
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = TcpListener::bind(addr).map_err(|err| bind_error(addr, port, &err))?;
        // Read back rather than trusting the request: with port 0 the kernel picks,
        // and the review URL is built from whatever it picked.
        let local_addr = listener
            .local_addr()
            .map_err(|err| Error::new(ErrorCode::Io, format!("cannot read bound address: {err}")))?;
        Ok(Server {
            local_addr,
            listener,
            config,
            shutdown: Arc::new(AtomicBool::new(false)),
            streams: Arc::new(StreamRegistry::new()),
        })
    }

    /// The bound address, whose port the review URL is built from.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The origin string a same-origin request must present.
    pub fn origin(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// A handle that stops this server from another thread.
    ///
    /// Taken before [`Server::run`] consumes the server. No signal handler is
    /// installed here: the process owner decides what a signal means.
    pub fn handle(&self) -> ServerHandle {
        ServerHandle {
            addr: self.local_addr,
            workers: worker_count(&self.config),
            shutdown: Arc::clone(&self.shutdown),
            streams: Arc::clone(&self.streams),
        }
    }

    /// Accept and serve connections until the process is interrupted.
    pub fn run(self, handler: Box<dyn Handler>) -> Result<()> {
        let context = Arc::new(Context {
            handler: Arc::from(handler),
            config: self.config.clone(),
            shutdown: Arc::clone(&self.shutdown),
            streams: Arc::clone(&self.streams),
        });
        let listener = Arc::new(self.listener);
        let workers = worker_count(&self.config);

        let mut joins = Vec::with_capacity(workers);
        for index in 0..workers {
            let listener = Arc::clone(&listener);
            let context = Arc::clone(&context);
            let join = std::thread::Builder::new()
                .name(format!("symbol-gate-http-{index}"))
                .spawn(move || accept_loop(&listener, &context))
                .map_err(|err| {
                    Error::new(ErrorCode::Io, format!("cannot spawn connection thread: {err}"))
                })?;
            joins.push(join);
        }

        for join in joins {
            // A panicking connection thread must not take the server down with it;
            // the accept loop is restarted by nothing, but the others keep serving.
            let _ = join.join();
        }
        // Nothing may outlive the listener: every stream is closed before returning.
        self.streams.close_all();
        Ok(())
    }
}

/// A handle that stops a running [`Server`].
pub struct ServerHandle {
    addr: SocketAddr,
    workers: usize,
    shutdown: Arc<AtomicBool>,
    streams: Arc<StreamRegistry>,
}

impl ServerHandle {
    /// Stop accepting, end every event stream, and let `run` return.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.streams.close_all();
        // A blocking `accept` does not observe a flag, so each worker is woken with
        // one loopback connection that it immediately drops.
        for _ in 0..self.workers {
            let _ = TcpStream::connect_timeout(&self.addr, SHUTDOWN_NUDGE_TIMEOUT);
        }
    }

    /// Whether shutdown has been requested.
    pub fn is_shutting_down(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }
}

/// Everything a connection thread needs, cloned once instead of per connection.
struct Context {
    handler: Arc<dyn Handler>,
    config: ServerConfig,
    shutdown: Arc<AtomicBool>,
    streams: Arc<StreamRegistry>,
}

/// At least one worker, whatever the configuration says.
fn worker_count(config: &ServerConfig) -> usize {
    config.worker_threads.max(1)
}

/// Shape a failed bind so a taken fixed port explains itself.
///
/// Port `0` never lands here for the reason the caller thinks: the kernel
/// always has a free ephemeral port, so a failure at `0` is something else
/// (permissions, an exhausted namespace) and gets the plain OS message. A
/// taken fixed port is a different case entirely — almost always another
/// `symbol-gate serve` still holding it — so it is answered with something a
/// reviewer can act on instead of a bare `os error 48`.
fn bind_error(addr: SocketAddr, port: u16, err: &std::io::Error) -> Error {
    if port != 0 && err.kind() == std::io::ErrorKind::AddrInUse {
        return Error::new(
            ErrorCode::Io,
            format!(
                "port {port} is already in use, most likely by another `symbol-gate serve`; \
                 pass `--port` to choose a different one, for example to review a second \
                 repository at the same time"
            ),
        );
    }
    Error::new(ErrorCode::Io, format!("cannot bind {addr}: {err}"))
}

/// Accept connections until shutdown or the listener dies.
fn accept_loop(listener: &TcpListener, context: &Context) {
    loop {
        if context.shutdown.load(Ordering::SeqCst) {
            return;
        }
        match listener.accept() {
            Ok((stream, _peer)) => {
                if context.shutdown.load(Ordering::SeqCst) {
                    return;
                }
                serve_connection(stream, context);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => continue,
            // Anything else means the listener is gone; there is nothing to retry.
            Err(_) => return,
        }
    }
}

/// Serve one connection, request after request, until it must close.
fn serve_connection(stream: TcpStream, context: &Context) {
    // Zero is not a legal socket timeout, and an unbounded one would let a client
    // that opens a connection and says nothing hold a worker forever.
    let idle = context.config.idle_timeout.max(Duration::from_millis(1));
    let _ = stream.set_read_timeout(Some(idle));
    let _ = stream.set_write_timeout(Some(idle.max(STREAM_WRITE_TIMEOUT)));
    let _ = stream.set_nodelay(true);

    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut writer = stream;

    loop {
        match read_request(&mut reader, context.config.max_body_bytes) {
            ReadOutcome::Closed => return,
            ReadOutcome::Failed(failure) => {
                // A client's bad request is answered and forgotten; it is never an
                // error out of the server itself.
                if let Some(response) = failure_response(&failure) {
                    let _ = response.write_to(&mut writer);
                    // A rejected body is never read, so bytes are usually still in
                    // flight. Closing on top of them resets the connection and the
                    // client loses the status we just wrote, so whatever already
                    // arrived is discarded first.
                    drain_pending(&writer);
                }
                return;
            }
            ReadOutcome::Parsed(request) => {
                if !serve_request(&request, &mut writer, context) {
                    return;
                }
            }
        }
    }
}

/// Serve one parsed request; `false` means the connection is finished.
fn serve_request(request: &Request, writer: &mut TcpStream, context: &Context) -> bool {
    let client_keep_alive = request.wants_keep_alive();
    let suppress_body = request.method == Method::Head;

    match context.handler.handle(request) {
        Ok(Outcome::Respond(mut response)) => {
            let keep_alive = client_keep_alive
                && response.keep_alive
                && !context.shutdown.load(Ordering::SeqCst);
            response.keep_alive = keep_alive;
            if response.write_inner(writer, !suppress_body).is_err() {
                return false;
            }
            keep_alive
        }
        Ok(Outcome::Stream(stream)) => {
            hand_off_stream(stream, writer, context);
            false
        }
        Err(_) => {
            // A handler bug is answered with a bare 500: the message may name a
            // path, a symbol, or a signer, and none of that belongs on the wire.
            let _ = Response::new(Status::InternalServerError)
                .close()
                .write_inner(writer, !suppress_body);
            false
        }
    }
}

/// Move the connection out of the pool and into a stream thread.
fn hand_off_stream(stream: EventStream, writer: &mut TcpStream, context: &Context) {
    let Ok(socket) = writer.try_clone() else {
        return;
    };
    let Ok(registry_socket) = writer.try_clone() else {
        return;
    };

    // The cap is enforced here as well as in the sink, so no handler can hand back
    // more long-lived threads than the configuration allows.
    let Some(id) =
        context.streams.try_register(stream.closer(), registry_socket, context.config.max_streams)
    else {
        let _ = Response::new(Status::ServiceUnavailable).close().write_to(writer);
        return;
    };

    // A stream socket is never read again, so only the write timeout matters.
    let _ = socket.set_write_timeout(Some(STREAM_WRITE_TIMEOUT));
    let streams = Arc::clone(&context.streams);
    let spawned = std::thread::Builder::new().name(format!("symbol-gate-sse-{id}")).spawn(
        move || {
            let mut socket = socket;
            let _ = stream.run(&mut socket);
            let _ = socket.shutdown(Shutdown::Both);
            streams.release(id);
        },
    );
    if spawned.is_err() {
        context.streams.release(id);
    }
}

/// Discard whatever the peer has already sent, without ever waiting for more.
///
/// Non-blocking on purpose: the worker is on its way back to the accept loop and
/// must not spend its read timeout waiting on a client it has already answered.
fn drain_pending(socket: &TcpStream) {
    /// Enough for a rejected request's opening bytes; a client with more than
    /// this outstanding is not one worth being polite to.
    const DRAIN_LIMIT: usize = 64 * 1024;

    if socket.set_nonblocking(true).is_err() {
        return;
    }
    // `&TcpStream` reads from the same socket without taking ownership of it.
    let mut source = socket;
    let mut scratch = [0u8; 4096];
    let mut drained = 0usize;
    while drained < DRAIN_LIMIT {
        match source.read(&mut scratch) {
            Ok(0) => break,
            Ok(read) => drained += read,
            Err(_) => break,
        }
    }
    let _ = socket.set_nonblocking(false);
}

/// The response a client's unparsable request earns, if any.
fn failure_response(failure: &ParseFailure) -> Option<Response> {
    let status = match failure {
        // A dead or silent socket has nobody left to answer.
        ParseFailure::Io(_) => return None,
        ParseFailure::TooLarge => Status::PayloadTooLarge,
        ParseFailure::UnsupportedMethod => Status::MethodNotAllowed,
        ParseFailure::Malformed(_) => Status::BadRequest,
    };
    // Always closed: after a framing failure the connection's byte stream can no
    // longer be trusted to start a new request where we think it does.
    Some(Response::new(status).close())
}

/// Live event streams, so shutdown can end every one of them.
struct StreamRegistry {
    entries: Mutex<BTreeMap<u64, StreamEntry>>,
    next_id: AtomicU64,
}

/// One live stream's two ways to be ended.
struct StreamEntry {
    closer: StreamCloser,
    socket: TcpStream,
}

impl StreamRegistry {
    fn new() -> StreamRegistry {
        StreamRegistry { entries: Mutex::new(BTreeMap::new()), next_id: AtomicU64::new(1) }
    }

    /// Register a stream, or refuse it when the cap is reached.
    fn try_register(&self, closer: StreamCloser, socket: TcpStream, max: usize) -> Option<u64> {
        let mut entries = self.lock();
        if entries.len() >= max.max(1) {
            return None;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        entries.insert(id, StreamEntry { closer, socket });
        Some(id)
    }

    /// Forget a stream that has already ended.
    fn release(&self, id: u64) {
        self.lock().remove(&id);
    }

    /// End every live stream.
    fn close_all(&self) {
        let entries = std::mem::take(&mut *self.lock());
        for entry in entries.into_values() {
            entry.closer.close();
            // Also shut the socket down: a stream blocked mid-write would not see
            // the close message until its write timeout expired.
            let _ = entry.socket.shutdown(Shutdown::Both);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, StreamEntry>> {
        match self.entries.lock() {
            Ok(guard) => guard,
            // A panicked stream thread must not make shutdown impossible.
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::sse::{Event, EventSink};
    use std::io::{BufRead, Read, Write};
    use std::thread::JoinHandle;
    use std::time::Instant;

    /// Long enough that a loaded machine is not mistaken for a hung one, short
    /// enough that a real hang fails the test instead of the suite timing out.
    const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);

    struct TestHandler {
        sink: EventSink,
    }

    impl Handler for TestHandler {
        fn handle(&self, request: &Request) -> Result<Outcome> {
            let response = match request.path.as_str() {
                "/hello" => Response::with_body(Status::Ok, "text/plain", b"hi".to_vec()),
                "/echo" => {
                    Response::with_body(Status::Ok, "text/plain", request.body.clone())
                }
                "/path" => Response::with_body(
                    Status::Ok,
                    "text/plain",
                    request.path.clone().into_bytes(),
                ),
                "/boom" => return Err(Error::new(ErrorCode::Io, "/secret/path leaked")),
                "/events" => {
                    return match self.sink.subscribe(Event::new("hello", "{\"revision\":1}")) {
                        Some(stream) => Ok(Outcome::Stream(stream)),
                        None => Ok(Outcome::Respond(
                            Response::new(Status::ServiceUnavailable).close(),
                        )),
                    }
                }
                _ => Response::new(Status::NotFound),
            };
            Ok(Outcome::Respond(response))
        }
    }

    struct TestServer {
        addr: SocketAddr,
        handle: ServerHandle,
        join: Option<JoinHandle<()>>,
        sink: EventSink,
    }

    impl TestServer {
        fn start(config: ServerConfig) -> TestServer {
            let sink = EventSink::with_max_streams(config.max_streams);
            let server = Server::bind(config).expect("bind");
            let addr = server.local_addr();
            let handle = server.handle();
            let handler = TestHandler { sink: sink.clone() };
            let join = std::thread::spawn(move || {
                server.run(Box::new(handler)).expect("run");
            });
            TestServer { addr, handle, join: Some(join), sink }
        }

        fn connect(&self) -> Conn {
            Conn::open(self.addr)
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.handle.shutdown();
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    fn config() -> ServerConfig {
        ServerConfig {
            port: None,
            max_body_bytes: 1024,
            worker_threads: 4,
            max_streams: 2,
            idle_timeout: Duration::from_secs(5),
        }
    }

    struct Parsed {
        status: u16,
        headers: BTreeMap<String, String>,
        body: Vec<u8>,
    }

    struct Conn {
        reader: BufReader<TcpStream>,
        writer: TcpStream,
    }

    impl Conn {
        fn open(addr: SocketAddr) -> Conn {
            let stream = TcpStream::connect_timeout(&addr, CLIENT_TIMEOUT).expect("connect");
            stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
            stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
            Conn { reader: BufReader::new(stream.try_clone().unwrap()), writer: stream }
        }

        fn send(&mut self, raw: &[u8]) {
            self.writer.write_all(raw).expect("write request");
            self.writer.flush().unwrap();
        }

        /// Send without requiring the peer to still be listening.
        ///
        /// A request the server rejects mid-read is exactly the case where the
        /// write half dies before the last byte goes out.
        fn send_best_effort(&mut self, raw: &[u8]) {
            let _ = self.writer.write_all(raw);
            let _ = self.writer.flush();
        }

        fn read_response(&mut self) -> Option<Parsed> {
            let mut line = String::new();
            if self.reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let status =
                line.split(' ').nth(1).and_then(|code| code.parse::<u16>().ok()).expect("status");
            let mut headers = BTreeMap::new();
            loop {
                let mut header = String::new();
                if self.reader.read_line(&mut header).ok()? == 0 {
                    return None;
                }
                let header = header.trim_end_matches(['\r', '\n']).to_string();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').expect("header");
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
            }
            let length: usize =
                headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
            let mut body = vec![0u8; length];
            if length > 0 {
                self.reader.read_exact(&mut body).ok()?;
            }
            Some(Parsed { status, headers, body })
        }

        /// Read the exact number of bytes the peer has, up to `max`, until the
        /// connection ends.
        fn read_to_end(&mut self) -> Vec<u8> {
            let mut out = Vec::new();
            let _ = self.reader.read_to_end(&mut out);
            out
        }
    }

    /// Poll a condition instead of sleeping for a fixed duration.
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + CLIENT_TIMEOUT;
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        condition()
    }

    #[test]
    fn binds_loopback_on_an_ephemeral_port() {
        let server = TestServer::start(config());
        assert!(server.addr.ip().is_loopback());
        assert_ne!(server.addr.port(), 0);
        assert_eq!(server.handle.addr, server.addr);
    }

    #[test]
    fn an_explicit_port_zero_still_asks_for_an_ephemeral_port() {
        // `symbol-gate serve --port 0` relies on this: it is the caller's way
        // of asking for an ephemeral port on purpose, not a request for
        // whatever fixed default lives above this layer.
        let mut cfg = config();
        cfg.port = Some(0);
        let server = Server::bind(cfg).expect("bind");
        assert_ne!(server.local_addr().port(), 0);
    }

    #[test]
    fn a_taken_fixed_port_fails_with_a_message_instead_of_binding_elsewhere() {
        let first = TestServer::start(config());
        let taken_port = first.addr.port();

        let mut second_config = config();
        second_config.port = Some(taken_port);
        let err = match Server::bind(second_config) {
            Ok(_) => panic!("a taken fixed port must not silently bind a different one"),
            Err(err) => err,
        };

        assert_eq!(err.code, ErrorCode::Io);
        assert!(err.message.contains(&taken_port.to_string()), "{}", err.message);
        assert!(err.message.contains("already in use"), "{}", err.message);
        assert!(err.message.contains("--port"), "{}", err.message);
    }

    #[test]
    fn round_trips_a_get_and_a_post() {
        let server = TestServer::start(config());

        let mut conn = server.connect();
        conn.send(b"GET /hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let response = conn.read_response().expect("response");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hi");
        assert_eq!(response.headers.get("content-length").map(String::as_str), Some("2"));

        let mut conn = server.connect();
        conn.send(b"POST /echo HTTP/1.1\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        let response = conn.read_response().expect("response");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
    }

    #[test]
    fn serves_two_requests_on_one_keep_alive_connection() {
        let server = TestServer::start(config());
        let mut conn = server.connect();

        conn.send(b"GET /hello HTTP/1.1\r\nHost: x\r\n\r\n");
        let first = conn.read_response().expect("first response");
        assert_eq!(first.status, 200);
        assert_eq!(first.headers.get("connection").map(String::as_str), Some("keep-alive"));

        conn.send(b"POST /echo HTTP/1.1\r\nContent-Length: 2\r\n\r\nok");
        let second = conn.read_response().expect("second response");
        assert_eq!(second.status, 200);
        assert_eq!(second.body, b"ok");
    }

    #[test]
    fn connection_close_ends_the_connection_after_one_response() {
        let server = TestServer::start(config());
        let mut conn = server.connect();

        conn.send(b"GET /hello HTTP/1.1\r\nConnection: close\r\n\r\n");
        let response = conn.read_response().expect("response");
        assert_eq!(response.headers.get("connection").map(String::as_str), Some("close"));

        // The peer is gone: a second request gets nothing back.
        conn.send(b"GET /hello HTTP/1.1\r\n\r\n");
        assert!(conn.read_to_end().is_empty());
    }

    #[test]
    fn head_sends_headers_without_a_body() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"HEAD /hello HTTP/1.1\r\nConnection: close\r\n\r\n");

        // Parsing with the declared length would block forever if a body were sent,
        // so the raw bytes are checked instead.
        let raw = String::from_utf8(conn.read_to_end()).unwrap();
        assert!(raw.starts_with("HTTP/1.1 200 OK\r\n"), "{raw}");
        assert!(raw.contains("Content-Length: 2\r\n"), "{raw}");
        assert!(raw.ends_with("\r\n\r\n"), "{raw}");
        assert!(!raw.contains("hi"));
    }

    #[test]
    fn body_over_the_limit_is_answered_with_413() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        let body = vec![b'x'; 4096];
        let mut raw = format!("POST /echo HTTP/1.1\r\nContent-Length: {}\r\n\r\n", body.len())
            .into_bytes();
        raw.extend_from_slice(&body);
        conn.send(&raw);

        let response = conn.read_response().expect("response");
        assert_eq!(response.status, 413);
        assert_eq!(response.headers.get("connection").map(String::as_str), Some("close"));
    }

    #[test]
    fn chunked_transfer_encoding_is_rejected() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"POST /echo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n");
        assert_eq!(conn.read_response().expect("response").status, 400);
    }

    #[test]
    fn conflicting_content_length_headers_are_rejected() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(
            b"POST /echo HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello",
        );
        assert_eq!(conn.read_response().expect("response").status, 400);
    }

    #[test]
    fn a_signed_content_length_cannot_desynchronize_a_keep_alive_connection() {
        let server = TestServer::start(config());
        // If `+5` were read as "no body", the five bytes would still be in the
        // stream and `GET /` would be parsed as the next request on this connection.
        let mut conn = server.connect();
        conn.send_best_effort(b"POST /echo HTTP/1.1\r\nContent-Length: +5\r\n\r\nGET /");

        let response = conn.read_response().expect("response");
        assert_eq!(response.status, 400);
        assert_eq!(response.headers.get("connection").map(String::as_str), Some("close"));
        // Nothing further is served on it: the leftover bytes get no second answer.
        assert!(conn.read_to_end().is_empty());

        for header in ["Content-Length: -5", "Content-Length: five", "Content-Length: 5.0"] {
            let mut conn = server.connect();
            conn.send_best_effort(format!("POST /echo HTTP/1.1\r\n{header}\r\n\r\nhello").as_bytes());
            assert_eq!(conn.read_response().expect("response").status, 400, "accepted {header}");
        }
    }

    #[test]
    fn oversized_request_line_and_header_block_are_rejected() {
        let server = TestServer::start(config());

        // Eight times the request-line limit: rejected on the bounded read, so the
        // rest of it is never buffered.
        let mut conn = server.connect();
        let mut raw = b"GET /".to_vec();
        raw.extend(vec![b'a'; 64 * 1024]);
        raw.extend_from_slice(b" HTTP/1.1\r\n\r\n");
        conn.send_best_effort(&raw);
        let status = conn.read_response().map(|response| response.status);
        assert_eq!(status, Some(400), "oversized request line: {status:?}");

        let mut conn = server.connect();
        let mut raw = b"GET /hello HTTP/1.1\r\n".to_vec();
        for index in 0..200 {
            raw.extend_from_slice(format!("X-Pad{index}: {}\r\n", "a".repeat(900)).as_bytes());
        }
        raw.extend_from_slice(b"\r\n");
        conn.send_best_effort(&raw);
        let status = conn.read_response().map(|response| response.status);
        assert!(status.is_none() || status == Some(400), "{status:?}");

        // The server survived both and still serves.
        let mut conn = server.connect();
        conn.send(b"GET /hello HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert_eq!(conn.read_response().expect("response").status, 200);
    }

    #[test]
    fn adversarial_paths_are_rejected_over_the_socket() {
        let server = TestServer::start(config());
        for target in [
            "/../etc/passwd",
            "/%2e%2e/x",
            "/a/../../b",
            "/a%00b",
            "/a\\b",
            "/%252e%252e/x",
            "/path/%2e%2e/%2e%2e/etc",
        ] {
            let mut conn = server.connect();
            conn.send(format!("GET {target} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes());
            let response = conn.read_response().expect("response");
            assert_eq!(response.status, 400, "target {target} was not rejected");
        }
    }

    #[test]
    fn malformed_escapes_and_invalid_utf8_are_answered_with_400() {
        let server = TestServer::start(config());
        for target in ["/%", "/%A", "/%ZZ", "/%FF", "/%C3%28", "/ok?k=%A"] {
            let mut conn = server.connect();
            conn.send(format!("GET {target} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes());
            let response = conn.read_response().expect("response");
            assert_eq!(response.status, 400, "target {target} was not rejected");
        }
    }

    #[test]
    fn an_unknown_method_is_answered_with_405() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"DELETE /hello HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert_eq!(conn.read_response().expect("response").status, 405);
    }

    #[test]
    fn a_handler_error_renders_a_bare_500_and_the_server_keeps_serving() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"GET /boom HTTP/1.1\r\n\r\n");
        let response = conn.read_response().expect("response");
        assert_eq!(response.status, 500);
        assert!(response.body.is_empty());
        // The handler's message named a path; none of it reached the wire.
        let rendered = format!("{:?}{:?}", response.headers, response.body);
        assert!(!rendered.contains("secret"));

        let mut conn = server.connect();
        conn.send(b"GET /hello HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert_eq!(conn.read_response().expect("response").status, 200);
    }

    #[test]
    fn an_idle_connection_is_dropped_without_holding_the_only_worker() {
        let mut config = config();
        config.worker_threads = 1;
        config.idle_timeout = Duration::from_millis(150);
        let server = TestServer::start(config);

        // One connection that opens and says nothing, holding the single worker.
        let silent = server.connect();
        let started = Instant::now();

        let mut conn = server.connect();
        conn.send(b"GET /hello HTTP/1.1\r\nConnection: close\r\n\r\n");
        let response = conn.read_response().expect("second connection was never served");
        let elapsed = started.elapsed();

        assert_eq!(response.status, 200);
        // Served only after the idle connection timed out, and well before the
        // client's own timeout: the worker came back.
        assert!(elapsed >= Duration::from_millis(100), "served too early: {elapsed:?}");
        assert!(elapsed < Duration::from_secs(3), "worker was held: {elapsed:?}");
        drop(silent);
    }

    #[test]
    fn an_event_stream_receives_the_greeting_and_published_events() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"GET /events HTTP/1.1\r\nConnection: keep-alive\r\n\r\n");

        let mut head = String::new();
        loop {
            let mut line = String::new();
            conn.reader.read_line(&mut line).expect("head line");
            let done = line.trim_end_matches(['\r', '\n']).is_empty();
            head.push_str(&line);
            if done {
                break;
            }
        }
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        assert!(head.contains("Content-Type: text/event-stream\r\n"));
        assert!(head.contains("Cache-Control: no-store\r\n"));
        assert!(head.contains("X-Accel-Buffering: no\r\n"));

        let mut greeting = String::new();
        conn.reader.read_line(&mut greeting).unwrap();
        assert_eq!(greeting, "event: hello\n");

        assert!(wait_until(|| server.sink.subscriber_count() == 1));
        server.sink.publish(&Event::new("session", "{\"revision\":2}"));

        let mut seen = String::new();
        for _ in 0..8 {
            let mut line = String::new();
            conn.reader.read_line(&mut line).unwrap();
            seen.push_str(&line);
            if seen.contains("event: session") {
                break;
            }
        }
        assert!(seen.contains("event: session"), "{seen}");
    }

    #[test]
    fn max_streams_is_enforced_over_the_socket() {
        let mut config = config();
        config.max_streams = 1;
        let server = TestServer::start(config);

        let mut first = server.connect();
        first.send(b"GET /events HTTP/1.1\r\n\r\n");
        let mut line = String::new();
        first.reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 200 OK"), "{line}");
        assert!(wait_until(|| server.sink.subscriber_count() == 1));

        let mut second = server.connect();
        second.send(b"GET /events HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert_eq!(second.read_response().expect("response").status, 503);
        assert_eq!(server.sink.subscriber_count(), 1);

        // The refused stream left no subscriber behind.
        drop(first);
        assert!(wait_until(|| server.sink.subscriber_count() <= 1));
    }

    #[test]
    fn publishing_to_an_unread_stream_socket_never_blocks_the_publisher() {
        let server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"GET /events HTTP/1.1\r\n\r\n");
        assert!(wait_until(|| server.sink.subscriber_count() == 1));

        // Nothing on this connection is ever read again.
        let started = Instant::now();
        for index in 0..2000 {
            server.sink.publish(&Event::new("session", format!("{{\"revision\":{index}}}")));
        }
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(3), "publish blocked for {elapsed:?}");
    }

    #[test]
    fn shutdown_ends_every_stream_and_returns_from_run() {
        let mut server = TestServer::start(config());
        let mut conn = server.connect();
        conn.send(b"GET /events HTTP/1.1\r\n\r\n");
        assert!(wait_until(|| server.sink.subscriber_count() == 1));

        server.handle.shutdown();
        let join = server.join.take().expect("join handle");
        join.join().expect("run returned");

        assert!(wait_until(|| server.sink.subscriber_count() == 0));
        assert_eq!(server.sink.subscriber_count(), 0);
    }
}
