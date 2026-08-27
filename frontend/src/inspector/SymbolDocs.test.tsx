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

import type { DocExample, DocLink } from "./deps";
import { SymbolDocs } from "./SymbolDocs";

const PROSE =
  "Every field of a Nostr event feeds the same deterministic event id, so filling fields in through separate, order-dependent mutations is a common source of subtly wrong ids.";

const EXAMPLE: DocExample = {
  info_string: "rust",
  code: 'let event = EventBuilder::new(author, Kind::TextNote)\n    .content("gm")\n    .build()?;\n',
};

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
    const { container } = render(<SymbolDocs extended={null} examples={[]} />);
    // A heading over nothing is the explanatory chrome this product does
    // without: absence is rendered as absence.
    expect(container).toBeEmptyDOMElement();
  });

  it("treats whitespace-only prose as no prose", () => {
    // Braces, not a bare attribute string: JSX does not process escape
    // sequences in attribute literals, so `extended="\n"` would be a literal
    // backslash and an `n` — which is not whitespace and would render.
    const { container } = render(<SymbolDocs extended={"   \n  "} examples={[]} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("extended prose", () => {
  it("shows what source wrote, verbatim", () => {
    render(<SymbolDocs extended={PROSE} examples={[]} />);
    expect(screen.getByTestId("symbol-extended-documentation")).toHaveTextContent(PROSE);
  });

  it("adds no heading, caption, or explanatory framing of its own", () => {
    render(<SymbolDocs extended={PROSE} examples={[]} />);

    const section = screen.getByTestId("symbol-docs");
    expect(section.querySelectorAll("h1, h2, h3, h4, h5, h6")).toHaveLength(0);
    for (const forbidden of [/what is this/i, /description/i, /documentation/i, /about/i]) {
      expect(screen.queryByText(forbidden)).toBeNull();
    }
  });
});

describe("examples", () => {
  it("shows the fenced block the author wrote", () => {
    render(<SymbolDocs extended={null} examples={[EXAMPLE]} />);
    expect(screen.getByTestId("symbol-example")).toHaveTextContent("EventBuilder::new");
  });

  it("keeps the info string, because it changes what the example claims", () => {
    // `no_run` and `ignore` mean the example is not asserted to work. Dropping
    // them would present an unverified example as a verified one.
    render(<SymbolDocs extended={null} examples={[{ info_string: "no_run", code: "x" }]} />);
    expect(screen.getByTestId("symbol-example")).toHaveAttribute("data-info-string", "no_run");
    expect(screen.getByText("no_run")).toBeInTheDocument();
  });

  it("renders examples in source order", () => {
    render(
      <SymbolDocs
        extended={null}
        examples={[
          { info_string: "rust", code: "first" },
          { info_string: "rust", code: "second" },
        ]}
      />,
    );
    const rendered = screen.getAllByTestId("symbol-example");
    expect(rendered[0]).toHaveTextContent("first");
    expect(rendered[1]).toHaveTextContent("second");
  });

  it("shows no file path, line number, or copied declaration", () => {
    // An example is documentation the author wrote about the symbol, not an
    // excerpt lifted out of its implementation. The distinction is what keeps
    // this from being the source viewer the design forbids.
    render(<SymbolDocs extended={PROSE} examples={[EXAMPLE]} />);

    const text = screen.getByTestId("symbol-docs").textContent ?? "";
    expect(text).not.toMatch(/\.rs\b/);
    expect(text).not.toMatch(/:\d+:\d+/);
    expect(text).not.toMatch(/^\s*(pub )?(struct|enum|fn|impl)\s/m);
  });
});

describe("syntax highlighting", () => {
  it("highlights a rust example without changing what it says", () => {
    render(<SymbolDocs extended={null} examples={[EXAMPLE]} />);
    const code = screen.getByTestId("symbol-example").querySelector("code");
    expect(code?.querySelector(".hljs-keyword")).toHaveTextContent("let");
    expect(code?.textContent).toBe(EXAMPLE.code);
  });

  it("treats a bare fence and rustdoc directives as rust", () => {
    for (const info_string of ["", "rust", "no_run", "rust,no_run"]) {
      const { unmount } = render(
        <SymbolDocs extended={null} examples={[{ info_string, code: "let x = 1;" }]} />,
      );
      const code = screen.getByTestId("symbol-example").querySelector("code");
      expect(code?.querySelector(".hljs-keyword")).toHaveTextContent("let");
      unmount();
    }
  });

  it("leaves a fence naming another language unhighlighted", () => {
    render(<SymbolDocs extended={null} examples={[{ info_string: "text", code: "let x = 1;" }]} />);
    const code = screen.getByTestId("symbol-example").querySelector("code");
    expect(code?.querySelector("[class^='hljs-']")).toBeNull();
    expect(code).toHaveTextContent("let x = 1;");
  });

  it("never turns example text into markup", () => {
    // The escaped source could itself claim to be an element; the assertion
    // is that highlighting only ever adds hljs-* spans around escaped text.
    const code = '"<img src=x onerror=alert(1)>"';
    render(<SymbolDocs extended={null} examples={[{ info_string: "rust", code }]} />);
    const el = screen.getByTestId("symbol-example").querySelector("code");
    expect(el?.querySelector("img")).toBeNull();
    expect(el).toHaveTextContent(code);
  });
});

describe("intra-doc links", () => {
  it("offers a resolved link as a real control and follows it", async () => {
    const onNavigateToSymbol = vi.fn();
    render(
      <SymbolDocs
        extended={PROSE}
        examples={[]}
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
        examples={[]}
        links={[EXTERNAL, UNRESOLVED]}
        onNavigateToSymbol={vi.fn()}
      />,
    );
    expect(screen.queryAllByTestId("doc-link")).toHaveLength(0);
  });

  it("offers nothing when navigation is unavailable", () => {
    render(<SymbolDocs extended={PROSE} examples={[]} links={[RESOLVED]} />);
    expect(screen.queryAllByTestId("doc-link")).toHaveLength(0);
  });
});

describe("accessibility", () => {
  it("has no violations with prose, an example, and a link", async () => {
    const { container } = render(
      <SymbolDocs
        extended={PROSE}
        examples={[EXAMPLE]}
        links={[RESOLVED]}
        onNavigateToSymbol={vi.fn()}
      />,
    );
    expect(await axe(container)).toHaveNoViolations();
  });
});
