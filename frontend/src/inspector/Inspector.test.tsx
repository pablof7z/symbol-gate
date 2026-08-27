import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { resetPreferenceCacheForTests } from "@/state/preferences";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import rustNip29Json from "../../fixtures/rust-nip29.json";
import { Inspector } from "./Inspector";
import type { DecisionSlotContext, InspectorSubject, LabelsSlotContext } from "./Inspector";
import type { SessionFixture, SymbolView } from "./testSupport";
import { installResizeObserver, itemForKey, itemForNode, nodeForKey, visibleText } from "./testSupport";

installResizeObserver();

const edgeCases = edgeCasesJson as unknown as SessionFixture;
const rustNip29 = rustNip29Json as unknown as SessionFixture;

const MANY = "rust::pkg:edge-cases/mod:changes/struct:Host/method:many_changes";
const CONTEXT = "rust::pkg:edge-cases/mod:relay/struct:RelayUrl";
const LONG_SUMMARY =
  "rust::pkg:edge-cases/mod:truncation/struct:RelayPublicationBudgetReconciliationStrategyForLongLivedSubscriptionsAcrossPartitionedRelaySetsWithBackpressureAndDeterministicRetryOrderingUnderPartialRelayAvailability";
const MISSING_SUMMARY = "rust::pkg:edge-cases/mod:summaries/enum:Undocumented";
const ADDED = "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group";
const REMOVED = "rust::pkg:nmp-nip29/mod:legacy/struct:LegacyGroup";
const PARAM_RELAY =
  "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send/param:relay";
const RELAY_URL = "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl";

/** The subject F-SHELL builds for a projected row. */
function nodeSubject(fixture: SessionFixture, key: string): InspectorSubject {
  const node = nodeForKey(fixture, key);
  return { kind: "node", node, item: itemForNode(fixture, node) };
}

/** A `GET /symbol` response for a symbol outside the current projection. */
function outOfProjection(): SymbolView {
  const node = nodeForKey(rustNip29, RELAY_URL);
  return {
    key: node.key,
    name: node.name,
    kind: node.kind,
    visibility: node.visibility,
    summary: node.summary,
    shape: node.shape,
    type_references: node.type_references,
    labels: node.labels,
    ancestors: [
      { key: "rust::pkg:nmp-nip29/mod:relay", name: "relay", kind: "module" },
      { key: "rust::pkg:nmp-nip29", name: "nmp-nip29", kind: "package" },
    ],
    source: "approved",
    in_projection: false,
    item_id: null,
    extended_documentation: null,
    doc_links: [],
  };
}

beforeEach(() => {
  window.localStorage.clear();
  resetPreferenceCacheForTests();
});

describe("Inspector — what it shows", () => {
  it("shows the short name, subtle kind, summary and labels of a review item", () => {
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} />);

    expect(screen.getByTestId("symbol-name")).toHaveTextContent("many_changes");
    expect(screen.getByTestId("symbol-kind")).toHaveTextContent("method");
    expect(screen.getByTestId("symbol-summary")).toHaveTextContent(
      "Almost every canonical field moved at once.",
    );
    const labels = screen.getByTestId("symbol-labels");
    expect(within(labels).getByText("publish")).toBeInTheDocument();
    expect(within(labels).getByText("relay")).toBeInTheDocument();
  });

  it("shows the complete summary the tree truncated", () => {
    const node = nodeForKey(edgeCases, LONG_SUMMARY);
    expect(node.summary?.length ?? 0).toBeGreaterThan(400);

    render(<Inspector subject={nodeSubject(edgeCases, LONG_SUMMARY)} />);

    const summary = screen.getByTestId("symbol-summary");
    expect(summary).toHaveTextContent(node.summary ?? "");
    // Nothing may clamp the text back to one line: the tree already did that,
    // and the panel is where the reviewer reads the rest.
    expect(summary.className).not.toMatch(/truncate|line-clamp|text-ellipsis/);
  });

  it("shows a required missing summary plainly rather than inventing one", () => {
    render(<Inspector subject={nodeSubject(edgeCases, MISSING_SUMMARY)} />);

    expect(itemForKey(edgeCases, MISSING_SUMMARY).completeness.state).toBe("missing_summary");
    expect(screen.getByTestId("symbol-summary-missing")).toHaveTextContent("summary missing");
    expect(screen.queryByTestId("symbol-summary")).not.toBeInTheDocument();
  });

  it("renders exactly the changed fields for a changed item", () => {
    const item = itemForKey(edgeCases, MANY);
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} />);

    expect(
      screen
        .getAllByTestId("canonical-change")
        .map((element) => element.getAttribute("data-field")),
    ).toEqual(item.changes.map((change) => change.field));
  });

  it("renders no changes block for an added or a removed item", () => {
    for (const key of [ADDED, REMOVED]) {
      const { unmount } = render(<Inspector subject={nodeSubject(rustNip29, key)} />);
      expect(itemForKey(rustNip29, key).changes).toEqual([]);
      expect(screen.queryByTestId("canonical-changes")).not.toBeInTheDocument();
      unmount();
    }
  });

  it("says which way a changed item went without a facts table", () => {
    render(<Inspector subject={nodeSubject(rustNip29, ADDED)} />);
    expect(screen.getByTestId("symbol-operation")).toHaveTextContent("added");
  });

  it("makes a resolved type name in a change value navigable", async () => {
    const onNavigateToSymbol = vi.fn();
    render(
      <Inspector
        subject={nodeSubject(rustNip29, PARAM_RELAY)}
        onNavigateToSymbol={onNavigateToSymbol}
      />,
    );

    await userEvent.click(screen.getAllByRole("button", { name: "Go to RelayUrl" })[0]!);
    expect(onNavigateToSymbol).toHaveBeenCalledWith(RELAY_URL);
  });
});

describe("Inspector — the prohibitions", () => {
  const subject = nodeSubject(edgeCases, MANY);
  const item = itemForKey(edgeCases, MANY);

  function panelText(): string {
    render(
      <Inspector
        subject={subject}
        slots={{
          renderDecisions: () => <button type="button">Approve</button>,
          renderNotes: () => <div>note editor</div>,
        }}
      />,
    );
    return visibleText(screen.getByTestId("inspector"));
  }

  it("shows no source path", () => {
    const text = panelText();
    // The item's note path is the one repository-relative path the wire carries
    // for this symbol; it reaches the notes slot and is never rendered.
    expect(item.note_path).toMatch(/\.symbol-gate\/notes\/.+\.md$/);
    expect(text).not.toContain(item.note_path);
    expect(text).not.toContain(".symbol-gate");
    expect(text).not.toMatch(/\.(rs|ts|tsx|py|go|java)\b/);
  });

  it("shows no line number", () => {
    const text = panelText();
    expect(text).not.toMatch(/\bline\s*\d+/i);
    expect(text).not.toMatch(/\b\d+:\d+\b/);
  });

  it("shows no copied declaration block", () => {
    const text = panelText();
    expect(text).not.toContain("{");
    expect(text).not.toContain("}");
    expect(text).not.toMatch(/\b(pub\s+)?(enum|struct|trait|impl)\s+\w+/);
  });

  it("shows no `What is this?` heading, and no heading above the summary", () => {
    render(<Inspector subject={subject} />);
    expect(screen.queryByText(/what is this/i)).not.toBeInTheDocument();

    const summary = screen.getByTestId("symbol-summary");
    const previous = summary.previousElementSibling;
    expect(previous?.tagName).not.toMatch(/^H[1-6]$/);
    // The only heading in the panel is the symbol's own name.
    const headings = screen.getAllByRole("heading");
    expect(headings).toHaveLength(1);
    expect(headings[0]).toHaveTextContent("many_changes");
  });

  it("does not repeat the full qualified path when the tree shows the ancestors", () => {
    render(<Inspector subject={subject} />);
    const text = visibleText(screen.getByTestId("inspector"));

    expect(text).not.toContain(subject.kind === "node" ? subject.node.key : "");
    expect(text).not.toContain("rust::pkg:edge-cases");
    expect(screen.queryByTestId("symbol-ancestors")).not.toBeInTheDocument();
  });

  it("exposes no generated rationale, importance score or related-symbols section", () => {
    const text = panelText();
    expect(text).not.toMatch(/why|rationale|importance|risk|impact|related|nearby|similar/i);
  });

  it("exposes controls for no item other than the selected one", async () => {
    const seen: DecisionSlotContext[] = [];
    render(
      <Inspector
        subject={subject}
        slots={{
          renderDecisions: (context) => {
            seen.push(context);
            return <button type="button">{`Approve ${context.item.id}`}</button>;
          },
        }}
      />,
    );

    expect(seen).toHaveLength(1);
    expect(seen[0]?.item.id).toBe(item.id);
    expect(seen[0]?.symbolKey).toBe(item.symbol_key);

    const text = visibleText(screen.getByTestId("inspector"));
    const others = edgeCases.session.items.filter((candidate) => candidate.id !== item.id);
    expect(others.length).toBeGreaterThan(0);
    for (const other of others) {
      expect(text).not.toContain(other.id);
      expect(text).not.toContain(other.digest);
    }
    expect(await screen.findAllByRole("button")).toHaveLength(1);
  });
});

describe("Inspector — states", () => {
  it("renders a quiet empty state when nothing is selected", () => {
    render(<Inspector subject={{ kind: "empty" }} />);

    expect(screen.getByTestId("inspector-empty")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByRole("tablist")).not.toBeInTheDocument();
    expect(screen.queryByRole("heading")).not.toBeInTheDocument();
  });

  it("exposes no approval slot for unchanged context", () => {
    const renderDecisions = vi.fn(() => <button type="button">Approve</button>);
    const node = nodeForKey(edgeCases, CONTEXT);
    expect(node.reviewable).toBe(false);
    expect(node.item_id).toBeNull();

    render(<Inspector subject={nodeSubject(edgeCases, CONTEXT)} slots={{ renderDecisions }} />);

    expect(renderDecisions).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector-read-only")).toBeInTheDocument();
    // Read-only does not mean hidden: it is still a fully inspectable symbol.
    expect(screen.getByTestId("symbol-name")).toHaveTextContent("RelayUrl");
    expect(screen.getByTestId("symbol-summary")).toHaveTextContent(
      "A validated relay websocket address.",
    );
  });

  it("exposes the approval slot for a review item", () => {
    const renderDecisions = vi.fn(() => <button type="button">Approve</button>);
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} slots={{ renderDecisions }} />);

    expect(renderDecisions).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Approve" })).toBeInTheDocument();
  });

  it("renders an out-of-projection symbol read-only and offers a way back", async () => {
    const renderDecisions = vi.fn(() => <button type="button">Approve</button>);
    const onNavigateBack = vi.fn();

    render(
      <Inspector
        subject={{ kind: "symbol", symbol: outOfProjection(), item: null }}
        slots={{ renderDecisions }}
        onNavigateBack={onNavigateBack}
      />,
    );

    expect(renderDecisions).not.toHaveBeenCalled();
    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      "Not part of the current review.",
    );
    // Off the tree there is no hierarchy to read the ancestry from, so the
    // panel supplies it — this is the one place ancestors belong.
    expect(screen.getByTestId("symbol-ancestors")).toHaveTextContent("nmp-nip29");

    await userEvent.click(screen.getByTestId("inspector-back"));
    expect(onNavigateBack).toHaveBeenCalledTimes(1);
  });

  it("gives a referenced symbol that is itself a review item its normal controls", () => {
    const node = nodeForKey(rustNip29, RELAY_URL);
    const item = itemForNode(rustNip29, node);
    expect(item).not.toBeNull();

    const symbol: SymbolView = {
      ...outOfProjection(),
      source: "current",
      in_projection: false,
      item_id: item?.id ?? null,
    };
    const renderDecisions = vi.fn((_context: DecisionSlotContext) => (
      <button type="button">Approve</button>
    ));

    render(
      <Inspector subject={{ kind: "symbol", symbol, item }} slots={{ renderDecisions }} />,
    );

    expect(renderDecisions).toHaveBeenCalledTimes(1);
    expect(renderDecisions.mock.calls[0]?.[0]).toMatchObject({ item });
    expect(screen.getByRole("button", { name: "Approve" })).toBeInTheDocument();
  });
});

describe("Inspector — tabs", () => {
  it("uses line-style tabs rather than a boxed or pill list", () => {
    render(
      <Inspector
        subject={nodeSubject(edgeCases, MANY)}
        slots={{ renderNotes: () => <div>note editor</div> }}
      />,
    );

    const list = screen.getByRole("tablist");
    expect(list.className).not.toMatch(/bg-muted|rounded-lg|rounded-full/);
    expect(list.className).toMatch(/border-b/);
    expect(screen.getByRole("tab", { name: "Review" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Notes" })).toBeInTheDocument();
  });

  it("replaces the review content with notes and leaves selection and review state alone", async () => {
    const decisionCalls: string[] = [];
    const onApprove = vi.fn();
    // The only route by which the panel could move the selection.
    const onSelect = vi.fn();

    render(
      <Inspector
        subject={nodeSubject(edgeCases, MANY)}
        slots={{
          renderDecisions: (context) => {
            decisionCalls.push(context.item.id);
            return (
              <button type="button" onClick={onApprove}>
                Approve
              </button>
            );
          },
          renderNotes: (context) => (
            <div data-testid="note-editor">{context.symbolKey}</div>
          ),
        }}
        onNavigateToSymbol={onSelect}
      />,
    );

    expect(screen.getByTestId("inspector-review")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("tab", { name: "Notes" }));

    expect(screen.getByTestId("note-editor")).toBeInTheDocument();
    expect(screen.queryByTestId("inspector-review")).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector")).toHaveAttribute("data-symbol-key", MANY);
    expect(onSelect).not.toHaveBeenCalled();
    expect(onApprove).not.toHaveBeenCalled();

    await userEvent.click(screen.getByRole("tab", { name: "Review" }));
    expect(screen.getByTestId("inspector-review")).toBeInTheDocument();
    expect(new Set(decisionCalls)).toEqual(new Set([itemForKey(edgeCases, MANY).id]));
  });

  it("renders no Notes tab when no notes slot is supplied", () => {
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} />);
    expect(screen.queryByRole("tablist")).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector-review")).toBeInTheDocument();
  });

  it("remembers the last selected tab as a presentation preference only", async () => {
    const slots = { renderNotes: () => <div data-testid="note-editor">notes</div> };
    const { unmount } = render(
      <Inspector subject={nodeSubject(edgeCases, MANY)} slots={slots} />,
    );

    await userEvent.click(screen.getByRole("tab", { name: "Notes" }));
    unmount();

    render(<Inspector subject={nodeSubject(edgeCases, MANY)} slots={slots} />);
    expect(screen.getByRole("tab", { name: "Notes" })).toHaveAttribute("aria-selected", "true");

    const stored = window.localStorage.getItem("symbol-gate.preferences") ?? "";
    expect(stored).toContain("notes");
    // Nothing authoritative may be written alongside it.
    expect(stored).not.toContain(itemForKey(edgeCases, MANY).digest);
    expect(stored).not.toContain("approved");
  });
});

describe("Inspector — labels", () => {
  it("hands labels to the label slot without turning them into hierarchy", () => {
    const renderLabels = vi.fn(() => <div data-testid="label-editor">labels</div>);
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} slots={{ renderLabels }} />);

    expect(renderLabels).toHaveBeenCalledWith({
      symbolKey: MANY,
      labels: ["publish", "relay"],
      editable: true,
    });
    expect(screen.getByTestId("label-editor")).toBeInTheDocument();
    expect(screen.queryByRole("tree")).not.toBeInTheDocument();
    expect(screen.queryByRole("treeitem")).not.toBeInTheDocument();
  });

  it("marks a symbol from the approved surface as not label-editable", () => {
    const renderLabels = vi.fn((_context: LabelsSlotContext) => null);
    render(
      <Inspector
        subject={{ kind: "symbol", symbol: outOfProjection(), item: null }}
        slots={{ renderLabels }}
      />,
    );
    expect(renderLabels.mock.calls[0]?.[0]).toMatchObject({ editable: false });
  });
});

describe("Inspector — why a symbol carries no decision", () => {
  /** The unchanged, public context row, made private and left non-reviewable. */
  function privateContext(): InspectorSubject {
    const node = nodeForKey(edgeCases, CONTEXT);
    expect(node.item_id).toBeNull();
    return { kind: "node", node: { ...node, visibility: "private" }, item: null };
  }

  /**
   * What `GET /symbol` answers for a parameter: folded into its callable, so no
   * row, no `item_id`, and the decision taken on the declaration that owns it.
   */
  function member(): InspectorSubject {
    const node = nodeForKey(rustNip29, PARAM_RELAY);
    expect(node.kind).toBe("parameter");
    return {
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
          {
            key: "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send",
            name: "send",
            kind: "method",
          },
          {
            key: "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest",
            name: "PublishRequest",
            kind: "struct",
          },
        ],
        source: "current",
        in_projection: false,
        item_id: null,
        extended_documentation: null,
        doc_links: [],
      },
      item: null,
    };
  }

  it("says a non-public symbol is not up for review, and says so by visibility", () => {
    render(<Inspector subject={privateContext()} />);

    const line = screen.getByTestId("inspector-read-only");
    expect(line).toHaveTextContent("Not up for review. Declared private.");
    // The reason is the declared visibility, never a claim about what changed.
    expect(line).not.toHaveTextContent(/unchanged/i);
  });

  it("leads with the absence rather than burying it under the facts", () => {
    render(<Inspector subject={privateContext()} />);

    const review = screen.getByTestId("inspector-review");
    expect(review.firstElementChild).toBe(screen.getByTestId("inspector-read-only"));
  });

  it("states the visibility once, not again as a canonical fact", () => {
    render(<Inspector subject={privateContext()} />);

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent("private");
    // Visibility is this node's only fact row, so promoting it to the absence
    // line empties the list entirely rather than saying `private` twice.
    expect(screen.queryByTestId("symbol-facts")).not.toBeInTheDocument();
  });

  it("keeps the unchanged wording for a public symbol that simply did not move", () => {
    expect(nodeForKey(edgeCases, CONTEXT).visibility).toBe("public");
    render(<Inspector subject={nodeSubject(edgeCases, CONTEXT)} />);

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      "Unchanged context. Nothing to decide here.",
    );
    // Visibility is not what makes this one read-only, so it stays a fact.
    expect(visibleText(screen.getByTestId("symbol-facts"))).toMatch(/visibility/);
  });

  it("points a member at the declaration its decision was taken on", () => {
    render(<Inspector subject={member()} />);

    const line = screen.getByTestId("inspector-read-only");
    expect(line).toHaveTextContent("Decided on send.");
    // Not the out-of-projection wording: a member *is* covered by this review.
    expect(line).not.toHaveTextContent("Not part of the current review.");
  });

  it("falls back to the generic wording when the payload names no owner", () => {
    const node = nodeForKey(rustNip29, PARAM_RELAY);
    render(
      <Inspector subject={{ kind: "node", node: { ...node, item_id: null }, item: null }} />,
    );

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      "Decided on the declaration it belongs to.",
    );
  });

  it("leaves a reviewable symbol untouched — no absence line, decisions intact", () => {
    const renderDecisions = vi.fn(() => <button type="button">Approve</button>);
    render(<Inspector subject={nodeSubject(edgeCases, MANY)} slots={{ renderDecisions }} />);

    expect(screen.queryByTestId("inspector-read-only")).not.toBeInTheDocument();
    expect(renderDecisions).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Approve" })).toBeInTheDocument();
  });

  it("still offers notes on a symbol nobody can approve", () => {
    render(
      <Inspector
        subject={privateContext()}
        slots={{ renderNotes: (context) => <div>{context.symbolKey}</div> }}
      />,
    );

    // A note is repository state keyed by symbol key, not by review item, so it
    // is available for every symbol the reviewer can select.
    expect(screen.getByRole("tab", { name: "Notes" })).toBeInTheDocument();
  });

  it("renders no approval control on any path where there is no item", () => {
    const subjects: InspectorSubject[] = [
      privateContext(),
      member(),
      nodeSubject(edgeCases, CONTEXT),
      { kind: "symbol", symbol: outOfProjection(), item: null },
      { kind: "empty" },
    ];

    for (const subject of subjects) {
      const renderDecisions = vi.fn(() => <button type="button">Approve</button>);
      const { unmount } = render(<Inspector subject={subject} slots={{ renderDecisions }} />);

      expect(renderDecisions).not.toHaveBeenCalled();
      expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
      unmount();
    }
  });
});
