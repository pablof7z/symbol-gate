/**
 * Review decisions: approval, feedback, presets, and the review keyboard.
 *
 * The public surface the inspector and the shell build against. Everything here
 * is prop-driven and takes its API as an injectable port, so the host owns the
 * session state and this module owns only the decision.
 */

export { ApproveButton } from "./ApproveButton";
export type { ApproveButtonProps } from "./ApproveButton";

export { FeedbackComposer } from "./FeedbackComposer";
export type { FeedbackComposerHandle, FeedbackComposerProps } from "./FeedbackComposer";

export { PresetPopover } from "./PresetPopover";
export type { PresetPopoverProps, PresetsApi } from "./PresetPopover";

export {
  SHORTCUT_KEYS,
  isEditableTarget,
  shouldIgnoreShortcut,
  useShortcuts,
} from "./useShortcuts";
export type { ShortcutHandlers, UseShortcutsOptions } from "./useShortcuts";

export { decisionsApiFromActions, useItemMutation } from "./useItemMutation";
export type {
  DecisionCallbacks,
  ItemDecisionActions,
  ItemMutationRunner,
  ItemMutationState,
  RunOptions,
} from "./useItemMutation";

export {
  approvalAffordance,
  approvalRequirement,
  canSubmitFeedback,
  feedbackDraftFor,
  indexItems,
  indexOfItem,
  isReviewItemNode,
  itemForNode,
  itemIdentity,
  missingSummaryRequirement,
  mutationTarget,
  nextPendingItemAfter,
  nextReviewItemAfter,
  normalizeFeedbackMessage,
  presetId,
  previousPendingItemBefore,
  previousReviewItemBefore,
} from "./decisionModel";
export type { ApprovalAffordance, DecisionsApi, TreeCursor } from "./decisionModel";
