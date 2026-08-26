/**
 * What a label edit costs, and how the reviewer is told about it.
 *
 * A label edit is the cheapest-looking action in the application and one of the
 * most expensive: it rewrites the policy, regenerates the surface, kills the
 * session revision, and stops the repository verifying until it is signed. Each
 * of those is asserted here, including the exact wording, because "the surface
 * changed" is a true sentence that leaves a reviewer signing something they were
 * not told about.
 */

import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { ApiError } from "@/api/errors";
import type { LabelMutation, MutationResult, SessionResponse } from "@/api/types";

import { LABEL_EDIT_SIGNING_NOTICE, LabelEditor } from "./LabelEditor";

const KEY = "rust::pkg:demo/struct:Widget";

// The `ResizeObserver` Radix's popover needs comes from `vitest.setup.ts`.

function mutation(): MutationResult {
  return {
    schema_version: 1,
    api_version: 1,
    revision: 8,
    // A label edit replaces the projection, so there is no single row to patch.
    item: null,
    session_replaced: true,
  };
}

function session(): SessionResponse {
  return {
    state: "blocked",
    schema_version: 1,
    api_version: 1,
    blocking: { code: "policy_changed", message: "the policy changed", remedy: null },
  };
}

function api(overrides: Partial<{ setLabels: unknown; getSession: unknown }> = {}) {
  return {
    setLabels: vi.fn(async (_input: LabelMutation) => mutation()),
    getSession: vi.fn(async () => session()),
    ...overrides,
  } as {
    setLabels: ReturnType<typeof vi.fn>;
    getSession: ReturnType<typeof vi.fn>;
  };
}

async function openEditor() {
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: /edit labels/i }));
  await screen.findByRole("button", { name: /save labels/i });
  return user;
}

describe("editing", () => {
  it("submits the complete replacement label set", async () => {
    const client = api();
    render(
      <LabelEditor
        symbolKey={KEY}
        symbolName="Widget"
        labels={["public-api"]}
        sessionRevision={7}
        api={client}
      />,
    );

    const user = await openEditor();
    await user.type(screen.getByRole("textbox", { name: /add a label/i }), "security-sensitive");
    await user.click(screen.getByRole("button", { name: /^add$/i }));
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    await waitFor(() => {
      expect(client.setLabels).toHaveBeenCalledWith({
        session_revision: 7,
        symbol_key: KEY,
        values: ["public-api", "security-sensitive"],
      });
    });
  });

  it("clears the binding by sending an empty value set", async () => {
    const client = api();
    render(
      <LabelEditor
        symbolKey={KEY}
        labels={["public-api", "security-sensitive"]}
        sessionRevision={7}
        api={client}
      />,
    );

    const user = await openEditor();
    await user.click(screen.getByRole("button", { name: /clear all/i }));

    await waitFor(() => {
      expect(client.setLabels).toHaveBeenCalledWith({
        session_revision: 7,
        symbol_key: KEY,
        values: [],
      });
    });
  });

  it("removes one label without touching the others", async () => {
    const client = api();
    render(
      <LabelEditor
        symbolKey={KEY}
        labels={["public-api", "security-sensitive"]}
        sessionRevision={7}
        api={client}
      />,
    );

    const user = await openEditor();
    await user.click(screen.getByRole("button", { name: /remove label public-api/i }));
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    await waitFor(() => {
      expect(client.setLabels).toHaveBeenCalledWith({
        session_revision: 7,
        symbol_key: KEY,
        values: ["security-sensitive"],
      });
    });
  });
});

describe("consequences", () => {
  it("refetches the whole session rather than patching a row", async () => {
    const client = api();
    const onSessionRefetched = vi.fn();
    render(
      <LabelEditor
        symbolKey={KEY}
        labels={[]}
        sessionRevision={7}
        api={client}
        onSessionRefetched={onSessionRefetched}
      />,
    );

    const user = await openEditor();
    await user.type(screen.getByRole("textbox", { name: /add a label/i }), "public-api");
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    await waitFor(() => {
      expect(client.getSession).toHaveBeenCalledTimes(1);
    });
    // The replacement handed on is a whole session, not the mutation's row —
    // which is `null` after a label edit precisely so it cannot be patched in.
    expect(onSessionRefetched).toHaveBeenCalledTimes(1);
    const handed = onSessionRefetched.mock.calls[0]?.[0] as SessionResponse;
    expect(handed).toEqual(session());
    expect(await client.setLabels.mock.results[0]?.value).toMatchObject({
      session_replaced: true,
      item: null,
    });
  });

  it("tells the reviewer that the policy and the surface both need signing", async () => {
    const client = api();
    const onNotice = vi.fn();
    render(
      <LabelEditor symbolKey={KEY} labels={[]} sessionRevision={7} api={client} onNotice={onNotice} />,
    );

    const user = await openEditor();
    await user.type(screen.getByRole("textbox", { name: /add a label/i }), "public-api");
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    const notice = await screen.findByRole("status");
    expect(notice).toHaveTextContent(/policy/i);
    expect(notice).toHaveTextContent(/surface/i);
    expect(notice).toHaveTextContent(/both/i);
    expect(notice).toHaveTextContent(/one signature covers both/i);
    expect(onNotice).toHaveBeenCalledWith(LABEL_EDIT_SIGNING_NOTICE);

    // Naming only the surface would be the wrong half of the truth.
    expect(LABEL_EDIT_SIGNING_NOTICE).toMatch(/policy digest and the surface digest/i);
  });
});

describe("refusals", () => {
  it("surfaces an unknown symbol key as a concrete error, not a silent no-op", async () => {
    const client = api({
      setLabels: vi.fn(async () => {
        throw new ApiError(
          "invalid_argument",
          `${KEY} is not a symbol in the current surface, so a label on it would never apply to anything`,
          400,
        );
      }),
    });
    render(<LabelEditor symbolKey={KEY} labels={[]} sessionRevision={7} api={client} />);

    const user = await openEditor();
    await user.type(screen.getByRole("textbox", { name: /add a label/i }), "public-api");
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/is not a symbol in the current surface/i);
    expect(alert).toHaveTextContent(KEY);
    expect(client.getSession).not.toHaveBeenCalled();
  });

  it("names the dead session revision rather than showing a status code", async () => {
    const client = api({
      setLabels: vi.fn(async () => {
        throw new ApiError("session_stale", "", 409);
      }),
    });
    render(<LabelEditor symbolKey={KEY} labels={["public-api"]} sessionRevision={7} api={client} />);

    const user = await openEditor();
    await user.click(screen.getByRole("button", { name: /save labels/i }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/moved on/i);
    expect(alert).toHaveTextContent(/nothing was written/i);
    expect(alert).not.toHaveTextContent(/409/);
  });
});

describe("when the session cannot edit labels", () => {
  it("renders nothing at all, rather than a disabled control", () => {
    const client = api();
    const { container } = render(
      <LabelEditor
        symbolKey={KEY}
        labels={["public-api"]}
        sessionRevision={7}
        supported={false}
        api={client}
      />,
    );

    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});

describe("accessibility", () => {
  it("has no violations with the popover open", async () => {
    const client = api();
    const { baseElement } = render(
      <LabelEditor
        symbolKey={KEY}
        symbolName="Widget"
        labels={["public-api"]}
        sessionRevision={7}
        api={client}
      />,
    );

    await openEditor();

    expect(await axe(baseElement)).toHaveNoViolations();
  });
});
