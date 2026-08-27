/**
 * Source-owned documentation, and the lines it must not cross.
 *
 * The interesting assertions here are negative. This component renders prose
 * and code, which is exactly the shape of the things the design forbids — a
 * source viewer, generated explanation, a `What is this?` heading — so the
 * tests that matter are the ones proving it stays documentation.
 */

import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { axe } from "vitest-axe";
import { describe, expect, it, vi } from "vitest";

import type { DocLink } from "./deps";
import { SymbolDocs } from "./SymbolDocs";

const PROSE =
  "Every field of a Nostr event feeds the same deterministic event id, so filling fields in through separate, order-dependent mutations is a common source of subtly wrong ids.";

const RESOLVED: DocLink = {
  text: "BuildError",
  target: { kind: "resolved", symbol_key: "rust::pkg:fava/mod:builder/enum:BuildError" },
};

const EXTERNAL: DocLink = {
  text: "Timestamp",
  target: { kind: "external", moniker: "nostr::types::Timestamp" },
};

const UNRESOLVED: DocLink = { text: "Whatever", target: { kind: "unresolved" } };

describe("nothing to show", () => {
  it("renders nothing at all rather than an empty section", () => {
    const { container } = render(<SymbolDocs extended={null} />);
    // A heading over nothing is the explanatory chrome this product does
    // without: absence is rendered as absence.
    expect(container).toBeEmptyDOMElement();
  });

  it("treats whitespace-only prose as no prose", () => {
    // Braces, not a bare attribute string: JSX does not process escape
    // sequences in attribute literals, so `extended="\n"` would be a literal
    // backslash and an `n` — which is not whitespace and would render.
    const { container } = render(<SymbolDocs extended={"   \n  "} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("extended prose", () => {
  it("shows what source wrote, verbatim", () => {
    render(<SymbolDocs extended={PROSE} />);
    expect(screen.getByTestId("symbol-extended-documentation")).toHaveTextContent(PROSE);
  });

  it("adds no heading, caption, or explanatory framing of its own", () => {
    render(<SymbolDocs extended={PROSE} />);

    const section = screen.getByTestId("symbol-docs");
    expect(section.querySelectorAll("h1, h2, h3, h4, h5, h6")).toHaveLength(0);
    for (const forbidden of [/what is this/i, /description/i, /documentation/i, /about/i]) {
      expect(screen.queryByText(forbidden)).toBeNull();
    }
  });

  it("renders a heading source wrote in the prose as a real heading", () => {
    // The negative test above proves the component injects no heading of its
    // own; this is the matching positive case — a heading source did write
    // should render as one, not as literal `#` characters.
    render(<SymbolDocs extended={"# Errors\n\nReturns an error if the input is invalid."} />);
    const heading = screen.getByRole("heading", { level: 1, name: "Errors" });
    expect(heading).toBeInTheDocument();
  });

  it("shows no file path, line number, or copied declaration", () => {
    // A fenced block is documentation the author wrote about the symbol, not
    // an excerpt lifted out of its implementation. The distinction is what
    // keeps this from being the source viewer the design forbids.
    const prose = `${PROSE}\n\n\`\`\`rust\nlet event = EventBuilder::new(author, Kind::TextNote)\n    .content("gm")\n    .build()?;\n\`\`\`\n`;
    render(<SymbolDocs extended={prose} />);

    const text = screen.getByTestId("symbol-docs").textContent ?? "";
    expect(text).not.toMatch(/\.rs\b/);
    expect(text).not.toMatch(/:\d+:\d+/);
    expect(text).not.toMatch(/^\s*(pub )?(struct|enum|fn|impl)\s/m);
  });
});

describe("syntax highlighting", () => {
  it("highlights a bare fenced block in the prose the same as an example", () => {
    const prose = "```\nlet x = 1;\n```";
    render(<SymbolDocs extended={prose} />);
    const code = screen.getByTestId("symbol-extended-documentation").querySelector("code");
    expect(code?.querySelector(".hljs-keyword")).toHaveTextContent("let");
    expect(code?.textContent).toBe("let x = 1;");
  });

  it("highlights a compile_fail fenced block in the prose", () => {
    const prose = "```compile_fail\nlet x = 1;\n```";
    render(<SymbolDocs extended={prose} />);
    const code = screen.getByTestId("symbol-extended-documentation").querySelector("code");
    expect(code?.querySelector(".hljs-keyword")).toHaveTextContent("let");
  });

  it("leaves a non-rust fenced block in the prose unhighlighted", () => {
    const prose = "```text\nlet x = 1;\n```";
    render(<SymbolDocs extended={prose} />);
    const code = screen.getByTestId("symbol-extended-documentation").querySelector("code");
    expect(code?.querySelector("[class^='hljs-']")).toBeNull();
    expect(code).toHaveTextContent("let x = 1;");
  });

  it("never turns prose-embedded code fence text into markup", () => {
    const raw = '"<img src=x onerror=alert(1)>"';
    const prose = "```rust\n" + raw + "\n```";
    render(<SymbolDocs extended={prose} />);
    const code = screen.getByTestId("symbol-extended-documentation").querySelector("code");
    expect(code?.querySelector("img")).toBeNull();
    expect(code).toHaveTextContent(raw);
  });
});

describe("intra-doc links", () => {
  it("offers a resolved link as a real control and follows it", async () => {
    const onNavigateToSymbol = vi.fn();
    render(
      <SymbolDocs
        extended={PROSE}
        links={[RESOLVED]}
        onNavigateToSymbol={onNavigateToSymbol}
      />,
    );

    const link = screen.getByRole("button", { name: "Go to BuildError" });
    await userEvent.click(link);
    expect(onNavigateToSymbol).toHaveBeenCalledExactlyOnceWith(
      "rust::pkg:fava/mod:builder/enum:BuildError",
    );
  });

  it("offers nothing for an external or unresolved link", () => {
    // A control that cannot go anywhere is worse than plain text; the same
    // rule already governs type references.
    render(
      <SymbolDocs
        extended={PROSE}
        links={[EXTERNAL, UNRESOLVED]}
        onNavigateToSymbol={vi.fn()}
      />,
    );
    expect(screen.queryAllByTestId("doc-link")).toHaveLength(0);
  });

  it("offers nothing when navigation is unavailable", () => {
    render(<SymbolDocs extended={PROSE} links={[RESOLVED]} />);
    expect(screen.queryAllByTestId("doc-link")).toHaveLength(0);
  });
});

describe("accessibility", () => {
  it("has no violations with prose, a fenced example, and a link", async () => {
    const prose = `${PROSE}\n\n\`\`\`rust\nlet event = EventBuilder::new(author, Kind::TextNote)\n    .content("gm")\n    .build()?;\n\`\`\`\n`;
    const { container } = render(
      <SymbolDocs extended={prose} links={[RESOLVED]} onNavigateToSymbol={vi.fn()} />,
    );
    expect(await axe(container)).toHaveNoViolations();
  });
});
