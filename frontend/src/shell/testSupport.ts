/**
 * Shell test harness.
 *
 * Two things every shell test needs and neither of which belongs in a test
 * file: a `ReviewApiClient` that records what it was asked for without touching
 * the network, and the browser APIs Radix's positioning needs that jsdom does
 * not implement.
 *
 * The fake client **records rather than simulates**. Nothing here decides what
 * a response should be: a test supplies a real fixture document or an explicit
 * `SignResult`, and the recorder's only job is to make the exact request bodies
 * assertable — above all the `session_revision` a signature was requested for.
 */

import type { EventStreamHandlers, EventStreamSubscription } from "@/api/events";
import type { ReviewApiClient } from "@/api/client";
import type {
  MutationResult,
  NoteView,
  Preset,
  SessionResponse,
  SignRequest,
  SignResult,
  SymbolView,
} from "@/api/types";

/** Everything the fake recorded, in call order. */
export interface RecordedCalls {
  /** How many times the complete session was fetched. */
  getSession: number;
  /** Every `/sign` body, verbatim. */
  sign: SignRequest[];
  /** Every item mutation body, by endpoint. */
  approve: string[];
  /** Endpoints reached that this harness does not model. */
  other: string[];
}

/** A `ReviewApiClient` that records instead of fetching. */
export interface FakeReviewApi extends ReviewApiClient {
  readonly calls: RecordedCalls;
  /** Replace what the next `GET /session` returns. */
  setSession(response: SessionResponse): void;
  /** Replace what the next `POST /sign` returns, or make it hang. */
  setSignResult(next: SignResult | Promise<SignResult>): void;
  /** Total calls of every kind. Zero is the assertion for "issued no request". */
  totalCalls(): number;
}

/**
 * Build a recording client.
 *
 * `session` is the document every `GET /session` returns until `setSession`
 * replaces it. Unmodelled endpoints reject rather than returning a plausible
 * value, so a test that reaches one fails loudly instead of asserting against
 * something the server never said.
 */
export function createFakeReviewApi(session: SessionResponse): FakeReviewApi {
  const calls: RecordedCalls = { getSession: 0, sign: [], approve: [], other: [] };
  let current = session;
  let signResult: SignResult | Promise<SignResult> = {
    state: "signature_invalid",
    message: "No signing result was scripted for this test.",
  };

  const unmodelled = (endpoint: string): Promise<never> => {
    calls.other.push(endpoint);
    return Promise.reject(new Error(`The shell test harness does not model ${endpoint}.`));
  };

  return {
    calls,
    setSession(response) {
      current = response;
    },
    setSignResult(next) {
      signResult = next;
    },
    totalCalls() {
      return calls.getSession + calls.sign.length + calls.approve.length + calls.other.length;
    },

    getSession() {
      calls.getSession += 1;
      return Promise.resolve(current);
    },
    sign(input: SignRequest) {
      calls.sign.push({ ...input });
      return Promise.resolve(signResult);
    },
    approveItem(target) {
      calls.approve.push(target.item_id);
      return unmodelled("POST /items/approve") as Promise<MutationResult>;
    },
    getSymbol: () => unmodelled("GET /symbol") as Promise<SymbolView>,
    getNote: () => unmodelled("GET /notes") as Promise<NoteView>,
    getPresets: () => unmodelled("GET /presets") as Promise<Preset[]>,
    unapproveItem: () => unmodelled("POST /items/unapprove") as Promise<MutationResult>,
    requestFeedback: () => unmodelled("POST /items/feedback") as Promise<MutationResult>,
    clearFeedback: () => unmodelled("POST /items/feedback/clear") as Promise<MutationResult>,
    saveNote: () => unmodelled("POST /notes/save") as Promise<NoteView>,
    setLabels: () => unmodelled("POST /labels/set") as Promise<MutationResult>,
    savePresets: () => unmodelled("POST /presets/save") as Promise<Preset[]>,
    rescan: () => unmodelled("POST /rescan") as Promise<MutationResult>,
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
