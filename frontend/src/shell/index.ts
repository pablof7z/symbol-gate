/**
 * The application shell: header, signing, blocking states, transient results.
 *
 * Everything the reviewer sees that is not the tree or the selected-symbol
 * panel is here, and it is deliberately almost nothing. Nothing exported below
 * decides anything: the shell offers the signing control, the question form,
 * and the keyboard that reaches them, and every one of those goes through the
 * session store.
 */

export { BlockingState } from "./BlockingState";
export type { BlockingDetails, BlockingStateProps } from "./BlockingState";

export { Header, SEARCH_TRIGGER_LABEL } from "./Header";
export type { HeaderProps } from "./Header";

export {
  ALREADY_STORED_TITLE,
  FAILURE_TITLE,
  SIGNING_LABEL,
  SIGNING_STATUS,
  SIGN_LABEL,
  STORED_TITLE,
  SignButton,
} from "./SignButton";
export type { SignButtonProps } from "./SignButton";

export { QuestionComposer } from "./QuestionComposer";
export type { QuestionComposerHandle, QuestionComposerProps } from "./QuestionComposer";

export {
  SHORTCUT_KEYS,
  isEditableTarget,
  shouldIgnoreShortcut,
  useShortcuts,
} from "./useShortcuts";
export type { ShortcutHandlers, UseShortcutsOptions } from "./useShortcuts";

export { TOAST_DURATION_MS, Toaster } from "./Toaster";

export { ThemeToggle } from "./ThemeToggle";
export type { ThemeToggleProps } from "./ThemeToggle";
