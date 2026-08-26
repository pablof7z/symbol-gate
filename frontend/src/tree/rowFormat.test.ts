import { describe, expect, it } from "vitest";

import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  CONTEXT_BEARING_KINDS,
  changeType,
  formatRow,
  kindLabel,
  rowAccessibleName,
  sanitizeShapeText,
  segmentizeType,
  shapeSlotText,
  shapeSlots,
  showsSummaryInRow,
} from "./rowFormat";
import { indexItems } from "./rowModel";
import type { ReviewItemView, TreeNode } from "./types";

const session = rustNip29.session as unknown as {
  nodes: TreeNode[];
  items: ReviewItemView[];
};
const byId = indexItems(session.items);

function find(name: string, kind: TreeNode["kind"]): TreeNode {
  const found = session.nodes.filter((n) => n.name === name && n.kind === kind);
  if (found.length === 0) throw new Error(`fixture has no ${kind} named ${name}`);
  // The fixture deliberately carries duplicate short names; a test that means a
  // specific symbol must say which one.
  if (found.length > 1) throw new Error(`${kind} ${name} is ambiguous; use byKey`);
  return found[0]!;
}

function byKey(key: string): TreeNode {
  const found = session.nodes.find((n) => n.key === key);
  if (!found) throw new Error(`fixture has no node ${key}`);
  return found;
}

const PARAM_RELAY =
  "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay";

function itemFor(node: TreeNode): ReviewItemView | undefined {
  return node.item_id !== null ? byId.get(node.item_id) : undefined;
}

/** The row's rendered text, exactly as the DOM will read it. */
function rowText(node: TreeNode): string {
  const content = formatRow(node, itemFor(node));
  return content.name + content.slots.map(shapeSlotText).join("");
}

describe("declaration shape", () => {
  it("renders a parameter as name: Type", () => {
    const source = byKey(PARAM_RELAY);
    expect(rowText(source)).toBe("relay: RelayUrl");
  });

  it("renders a method as name -> ReturnType", () => {
    expect(rowText(find("publish", "method"))).toBe("publish -> PublishRequest");
  });

  it("renders a variant with its payload shape", () => {
    expect(rowText(find("Invited", "enum_variant"))).toBe(
      "Invited(PublicKey, EventId)",
    );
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

  it("never renders a full declaration for any fixture node", () => {
    for (const node of session.nodes) {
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
  it("is suppressed where the shape already says it", () => {
    expect(kindLabel(find("publish", "method"))).toBeNull();
    expect(kindLabel(find("Invited", "enum_variant"))).toBeNull();
  });

  it("is present where the shape does not", () => {
    expect(kindLabel(find("nmp-nip29", "package"))).toBe("package");
    expect(kindLabel(byKey(PARAM_RELAY))).toBe("parameter");
    expect(kindLabel(find("T", "type_parameter"))).toBe("type parameter");
  });
});

describe("segmentizeType", () => {
  const resolved = (text: string, key: string) =>
    ({ role: "declared_type", text, target: { kind: "resolved", symbol_key: key } }) as const;

  it("links only resolved targets", () => {
    const segments = segmentizeType("Option<RelayUrl>", [
      resolved("RelayUrl", "k:relay"),
    ]);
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
    const segments = segmentizeType("(RelayUrl, RelayUrl)", [
      resolved("RelayUrl", "k"),
    ]);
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
    const segments = segmentizeType("Option<Ünïcode>", [
      resolved("Ünïcode", "k"),
    ]);
    expect(segments.some((s) => s.symbolKey === "k")).toBe(true);
  });

  it("only considers references belonging to the slot's role", () => {
    // A return-type reference must not link text inside a declared type.
    const node = find("send", "method");
    const slots = shapeSlots(node);
    expect(slots[0]?.segments.some((s) => s.symbolKey !== null)).toBe(true);
  });
});

describe("summaries", () => {
  it("shows a summary in the row for every context-bearing kind", () => {
    for (const node of session.nodes) {
      if (!CONTEXT_BEARING_KINDS.has(node.kind)) continue;
      expect(showsSummaryInRow(node)).toBe(true);
      if (node.summary !== null) {
        expect(formatRow(node, itemFor(node)).summary).toBe(node.summary);
      }
    }
  });

  it("shows a member summary when the source supplies one", () => {
    const field = find("remaining", "field");
    expect(field.summary).not.toBeNull();
    expect(formatRow(field, itemFor(field)).summary).toBe(field.summary);
  });

  it("marks a required-but-missing summary without hiding the symbol", () => {
    const missing = session.items.find(
      (i) => i.completeness.state === "missing_summary",
    );
    expect(missing).toBeDefined();
    const node = session.nodes.find((n) => n.item_id === missing?.id);
    expect(node).toBeDefined();

    const content = formatRow(node!, missing);
    expect(content.summaryMissing).toBe(true);
    expect(content.name).toBe(node!.name);
    // The core, not the client, decides approvability.
    expect(missing!.approvable).toBe(false);
  });

  it("never invents a summary", () => {
    for (const node of session.nodes) {
      const summary = formatRow(node, itemFor(node)).summary;
      expect(summary === null || summary === node.summary).toBe(true);
    }
  });
});

describe("change and decision state", () => {
  it("gives unchanged context no change marker", () => {
    for (const node of session.nodes) {
      if (node.reviewable) continue;
      expect(changeType(node, undefined)).toBeNull();
      expect(formatRow(node, undefined).decision).toBeNull();
    }
  });

  it("takes the change type from the item, and removal from presence", () => {
    for (const node of session.nodes) {
      if (!node.reviewable) continue;
      const item = itemFor(node);
      expect(item).toBeDefined();
      const expected = node.presence === "removed" ? "removed" : item!.operation;
      expect(changeType(node, item)).toBe(expected);
    }
  });

  it("gives a pending item no decision marker", () => {
    const pending = session.items.find((i) => i.decision === "pending");
    expect(pending).toBeDefined();
    const node = session.nodes.find((n) => n.item_id === pending!.id)!;
    expect(formatRow(node, pending).decision).toBeNull();
  });

  it("marks approved and feedback_requested", () => {
    for (const decision of ["approved", "feedback_requested"] as const) {
      const found = session.items.find((i) => i.decision === decision);
      expect(found, `fixture has a ${decision} item`).toBeDefined();
      const node = session.nodes.find((n) => n.item_id === found!.id)!;
      expect(formatRow(node, found).decision).toBe(decision);
    }
  });
});

describe("rowAccessibleName", () => {
  it("states change type, decision, and missing summary as words", () => {
    const content = formatRow(byKey(PARAM_RELAY), undefined);
    const name = rowAccessibleName({
      ...content,
      changeType: "changed",
      decision: "approved",
    });
    expect(name).toContain("changed");
    expect(name).toContain("relay: RelayUrl");
    expect(name).toContain("approved");
  });

  it("says nothing about state for unchanged pending context", () => {
    const name = rowAccessibleName(formatRow(find("offset", "field"), undefined));
    expect(name).not.toContain("changed");
    expect(name).not.toContain("approved");
    expect(name).not.toContain("pending");
  });

  it("announces hidden work under a collapsed ancestor", () => {
    const content = formatRow(find("cursor", "module"), undefined);
    expect(rowAccessibleName(content, { hiddenWork: true })).toContain(
      "contains unresolved review work",
    );
  });

  it("says a summary is missing", () => {
    const content = formatRow(byKey(PARAM_RELAY), undefined);
    expect(rowAccessibleName({ ...content, summaryMissing: true })).toContain(
      "summary missing",
    );
  });
});
