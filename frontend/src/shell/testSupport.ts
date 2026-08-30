/**
 * Shell test harness.
 *
 * Two things every shell test needs and neither of which belongs in a test
 * file: a `ReviewApiClient` that records what it was asked for without touching
 * the network, and the browser APIs Radix's positioning needs that jsdom does
 * not implement.
 *
 * The fake client **records rather than simulates**. Nothing here decides what
 * a response should be: a test supplies a session and an explicit `SignResult`,
 * and the recorder's only job is to make the exact request bodies assertable —
 * above all the events a signature was requested over.
 */

import type { EventStreamHandlers, EventStreamSubscription } from "@/api/events";
import type { ReviewApiClient } from "@/api/client";
import type { SignerOutcome } from "@/api/nostr";
import type {
  AskRequest,
  AskResult,
  SessionResponse,
  SignedEvent,
  SignRequest,
  SignResult,
  UnsignedEvent,
} from "@/api/types";

/** Everything the fake recorded, in call order. */
export interface RecordedCalls {
  /** How many times the complete session was fetched. */
  getSession: number;
  /** Every `/sign` body, verbatim. */
  sign: SignRequest[];
  /** Every `/ask` body, verbatim. */
  ask: AskRequest[];
  /** How many rescans were asked for. */
  rescan: number;
}

/** A `ReviewApiClient` that records instead of fetching. */
export interface FakeReviewApi extends ReviewApiClient {
  readonly calls: RecordedCalls;
  /** Replace what the next `GET /session` returns. */
  setSession(response: SessionResponse): void;
  /** Replace what the next `POST /sign` returns, or make it hang. */
  setSignResult(next: SignResult | Promise<SignResult>): void;
  /**
   * Make the next `POST /sign` reject.
   *
   * A write that failed is not a `SignResult`: the events did not reach the
   * repository, so the answer is the same error envelope every other failed
   * write gets. Scripting it needs a rejection, not a value.
   */
  setSignFailure(error: unknown): void;
  /** Total calls of every kind. Zero is the assertion for "issued no request". */
  totalCalls(): number;
}

/** The response `POST /sign` gives when a test does not script one. */
export function storedResult(stored: number): SignResult {
  return { schema_version: 1, api_version: 1, stored };
}

/**
 * Build a recording client.
 *
 * `session` is the document every `GET /session` returns until `setSession`
 * replaces it.
 */
export function createFakeReviewApi(session: SessionResponse): FakeReviewApi {
  const calls: RecordedCalls = { getSession: 0, sign: [], ask: [], rescan: 0 };
  let current = session;
  let signResult: SignResult | Promise<SignResult> = storedResult(0);
  let signFailure: unknown = null;

  return {
    calls,
    setSession(response) {
      current = response;
    },
    setSignResult(next) {
      signResult = next;
      signFailure = null;
    },
    setSignFailure(error) {
      signFailure = error;
    },
    totalCalls() {
      return calls.getSession + calls.sign.length + calls.ask.length + calls.rescan;
    },

    getSession() {
      calls.getSession += 1;
      return Promise.resolve(current);
    },
    getPulls() {
      // The review shell never lists pull requests — that is the index's job,
      // which these tests do not mount. An empty list keeps the client complete.
      return Promise.resolve({ schema_version: 1, api_version: 1, pulls: [] });
    },
    sign(input: SignRequest) {
      calls.sign.push({ ...input });
      if (signFailure !== null) return Promise.reject(signFailure);
      return Promise.resolve(signResult);
    },
    ask(input: AskRequest) {
      calls.ask.push({ ...input });
      const result: AskResult = {
        schema_version: 1,
        api_version: 1,
        note: "Run symbol-gate ask to read it.",
      };
      return Promise.resolve(result);
    },
    rescan() {
      calls.rescan += 1;
      return Promise.resolve(current);
    },
  };
}

/**
 * A stand-in for the reviewer's NIP-07 extension.
 *
 * Records the batches it was asked to sign — which is the assertion that
 * matters now that the page composes them — and returns whatever outcome a test
 * scripts. It holds no key and computes no signature: whether a signature is
 * valid is the local process's judgement, and the Rust contract suite is where
 * that is exercised against real BIP-340.
 */
export interface FakeSigner {
  /** Every batch handed to the extension, in call order. */
  readonly batches: UnsignedEvent[][];
  /** Every event handed to the extension, flattened. */
  readonly events: UnsignedEvent[];
  /** Replace what the extension does next. */
  setOutcome(next: SignerOutcome | Promise<SignerOutcome>): void;
  /** The `sign` function to hand `createSessionStore`. */
  sign(events: UnsignedEvent[]): Promise<SignerOutcome>;
}

/** Build an extension stand-in that signs whatever it is given. */
export function createFakeSigner(): FakeSigner {
  const batches: UnsignedEvent[][] = [];
  let outcome: SignerOutcome | Promise<SignerOutcome> | null = null;

  return {
    batches,
    get events() {
      return batches.flat();
    },
    setOutcome(next) {
      outcome = next;
    },
    sign(events) {
      batches.push(events);
      if (outcome !== null) return Promise.resolve(outcome);
      // The default is a plausible signature over exactly what was handed over.
      const signed: SignedEvent[] = events.map((event, at) => ({
        ...event,
        id: String(at).repeat(64).slice(0, 64),
        pubkey: "b".repeat(64),
        sig: "c".repeat(128),
      }));
      return Promise.resolve({ kind: "signed", events: signed });
    },
  };
}

/** A captured event stream, so a test can deliver an event by hand. */
export interface FakeEventStream {
  /** The handlers the store registered. */
  readonly handlers: EventStreamHandlers;
  /** Whether the subscription was closed. */
  readonly closed: boolean;
  /** The `subscribe` function to hand `createSessionStore`. */
  subscribe(handlers: EventStreamHandlers): EventStreamSubscription;
}

/** Build a stream that records its handlers and opens nothing. */
export function createFakeEventStream(): FakeEventStream {
  let registered: EventStreamHandlers = {};
  let closed = false;

  return {
    get handlers() {
      return registered;
    },
    get closed() {
      return closed;
    },
    subscribe(handlers) {
      registered = handlers;
      return {
        get state() {
          return closed ? ("closed" as const) : ("open" as const);
        },
        close() {
          closed = true;
        },
      };
    },
  };
}

/**
 * Install the layout APIs Radix's popper needs and jsdom does not implement.
 *
 * Without `ResizeObserver` and a `DOMRect`-shaped `getBoundingClientRect`,
 * opening a Popover or a Tooltip throws inside `@floating-ui/dom` and the test
 * fails for a reason that has nothing to do with what it is asserting. This is
 * environment repair, not behaviour: it is never asserted against.
 */
export function installPopperEnvironment(): void {
  if (!("ResizeObserver" in globalThis)) {
    class NoopResizeObserver implements ResizeObserver {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    }
    (globalThis as { ResizeObserver?: typeof ResizeObserver }).ResizeObserver =
      NoopResizeObserver as unknown as typeof ResizeObserver;
  }

  if (!("DOMRect" in globalThis)) {
    (globalThis as { DOMRect?: unknown }).DOMRect = class {
      constructor(
        readonly x = 0,
        readonly y = 0,
        readonly width = 0,
        readonly height = 0,
      ) {}
      readonly top = 0;
      readonly left = 0;
      readonly right = 0;
      readonly bottom = 0;
      toJSON(): unknown {
        return {};
      }
    };
  }

  if (!Element.prototype.hasPointerCapture) {
    Element.prototype.hasPointerCapture = () => false;
  }
  if (!Element.prototype.setPointerCapture) {
    Element.prototype.setPointerCapture = () => undefined;
  }
  if (!Element.prototype.releasePointerCapture) {
    Element.prototype.releasePointerCapture = () => undefined;
  }
  if (!Element.prototype.scrollIntoView) {
    Element.prototype.scrollIntoView = () => undefined;
  }
}
