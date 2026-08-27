/**
 * The NIP-07 signer boundary.
 *
 * Three things are worth asserting here and nothing else is: each event is
 * handed over unmodified, every way it can come back wrong leaves the reviewer
 * with a message and no claim that anything was approved, and a batch the
 * reviewer abandons halfway keeps what they already signed.
 */

import { describe, expect, it, vi } from "vitest";

import {
  APPROVAL_KIND,
  SYMBOL_TAG,
  approvalEvent,
  signApprovals,
  type NostrProvider,
  type SignedEvent,
  type UnsignedEvent,
} from "./nostr";

const DECLARATION = "pub fn create_simple_group(relay: RelayUrl) -> SimpleGroup";
const SYMBOL = "nmp-nip29::simple_group::create_simple_group";

function signed(event: UnsignedEvent, at = 0): SignedEvent {
  return {
    ...event,
    id: String(at).repeat(64).slice(0, 64),
    pubkey: "b".repeat(64),
    sig: "c".repeat(128),
  };
}

/** An extension that signs whatever it is handed. */
function honest(): NostrProvider {
  let at = 0;
  return {
    signEvent: (event) => {
      at += 1;
      return Promise.resolve(signed(event, at));
    },
  };
}

describe("approvalEvent", () => {
  it("names the symbol it is about, and nothing else", () => {
    const event = approvalEvent(SYMBOL, DECLARATION);
    expect(event.kind).toBe(APPROVAL_KIND);
    expect(event.tags).toEqual([[SYMBOL_TAG, SYMBOL]]);
  });

  it("carries no repository tag and no protocol marker", () => {
    // A signature says a trusted key approved this declaration text, which is
    // true wherever that text appears. Scoping it would claim more than the
    // signature establishes.
    const names = approvalEvent(SYMBOL, DECLARATION).tags.map((tag) => tag[0]);
    expect(names).toEqual([SYMBOL_TAG]);
    expect(names).not.toContain("d");
    expect(names).not.toContain("symbol-gate");
  });

  it("carries the declaration verbatim, not a digest of it", () => {
    expect(approvalEvent(SYMBOL, DECLARATION).content).toBe(DECLARATION);
  });

  it("uses the ephemeral kind range, which relays are specified not to store", () => {
    expect(APPROVAL_KIND).toBeGreaterThanOrEqual(20000);
    expect(APPROVAL_KIND).toBeLessThan(30000);
  });
});

describe("signApprovals", () => {
  it("reports an absent extension rather than offering another scheme", async () => {
    expect(await signApprovals([approvalEvent(SYMBOL, DECLARATION)], undefined)).toEqual({
      kind: "unavailable",
    });
  });

  it("hands the extension each event unmodified", async () => {
    const signEvent = vi.fn((event: UnsignedEvent) => Promise.resolve(signed(event)));
    const events = [approvalEvent(SYMBOL, DECLARATION), approvalEvent("other", "fn other()")];

    await signApprovals(events, { signEvent } as NostrProvider);

    // The same objects, not re-serializations of them: the event id covers
    // every field, so one reserialization of `content` voids the signature.
    expect(signEvent.mock.calls.map((call) => call[0])).toEqual(events);
    expect(signEvent.mock.calls[0]?.[0]).toBe(events[0]);
    expect(signEvent.mock.calls[1]?.[0]).toBe(events[1]);
  });

  it("returns one signed event per declaration, in order", async () => {
    const events = [approvalEvent(SYMBOL, DECLARATION), approvalEvent("other", "fn other()")];
    const outcome = await signApprovals(events, honest());

    expect(outcome.kind).toBe("signed");
    if (outcome.kind !== "signed") return;
    expect(outcome.events.map((e) => e.content)).toEqual([DECLARATION, "fn other()"]);
  });

  it("signs nothing when there is nothing selected", async () => {
    expect(await signApprovals([], honest())).toEqual({ kind: "signed", events: [] });
  });

  it("keeps what the reviewer already signed when they decline partway", async () => {
    // A reviewer who approves twenty declarations and declines on the fifteenth
    // prompt has genuinely approved fourteen. Throwing those away would ask
    // them to do the work again for no reason.
    let at = 0;
    const outcome = await signApprovals(
      [
        approvalEvent("a", "fn a()"),
        approvalEvent("b", "fn b()"),
        approvalEvent("c", "fn c()"),
      ],
      {
        signEvent: (event) => {
          at += 1;
          return at === 3
            ? Promise.reject(new Error("user rejected"))
            : Promise.resolve(signed(event, at));
        },
      },
    );

    expect(outcome.kind).toBe("partial");
    if (outcome.kind !== "partial") return;
    expect(outcome.events.map((e) => e.content)).toEqual(["fn a()", "fn b()"]);
    expect(outcome.message).toBe("user rejected");
  });

  it("refuses outright when the reviewer declines the first prompt", async () => {
    const outcome = await signApprovals([approvalEvent(SYMBOL, DECLARATION)], {
      signEvent: () => Promise.reject(new Error("user rejected")),
    });
    expect(outcome).toEqual({ kind: "refused", message: "user rejected" });
  });

  it("refuses a signature over content the extension was not given", async () => {
    const outcome = await signApprovals([approvalEvent(SYMBOL, DECLARATION)], {
      signEvent: (event) => Promise.resolve(signed({ ...event, content: "fn something_else()" })),
    });
    expect(outcome).toEqual({
      kind: "refused",
      message: expect.stringContaining("different text") as string,
    });
  });

  it("keeps the genuine signatures when a later one comes back over different text", async () => {
    let at = 0;
    const outcome = await signApprovals(
      [approvalEvent("a", "fn a()"), approvalEvent("b", "fn b()")],
      {
        signEvent: (event) => {
          at += 1;
          return Promise.resolve(
            at === 2 ? signed({ ...event, content: "fn tampered()" }, at) : signed(event, at),
          );
        },
      },
    );

    expect(outcome.kind).toBe("partial");
    if (outcome.kind !== "partial") return;
    expect(outcome.events.map((e) => e.content)).toEqual(["fn a()"]);
  });

  it("says something concrete when the extension throws nothing useful", async () => {
    const outcome = await signApprovals([approvalEvent(SYMBOL, DECLARATION)], {
      signEvent: () => Promise.reject(new Error("")),
    });
    expect(outcome).toEqual({
      kind: "refused",
      message: "The extension did not return a signature.",
    });
  });
});
