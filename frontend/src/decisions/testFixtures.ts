/**
 * Test support for `src/decisions/**`. Not imported by any component.
 *
 * The fixtures under `frontend/fixtures/` are the real generated sessions that
 * `crates/symbol-gate-web` serves in its own tests, symlinked into the frontend
 * by W-FIXTURES. They are read here rather than imported so that `tsc` does not
 * have to infer a literal type for 70 KB of JSON on every typecheck.
 *
 * The fake API in this file is deliberately dumb: it records exactly what it was
 * asked to do and changes exactly the one item it was told to change. That is
 * what makes it useful as a witness in the no-inherited-approval test — a
 * cleverer fake could hide the very bug the test is looking for.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { vi } from "vitest";

import { StaleWriteError } from "@/api/errors";
import type {
  ItemMutation,
  MutationResult,
  Preset,
  ReviewItemView,
  SessionResponse,
  SessionView,
} from "@/api/types";

/** Fixture files available under `frontend/fixtures/`. */
export type FixtureName =
  | "rust-nip29"
  | "rust-baseline"
  | "typescript-app"
  | "edge-cases"
  | "ready-to-sign";

/**
 * Load one generated session fixture.
 *
 * Throws rather than returning a partial session if the file is not a `ready`
 * response: a test that silently ran against a blocked screen would pass for
 * the wrong reason.
 */
export function loadSessionFixture(name: FixtureName): SessionView {
  // Built with `path.join` rather than `new URL(…, import.meta.url)`: Vite
  // statically rewrites the latter into asset imports, and an interpolated
  // filename makes it glob the whole fixture directory and then refuse the ones
  // that live outside the project root.
  const here = dirname(fileURLToPath(import.meta.url));
  const path = join(here, "..", "..", "fixtures", `${name}.json`);
  const parsed = JSON.parse(readFileSync(path, "utf8")) as SessionResponse;
  if (parsed.state !== "ready") {
    throw new Error(`fixture ${name} is a "${parsed.state}" response, not a session`);
  }
  return parsed.session;
}

/** Index a session's items by id. */
export function itemsById(session: SessionView): ReadonlyMap<string, ReviewItemView> {
  return new Map(session.items.map((item) => [item.id, item]));
}

/** The row index of the node whose canonical key is `key`. */
export function indexOfKey(session: SessionView, key: string): number {
  const index = session.nodes.findIndex((node) => node.key === key);
  if (index === -1) throw new Error(`fixture has no node ${key}`);
  return index;
}

/** The item deciding the row at `key`. Throws if that row is unchanged context. */
export function itemAtKey(session: SessionView, key: string): ReviewItemView {
  const node = session.nodes[indexOfKey(session, key)];
  if (node === undefined || node.item_id === null) {
    throw new Error(`fixture node ${key} is not a review item`);
  }
  const item = session.items.find((candidate) => candidate.id === node.item_id);
  if (item === undefined) throw new Error(`fixture has no item for ${key}`);
  return item;
}

// ---------------------------------------------------------------------------
// Relationships, for the no-inherited-approval test
// ---------------------------------------------------------------------------

/** The kinds of neighbour that must never inherit a decision. */
export type RelationKind = "parent" | "child" | "sibling" | "label peer" | "type reference";

/**
 * Every neighbour of `key` of one kind, as canonical keys.
 *
 * Computed from the fixture rather than hard-coded so the test states the
 * relationship it cares about and lets the data supply the members.
 */
export function relatedKeys(session: SessionView, key: string, kind: RelationKind): string[] {
  const subject = session.nodes[indexOfKey(session, key)];
  if (subject === undefined) return [];

  switch (kind) {
    case "parent":
      return subject.parent_key === null ? [] : [subject.parent_key];
    case "child":
      return session.nodes.filter((n) => n.parent_key === subject.key).map((n) => n.key);
    case "sibling":
      return session.nodes
        .filter((n) => n.parent_key === subject.parent_key && n.key !== subject.key)
        .map((n) => n.key);
    case "label peer":
      if (subject.labels.length === 0) return [];
      return session.nodes
        .filter(
          (n) => n.key !== subject.key && n.labels.some((l) => subject.labels.includes(l)),
        )
        .map((n) => n.key);
    case "type reference":
      return subject.type_references
        .filter((ref) => ref.target.kind === "resolved")
        .map((ref) => (ref.target as { symbol_key: string }).symbol_key);
  }
}

// ---------------------------------------------------------------------------
// The fake API
// ---------------------------------------------------------------------------

/** One recorded request, exactly as the component sent it. */
export interface RecordedCall {
  endpoint: "approve" | "unapprove" | "feedback" | "clear_feedback";
  body: ItemMutation & { message?: string };
}

/** A scripted rejection for the next call to one endpoint. */
export type ScriptedFailure = { endpoint: RecordedCall["endpoint"]; error: unknown };

/** The fake, plus the levers a test needs. */
export interface FakeDecisionsApi {
  approveItem: (target: ItemMutation) => Promise<MutationResult>;
  unapproveItem: (target: ItemMutation) => Promise<MutationResult>;
  requestFeedback: (target: ItemMutation, message: string) => Promise<MutationResult>;
  clearFeedback: (target: ItemMutation) => Promise<MutationResult>;
  getPresets: () => Promise<Preset[]>;
  savePresets: (presets: Preset[]) => Promise<Preset[]>;
  /** Every request, in order. */
  calls: RecordedCall[];
  /** The item set as this fake now holds it. */
  items: () => ReviewItemView[];
  /** Reject the next call to one endpoint with `error`. */
  failNext: (failure: ScriptedFailure) => void;
  /** Hold every reply until `release()` is called. */
  hold: () => void;
  release: () => void;
  /** Presets as this fake now holds them. */
  presets: () => Preset[];
}

/** Options for {@link createFakeDecisionsApi}. */
export interface FakeApiOptions {
  /** The preset list `GET /presets` answers with. */
  presets?: Preset[];
}

/**
 * A fake that mutates exactly one item per call and nothing else.
 *
 * It refuses a mismatched digest or revision the same way the server does,
 * because a test that could pass while sending a stale guard would not be
 * testing the guard.
 */
export function createFakeDecisionsApi(
  session: SessionView,
  options: FakeApiOptions = {},
): FakeDecisionsApi {
  let revision = session.revision;
  const state = new Map<string, ReviewItemView>(
    session.items.map((item) => [item.id, structuredClone(item)]),
  );
  const calls: RecordedCall[] = [];
  let presetState: Preset[] = structuredClone(options.presets ?? []);

  const failures: ScriptedFailure[] = [];
  let gate: Promise<void> | null = null;
  let openGate: (() => void) | null = null;

  async function settle(endpoint: RecordedCall["endpoint"]): Promise<void> {
    if (gate !== null) await gate;
    const index = failures.findIndex((failure) => failure.endpoint === endpoint);
    if (index !== -1) {
      const [failure] = failures.splice(index, 1);
      throw failure?.error;
    }
  }

  function apply(
    endpoint: RecordedCall["endpoint"],
    target: ItemMutation,
    mutate: (item: ReviewItemView) => ReviewItemView,
    message?: string,
  ): Promise<MutationResult> {
    calls.push({
      endpoint,
      body: message === undefined ? { ...target } : { ...target, message },
    });

    return settle(endpoint).then(() => {
      const current = state.get(target.item_id);
      if (current === undefined) {
        throw new StaleWriteError("session_stale", "That item is no longer in this session.");
      }
      if (current.digest !== target.item_digest || revision !== target.session_revision) {
        throw new StaleWriteError("session_stale", "The review session has moved on.");
      }

      const next = mutate(structuredClone(current));
      // Exactly one entry of the map is replaced. Nothing walks the tree.
      state.set(next.id, next);
      revision += 1;
      return {
        schema_version: 1,
        api_version: 1,
        revision,
        item: structuredClone(next),
        session_replaced: false,
      } satisfies MutationResult;
    });
  }

  return {
    calls,
    approveItem: vi.fn((target: ItemMutation) =>
      apply("approve", target, (item) => ({ ...item, decision: "approved" })),
    ),
    unapproveItem: vi.fn((target: ItemMutation) =>
      apply("unapprove", target, (item) => ({ ...item, decision: "pending" })),
    ),
    requestFeedback: vi.fn((target: ItemMutation, message: string) =>
      apply(
        "feedback",
        target,
        (item) => ({ ...item, decision: "feedback_requested", feedback: { message } }),
        message,
      ),
    ),
    clearFeedback: vi.fn((target: ItemMutation) =>
      // The core returns the item to pending. It never approves it, and this
      // fake has no branch that could.
      apply("clear_feedback", target, (item) => ({
        ...item,
        decision: "pending",
        feedback: null,
      })),
    ),
    getPresets: vi.fn(() => Promise.resolve(structuredClone(presetState))),
    savePresets: vi.fn((next: Preset[]) => {
      presetState = structuredClone(next);
      return Promise.resolve(structuredClone(presetState));
    }),
    items: () => [...state.values()].map((item) => structuredClone(item)),
    presets: () => structuredClone(presetState),
    failNext: (failure) => {
      failures.push(failure);
    },
    hold: () => {
      gate = new Promise<void>((resolve) => {
        openGate = resolve;
      });
    },
    release: () => {
      openGate?.();
      gate = null;
      openGate = null;
    },
  };
}

/** Every item keyed by id, for a byte-for-byte comparison across a mutation. */
export function itemSnapshot(items: readonly ReviewItemView[]): Map<string, string> {
  return new Map(items.map((item) => [item.id, JSON.stringify(item)]));
}
