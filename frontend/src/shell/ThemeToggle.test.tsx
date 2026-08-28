import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { ThemeToggle } from "./ThemeToggle";

describe("ThemeToggle", () => {
  it("names itself after the current theme", () => {
    render(<ThemeToggle theme="system" onChange={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Theme: system" })).toBeInTheDocument();
  });

  it("steps system → light → dark → system, one click at a time", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    const { rerender } = render(<ThemeToggle theme="system" onChange={onChange} />);
    await user.click(screen.getByRole("button"));
    expect(onChange).toHaveBeenLastCalledWith("light");

    rerender(<ThemeToggle theme="light" onChange={onChange} />);
    await user.click(screen.getByRole("button"));
    expect(onChange).toHaveBeenLastCalledWith("dark");

    rerender(<ThemeToggle theme="dark" onChange={onChange} />);
    await user.click(screen.getByRole("button"));
    expect(onChange).toHaveBeenLastCalledWith("system");
  });

  it("has exactly one control, with no accessibility violations", async () => {
    const { container } = render(<ThemeToggle theme="dark" onChange={vi.fn()} />);
    expect(screen.getAllByRole("button")).toHaveLength(1);
    expect(await axe(container)).toHaveNoViolations();
  });
});
