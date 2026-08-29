/**
 * The NIP-07 signer, and the only place this application touches a key.
 *
 * The reviewer's private key lives in their browser extension. This module
 * hands the extension unsigned events and takes back signed ones. **The private
 * key never enters page JavaScript, the bundle, an API payload, or the
 * repository**, and nothing here may ever ask for one: NIP-07 exposes
 * `getPublicKey()` and `signEvent()`, and only the second is used.
 *
 * # One event per symbol
 *
 * Each event's `content` is one declaration, verbatim — the text the reviewer
 * read in the panel. The application asks for one at a time: a reviewer
 * approves one declaration, and one extension prompt showing exactly that text
 * is what they are approving. Each event stands alone as evidence, and a symbol
 * whose declaration later changes loses its approval without touching any
 * other.
 *
 * {@link signApprovals} nonetheless takes an array and handles a run of them,
 * including one that stops partway. It is the general shape of "hand these to a
 * key-holder" and costs nothing to keep correct; the application passes one.
 *
 * The event is an envelope, not a message. Symbol Gate publishes nothing and
 * has no relay configuration. Kind 29999 is in the ephemeral range, which
 * relays are specified not to store, so an approval that did leak cannot
 * quietly become part of someone's feed.
 */

import { activeProvider } from "./provider";
import type { SignedEvent, UnsignedEvent } from "./types";

export type { SignedEvent, UnsignedEvent };

/** The Nostr event kind Symbol Gate approvals are signed under. */
export const APPROVAL_KIND = 29999;

/** The tag naming the declaration an approval is about. */
export const SYMBOL_TAG = "symbol";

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
 * What asking the extension for signatures produced.
 *
 * Three outcomes, and the middle one is the interesting case: a reviewer who
 * approves twenty symbols and declines on the fifteenth prompt has still
 * genuinely approved fourteen. Throwing all of them away would ask them to do
 * the work again for no reason, so a partial batch is a real result rather than
 * a failure.
 */
export type SignerOutcome =
  | { kind: "signed"; events: SignedEvent[] }
  | { kind: "partial"; events: SignedEvent[]; message: string }
  | { kind: "unavailable" }
  | { kind: "refused"; message: string };

/** What to tell a reviewer with no NIP-07 extension installed. */
export const NO_EXTENSION_MESSAGE =
  "Signing needs a NIP-07 browser extension, which holds your key and never gives it to this page. There is no other way to sign.";

/**
 * Build the approval event for one symbol's declaration.
 *
 * There is deliberately no repository tag and no protocol marker. A signature
 * says a trusted key approved this declaration text, which is true wherever
 * that text appears; scoping it to a repository would claim something the
 * signature does not establish.
 *
 * `created_at` is envelope metadata: it never enters a comparison, so a wrong
 * clock makes no signature more or less valid.
 */
export function approvalEvent(symbol: string, declaration: string): UnsignedEvent {
  return {
    kind: APPROVAL_KIND,
    created_at: Math.floor(Date.now() / 1000),
    tags: [[SYMBOL_TAG, symbol]],
    content: declaration,
  };
}

/**
 * Ask the reviewer's extension to sign a batch of approval events.
 *
 * Each event is passed through **unmodified**. Its id is the SHA-256 of the
 * NIP-01 serialization of exactly those values, so re-serializing `content` —
 * even into text that looks the same — produces a signature over different
 * bytes, and those bytes will match no declaration.
 *
 * `provider` is injectable for tests; nothing in the application passes it.
 */
export async function signApprovals(
  events: UnsignedEvent[],
  provider: NostrProvider | undefined = activeProvider(),
): Promise<SignerOutcome> {
  if (provider === undefined) return { kind: "unavailable" };
  if (events.length === 0) return { kind: "signed", events: [] };

  const signed: SignedEvent[] = [];
  for (const event of events) {
    let result: SignedEvent;
    try {
      result = await provider.signEvent(event);
    } catch (cause) {
      const message = describe(cause);
      // Everything signed so far is genuine and is worth keeping.
      return signed.length === 0
        ? { kind: "refused", message }
        : { kind: "partial", events: signed, message };
    }
    // The extension is not trusted to have signed what it was given. This is
    // not the real check — a signature over different content simply matches no
    // declaration and approves nothing — but catching it here tells the
    // reviewer something true rather than letting it look like success.
    if (result.content !== event.content) {
      const message =
        "The extension returned a signature over different text than it was given.";
      return signed.length === 0
        ? { kind: "refused", message }
        : { kind: "partial", events: signed, message };
    }
    signed.push(result);
  }
  return { kind: "signed", events: signed };
}

/** One line for whatever an extension threw, without ever logging it. */
function describe(cause: unknown): string {
  if (cause instanceof Error && cause.message.trim() !== "") return cause.message;
  if (typeof cause === "string" && cause.trim() !== "") return cause;
  return "The extension did not return a signature.";
}
