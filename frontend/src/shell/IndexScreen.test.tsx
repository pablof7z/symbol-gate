/**
 * The index page's own behaviour: what it offers, and how it gates on login.
 *
 * The pull-request data comes from `getPulls`, mocked here — this test is about
 * the screen, not the client, which has its own tests for how the request is
 * shaped.
 */

import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "@/api/errors";
import type { PullsResponse } from "@/api/types";

import { IndexScreen } from "./IndexScreen";

const getPulls = vi.fn<() => Promise<PullsResponse>>();

vi.mock("@/api/client", () => ({
  getPulls: () => getPulls(),
}));

function pulls(...pulls: PullsResponse["pulls"]): PullsResponse {
  return { schema_version: 1, api_version: 1, pulls };
}

afterEach(() => {
  getPulls.mockReset();
});

describe("IndexScreen", () => {
  it("always offers main, which lands signatures on main", async () => {
    getPulls.mockResolvedValue(pulls());
    render(<IndexScreen />);

    const main = await screen.findByTestId("review-main");
    expect(main).toHaveAttribute("href", "/?target=main");
    expect(await screen.findByTestId("no-pulls")).toBeInTheDocument();
  });

  it("lists each open pull request as a link to its own target", async () => {
    getPulls.mockResolvedValue(
      pulls(
        { number: 7, title: "Add the query planner", author: "alice", updated_at: "2026-08-01" },
        { number: 12, title: "Widen the relay route", author: "bob", updated_at: "2026-08-20" },
      ),
    );
    render(<IndexScreen />);

    const seven = await screen.findByTestId("review-pr-7");
    expect(seven).toHaveAttribute("href", "/?pr=7");
    expect(seven).toHaveTextContent("Add the query planner");
    expect(seven).toHaveTextContent("#7");
    expect(seven).toHaveTextContent("alice");
    expect(screen.getByTestId("review-pr-12")).toHaveAttribute("href", "/?pr=12");
  });

  it("shows the login screen when the server wants a token", async () => {
    getPulls.mockRejectedValue(new ApiError("unauthorized", "sign in", 401));
    render(<IndexScreen />);

    // The login screen's own control, not a target link.
    expect(await screen.findByTestId("sign-in")).toBeInTheDocument();
    expect(screen.queryByTestId("review-main")).not.toBeInTheDocument();
  });

  it("offers a retry when the list cannot be loaded", async () => {
    getPulls.mockRejectedValue(new ApiError("io", "gone", 500));
    render(<IndexScreen />);

    expect(await screen.findByText("Try again")).toBeInTheDocument();
    // main is still not gated behind the failure — the header link stands.
    expect(screen.getByTestId("review-main")).toBeInTheDocument();
  });
});
