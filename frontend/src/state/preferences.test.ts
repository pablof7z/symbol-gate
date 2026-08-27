import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  DEFAULT_PREFERENCES,
  PREFERENCE_KEYS,
  clearPreferences,
  isAllowedPreferenceKey,
  readPreference,
  readPreferences,
  resetPreferenceCacheForTests,
  writePreference,
} from "./preferences";

const STORAGE_KEY = "symbol-gate.preferences";

beforeEach(() => {
  window.localStorage.clear();
  resetPreferenceCacheForTests();
});

afterEach(() => {
  vi.unstubAllGlobals();
  window.localStorage.clear();
  resetPreferenceCacheForTests();
});

describe("round trip", () => {
  it("returns defaults on a fresh profile", () => {
    expect(readPreferences()).toEqual(DEFAULT_PREFERENCES);
  });

  it("persists and reloads each allowed preference", () => {
    writePreference("splitWidthPercent", 48);
    writePreference("collapsedKeys", ["rust::pkg:a", "rust::pkg:a::Mod"]);
    writePreference("inspectorTab", "notes");
    writePreference("kindFilters", { "sg-abc123": ["parameter", "enum_variant"] });

    resetPreferenceCacheForTests();

    expect(readPreference("splitWidthPercent")).toBe(48);
    expect(readPreference("collapsedKeys")).toEqual(["rust::pkg:a", "rust::pkg:a::Mod"]);
    expect(readPreference("inspectorTab")).toBe("notes");
    expect(readPreference("kindFilters")).toEqual({
      "sg-abc123": ["parameter", "enum_variant"],
    });
  });

  it("clears everything", () => {
    writePreference("inspectorTab", "notes");
    clearPreferences();

    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    expect(readPreferences()).toEqual(DEFAULT_PREFERENCES);
  });
});

describe("forbidden keys", () => {
  it("allows exactly the four presentation keys", () => {
    expect([...PREFERENCE_KEYS]).toEqual([
      "splitWidthPercent",
      "collapsedKeys",
      "inspectorTab",
      "kindFilters",
    ]);
  });

  it("rejects authoritative and secret keys", () => {
    const forbidden = [
      "decisions",
      "approvals",
      "feedback",
      "signingState",
      "token",
      "sessionToken",
      "revision",
      "noteBody",
    ];

    for (const key of forbidden) {
      expect(isAllowedPreferenceKey(key)).toBe(false);
      // The type system stops this in ordinary code; the runtime guard exists
      // for the dynamic-key case, which is how it actually happens.
      expect(() =>
        writePreference(key as unknown as "inspectorTab", "x" as never),
      ).toThrow(/preferences\.ts/);
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    }
  });

  it("never writes a forbidden key even when one is already in storage", () => {
    window.localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        inspectorTab: "notes",
        decisions: { "item-1": "approved" },
        token: "Tzt7k9QpX2mA",
      }),
    );
    resetPreferenceCacheForTests();

    const loaded = readPreferences();
    expect(Object.keys(loaded).sort()).toEqual([
      "collapsedKeys",
      "inspectorTab",
      "kindFilters",
      "splitWidthPercent",
    ]);
    expect(JSON.stringify(loaded)).not.toContain("Tzt7k9QpX2mA");
    expect(JSON.stringify(loaded)).not.toContain("approved");

    // A subsequent write discards the smuggled keys rather than carrying them.
    writePreference("splitWidthPercent", 55);
    const persisted = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "{}") as
      Record<string, unknown>;
    expect(Object.keys(persisted).sort()).toEqual([
      "collapsedKeys",
      "inspectorTab",
      "kindFilters",
      "splitWidthPercent",
    ]);
  });
});

describe("hostile storage", () => {
  function stubThrowingStorage(): void {
    vi.stubGlobal("localStorage", {
      get length(): number {
        throw new Error("The operation is insecure.");
      },
      getItem: () => {
        throw new Error("The operation is insecure.");
      },
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
      removeItem: () => {
        throw new Error("The operation is insecure.");
      },
      key: () => {
        throw new Error("The operation is insecure.");
      },
      clear: () => {
        throw new Error("The operation is insecure.");
      },
    });
  }

  it("falls back to defaults when reading throws", () => {
    stubThrowingStorage();
    resetPreferenceCacheForTests();

    expect(() => readPreferences()).not.toThrow();
    expect(readPreferences()).toEqual(DEFAULT_PREFERENCES);
  });

  it("keeps working in memory when writing throws", () => {
    stubThrowingStorage();
    resetPreferenceCacheForTests();

    expect(() => {
      writePreference("splitWidthPercent", 30);
    }).not.toThrow();
    // The current sitting still behaves correctly; only the memory across
    // restarts is lost.
    expect(readPreference("splitWidthPercent")).toBe(30);
  });

  it("survives clearing when removal throws", () => {
    stubThrowingStorage();
    resetPreferenceCacheForTests();

    expect(() => {
      clearPreferences();
    }).not.toThrow();
    expect(readPreferences()).toEqual(DEFAULT_PREFERENCES);
  });
});

describe("corrupt storage", () => {
  it("ignores unparseable JSON", () => {
    window.localStorage.setItem(STORAGE_KEY, "{{{ not json");
    resetPreferenceCacheForTests();

    expect(readPreferences()).toEqual(DEFAULT_PREFERENCES);
  });

  it("ignores values of the wrong type", () => {
    window.localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        splitWidthPercent: "wide",
        collapsedKeys: [1, "rust::pkg:a", null],
        inspectorTab: 7,
      }),
    );
    resetPreferenceCacheForTests();

    const loaded = readPreferences();
    expect(loaded.splitWidthPercent).toBe(DEFAULT_PREFERENCES.splitWidthPercent);
    expect(loaded.collapsedKeys).toEqual(["rust::pkg:a"]);
    expect(loaded.inspectorTab).toBe(DEFAULT_PREFERENCES.inspectorTab);
  });

  it("ignores an out-of-range split width", () => {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ splitWidthPercent: 480 }));
    resetPreferenceCacheForTests();

    expect(readPreference("splitWidthPercent")).toBe(DEFAULT_PREFERENCES.splitWidthPercent);
  });

  it("ignores a kindFilters value that is not a repository-keyed object", () => {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ kindFilters: ["not", "a", "map"] }));
    resetPreferenceCacheForTests();

    expect(readPreference("kindFilters")).toEqual(DEFAULT_PREFERENCES.kindFilters);
  });

  it("drops a repository entry whose value is not an array, and non-string entries within one that is", () => {
    window.localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        kindFilters: {
          "sg-good": ["parameter", 7, null, "enum_variant"],
          "sg-bad": "struct",
        },
      }),
    );
    resetPreferenceCacheForTests();

    expect(readPreference("kindFilters")).toEqual({
      "sg-good": ["parameter", "enum_variant"],
    });
  });
});
