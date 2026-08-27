/**
 * The NIP-07 signer boundary.
 *
 * Two things are worth asserting here and nothing else is: the event is handed
 * over unmodified, and every way it can come back wrong leaves the reviewer
 * with a message and no claim that anything was approved.
 */

import { describe, expect, it, vi } from "vitest";

import {
  APPROVAL_KIND,
  approvalEvent,
  MARKER_TAG,
  MARKER_VERSION,
  signApproval,
  type NostrProvider,
  type SignedEvent,
} from "./nostr";

const STATEMENT = '{\n  "format_version": 1\n}';

function signed(content: string): SignedEvent {
  return {
    kind: APPROVAL_KIND,
    created_at: 1_735_689_600,
    tags: [["d", "sg-1"]],
    content,
    id: "a".repeat(64),
    pubkey: "b".repeat(64),
    sig: "c".repeat(128),
  };
}

describe("approvalEvent", () => {
  it("carries the kind and marker that stop a note verifying as an approval", () => {
    const event = approvalEvent("sg-1", STATEMENT);
    expect(event.kind).toBe(APPROVAL_KIND);
    expect(event.tags).toContainEqual([MARKER_TAG, MARKER_VERSION]);
    expect(event.tags).toContainEqual(["d", "sg-1"]);
  });

  it("carries the statement verbatim", () => {
    expect(approvalEvent("sg-1", STATEMENT).content).toBe(STATEMENT);
  });
});

describe("signApproval", () => {
  it("reports an absent extension rather than offering another scheme", async () => {
    expect(await signApproval(approvalEvent("sg-1", STATEMENT), undefined)).toEqual({
      kind: "unavailable",
    });
  });

  it("hands the extension the event unmodified", async () => {
    const signEvent = vi.fn().mockResolvedValue(signed(STATEMENT));
    const event = approvalEvent("sg-1", STATEMENT);

    await signApproval(event, { signEvent } as NostrProvider);

    expect(signEvent).toHaveBeenCalledWith(event);
    // The same object, not a re-serialization of it: the event id covers every
    // field, so one reserialization of `content` voids the signature.
    expect(signEvent.mock.calls[0]?.[0]).toBe(event);
  });

  it("returns the signed event when the extension signs", async () => {
    const outcome = await signApproval(approvalEvent("sg-1", STATEMENT), {
      signEvent: () => Promise.resolve(signed(STATEMENT)),
    });
    expect(outcome).toEqual({ kind: "signed", event: signed(STATEMENT) });
  });

  it("refuses a signature over content the extension was not given", async () => {
    const outcome = await signApproval(approvalEvent("sg-1", STATEMENT), {
      signEvent: () => Promise.resolve(signed('{"something": "else"}')),
    });
    expect(outcome).toEqual({
      kind: "refused",
      message: expect.stringContaining("different content") as string,
    });
  });

  it("carries the extension's own words when it rejects", async () => {
    const outcome = await signApproval(approvalEvent("sg-1", STATEMENT), {
      signEvent: () => Promise.reject(new Error("user rejected")),
    });
    expect(outcome).toEqual({ kind: "refused", message: "user rejected" });
  });

  it("says something concrete when the extension throws nothing useful", async () => {
    const outcome = await signApproval(approvalEvent("sg-1", STATEMENT), {
      signEvent: () => Promise.reject(new Error("")),
    });
    expect(outcome).toEqual({
      kind: "refused",
      message: "The extension did not return a signature.",
    });
  });
});
