/**
 * Presentation preferences, and nothing else.
 *
 * ## What may live here
 *
 * Exactly four things, and the allow-list below is the enforcement:
 *
 * - `splitWidthPercent` — the desktop panel divider position;
 * - `collapsedKeys` — which tree branches the reviewer collapsed;
 * - `inspectorTab` — the inspector tab that was open last;
 * - `kindFilters` — the tree's kind filter, one entry per repository id.
 *
 * ## What may never live here
 *
 * Decisions, feedback text, item digests, session revisions, readiness, signing
 * state, note bodies, and the session token. This is not a style rule.
 *
 * - The core is the sole authority on review state. A decision cached in
 *   `localStorage` outlives the session it belonged to, survives a rescan that
 *   changed the item's digest, and will happily be rendered against a symbol
 *   that no longer has that decision — which is the exact failure the digest and
 *   revision protocol exists to prevent.
 * - `localStorage` is readable by anything running on this origin and persists
 *   after the review process exits, while the session token is defined to die
 *   with the process. Persisting it would turn a process-scoped credential into
 *   a durable one.
 * - Note bodies are owned by files on disk that external agents also edit.
 *
 * Every read and write is wrapped: a private window, a browser with site data
 * blocked, or a full quota all throw on plain property access, and losing a
 * remembered panel width must never take the review app down.
 */

import { useCallback, useSyncExternalStore } from "react";

/** The single `localStorage` key. One JSON blob, one read, one write. */
const STORAGE_KEY = "symbol-gate.preferences";

/** Everything the application is permitted to remember between sessions. */
export interface Preferences {
  /** Width of the tree pane as a percentage of the split. */
  splitWidthPercent: number;
  /** Canonical keys of branches the reviewer collapsed. */
  collapsedKeys: string[];
  /** Value of the inspector tab that was open last. */
  inspectorTab: string;
  /**
   * The tree's kind filter, keyed by `session.repository.id`.
   *
   * Each entry is the kinds *hidden* from that repository's tree, not the
   * kinds shown — see `tree/rowVisibility.ts`'s `hiddenKindsFor` /
   * `filterFromHiddenKinds` for why. A repository with no entry, or an empty
   * array, has no filter applied.
   */
  kindFilters: Record<string, string[]>;
}

/** The allow-list, at runtime. Anything not named here is rejected. */
export const PREFERENCE_KEYS = [
  "splitWidthPercent",
  "collapsedKeys",
  "inspectorTab",
  "kindFilters",
] as const;

/** A key that may be stored. */
export type PreferenceKey = (typeof PREFERENCE_KEYS)[number];

/** What a fresh browser profile sees. */
export const DEFAULT_PREFERENCES: Readonly<Preferences> = Object.freeze({
  splitWidthPercent: 62,
  collapsedKeys: [],
  inspectorTab: "review",
  kindFilters: {},
});

/**
 * Whether a key is allowed in persistent storage.
 *
 * The type system already prevents this in normal code; this catches the
 * `as never` / dynamic-key case, which is how a forbidden value actually gets
 * written in practice.
 */
export function isAllowedPreferenceKey(key: string): key is PreferenceKey {
  return (PREFERENCE_KEYS as readonly string[]).includes(key);
}

/**
 * Reject a forbidden key loudly in development, quietly in production.
 *
 * Throwing in a production review session over a preference would be a worse
 * outcome than not remembering it, but a developer writing the offending line
 * should hear about it immediately.
 */
function assertAllowedPreferenceKey(key: string): key is PreferenceKey {
  if (isAllowedPreferenceKey(key)) return true;
  const message = `Refusing to persist "${key}": frontend/src/state/preferences.ts stores presentation preferences only. Decisions, feedback, signing state, and the session token are authoritative or secret and must never reach localStorage.`;
  if (import.meta.env.DEV) {
    throw new Error(message);
  }
  console.error(message);
  return false;
}

let cached: Preferences | null = null;
const listeners = new Set<() => void>();

/** The complete stored preference set, with defaults filled in. */
export function readPreferences(): Preferences {
  if (cached !== null) return cached;
  cached = { ...DEFAULT_PREFERENCES, ...loadFromStorage() };
  return cached;
}

/** One preference value. */
export function readPreference<K extends PreferenceKey>(key: K): Preferences[K] {
  return readPreferences()[key];
}

/**
 * Persist one preference.
 *
 * A storage failure is swallowed on purpose: the in-memory value still updates,
 * so the current session behaves correctly and only the memory across restarts
 * is lost.
 */
export function writePreference<K extends PreferenceKey>(key: K, value: Preferences[K]): void {
  if (!assertAllowedPreferenceKey(key)) return;

  const next: Preferences = { ...readPreferences(), [key]: value };
  cached = next;
  saveToStorage(next);
  for (const listener of listeners) listener();
}

/** Forget everything. Used by tests and by a reset control, if one ever exists. */
export function clearPreferences(): void {
  cached = { ...DEFAULT_PREFERENCES };
  try {
    window.localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Nothing to do: there was no durable state to clear.
  }
  for (const listener of listeners) listener();
}

function loadFromStorage(): Partial<Preferences> {
  let raw: string | null;
  try {
    raw = window.localStorage.getItem(STORAGE_KEY);
  } catch {
    // A private window, or site data blocked. Defaults are a correct answer.
    return {};
  }
  if (raw === null) return {};

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return {};
  }
  if (typeof parsed !== "object" || parsed === null) return {};

  // Read only the allow-listed keys. Anything else another build, another tool,
  // or a previous version of this file left behind is discarded rather than
  // carried forward.
  const out: Partial<Preferences> = {};
  const record = parsed as Record<string, unknown>;

  const width = record["splitWidthPercent"];
  if (typeof width === "number" && Number.isFinite(width) && width > 0 && width < 100) {
    out.splitWidthPercent = width;
  }

  const collapsed = record["collapsedKeys"];
  if (Array.isArray(collapsed)) {
    out.collapsedKeys = collapsed.filter((entry): entry is string => typeof entry === "string");
  }

  const tab = record["inspectorTab"];
  if (typeof tab === "string") {
    out.inspectorTab = tab;
  }

  const kindFilters = record["kindFilters"];
  if (typeof kindFilters === "object" && kindFilters !== null && !Array.isArray(kindFilters)) {
    const byRepository: Record<string, string[]> = {};
    for (const [repositoryId, hidden] of Object.entries(kindFilters as Record<string, unknown>)) {
      if (!Array.isArray(hidden)) continue;
      byRepository[repositoryId] = hidden.filter(
        (entry): entry is string => typeof entry === "string",
      );
    }
    out.kindFilters = byRepository;
  }

  return out;
}

function saveToStorage(value: Preferences): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(value));
  } catch {
    // Quota exceeded, private window, or storage disabled. The preference is
    // simply not remembered across restarts.
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Read and write one preference from a component.
 *
 * Returns the current value and a stable setter, in the shape of `useState`.
 */
export function usePreference<K extends PreferenceKey>(
  key: K,
): [Preferences[K], (value: Preferences[K]) => void] {
  const value = useSyncExternalStore(
    subscribe,
    () => readPreferences()[key],
    () => DEFAULT_PREFERENCES[key],
  );
  const set = useCallback(
    (next: Preferences[K]) => {
      writePreference(key, next);
    },
    [key],
  );
  return [value, set];
}

/**
 * Drop the in-memory copy so the next read re-parses `localStorage`.
 *
 * For tests only. It cannot introduce a value; it can only forget one.
 */
export function resetPreferenceCacheForTests(): void {
  cached = null;
  for (const listener of listeners) listener();
}
