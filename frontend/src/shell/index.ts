/**
 * The application shell: header, signing, blocking states, transient results.
 *
 * Everything the reviewer sees that is not the tree or the selected-symbol
 * panel is here, and it is deliberately almost nothing. Nothing exported below
 * accepts an item id, an item digest, or a session revision except through the
 * session store, so no part of the shell can decide anything.
 */

export { BlockingState, MissingTokenState } from "./BlockingState";
export type { BlockingDetails, BlockingStateProps } from "./BlockingState";

export { Header, SEARCH_TRIGGER_LABEL } from "./Header";
export type { HeaderProps } from "./Header";

export {
  BASELINE_CONFIRMATION,
  CONFIRM_LABEL,
  POLICY_CONFIRMATION,
  SIGNING_STATUS,
  SIGN_BASELINE_LABEL,
  SIGN_LABEL,
  SignButton,
} from "./SignButton";
export type { SignButtonProps } from "./SignButton";

export { TOAST_DURATION_MS, Toaster } from "./Toaster";
