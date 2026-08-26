import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import rustNip29Json from "../../fixtures/rust-nip29.json";
import { CanonicalFacts } from "./CanonicalFacts";
import type { CanonicalChange, ReviewItemView, SessionFixture } from "./testSupport";
import { itemForKey, nodeForKey } from "./testSupport";
import { buildTypeResolver } from "./factFormat";

const edgeCases = edgeCasesJson as unknown as SessionFixture;
const rustNip29 = rustNip29Json as unknown as SessionFixture;

const MANY = "rust::pkg:edge-cases/mod:changes/struct:Host/method:many_changes";
const ONE = "rust::pkg:edge-cases/mod:ambiguity/struct:Alpha/field:relay";
const ADDED = "rust::pkg:edge-cases/mod:changes/struct:NoChanges";
const PARAM_RELAY =
  "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send/param:relay";

function renderedFields(): string[] {
  return screen
    .getAllByTestId("canonical-change")
    .map((element) => element.getAttribute("data-field") ?? "");
}

describe("CanonicalFacts", () => {
  it("renders exactly the fields in `changes`, no more and no fewer", () => {
    const item = itemForKey(edgeCases, MANY);
    render(<CanonicalFacts changes={item.changes} />);

    expect(item.changes.length).toBeGreaterThan(1);
    expect(renderedFields()).toEqual(item.changes.map((change) => change.field));
  });

  it("renders a single-change item as one row", () => {
    const item = itemForKey(edgeCases, ONE);
    render(<CanonicalFacts changes={item.changes} />);

    expect(item.changes).toHaveLength(1);
    expect(renderedFields()).toEqual(["shape.declared_type"]);
    expect(screen.getByText("parameter type")).toBeInTheDocument();
  });

  it("renders an identical-field pair as nothing", () => {
    // The server only sends fields that differ, so an equal pair reaches the
    // panel as an absent entry rather than an equal one; either way no row.
    const { container } = render(<CanonicalFacts changes={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("renders no facts block for an added item", () => {
    const item = itemForKey(edgeCases, ADDED);
    expect(item.operation).toBe("added");
    expect(item.changes).toEqual([]);

    const { container } = render(<CanonicalFacts changes={item.changes} />);
    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByTestId("canonical-changes")).not.toBeInTheDocument();
  });

  it("renders a null side as a clear absence, never as the string null", () => {
    const item = itemForKey(edgeCases, MANY);
    const summaryChange = item.changes.find((change) => change.field === "summary");
    expect(summaryChange?.before).toBeNull();

    const { container } = render(<CanonicalFacts changes={item.changes} />);

    expect(screen.getAllByTestId("fact-absent").length).toBeGreaterThan(0);
    expect(container.textContent ?? "").not.toMatch(/\bnull\b/i);
    expect(container.textContent ?? "").toContain("not present");
  });

  it("renders an unknown dotted field name labelled with itself", () => {
    const changes: CanonicalChange[] = [
      { field: "shape.some_future_field", before: "a", after: "b" },
    ];
    render(<CanonicalFacts changes={changes} />);

    expect(renderedFields()).toEqual(["shape.some_future_field"]);
    expect(screen.getByText("shape.some_future_field")).toBeInTheDocument();
  });

  it("makes a resolvable type name inside a value a focusable control", async () => {
    const node = nodeForKey(rustNip29, PARAM_RELAY);
    const item = itemForKey(rustNip29, PARAM_RELAY);
    const onNavigateToSymbol = vi.fn();

    render(
      <CanonicalFacts
        changes={item.changes}
        resolveType={buildTypeResolver(node.type_references)}
        onNavigateToSymbol={onNavigateToSymbol}
      />,
    );

    const links = screen.getAllByRole("button", { name: "Go to RelayUrl" });
    expect(links.length).toBeGreaterThan(0);
    links[0]?.focus();
    expect(links[0]).toHaveFocus();

    await userEvent.click(links[0] as HTMLElement);
    expect(onNavigateToSymbol).toHaveBeenCalledWith(
      "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
    );
  });

  it("leaves an unresolved type name as plain text", () => {
    const node = nodeForKey(edgeCases, MANY);
    const item = itemForKey(edgeCases, MANY);
    expect(node.type_references.some((reference) => reference.target.kind === "unresolved")).toBe(
      true,
    );

    render(
      <CanonicalFacts
        changes={item.changes}
        resolveType={buildTypeResolver(node.type_references)}
        onNavigateToSymbol={vi.fn()}
      />,
    );

    expect(screen.queryByRole("button", { name: /PublishReceipt/ })).not.toBeInTheDocument();
    expect(screen.queryAllByTestId("type-link")).toHaveLength(0);
  });

  it("never renders a type name as a control without a destination", () => {
    const node = nodeForKey(rustNip29, PARAM_RELAY);
    const item = itemForKey(rustNip29, PARAM_RELAY);

    render(
      <CanonicalFacts
        changes={item.changes}
        resolveType={buildTypeResolver(node.type_references)}
      />,
    );

    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.getAllByText(/RelayUrl/).length).toBeGreaterThan(0);
  });

  it("carries the direction of every change to assistive technology", () => {
    const item = itemForKey(edgeCases, ONE);
    const { container } = render(<CanonicalFacts changes={item.changes} />);
    expect(container.querySelectorAll(".sr-only")).toHaveLength(item.changes.length);
  });
});

// A compile-time reminder that the fixture really is the wire type.
const _typecheck: ReviewItemView = itemForKey(edgeCases, MANY);
void _typecheck;
