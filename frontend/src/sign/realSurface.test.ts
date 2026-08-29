/**
 * The parser against a real whole-surface payload, not a hand-written one.
 *
 * `fixtures/fava-unsigned.json` was produced by
 * `.github/scripts/symbol-gate-surface-payload.sh` against fava: 1,341
 * declarations, 233 KB. A payload this size is the case the file path exists
 * for, and the case a fixture written by hand would never represent — the
 * declarations carry newlines, doc comments, generics and non-ASCII, and every
 * one of them is text a reviewer's key will sign byte for byte.
 */

import { describe, expect, it } from "vitest";

import payload from "../../fixtures/fava-unsigned.json";
import { readPayloadJson } from "./payload";

describe("a real whole-surface payload", () => {
  const result = readPayloadJson(JSON.stringify(payload), "fava-unsigned.json");

  it("is readable", () => {
    expect(result.kind).toBe("payload");
  });

  it("carries every declaration it counts", () => {
    if (result.kind !== "payload") throw new Error("unreadable");
    expect(result.payload.total).toBe(1341);
    expect(result.payload.declarations).toHaveLength(result.payload.total);
  });

  it("keeps each declaration's exact text, newlines included", () => {
    if (result.kind !== "payload") throw new Error("unreadable");
    const multiline = result.payload.declarations.filter((entry) =>
      entry.declaration.includes("\n"),
    );
    // Structs, enums and traits render with their bodies, so a payload with no
    // multi-line declaration would mean the renderer had been flattened.
    expect(multiline.length).toBeGreaterThan(0);
    for (const entry of result.payload.declarations) {
      expect(entry.declaration.trim()).not.toBe("");
      expect(entry.symbol.trim()).not.toBe("");
    }
  });

  it("names every symbol exactly once", () => {
    if (result.kind !== "payload") throw new Error("unreadable");
    const symbols = result.payload.declarations.map((entry) => entry.symbol);
    // A repeated symbol path would mean two declarations share one identity,
    // and signing either would approve the other.
    expect(new Set(symbols).size).toBe(symbols.length);
  });
});
