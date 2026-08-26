/**
 * The shared plumbing behind every item mutation this module issues.
 *
 * Approve, undo, feedback, and clear-feedback all have the same shape: send one
 * item's digest and the current revision, hand the authoritative reply back to
 * the host, and — critically — change nothing about what is displayed unless
 * the server said so.
 *
 * The rules encoded here, once, instead of four times:
 *
 * - **No optimistic state.** This hook holds `pending` and a failure line. It
 *   never holds a decision. The decision on screen always comes from the `item`
 *   prop the host owns and only ever replaces from a response.
 * - **No concurrent writes.** A second click while a mutation is in flight is
 *   dropped rather than queued. Two approvals racing against one revision would
 *   leave one of them provably stale.
 * - **A 409 is not an error screen.** `session_stale` means the reviewer's view
 *   is behind. It is surfaced as one brief line and handed to the host to
 *   refetch, with no modal and no retry — a retried approval against a changed
 *   session is the exact bug the digest protocol prevents.
 * - **Nothing survives a digest change.** State resets when the item's identity
 *   moves, so no decision, draft, or message can be shown against a replacement
 *   item that the core never approved.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { ApiError } from "@/api/errors";
import { StaleWriteError, isStaleWriteError, toApiError } from "@/api/errors";
import type { ItemMutation, MutationResult, ReviewItemView } from "@/api/types";
import type { MutationOutcome } from "@/state/session";

import type { DecisionsApi } from "./decisionModel";

/** What the host wants to hear about. */
export interface DecisionCallbacks {
  /**
   * The authoritative reply. The host applies `result.item`, or refetches the
   * session when `result.session_replaced` is true.
   */
  onMutated?: ((result: MutationResult) => void) | undefined;
  /**
   * Move selection to the next pending item in tree order.
   *
   * Called only after a successful mutation that asked for it, and never when
   * the projection was replaced — the old index means nothing at that point.
   */
  onAdvance?: ((from: ReviewItemView, result: MutationResult) => void) | undefined;
  /** A 409. The host should refetch the session and keep only what the core still holds. */
  onStale?: ((error: StaleWriteError) => void) | undefined;
  /** Any other failure, already typed. */
  onError?: ((error: ApiError) => void) | undefined;
}

/** Options for one {@link ItemMutationRunner} call. */
export interface RunOptions {
  /** Whether success should advance selection to the next pending item. */
  advanceOnSuccess: boolean;
}

/** Issues one mutation and routes its outcome. */
export type ItemMutationRunner = (
  call: (target: ItemMutation) => Promise<MutationResult>,
  target: ItemMutation,
  options: RunOptions,
) => Promise<void>;

/** What {@link useItemMutation} gives a component. */
export interface ItemMutationState {
  /** Send one mutation. Dropped silently if another is already in flight. */
  run: ItemMutationRunner;
  /** True while a mutation is in flight. Disables controls; never means "approved". */
  pending: boolean;
  /** One short line to show inline, or `null`. Never a modal. */
  failure: string | null;
  /** Clear the failure line, e.g. when the reviewer edits the draft again. */
  resetFailure: () => void;
}

/**
 * The line shown for a 409.
 *
 * Deliberately short and non-alarming: nothing was written, nothing was lost,
 * and the host is already refetching. `docs/REVIEW-API.md` calls this "the
 * client's view is out of date", which is what it says.
 */
const STALE_LINE = "The session moved on before this was recorded. Showing the current state.";

/**
 * Track one item's in-flight mutation.
 *
 * `item` is used only for identity: when its id or digest changes the hook
 * forgets everything it was holding.
 */
export function useItemMutation(
  item: ReviewItemView | null,
  callbacks: DecisionCallbacks,
): ItemMutationState {
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  // Refreshed after every render so `run` can stay stable while the host passes
  // fresh closures. Every read happens in an event handler, after paint.
  const latestCallbacks = useRef(callbacks);
  useEffect(() => {
    latestCallbacks.current = callbacks;
  });

  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const inFlight = useRef(false);

  const identity = item === null ? "" : `${item.id} ${item.digest}`;
  const lastIdentity = useRef(identity);
  useEffect(() => {
    if (lastIdentity.current === identity) return;
    lastIdentity.current = identity;
    setFailure(null);
  }, [identity]);

  const resetFailure = useCallback(() => {
    setFailure(null);
  }, []);

  const run = useCallback<ItemMutationRunner>(async (call, target, options) => {
    if (inFlight.current) return;
    inFlight.current = true;
    setPending(true);
    setFailure(null);

    // Captured before the await: the item this reply is allowed to speak for.
    const requested = target;

    try {
      const result = await call(requested);
      const { onMutated, onAdvance } = latestCallbacks.current;
      onMutated?.(result);

      if (options.advanceOnSuccess && !result.session_replaced && onAdvance !== undefined) {
        const decided = result.item;
        if (decided !== null) onAdvance(decided, result);
      }
    } catch (cause) {
      const error = toApiError(cause);
      if (isStaleWriteError(error)) {
        if (mounted.current) setFailure(STALE_LINE);
        latestCallbacks.current.onStale?.(error);
      } else {
        if (mounted.current) setFailure(error.message);
        latestCallbacks.current.onError?.(error);
      }
    } finally {
      inFlight.current = false;
      if (mounted.current) setPending(false);
    }
  }, []);

  return { run, pending, failure, resetFailure };
}

// ---------------------------------------------------------------------------
// Wiring the components to F-CLIENT's session store
// ---------------------------------------------------------------------------

/**
 * The item half of `SessionActions` in `@/state/session`.
 *
 * Declared structurally so this module depends on four method signatures rather
 * than on the whole store interface.
 */
export interface ItemDecisionActions {
  approveItem(itemId: string): Promise<MutationOutcome>;
  unapproveItem(itemId: string): Promise<MutationOutcome>;
  requestFeedback(itemId: string, message: string): Promise<MutationOutcome>;
  clearFeedback(itemId: string): Promise<MutationOutcome>;
}

/**
 * Drive the decision controls from the session store instead of the raw client.
 *
 * Pass the result as the `api` prop and the store keeps ownership of the
 * authoritative session: it looks the digest and the revision up in the session
 * it currently holds — stricter than trusting a component's copy — and it
 * applies the reply, refetches on `session_replaced`, and records the stale
 * notice itself.
 *
 * The component still submits one item and only one item. This adapter takes an
 * item id and returns a single-item result; like everything else in this
 * module, it has nowhere to put a second one.
 *
 * `session_replaced` arrives with no row and no revision the caller can trust,
 * so the translated result carries the revision the caller sent and a `null`
 * item. That is the honest reading: the store has already refetched, and the
 * component must not advance selection against an index that no longer means
 * anything.
 */
export function decisionsApiFromActions(actions: ItemDecisionActions): DecisionsApi {
  function translate(outcome: MutationOutcome, sentRevision: number): MutationResult {
    switch (outcome.kind) {
      case "applied":
        return {
          schema_version: 1,
          api_version: 1,
          revision: outcome.revision,
          item: outcome.item,
          session_replaced: false,
        };
      case "session_replaced":
        return {
          schema_version: 1,
          api_version: 1,
          revision: sentRevision,
          item: null,
          session_replaced: true,
        };
      case "stale":
        // Rethrown rather than returned: the component's own stale path is what
        // clears the in-flight state and shows the one-line notice.
        throw new StaleWriteError("session_stale", outcome.message);
      case "failed":
        throw outcome.error;
    }
  }

  return {
    approveItem: (target) =>
      actions.approveItem(target.item_id).then((o) => translate(o, target.session_revision)),
    unapproveItem: (target) =>
      actions.unapproveItem(target.item_id).then((o) => translate(o, target.session_revision)),
    requestFeedback: (target, message) =>
      actions
        .requestFeedback(target.item_id, message)
        .then((o) => translate(o, target.session_revision)),
    clearFeedback: (target) =>
      actions.clearFeedback(target.item_id).then((o) => translate(o, target.session_revision)),
  };
}
