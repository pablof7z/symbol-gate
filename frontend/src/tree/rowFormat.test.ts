import { describe, expect, it } from "vitest";

import { SHAPE_FORMS } from "@/api/types";
import { fixtureNodes, node as makeNode, reviewableNode, shape } from "@/testing/session";

import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  CONTEXT_BEARING_KINDS,
  conversationState,
  formatRow,
  kindLabel,
  rowAccessibleName,
  sanitizeShapeText,
  segmentizeType,
  shapeFormColorClass,
  shapeSlotText,
  shapeSlots,
  showsSummaryInRow,
} from "./rowFormat";
import type { TreeNode } from "./types";

const nodes = fixtureNodes(rustNip29);

function find(name: string, kind: TreeNode["kind"]): TreeNode {
  const found = nodes.filter((n) => n.name === name && n.kind === kind);
  if (found.length === 0) throw new Error(`fixture has no ${kind} named ${name}`);
  // The fixture deliberately carries duplicate short names; a test that means a
  // specific symbol must say which one.
  if (found.length > 1) throw new Error(`${kind} ${name} is ambiguous; use byKey`);
  return found[0]!;
}

function byKey(key: string): TreeNode {
  const found = nodes.find((n) => n.key === key);
  if (!found) throw new Error(`fixture has no node ${key}`);
  return found;
}

const PARAM_RELAY =
  "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay";

/** The row's rendered text, exactly as the DOM will read it. */
function rowText(node: TreeNode, selected = false): string {
  const content = formatRow(node, selected);
  return content.name + content.slots.map(shapeSlotText).join("");
}

describe("declaration shape", () => {
  it("renders a parameter as name: Type", () => {
    expect(rowText(byKey(PARAM_RELAY))).toBe("relay: RelayUrl");
  });

  it("renders a method as name -> ReturnType", () => {
    expect(rowText(find("publish", "method"))).toBe("publish -> PublishRequest");
  });

  it("renders a variant with its payload shape", () => {
    expect(rowText(find("Invited", "enum_variant"))).toBe("Invited(PublicKey, EventId)");
  });

  it("renders a field with its declared type", () => {
    expect(rowText(find("relays", "field"))).toBe("relays: Vec<RelayUrl>");
  });

  it("renders a type parameter with its bounds", () => {
    expect(rowText(find("T", "type_parameter"))).toBe("T: Sized");
  });

  it("renders a container with no shape at all", () => {
    expect(rowText(find("nmp-nip29", "package"))).toBe("nmp-nip29");
    expect(shapeSlots(find("cursor", "module"))).toEqual([]);
  });

  it("never renders a full declaration in a row", () => {
    // The row is a compact shape. The full declaration text — the thing a
    // signature covers — belongs to the inspector, where it is rendered
    // verbatim; a row that carried it would be showing copied source.
    for (const node of nodes) {
      const text = rowText(node);
      expect(text).not.toMatch(/\bpub\b|\bfn\b|\bimpl\b|\bstruct\b|\benum\b/);
      expect(text).not.toContain("\n");
      expect(text).not.toContain("{");
    }
  });

  it("collapses any shape text that arrived with a line break", () => {
    expect(sanitizeShapeText("Vec<\n  RelayUrl\n>")).toBe("Vec< RelayUrl >");
  });
});

describe("kind annotation", () => {
  it("is suppressed only where the shape leaves nothing to say", () => {
    // A payload can belong to an enum variant and nothing else.
    expect(kindLabel(find("Invited", "enum_variant"))).toBeNull();
  });

  it("survives a return arrow, which says less than it appears to", () => {
    // `publish -> PublishRequest` says the symbol is callable. It does not say
    // whether it is a method called on a value or a free function called
    // standalone, and that changes how a reviewer would invoke it.
    expect(kindLabel(find("publish", "method"))).toBe("method");
  });

  it("is present where the shape does not say it", () => {
    expect(kindLabel(find("nmp-nip29", "package"))).toBe("package");
    expect(kindLabel(byKey(PARAM_RELAY))).toBe("parameter");
    expect(kindLabel(find("T", "type_parameter"))).toBe("type parameter");
  });
});

describe("segmentizeType", () => {
  const resolved = (text: string, key: string) =>
    ({ role: "declared_type", text, target: { kind: "resolved", symbol_key: key } }) as const;

  it("links only resolved targets", () => {
    const segments = segmentizeType("Option<RelayUrl>", [resolved("RelayUrl", "k:relay")]);
    expect(segments).toEqual([
      { text: "Option<", symbolKey: null },
      { text: "RelayUrl", symbolKey: "k:relay" },
      { text: ">", symbolKey: null },
    ]);
  });

  it("leaves external and unresolved references as plain text", () => {
    expect(
      segmentizeType("TimestampMillis", [
        { role: "declared_type", text: "TimestampMillis", target: { kind: "unresolved" } },
      ]),
    ).toEqual([{ text: "TimestampMillis", symbolKey: null }]);

    expect(
      segmentizeType("serde::Serialize", [
        {
          role: "implements",
          text: "serde::Serialize",
          target: { kind: "external", moniker: "crates.io/serde@1.0::x" },
        },
      ]),
    ).toEqual([{ text: "serde::Serialize", symbolKey: null }]);
  });

  it("links every occurrence of a repeated type", () => {
    const segments = segmentizeType("(RelayUrl, RelayUrl)", [resolved("RelayUrl", "k")]);
    expect(segments.filter((s) => s.symbolKey === "k")).toHaveLength(2);
  });

  it("matches whole tokens only", () => {
    // `Read` must not light up the first four characters of `ReadSource`.
    expect(segmentizeType("ReadSource", [resolved("Read", "k")])).toEqual([
      { text: "ReadSource", symbolKey: null },
    ]);
  });

  it("prefers the longer reference when two overlap", () => {
    const segments = segmentizeType("Vec<RelayUrl>", [
      resolved("RelayUrl", "short"),
      resolved("Vec<RelayUrl>", "long"),
    ]);
    expect(segments).toEqual([{ text: "Vec<RelayUrl>", symbolKey: "long" }]);
  });

  it("treats reference text literally, not as a pattern", () => {
    const segments = segmentizeType("Foo(*)", [resolved("Foo(*)", "k")]);
    expect(segments).toEqual([{ text: "Foo(*)", symbolKey: "k" }]);
  });

  it("links non-ASCII type names", () => {
    const segments = segmentizeType("Option<Ünïcode>", [resolved("Ünïcode", "k")]);
    expect(segments.some((s) => s.symbolKey === "k")).toBe(true);
  });

  it("only considers references belonging to the slot's role", () => {
    // A return-type reference must not link text inside a declared type.
    const slots = shapeSlots(find("send", "method"));
    expect(slots[0]?.segments.some((s) => s.symbolKey !== null)).toBe(true);
  });
});

describe("summaries", () => {
  it("shows a summary in the row for every context-bearing kind", () => {
    for (const node of nodes) {
      if (!CONTEXT_BEARING_KINDS.has(node.kind)) continue;
      expect(showsSummaryInRow(node)).toBe(true);
      if (node.summary !== null) {
        expect(formatRow(node, false).summary).toBe(node.summary);
      }
    }
  });

  it("shows a member summary when the source supplies one", () => {
    const field = find("remaining", "field");
    expect(field.summary).not.toBeNull();
    expect(formatRow(field, false).summary).toBe(field.summary);
  });

  it("never invents a summary", () => {
    for (const node of nodes) {
      const summary = formatRow(node, false).summary;
      expect(summary === null || summary === node.summary).toBe(true);
    }
  });
});

describe("row state", () => {
  it("gives a context row no state at all", () => {
    // Nothing to sign, so nothing to select and nothing a stored event could
    // cover. Whatever the selection happens to hold.
    const context = makeNode("ctx", { kind: "module" });
    const content = formatRow(context, true);
    expect(content.reviewable).toBe(false);
    expect(content.selected).toBe(false);
    expect(content.signed).toBe(false);
  });

  it("marks a reviewable row the reviewer selected", () => {
    const row = reviewableNode("fn:publish");
    expect(formatRow(row, true).selected).toBe(true);
    expect(formatRow(row, false).selected).toBe(false);
  });

  it("reports a stored event as stored, and never as approved", () => {
    const content = formatRow(reviewableNode("fn:publish", { signed: true }), false);
    expect(content.signed).toBe(true);
    expect(rowAccessibleName(content)).toContain("signature stored");
    expect(rowAccessibleName(content)).not.toContain("approved");
  });

  it("does not report a stored event on a row with nothing to sign", () => {
    // `signed` cannot be true for a context row on the wire, but a row that is
    // not separately approvable must not paint one either way.
    const odd = makeNode("ctx", { signed: true });
    expect(formatRow(odd, false).signed).toBe(false);
  });
});

describe("the question channel", () => {
  it("is absent until the reviewer asks", () => {
    expect(conversationState(reviewableNode("fn:x"))).toBeNull();
  });

  it("waits on the agent once a question is recorded", () => {
    expect(conversationState(reviewableNode("fn:x", { question: "why?" }))).toBe("asked");
  });

  it("waits on the reviewer once an answer is written", () => {
    const answered = reviewableNode("fn:x", { question: "why?", note: "because." });
    expect(conversationState(answered)).toBe("answered");
  });

  it("says which way it is waiting, in words", () => {
    const asked = formatRow(reviewableNode("fn:x", { question: "why?" }), false);
    expect(rowAccessibleName(asked)).toContain("question asked");

    const answered = formatRow(reviewableNode("fn:x", { question: "why?", note: "y" }), false);
    expect(rowAccessibleName(answered)).toContain("answered");
  });
});

describe("shapeFormColorClass", () => {
  it("gives every ShapeForm bucket a class", () => {
    for (const form of SHAPE_FORMS) {
      expect(shapeFormColorClass(form).length).toBeGreaterThan(0);
    }
  });

  it("gives every bucket a distinct class, except unclassified", () => {
    const classified = SHAPE_FORMS.filter((form) => form !== "unclassified");
    const classes = classified.map(shapeFormColorClass);
    expect(new Set(classes).size).toBe(classified.length);
  });

  it("falls back to the plain name colour for unclassified, inventing no ninth hue", () => {
    expect(shapeFormColorClass("unclassified")).toBe("text-sg-name");
  });

  it("names every bucket class after its form, so it never collides with a state-role class", () => {
    for (const form of SHAPE_FORMS) {
      const cls = shapeFormColorClass(form);
      expect(cls).not.toBe("text-sg-selected");
      expect(cls).not.toBe("text-sg-signed");
      expect(cls).not.toBe("text-sg-asked");
    }
  });
});

describe("rowAccessibleName", () => {
  it("states selection and stored evidence as words", () => {
    const content = formatRow(
      reviewableNode(PARAM_RELAY, {
        name: "relay",
        kind: "parameter",
        shape: shape({ form: "parameter_decl", declared_type: "RelayUrl" }),
        signed: true,
      }),
      true,
    );
    const name = rowAccessibleName(content);
    expect(name).toContain("selected for signing");
    expect(name).toContain("relay: RelayUrl");
    expect(name).toContain("signature stored");
  });

  it("says nothing about state for an untouched context row", () => {
    const name = rowAccessibleName(formatRow(find("offset", "field"), false));
    expect(name).not.toContain("selected");
    expect(name).not.toContain("signature");
    expect(name).not.toContain("question");
  });

  it("announces hidden work under a collapsed ancestor", () => {
    const content = formatRow(find("cursor", "module"), false);
    expect(rowAccessibleName(content, { hiddenWork: true })).toContain(
      "contains unsigned declarations",
    );
  });
});

describe("the declaring type on an orphan row", () => {
  /**
   * Seven impls of one trait, for seven types this repository does not own.
   * Their keys differ; their rows did not, because the only thing separating
   * them lived in a parent row that does not exist.
   */
  const FOREIGN = [
    "rust::pkg:fava-nip02/mod:query/other:&'a Vec/method:into_contact_authors#IntoContactAuthors",
    "rust::pkg:fava-nip02/mod:query/other:PublicKey/method:into_contact_authors#IntoContactAuthors",
    "rust::pkg:fava-nip02/mod:query/other:[PublicKey; N]/method:into_contact_authors#IntoContactAuthors",
  ];

  function orphan(key: string): TreeNode {
    return { ...find("send", "method"), key, name: "into_contact_authors", parent_key: null };
  }

  it("distinguishes rows that would otherwise be identical", () => {
    const owners = FOREIGN.map((key) => formatRow(orphan(key), false).owner);
    expect(owners).toEqual(["&'a Vec", "PublicKey", "[PublicKey; N]"]);
    expect(new Set(owners).size).toBe(FOREIGN.length);
  });

  it("says nothing on a row whose parent is in the tree", () => {
    // Every other row's context is the rows above it; repeating it here would
    // be the qualified path the design refuses.
    for (const node of nodes) {
      if (node.parent_key === null) continue;
      expect(formatRow(node, false).owner, node.key).toBeNull();
    }
  });

  it("says nothing on a package root, which has no declaring type", () => {
    const root = nodes.find((n) => n.parent_key === null && n.kind === "package");
    expect(root, "the fixture has a package root").toBeDefined();
    expect(formatRow(root!, false).owner).toBeNull();
  });

  it("announces the declaring type to a screen reader", () => {
    const content = formatRow(orphan(FOREIGN[0]!), false);
    expect(rowAccessibleName(content)).toContain("on &'a Vec");
  });
});
