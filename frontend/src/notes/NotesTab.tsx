/**
 * The symbol-owned Markdown note editor.
 *
 * A plain textarea over raw Markdown, deliberately. Headings, lists, links and
 * fenced code blocks are persisted as the exact characters the reviewer typed;
 * there is no rich-text document model to translate through and no rendered
 * preview in V1, because a preview is a convenience and lossless round-tripping
 * is not.
 *
 * The editor is collaborative ground, not a decision. Nothing on this tab can
 * approve an item, clear feedback, or move signing readiness — the only requests
 * it can make are `GET /notes` and `POST /notes/save`.
 */

import { useEffect, useRef } from "react";

import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";

import { ConflictBanner } from "./ConflictBanner";
import { useNoteDraft } from "./useNoteDraft";
import type { NoteDraft, NoteDraftApi, NoteRecoveryBuffer } from "./useNoteDraft";

/** Props for {@link NotesTab}. */
export interface NotesTabProps {
  /** The selected symbol's canonical key; `null` renders the empty state. */
  symbolKey: string | null;
  /** The selected symbol's short name, for the editor's accessible name. */
  symbolName?: string;
  /** Endpoint surface. Defaults to the real client. */
  api?: NoteDraftApi;
  /** Idle period before an edit autosaves. */
  idleMs?: number;
  /** Where unsaved text survives a tab switch. */
  recovery?: NoteRecoveryBuffer;
  /**
   * An already-constructed draft, when the host drives the hook itself.
   *
   * The inspector may want to flush the draft from outside — before it swaps
   * tabs, say — which needs the same `NoteDraft` this component renders.
   */
  draft?: NoteDraft;
}

/** One line of state, phrased for a reviewer rather than for a protocol. */
function statusLine(draft: NoteDraft): string {
  switch (draft.status) {
    case "idle":
      return "";
    case "loading":
      return "Loading the note…";
    case "saving":
      return "Saving…";
    case "unsaved":
      return "Unsaved changes";
    case "conflict":
      return "Changed outside the browser";
    case "error":
      return draft.error?.message ?? "The note could not be loaded.";
    case "clean":
      return draft.exists ? "Saved" : "No note yet";
  }
}

/** The Notes tab: a raw Markdown editor with autosave and conflict handling. */
export function NotesTab(props: NotesTabProps): React.JSX.Element {
  const hookDraft = useNoteDraft({
    symbolKey: props.draft === undefined ? props.symbolKey : null,
    ...(props.api === undefined ? {} : { api: props.api }),
    ...(props.idleMs === undefined ? {} : { idleMs: props.idleMs }),
    ...(props.recovery === undefined ? {} : { recovery: props.recovery }),
  });
  const draft = props.draft ?? hookDraft;

  // Keep the newest `saveNow` reachable from an unmount cleanup that must not
  // re-run on every render: the flush has to happen when the tab goes away, and
  // only then.
  const saveNowRef = useRef(draft.saveNow);
  useEffect(() => {
    saveNowRef.current = draft.saveNow;
  });
  useEffect(() => {
    return () => {
      void saveNowRef.current();
    };
  }, []);

  if (props.symbolKey === null && draft.symbolKey === null) {
    return (
      <p className="p-3 text-sg-summary text-sg-muted">No symbol selected.</p>
    );
  }

  const label =
    props.symbolName === undefined
      ? "Markdown note"
      : `Markdown note for ${props.symbolName}`;
  const status = statusLine(draft);
  const external = draft.mergeReference;

  return (
    <div className="flex h-full flex-col gap-2 p-3">
      {draft.conflict === null ? null : (
        <ConflictBanner
          conflict={draft.conflict}
          onReloadExternal={draft.reloadExternal}
          onKeepMine={draft.keepMine}
        />
      )}

      {draft.discarded === null ? null : (
        <p className="flex flex-wrap items-center gap-2 text-sg-summary text-sg-muted">
          Your version was replaced by the one on disk.
          <Button type="button" size="sm" variant="ghost" onClick={draft.restoreDiscarded}>
            Put my version back
          </Button>
        </p>
      )}

      {external === null ? null : (
        <details className="text-sg-summary text-sg-muted">
          <summary className="cursor-pointer select-none">
            The version on disk, to merge against
          </summary>
          <pre className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-words border border-input bg-muted/40 p-2 font-mono text-sg-summary">
            {external.body === "" ? "(empty)" : external.body}
          </pre>
        </details>
      )}

      <Textarea
        aria-label={label}
        // Markdown is source, not prose: the browser's own text services would
        // fight the syntax rather than help with it.
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        value={draft.body}
        disabled={draft.status === "loading"}
        onChange={(event) => draft.setBody(event.target.value)}
        placeholder="Markdown…"
        className="min-h-[12rem] flex-1 resize-none rounded-none font-mono text-sg-summary"
      />

      <div className="flex items-center justify-between gap-2">
        <span className="text-sg-secondary text-sg-muted" aria-live="polite">
          {status}
        </span>
        {/*
          Autosave is the normal path; this is here so a merge typed after
          "Keep my text" can be finished without leaving the tab. It is absent
          during a conflict rather than disabled — the banner is the control
          that matters then, and a greyed-out button beside it only invites
          clicking.
        */}
        {draft.status === "unsaved" ? (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => {
              void draft.saveNow();
            }}
          >
            Save now
          </Button>
        ) : null}
      </div>
    </div>
  );
}
