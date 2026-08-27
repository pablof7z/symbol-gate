/**
 * Signing.
 *
 * Every test here is an assertion about what the browser is *not* allowed to
 * do: sign something the reviewer did not choose, sign anything other than the
 * exact declaration text it displayed, add a ceremony that trains a reviewer to
 * dismiss dialogs, claim an approval a stored event does not establish, or let
 * signer material reach the DOM or a log.
 *
 * The store is real. Only the transport and the extension are faked, so the
 * events a signature is requested over are the ones the session actually holds
 * rather than ones this file supplied.
 */

import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { ApiError } from "@/api/errors";
import type { SessionResponse } from "@/api/types";
import type { SessionStore } from "@/state/session";
import { createSessionStore } from "@/state/session";
import { node, readyResponse, reviewableNode, session } from "@/testing/session";

import blockedExtraction from "../../fixtures/blocked-extraction.json";
import { NOTHING_SELECTED, SIGNING_STATUS, SIGN_LABEL, SignButton } from "./SignButton";
import { Toaster } from "./Toaster";
import {
  createFakeEventStream,
  createFakeReviewApi,
  createFakeSigner,
  installPopperEnvironment,
  storedResult,
} from "./testSupport";
import type { FakeReviewApi, FakeSigner } from "./testSupport";

const BLOCKED = blockedExtraction as SessionResponse;

const RELAY_URL = "rust::mod:relay/struct:RelayUrl";
const PARSE = "rust::mod:relay/fn:parse";
const RELAY_DECLARATION = "pub struct RelayUrl(String)";
const PARSE_DECLARATION = "pub fn parse(text: &str) -> Result<RelayUrl>";

/** Two signable declarations and the module they sit in. */
function surface(): SessionResponse {
  return readyResponse(
    session([
      node("rust::mod:relay", { kind: "module", has_children: true }),
      reviewableNode(RELAY_URL, {
        parent_key: "rust::mod:relay",
        name: "RelayUrl",
        declaration: RELAY_DECLARATION,
      }),
      reviewableNode(PARSE, {
        parent_key: "rust::mod:relay",
        name: "parse",
        declaration: PARSE_DECLARATION,
      }),
    ]),
  );
}

/** Values that must never appear in the DOM or in any logged argument. */
const FORBIDDEN = ["BEGIN OPENSSH PRIVATE KEY", "-----BEGIN", "nsec1", "/Users/", "id_ed25519"];

interface Harness {
  store: SessionStore;
  api: FakeReviewApi;
  stream: ReturnType<typeof createFakeEventStream>;
  signer: FakeSigner;
}

/** A started store in the `ready` phase, holding `response`. */
async function mountStore(response: SessionResponse): Promise<Harness> {
  const api = createFakeReviewApi(response);
  const stream = createFakeEventStream();
  // Every signing test needs a stand-in for the reviewer's extension: jsdom has
  // no `window.nostr`, and without one every attempt would stop at "no
  // extension" before it reached anything this file is about.
  const signer = createFakeSigner();
  const store = createSessionStore({ api, subscribe: stream.subscribe, sign: signer.sign });
  store.start();
  await waitFor(() => {
    expect(store.getState().phase.kind).not.toBe("loading");
  });
  return { store, api, stream, signer };
}

function signButton(): HTMLElement {
  return screen.getByRole("button", { name: /^Sign/ });
}

beforeAll(() => {
  installPopperEnvironment();
});

describe("SignButton", () => {
  let logs: unknown[][];

  beforeEach(() => {
    // Every console channel, so "no signer material in any logged value" is a
    // claim about the whole surface rather than about `console.log` alone.
    logs = [];
    for (const channel of ["log", "info", "warn", "error", "debug"] as const) {
      vi.spyOn(console, channel).mockImplementation((...args: unknown[]) => {
        logs.push(args);
      });
    }
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  describe("what makes it available", () => {
    it("is inert until the reviewer has chosen something to sign", async () => {
      const { store } = await mountStore(surface());
      render(<SignButton store={store} />);

      expect(signButton().getAttribute("aria-disabled")).toBe("true");
      expect(signButton().dataset.signState).toBe("blocked");
    });

    it("says why, rather than leaving an unexplained dead control", async () => {
      const { store } = await mountStore(surface());
      render(<SignButton store={store} />);

      expect(screen.getByRole("status")).toHaveTextContent(NOTHING_SELECTED);
    });

    it("becomes available the moment one declaration is chosen", async () => {
      const { store } = await mountStore(surface());
      render(<SignButton store={store} />);

      store.toggleSelected(PARSE);

      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });
      expect(signButton().dataset.signState).toBe("ready");
    });

    it("counts what would be signed, so the number is never a surprise", async () => {
      const { store } = await mountStore(surface());
      render(<SignButton store={store} />);

      store.setSelected([RELAY_URL, PARSE]);

      await waitFor(() => {
        expect(signButton()).toHaveTextContent(`${SIGN_LABEL} (2)`);
      });
    });

    it("stays focusable while unavailable, so the reason is reachable", async () => {
      const { store } = await mountStore(surface());
      render(<SignButton store={store} />);

      // `aria-disabled`, never `disabled`: a disabled button is not focusable,
      // which would put the reason out of a keyboard user's reach.
      expect(signButton()).not.toBeDisabled();
      expect(signButton()).toHaveAttribute("aria-disabled", "true");
    });

    it("renders nothing at all on a blocking screen", async () => {
      const { store } = await mountStore(BLOCKED);
      const { container } = render(<SignButton store={store} />);

      expect(container).toBeEmptyDOMElement();
    });
  });

  describe("what it signs", () => {
    it("signs exactly the declarations the reviewer chose", async () => {
      const user = userEvent.setup();
      const { store, signer, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton store={store} />);
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(signer.batches).toHaveLength(1);
      });
      expect(signer.events.map((e) => e.content)).toEqual([PARSE_DECLARATION]);
    });

    it("hands the extension the declaration text, not a digest of it", async () => {
      const user = userEvent.setup();
      const { store, signer, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton store={store} />);
      store.toggleSelected(RELAY_URL);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(signer.events).toHaveLength(1);
      });
      // The reviewer's extension shows the reviewer this string. It has to be
      // the declaration itself, or the prompt is a hash they cannot read.
      expect(signer.events[0]?.content).toBe(RELAY_DECLARATION);
      expect(signer.events[0]?.tags).toEqual([["symbol", RELAY_URL]]);
    });

    it("posts exactly what the extension returned", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      api.setSignResult(storedResult(2));
      render(<SignButton store={store} />);
      store.setSelected([RELAY_URL, PARSE]);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      expect(api.calls.sign[0]?.events.map((e) => e.content)).toEqual(
        signer.events.map((e) => e.content),
      );
    });

    it("prompts once, not once per declaration", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      api.setSignResult(storedResult(2));
      render(<SignButton store={store} />);
      store.setSelected([RELAY_URL, PARSE]);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      // One batch handed over, two events inside it. Batching exists only so
      // the extension is invoked once; each event still stands alone.
      expect(signer.batches).toHaveLength(1);
      expect(signer.batches[0]).toHaveLength(2);
    });
  });

  describe("the ceremony", () => {
    it("signs on the first click, with no confirmation in front of it", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton store={store} />);
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      // The explicit selection plus the extension's own prompt — which shows
      // the declaration text — is the ceremony. Another `Are you sure?` trains
      // a reviewer to dismiss dialogs.
      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    it("issues no request at all when nothing is chosen", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      render(<SignButton store={store} />);
      const before = api.totalCalls();

      await user.click(signButton());

      expect(api.calls.sign).toHaveLength(0);
      expect(signer.batches).toHaveLength(0);
      expect(api.totalCalls()).toBe(before);
    });

    it("announces progress without blocking the rest of the page", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      let release: ((result: ReturnType<typeof storedResult>) => void) | null = null;
      api.setSignResult(
        new Promise((resolve) => {
          release = resolve;
        }),
      );
      render(<SignButton store={store} />);
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(screen.getByRole("status")).toHaveTextContent(SIGNING_STATUS);
      });
      expect(signButton()).toHaveAttribute("aria-busy", "true");
      release!(storedResult(1));
    });
  });

  describe("what it is allowed to claim", () => {
    it("says stored, and never approved or verified", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(
        <>
          <SignButton store={store} />
          <Toaster />
        </>,
      );
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("Stored 1");
      });
      const text = document.body.textContent ?? "";
      expect(text).toContain("symbol-gate verify");
      expect(text).not.toMatch(/\bapproved\b/i);
      expect(text).not.toMatch(/\bverified\b/i);
    });

    it("reports a partial round as partial, naming what did land", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(
        <>
          <SignButton store={store} />
          <Toaster />
        </>,
      );
      store.setSelected([RELAY_URL, PARSE]);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });
      signer.setOutcome({
        kind: "partial",
        events: [
          {
            kind: 29999,
            created_at: 1,
            tags: [["symbol", RELAY_URL]],
            content: RELAY_DECLARATION,
            id: "a".repeat(64),
            pubkey: "b".repeat(64),
            sig: "c".repeat(128),
          },
        ],
        message: "user rejected",
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("Stored 1 of 2");
      });
      expect(document.body.textContent).toContain("user rejected");
    });

    it("claims nothing when the write failed", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignFailure(new ApiError("io", "the repository is read-only", 500, []));
      render(
        <>
          <SignButton store={store} />
          <Toaster />
        </>,
      );
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("Nothing was signed");
      });
      expect(document.body.textContent).toContain("the repository is read-only");
      expect(document.body.textContent).not.toMatch(/\bstored\b/i);
    });

    it("carries the extension's own words when the reviewer declines", async () => {
      const user = userEvent.setup();
      const { store, signer } = await mountStore(surface());
      signer.setOutcome({ kind: "refused", message: "user rejected" });
      render(
        <>
          <SignButton store={store} />
          <Toaster />
        </>,
      );
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("user rejected");
      });
      // The choice survives, so the reviewer can try again without re-picking.
      expect([...store.getState().selected]).toEqual([PARSE]);
    });
  });

  describe("what never reaches the page", () => {
    it("puts no signer material in the DOM or in any log", async () => {
      const user = userEvent.setup();
      const { store, signer } = await mountStore(surface());
      signer.setOutcome({
        kind: "refused",
        message: "The signer reported: operation cancelled by the user.",
      });
      render(
        <>
          <SignButton store={store} />
          <Toaster />
        </>,
      );
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });

      await user.click(signButton());
      await waitFor(() => {
        expect(document.body.textContent).toContain("operation cancelled");
      });

      const text = document.body.textContent ?? "";
      const logged = JSON.stringify(logs);
      for (const secret of FORBIDDEN) {
        expect(text).not.toContain(secret);
        expect(logged).not.toContain(secret);
      }
    });
  });

  describe("accessibility", () => {
    it("has no axe violations while unavailable", async () => {
      const { store } = await mountStore(surface());
      const { container } = render(<SignButton store={store} />);
      expect(await axe(container)).toHaveNoViolations();
    });

    it("has no axe violations once a declaration is chosen", async () => {
      const { store } = await mountStore(surface());
      const { container } = render(<SignButton store={store} />);
      store.toggleSelected(PARSE);
      await waitFor(() => {
        expect(signButton().getAttribute("aria-disabled")).toBe("false");
      });
      expect(await axe(container)).toHaveNoViolations();
    });
  });
});
