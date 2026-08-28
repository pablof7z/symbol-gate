/**
 * Signing, one declaration at a time.
 *
 * Every test here is an assertion about what the browser is *not* allowed to
 * do: sign a declaration other than the one on screen, sign anything but the
 * exact text it displayed, accumulate a sitting's worth of them behind one
 * prompt, add a ceremony that trains a reviewer to dismiss dialogs, claim an
 * approval a stored event does not establish, blur three different failures
 * into one, or let signer material reach the DOM or a log.
 *
 * The store is real. Only the transport and the extension are faked, so the
 * event a signature is requested over is the one the session actually holds
 * rather than one this file supplied.
 */

import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { ApiError } from "@/api/errors";
import { NO_EXTENSION_MESSAGE } from "@/api/nostr";
import type { SessionResponse } from "@/api/types";
import type { SessionStore } from "@/state/session";
import { createSessionStore } from "@/state/session";
import { node, readyResponse, reviewableNode, session } from "@/testing/session";

import blockedExtraction from "../../fixtures/blocked-extraction.json";
import { FAILURE_TITLE, SIGNING_LABEL, SIGNING_STATUS, SIGN_LABEL, SignButton } from "./SignButton";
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
const MODULE = "rust::mod:relay";
const RELAY_DECLARATION = "pub struct RelayUrl(String)";
const PARSE_DECLARATION = "pub fn parse(text: &str) -> Result<RelayUrl>";

/** Two signable declarations and the module they sit in. */
function surface(overrides: Partial<Parameters<typeof reviewableNode>[1]> = {}): SessionResponse {
  return readyResponse(
    session([
      node(MODULE, { kind: "module", has_children: true }),
      reviewableNode(RELAY_URL, {
        parent_key: MODULE,
        name: "RelayUrl",
        declaration: RELAY_DECLARATION,
        ...overrides,
      }),
      reviewableNode(PARSE, {
        parent_key: MODULE,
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

  describe("when it is there at all", () => {
    it("is available immediately, with nothing to choose first", async () => {
      // The reviewer read this declaration and is approving it now. There is no
      // basket to fill and no precondition to satisfy.
      const { store } = await mountStore(surface());
      render(<SignButton symbolKey={PARSE} store={store} />);

      expect(signButton()).toHaveTextContent(SIGN_LABEL);
      expect(signButton().getAttribute("aria-disabled")).toBe("false");
      expect(signButton().dataset.signState).toBe("ready");
    });

    it("is absent for a declaration a stored event already covers", async () => {
      // Re-signing text that is already covered writes a second event saying
      // exactly what the first one says. The "signature stored" line beside the
      // declaration is what stands here instead.
      const { store } = await mountStore(surface({ signed: true }));
      const { container } = render(<SignButton symbolKey={RELAY_URL} store={store} />);

      expect(container).toBeEmptyDOMElement();
    });

    it("comes back on its own when the declaration changes under the signature", async () => {
      const { store, api } = await mountStore(surface({ signed: true }));
      const { container } = render(<SignButton symbolKey={RELAY_URL} store={store} />);
      expect(container).toBeEmptyDOMElement();

      // A rescan produced different bytes, so nothing stored covers them.
      api.setSession(surface({ declaration: "pub struct RelayUrl(Url)" }));
      await store.refresh();

      await waitFor(() => {
        expect(signButton()).toBeInTheDocument();
      });
    });

    it("is absent for a symbol with nothing to sign", async () => {
      const { store } = await mountStore(surface());
      const { container } = render(<SignButton symbolKey={MODULE} store={store} />);

      expect(container).toBeEmptyDOMElement();
    });

    it("renders nothing at all on a blocking screen", async () => {
      const { store } = await mountStore(BLOCKED);
      const { container } = render(<SignButton symbolKey={PARSE} store={store} />);

      expect(container).toBeEmptyDOMElement();
    });
  });

  describe("what it signs", () => {
    it("signs the declaration under it, and no other", async () => {
      const user = userEvent.setup();
      const { store, signer, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton symbolKey={PARSE} store={store} />);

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
      render(<SignButton symbolKey={RELAY_URL} store={store} />);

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
      api.setSignResult(storedResult(1));
      render(<SignButton symbolKey={RELAY_URL} store={store} />);

      await user.click(signButton());

      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      expect(api.calls.sign[0]?.events.map((e) => e.content)).toEqual(
        signer.events.map((e) => e.content),
      );
    });

    it("prompts for one declaration, never for a sitting's worth", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton symbolKey={PARSE} store={store} />);

      await user.click(signButton());

      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      // One prompt, one event. A batch would put a single approval over
      // declarations read at different moments.
      expect(signer.batches).toHaveLength(1);
      expect(signer.batches[0]).toHaveLength(1);
      expect(api.calls.sign[0]?.events).toHaveLength(1);
    });
  });

  describe("the ceremony", () => {
    it("signs on the first click, with no confirmation in front of it", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton symbolKey={PARSE} store={store} />);

      await user.click(signButton());

      // The extension's own prompt — which shows the declaration text — is the
      // ceremony. Another `Are you sure?` trains a reviewer to dismiss dialogs.
      await waitFor(() => {
        expect(api.calls.sign).toHaveLength(1);
      });
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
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
      render(<SignButton symbolKey={PARSE} store={store} />);

      await user.click(signButton());

      await waitFor(() => {
        expect(screen.getByRole("status")).toHaveTextContent(SIGNING_STATUS);
      });
      expect(signButton()).toHaveTextContent(SIGNING_LABEL);
      expect(signButton()).toHaveAttribute("aria-busy", "true");
      release!(storedResult(1));
    });

    it("says nothing about a round it is not the subject of", async () => {
      // A prompt open on one declaration must not paint "Signing…" onto the
      // control the reviewer sees after moving on.
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      let release: ((result: ReturnType<typeof storedResult>) => void) | null = null;
      api.setSignResult(
        new Promise((resolve) => {
          release = resolve;
        }),
      );
      const { rerender } = render(<SignButton symbolKey={PARSE} store={store} />);
      await user.click(signButton());
      await waitFor(() => {
        expect(signButton()).toHaveAttribute("aria-busy", "true");
      });

      rerender(<SignButton symbolKey={RELAY_URL} store={store} />);

      expect(signButton()).toHaveAttribute("aria-busy", "false");
      // Still unavailable, because the extension takes one prompt at a time.
      expect(signButton().getAttribute("aria-disabled")).toBe("true");
      release!(storedResult(1));
    });

    it("asks for one signature however many times it is pressed", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      let release: ((result: ReturnType<typeof storedResult>) => void) | null = null;
      api.setSignResult(
        new Promise((resolve) => {
          release = resolve;
        }),
      );
      render(<SignButton symbolKey={PARSE} store={store} />);

      await user.click(signButton());
      await waitFor(() => {
        expect(signButton()).toHaveAttribute("aria-busy", "true");
      });
      await user.click(signButton());
      await user.click(signButton());

      expect(signer.batches).toHaveLength(1);
      release!(storedResult(1));
    });

    it("stays focusable while unavailable, so the reason is reachable", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(
        new Promise(() => {
          // never resolves: the extension is still prompting
        }),
      );
      render(<SignButton symbolKey={PARSE} store={store} />);
      await user.click(signButton());

      // `aria-disabled`, never `disabled`: a disabled button is not focusable,
      // which would put the announced status out of a keyboard user's reach.
      await waitFor(() => {
        expect(signButton()).toHaveAttribute("aria-disabled", "true");
      });
      expect(signButton()).not.toBeDisabled();
    });
  });

  describe("what it is allowed to claim", () => {
    it("says stored, and never approved or verified", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(
        <>
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("Signature stored");
      });
      const text = document.body.textContent ?? "";
      expect(text).toContain("symbol-gate verify");
      expect(text).not.toMatch(/\bapproved\b/i);
      expect(text).not.toMatch(/\bverified\b/i);
    });

    it("does not claim this round stored anything the repository already had", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(0));
      render(
        <>
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("was already stored");
      });
    });

    it("tells a reviewer with no extension what they actually need", async () => {
      const user = userEvent.setup();
      const { store, signer } = await mountStore(surface());
      signer.setOutcome({ kind: "unavailable" });
      render(
        <>
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain(FAILURE_TITLE.no_extension);
      });
      expect(document.body.textContent).toContain(NO_EXTENSION_MESSAGE);
    });

    it("carries the extension's own words when the reviewer declines", async () => {
      const user = userEvent.setup();
      const { store, api, signer } = await mountStore(surface());
      signer.setOutcome({ kind: "refused", message: "user rejected" });
      render(
        <>
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain("user rejected");
      });
      expect(document.body.textContent).toContain(FAILURE_TITLE.declined);
      // Nothing left the browser, and the control is still there to try again.
      expect(api.calls.sign).toHaveLength(0);
      expect(signButton()).toBeInTheDocument();
    });

    it("separates a declined prompt from a write the repository refused", async () => {
      // The reviewer did approve this one; the repository does not have it.
      // Telling them "not signed" would be false, and would send them back to
      // re-read a declaration they already judged.
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignFailure(new ApiError("io", "the repository is read-only", 500, []));
      render(
        <>
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

      await user.click(signButton());

      await waitFor(() => {
        expect(document.body.textContent).toContain(FAILURE_TITLE.write_failed);
      });
      expect(document.body.textContent).toContain("the repository is read-only");
      expect(document.body.textContent).not.toContain(FAILURE_TITLE.declined);
      expect(document.body.textContent).not.toMatch(/\bstored\b/i);
    });

    it("lets the refetched session say what is signed, not the round itself", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(storedResult(1));
      render(<SignButton symbolKey={RELAY_URL} store={store} />);
      const fetchesBefore = api.calls.getSession;

      // The server now reports the declaration as covered. The store learns
      // that by asking, never by assuming its own event was the one written.
      api.setSession(surface({ signed: true }));
      await user.click(signButton());

      await waitFor(() => {
        expect(api.calls.getSession).toBeGreaterThan(fetchesBefore);
      });
      await waitFor(() => {
        expect(screen.queryByRole("button", { name: /^Sign/ })).not.toBeInTheDocument();
      });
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
          <SignButton symbolKey={PARSE} store={store} />
          <Toaster />
        </>,
      );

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
    it("has no axe violations at rest", async () => {
      const { store } = await mountStore(surface());
      const { container } = render(<SignButton symbolKey={PARSE} store={store} />);
      expect(await axe(container)).toHaveNoViolations();
    });

    it("has no axe violations while the extension is prompting", async () => {
      const user = userEvent.setup();
      const { store, api } = await mountStore(surface());
      api.setSignResult(
        new Promise(() => {
          // never resolves
        }),
      );
      const { container } = render(<SignButton symbolKey={PARSE} store={store} />);
      await user.click(signButton());
      await waitFor(() => {
        expect(signButton()).toHaveAttribute("aria-busy", "true");
      });
      expect(await axe(container)).toHaveNoViolations();
    });
  });
});
