/**
 * The one control that produces signatures.
 *
 * It signs the declarations the reviewer selected, and almost all of its
 * behaviour is a refusal to do something:
 *
 * - **It decides nothing.** Enablement is one fact — the reviewer has selected
 *   at least one declaration. There is no readiness, no baseline, no policy
 *   gate, and nothing here computes whether a repository is "ready", because a
 *   browser that decided that would be the approval authority and it is not.
 * - **It never says "approved".** Storing an event is not verifying it: nothing
 *   in this round consulted a trusted key, and a coding agent with write access
 *   to the repository can write any event it likes. `symbol-gate verify` is
 *   what decides. Every string below says *stored*.
 * - **It adds no confirmation.** The explicit selection, plus the extension's
 *   own prompt — which shows the declaration text itself, not a digest of it —
 *   *is* the ceremony. Another `Are you sure?` in front of it trains a reviewer
 *   to dismiss dialogs, which is worse than not having one.
 * - **It renders no signer material.** Only the store's sanitized one-line
 *   messages reach the DOM, and nothing here logs a response.
 * - **It reports a partial round as a partial round.** A reviewer who declines
 *   at the fifteenth of twenty prompts has genuinely approved fourteen; those
 *   fourteen are stored and said so, and the rest stay selected.
 */

import { useEffect, useId, useRef } from "react";

import { Button } from "@/components/ui/button";
import { toast } from "@/hooks/use-toast";
import { cn } from "@/lib/utils";
import type { SessionStore, SignOutcome } from "@/state/session";
import {
  sessionStore,
  useSelected,
  useSessionActions,
  useSessionIndex,
  useSigningStatus,
} from "@/state/session";

import { TOAST_DURATION_MS } from "./Toaster";

/** The button's label. */
export const SIGN_LABEL = "Sign selected";

/** What the shell says while the reviewer's extension has the events. */
export const SIGNING_STATUS = "Waiting for your signing extension.";

/**
 * What the reviewer is told when nothing is selected.
 *
 * A sentence, not a disabled button with no explanation: the reason a control
 * is unavailable is exactly what a keyboard user needs, and this one is short
 * enough to state outright.
 */
export const NOTHING_SELECTED = "Select declarations in the tree to sign them.";

/** Props for {@link SignButton}. */
export interface SignButtonProps {
  /** The session store. Defaults to the application's; injected by tests. */
  store?: SessionStore;
  /**
   * Every outcome, for the composition root and for tests.
   *
   * Nothing is required of the caller: the store refetches the complete session
   * after a signing round whatever the result.
   */
  onOutcome?: (outcome: SignOutcome) => void;
}

/**
 * The header's signing control.
 *
 * Owns the in-progress state and the transient result. It owns no session
 * state and no selection.
 */
export function SignButton({ store = sessionStore, onOutcome }: SignButtonProps) {
  const index = useSessionIndex(store);
  const actions = useSessionActions(store);
  const selected = useSelected(store);
  const signing = useSigningStatus(store).kind === "in_progress";

  // The signer can block for minutes on a hardware key touch. Resolving into an
  // unmounted component must not raise a toast for a window that has gone.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const statusId = useId();
  const count = selected.size;
  const inert = signing || count === 0;

  async function submit(): Promise<void> {
    if (inert) return;
    const outcome = await actions.sign();
    if (!mounted.current) return;
    report(outcome);
    onOutcome?.(outcome);
  }

  function report(outcome: SignOutcome): void {
    switch (outcome.kind) {
      case "failed":
        // Only the store's own sanitized message. Never a raw rejection, never
        // a logged response body.
        toast({
          variant: "destructive",
          title: "Nothing was signed",
          description: outcome.message,
          duration: TOAST_DURATION_MS,
        });
        return;
      case "partial":
        toast({
          title: `Stored ${String(outcome.stored)} of ${String(outcome.stored + outcome.unsigned)}`,
          description: `${outcome.message} ${VERIFY_NOTE}`,
          duration: TOAST_DURATION_MS,
        });
        return;
      case "stored":
        toast({
          title: `Stored ${String(outcome.stored)}`,
          description: VERIFY_NOTE,
          duration: TOAST_DURATION_MS,
        });
        return;
    }
  }

  // Rendered only inside a loaded session. The blocked and fatal screens carry
  // no header at all, and offering signing on either is exactly the thing the
  // error behaviour forbids.
  if (index === null) return null;

  return (
    <div className="flex items-center gap-2">
      <Button
        type="button"
        size="sm"
        // `aria-disabled` rather than `disabled`, deliberately. A `disabled`
        // button is not focusable, which would put the reason it is unavailable
        // out of a keyboard user's reach. The click handler is inert instead.
        aria-disabled={inert}
        aria-busy={signing}
        data-sign-state={signing ? "signing" : inert ? "blocked" : "ready"}
        aria-describedby={statusId}
        className={cn(inert && "cursor-default opacity-50 hover:bg-primary")}
        onClick={() => void submit()}
      >
        {signing ? "Signing…" : count === 0 ? SIGN_LABEL : `${SIGN_LABEL} (${String(count)})`}
      </Button>

      {/*
        Progress is announced, not imposed. The signer may wait minutes for a
        hardware key touch, and nothing about that should block the tree, the
        inspector, or the reviewer's ability to keep reading.
      */}
      <span id={statusId} role="status" aria-live="polite" className="text-sg-secondary">
        {signing ? SIGNING_STATUS : selected.size === 0 ? NOTHING_SELECTED : ""}
      </span>
    </div>
  );
}

/**
 * The line every success carries.
 *
 * Says **stored**, not verified, and the distinction is the whole trust model.
 * Completing a signature writes evidence into the repository; it does not check
 * the signing key against a trusted one. Authorization is decided by `verify`,
 * against a key named from outside the repository — a key the repository names
 * for itself has none.
 */
const VERIFY_NOTE = "Run symbol-gate verify to check these against a trusted key.";
