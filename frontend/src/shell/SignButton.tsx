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
 *   action plus the external signer's own interaction *is* the ceremony.
 *   Another `Are you sure?` in front of it trains a reviewer to dismiss
 *   dialogs, which is worse than not having one at all.
 * - **It never assumes its own displayed state is sufficient.** The store
 *   submits the exact revision the session is displaying and the core rescans
 *   and revalidates before it invokes anything; a `stale` result is the core
 *   catching what the browser could not.
 * - **It renders no signer material.** Only `SignResult`'s sanitized one-line
 *   `message` and its metadata reach the DOM, and nothing here logs a response.
 *
 * The one exception to "no confirmation" is the initial baseline, which is a
 * genuinely different act: it accepts an existing surface wholesale rather than
 * approving it item by item. That gets exactly one confirmation — a sentence
 * and a button, not a dialog plus a checkbox — and it is the confirmation that
 * sets `accept_baseline: true`.
 */

import type { ReactElement, ReactNode } from "react";
import { useEffect, useId, useRef, useState } from "react";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { toast } from "@/hooks/use-toast";
import { cn } from "@/lib/utils";
import type { SessionStore, SignOutcome } from "@/state/session";
import {
  sessionStore,
  useCanSign,
  useReadiness,
  useSessionMode,
  useSessionActions,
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

/** The label on the baseline's single confirmation. */
export const BASELINE_CONFIRM_LABEL = "Accept baseline and sign";

/**
 * The one baseline confirmation sentence.
 *
 * It says what is actually happening — the existing names become the starting
 * point without having been individually approved — because that is the only
 * fact a reviewer needs in order to decide, and a vaguer sentence would make
 * this the generic dialog the design rejects.
 */
export const BASELINE_CONFIRMATION =
  "Signing accepts this repository's existing symbol surface as the starting point. These names are not individually approved as history; every change from here is reviewed one item at a time.";

/** What the shell says while the external signer is working. */
export const SIGNING_STATUS = "Waiting for the external signer.";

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
 * Owns the in-progress state, the baseline confirmation, the on-demand blocking
 * tooltip, and the transient result. It owns no session state.
 */
export function SignButton({ store = sessionStore, onOutcome }: SignButtonProps) {
  const mode = useSessionMode(store);
  const readiness = useReadiness(store);
  const canSign = useCanSign(store);
  const signingStatus = useSigningStatus(store);
  const actions = useSessionActions(store);

  const [confirmOpen, setConfirmOpen] = useState(false);

  // A `blocked` result carries the core's readiness at the moment of the final
  // rescan, which is newer than the readiness this component rendered with.
  // Holding it lets the tooltip name the reason the reviewer just hit, until the
  // store's refetch replaces it with the authoritative value.
  const [refusedReason, setRefusedReason] = useState<string | null>(null);
  const reportedReason = readiness?.blocking_reason ?? null;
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
  const isBaseline = mode === "baseline";
  const label = isBaseline ? SIGN_BASELINE_LABEL : SIGN_LABEL;
  const signing = signingStatus.kind === "in_progress";
  const blockingReason = refusedReason ?? reportedReason;

  // The server's boolean, and a guard that can only ever refuse.
  const inert = !canSign || signing;

  async function submit(): Promise<void> {
    if (inert) return;
    setConfirmOpen(false);
    // `accept_baseline` is `true` exactly when this session is a baseline, and
    // reaching here in baseline mode means the reviewer confirmed.
    const outcome = await actions.sign(isBaseline);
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
      case "stale":
        // The final rescan found different work. No signature was requested,
        // and the store has already replaced the session with the new one, so
        // the replacement items are open again.
        toast({
          variant: "destructive",
          title: "Signing stopped: the review work changed",
          description: result.message,
          duration: TOAST_DURATION_MS,
        });
        return;
      case "signer_failed":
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

  // Rendered only inside a loaded session; the blocked and fatal screens carry
  // no header at all, and offering signing on either is exactly the thing the
  // error behaviour forbids.
  if (mode === null || readiness === null) return null;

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
        // The baseline's single confirmation is the popover below; every other
        // session signs on this click, with no dialog in front of it.
        if (isBaseline) setConfirmOpen((open) => !open);
        else void submit();
      }}
    >
      {signing ? "Signing…" : label}
    </Button>
  );

  // Radix composes through nested `asChild` slots: the popover trigger and the
  // tooltip trigger both merge their props onto the one real button element.
  const triggered = isBaseline ? <PopoverTrigger asChild>{button}</PopoverTrigger> : button;
  const control = withReason(triggered, blockingReason, inert);

  return (
    <TooltipProvider delayDuration={200}>
      <div className="flex items-center gap-2">
        {isBaseline ? (
          <Popover open={confirmOpen} onOpenChange={setConfirmOpen}>
            {control}
            <PopoverContent align="end" className="w-80 space-y-3" aria-label={SIGN_BASELINE_LABEL}>
              <p className="text-sm text-foreground">{BASELINE_CONFIRMATION}</p>
              <Button type="button" size="sm" onClick={() => void submit()}>
                {BASELINE_CONFIRM_LABEL}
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
 * The success line.
 *
 * `signer_hint` is the wire contract's informational signer identity; it is
 * sanitized server-side and is never a credential. Nothing else from the result
 * is rendered.
 */
function describeSigned(result: { sequence: number; signer_hint: string | null }): string {
  const sequence = `Approval sequence ${String(result.sequence)}.`;
  return result.signer_hint === null ? sequence : `${sequence} Signer: ${result.signer_hint}.`;
}
