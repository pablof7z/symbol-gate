/**
 * The symbol-owned Markdown note editor.
 *
 * The inspector renders {@link NotesTab} in its Notes tab and needs nothing
 * else. A host that wants to flush the draft from outside the tab — before it
 * swaps tabs, say — drives {@link useNoteDraft} itself and passes the resulting
 * {@link NoteDraft} down.
 */

export { ConflictBanner } from "./ConflictBanner";
export type { ConflictBannerProps } from "./ConflictBanner";
export { NotesTab } from "./NotesTab";
export type { NotesTabProps } from "./NotesTab";
export {
  DEFAULT_NOTE_IDLE_MS,
  createNoteRecoveryBuffer,
  defaultNoteDraftApi,
  defaultNoteRecovery,
  useNoteDraft,
} from "./useNoteDraft";
export type {
  NoteConflict,
  NoteDraft,
  NoteDraftApi,
  NoteDraftStatus,
  NoteRecoveryBuffer,
  NoteRecoveryEntry,
  UseNoteDraftOptions,
} from "./useNoteDraft";
