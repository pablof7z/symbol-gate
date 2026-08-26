import { beforeEach, describe, expect, it, vi } from "vitest";

const TOKEN = "Tzt7k9QpX2mA-secret-session-token";

vi.mock("./token", () => ({
  getToken: () => TOKEN,
  hasToken: () => true,
  tokenState: () => "present",
  isFragmentStripped: () => true,
}));

import { subscribeToEvents } from "./events";

/** A stand-in for the platform `EventSource`, driven by the test. */
class FakeEventSource {
  static instances: FakeEventSource[] = [];

  readonly url: string;
  readyState = 0;
  closed = false;
  private readonly listeners = new Map<string, Array<(event: Event) => void>>();

  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }

  addEventListener(name: string, handler: (event: Event) => void): void {
    const existing = this.listeners.get(name);
    if (existing === undefined) this.listeners.set(name, [handler]);
    else existing.push(handler);
  }

  close(): void {
    this.closed = true;
    this.readyState = 2;
  }

  /** Simulate the socket opening. */
  emitOpen(): void {
    this.readyState = 1;
    this.dispatch("open", new Event("open"));
  }

  /** Simulate a named server-sent event. */
  emit(name: string, data: unknown): void {
    this.dispatch(name, { data: JSON.stringify(data) } as MessageEvent<string>);
  }

  /** Simulate a raw frame body, for malformed-data tests. */
  emitRaw(name: string, data: unknown): void {
    this.dispatch(name, { data } as MessageEvent<unknown>);
  }

  /** Simulate a transport error. `giveUp` means the browser stopped retrying. */
  emitError(giveUp = false): void {
    this.readyState = giveUp ? 2 : 0;
    this.dispatch("error", new Event("error"));
  }

  private dispatch(name: string, event: Event | MessageEvent<unknown>): void {
    for (const handler of this.listeners.get(name) ?? []) handler(event as Event);
  }
}

function subscribe(handlers: Parameters<typeof subscribeToEvents>[0]) {
  const subscription = subscribeToEvents(handlers, {
    createEventSource: (url) => new FakeEventSource(url) as unknown as EventSource,
  });
  const source = FakeEventSource.instances.at(-1);
  expect(source).toBeDefined();
  return { subscription, source: source as FakeEventSource };
}

beforeEach(() => {
  FakeEventSource.instances = [];
});

describe("event stream URL", () => {
  it("is relative, same-origin, and carries the token as a query parameter", () => {
    const { source } = subscribe({});

    // The one place in the whole application where the token may appear in a
    // URL: EventSource cannot set an Authorization header.
    expect(source.url).toBe(`/api/v1/events?token=${encodeURIComponent(TOKEN)}`);
    expect(source.url).not.toMatch(/^https?:/);
  });
});

describe("advisory events", () => {
  it("delivers a session event without any payload the caller could patch with", () => {
    const onSession = vi.fn();
    const { source } = subscribe({ onSession });

    source.emit("session", { revision: 9, category: "approval" });

    expect(onSession).toHaveBeenCalledTimes(1);
    // The payload names the revision and the reason; it carries no item, no
    // node, and nothing else that could be merged into a session.
    expect(onSession).toHaveBeenCalledWith({ revision: 9, category: "approval" });
    expect(Object.keys(onSession.mock.calls[0]?.[0] as object).sort()).toEqual([
      "category",
      "revision",
    ]);
  });

  it("delivers hello on connect and again on every reconnect", () => {
    const onHello = vi.fn();
    const { source } = subscribe({ onHello });

    source.emitOpen();
    source.emit("hello", { revision: 4 });

    source.emitError();
    source.emitOpen();
    source.emit("hello", { revision: 6 });

    expect(onHello.mock.calls).toEqual([[{ revision: 4 }], [{ revision: 6 }]]);
  });

  it("delivers note and signing events", () => {
    const onNote = vi.fn();
    const onSigning = vi.fn();
    const { source } = subscribe({ onNote, onSigning });

    source.emit("note", { symbol_key: "rust::pkg:a", revision: "sha256:1" });
    source.emit("signing", { state: "started", message: "invoking the signer" });

    expect(onNote).toHaveBeenCalledWith({ symbol_key: "rust::pkg:a", revision: "sha256:1" });
    expect(onSigning).toHaveBeenCalledWith({ state: "started", message: "invoking the signer" });
  });

  it("drops a malformed frame instead of throwing", () => {
    const onSession = vi.fn();
    const { source } = subscribe({ onSession });

    expect(() => source.emitRaw("session", "{ not json")).not.toThrow();
    expect(() => source.emitRaw("session", 42)).not.toThrow();
    expect(onSession).not.toHaveBeenCalled();

    source.emit("session", { revision: 1, category: "rescan" });
    expect(onSession).toHaveBeenCalledTimes(1);
  });
});

describe("connection state", () => {
  it("reports connecting, open, reconnecting, and closed", () => {
    const states: string[] = [];
    const { subscription, source } = subscribe({
      onConnectionState: (state) => states.push(state),
    });

    expect(subscription.state).toBe("connecting");

    source.emitOpen();
    expect(subscription.state).toBe("open");

    // The browser retries by itself; readyState stays CONNECTING.
    source.emitError();
    expect(subscription.state).toBe("reconnecting");

    source.emitOpen();
    expect(subscription.state).toBe("open");

    expect(states).toEqual(["open", "reconnecting", "open"]);
  });

  it("reports closed when the browser gives up", () => {
    const { subscription, source } = subscribe({});

    source.emitOpen();
    source.emitError(true);

    expect(subscription.state).toBe("closed");
  });
});

describe("cleanup", () => {
  it("closes the EventSource on unmount", () => {
    const { subscription, source } = subscribe({});

    source.emitOpen();
    subscription.close();

    // A leaked EventSource retries forever against a server that has exited.
    expect(source.closed).toBe(true);
    expect(subscription.state).toBe("closed");
  });

  it("is idempotent and ignores errors after closing", () => {
    const onConnectionState = vi.fn();
    const { subscription, source } = subscribe({ onConnectionState });

    subscription.close();
    subscription.close();
    source.emitError();

    expect(subscription.state).toBe("closed");
    expect(onConnectionState).toHaveBeenCalledTimes(1);
    expect(onConnectionState).toHaveBeenCalledWith("closed");
  });
});
