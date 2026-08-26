/**
 * Loading, autosaving and conflict state for one symbol-owned Markdown note.
 *
 * A note is shared ground between a reviewer and a coding agent: both write the
 * same file. So this hook is built around one rule that outranks convenience —
 * **the reviewer's text is never lost and the agent's text is never silently
 * overwritten.** Everything below follows from that:
 *
 * - every save carries the `revision` (the note's content digest) it was based
 *   on, so the server can refuse a write that would clobber an external edit;
 * - a refused write (`note_stale`, HTTP 409) parks the draft in a conflict that
 *   only the reviewer can leave, and **stops autosaving entirely** — an autosave
 *   that keeps firing against a dead revision is a loop, and a loop is how the
 *   wrong version eventually wins;
 * - the two exits are explicit and neither one merges anything: reload the
 *   version on disk (discarding the local text, which stays recoverable), or
 *   keep the local text and merge by hand against the disk version this hook
 *   holds on to for exactly that purpose;
 * - unsaved text is written to a recovery buffer before any flush is attempted,
 *   so a note that fails to save while the reviewer clicks away comes back when
 *   they return instead of disappearing.
 *
 * Nothing here approves anything. The only endpoints this module can reach are
 * `GET /notes` and `POST /notes/save`; a note edit cannot create approval, clear
 * feedback, or move signing readiness, and {@link NoteDraftApi} is deliberately
 * narrow so that stays true by construction.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { getNote as getNoteRequest, saveNote as saveNoteRequest } from "@/api/client";
import { isAbortError, isStaleWriteError, toApiError } from "@/api/errors";
import type { ApiError } from "@/api/errors";
import type { NoteView, NotesSave } from "@/api/types";

/** The default idle period, in milliseconds, before an edit is autosaved. */
export const DEFAULT_NOTE_IDLE_MS = 800;

/**
 * The two note endpoints, as an injectable surface.
 *
 * Narrow on purpose. A component that can only read and write a note cannot
 * approve an item or clear feedback even by mistake.
 */
export interface NoteDraftApi {
  /** `GET /notes?key=…` */
  getNote(key: string, options?: { signal?: AbortSignal }): Promise<NoteView>;
  /** `POST /notes/save` — conditional on `base_revision`. */
  saveNote(input: NotesSave): Promise<NoteView>;
}

/** The real endpoints. */
export const defaultNoteDraftApi: NoteDraftApi = {
  getNote: (key, options) => getNoteRequest(key, options ?? {}),
  saveNote: (input) => saveNoteRequest(input),
};

/** One symbol's unsaved text, held so that leaving the tab cannot destroy it. */
export interface NoteRecoveryEntry {
  /** Exactly what the reviewer typed. */
  body: string;
  /** The revision that text was based on. */
  baseRevision: string | null;
  /** Whether the last attempt to save it was refused as stale. */
  conflicted: boolean;
}

/**
 * Where unsaved text waits while the reviewer is somewhere else.
 *
 * In memory only, for the lifetime of the page. It is editor state, not review
 * state: no decision, no feedback and no signing state may ever be kept in the
 * browser, and none is kept here.
 */
export interface NoteRecoveryBuffer {
  /** The unsaved entry for a symbol, or `undefined` when there is none. */
  get(symbolKey: string): NoteRecoveryEntry | undefined;
  /** Record unsaved text for a symbol. */
  set(symbolKey: string, entry: NoteRecoveryEntry): void;
  /** Forget a symbol's unsaved text, once the server has it. */
  delete(symbolKey: string): void;
}

/** A fresh, empty recovery buffer. Tests inject one to stay independent. */
export function createNoteRecoveryBuffer(): NoteRecoveryBuffer {
  const entries = new Map<string, NoteRecoveryEntry>();
  return {
    get: (symbolKey) => entries.get(symbolKey),
    set: (symbolKey, entry) => {
      entries.set(symbolKey, entry);
    },
    delete: (symbolKey) => {
      entries.delete(symbolKey);
    },
  };
}

/** The buffer the application shares across selections and tab switches. */
export const defaultNoteRecovery: NoteRecoveryBuffer = createNoteRecoveryBuffer();

/** What the editor is doing right now. */
export type NoteDraftStatus =
  /** No symbol is selected. */
  | "idle"
  /** Reading the note for the selected symbol. */
  | "loading"
  /** The editor matches what the server last confirmed. */
  | "clean"
  /** The reviewer has typed something that is not saved yet. */
  | "unsaved"
  /** A save is in flight. */
  | "saving"
  /** The note changed on disk; only the reviewer can resolve it. */
  | "conflict"
  /** The load failed for a reason that is not a conflict. */
  | "error";

/** A save that was refused because the note changed outside the browser. */
export interface NoteConflict {
  /** The reviewer's text at the moment the save was refused. Never discarded. */
  localBody: string;
  /**
   * The note as the server holds it now; `null` when re-reading it also failed.
   *
   * `null` is not a licence to overwrite. It only means the reviewer cannot be
   * shown the other side, so the choice is presented without it.
   */
  external: NoteView | null;
}

/** Everything {@link NotesTab} needs, and nothing that could change a decision. */
export interface NoteDraft {
  /** The symbol whose note is loaded; `null` when nothing is selected. */
  symbolKey: string | null;
  /** The raw Markdown in the editor, exactly as typed. */
  body: string;
  /** Record an edit. Safe during a conflict: that is how a manual merge is typed. */
  setBody(next: string): void;
  /** What the editor is doing. */
  status: NoteDraftStatus;
  /** Whether the note file exists on disk. */
  exists: boolean;
  /** The content digest every save is conditional on; `null` before creation. */
  baseRevision: string | null;
  /** Whether the editor holds text the server has not confirmed. */
  dirty: boolean;
  /** The unresolved conflict, or `null`. Autosave is off while this is set. */
  conflict: NoteConflict | null;
  /**
   * The disk version kept visible after `keepMine`, so the merge can be typed
   * against something. Cleared by the next successful save.
   */
  mergeReference: NoteView | null;
  /** Text replaced by `reloadExternal`, kept so the choice stays reversible. */
  discarded: string | null;
  /** A failure worth showing that is not a conflict. */
  error: ApiError | null;
  /** Save immediately if there is anything to save. Never saves during a conflict. */
  saveNow(): Promise<void>;
  /** Resolve a conflict by taking the disk version and discarding the local text. */
  reloadExternal(): void;
  /** Resolve a conflict by keeping the local text, to be merged by hand. */
  keepMine(): void;
  /** Put back the text `reloadExternal` replaced. */
  restoreDiscarded(): void;
}

/** Options for {@link useNoteDraft}. */
export interface UseNoteDraftOptions {
  /** The selected symbol's canonical key; `null` clears the editor. */
  symbolKey: string | null;
  /** Endpoint surface. Defaults to the real client. */
  api?: NoteDraftApi;
  /** Idle period before an edit autosaves. */
  idleMs?: number;
  /** Where unsaved text survives a tab switch. Defaults to a shared buffer. */
  recovery?: NoteRecoveryBuffer;
}

interface DraftState {
  symbolKey: string | null;
  status: NoteDraftStatus;
  body: string;
  baseRevision: string | null;
  exists: boolean;
  conflict: NoteConflict | null;
  mergeReference: NoteView | null;
  discarded: string | null;
  error: ApiError | null;
}

const EMPTY: DraftState = {
  symbolKey: null,
  status: "idle",
  body: "",
  baseRevision: null,
  exists: false,
  conflict: null,
  mergeReference: null,
  discarded: null,
  error: null,
};

/** True when the editor holds text the server has not confirmed. */
function isDirty(state: DraftState): boolean {
  return state.status === "unsaved" || state.status === "conflict" || state.status === "saving";
}

/**
 * Drive one symbol's note editor.
 *
 * Re-keys itself whenever `symbolKey` changes, flushing the previous symbol's
 * unsaved text on the way out.
 */
export function useNoteDraft(options: UseNoteDraftOptions): NoteDraft {
  const { symbolKey } = options;
  const idleMs = options.idleMs ?? DEFAULT_NOTE_IDLE_MS;
  const api = options.api ?? defaultNoteDraftApi;
  const recovery = options.recovery ?? defaultNoteRecovery;

  const [state, setState] = useState<DraftState>(EMPTY);

  // Cleanup runs after the render that changed `symbolKey`, so it cannot read
  // what it needs from a closure without reading a stale copy. Everything the
  // flush needs lives in refs for that reason alone.
  const stateRef = useRef<DraftState>(state);
  const apiRef = useRef(api);
  const recoveryRef = useRef(recovery);
  const idleRef = useRef(idleMs);
  const selectedRef = useRef(symbolKey);

  // Synced after every commit rather than during render. This effect is
  // declared first on purpose: React runs the previous render's cleanups before
  // any effect, so the flush below still sees the state it is meant to save,
  // and everything that runs later sees the current values.
  useEffect(() => {
    stateRef.current = state;
    apiRef.current = api;
    recoveryRef.current = recovery;
    idleRef.current = idleMs;
    selectedRef.current = symbolKey;
  });

  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const inFlightRef = useRef(false);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  /**
   * Write one note.
   *
   * `live` is false when the component that owns this draft is going away or has
   * already moved to another symbol: the request still goes out — an unsaved
   * note lost to a click is a real failure — but its result must not be written
   * back into state that now belongs to a different symbol.
   */
  const performSave = useCallback(async (live: boolean): Promise<void> => {
    const current = stateRef.current;
    const key = current.symbolKey;

    // A conflict is a hard stop. Not a retry, not "one more attempt": no further
    // write is issued until a human chooses which version survives.
    if (key === null || current.conflict !== null) return;
    if (!isDirty(current) || inFlightRef.current) return;

    const body = current.body;
    const baseRevision = current.baseRevision;

    inFlightRef.current = true;
    // Recorded before the request, so a failure this hook never gets to see
    // still leaves the reviewer's text somewhere it can be found again.
    recoveryRef.current.set(key, { body, baseRevision, conflicted: false });
    if (live) setState((previous) => ({ ...previous, status: "saving", error: null }));

    try {
      const saved = await apiRef.current.saveNote({
        symbol_key: key,
        base_revision: baseRevision,
        body,
      });
      recoveryRef.current.delete(key);
      if (!live) return;
      setState((previous) => {
        if (previous.symbolKey !== key) return previous;
        // The editor's text wins over the response body: the reviewer may have
        // typed during the round trip, and replacing what is under the cursor
        // with an older string is its own kind of lost work.
        const movedOn = previous.body !== body;
        return {
          ...previous,
          status: movedOn ? "unsaved" : "clean",
          baseRevision: saved.revision,
          exists: saved.exists,
          mergeReference: null,
          error: null,
        };
      });
    } catch (thrown) {
      if (isStaleWriteError(thrown) && thrown.code === "note_stale") {
        recoveryRef.current.set(key, { body, baseRevision, conflicted: true });
        // Re-read so the reviewer can see what the agent wrote. This is a read:
        // it changes nothing on disk and it does not touch the editor's text.
        let external: NoteView | null = null;
        try {
          external = await apiRef.current.getNote(key);
        } catch {
          external = null;
        }
        if (!live) return;
        setState((previous) =>
          previous.symbolKey === key
            ? {
                ...previous,
                status: "conflict",
                conflict: { localBody: previous.body, external },
                error: null,
              }
            : previous,
        );
        return;
      }
      const failure = toApiError(thrown);
      if (!live) return;
      setState((previous) =>
        previous.symbolKey === key ? { ...previous, status: "unsaved", error: failure } : previous,
      );
    } finally {
      inFlightRef.current = false;
    }
  }, []);

  const scheduleSave = useCallback(() => {
    clearTimer();
    timerRef.current = setTimeout(() => {
      timerRef.current = null;
      void performSave(true);
    }, idleRef.current);
  }, [clearTimer, performSave]);

  // Load on selection change; flush the previous symbol's edits on the way out.
  //
  // The cleanup also runs on unmount, which is what a tab change is, so both
  // "save before the selection changes" and "save before the tab changes" are
  // the same line of code and neither can be forgotten by a caller.
  useEffect(() => {
    if (symbolKey === null) return;

    const controller = new AbortController();

    void (async () => {
      try {
        const note = await apiRef.current.getNote(symbolKey, { signal: controller.signal });
        const pending = recoveryRef.current.get(symbolKey);
        setState((previous) => {
          if (selectedRef.current !== symbolKey) return previous;
          if (pending === undefined) {
            return {
              ...EMPTY,
              symbolKey,
              status: "clean",
              body: note.body,
              baseRevision: note.revision,
              exists: note.exists,
            };
          }
          // Unsaved text from an earlier visit outranks the server's copy: it is
          // the only copy of what the reviewer wrote.
          return {
            ...EMPTY,
            symbolKey,
            status: pending.conflicted ? "conflict" : "unsaved",
            body: pending.body,
            baseRevision: pending.baseRevision,
            exists: note.exists,
            conflict: pending.conflicted ? { localBody: pending.body, external: note } : null,
          };
        });
      } catch (thrown) {
        if (isAbortError(thrown)) return;
        const failure = toApiError(thrown);
        setState((previous) =>
          selectedRef.current === symbolKey
            ? { ...EMPTY, symbolKey, status: "error", error: failure }
            : previous,
        );
      }
    })();

    return () => {
      controller.abort();
      clearTimer();
      void performSave(false);
    };
  }, [symbolKey, clearTimer, performSave]);

  useEffect(() => clearTimer, [clearTimer]);

  const setBody = useCallback((next: string) => {
    setState((previous) => {
      // An edit belongs to the symbol that is actually selected. While a load is
      // in flight the editor is disabled, but the guard is here rather than in
      // the markup because attributing one symbol's text to another is the kind
      // of bug that only shows up as an unexplained note weeks later.
      if (previous.symbolKey === null || previous.symbolKey !== selectedRef.current) {
        return previous;
      }
      if (previous.body === next) return previous;
      if (previous.conflict !== null) {
        // Typing during a conflict is the manual merge. It must not re-arm the
        // autosave that the conflict switched off.
        return { ...previous, body: next, conflict: { ...previous.conflict, localBody: next } };
      }
      return { ...previous, body: next, status: "unsaved", error: null };
    });
  }, []);

  // Scheduling lives here rather than in `setBody` so that it observes the state
  // that was actually committed, including the conflict guard.
  useEffect(() => {
    if (state.status !== "unsaved") return;
    scheduleSave();
    return clearTimer;
  }, [state.status, state.body, scheduleSave, clearTimer]);

  const saveNow = useCallback(async () => {
    clearTimer();
    await performSave(true);
  }, [clearTimer, performSave]);

  const reloadExternal = useCallback(() => {
    setState((previous) => {
      const conflict = previous.conflict;
      if (conflict === null || conflict.external === null) return previous;
      if (previous.symbolKey !== null) recoveryRef.current.delete(previous.symbolKey);
      return {
        ...previous,
        status: "clean",
        body: conflict.external.body,
        baseRevision: conflict.external.revision,
        exists: conflict.external.exists,
        conflict: null,
        mergeReference: null,
        // The text the reviewer just gave up stays here rather than vanishing:
        // discarding is a choice, and a choice that cannot be undone is a trap.
        discarded: conflict.localBody,
        error: null,
      };
    });
  }, []);

  const keepMine = useCallback(() => {
    setState((previous) => {
      const conflict = previous.conflict;
      if (conflict === null) return previous;
      // Adopting the disk revision is what makes the reviewer's next save
      // possible at all. It is not an automatic overwrite: it happens only
      // because a human looked at both versions and chose this one. Nothing is
      // merged, and no save is issued here — the merge is typed first.
      const baseRevision = conflict.external?.revision ?? previous.baseRevision;
      if (previous.symbolKey !== null) {
        recoveryRef.current.set(previous.symbolKey, {
          body: conflict.localBody,
          baseRevision,
          conflicted: false,
        });
      }
      return {
        ...previous,
        status: "unsaved",
        body: conflict.localBody,
        baseRevision,
        conflict: null,
        // Kept on screen so "merge by hand" has something to merge against.
        mergeReference: conflict.external,
        error: null,
      };
    });
  }, []);

  const restoreDiscarded = useCallback(() => {
    setState((previous) => {
      if (previous.discarded === null) return previous;
      return { ...previous, body: previous.discarded, status: "unsaved", discarded: null };
    });
  }, []);

  // Until the load for the current selection lands, `state` still describes the
  // symbol that was selected before. Masking it here — rather than clearing it
  // from inside an effect — is what stops one symbol's text from ever appearing,
  // however briefly, under another symbol's name.
  const view = useMemo<DraftState>(
    () =>
      state.symbolKey === symbolKey
        ? state
        : symbolKey === null
          ? EMPTY
          : { ...EMPTY, symbolKey, status: "loading" },
    [state, symbolKey],
  );

  return useMemo<NoteDraft>(
    () => ({
      symbolKey: view.symbolKey,
      body: view.body,
      setBody,
      status: view.status,
      exists: view.exists,
      baseRevision: view.baseRevision,
      dirty: isDirty(view),
      conflict: view.conflict,
      mergeReference: view.mergeReference,
      discarded: view.discarded,
      error: view.error,
      saveNow,
      reloadExternal,
      keepMine,
      restoreDiscarded,
    }),
    [view, setBody, saveNow, reloadExternal, keepMine, restoreDiscarded],
  );
}
