/**
 * The choice a reviewer is given when a note changed outside the browser.
 *
 * This is the one screen in the notes editor that must not be a generic error.
 * "Error 409" tells a reviewer nothing they can act on; what actually happened
 * is that a coding agent saved a different version of this note while they were
 * typing, their own text is safe and still in the editor, and exactly two things
 * can happen next — neither of them automatic and neither of them a merge.
 */

import { Button } from "@/components/ui/button";

import type { NoteConflict } from "./useNoteDraft";

/** Props for {@link ConflictBanner}. */
export interface ConflictBannerProps {
  /** The unresolved conflict, from {@link useNoteDraft}. */
  conflict: NoteConflict;
  /** Take the version on disk and discard the local text. */
  onReloadExternal: () => void;
  /** Keep the local text and merge it by hand. */
  onKeepMine: () => void;
}

/** The reload / keep-mine choice, with the version on disk available to read. */
export function ConflictBanner({
  conflict,
  onReloadExternal,
  onKeepMine,
}: ConflictBannerProps): React.JSX.Element {
  const external = conflict.external;

  return (
    <div
      role="alert"
      className="space-y-2 border border-input bg-muted/40 p-3 text-sg-summary text-foreground"
    >
      <p className="font-medium">This note changed outside the browser.</p>
      <p className="text-sg-muted">Nothing was saved or merged. Your text is below.</p>

      {external === null ? (
        <p className="text-sg-muted">The version on disk could not be read.</p>
      ) : (
        <details className="text-sg-muted">
          <summary className="cursor-pointer select-none">The version on disk</summary>
          <pre className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-words border border-input bg-background p-2 font-mono text-sg-summary">
            {external.body === "" ? "(empty)" : external.body}
          </pre>
        </details>
      )}

      <div className="flex flex-wrap items-center gap-2 pt-1">
        <Button
          type="button"
          size="sm"
          variant="outline"
          onClick={onReloadExternal}
          disabled={external === null}
        >
          Load the version on disk
        </Button>
        <Button type="button" size="sm" variant="secondary" onClick={onKeepMine}>
          Keep my text
        </Button>
      </div>
    </div>
  );
}
