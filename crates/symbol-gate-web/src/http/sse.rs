//! Server-sent events over a connection taken out of the request pool.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use symbol_gate_core::Result;

/// How often a keepalive comment is written to an idle stream.
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);

/// How many rendered events one subscriber may have outstanding.
///
/// Bounded on purpose: this is the depth past which a browser is considered gone
/// rather than slow. A publisher never waits for a reader, so the only options
/// are to buffer without limit or to drop the subscriber, and unbounded buffering
/// would let one wedged tab consume the process.
const SUBSCRIBER_QUEUE: usize = 64;

/// The response head every event stream begins with.
const STREAM_HEAD: &[u8] = b"HTTP/1.1 200 OK\r\n\
Content-Type: text/event-stream\r\n\
Cache-Control: no-store\r\n\
Connection: keep-alive\r\n\
X-Accel-Buffering: no\r\n\
\r\n";

/// The comment line that keeps an idle stream and its intermediaries alive.
const KEEPALIVE_FRAME: &[u8] = b":keepalive\n\n";

/// Default cap on concurrent streams, matching `ServerConfig::default`.
const DEFAULT_MAX_STREAMS: usize = 8;

/// One event to deliver to every connected browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The `event:` name.
    pub name: String,
    /// The `data:` payload, already JSON-encoded.
    pub data: String,
}

impl Event {
    /// An event with a name and an encoded payload.
    pub fn new(name: impl Into<String>, data: impl Into<String>) -> Self {
        Self { name: name.into(), data: data.into() }
    }

    /// Render the wire form, including the terminating blank line.
    ///
    /// A payload containing a newline is split across `data:` lines, because a
    /// raw newline would end the event early and truncate it.
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(self.name.len() + self.data.len() + 24);
        let name = strip_line_breaks(&self.name);
        if !name.is_empty() {
            out.push_str("event: ");
            out.push_str(&name);
            out.push('\n');
        }
        // An event with no `data:` line at all is never dispatched by the browser,
        // so an empty payload still gets one empty line.
        for line in payload_lines(&self.data) {
            out.push_str("data: ");
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
        out
    }
}

/// Split a payload on every line break form a JSON encoder or a note body can
/// produce: `\r\n`, a bare `\n`, and a lone `\r`.
fn payload_lines(data: &str) -> Vec<&str> {
    let bytes = data.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                lines.push(&data[start..index]);
                index += if bytes.get(index + 1) == Some(&b'\n') { 2 } else { 1 };
                start = index;
            }
            b'\n' => {
                lines.push(&data[start..index]);
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    lines.push(&data[start..]);
    lines
}

/// Remove anything from an event name that could forge a field of its own.
fn strip_line_breaks(name: &str) -> String {
    name.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

/// A fan-out point that broadcasts to every live stream.
///
/// Cloneable and shared: the state layer holds one and publishes without knowing
/// how many browsers are attached.
#[derive(Clone)]
pub struct EventSink {
    inner: Arc<SinkInner>,
}

struct SinkInner {
    /// Ordered so that fan-out order is a function of registration order alone.
    subscribers: Mutex<BTreeMap<u64, SyncSender<Frame>>>,
    next_id: AtomicU64,
    max_streams: usize,
}

impl EventSink {
    /// A sink with no subscribers and the default stream cap.
    pub fn new() -> EventSink {
        EventSink::with_max_streams(DEFAULT_MAX_STREAMS)
    }

    /// A sink with no subscribers that refuses more than `max_streams` of them.
    pub fn with_max_streams(max_streams: usize) -> EventSink {
        EventSink {
            inner: Arc::new(SinkInner {
                subscribers: Mutex::new(BTreeMap::new()),
                next_id: AtomicU64::new(1),
                max_streams: max_streams.max(1),
            }),
        }
    }

    /// Deliver one event to every live stream.
    ///
    /// Never fails and never blocks the caller: a browser that has stopped
    /// reading is dropped, because a stalled event stream must not be able to
    /// stall an approval.
    pub fn publish(&self, event: &Event) {
        let frame: Arc<str> = Arc::from(event.render());
        let mut subscribers = match self.inner.subscribers.lock() {
            Ok(guard) => guard,
            // A panicked stream thread must not silence every other browser.
            Err(poisoned) => poisoned.into_inner(),
        };
        // `try_send` only: the lock is held here, and waiting on a reader would
        // hand any browser the ability to stop the process that is publishing.
        subscribers.retain(|_, sender| match sender.try_send(Frame::Data(frame.clone())) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        });
    }

    /// Number of live streams, for tests and shutdown accounting.
    pub fn subscriber_count(&self) -> usize {
        match self.inner.subscribers.lock() {
            Ok(guard) => guard.len(),
            Err(poisoned) => poisoned.into_inner().len(),
        }
    }

    /// Whether another stream may be taken without exceeding the cap.
    pub fn has_capacity(&self) -> bool {
        self.subscriber_count() < self.inner.max_streams
    }

    /// The configured maximum number of concurrent streams.
    pub fn max_streams(&self) -> usize {
        self.inner.max_streams
    }

    /// Take a new stream to hand back from a handler, or `None` when the stream
    /// cap is already reached.
    ///
    /// `None` is a capacity answer, not a failure: the handler renders a 503 and
    /// the client retries. Returning a bare `EventStream` would have forced the
    /// cap to be either ignored or enforced by a panic, and neither is something
    /// a browser should be able to trigger.
    pub fn subscribe(&self, hello: Event) -> Option<EventStream> {
        // Counted under the same lock the registration takes, so two connections
        // arriving together cannot both see the last free slot.
        let mut subscribers = match self.inner.subscribers.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if subscribers.len() >= self.inner.max_streams {
            return None;
        }
        Some(self.insert(&mut subscribers, hello))
    }

    /// Deprecated alias for [`EventSink::subscribe`].
    ///
    /// Kept only because it was announced to callers before `subscribe` grew its
    /// `Option`; the two are now the same function.
    pub fn try_subscribe(&self, hello: Event) -> Option<EventStream> {
        self.subscribe(hello)
    }

    /// Insert one subscriber into an already-locked registry.
    fn insert(
        &self,
        subscribers: &mut BTreeMap<u64, SyncSender<Frame>>,
        hello: Event,
    ) -> EventStream {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = std::sync::mpsc::sync_channel(SUBSCRIBER_QUEUE);
        // The queue is empty, so the greeting is always accepted; the browser sees
        // the current revision before any change event can reach it.
        let _ = sender.try_send(Frame::Data(Arc::from(hello.render())));
        subscribers.insert(id, sender.clone());
        EventStream { inner: Arc::clone(&self.inner), id, receiver, closer: sender }
    }
}

impl Default for EventSink {
    fn default() -> Self {
        EventSink::new()
    }
}

/// What the pump found waiting.
enum Frame {
    /// A rendered event, shared by every subscriber it went to.
    Data(Arc<str>),
    /// The server is shutting the stream down.
    Close,
}

/// One browser's event stream, holding a connection until it disconnects.
pub struct EventStream {
    inner: Arc<SinkInner>,
    id: u64,
    receiver: Receiver<Frame>,
    /// Retained so the server can end this stream without touching the registry.
    closer: SyncSender<Frame>,
}

impl EventStream {
    /// Write the `text/event-stream` response head and then pump events.
    ///
    /// Blocks the connection thread until the client disconnects.
    pub fn run(self, writer: &mut impl std::io::Write) -> Result<()> {
        writer.write_all(STREAM_HEAD)?;
        writer.flush()?;
        loop {
            match self.receiver.recv_timeout(KEEPALIVE_INTERVAL) {
                Ok(Frame::Data(frame)) => {
                    writer.write_all(frame.as_bytes())?;
                    // Flushed per event: an event held in a buffer is an event the
                    // reviewer's screen does not have.
                    writer.flush()?;
                }
                Ok(Frame::Close) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    writer.write_all(KEEPALIVE_FRAME)?;
                    writer.flush()?;
                }
                // The sink dropped this subscriber, or the sink itself is gone.
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    /// A handle that ends this stream from another thread.
    pub(crate) fn closer(&self) -> StreamCloser {
        StreamCloser { sender: self.closer.clone() }
    }

    /// Wait for the next frame, for tests and for the pump's own accounting.
    #[cfg(test)]
    fn next_frame(&self, timeout: Duration) -> Option<String> {
        match self.receiver.recv_timeout(timeout) {
            Ok(Frame::Data(frame)) => Some(frame.to_string()),
            _ => None,
        }
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        // Deregistration lives here so that every exit path — a clean close, a
        // write error, a refused stream, a panicking thread — leaves the count
        // right. Nothing else may remove a subscriber by id.
        let mut subscribers = match self.inner.subscribers.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        subscribers.remove(&self.id);
    }
}

/// A handle that asks one stream to end.
pub(crate) struct StreamCloser {
    sender: SyncSender<Frame>,
}

impl StreamCloser {
    /// Ask the stream to finish at its next wakeup.
    ///
    /// Best effort: a full queue already means the stream is being dropped, and a
    /// disconnected one means it is gone.
    pub(crate) fn close(&self) {
        let _ = self.sender.try_send(Frame::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const SHORT: Duration = Duration::from_millis(500);

    #[test]
    fn renders_a_single_line_event() {
        let event = Event::new("hello", "{\"revision\":1}");
        assert_eq!(event.render(), "event: hello\ndata: {\"revision\":1}\n\n");
    }

    #[test]
    fn splits_every_line_break_form_across_data_lines() {
        for (payload, expected) in [
            ("a\nb", "event: note\ndata: a\ndata: b\n\n"),
            ("a\r\nb", "event: note\ndata: a\ndata: b\n\n"),
            ("a\rb", "event: note\ndata: a\ndata: b\n\n"),
            ("a\n\nb", "event: note\ndata: a\ndata: \ndata: b\n\n"),
            ("a\r\n\r\nb", "event: note\ndata: a\ndata: \ndata: b\n\n"),
            ("a\nb\rc\r\nd", "event: note\ndata: a\ndata: b\ndata: c\ndata: d\n\n"),
        ] {
            let rendered = Event::new("note", payload).render();
            assert_eq!(rendered, expected, "payload {payload:?}");
            // The event is terminated exactly once, at the very end.
            assert!(rendered.ends_with("\n\n"));
            assert_eq!(rendered.matches("\n\n").count(), expected.matches("\n\n").count());
        }
    }

    #[test]
    fn a_multi_line_payload_is_not_truncated() {
        let payload = "line one\nline two\nline three";
        let rendered = Event::new("session", payload).render();
        for line in ["data: line one", "data: line two", "data: line three"] {
            assert!(rendered.contains(&format!("{line}\n")), "{rendered}");
        }
        // Every payload line survives: nothing after the first newline was lost.
        assert_eq!(rendered.matches("data: ").count(), 3);
    }

    #[test]
    fn an_empty_payload_still_emits_a_data_line() {
        assert_eq!(Event::new("ping", "").render(), "event: ping\ndata: \n\n");
    }

    #[test]
    fn an_event_name_cannot_forge_a_field() {
        let rendered = Event::new("evil\ndata: injected", "x").render();
        assert_eq!(rendered, "event: evildata: injected\ndata: x\n\n");
    }

    #[test]
    fn publish_reaches_every_subscriber() {
        let sink = EventSink::new();
        let first = sink.subscribe(Event::new("hello", "{\"revision\":1}")).unwrap();
        let second = sink.subscribe(Event::new("hello", "{\"revision\":1}")).unwrap();
        assert_eq!(sink.subscriber_count(), 2);

        sink.publish(&Event::new("session", "{\"revision\":2}"));

        for stream in [&first, &second] {
            assert_eq!(stream.next_frame(SHORT).unwrap(), "event: hello\ndata: {\"revision\":1}\n\n");
            assert_eq!(
                stream.next_frame(SHORT).unwrap(),
                "event: session\ndata: {\"revision\":2}\n\n"
            );
        }
    }

    #[test]
    fn dropping_a_stream_lowers_the_subscriber_count() {
        let sink = EventSink::new();
        let first = sink.subscribe(Event::new("hello", "{}")).unwrap();
        let second = sink.subscribe(Event::new("hello", "{}")).unwrap();
        assert_eq!(sink.subscriber_count(), 2);
        drop(second);
        assert_eq!(sink.subscriber_count(), 1);
        drop(first);
        assert_eq!(sink.subscriber_count(), 0);
    }

    #[test]
    fn publishing_to_a_stalled_subscriber_never_blocks() {
        let sink = EventSink::new();
        let _stalled = sink.subscribe(Event::new("hello", "{}")).unwrap();
        assert_eq!(sink.subscriber_count(), 1);

        // Far past the queue depth, with nothing ever reading the receiver.
        let started = Instant::now();
        for index in 0..SUBSCRIBER_QUEUE * 4 {
            sink.publish(&Event::new("session", format!("{{\"revision\":{index}}}")));
        }
        let elapsed = started.elapsed();

        assert!(elapsed < Duration::from_secs(2), "publish blocked for {elapsed:?}");
        // The stalled browser was dropped rather than allowed to hold the publisher.
        assert_eq!(sink.subscriber_count(), 0);
    }

    #[test]
    fn max_streams_is_enforced() {
        let sink = EventSink::with_max_streams(2);
        let first = sink.subscribe(Event::new("hello", "{}"));
        let second = sink.subscribe(Event::new("hello", "{}"));
        assert!(first.is_some() && second.is_some());
        assert!(!sink.has_capacity());

        // At the cap the answer is `None`, not a panic: a browser opening one
        // connection too many must not be able to take a thread down.
        assert!(sink.subscribe(Event::new("hello", "{}")).is_none());
        assert!(sink.try_subscribe(Event::new("hello", "{}")).is_none());
        assert_eq!(sink.subscriber_count(), 2, "a refused stream left a subscriber behind");

        drop(second);
        assert!(sink.has_capacity());
        let third = sink.subscribe(Event::new("hello", "{}"));
        assert!(third.is_some());
        assert_eq!(sink.subscriber_count(), 2);
    }

    #[test]
    fn a_closed_stream_writes_its_head_and_stops() {
        let sink = EventSink::new();
        let stream = sink.subscribe(Event::new("hello", "{\"revision\":7}")).unwrap();
        stream.closer().close();

        let mut out = Vec::new();
        stream.run(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();

        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.contains("Content-Type: text/event-stream\r\n"));
        assert!(text.contains("Cache-Control: no-store\r\n"));
        assert!(text.contains("Connection: keep-alive\r\n"));
        assert!(text.contains("X-Accel-Buffering: no\r\n"));
        assert!(text.contains("\r\n\r\nevent: hello\ndata: {\"revision\":7}\n\n"));
        // Ending the stream deregisters it, whatever ended it.
        assert_eq!(sink.subscriber_count(), 0);
    }

    #[test]
    fn a_sink_with_no_subscribers_publishes_harmlessly() {
        let sink = EventSink::default();
        sink.publish(&Event::new("session", "{}"));
        assert_eq!(sink.subscriber_count(), 0);
    }
}
