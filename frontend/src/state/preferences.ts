/**
 * Presentation preferences, and nothing else.
 *
 * ## What may live here
 *
 * Exactly five things, and the allow-list below is the enforcement:
 *
 * - `splitWidthPercent` — the desktop panel divider position;
 * - `collapsedKeys` — which tree branches the reviewer collapsed;
 * - `kindFilters` — the tree's kind filter, one entry per repository id;
 * - `hideSignedByRepository` — whether signed rows are hidden, one entry per
 *   repository id;
 * - `theme` — light, dark, or the operating system's own preference.
 *
 * ## What may never live here
 *
 * The reviewer's selection, their questions, any declaration text, and any
 * signature. This is not a style rule.
 *
 * - **The selection is a basket, not a decision.** It exists for one signing
 *   round. Cached in `localStorage` it would outlive the session it belonged
 *   to, survive a rescan that changed the declarations under it, and hand the
 *   reviewer a tick they made against text that no longer exists.
 * - **A signature is evidence, and evidence belongs in the repository.** An
 *   event in browser storage is an approval nothing can verify and nothing can
 *   audit; the repository is where `symbol-gate verify` looks.
 * - Declaration text is the server's, refetched whole. A stale copy here would
 *   be a string the reviewer could sign that no symbol currently declares.
 *
 * Every read and write is wrapped: a private window, a browser with site data
 * blocked, or a full quota all throw on plain property access, and losing a
 * remembered panel width must never take the review app down.
 */

import { useCallback, useSyncExternalStore } from "react";

/** The single `localStorage` key. One JSON blob, one read, one write. */
const STORAGE_KEY = "symbol-gate.preferences";

/**
 * `"system"` follows `prefers-color-scheme` and needs no override class;
 * `"light"` / `"dark"` opt out of the system preference explicitly. See
 * `src/state/theme.ts` for how a value here becomes a class on `<html>`.
 */
export type Theme = "system" | "light" | "dark";

const THEMES: readonly Theme[] = ["system", "light", "dark"];

/** Everything the application is permitted to remember between sessions. */
export interface Preferences {
  /** Width of the tree pane as a percentage of the split. */
  splitWidthPercent: number;
  /** Canonical keys of branches the reviewer collapsed. */
  collapsedKeys: string[];
  /**
   * The tree's kind filter, keyed by `session.repository.id`.
   *
   * Each entry is the kinds *hidden* from that repository's tree, not the
   * kinds shown — see `tree/rowVisibility.ts`'s `hiddenKindsFor` /
   * `filterFromHiddenKinds` for why. A repository with no entry, or an empty
   * array, has no filter applied.
   */
  kindFilters: Record<string, string[]>;
  /**
   * Whether rows a stored signature already covers are hidden, keyed by
   * `session.repository.id` — see `kindFilters` above for why per-repository.
   * A repository with no entry shows signed rows, the same as `false`.
   */
  hideSignedByRepository: Record<string, boolean>;
  /** Light, dark, or the operating system's own preference. */
  theme: Theme;
}

/** The allow-list, at runtime. Anything not named here is rejected. */
export const PREFERENCE_KEYS = [
  "splitWidthPercent",
  "collapsedKeys",
  "kindFilters",
  "hideSignedByRepository",
  "theme",
] as const;

/** A key that may be stored. */
export type PreferenceKey = (typeof PREFERENCE_KEYS)[number];

/** What a fresh browser profile sees. */
export const DEFAULT_PREFERENCES: Readonly<Preferences> = Object.freeze({
  splitWidthPercent: 62,
  collapsedKeys: [],
  kindFilters: {},
  hideSignedByRepository: {},
  theme: "system",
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

  const hideSignedByRepository = record["hideSignedByRepository"];
  if (
    typeof hideSignedByRepository === "object" &&
    hideSignedByRepository !== null &&
    !Array.isArray(hideSignedByRepository)
  ) {
    const byRepository: Record<string, boolean> = {};
    for (const [repositoryId, hidden] of Object.entries(
      hideSignedByRepository as Record<string, unknown>,
    )) {
      if (typeof hidden !== "boolean") continue;
      byRepository[repositoryId] = hidden;
    }
    out.hideSignedByRepository = byRepository;
  }

  const theme = record["theme"];
  if (typeof theme === "string" && (THEMES as readonly string[]).includes(theme)) {
    out.theme = theme as Theme;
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
