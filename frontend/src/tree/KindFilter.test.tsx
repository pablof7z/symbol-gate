import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import type { SymbolKind } from "@/api/types";

import { KindFilter } from "./KindFilter";

// The `ResizeObserver` Radix's popover needs comes from `vitest.setup.ts`.

const KINDS: SymbolKind[] = ["struct", "function", "method"];

/** A controlled wrapper, the way `ReviewShell` in `App.tsx` owns the state. */
function Controlled({ initial = null }: { initial?: ReadonlySet<SymbolKind> | null }) {
  const [value, setValue] = useState<ReadonlySet<SymbolKind> | null>(initial);
  return <KindFilter kinds={KINDS} value={value} onChange={setValue} />;
}

async function open() {
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: /filter by kind/i }));
  return user;
}

describe("trigger", () => {
  it("renders nothing when no kind is present", () => {
    const { container } = render(
      <KindFilter kinds={[]} value={null} onChange={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("names the trigger plainly with no filter active", () => {
    render(<KindFilter kinds={KINDS} value={null} onChange={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Filter by kind" })).toBeInTheDocument();
  });

  it("names the trigger as active once a kind is excluded, with no count", () => {
    render(
      <KindFilter kinds={KINDS} value={new Set<SymbolKind>(["struct"])} onChange={vi.fn()} />,
    );
    const trigger = screen.getByRole("button", { name: /filter active/i });
    expect(trigger).toBeInTheDocument();
    // No "N of M kinds" or any other persistent counter.
    expect(trigger.textContent ?? "").not.toMatch(/\d/);
  });

  it("does not read as active when the explicit set covers every present kind", () => {
    render(<KindFilter kinds={KINDS} value={new Set(KINDS)} onChange={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Filter by kind" })).toBeInTheDocument();
  });
});

describe("checkbox list", () => {
  it("offers one checkbox per kind, all checked by default (no filter)", async () => {
    render(<Controlled />);
    await open();
    const group = screen.getByRole("group", { name: "Symbol kinds" });
    for (const kind of KINDS) {
      const box = within(group).getByRole("checkbox", { name: kind });
      expect(box).toBeChecked();
    }
  });

  it("reflects an existing filter's checked state", async () => {
    render(<Controlled initial={new Set<SymbolKind>(["method"])} />);
    await open();
    const group = screen.getByRole("group", { name: "Symbol kinds" });
    expect(within(group).getByRole("checkbox", { name: "struct" })).not.toBeChecked();
    expect(within(group).getByRole("checkbox", { name: "function" })).not.toBeChecked();
    expect(within(group).getByRole("checkbox", { name: "method" })).toBeChecked();
  });

  it("unchecking one kind reports the remaining kinds as the new filter", async () => {
    const onChange = vi.fn();
    render(<KindFilter kinds={KINDS} value={null} onChange={onChange} />);
    const user = await open();
    await user.click(screen.getByRole("checkbox", { name: "struct" }));

    expect(onChange).toHaveBeenCalledTimes(1);
    const next = onChange.mock.calls[0]![0] as ReadonlySet<SymbolKind>;
    expect(next.has("struct")).toBe(false);
    expect(next.has("function")).toBe(true);
    expect(next.has("method")).toBe(true);
  });

  it("re-checking every kind by hand does not reintroduce a hidden row", async () => {
    render(<Controlled initial={new Set<SymbolKind>(["method"])} />);
    const user = await open();
    await user.click(screen.getByRole("checkbox", { name: "struct" }));
    await user.click(screen.getByRole("checkbox", { name: "function" }));

    const group = screen.getByRole("group", { name: "Symbol kinds" });
    for (const kind of KINDS) {
      expect(within(group).getByRole("checkbox", { name: kind })).toBeChecked();
    }
  });

  it("'All' clears the filter back to null", async () => {
    const onChange = vi.fn();
    render(
      <KindFilter kinds={KINDS} value={new Set<SymbolKind>(["struct"])} onChange={onChange} />,
    );
    const user = await open();
    await user.click(screen.getByRole("button", { name: "All" }));
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it("'None' selects an empty set, not a third state", async () => {
    const onChange = vi.fn();
    render(<KindFilter kinds={KINDS} value={null} onChange={onChange} />);
    const user = await open();
    await user.click(screen.getByRole("button", { name: "None" }));
    expect(onChange).toHaveBeenCalledWith(new Set());
  });
});

describe("popover sizing", () => {
  it("does not cap the popover to a small fixed height", async () => {
    render(<Controlled />);
    await open();
    const content = screen.getByRole("group", { name: "Symbol kinds" }).closest("[style]");
    expect(content).not.toBeNull();
    // Bounded by Radix's own measured available space, not an arbitrary
    // small constant — this is what actually fixes clipping on a long list.
    expect(content!.getAttribute("style") ?? "").toContain(
      "--radix-popover-content-available-height",
    );
  });
});

describe("accessibility", () => {
  it("has no axe violations with the popover open", async () => {
    const { container } = render(<Controlled />);
    await open();
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("hide-signed", () => {
  it("renders no 'Signed' section at all when no handler is given", async () => {
    render(<Controlled />);
    await open();
    expect(screen.queryByRole("checkbox", { name: /hide signed/i })).toBeNull();
  });

  it("reflects the hideSigned prop and reports the toggle", async () => {
    const onHideSignedChange = vi.fn();
    render(
      <KindFilter
        kinds={KINDS}
        value={null}
        onChange={vi.fn()}
        hideSigned={false}
        onHideSignedChange={onHideSignedChange}
      />,
    );
    const user = await open();
    const box = screen.getByRole("checkbox", { name: /hide signed/i });
    expect(box).not.toBeChecked();

    await user.click(box);
    expect(onHideSignedChange).toHaveBeenCalledWith(true);
  });

  it("names the trigger as active when hideSigned is true, with no other filter set", () => {
    render(
      <KindFilter
        kinds={KINDS}
        value={null}
        onChange={vi.fn()}
        hideSigned={true}
        onHideSignedChange={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: /filter active/i })).toBeInTheDocument();
  });
});
