//! Server-sent events over a connection taken out of the request pool.
//!
//! Owned by worker W-HTTP. Public signatures here are frozen.

use std::sync::Arc;
use std::time::Duration;

use symbol_gate_core::Result;

/// How often a keepalive comment is written to an idle stream.
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(20);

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
        let _ = self;
        todo!("W-HTTP: render event/data lines with multi-line data support")
    }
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
    _private: (),
}

impl EventSink {
    /// A sink with no subscribers.
    pub fn new() -> EventSink {
        let _ = &SinkInner { _private: () };
        todo!("W-HTTP: create the shared subscriber registry")
    }

    /// Deliver one event to every live stream.
    ///
    /// Never fails and never blocks the caller: a browser that has stopped
    /// reading is dropped, because a stalled event stream must not be able to
    /// stall an approval.
    pub fn publish(&self, event: &Event) {
        let _ = (&self.inner, event);
        todo!("W-HTTP: broadcast to subscribers, dropping ones that are gone")
    }

    /// Number of live streams, for tests and shutdown accounting.
    pub fn subscriber_count(&self) -> usize {
        let _ = &self.inner;
        todo!("W-HTTP: count live subscribers")
    }

    /// Take a new stream to hand back from a handler.
    pub fn subscribe(&self, hello: Event) -> EventStream {
        let _ = (&self.inner, hello);
        todo!("W-HTTP: register a subscriber and return its stream")
    }
}

impl Default for EventSink {
    fn default() -> Self {
        EventSink::new()
    }
}

/// One browser's event stream, holding a connection until it disconnects.
pub struct EventStream {
    _private: (),
}

impl EventStream {
    /// Write the `text/event-stream` response head and then pump events.
    ///
    /// Blocks the connection thread until the client disconnects.
    pub fn run(self, writer: &mut impl std::io::Write) -> Result<()> {
        let _ = writer;
        todo!("W-HTTP: write headers, then events and keepalives until disconnect")
    }
}
