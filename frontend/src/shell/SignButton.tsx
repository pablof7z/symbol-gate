/**
 * The single global approval action.
 *
 * This is the most consequential control in the product and almost all of its
 * behaviour is a refusal to do something:
 *
 * - **It never computes readiness.** Enablement comes from the core's
 *   `readiness.ready`, narrowed only by the store's fail-closed
 *   `readinessConfidence` guard, which can turn signing *off* and never on. A
 *   browser that decided for itself when a repository was ready to sign would
 *   be the approval authority, and it is not.
 * - **It shows no counts.** The blocking reason is one sentence, from the core,
 *   revealed on demand in the unavailable button's tooltip. A persistent
 *   "3 pending" is a dashboard, and the tree already says which rows are
 *   undecided.
 * - **It adds no confirmation to an ordinary change.** The explicit `Sign`
 *   action plus the extension's own prompt — which now shows the reviewed
 *   material itself, not a digest of it — *is* the ceremony.
 *   Another `Are you sure?` in front of it trains a reviewer to dismiss
 *   dialogs, which is worse than not having one at all.
 * - **It never assumes its own displayed state is sufficient.** The store
 *   submits the exact revision the session is displaying and the core rescans
 *   and revalidates before it stores anything; a 409 `session_stale` is the core
 *   catching what the browser could not.
 * - **It renders no signer material.** Only `SignResult`'s sanitized one-line
 *   `message` and its metadata reach the DOM, and nothing here logs a response.
 * - **It presents a mismatch as a finding, never as a retry.** When the material
 *   the reviewer signed is not the material the repository holds, that is the
 *   thing this application exists to catch, and it is named with the symbols
 *   responsible rather than smoothed into "try again".
 *
 * There are exactly two exceptions to "no confirmation", and each corresponds
 * to something consequential that the reviewer could otherwise sign without
 * ever having seen it:
 *
 * 1. **The initial baseline**, which accepts an existing surface wholesale
 *    rather than approving it item by item.
 * 2. **A policy change**, which binds into the signature and can be
 *    consequential while producing no symbol change at all — an empty tree is
 *    exactly the case where it is invisible.
 *
 * Both are one sentence and one button in the same popover — never a dialog,
 * never a dialog plus a checkbox — and that one act is what sets
 * `accept_baseline` / `accept_policy_change`. An ordinary reviewed change has
 * neither and signs on the first click.
 */

import type { ReactElement, ReactNode } from "react";
import { useEffect, useId, useRef, useState } from "react";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { toast } from "@/hooks/use-toast";
import { cn } from "@/lib/utils";
import type { SessionStore, SignConfirmations, SignOutcome } from "@/state/session";
import {
  sessionStore,
  useSessionActions,
  useSessionIndex,
  useSigningStatus,
} from "@/state/session";

import { TOAST_DURATION_MS } from "./Toaster";

/** The label for an ordinary change. */
export const SIGN_LABEL = "Sign";

/**
 * The label for the initial baseline.
 *
 * Visibly distinct wording, because the act is distinct: it adopts an existing
 * surface as a starting point rather than accepting reviewed changes to one.
 */
export const SIGN_BASELINE_LABEL = "Sign baseline";

/** The label on the confirmation that actually signs. */
export const CONFIRM_LABEL = "Accept and sign";

/**
 * The baseline confirmation sentence.
 *
 * It says what is actually happening — the existing names become the starting
 * point without having been individually approved — because that is the only
 * fact a reviewer needs in order to decide, and a vaguer sentence would make
 * this the generic dialog the design rejects.
 */
export const BASELINE_CONFIRMATION =
  "Signing accepts this repository's existing symbol surface as the starting point. These names are not individually approved as history; every change from here is reviewed one item at a time.";

/** The policy-change confirmation sentence. */
export const POLICY_CONFIRMATION =
  "The policy has changed since the last signature, and signing binds the new policy. A policy edit can matter even when no symbol changed.";

/** What the shell says while the reviewer's extension has the event. */
export const SIGNING_STATUS = "Waiting for your signing extension.";

/** Props for {@link SignButton}. */
export interface SignButtonProps {
  /** The session store. Defaults to the application's; injected by tests. */
  store?: SessionStore;
  /**
   * Every outcome, for the composition root and for tests.
   *
   * Nothing is required of the caller: the store refetches the complete session
   * after every signing attempt whatever the result, because `/sign` rescans
   * first and the session may have moved regardless of the outcome.
   */
  onOutcome?: (outcome: SignOutcome) => void;
}

/**
 * The header's `Sign` / `Sign baseline` control.
 *
 * Owns the in-progress state, the confirmations, the on-demand blocking
 * tooltip, and the transient result. It owns no session state.
 */
export function SignButton({ store = sessionStore, onOutcome }: SignButtonProps) {
  const index = useSessionIndex(store);
  const actions = useSessionActions(store);
  const signing = useSigning(store);

  const [confirmOpen, setConfirmOpen] = useState(false);

  // A `blocked` result carries the core's readiness at the moment of the final
  // rescan, which is newer than the readiness this component rendered with.
  // Holding it lets the tooltip name the reason the reviewer just hit, until the
  // store's refetch replaces it with the authoritative value.
  const [refusedReason, setRefusedReason] = useState<string | null>(null);
  const reportedReason = index?.readiness.blocking_reason ?? null;
  const canSign = index?.canSign ?? false;
  useEffect(() => {
    setRefusedReason(null);
  }, [reportedReason, canSign]);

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
  const isBaseline = index?.mode === "baseline";
  const needsBaseline = index?.requiresBaselineConfirmation ?? false;
  const needsPolicy = index?.requiresPolicyConfirmation ?? false;
  const needsConfirmation = needsBaseline || needsPolicy;
  const label = isBaseline ? SIGN_BASELINE_LABEL : SIGN_LABEL;
  const blockingReason = refusedReason ?? reportedReason;

  // The server's boolean, and a guard that can only ever refuse.
  const inert = !canSign || signing;

  async function submit(): Promise<void> {
    if (inert) return;
    setConfirmOpen(false);
    // Reaching here with either flag set means the reviewer confirmed it in the
    // popover; nothing else in the application can set them.
    const confirmations: SignConfirmations = {
      acceptBaseline: needsBaseline,
      acceptPolicyChange: needsPolicy,
    };
    const outcome = await actions.sign(confirmations);
    if (!mounted.current) return;
    report(outcome);
    onOutcome?.(outcome);
  }

  function report(outcome: SignOutcome): void {
    if (outcome.kind === "failed") {
      // Only the typed error's own sanitized message. Never a raw rejection,
      // never a logged response body.
      toast({
        variant: "destructive",
        title: "Signing did not start",
        description: outcome.error.message,
        duration: TOAST_DURATION_MS,
      });
      return;
    }

    const result = outcome.result;
    switch (result.state) {
      case "signed":
        toast({
          title: isBaseline ? "Baseline signed" : "Signed",
          description: describeSigned(result),
          duration: TOAST_DURATION_MS,
        });
        return;
      case "blocked":
        // The signer was not invoked. Name what the core refused on.
        setRefusedReason(result.readiness.blocking_reason ?? result.message);
        toast({
          variant: "destructive",
          title: "Not signed",
          description: result.readiness.blocking_reason ?? result.message,
          duration: TOAST_DURATION_MS,
        });
        return;
      case "mismatch":
        // Not a retry, and never phrased as one. The signature is genuine; what
        // the reviewer read and approved is not what the repository holds,
        // which is the finding this whole application exists to produce. Say so
        // and name the symbols.
        toast({
          variant: "destructive",
          title: "What you signed is not what this repository contains",
          description: describeMismatch(result.message, result.symbols),
          duration: TOAST_DURATION_MS,
        });
        return;
      case "signer_untrusted":
      case "signature_invalid":
        // Failure, unavailability, or the reviewer cancelling at the signer.
        // Every decision is intact and no approval evidence exists.
        toast({
          variant: "destructive",
          title: "The signer did not complete",
          description: `${result.message} Nothing was approved, and your review decisions are unchanged.`,
          duration: TOAST_DURATION_MS,
        });
        return;
    }
  }

  // Rendered only inside a loaded session. The blocked and fatal screens carry
  // no header at all, and offering signing on either is exactly the thing the
  // error behaviour forbids.
  if (index === null) return null;

  const button = (
    <Button
      type="button"
      size="sm"
      // `aria-disabled` rather than `disabled`, deliberately. A `disabled`
      // button is not focusable, which would leave the blocking-reason tooltip
      // reachable by pointer only — and the reason a control is unavailable is
      // exactly what a keyboard user needs. The click handler is inert instead.
      aria-disabled={inert}
      aria-busy={signing}
      data-sign-state={signing ? "signing" : inert ? "blocked" : "ready"}
      {...(signing ? { "aria-describedby": statusId } : {})}
      className={cn(inert && "cursor-default opacity-50 hover:bg-primary")}
      onClick={() => {
        if (inert) return;
        // The confirmation is the popover below, and only a baseline or a
        // policy change opens it; an ordinary reviewed change signs here.
        if (needsConfirmation) setConfirmOpen((open) => !open);
        else void submit();
      }}
    >
      {signing ? "Signing…" : label}
    </Button>
  );

  // Radix composes through nested `asChild` slots: the popover trigger and the
  // tooltip trigger both merge their props onto the one real button element.
  const triggered = needsConfirmation ? <PopoverTrigger asChild>{button}</PopoverTrigger> : button;
  const control = withReason(triggered, blockingReason, inert);

  return (
    <TooltipProvider delayDuration={200}>
      <div className="flex items-center gap-2">
        {needsConfirmation ? (
          <Popover open={confirmOpen} onOpenChange={setConfirmOpen}>
            {control}
            <PopoverContent align="end" className="w-80 space-y-3" aria-label={label}>
              {needsBaseline ? (
                <p className="text-sm text-foreground">{BASELINE_CONFIRMATION}</p>
              ) : null}
              {needsPolicy ? (
                <p className="text-sm text-foreground">
                  {POLICY_CONFIRMATION}
                  {index.policy.changed_fields.length === 0 ? null : (
                    <>
                      {" "}
                      Changed:{" "}
                      <span className="font-mono text-sg-type">
                        {index.policy.changed_fields.join(", ")}
                      </span>
                      .
                    </>
                  )}
                </p>
              ) : null}
              <Button type="button" size="sm" onClick={() => void submit()}>
                {CONFIRM_LABEL}
              </Button>
            </PopoverContent>
          </Popover>
        ) : (
          control
        )}

        {/*
          Progress is announced, not imposed. The signer may wait minutes for a
          hardware key touch, and nothing about that should block the tree, the
          inspector, or the reviewer's ability to keep reading.
        */}
        <span id={statusId} role="status" aria-live="polite" className="text-sg-secondary">
          {signing ? SIGNING_STATUS : ""}
        </span>
      </div>
    </TooltipProvider>
  );
}

/** Whether this client's own signing attempt is still outstanding. */
function useSigning(store: SessionStore): boolean {
  return useSigningStatus(store).kind === "in_progress";
}

/**
 * Wrap the control in a tooltip that states why it is unavailable.
 *
 * On demand only: Radix mounts the content into a portal when the trigger is
 * hovered or focused and unmounts it again, so the reason is never a persistent
 * line of status prose in the header.
 */
function withReason(trigger: ReactElement, reason: string | null, inert: boolean): ReactNode {
  if (!inert || reason === null) return trigger;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{trigger}</TooltipTrigger>
      <TooltipContent side="bottom" align="end" className="max-w-xs">
        {reason}
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * The mismatch line, naming the symbols responsible.
 *
 * A reviewer told only that "the material differs" has nowhere to go. The
 * symbols are what they open next, so the first few are named in the toast and
 * the rest are counted; the full list is in the result the store holds.
 */
function describeMismatch(message: string, symbols: string[]): string {
  if (symbols.length === 0) return message;
  const named = symbols.slice(0, MISMATCH_SYMBOLS_SHOWN).join(", ");
  const rest = symbols.length - MISMATCH_SYMBOLS_SHOWN;
  return rest > 0 ? `${message} ${named}, and ${String(rest)} more.` : `${message} ${named}.`;
}

/** How many differing symbols the toast names before it starts counting. */
const MISMATCH_SYMBOLS_SHOWN = 3;

/**
 * The success line.
 *
 * Says **stored**, not verified, and the distinction is the whole trust model.
 * Completing a signature writes approval evidence; it does not check the
 * signing key against a trusted one. Authorization is decided by `verify`,
 * against a key named from outside the repository — a key the repository names
 * for itself has none.
 *
 * `signer_pubkey` is public information and the only key identity the browser
 * ever handles. It is never rendered as an identity claim: a valid signature
 * proves possession of a key, not that a named person reviewed anything.
 */
function describeSigned(result: { sequence: number; signer_pubkey: string }): string {
  return `Evidence stored at approval sequence ${String(result.sequence)}. Verify it against a trusted key.`;
}
