/**
 * Labels are annotations. This file exists to keep them that way.
 *
 * The failure mode is quiet: a `<ul>` chosen for convenience turns a symbol's
 * labels into structure in the accessibility tree, and a tree row that reports
 * children it does not have is invented hierarchy — the one thing the symbol
 * tree may never contain.
 */

import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import { LabelList } from "./LabelList";

describe("LabelList", () => {
  it("renders labels inline", () => {
    render(<LabelList labels={["public-api", "security-sensitive"]} />);

    expect(screen.getByText("public-api")).toBeInTheDocument();
    expect(screen.getByText("security-sensitive")).toBeInTheDocument();
  });

  it("renders nothing at all when there are no labels", () => {
    const { container } = render(<LabelList labels={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("never becomes a parent, a section, or a grouping node", () => {
    const { container } = render(
      <div role="tree" aria-label="Symbols">
        <div role="treeitem" aria-selected="false" aria-level={1}>
          <span>Widget</span>
          <LabelList labels={["public-api", "security-sensitive"]} />
        </div>
      </div>,
    );

    const row = screen.getByRole("treeitem");
    // Exactly one row. The labels added no rows, no group, and no list.
    expect(screen.getAllByRole("treeitem")).toHaveLength(1);
    expect(within(row).queryAllByRole("group")).toHaveLength(0);
    expect(within(row).queryAllByRole("list")).toHaveLength(0);
    expect(within(row).queryAllByRole("listitem")).toHaveLength(0);
    expect(within(row).queryAllByRole("heading")).toHaveLength(0);
    expect(container.querySelectorAll("ul, ol, li, section, details")).toHaveLength(0);

    // The labels are part of the row's own text, not a structure beside it.
    expect(row).toHaveTextContent("Widget");
    expect(row).toHaveTextContent("public-api");
  });

  it("has no accessibility violations inside a tree row", async () => {
    const { container } = render(
      <div role="tree" aria-label="Symbols">
        <div role="treeitem" aria-selected="false" aria-level={1}>
          <span>Widget</span>
          <LabelList labels={["public-api"]} />
        </div>
      </div>,
    );

    expect(await axe(container)).toHaveNoViolations();
  });
});
