/**
 * Canonical JSON, and the one golden that pins it to the Rust half.
 *
 * The approval statement is composed here and re-derived by the local process,
 * and the two are compared byte for byte. So the only test that really matters
 * is the last one: an exact copy of `GOLDEN_STATEMENT_JSON` from
 * `crates/symbol-gate-core/tests/canonical_golden.rs`, produced from the same
 * value. If the two files ever disagree, every signature this page makes is
 * refused, and this is where that gets caught.
 */

import { describe, expect, it } from "vitest";

import { canonicalJson } from "./canonical";

describe("canonicalJson", () => {
  it("sorts object members by UTF-16 code unit", () => {
    expect(canonicalJson({ b: 1, a: 2, "é": 3, Z: 4 })).toBe(
      ['{', '  "Z": 4,', '  "a": 2,', '  "b": 1,', '  "é": 3', '}'].join("\n"),
    );
  });

  it("writes nothing empty across two lines", () => {
    expect(canonicalJson({ a: [], b: {} })).toBe(['{', '  "a": [],', '  "b": {}', '}'].join("\n"));
  });

  it("indents by nesting depth alone, so the output is machine-independent", () => {
    expect(canonicalJson({ outer: [{ inner: [1, 2] }] })).toBe(
      [
        "{",
        '  "outer": [',
        "    {",
        '      "inner": [',
        "        1,",
        "        2",
        "      ]",
        "    }",
        "  ]",
        "}",
      ].join("\n"),
    );
  });

  it("escapes exactly as the canonical form requires", () => {
    expect(canonicalJson({ s: 'a"b\\c\nd\tef' })).toBe(
      '{\n  "s": "a\\"b\\\\c\\nd\\te\\u0001f"\n}',
    );
    // Non-ASCII stays literal; escaping it would be different bytes.
    expect(canonicalJson({ s: "café" })).toBe('{\n  "s": "café"\n}');
  });

  it("scalars have no nesting, so they are written bare", () => {
    expect(canonicalJson(1)).toBe("1");
    expect(canonicalJson("a")).toBe('"a"');
    expect(canonicalJson(null)).toBe("null");
    expect(canonicalJson(true)).toBe("true");
  });

  it("refuses a float, because a float has more than one correct spelling", () => {
    expect(() => canonicalJson({ a: 1.5 })).toThrow(/integers only/);
    expect(() => canonicalJson({ a: Number.NaN })).toThrow(/integers only/);
    expect(() => canonicalJson({ a: Number.POSITIVE_INFINITY })).toThrow(/integers only/);
  });

  /**
   * The cross-implementation golden.
   *
   * Byte-for-byte identical to `GOLDEN_STATEMENT_JSON` in
   * `crates/symbol-gate-core/tests/canonical_golden.rs`, over the same value.
   * A signature is made here and checked there; if these two strings ever
   * differ, nothing this page signs can be stored.
   */
  it("matches the Rust golden statement byte for byte", () => {
    const statement = {
      format_version: 1,
      repository_id: "sg-0123456789abcdef0123456789abcdef",
      approval_kind: "change",
      policy_sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      surface_sha256: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
      previous_surface_sha256:
        "1111111111111111111111111111111111111111111111111111111111111111",
      sequence: 7,
      signer_hint: "symbol-gate 0.1.0",
      approved: [
        {
          key: "rust::mod:core::struct:Widget",
          name: "Widget",
          kind: "struct",
          operation: "changed",
          shape: { form: "type_decl" },
          summary: "A widget.",
        },
      ],
    };

    expect(canonicalJson(statement)).toBe(
      `{
  "approval_kind": "change",
  "approved": [
    {
      "key": "rust::mod:core::struct:Widget",
      "kind": "struct",
      "name": "Widget",
      "operation": "changed",
      "shape": {
        "form": "type_decl"
      },
      "summary": "A widget."
    }
  ],
  "format_version": 1,
  "policy_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "previous_surface_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
  "repository_id": "sg-0123456789abcdef0123456789abcdef",
  "sequence": 7,
  "signer_hint": "symbol-gate 0.1.0",
  "surface_sha256": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
}`,
    );
  });
});
