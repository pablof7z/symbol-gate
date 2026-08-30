/**
 * The live event stream.
 *
 * `GET /api/v1/events` is a `text/event-stream` carrying `hello`, `session`,
 * `note`, and `signing`. Its one job is to tell the client *that* something
 * changed, never *what* changed.
 *
 * Two rules from `docs/REVIEW-API.md` § Event stream govern everything here:
 *
 * 1. **Events are advisory.** The client never applies an incremental patch from
 *    an event; it refetches the complete session. This is what makes the
 *    server's fan-out safe — an event may be coalesced, delayed, or dropped
 *    without the browser ever showing a view the core does not hold.
 * 2. **After any reconnect, refetch.** `EventSource` reconnects by itself and
 *    says nothing about what it missed. `hello` is sent on every connect,
 *    including reconnects, which makes it the reliable "resynchronise now"
 *    signal.
 *
 * A dropped stream must never block interaction: the API keeps working without
 * it, and the shell shows a quiet indicator rather than a modal.
 */

import { eventStreamPath } from "./client";
import { storedToken } from "./token";
import type { SessionEvent } from "./types";

/** The `hello` event, sent immediately on connect. It carries nothing. */
export type HelloEvent = Record<string, never>;

/**
 * Stream connection state, for a quiet header indicator.
 *
 * `"reconnecting"` is `EventSource`'s own retry loop, not something this module
 * drives. `"closed"` means the subscription was closed deliberately or the
 * browser gave up.
 */
export type ConnectionState = "connecting" | "open" | "reconnecting" | "closed";

/** Callbacks the subscriber may supply. All are optional. */
export interface EventStreamHandlers {
  /** Fired on every connect, including every reconnect. Refetch the session. */
  onHello?: (data: HelloEvent) => void;
  /** Fired when session state changed. Refetch the session; never patch. */
  onSession?: (data: SessionEvent) => void;
  /** Fired whenever the connection state changes. */
  onConnectionState?: (state: ConnectionState) => void;
}

/** A live subscription. Close it on unmount. */
export interface EventStreamSubscription {
  /** The current connection state. */
  readonly state: ConnectionState;
  /**
   * Stop the stream and release the socket.
   *
   * A leaked `EventSource` retries forever against a server that has exited,
   * which in a tool meant to be closed and reopened is a real bug and not a
   * theoretical one.
   */
  close(): void;
}

/**
 * Factory for the underlying stream, so tests can inject a fake.
 *
 * Matches the `EventSource` constructor.
 */
export type EventSourceFactory = (url: string) => EventSource;

/** Options for {@link subscribeToEvents}. */
export interface SubscribeOptions {
  /** Injected for tests. Defaults to the platform `EventSource`. */
  createEventSource?: EventSourceFactory;
}

/**
 * The event stream URL.
 *
 * A same-origin path, plus the session token when this browser has one:
 * `EventSource` cannot set an `Authorization` header, so the one long-lived read
 * carries its token in the query, which the server accepts for this route alone.
 *
 * The path may already carry `?target=` for the pull request being reviewed, so
 * the token is appended with the right separator rather than an unconditional
 * `?` — two `?` in a URL would drop the token into the fragment nowhere.
 */
function eventStreamUrl(): string {
  const path = eventStreamPath();
  const token = storedToken();
  if (token === null) return path;
  const separator = path.includes("?") ? "&" : "?";
  return `${path}${separator}token=${encodeURIComponent(token)}`;
}

/**
 * Open the event stream.
 *
 * Malformed event data is dropped rather than thrown: an unparseable frame must
 * not take down a stream whose entire purpose is to say "refetch".
 */
export function subscribeToEvents(
  handlers: EventStreamHandlers,
  options: SubscribeOptions = {},
): EventStreamSubscription {
  const create = options.createEventSource ?? ((url: string) => new EventSource(url));
  const source = create(eventStreamUrl());

  let state: ConnectionState = "connecting";
  let closed = false;

  const setState = (next: ConnectionState): void => {
    if (state === next) return;
    state = next;
    handlers.onConnectionState?.(next);
  };

  const listen = <T>(name: string, handler: ((data: T) => void) | undefined): void => {
    if (handler === undefined) return;
    source.addEventListener(name, (event: Event) => {
      const data = parseEventData<T>(event);
      if (data !== undefined) handler(data);
    });
  };

  source.addEventListener("open", () => {
    setState("open");
  });

  source.addEventListener("error", () => {
    if (closed) return;
    // `EventSource` sets `readyState` to CONNECTING while it is retrying and to
    // CLOSED only when it has given up for good.
    setState(source.readyState === 2 /* CLOSED */ ? "closed" : "reconnecting");
  });

  listen<HelloEvent>("hello", handlers.onHello);
  listen<SessionEvent>("session", handlers.onSession);

  return {
    get state() {
      return state;
    },
    close() {
      if (closed) return;
      closed = true;
      source.close();
      setState("closed");
    },
  };
}

function parseEventData<T>(event: Event): T | undefined {
  const raw = (event as MessageEvent<unknown>).data;
  if (typeof raw !== "string") return undefined;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return undefined;
  }
}
