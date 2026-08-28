/**
 * The one control that produces signatures, for the one declaration on screen.
 *
 * It signs the symbol the reviewer is reading, immediately, and almost all of
 * its behaviour is a refusal to do something:
 *
 * - **It decides nothing.** Enablement is one fact — this declaration has text
 *   to sign and no stored event already covers it. There is no readiness, no
 *   baseline, no policy gate, and nothing here computes whether a repository is
 *   "ready", because a browser that decided that would be the approval
 *   authority and it is not.
 * - **It accumulates nothing.** A reviewer approves one declaration at a time,
 *   having just read that one. A basket signed later would put a single
 *   extension prompt over things read at different moments, which is a claim
 *   about all of them made on the strength of the last one.
 * - **It never says "approved".** Storing an event is not verifying it: nothing
 *   in this round consulted a trusted key, and a coding agent with write access
 *   to the repository can write any event it likes. `symbol-gate verify` is
 *   what decides. Every string below says *stored*.
 * - **It adds no confirmation.** The extension's own prompt — which shows the
 *   declaration text itself, not a digest of it — *is* the ceremony. Another
 *   `Are you sure?` in front of it trains a reviewer to dismiss dialogs, which
 *   is worse than not having one.
 * - **It renders no signer material.** Only the store's sanitized one-line
 *   messages reach the DOM, and nothing here logs a response.
 * - **It distinguishes its failures.** No extension, a declined prompt, and a
 *   write the repository refused are three different things that ask three
 *   different things of the reviewer, and each is said in its own words.
 */

import { useEffect, useRef } from "react";

import { Button } from "@/components/ui/button";
import { toast } from "@/hooks/use-toast";
import { cn } from "@/lib/utils";
import type { SessionStore, SignOutcome } from "@/state/session";
import { sessionStore, useSessionActions, useSigningStatus, useTreeNode } from "@/state/session";

import { TOAST_DURATION_MS } from "./Toaster";

/** The button's label. */
export const SIGN_LABEL = "Sign this declaration";

/** The label while the reviewer's extension holds the prompt. */
export const SIGNING_LABEL = "Signing…";

/**
 * What the shell says while the extension has the event.
 *
 * Announced beside the button rather than imposed as a modal: the signer may
 * wait minutes for a hardware key touch, and nothing about that should stop the
 * reviewer reading on.
 */
export const SIGNING_STATUS = "Waiting for your signing extension.";

/** Props for {@link SignButton}. */
export interface SignButtonProps {
  /**
   * The canonical key of the declaration to sign.
   *
   * The declaration text itself is never passed in. The store reads it from
   * this key at the moment of signing, so what the extension is shown is what
   * the session holds now rather than what some component rendered earlier.
   */
  symbolKey: string;
  /** The session store. Defaults to the application's; injected by tests. */
  store?: SessionStore;
  /**
   * Every outcome, for the composition root and for tests.
   *
   * Nothing is required of the caller: the store refetches the complete session
   * after a stored signature, and the row updates from that.
   */
  onOutcome?: (outcome: SignOutcome) => void;
}

/**
 * The panel's signing control.
 *
 * Owns the in-progress state and the transient result. It owns no session state
 * and no idea of its own about what is signed.
 */
export function SignButton({ symbolKey, store = sessionStore, onOutcome }: SignButtonProps) {
  const node = useTreeNode(symbolKey, store);
  const actions = useSessionActions(store);
  const status = useSigningStatus(store);

  // The signer can block for minutes on a hardware key touch. Resolving into an
  // unmounted component must not raise a toast for a window that has gone.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  // Keyed, so a prompt still open for one symbol does not paint this button
  // while the reviewer reads another.
  const signing = status.kind === "in_progress" && status.key === symbolKey;
  // Any round at all, for any symbol: the extension takes one prompt at a time.
  const busy = status.kind === "in_progress";

  async function submit(): Promise<void> {
    if (busy) return;
    const outcome = await actions.sign(symbolKey);
    if (!mounted.current) return;
    reportSignOutcome(outcome);
    onOutcome?.(outcome);
  }

  // Rendered only for a declaration that has something to sign and nothing
  // stored over it yet. Re-signing text a stored event already covers would
  // write a second event saying exactly what the first one says; the "signature
  // stored" line beside the declaration is what stands here instead. A changed
  // declaration is no longer covered, and the control comes back on its own.
  if (node === null || !node.reviewable || node.declaration === null || node.signed) return null;

  return (
    <div className="mt-2 flex items-center gap-2">
      <Button
        type="button"
        size="sm"
        // `aria-disabled` rather than `disabled`, deliberately. A `disabled`
        // button is not focusable, which would put the reason it is unavailable
        // out of a keyboard user's reach. The click handler is inert instead.
        aria-disabled={busy}
        aria-busy={signing}
        data-sign-state={signing ? "signing" : busy ? "blocked" : "ready"}
        data-testid="declaration-sign"
        className={cn(busy && "cursor-default opacity-50 hover:bg-primary")}
        onClick={() => void submit()}
      >
        {signing ? SIGNING_LABEL : SIGN_LABEL}
      </Button>

      <span role="status" aria-live="polite" className="text-sg-secondary">
        {signing ? SIGNING_STATUS : ""}
      </span>
    </div>
  );
}

/**
 * Say what happened, in words that fit which of the failures it was.
 *
 * Only the store's own sanitized messages. Never a raw rejection, never a
 * logged response body.
 *
 * Exported because the keyboard reaches the store directly — `S` signs the
 * declaration under the cursor whether or not this control is mounted, and a
 * round with no visible outcome would leave a reviewer unable to tell a stored
 * signature from a prompt they never saw.
 */
export function reportSignOutcome(outcome: SignOutcome): void {
  switch (outcome.kind) {
    // A round was already running. The reviewer pressed again; nothing changed,
    // and the prompt they are waiting on is still the true one. Saying anything
    // here would be noise about a non-event.
    case "busy":
      return;
    case "stored":
      toast({
        title: outcome.stored > 0 ? STORED_TITLE : ALREADY_STORED_TITLE,
        description: VERIFY_NOTE,
        duration: TOAST_DURATION_MS,
      });
      return;
    case "failed":
      toast({
        variant: "destructive",
        title: FAILURE_TITLE[outcome.reason],
        description: outcome.message,
        duration: TOAST_DURATION_MS,
      });
      return;
  }
}

/** What a stored signature is announced as. */
export const STORED_TITLE = "Signature stored";

/**
 * What a round the repository already had is announced as.
 *
 * The server reports how many events it wrote. Zero means the identical event
 * was already there, which is a true and uninteresting outcome rather than a
 * failure — but calling it "stored" would claim this round did something.
 */
export const ALREADY_STORED_TITLE = "That signature was already stored";

/**
 * A title per failure, because they ask different things of the reviewer.
 *
 * Install something; decide again; or try the write again. A single "Nothing
 * was signed" over all three would leave them guessing which.
 */
export const FAILURE_TITLE = {
  no_extension: "No signing extension",
  declined: "Not signed",
  write_failed: "Signed, but not stored",
  nothing_to_sign: "Nothing to sign",
} as const;

/**
 * The line every success carries.
 *
 * Says **stored**, not verified, and the distinction is the whole trust model.
 * Completing a signature writes evidence into the repository; it does not check
 * the signing key against a trusted one. Authorization is decided by `verify`,
 * against a key named from outside the repository — a key the repository names
 * for itself has none.
 */
const VERIFY_NOTE = "Run symbol-gate verify to check this against a trusted key.";
