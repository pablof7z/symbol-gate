import { describe, expect, it } from "vitest";

import type { TypeReference } from "./deps";
import {
  ABSENT_VALUE_TEXT,
  CANONICAL_FIELD_LABELS,
  buildTypeResolver,
  fieldLabel,
  firstResolver,
  isKnownField,
  kindLabel,
  resolveNothing,
  toFactSpans,
  tokenizeFactValue,
  visibilityLabel,
} from "./factFormat";

const resolved = (text: string, key: string): TypeReference => ({
  role: "declared_type",
  text,
  target: { kind: "resolved", symbol_key: key },
});

describe("fieldLabel", () => {
  it("gives the design's short labels for the dotted shape fields", () => {
    expect(fieldLabel("shape.declared_type")).toBe("parameter type");
    expect(fieldLabel("shape.return_type")).toBe("return type");
    expect(fieldLabel("shape.payload")).toBe("payload");
    expect(fieldLabel("parent_key")).toBe("parent");
    expect(fieldLabel("visibility")).toBe("visibility");
    expect(fieldLabel("summary")).toBe("summary");
  });

  it("renders an unknown field as itself rather than dropping it", () => {
    expect(isKnownField("shape.never_heard_of_it")).toBe(false);
    expect(fieldLabel("shape.never_heard_of_it")).toBe("shape.never_heard_of_it");
    expect(fieldLabel("")).toBe("");
  });

  it("never maps a field to an empty label", () => {
    for (const label of Object.values(CANONICAL_FIELD_LABELS)) {
      expect(label.length).toBeGreaterThan(0);
    }
  });
});

describe("absent values", () => {
  it("reads as words, never as the literal null", () => {
    expect(ABSENT_VALUE_TEXT).not.toMatch(/null/i);
    expect(ABSENT_VALUE_TEXT.trim().length).toBeGreaterThan(0);
  });
});

describe("kindLabel / visibilityLabel", () => {
  it("spells a kind as prose", () => {
    expect(kindLabel("enum_variant")).toBe("enum variant");
    expect(kindLabel("type_alias")).toBe("type alias");
    expect(kindLabel("struct")).toBe("struct");
  });

  it("drops visibility the language never stated", () => {
    expect(visibilityLabel("unspecified")).toBeNull();
    expect(visibilityLabel("private")).toBe("private");
  });
});

describe("tokenizeFactValue", () => {
  it("separates identifiers from punctuation", () => {
    expect(tokenizeFactValue("Option<RelayUrl>")).toEqual([
      { kind: "identifier", text: "Option" },
      { kind: "text", text: "<" },
      { kind: "identifier", text: "RelayUrl" },
      { kind: "text", text: ">" },
    ]);
  });

  it("keeps a path as one identifier", () => {
    expect(tokenizeFactValue("crate::relay::RelayUrl")).toEqual([
      { kind: "identifier", text: "crate::relay::RelayUrl" },
    ]);
  });

  it("round-trips the original string", () => {
    const value = "Result<PublishReceipt, PublishError>";
    expect(
      tokenizeFactValue(value)
        .map((token) => token.text)
        .join(""),
    ).toBe(value);
  });
});

describe("buildTypeResolver", () => {
  it("indexes a single-identifier reference by its name", () => {
    const resolve = buildTypeResolver([resolved("RelayUrl", "pkg/struct:RelayUrl")]);
    expect(resolve("RelayUrl")).toBe("pkg/struct:RelayUrl");
    expect(resolve("Option")).toBeNull();
  });

  it("indexes a qualified reference by its last segment too", () => {
    const resolve = buildTypeResolver([
      resolved("crate::relay::RelayUrl", "pkg/struct:RelayUrl"),
    ]);
    expect(resolve("crate::relay::RelayUrl")).toBe("pkg/struct:RelayUrl");
    expect(resolve("RelayUrl")).toBe("pkg/struct:RelayUrl");
  });

  it("does not guess which part of a compound reference the key names", () => {
    const resolve = buildTypeResolver([resolved("Option<RelayUrl>", "pkg/enum:Option")]);
    expect(resolve("Option<RelayUrl>")).toBe("pkg/enum:Option");
    expect(resolve("RelayUrl")).toBeNull();
  });

  it("ignores external and unresolved targets", () => {
    const resolve = buildTypeResolver([
      { role: "declared_type", text: "Vec", target: { kind: "external", moniker: "std::vec::Vec" } },
      { role: "return_type", text: "Mystery", target: { kind: "unresolved" } },
    ]);
    expect(resolve("Vec")).toBeNull();
    expect(resolve("Mystery")).toBeNull();
  });
});

describe("toFactSpans", () => {
  const resolve = buildTypeResolver([resolved("RelayUrl", "pkg/struct:RelayUrl")]);

  it("links a value that resolves as a whole as one span", () => {
    expect(toFactSpans("RelayUrl", resolve)).toEqual([
      { kind: "link", text: "RelayUrl", symbolKey: "pkg/struct:RelayUrl" },
    ]);
  });

  it("links only the resolvable identifiers inside a compound value", () => {
    expect(toFactSpans("Option<RelayUrl>", resolve)).toEqual([
      { kind: "text", text: "Option" },
      { kind: "text", text: "<" },
      { kind: "link", text: "RelayUrl", symbolKey: "pkg/struct:RelayUrl" },
      { kind: "text", text: ">" },
    ]);
  });

  it("leaves non-type words alone", () => {
    expect(toFactSpans("private", resolve)).toEqual([{ kind: "text", text: "private" }]);
    expect(toFactSpans("old text", resolveNothing)).toEqual([
      { kind: "text", text: "old" },
      { kind: "text", text: " " },
      { kind: "text", text: "text" },
    ]);
  });
});

describe("firstResolver", () => {
  it("prefers the earlier resolver and falls through", () => {
    const local = buildTypeResolver([resolved("RelayUrl", "local")]);
    const wide = buildTypeResolver([
      resolved("RelayUrl", "wide"),
      resolved("EventId", "wide-event"),
    ]);
    const resolve = firstResolver(local, wide);
    expect(resolve("RelayUrl")).toBe("local");
    expect(resolve("EventId")).toBe("wide-event");
    expect(resolve("Nothing")).toBeNull();
  });
});
