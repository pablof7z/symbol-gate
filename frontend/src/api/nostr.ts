/**
 * The NIP-07 signer, and the only place this application touches a key.
 *
 * The reviewer's private key lives in their browser extension. This module
 * hands the extension an unsigned event and takes back a signed one. **The
 * private key never enters page JavaScript, the bundle, an API payload, or the
 * repository**, and nothing here may ever ask for one: NIP-07 exposes
 * `getPublicKey()` and `signEvent()`, and only the second is used.
 *
 * The event is an envelope, not a message. Symbol Gate publishes nothing and
 * has no relay configuration; kind 29999 and the `["symbol-gate", "v1"]` tag
 * exist so that a note the reviewer signed for any other purpose can never
 * verify as an approval, and both are checked again on the way back in.
 */

import type { SignedEvent, UnsignedEvent } from "./types";

export type { SignedEvent, UnsignedEvent };

/** The Nostr event kind Symbol Gate approvals are signed under. */
export const APPROVAL_KIND = 29999;

/** The tag name marking an event as Symbol Gate approval evidence. */
export const MARKER_TAG = "symbol-gate";

/** The approval format this build produces and accepts. */
export const MARKER_VERSION = "v1";

/** The NIP-07 provider a browser extension installs on `window`. */
export interface NostrProvider {
  signEvent(event: UnsignedEvent): Promise<SignedEvent>;
}

declare global {
  interface Window {
    nostr?: NostrProvider;
  }
}

/**
 * What asking the extension for a signature produced.
 *
 * Two outcomes, not three. A missing extension is knowable — `window.nostr` is
 * simply not there — and everything else is not: NIP-07 gives an extension no
 * way to say "the person declined" as distinct from "something went wrong", and
 * every extension spells its rejection differently. Claiming to tell them apart
 * would mean guessing at message text and then telling the reviewer something
 * we do not know. So a signature that was not made is one state carrying the
 * extension's own words, and the UI phrases it as the ordinary way to abandon a
 * signature rather than as an alarm.
 */
export type SignerOutcome =
  | { kind: "signed"; event: SignedEvent }
  | { kind: "unavailable" }
  | { kind: "refused"; message: string };

/** What to tell a reviewer with no NIP-07 extension installed. */
export const NO_EXTENSION_MESSAGE =
  "Signing needs a NIP-07 browser extension, which holds your key and never gives it to this page. There is no other way to sign.";

/**
 * Build the approval event for a repository and a statement.
 *
 * `created_at` is envelope metadata: it never enters a digest, is not part of
 * the statement, and the local process does not check it. It is here because
 * NIP-01 requires it.
 */
export function approvalEvent(repositoryId: string, statementJson: string): UnsignedEvent {
  return {
    kind: APPROVAL_KIND,
    created_at: Math.floor(Date.now() / 1000),
    tags: [
      ["d", repositoryId],
      [MARKER_TAG, MARKER_VERSION],
    ],
    content: statementJson,
  };
}

/**
 * Ask the reviewer's extension to sign one approval event.
 *
 * The event is passed through **unmodified**. Its id is the SHA-256 of the
 * NIP-01 serialization of exactly these values, so re-serializing `content` —
 * even into JSON that parses the same — produces a signature over different
 * bytes, and the local process refuses those.
 *
 * `provider` is injectable for tests; nothing in the application passes it.
 */
export async function signApproval(
  event: UnsignedEvent,
  provider: NostrProvider | undefined = typeof window === "undefined" ? undefined : window.nostr,
): Promise<SignerOutcome> {
  if (provider === undefined) return { kind: "unavailable" };
  try {
    const signed = await provider.signEvent(event);
    // The extension is not trusted to have signed what it was given. This is
    // not the real check — the local process recomputes the id and verifies the
    // signature — but a signature over different content is worth catching
    // before it costs a round trip and a rescan.
    if (signed.content !== event.content) {
      return {
        kind: "refused",
        message:
          "The extension returned a signature over different content than it was given. Nothing was approved.",
      };
    }
    return { kind: "signed", event: signed };
  } catch (cause) {
    return { kind: "refused", message: describe(cause) };
  }
}

/** One line for whatever an extension threw, without ever logging it. */
function describe(cause: unknown): string {
  if (cause instanceof Error && cause.message.trim() !== "") return cause.message;
  if (typeof cause === "string" && cause.trim() !== "") return cause;
  return "The extension did not return a signature.";
}
