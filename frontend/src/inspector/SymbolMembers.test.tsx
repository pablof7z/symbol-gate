/**
 * The parts of a declaration are read on the declaration that contains them.
 *
 * A parameter, a variant and a field have no row of their own and nothing of
 * their own to sign — they sit inside the owner's signed text — so this panel
 * is the only place a reviewer sees a parameter's name, its type, or the prose
 * the author wrote about it. A test that only proved the names render would
 * miss the point: the descriptions are the reason the section exists.
 */

import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { fixtureNodes, member as makeMember } from "@/testing/session";

import rustNip29 from "../../fixtures/rust-nip29.json";
import { SymbolMembers, membersHeading } from "./SymbolMembers";
import type { MemberView, TreeNode } from "./testSupport";

const nodes = fixtureNodes(rustNip29);

/** Three documented parameters. */
const SEND = "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send";
const MEMBERSHIP = "rust::pkg:nmp-nip29/mod:group/enum:Membership";

/**
 * The members of one fixture node, as the server would fold them in.
 *
 * `hosts_member` in the core decides this; here it is approximated by kind so
 * the panel is exercised against real extractor output. What is asserted is
 * how a member renders, never which members exist.
 */
function membersOf(key: string, kinds: readonly TreeNode["kind"][]): MemberView[] {
  return nodes
    .filter((node) => node.parent_key === key && kinds.includes(node.kind))
    .map((node) =>
      makeMember(node.key, {
        name: node.name,
        kind: node.kind,
        shape: node.shape,
        summary: node.summary,
        type_references: node.type_references,
      }),
    );
}

/** The rendered text of one member row, whitespace-collapsed. */
function memberText(key: string): string {
  const row = screen
    .getAllByTestId("symbol-member")
    .find((element) => element.dataset.memberKey?.endsWith(key));
  if (row === undefined) throw new Error(`no member row ending ${key}`);
  return (row.textContent ?? "").replace(/\s+/g, " ").trim();
}

describe("membersHeading", () => {
  it("names a homogeneous list by what it holds", () => {
    expect(membersHeading([makeMember("a", { kind: "parameter" })])).toBe("Parameters");
    expect(membersHeading([makeMember("a", { kind: "enum_variant" })])).toBe("Variants");
    expect(membersHeading([makeMember("a", { kind: "field" })])).toBe("Fields");
  });

  it("calls a mix parts, rather than inventing two sections", () => {
    // A Rust function with both parameters and type parameters is one
    // declaration with two sorts of part. Two sections would imply two things
    // to approve, and there is only ever one.
    expect(
      membersHeading([
        makeMember("a", { kind: "parameter" }),
        makeMember("b", { kind: "type_parameter" }),
      ]),
    ).toBe("Parts");
  });
});

describe("a callable's parameters", () => {
  it("names each parameter, its type, and what the author said about it", () => {
    render(<SymbolMembers members={membersOf(SEND, ["parameter"])} />);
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

  it("keeps the server's order, which is what the signature means", () => {
    const members = membersOf(SEND, ["parameter"]);
    render(<SymbolMembers members={members} />);
    const shown = screen.getAllByTestId("symbol-member").map((row) => row.dataset.memberKey ?? "");
    expect(shown).toEqual(members.map((m) => m.key));
  });

  it("says so when a parameter carries no prose, rather than showing a blank line", () => {
    render(
      <SymbolMembers
        members={[makeMember("fn:x/param:opaque", { name: "opaque", summary: null })]}
      />,
    );
    expect(screen.getAllByTestId("member-undocumented").length).toBeGreaterThan(0);
  });
});

describe("an enum's variants", () => {
  it("names each variant, its payload, and its prose", () => {
    render(<SymbolMembers members={membersOf(MEMBERSHIP, ["enum_variant"])} />);
    expect(screen.getByRole("region", { name: "Variants" })).toBeInTheDocument();

    expect(memberText("variant:Invited")).toBe(
      "Invited(PublicKey, EventId)Invited by the owner, with the invite event that says so.",
    );
    expect(memberText("variant:Joined")).toBe("JoinedPublicKeyAn accepted member.");
    expect(memberText("variant:Banned")).toBe("BannedRefused entry until the ban is lifted.");
  });

  it("shows no colon before a payload, which is not a declared type", () => {
    const { container } = render(
      <SymbolMembers members={membersOf(MEMBERSHIP, ["enum_variant"])} />,
    );
    expect(container.textContent).not.toContain("Joined: ");
  });
});

describe("what it refuses to render", () => {
  it("renders nothing at all for a declaration with no parts", () => {
    const { container } = render(<SymbolMembers members={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("exposes no control at all — a part of a declaration is not a thing to sign", () => {
    render(<SymbolMembers members={membersOf(SEND, ["parameter"])} />);
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });
});
