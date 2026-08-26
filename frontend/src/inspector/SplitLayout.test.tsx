import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import * as React from "react";
import { beforeEach, describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import { resetPreferenceCacheForTests } from "@/state/preferences";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import { Inspector } from "./Inspector";
import { MIN_INSPECTOR_SIZE, MIN_TREE_SIZE, SplitLayout } from "./SplitLayout";
import type { SessionFixture } from "./testSupport";
import { installResizeObserver, itemForNode, nodeForKey } from "./testSupport";

installResizeObserver();

const edgeCases = edgeCasesJson as unknown as SessionFixture;

const FIRST = "rust::pkg:edge-cases/mod:changes/struct:Host/method:many_changes";
const SECOND = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";

/**
 * The smallest thing that behaves like the application shell: it owns the
 * selection, and hands the *same* inspector element to both layouts. The point
 * of the harness is that `SplitLayout` cannot reach the selection at all.
 */
function Harness({ narrow }: { narrow: boolean }) {
  const [selectedKey, setSelectedKey] = React.useState<string | null>(null);
  const node = selectedKey === null ? null : nodeForKey(edgeCases, selectedKey);

  return (
    <>
      <output data-testid="selected-key">{selectedKey ?? ""}</output>
      <SplitLayout
        narrow={narrow}
        sheetOpen={selectedKey !== null}
        tree={
          <main aria-label="Symbol tree">
            {[FIRST, SECOND].map((key) => (
              <button key={key} type="button" onClick={() => setSelectedKey(key)}>
                {`select ${key}`}
              </button>
            ))}
          </main>
        }
        inspector={
          <Inspector
            subject={
              node === null
                ? { kind: "empty" }
                : { kind: "node", node, item: itemForNode(edgeCases, node) }
            }
          />
        }
      />
    </>
  );
}

beforeEach(() => {
  window.localStorage.clear();
  resetPreferenceCacheForTests();
});

describe("SplitLayout", () => {
  it("gives the tree most of the initial width", () => {
    const { container } = render(
      <SplitLayout narrow={false} tree={<div>tree</div>} inspector={<div>inspector</div>} />,
    );

    const panels = container.querySelectorAll("[data-panel]");
    expect(panels).toHaveLength(2);
    const tree = Number(panels[0]?.getAttribute("data-panel-size") ?? "0");
    const inspector = Number(panels[1]?.getAttribute("data-panel-size") ?? "0");
    expect(tree).toBeGreaterThan(inspector);
    expect(tree).toBeGreaterThanOrEqual(MIN_TREE_SIZE);
    expect(inspector).toBeGreaterThanOrEqual(MIN_INSPECTOR_SIZE);
  });

  it("takes its initial width from the presentation preference", () => {
    window.localStorage.setItem(
      "symbol-gate.preferences",
      JSON.stringify({ splitWidthPercent: 75 }),
    );
    resetPreferenceCacheForTests();

    const { container } = render(
      <SplitLayout narrow={false} tree={<div>tree</div>} inspector={<div>inspector</div>} />,
    );

    const panels = container.querySelectorAll("[data-panel]");
    expect(panels[0]?.getAttribute("data-panel-size")).toBe("75.0");
  });

  it("puts the inspector in a Sheet on a narrow viewport", () => {
    render(<SplitLayout narrow tree={<div>tree</div>} inspector={<div>inspector</div>} defaultSheetOpen />);

    expect(screen.getByTestId("inspector-sheet")).toBeInTheDocument();
    expect(screen.getByText("inspector")).toBeInTheDocument();
    expect(document.querySelector("[data-panel]")).toBeNull();
  });

  it("does not change the selection when the layout switches", async () => {
    const { rerender } = render(<Harness narrow={false} />);

    await userEvent.click(screen.getByRole("button", { name: `select ${FIRST}` }));
    expect(screen.getByTestId("selected-key")).toHaveTextContent(FIRST);
    expect(screen.getByTestId("inspector")).toHaveAttribute("data-symbol-key", FIRST);

    // Wide -> narrow.
    rerender(<Harness narrow />);
    expect(screen.getByTestId("selected-key")).toHaveTextContent(FIRST);
    expect(screen.getByTestId("inspector-sheet")).toBeInTheDocument();
    expect(screen.getByTestId("inspector")).toHaveAttribute("data-symbol-key", FIRST);

    // Narrow -> wide.
    rerender(<Harness narrow={false} />);
    expect(screen.getByTestId("selected-key")).toHaveTextContent(FIRST);
    expect(screen.queryByTestId("inspector-sheet")).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector")).toHaveAttribute("data-symbol-key", FIRST);
  });

  it("has no accessibility violations in the split layout", async () => {
    const { container } = render(
      <SplitLayout
        narrow={false}
        tree={<main aria-label="Symbol tree">tree</main>}
        inspector={
          <Inspector
            subject={{
              kind: "node",
              node: nodeForKey(edgeCases, FIRST),
              item: itemForNode(edgeCases, nodeForKey(edgeCases, FIRST)),
            }}
            slots={{ renderNotes: () => <div>note editor</div> }}
          />
        }
      />,
    );

    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no accessibility violations in the Sheet layout", async () => {
    render(
      <SplitLayout
        narrow
        defaultSheetOpen
        tree={<main aria-label="Symbol tree">tree</main>}
        inspector={
          <Inspector
            subject={{
              kind: "node",
              node: nodeForKey(edgeCases, FIRST),
              item: itemForNode(edgeCases, nodeForKey(edgeCases, FIRST)),
            }}
            slots={{ renderNotes: () => <div>note editor</div> }}
          />
        }
      />,
    );

    // The Sheet renders through a portal, so the assertion has to start at the
    // document rather than at the render container.
    expect(await axe(document.body)).toHaveNoViolations();
  });
});

describe("Inspector inside the layout", () => {
  it("shows no ancestor path for a looked-up symbol that is already in the tree", () => {
    const node = nodeForKey(edgeCases, SECOND);
    render(
      <Inspector
        subject={{
          kind: "symbol",
          symbol: {
            key: node.key,
            name: node.name,
            kind: node.kind,
            visibility: node.visibility,
            summary: node.summary,
            shape: node.shape,
            type_references: node.type_references,
            labels: node.labels,
            ancestors: [
              { key: "rust::pkg:edge-cases/mod:relay", name: "relay", kind: "module" },
            ],
            source: "current",
            in_projection: true,
            item_id: null,
            extended_documentation: null,
            examples: [],
            doc_links: [],
          },
          item: null,
        }}
      />,
    );

    expect(screen.queryByTestId("symbol-ancestors")).not.toBeInTheDocument();
    expect(screen.getByTestId("symbol-name")).toHaveTextContent("RelayUrl");
  });
});
