/**
 * The note draft's guarantees, stated as tests.
 *
 * Timers are faked throughout, because every one of these behaviours is about
 * *when* a write happens: after an idle period, before the selection moves,
 * before the tab goes away — and, in the case that matters most, not at all.
 */

import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError, StaleWriteError } from "@/api/errors";
import type { NoteView } from "@/api/types";

import { createNoteRecoveryBuffer, useNoteDraft } from "./useNoteDraft";
import type { NoteDraftApi, NoteRecoveryBuffer } from "./useNoteDraft";

const KEY_A = "rust::pkg:demo/struct:Widget";
const KEY_B = "rust::pkg:demo/struct:Gadget";
const IDLE = 500;

function noteView(overrides: Partial<NoteView> & { symbol_key: string }): NoteView {
  return {
    path: ".symbol-gate/notes/demo.md",
    exists: true,
    revision: "r1",
    body: "",
    ...overrides,
  };
}

interface Harness {
  api: NoteDraftApi & {
    getNote: ReturnType<typeof vi.fn>;
    saveNote: ReturnType<typeof vi.fn>;
  };
  recovery: NoteRecoveryBuffer;
}

function harness(notes: Record<string, NoteView>): Harness {
  const getNote = vi.fn(async (key: string) => {
    const found = notes[key];
    if (found === undefined) throw new ApiError("not_found", `no note for ${key}`, 404);
    return found;
  });
  const saveNote = vi.fn(async (input: { symbol_key: string; body: string }) =>
    noteView({ symbol_key: input.symbol_key, body: input.body, revision: "r2", exists: true }),
  );
  return { api: { getNote, saveNote }, recovery: createNoteRecoveryBuffer() };
}

/** Let every already-resolved promise settle without advancing the clock. */
async function settle(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

/** Advance past the idle period and let the save that fires settle. */
async function idle(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(IDLE);
  });
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("loading", () => {
  it("loads an existing note's raw Markdown", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "# Existing\n", revision: "r1" }),
    });

    const { result } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    expect(result.current.body).toBe("# Existing\n");
    expect(result.current.baseRevision).toBe("r1");
    expect(result.current.exists).toBe(true);
    expect(result.current.status).toBe("clean");
  });

  it("gives a symbol with no note an empty editor and a null base revision", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "", exists: false, revision: null }),
    });

    const { result } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    expect(result.current.body).toBe("");
    expect(result.current.exists).toBe(false);
    expect(result.current.baseRevision).toBeNull();

    // Saving content is what creates the core-managed note.
    act(() => {
      result.current.setBody("First note.\n");
    });
    await idle();

    expect(api.saveNote).toHaveBeenCalledWith({
      symbol_key: KEY_A,
      base_revision: null,
      body: "First note.\n",
    });
  });

  it("loads the new note when the selection changes", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Widget note." }),
      [KEY_B]: noteView({ symbol_key: KEY_B, body: "Gadget note.", revision: "rb" }),
    });

    const { result, rerender } = renderHook(
      ({ key }: { key: string }) => useNoteDraft({ symbolKey: key, api, idleMs: IDLE, recovery }),
      { initialProps: { key: KEY_A } },
    );
    await settle();
    expect(result.current.body).toBe("Widget note.");

    rerender({ key: KEY_B });
    await settle();

    expect(result.current.body).toBe("Gadget note.");
    expect(result.current.baseRevision).toBe("rb");
  });
});

describe("autosave", () => {
  it("saves after the idle period with the revision it was based on", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Base.", revision: "r1" }),
    });

    const { result } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    act(() => {
      result.current.setBody("Base. Edited.");
    });
    // Not yet: an autosave on every keystroke is not an autosave.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(IDLE - 1);
    });
    expect(api.saveNote).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(api.saveNote).toHaveBeenCalledTimes(1);
    expect(api.saveNote).toHaveBeenCalledWith({
      symbol_key: KEY_A,
      base_revision: "r1",
      body: "Base. Edited.",
    });
    expect(result.current.status).toBe("clean");
    // The revision the next save is conditional on moves to what came back.
    expect(result.current.baseRevision).toBe("r2");
  });

  it("saves before the selection change discards the editor state", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Widget note.", revision: "ra" }),
      [KEY_B]: noteView({ symbol_key: KEY_B, body: "Gadget note.", revision: "rb" }),
    });

    const { result, rerender } = renderHook(
      ({ key }: { key: string }) => useNoteDraft({ symbolKey: key, api, idleMs: IDLE, recovery }),
      { initialProps: { key: KEY_A } },
    );
    await settle();

    act(() => {
      result.current.setBody("Widget note. Unsaved.");
    });
    expect(api.saveNote).not.toHaveBeenCalled();

    rerender({ key: KEY_B });
    await settle();

    expect(api.saveNote).toHaveBeenCalledTimes(1);
    expect(api.saveNote).toHaveBeenCalledWith({
      symbol_key: KEY_A,
      base_revision: "ra",
      body: "Widget note. Unsaved.",
    });
  });

  it("saves before unmounting, which is what a tab change is", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Base.", revision: "ra" }),
    });

    const { result, unmount } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    act(() => {
      result.current.setBody("Typed, then switched tabs.");
    });
    unmount();
    await act(async () => {
      await Promise.resolve();
    });

    expect(api.saveNote).toHaveBeenCalledWith({
      symbol_key: KEY_A,
      base_revision: "ra",
      body: "Typed, then switched tabs.",
    });
  });

  it("does not save when nothing was typed", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Untouched." }),
    });

    const { unmount } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();
    await idle();
    unmount();
    await settle();

    expect(api.saveNote).not.toHaveBeenCalled();
  });
});

describe("conflict", () => {
  async function conflicted() {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Shared start.\n", revision: "r1" }),
    });
    const rendered = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    api.saveNote.mockRejectedValueOnce(
      new StaleWriteError("note_stale", "the note changed on disk"),
    );
    api.getNote.mockResolvedValueOnce(
      noteView({ symbol_key: KEY_A, body: "Shared start.\nAgent added this.\n", revision: "r9" }),
    );

    act(() => {
      rendered.result.current.setBody("Shared start.\nReviewer added this.\n");
    });
    await idle();

    return { ...rendered, api, recovery };
  }

  it("preserves the reviewer's text and offers the choice", async () => {
    const { result } = await conflicted();

    expect(result.current.status).toBe("conflict");
    expect(result.current.body).toBe("Shared start.\nReviewer added this.\n");
    expect(result.current.conflict?.localBody).toBe("Shared start.\nReviewer added this.\n");
    expect(result.current.conflict?.external?.body).toBe("Shared start.\nAgent added this.\n");
    // Nothing was combined. Both sides are intact and separate.
    expect(result.current.body).not.toContain("Agent added this.");
  });

  it("issues no further save until the reviewer resolves it", async () => {
    const { result, api } = await conflicted();
    expect(api.saveNote).toHaveBeenCalledTimes(1);

    // Time passes, the reviewer keeps typing their merge, more time passes.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(IDLE * 20);
    });
    act(() => {
      result.current.setBody("Shared start.\nReviewer added this. And more.\n");
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(IDLE * 20);
    });

    expect(api.saveNote).toHaveBeenCalledTimes(1);
    expect(result.current.status).toBe("conflict");
  });

  it("does not save on an explicit save either, while the conflict stands", async () => {
    const { result, api } = await conflicted();

    await act(async () => {
      await result.current.saveNow();
    });

    expect(api.saveNote).toHaveBeenCalledTimes(1);
  });

  it("discards the local text only when the reviewer chooses reload", async () => {
    const { result } = await conflicted();

    expect(result.current.body).toBe("Shared start.\nReviewer added this.\n");
    act(() => {
      result.current.reloadExternal();
    });

    expect(result.current.body).toBe("Shared start.\nAgent added this.\n");
    expect(result.current.baseRevision).toBe("r9");
    expect(result.current.conflict).toBeNull();
    // The discarded text is still recoverable, because discarding was a choice.
    expect(result.current.discarded).toBe("Shared start.\nReviewer added this.\n");

    act(() => {
      result.current.restoreDiscarded();
    });
    expect(result.current.body).toBe("Shared start.\nReviewer added this.\n");
  });

  it("keeps the local text on keep-mine, merges nothing, and saves nothing by itself", async () => {
    const { result, api } = await conflicted();

    act(() => {
      result.current.keepMine();
    });

    expect(result.current.body).toBe("Shared start.\nReviewer added this.\n");
    expect(result.current.body).not.toContain("Agent added this.");
    expect(result.current.conflict).toBeNull();
    // The disk version stays on screen so the merge can be typed against it.
    expect(result.current.mergeReference?.body).toBe("Shared start.\nAgent added this.\n");
    // Choosing to keep does not itself write anything.
    expect(api.saveNote).toHaveBeenCalledTimes(1);

    // The reviewer's merge, once typed, saves against the revision on disk.
    act(() => {
      result.current.setBody("Shared start.\nAgent added this.\nReviewer added this.\n");
    });
    await idle();

    expect(api.saveNote).toHaveBeenCalledTimes(2);
    expect(api.saveNote).toHaveBeenLastCalledWith({
      symbol_key: KEY_A,
      base_revision: "r9",
      body: "Shared start.\nAgent added this.\nReviewer added this.\n",
    });
  });

  it("brings back unsaved text, and its conflict, when the reviewer returns", async () => {
    const { rerender, recovery, api } = await conflicted();

    rerender();
    // Leave for another symbol and come back.
    const second = renderHook(
      ({ key }: { key: string }) => useNoteDraft({ symbolKey: key, api, idleMs: IDLE, recovery }),
      { initialProps: { key: KEY_A } },
    );
    await settle();

    expect(second.result.current.body).toBe("Shared start.\nReviewer added this.\n");
    expect(second.result.current.status).toBe("conflict");
  });
});

describe("failures that are not conflicts", () => {
  it("keeps the text and reports the failure without looping", async () => {
    const { api, recovery } = harness({
      [KEY_A]: noteView({ symbol_key: KEY_A, body: "Base.", revision: "r1" }),
    });
    const { result } = renderHook(() =>
      useNoteDraft({ symbolKey: KEY_A, api, idleMs: IDLE, recovery }),
    );
    await settle();

    api.saveNote.mockRejectedValueOnce(new ApiError("io", "the note could not be written", 500));
    act(() => {
      result.current.setBody("Base. Edited.");
    });
    await idle();

    expect(result.current.body).toBe("Base. Edited.");
    expect(result.current.error?.code).toBe("io");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(IDLE * 10);
    });
    expect(api.saveNote).toHaveBeenCalledTimes(1);
  });
});
