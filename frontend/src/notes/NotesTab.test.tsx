/**
 * The Notes tab as a reviewer meets it.
 *
 * Two things are load-bearing here and are asserted rather than assumed: the
 * exact characters of the Markdown survive a round trip, and saving a note
 * changes nothing about any decision or about signing readiness.
 */

import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { StaleWriteError } from "@/api/errors";
import type { NoteView, Readiness, ReviewItemView } from "@/api/types";

import { NotesTab } from "./NotesTab";
import { createNoteRecoveryBuffer } from "./useNoteDraft";
import type { NoteRecoveryBuffer } from "./useNoteDraft";

const KEY = "rust::pkg:demo/struct:Widget";
const IDLE = 500;

/**
 * Every Markdown construct the spec names, in one string.
 *
 * Assembled from lines rather than written as a template literal so the fenced
 * code block's backticks are the literal characters that must round-trip.
 */
const MARKDOWN = [
  "# Heading",
  "",
  "- one",
  "- two",
  "",
  "[link](https://example.test/a%20path)",
  "",
  "```rust",
  "fn main() { let x = 1; }",
  "```",
  "",
  "Trailing *emphasis* and a  double space.",
  "",
].join("\n");

function noteView(overrides: Partial<NoteView>): NoteView {
  return {
    symbol_key: KEY,
    path: ".symbol-gate/notes/demo.md",
    exists: true,
    revision: "r1",
    body: "",
    ...overrides,
  };
}

/**
 * A full client whose decision endpoints exist only so a test can prove they
 * were never called.
 */
function fullClient(note: NoteView) {
  return {
    getNote: vi.fn(async () => note),
    saveNote: vi.fn(async (input: { symbol_key: string; body: string }) =>
      noteView({ symbol_key: input.symbol_key, body: input.body, revision: "r2" }),
    ),
    approveItem: vi.fn(),
    unapproveItem: vi.fn(),
    requestFeedback: vi.fn(),
    clearFeedback: vi.fn(),
    setLabels: vi.fn(),
    sign: vi.fn(),
    rescan: vi.fn(),
  };
}

function editor(): HTMLTextAreaElement {
  return screen.getByRole("textbox", { name: /markdown note/i }) as HTMLTextAreaElement;
}

async function settle(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function idle(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(IDLE);
  });
}

let recovery: NoteRecoveryBuffer;

beforeEach(() => {
  vi.useFakeTimers();
  recovery = createNoteRecoveryBuffer();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("editing", () => {
  it("loads existing content as raw Markdown", async () => {
    const client = fullClient(noteView({ body: "# Existing\n\nStill Markdown.\n" }));
    render(<NotesTab symbolKey={KEY} symbolName="Widget" api={client} idleMs={IDLE} recovery={recovery} />);
    await settle();

    expect(editor()).toHaveValue("# Existing\n\nStill Markdown.\n");
    expect(screen.getByText("Saved")).toBeInTheDocument();
  });

  it("offers an empty editor for a symbol with no note", async () => {
    const client = fullClient(noteView({ body: "", exists: false, revision: null }));
    render(<NotesTab symbolKey={KEY} api={client} idleMs={IDLE} recovery={recovery} />);
    await settle();

    expect(editor()).toHaveValue("");
    expect(screen.getByText("No note yet")).toBeInTheDocument();
  });

  it("persists the exact Markdown characters, fences included", async () => {
    const client = fullClient(noteView({ body: "" }));
    render(<NotesTab symbolKey={KEY} api={client} idleMs={IDLE} recovery={recovery} />);
    await settle();

    fireEvent.change(editor(), { target: { value: MARKDOWN } });
    await idle();

    expect(client.saveNote).toHaveBeenCalledTimes(1);
    const sent = client.saveNote.mock.calls[0]?.[0] as { body: string };
    expect(sent.body).toBe(MARKDOWN);
    // Character for character, in both directions: no rich-text model in between.
    expect(editor().value).toBe(MARKDOWN);
    expect(sent.body).toContain("```rust");
    expect(sent.body).toContain("- one\n- two");
    expect(sent.body).toContain("[link](https://example.test/a%20path)");
  });

  it("saves what is in the editor when the tab goes away", async () => {
    const client = fullClient(noteView({ body: "Base.", revision: "r1" }));
    const view = render(
      <NotesTab symbolKey={KEY} api={client} idleMs={IDLE} recovery={recovery} />,
    );
    await settle();

    fireEvent.change(editor(), { target: { value: "Base. Typed then closed." } });
    view.unmount();
    await settle();

    expect(client.saveNote).toHaveBeenCalledWith({
      symbol_key: KEY,
      base_revision: "r1",
      body: "Base. Typed then closed.",
    });
  });
});

describe("a note is not a decision", () => {
  it("touches no decision, no readiness, and no decision endpoint", async () => {
    const client = fullClient(noteView({ body: "Base." }));

    const item: ReviewItemView = {
      id: "item-1",
      digest: "d1",
      operation: "changed",
      symbol_key: KEY,
      decision: "pending",
      approvable: true,
      completeness: { state: "complete" },
      changes: [],
      feedback: null,
      carried_feedback: [],
      note_path: ".symbol-gate/notes/demo.md",
    };
    const readiness: Readiness = {
      ready: false,
      pending: ["item-1"],
      feedback_requested: [],
      incomplete: [],
      blocking_reason: "One item is still pending.",
    };
    const before = JSON.stringify({ item, readiness });

    render(<NotesTab symbolKey={KEY} api={client} idleMs={IDLE} recovery={recovery} />);
    await settle();
    fireEvent.change(editor(), { target: { value: "Base. A note about this symbol." } });
    await idle();

    expect(client.saveNote).toHaveBeenCalledTimes(1);
    expect(JSON.stringify({ item, readiness })).toBe(before);
    expect(client.approveItem).not.toHaveBeenCalled();
    expect(client.unapproveItem).not.toHaveBeenCalled();
    expect(client.requestFeedback).not.toHaveBeenCalled();
    expect(client.clearFeedback).not.toHaveBeenCalled();
    expect(client.sign).not.toHaveBeenCalled();
  });
});

describe("conflict", () => {
  async function conflicted() {
    const client = fullClient(noteView({ body: "Shared start.\n", revision: "r1" }));
    const view = render(
      <NotesTab symbolKey={KEY} api={client} idleMs={IDLE} recovery={recovery} />,
    );
    await settle();

    client.saveNote.mockRejectedValueOnce(
      new StaleWriteError("note_stale", "the note changed on disk"),
    );
    client.getNote.mockResolvedValueOnce(
      noteView({ body: "Shared start.\nAgent added this.\n", revision: "r9" }),
    );

    fireEvent.change(editor(), { target: { value: "Shared start.\nReviewer added this.\n" } });
    await idle();

    return { client, view };
  }

  it("says what happened in words, not a status code, and keeps the text", async () => {
    await conflicted();

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(/changed outside the browser/i);
    expect(alert).not.toHaveTextContent(/409/);
    expect(alert).not.toHaveTextContent(/note_stale/);
    expect(editor()).toHaveValue("Shared start.\nReviewer added this.\n");
    expect(screen.getByRole("button", { name: /load the version on disk/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /keep my text/i })).toBeInTheDocument();
  });

  it("shows the version on disk without merging it into the editor", async () => {
    await conflicted();

    expect(screen.getByText(/Agent added this\./)).toBeInTheDocument();
    expect(editor().value).not.toContain("Agent added this.");
  });

  it("stops autosaving until the reviewer chooses", async () => {
    const { client } = await conflicted();
    expect(client.saveNote).toHaveBeenCalledTimes(1);

    fireEvent.change(editor(), { target: { value: "Shared start.\nStill mine.\n" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(IDLE * 20);
    });

    expect(client.saveNote).toHaveBeenCalledTimes(1);
  });

  it("replaces the editor only when reload is chosen, and can be undone", async () => {
    await conflicted();
    expect(editor()).toHaveValue("Shared start.\nReviewer added this.\n");

    fireEvent.click(screen.getByRole("button", { name: /load the version on disk/i }));
    expect(editor()).toHaveValue("Shared start.\nAgent added this.\n");

    fireEvent.click(screen.getByRole("button", { name: /put my version back/i }));
    expect(editor()).toHaveValue("Shared start.\nReviewer added this.\n");
  });

  it("keeps the reviewer's text on keep-mine and merges nothing", async () => {
    await conflicted();

    fireEvent.click(screen.getByRole("button", { name: /keep my text/i }));

    expect(editor()).toHaveValue("Shared start.\nReviewer added this.\n");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    // The disk version stays available to merge against.
    expect(screen.getByText(/version on disk, to merge against/i)).toBeInTheDocument();
  });
});

describe("accessibility", () => {
  // axe schedules its own work on real timers; the fake clock the rest of this
  // file needs would hang it.
  const auditWithRealTimers = async (container: Element) => {
    vi.useRealTimers();
    const results = await axe(container);
    vi.useFakeTimers();
    return results;
  };

  it("has no violations while editing", async () => {
    const client = fullClient(noteView({ body: "# Note\n" }));
    const { container } = render(
      <NotesTab symbolKey={KEY} symbolName="Widget" api={client} idleMs={IDLE} recovery={recovery} />,
    );
    await settle();

    expect(await auditWithRealTimers(container)).toHaveNoViolations();
  });

  it("has no violations while a conflict is unresolved", async () => {
    const client = fullClient(noteView({ body: "Shared start.\n", revision: "r1" }));
    const { container } = render(
      <NotesTab symbolKey={KEY} symbolName="Widget" api={client} idleMs={IDLE} recovery={recovery} />,
    );
    await settle();

    client.saveNote.mockRejectedValueOnce(
      new StaleWriteError("note_stale", "the note changed on disk"),
    );
    client.getNote.mockResolvedValueOnce(noteView({ body: "Agent text.\n", revision: "r9" }));
    fireEvent.change(editor(), { target: { value: "Reviewer text.\n" } });
    await idle();

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(await auditWithRealTimers(container)).toHaveNoViolations();
  });
});
