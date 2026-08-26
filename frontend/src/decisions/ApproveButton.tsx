/**
 * The primary approval control.
 *
 * A selected pending review item always exposes this button in the inspector,
 * visible without opening a menu. It renders nothing at all for unchanged
 * context rows and for symbols reached by type navigation that sit outside the
 * projection — those never expose approval controls.
 *
 * Two rules govern everything below.
 *
 * **One item.** The request body comes from
 * {@link mutationTarget}, which takes a single item. There is no list, no
 * parent, no subtree, and no bulk endpoint to call.
 *
 * **Never optimistic.** The decision this component displays comes from the
 * `item` prop, which the host replaces only from a server response. While a
 * mutation is in flight the button reports that it is working; it does not
 * report that the item is approved. The core is the authority, and a decision
 * shown on an item the server did not approve is exactly the failure the digest
 * protocol exists to prevent.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { ReviewItemView, TreeNode } from "@/api/types";
import { reviewApi } from "@/api/client";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

import type { DecisionsApi } from "./decisionModel";
import { approvalAffordance, mutationTarget } from "./decisionModel";
import { SHORTCUT_KEYS } from "./useShortcuts";
import { useItemMutation } from "./useItemMutation";
import type { DecisionCallbacks } from "./useItemMutation";

/** Props for {@link ApproveButton}. */
export interface ApproveButtonProps extends DecisionCallbacks {
  /** The item the selected row decides; `null` for context or out-of-projection. */
  item: ReviewItemView | null;
  /**
   * The selected row, when there is one.
   *
   * Passing it lets the component refuse to render for `reviewable === false`
   * rows even if a caller mistakenly also passed an item.
   */
  node?: TreeNode | null | undefined;
  /** The authoritative `SessionView.revision`. Sent as the stale guard. */
  revision: number;
  /** Swapped in tests. Defaults to the real client. */
  api?: DecisionsApi | undefined;
  /** Extra classes for the host's layout. */
  className?: string | undefined;
}

/**
 * Approve, or undo an approval, for exactly one item.
 *
 * Returns `null` — rendering no DOM whatsoever — when the selection is not a
 * current review item, so the host can mount it unconditionally.
 */
export function ApproveButton({
  item,
  node = null,
  revision,
  api = reviewApi,
  className,
  onMutated,
  onAdvance,
  onStale,
  onError,
}: ApproveButtonProps): React.JSX.Element | null {
  const callbacks: DecisionCallbacks = { onMutated, onAdvance, onStale, onError };
  const { run, pending, failure, resetFailure } = useItemMutation(item, callbacks);
  const [action, setAction] = useState<"approve" | "undo" | null>(null);

  // A different item — or the same item at a different digest after a rescan —
  // starts with a clean slate. Nothing about the previous row survives here.
  const identity = item === null ? "" : `${item.id} ${item.digest}`;
  const lastIdentity = useRef(identity);
  useEffect(() => {
    if (lastIdentity.current === identity) return;
    lastIdentity.current = identity;
    setAction(null);
    resetFailure();
  }, [identity, resetFailure]);

  const approve = useCallback(() => {
    if (item === null) return;
    setAction("approve");
    void run(
      // One item. One digest. The whole invariant is this argument list.
      (target) => api.approveItem(target),
      mutationTarget(item, revision),
      { advanceOnSuccess: true },
    );
  }, [api, item, revision, run]);

  const undo = useCallback(() => {
    if (item === null) return;
    setAction("undo");
    void run((target) => api.unapproveItem(target), mutationTarget(item, revision), {
      advanceOnSuccess: false,
    });
  }, [api, item, revision, run]);

  const affordance = approvalAffordance(node, item);
  if (affordance.kind === "none" || affordance.kind === "awaiting_feedback") return null;

  return (
    <div className={cn("flex flex-col gap-2", className)}>
      {affordance.kind === "approve" ? (
        <Button
          type="button"
          onClick={approve}
          disabled={pending}
          aria-busy={pending && action === "approve"}
          title={`Approve this symbol (${SHORTCUT_KEYS.approve})`}
        >
          {pending && action === "approve" ? "Approving…" : "Approve"}
        </Button>
      ) : null}

      {affordance.kind === "blocked" ? <BlockedApproval requirement={affordance.requirement} /> : null}

      {affordance.kind === "undo" ? (
        <>
          {/* Decision state is spelled out, never carried by colour alone. */}
          <p className="text-sm text-muted-foreground">Approved in this review session.</p>
          <Button
            type="button"
            variant="outline"
            onClick={undo}
            disabled={pending}
            aria-busy={pending && action === "undo"}
            title="Return this symbol to pending. No other item is affected."
          >
            {pending && action === "undo" ? "Undoing…" : "Undo approval"}
          </Button>
        </>
      ) : null}

      {failure === null ? null : (
        <p role="status" className="text-sm text-destructive">
          {failure}
        </p>
      )}
    </div>
  );
}

/**
 * The unavailable approve control, beside the concrete missing requirement.
 *
 * The requirement is rendered as visible text rather than hidden in a tooltip:
 * it is the one thing the reviewer needs in order to act, and it names what
 * source must supply rather than announcing that a state is invalid.
 */
function BlockedApproval({ requirement }: { requirement: string }): React.JSX.Element {
  const describedBy = "approve-requirement";
  return (
    <>
      <Button type="button" disabled aria-describedby={describedBy}>
        Approve
      </Button>
      <p id={describedBy} className="text-sm text-muted-foreground">
        {requirement}
      </p>
    </>
  );
}
