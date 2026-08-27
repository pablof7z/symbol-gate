/**
 * Parameters and variants are read on the symbol that declares them.
 *
 * They are not review items and have no row of their own, so this panel is the
 * only place a reviewer can see a parameter's name, its type, or the prose the
 * author wrote about it. A test that only proved the names render would miss
 * the point: the descriptions are the reason the section exists.
 */

import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import rustNip29 from "../../fixtures/rust-nip29.json";
import { SymbolMembers, memberKindFor, selectMembers } from "./SymbolMembers";
import type { SessionFixture, TreeNode } from "./testSupport";

const fixture = rustNip29 as unknown as SessionFixture;
const nodes = fixture.session.nodes;

/** Three documented parameters, and a receiver the extractor no longer emits. */
const SEND = "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send";
const MEMBERSHIP = "rust::pkg:nmp-nip29/mod:group/enum:Membership";
/** Carries a lifetime parameter, a type parameter and two fields. */
const CURSOR = "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor";

function childrenOf(key: string): TreeNode[] {
  return nodes.filter((node) => node.parent_key === key);
}

function nodeFor(key: string): TreeNode {
  const found = nodes.find((node) => node.key === key);
  if (found === undefined) throw new Error(`fixture has no node ${key}`);
  return found;
}

/** The rendered text of one member row, whitespace-collapsed. */
function memberText(key: string): string {
  const row = screen
    .getAllByTestId("symbol-member")
    .find((element) => element.dataset.memberKey?.endsWith(key));
  if (row === undefined) throw new Error(`no member row ending ${key}`);
  return (row.textContent ?? "").replace(/\s+/g, " ").trim();
}

function renderFor(key: string) {
  const subject = nodeFor(key);
  return render(<SymbolMembers subjectKind={subject.kind} candidates={childrenOf(key)} />);
}

describe("which symbols own members", () => {
  it("gives a callable its parameters", () => {
    expect(memberKindFor("function")).toBe("parameter");
    expect(memberKindFor("method")).toBe("parameter");
    expect(memberKindFor("constructor")).toBe("parameter");
  });

  it("gives an enum its variants", () => {
    expect(memberKindFor("enum")).toBe("enum_variant");
    expect(memberKindFor("union")).toBe("enum_variant");
  });

  it("gives a struct, module or field none", () => {
    // A field is a declaration in its own right and keeps its own row and its
    // own decision. Folding it in here would hide a reviewable name.
    for (const kind of ["struct", "class", "module", "trait", "field", "constant"] as const) {
      expect(memberKindFor(kind), kind).toBeNull();
    }
  });

  it("takes only the owned kind, never every child", () => {
    const cursor = nodeFor(CURSOR);
    const kinds = childrenOf(CURSOR).map((child) => child.kind);
    expect(kinds).toContain("field");
    expect(selectMembers(cursor.kind, childrenOf(CURSOR))).toEqual([]);
  });
});

describe("a callable's parameters", () => {
  it("names each parameter, its type, and what the author said about it", () => {
    renderFor(SEND);
    const section = screen.getByRole("region", { name: "Parameters" });
    const rows = within(section).getAllByTestId("symbol-member");
    expect(rows).toHaveLength(3);

    // A type is rendered as navigable tokens rather than one string, so the
    // assertion reads the row, not a single text node.
    expect(memberText("param:relay")).toBe(
      "relay: Option<RelayUrl>Relay to prefer, or every configured relay when absent.",
    );
    expect(memberText("param:include_origin")).toBe(
      "include_origin: boolWhether the originating relay is added to the set.",
    );
    expect(memberText("param:page_size")).toBe(
      "page_size: u32Largest number of events to accept per relay.",
    );
  });

  it("keeps declaration order, which is what the signature means", () => {
    renderFor(SEND);
    const shown = screen
      .getAllByTestId("symbol-member")
      .map((row) => row.dataset.memberKey ?? "");
    const declared = childrenOf(SEND)
      .filter((child) => child.kind === "parameter")
      .map((child) => child.key);
    expect(shown).toEqual(declared);
  });

  it("says so when a parameter carries no prose, rather than showing a blank line", () => {
    const undocumented = nodes.filter(
      (node) => node.kind === "parameter" && (node.summary === null || node.summary === ""),
    );
    expect(undocumented.length, "the fixture has an undocumented parameter").toBeGreaterThan(0);
    const owner = undocumented[0]!.parent_key!;

    const subject = nodeFor(owner);
    render(<SymbolMembers subjectKind={subject.kind} candidates={childrenOf(owner)} />);
    expect(screen.getAllByTestId("member-undocumented").length).toBeGreaterThan(0);
  });
});

describe("an enum's variants", () => {
  it("names each variant, its payload, and its prose", () => {
    renderFor(MEMBERSHIP);
    expect(screen.getByRole("region", { name: "Variants" })).toBeInTheDocument();

    expect(memberText("variant:Invited")).toBe(
      "Invited(PublicKey, EventId)Invited by the owner, with the invite event that says so.",
    );
    expect(memberText("variant:Joined")).toBe("JoinedPublicKeyAn accepted member.");
    expect(memberText("variant:Banned")).toBe("BannedRefused entry until the ban is lifted.");
  });

  it("shows no colon before a payload, which is not a declared type", () => {
    const { container } = renderFor(MEMBERSHIP);
    expect(container.textContent).not.toContain("Joined: ");
  });
});

describe("what it refuses to render", () => {
  it("renders nothing at all for a symbol with no members", () => {
    const { container } = renderFor(CURSOR);
    expect(container).toBeEmptyDOMElement();
  });

  it("renders nothing for a callable that declares no parameters", () => {
    const bare = nodes.find(
      (node) =>
        (node.kind === "function" || node.kind === "method") &&
        !nodes.some((child) => child.parent_key === node.key && child.kind === "parameter"),
    );
    expect(bare, "the fixture has a parameterless callable").toBeDefined();
    const { container } = render(
      <SymbolMembers subjectKind={bare!.kind} candidates={childrenOf(bare!.key)} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("exposes no approval control — a parameter is not a decision", () => {
    renderFor(SEND);
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });
});
