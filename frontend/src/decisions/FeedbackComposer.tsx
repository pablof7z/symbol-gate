/**
 * The feedback composer: the alternative to approval.
 *
 * There is no reject ceremony in this product and this file does not invent
 * one. A reviewer either approves an item or says, in their own words, what
 * needs to change. Submitting non-empty feedback attaches it to that exact
 * item, moves the item into `feedback_requested`, blocks signing, and advances
 * to the next pending item.
 *
 * The rule that is easiest to get subtly wrong, so it is stated here and tested
 * by name: **clearing feedback returns the item to pending. It never approves
 * it.** This component asks the core to clear, renders whatever the core
 * returns, and has no code path that could produce an approval.
 */

import { forwardRef, useCallback, useId, useImperativeHandle, useRef, useState } from "react";

import type { ReviewItemView } from "@/api/types";
import { reviewApi } from "@/api/client";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";

import type { DecisionsApi } from "./decisionModel";
import {
  canSubmitFeedback,
  feedbackDraftFor,
  itemIdentity,
  mutationTarget,
  normalizeFeedbackMessage,
} from "./decisionModel";
import type { PresetsApi } from "./PresetPopover";
import { PresetPopover } from "./PresetPopover";
import { SHORTCUT_KEYS } from "./useShortcuts";
import type { DecisionCallbacks } from "./useItemMutation";
import { useItemMutation } from "./useItemMutation";

/** The imperative surface the `F` shortcut drives. */
export interface FeedbackComposerHandle {
  /** Move keyboard focus into the composer, caret at the end of the draft. */
  focus: () => void;
}

/** Props for {@link FeedbackComposer}. */
export interface FeedbackComposerProps extends DecisionCallbacks {
  /** The item being decided; `null` renders nothing. */
  item: ReviewItemView | null;
  /** The authoritative `SessionView.revision`. Sent as the stale guard. */
  revision: number;
  /** Swapped in tests. Defaults to the real client. */
  api?: (DecisionsApi & PresetsApi) | undefined;
  /** Extra classes for the host's layout. */
  className?: string | undefined;
}

/**
 * Compose, edit, and clear the feedback on exactly one item.
 *
 * Returns `null` when there is no item, so the host can mount it
 * unconditionally alongside {@link ApproveButton}.
 */
export const FeedbackComposer = forwardRef<FeedbackComposerHandle, FeedbackComposerProps>(
  function FeedbackComposer(
    { item, revision, api = reviewApi, className, onMutated, onAdvance, onStale, onError },
    ref,
  ) {
    const callbacks: DecisionCallbacks = { onMutated, onAdvance, onStale, onError };
    const { run, pending, failure, resetFailure } = useItemMutation(item, callbacks);

    const textareaId = useId();
    const hintId = `${textareaId}-hint`;
    const textareaRef = useRef<HTMLTextAreaElement>(null);

    // The draft is reset by adjusting state during render rather than in an
    // effect, so a selection change never briefly shows the previous item's
    // words. `itemIdentity` includes the digest: after a rescan replaces an
    // item, the composer starts from what the core holds, not from what the
    // reviewer was typing against the old digest.
    const identity = itemIdentity(item);
    const [boundTo, setBoundTo] = useState(identity);
    const [draft, setDraft] = useState(() => feedbackDraftFor(item));
    if (boundTo !== identity) {
      setBoundTo(identity);
      setDraft(feedbackDraftFor(item));
    }

    useImperativeHandle(
      ref,
      () => ({
        focus: () => {
          const textarea = textareaRef.current;
          if (textarea === null) return;
          textarea.focus();
          const end = textarea.value.length;
          textarea.setSelectionRange(end, end);
        },
      }),
      [],
    );

    const insertPreset = useCallback((text: string) => {
      setDraft(text);
      const textarea = textareaRef.current;
      if (textarea === null) return;
      textarea.focus();
      const end = text.length;
      textarea.setSelectionRange(end, end);
    }, []);

    const submit = useCallback(() => {
      // Guarded here as well as on the button: whitespace-only feedback must be
      // unreachable, not merely inconvenient.
      if (item === null || !canSubmitFeedback(draft)) return;
      void run(
        (target) => api.requestFeedback(target, normalizeFeedbackMessage(draft)),
        mutationTarget(item, revision),
        { advanceOnSuccess: true },
      );
    }, [api, draft, item, revision, run]);

    const clear = useCallback(() => {
      if (item === null) return;
      // Clearing returns the item to pending. Selection stays put: the reviewer
      // asked to reconsider this item, so this is not the moment to move them
      // somewhere else.
      void run((target) => api.clearFeedback(target), mutationTarget(item, revision), {
        advanceOnSuccess: false,
      });
      setDraft("");
    }, [api, item, revision, run]);

    if (item === null) return null;

    const submittable = canSubmitFeedback(draft) && !pending;
    const hasFeedback = item.feedback !== null;

    return (
      <div className={cn("flex flex-col gap-2", className)}>
        <div className="flex items-center justify-between gap-2">
          <label htmlFor={textareaId} className="text-sm font-medium">
            Feedback
          </label>
          <PresetPopover
            draft={draft}
            onInsert={insertPreset}
            api={api}
            disabled={pending}
            {...(onError === undefined ? {} : { onError })}
          />
        </div>

        <Textarea
          id={textareaId}
          ref={textareaRef}
          value={draft}
          rows={4}
          aria-describedby={hintId}
          placeholder="What needs to change before this can be approved?"
          onChange={(event) => {
            setDraft(event.target.value);
            resetFailure();
          }}
        />
        <p id={hintId} className="text-xs text-muted-foreground">
          {`Requesting changes marks this symbol and blocks signing until it is resolved. Press ${SHORTCUT_KEYS.feedback} to return here.`}
        </p>

        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="secondary"
            onClick={submit}
            disabled={!submittable}
            aria-busy={pending}
            title="Attach this feedback to this symbol and move to the next pending item"
          >
            {hasFeedback ? "Update feedback" : "Request changes"}
          </Button>
          {hasFeedback ? (
            <Button
              type="button"
              variant="ghost"
              onClick={clear}
              disabled={pending}
              title="Remove this feedback and return the symbol to pending. It is not approved."
            >
              Clear feedback
            </Button>
          ) : null}
        </div>

        {hasFeedback ? (
          <p className="text-sm text-muted-foreground">
            Changes requested. This symbol stays unapproved until the feedback is cleared or
            resolved.
          </p>
        ) : null}

        {item.carried_feedback.length === 0 ? null : (
          <section aria-labelledby={`${textareaId}-carried`} className="flex flex-col gap-1">
            <h3 id={`${textareaId}-carried`} className="text-xs font-medium text-muted-foreground">
              Carried from a superseded item
            </h3>
            <ul className="flex flex-col gap-1">
              {item.carried_feedback.map((carried, index) => (
                <li key={`${index}-${carried.message}`} className="text-sm text-muted-foreground">
                  {carried.message}
                </li>
              ))}
            </ul>
          </section>
        )}

        {failure === null ? null : (
          <p role="status" className="text-sm text-destructive">
            {failure}
          </p>
        )}
      </div>
    );
  },
);
