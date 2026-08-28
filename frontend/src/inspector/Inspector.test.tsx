import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { fixtureNodes, member, node as makeNode, reviewableNode } from "@/testing/session";

import edgeCasesJson from "../../fixtures/edge-cases.json";
import rustNip29Json from "../../fixtures/rust-nip29.json";
import { Inspector } from "./Inspector";
import type { AskSlotContext, InspectorSubject, SignSlotContext } from "./Inspector";
import { installResizeObserver, nodeForKey, visibleText } from "./testSupport";

installResizeObserver();

const edgeCases = fixtureNodes(edgeCasesJson);
const rustNip29 = fixtureNodes(rustNip29Json);

const HOST = "rust::pkg:edge-cases/mod:changes/struct:Host/method:many_changes";
const RELAY_URL = "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl";
const LONG_SUMMARY =
  "rust::pkg:edge-cases/mod:truncation/struct:RelayPublicationBudgetReconciliationStrategyForLongLivedSubscriptionsAcrossPartitionedRelaySetsWithBackpressureAndDeterministicRetryOrderingUnderPartialRelayAvailability";

/** The declaration text a reviewer would actually be asked to sign. */
const DECLARATION = "pub fn many_changes(host: &Host, budget: u32) -> Result<Report>";

/** A signable subject, from a real extractor row. */
function signable(key = HOST, overrides = {}): InspectorSubject {
  const row = nodeForKey(edgeCases, key);
  return {
    kind: "node",
    node: { ...row, reviewable: true, symbol: row.key, declaration: DECLARATION, ...overrides },
  };
}

/** The same row, as a symbol the policy leaves nothing to sign on. */
function context(key = HOST): InspectorSubject {
  const row = nodeForKey(edgeCases, key);
  return {
    kind: "node",
    node: { ...row, reviewable: false, symbol: null, declaration: null },
  };
}

describe("the declaration", () => {
  it("shows the exact text a signature would cover", () => {
    render(<Inspector subject={signable()} />);
    // Not `toHaveTextContent`, which collapses whitespace: a signature covers
    // bytes, and one changed space is a different declaration.
    expect(screen.getByTestId("declaration-text").textContent).toBe(DECLARATION);
  });

  it("renders it verbatim, newlines and indentation intact", () => {
    const text = "pub struct Host {\n    relay: RelayUrl,\n    budget: u32,\n}";
    render(<Inspector subject={signable(HOST, { declaration: text })} />);

    const block = screen.getByTestId("declaration-text");
    expect(block.textContent).toBe(text);
    // A `<pre>`, so the browser does not reflow what the renderer produced.
    expect(block.tagName).toBe("PRE");
  });

  it("shows none at all for a symbol with nothing to sign", () => {
    render(<Inspector subject={context()} />);
    expect(screen.queryByTestId("declaration")).not.toBeInTheDocument();
  });

  it("keeps the documentation outside it", () => {
    // An agent answering a question rewrites documentation. If documentation
    // were part of the signed text, every answer would invalidate the
    // signature that prompted it.
    const node = {
      ...nodeForKey(edgeCases, HOST),
      reviewable: true,
      symbol: HOST,
      declaration: DECLARATION,
      extended_documentation: "A longer explanation the agent may rewrite at any time.",
    };
    render(<Inspector subject={{ kind: "node", node }} />);

    const block = screen.getByTestId("declaration-text");
    expect(block.textContent).not.toContain("longer explanation");
    expect(visibleText(screen.getByTestId("inspector"))).toContain("longer explanation");
  });
});

describe("the place the signing control goes", () => {
  /** A stand-in for the shell's control, so the slot's contract is testable. */
  function signSlot(seen: SignSlotContext[]) {
    return (context: SignSlotContext) => {
      seen.push(context);
      return <button type="button">sign it</button>;
    };
  }

  it("renders the caller's control directly beneath the text it would cover", () => {
    render(<Inspector subject={signable()} slots={{ renderSign: signSlot([]) }} />);

    // Inside the declaration block, so what is being approved is the thing
    // immediately above the button and not something elsewhere on the page.
    const block = screen.getByTestId("declaration");
    expect(within(block).getByRole("button", { name: "sign it" })).toBeInTheDocument();
  });

  it("names the declaration on screen, and nothing about it that it invented", () => {
    const seen: SignSlotContext[] = [];
    render(<Inspector subject={signable()} slots={{ renderSign: signSlot(seen) }} />);

    expect(seen).toHaveLength(1);
    expect(seen[0]).toEqual({ symbolKey: HOST, symbol: HOST, signed: false });
  });

  it("passes the stored state through rather than acting on it", () => {
    // Whether a control appears for a declaration a stored event already
    // covers is the shell's decision. The panel reports the fact and offers
    // the place; it holds no policy about re-signing.
    const seen: SignSlotContext[] = [];
    render(
      <Inspector
        subject={signable(HOST, { signed: true })}
        slots={{ renderSign: signSlot(seen) }}
      />,
    );

    expect(seen[0]?.signed).toBe(true);
  });

  it("renders the declaration on its own when no control is offered", () => {
    render(<Inspector subject={signable()} />);
    expect(screen.getByTestId("declaration-text")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "sign it" })).not.toBeInTheDocument();
  });

  it("never calls the slot for a symbol with nothing to sign", () => {
    const seen: SignSlotContext[] = [];
    render(<Inspector subject={context()} slots={{ renderSign: signSlot(seen) }} />);
    expect(seen).toEqual([]);
  });
});

describe("what a stored event is allowed to claim", () => {
  it("says a signature is stored, and never that anything is approved", () => {
    render(<Inspector subject={signable(HOST, { signed: true })} />);

    expect(screen.getByTestId("declaration-signed")).toHaveTextContent("signature stored");
    expect(visibleText(screen.getByTestId("inspector"))).not.toMatch(/approved|verified/i);
  });

  it("says nothing at all when no event covers the declaration", () => {
    render(<Inspector subject={signable()} />);
    expect(screen.queryByTestId("declaration-signed")).not.toBeInTheDocument();
  });

  it("exposes the claim as data too, so the shell cannot restate it wrongly", () => {
    render(<Inspector subject={signable(HOST, { signed: true })} />);
    expect(screen.getByTestId("inspector").dataset.signed).toBe("true");
  });
});

describe("the question channel", () => {
  function askContexts(subject: InspectorSubject): AskSlotContext[] {
    const seen: AskSlotContext[] = [];
    render(
      <Inspector
        subject={subject}
        slots={{
          renderAsk: (context) => {
            seen.push(context);
            return <div data-testid="ask">ask about {context.symbolName}</div>;
          },
        }}
      />,
    );
    return seen;
  }

  it("hands the form the readable symbol path, which is what an event is tagged with", () => {
    const seen = askContexts(signable());
    expect(seen).toHaveLength(1);
    expect(seen[0]?.symbol).toBe(HOST);
    expect(seen[0]?.symbolName).toBe("many_changes");
  });

  it("hands the form the open question when one has been asked", () => {
    const seen = askContexts(signable(HOST, { question: "why not `apply`?" }));
    expect(seen[0]?.question).toBe("why not `apply`?");
  });

  it("shows the agent's answer as prose on the symbol", () => {
    render(<Inspector subject={signable(HOST, { note: "`apply` is taken by the trait." })} />);
    expect(screen.getByTestId("symbol-note")).toHaveTextContent("`apply` is taken by the trait.");
  });

  it("offers no form on a symbol with no path to address a question to", () => {
    const seen = askContexts(context());
    expect(seen).toHaveLength(0);
    expect(screen.queryByTestId("ask")).not.toBeInTheDocument();
  });

  it("offers no form on a member, which is signed with its owner", () => {
    const owner = nodeForKey(rustNip29, RELAY_URL);
    const seen = askContexts({
      kind: "member",
      member: member(`${owner.key}/field:host`, { name: "host", kind: "field" }),
      owner,
    });
    expect(seen).toHaveLength(0);
  });
});

describe("what it shows", () => {
  it("shows the short name, subtle kind, summary and labels", () => {
    const node = {
      ...nodeForKey(edgeCases, HOST),
      labels: ["public-api"],
      summary: "Applies a change to a host.",
    };
    render(<Inspector subject={{ kind: "node", node }} />);

    expect(screen.getByTestId("symbol-name")).toHaveTextContent("many_changes");
    expect(screen.getByTestId("symbol-kind")).toHaveTextContent("method");
    expect(screen.getByTestId("symbol-summary")).toHaveTextContent("Applies a change to a host.");
    expect(within(screen.getByTestId("symbol-labels")).getByText("public-api")).toBeInTheDocument();
  });

  it("shows the complete summary the tree truncated", () => {
    const node = nodeForKey(edgeCases, LONG_SUMMARY);
    expect(node.summary!.length).toBeGreaterThan(200);
    render(<Inspector subject={{ kind: "node", node }} />);

    const summary = screen.getByTestId("symbol-summary");
    expect(summary.textContent).toBe(node.summary);
    expect(summary.className).not.toMatch(/truncate|line-clamp/);
  });

  it("shows the parts of the declaration, which have no row of their own", () => {
    const node = reviewableNode("rust::fn:parse", {
      members: [
        member("rust::fn:parse/param:text", { name: "text", summary: "What to parse." }),
      ],
    });
    render(<Inspector subject={{ kind: "node", node }} />);

    expect(screen.getByTestId("symbol-member")).toHaveTextContent("text");
    expect(screen.getByTestId("symbol-member")).toHaveTextContent("What to parse.");
  });

  it("shows the facts the row and the declaration block cannot carry", () => {
    const node = reviewableNode("rust::fn:parse", {
      visibility: "protected",
      shape: {
        form: "callable",
        modifiers: ["async", "unsafe"],
        bounds: ["Send"],
        default_value: "0",
      },
    });
    render(<Inspector subject={{ kind: "node", node }} />);

    const facts = visibleText(screen.getByTestId("symbol-facts"));
    expect(facts).toContain("protected");
    expect(facts).toContain("async unsafe");
    expect(facts).toContain("Send");
    expect(facts).toContain("0");
  });
});

describe("the prohibitions", () => {
  function panelText(subject: InspectorSubject = signable()): string {
    render(
      <Inspector subject={subject} slots={{ renderAsk: () => <div>question form</div> }} />,
    );
    return visibleText(screen.getByTestId("inspector"));
  }

  it("shows no source path", () => {
    const text = panelText();
    expect(text).not.toContain(".symbol-gate");
    expect(text).not.toMatch(/\.(rs|ts|tsx|py|go|java)\b/);
  });

  it("shows no line number", () => {
    const text = panelText();
    expect(text).not.toMatch(/\bline\s*\d+/i);
    expect(text).not.toMatch(/\b\d+:\d+\b/);
  });

  it("shows no source block outside the declaration itself", () => {
    // The declaration is the one place a language declaration appears, and it
    // is there because it is the thing being signed. Nothing else in the panel
    // may carry one.
    const braced = "pub struct Host {\n    relay: RelayUrl,\n}";
    render(<Inspector subject={signable(HOST, { declaration: braced })} />);

    const panel = screen.getByTestId("inspector").cloneNode(true) as Element;
    for (const injected of panel.querySelectorAll("style, script, [data-testid='declaration']")) {
      injected.remove();
    }
    const text = panel.textContent ?? "";
    expect(text).not.toContain("{");
    expect(text).not.toMatch(/\b(pub\s+)?(enum|struct|trait|impl)\s+\w+/);
  });

  it("shows no `What is this?` heading, and no heading above the summary", () => {
    render(<Inspector subject={signable(HOST, { summary: "Applies a change." })} />);
    expect(screen.queryByText(/what is this/i)).not.toBeInTheDocument();

    const summary = screen.getByTestId("symbol-summary");
    expect(summary.previousElementSibling?.tagName).not.toMatch(/^H[1-6]$/);

    // The first heading is the symbol's own name; every other one labels a
    // real section — the declaration, its parts, the answer — rather than
    // explaining what the reviewer is looking at.
    const headings = screen.getAllByRole("heading");
    expect(headings[0]).toHaveTextContent("many_changes");
    for (const heading of headings.slice(1)) {
      expect(["Declaration", "Parts", "Parameters", "Answer"]).toContain(
        heading.textContent,
      );
    }
  });

  it("does not repeat the full qualified path when the tree shows the ancestors", () => {
    const text = panelText({ kind: "node", node: nodeForKey(edgeCases, HOST) });
    expect(text).not.toContain(HOST);
    expect(text).not.toContain("rust::pkg:edge-cases");
    expect(screen.queryByTestId("symbol-owner")).not.toBeInTheDocument();
  });

  it("exposes no generated rationale, importance score or related-symbols section", () => {
    const text = panelText();
    expect(text).not.toMatch(/why|rationale|importance|risk|impact|related|nearby|similar/i);
  });

  it("names no symbol other than the one it is describing", () => {
    render(<Inspector subject={signable()} />);
    const text = visibleText(screen.getByTestId("inspector"));
    for (const other of edgeCases.filter((n) => n.key !== HOST).slice(0, 40)) {
      expect(text).not.toContain(other.key);
    }
  });
});

describe("states", () => {
  it("renders a quiet empty state when the cursor is nowhere", () => {
    render(<Inspector subject={{ kind: "empty" }} />);
    expect(screen.getByTestId("inspector").dataset.state).toBe("empty");
    expect(screen.getByTestId("inspector-empty")).toHaveTextContent("Select a symbol.");
    expect(screen.queryAllByRole("button")).toHaveLength(0);
  });

  it("offers a way back when the reviewer followed a type reference", async () => {
    const user = userEvent.setup();
    const onNavigateBack = vi.fn();
    render(<Inspector subject={signable()} onNavigateBack={onNavigateBack} />);

    await user.click(screen.getByTestId("inspector-back"));
    expect(onNavigateBack).toHaveBeenCalled();
  });

  it("offers no way back when there is nowhere to go", () => {
    render(<Inspector subject={signable()} />);
    expect(screen.queryByTestId("inspector-back")).not.toBeInTheDocument();
  });
});

describe("why a symbol has nothing to sign", () => {
  it("points a member at the declaration it is part of", () => {
    const owner = nodeForKey(rustNip29, RELAY_URL);
    render(
      <Inspector
        subject={{
          kind: "member",
          member: member(`${owner.key}/field:host`, { name: "host", kind: "field" }),
          owner,
        }}
      />,
    );

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      `Part of ${owner.name}. Signed with it.`,
    );
  });

  it("says a private symbol is not up for review, and says so by visibility", () => {
    const node = makeNode("rust::fn:hidden", { visibility: "private" });
    render(<Inspector subject={{ kind: "node", node }} />);

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      "Not up for review. Declared private.",
    );
  });

  it("states the visibility once, not again as a fact row", () => {
    const node = makeNode("rust::fn:hidden", { visibility: "private" });
    render(<Inspector subject={{ kind: "node", node }} />);

    const facts = screen.queryByTestId("symbol-facts");
    if (facts !== null) expect(visibleText(facts)).not.toMatch(/visibility/);
  });

  it("names the policy for a public symbol it excludes", () => {
    const node = makeNode("rust::fn:excluded", { visibility: "public" });
    render(<Inspector subject={{ kind: "node", node }} />);

    expect(screen.getByTestId("inspector-read-only")).toHaveTextContent(
      "Not up for review. The policy excludes it.",
    );
  });

  it("leads with the absence rather than burying it under the facts", () => {
    const node = makeNode("rust::fn:hidden", {
      visibility: "private",
      shape: { form: "callable", modifiers: ["async"], bounds: [] },
    });
    render(<Inspector subject={{ kind: "node", node }} />);

    const absence = screen.getByTestId("inspector-read-only");
    const facts = screen.getByTestId("symbol-facts");
    expect(
      absence.compareDocumentPosition(facts) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("says nothing of the sort on a symbol that can be signed", () => {
    render(<Inspector subject={signable()} />);
    expect(screen.queryByTestId("inspector-read-only")).not.toBeInTheDocument();
    expect(screen.getByTestId("inspector").dataset.reviewable).toBe("true");
  });
});
