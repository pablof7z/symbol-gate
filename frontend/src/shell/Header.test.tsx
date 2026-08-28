/**
 * The header contains three things and nothing else.
 *
 * The absence assertions are the point of this file. Every persistent global
 * counter this product has ever been asked for would land here, so the header
 * is tested for what it must never grow: totals, progress, status prose, a
 * feed, a sidebar, breadcrumbs, a keyboard cheat-sheet.
 */

import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import { Header, SEARCH_TRIGGER_LABEL } from "./Header";

/** Anything that reads as a persistent global total or a progress report. */
const DASHBOARD_PROSE =
  /\b\d+\s*(pending|approved|rejected|changed|remaining|of\s+\d+)\b|\bprogress\b|\b\d+\s*%|\b\d+\s*\/\s*\d+\b/i;

function renderHeader() {
  return render(<Header displayName="nostr-mesh-protocol" onOpenSearch={() => {}} />);
}

describe("Header", () => {
  it("shows the repository display name and a search trigger", () => {
    renderHeader();

    expect(screen.getByRole("heading", { name: "nostr-mesh-protocol" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: SEARCH_TRIGGER_LABEL })).toBeInTheDocument();
  });

  it("has exactly one control of its own, and signing is not it", () => {
    renderHeader();

    // `Sign` lives at the foot of the application: review is one decision per
    // symbol, and signing is the act that follows all of them. Above the tree
    // it competed for attention while being the one control not yet usable.
    const banner = screen.getByRole("banner");
    expect(banner.querySelectorAll("button")).toHaveLength(1);
    expect(screen.queryByRole("button", { name: /sign/i })).toBeNull();
    expect(banner.querySelectorAll("nav, ol, ul, table, aside")).toHaveLength(0);
  });

  it("renders no total, no progress, and no status prose", () => {
    renderHeader();

    const text = screen.getByRole("banner").textContent ?? "";
    expect(text).not.toMatch(DASHBOARD_PROSE);

    for (const word of ["pending", "approved", "rejected", "items", "complete", "status"]) {
      expect(screen.queryByText(new RegExp(`\\b${word}\\b`, "i"))).toBeNull();
    }
  });

  it("shows no keyboard cheat-sheet, only a shortcut hint on the control itself", () => {
    renderHeader();

    // One `aria-keyshortcuts`, on the search trigger. Discoverability comes
    // from the control, never from a permanently displayed key list.
    const banner = screen.getByRole("banner");
    expect(banner.querySelectorAll("[aria-keyshortcuts]")).toHaveLength(1);
    expect(screen.getByRole("button", { name: SEARCH_TRIGGER_LABEL })).toHaveAttribute(
      "aria-keyshortcuts",
      "/",
    );
    expect(banner.textContent ?? "").not.toContain("/");
  });

  it("does not display a repository path", () => {
    // `display_name` is the root directory's file name. A header that rendered
    // a path would be the first file path in a product that shows none.
    renderHeader();
    expect(screen.getByRole("banner").textContent ?? "").not.toMatch(/[/\\]/);
  });

  it("has no accessibility violations", async () => {
    const { container } = renderHeader();
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("with a filter", () => {
  it("places the filter immediately to the left of search, not in a row of its own", () => {
    render(
      <Header
        displayName="nostr-mesh-protocol"
        onOpenSearch={() => {}}
        filter={<button type="button">Filter by kind</button>}
      />,
    );

    const banner = screen.getByRole("banner");
    const buttons = banner.querySelectorAll("button");
    expect(buttons).toHaveLength(2);
    expect(buttons[0]).toHaveTextContent("Filter by kind");
    expect(buttons[1]).toHaveAccessibleName(SEARCH_TRIGGER_LABEL);
  });
});

describe("with a theme toggle", () => {
  it("places it between the filter and search", () => {
    render(
      <Header
        displayName="nostr-mesh-protocol"
        onOpenSearch={() => {}}
        filter={<button type="button">Filter by kind</button>}
        themeToggle={<button type="button">Theme: system</button>}
      />,
    );

    const banner = screen.getByRole("banner");
    const buttons = banner.querySelectorAll("button");
    expect(buttons).toHaveLength(3);
    expect(buttons[0]).toHaveTextContent("Filter by kind");
    expect(buttons[1]).toHaveTextContent("Theme: system");
    expect(buttons[2]).toHaveAccessibleName(SEARCH_TRIGGER_LABEL);
  });
});
