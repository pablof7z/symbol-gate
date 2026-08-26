/**
 * The one blocking screen.
 *
 * Each fixture is a real `SessionResponse` with `state: "blocked"`, one per
 * cause. The assertions that matter are the negative ones: no tree, no
 * approval control, no `Sign`. A blocked session is one the core could not
 * fully see, and anything that looks like reviewable work on this screen is an
 * invitation to approve a vocabulary nobody read.
 */

import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import type { SessionResponse } from "@/api/types";

import blockedBaseline from "../../fixtures/blocked-baseline.json";
import blockedCoverage from "../../fixtures/blocked-coverage.json";
import blockedExtraction from "../../fixtures/blocked-extraction.json";
import blockedTrustedKey from "../../fixtures/blocked-trusted-key.json";
import { BlockingState, MissingTokenState } from "./BlockingState";

type Blocked = Extract<SessionResponse, { state: "blocked" }>;

const FIXTURES: readonly [name: string, response: Blocked][] = [
  ["blocked-extraction", blockedExtraction as Blocked],
  ["blocked-coverage", blockedCoverage as Blocked],
  ["blocked-baseline", blockedBaseline as Blocked],
  ["blocked-trusted-key", blockedTrustedKey as Blocked],
];

describe.each(FIXTURES)("BlockingState — %s", (_name, response) => {
  it("states the concrete cause and the recovery command", () => {
    render(<BlockingState blocking={response.blocking} />);

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByTestId("blocking-code")).toHaveTextContent(response.blocking.code);
    expect(screen.getByText(response.blocking.message)).toBeInTheDocument();

    const remedy = response.blocking.remedy;
    expect(remedy).not.toBeNull();
    expect(screen.getByText(remedy as string)).toBeInTheDocument();
  });

  it("offers no tree, no approval control, and no Sign", () => {
    const { container } = render(<BlockingState blocking={response.blocking} />);

    expect(screen.queryByRole("tree")).toBeNull();
    expect(screen.queryByRole("treeitem")).toBeNull();
    // No control of any kind. The core's own prose may well use the word
    // "sign" — `blocked-coverage` says reviewing now would sign an incomplete
    // surface — and that sentence is the whole reason the screen exists. What
    // must not exist is something to press.
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
    expect(container.querySelectorAll("button, a, input, textarea, select")).toHaveLength(0);
  });

  it("has no accessibility violations", async () => {
    const { container } = render(<BlockingState blocking={response.blocking} />);
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe("BlockingState", () => {
  it("renders no remedy line when the core supplied none", () => {
    render(
      <BlockingState
        blocking={{ code: "policy_invalid", message: "The policy could not be read.", remedy: null }}
      />,
    );
    expect(screen.queryByText(/Recovery/)).toBeNull();
  });

  it("offers a retry only when the caller supplied one", () => {
    // Reserved for a client-side load failure. A core blocking condition is
    // fixed outside the browser, so a retry there would invite a reviewer to
    // click at a repository that has not changed.
    render(
      <BlockingState
        blocking={{ code: "transport_failure", message: "The local server did not answer.", remedy: null }}
        onRetry={() => {}}
      />,
    );
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });
});

describe("MissingTokenState", () => {
  it("says the URL the CLI printed is the only way back", () => {
    render(<MissingTokenState />);

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByText("symbol-gate review")).toBeInTheDocument();
    expect(screen.getByText(/Reopen that URL/)).toBeInTheDocument();
  });

  it("offers no retry and no way to supply a token", () => {
    // There is nothing to retry and nothing to prompt for: prompting would
    // train a reviewer to paste a process credential into a form.
    render(<MissingTokenState />);

    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(document.querySelectorAll("input, form")).toHaveLength(0);
  });

  it("has no accessibility violations", async () => {
    const { container } = render(<MissingTokenState />);
    expect(await axe(container)).toHaveNoViolations();
  });
});
