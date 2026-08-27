/**
 * Signing.
 *
 * Every test here is an assertion about what the browser is *not* allowed to
 * do: decide readiness for itself, sign a revision it did not display, add a
 * ceremony to an ordinary reviewed change, skip the baseline's one
 * confirmation, claim evidence a failed signer never produced, or let signer
 * material reach the DOM or a log.
 *
 * The store is real. Only the transport is faked, so the `session_revision` a
 * signature is requested for is the one the session actually holds rather than
 * one this file supplied.
 */

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { axe } from "vitest-axe";

import { ApiError } from "@/api/errors";
import type { SessionResponse, SessionView, SignResult } from "@/api/types";
import type { SessionStore } from "@/state/session";
import { createSessionStore } from "@/state/session";

import blockedExtraction from "../../fixtures/blocked-extraction.json";
import policyOnlyChange from "../../fixtures/policy-only-change.json";
import readyToSign from "../../fixtures/ready-to-sign.json";
import rustBaseline from "../../fixtures/rust-baseline.json";
import rustNip29 from "../../fixtures/rust-nip29.json";
import {
  BASELINE_CONFIRMATION,
  CONFIRM_LABEL,
  POLICY_CONFIRMATION,
  SIGNING_STATUS,
  SIGN_BASELINE_LABEL,
  SIGN_LABEL,
  SignButton,
} from "./SignButton";
import { Toaster } from "./Toaster";
import {
  createFakeEventStream,
  createFakeReviewApi,
  createFakeSigner,
  installPopperEnvironment,
} from "./testSupport";
import type { FakeReviewApi, FakeSigner } from "./testSupport";

const READY = readyToSign as SessionResponse;
const NOT_READY = rustNip29 as SessionResponse;
const BASELINE = rustBaseline as SessionResponse;
const POLICY_CHANGED = policyOnlyChange as SessionResponse;
const BLOCKED = blockedExtraction as SessionResponse;

/**
 * A signer message written to be tempting to leak.
 *
 * `SignResult.message` is contractually one sanitized line, so this stands in
 * for the worst thing a misbehaving core could put there and proves the shell
 * does not additionally log or expose the raw result.
 */
const SIGNER_FAILURE: SignResult = {
  state: "signature_invalid",
  message: "The signer reported: operation cancelled by the user.",
};

/** Values that must never appear in the DOM or in any logged argument. */
const FORBIDDEN = [
  "BEGIN OPENSSH PRIVATE KEY",
  "-----BEGIN",
  "nsec1",
  "/Users/",
  "id_ed25519",
];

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
  const store = createSessionStore({
    api,
    subscribe: stream.subscribe,
    sign: signer.sign,
  });
  store.start();
  await waitFor(() => {
    expect(store.getState().phase.kind).not.toBe("loading");
  });
  return { store, api, stream, signer };
}

function sessionOf(store: SessionStore): SessionView {
  const phase = store.getState().phase;
  if (phase.kind !== "ready") throw new Error(`expected a ready session, got ${phase.kind}`);
  return phase.session;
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

  // -- enablement ---------------------------------------------------------

  it("is unavailable when the core reports the session is not ready", async () => {
    const { store } = await mountStore(NOT_READY);
    expect(sessionOf(store).readiness.ready).toBe(false);

    render(<SignButton store={store} />);

    expect(signButton()).toHaveAttribute("aria-disabled", "true");
    expect(signButton()).toHaveAttribute("data-sign-state", "blocked");
  });

  it("is available when the core reports the session is ready", async () => {
    const { store } = await mountStore(READY);
    expect(sessionOf(store).readiness.ready).toBe(true);

    render(<SignButton store={store} />);

    expect(signButton()).toHaveAttribute("aria-disabled", "false");
    expect(signButton()).toHaveAttribute("data-sign-state", "ready");
  });

  it("takes enablement only from the server value, never from the item states", async () => {
    // `ready-to-sign.json` carries 38 items. If the browser recomputed
    // readiness from them it would still say ready; flipping only the server's
    // boolean is what proves it does not look at them at all.
    const { store, api } = await mountStore(READY);
    const session = sessionOf(store);
    const itemsBefore = JSON.stringify(session.items);

    api.setSession({
      ...(READY as Extract<SessionResponse, { state: "ready" }>),
      session: {
        ...session,
        revision: session.revision + 1,
        readiness: { ...session.readiness, ready: false, blocking_reason: "The core says no." },
      },
    });
    await store.refresh();

    render(<SignButton store={store} />);

    expect(signButton()).toHaveAttribute("aria-disabled", "true");
    // The items did not change; only the core's verdict did.
    expect(JSON.stringify(sessionOf(store).items)).toBe(itemsBefore);
  });

  it("clicking an unavailable Sign requests nothing", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(NOT_READY);
    render(<SignButton store={store} />);

    await user.click(signButton());

    expect(api.calls.sign).toHaveLength(0);
  });

  // -- the blocking reason ------------------------------------------------

  it("states the blocking reason on demand only, never persistently", async () => {
    const { store } = await mountStore(NOT_READY);
    const reason = sessionOf(store).readiness.blocking_reason;
    expect(reason).not.toBeNull();

    render(<SignButton store={store} />);

    // Not on screen until asked for.
    expect(screen.queryByText(reason as string)).toBeNull();
    expect(screen.queryByRole("tooltip")).toBeNull();

    // The control stays focusable precisely so this is reachable without a
    // pointer; a real `disabled` attribute would make it hover-only.
    signButton().focus();
    await waitFor(() => {
      expect(screen.getAllByText(reason as string).length).toBeGreaterThan(0);
    });

    signButton().blur();
    await waitFor(() => {
      expect(screen.queryByText(reason as string)).toBeNull();
    });
  });

  it("shows no blocking reason when the session is ready", async () => {
    const { store } = await mountStore(READY);
    render(<SignButton store={store} />);

    signButton().focus();
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  // -- ordinary change ----------------------------------------------------

  it("signs an ordinary reviewed change with no confirmation dialog", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    api.setSignResult({
      state: "signed",
      surface_digest: sessionOf(store).surface_digest,
      sequence: 4,
      signer_pubkey: "npub1example",
      revision: sessionOf(store).revision + 1,
    });

    render(<SignButton store={store} />);
    await user.click(signButton());

    await waitFor(() => {
      expect(api.calls.sign).toHaveLength(1);
    });
    // No dialog, no second confirmation, no "Are you sure?" anywhere.
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText(/are you sure/i)).toBeNull();
    expect(api.calls.sign[0]?.accept_baseline).toBe(false);
  });

  it("submits the exact displayed session revision", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    const revision = sessionOf(store).revision;
    api.setSignFailure(new ApiError("session_stale", "The source moved."));

    render(<SignButton store={store} />);
    await user.click(signButton());

    await waitFor(() => {
      expect(api.calls.sign).toHaveLength(1);
    });
    expect(api.calls.sign[0]?.session_revision).toBe(revision);
  });

  // -- baseline -----------------------------------------------------------

  it("reads `Sign baseline` for an initial baseline", async () => {
    const { store } = await mountStore(BASELINE);
    expect(sessionOf(store).mode).toBe("baseline");

    render(<SignButton store={store} />);

    expect(screen.getByRole("button", { name: SIGN_BASELINE_LABEL })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: SIGN_LABEL })).toBeNull();
  });

  it("takes exactly one confirmation, which sets accept_baseline", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(readyBaseline());
    api.setSignResult({
      state: "signed",
      surface_digest: sessionOf(store).surface_digest,
      sequence: 1,
      signer_pubkey: "npub1example",
      revision: sessionOf(store).revision + 1,
    });

    render(<SignButton store={store} />);

    // The first activation confirms rather than signs.
    await user.click(screen.getByRole("button", { name: SIGN_BASELINE_LABEL }));
    expect(api.calls.sign).toHaveLength(0);

    const confirmation = await screen.findByText(BASELINE_CONFIRMATION);
    const panel = confirmation.closest("[role='dialog'],[data-radix-popper-content-wrapper]");
    expect(panel).not.toBeNull();

    // One confirmation. Not a sentence plus a checkbox to tick as well.
    expect(within(panel as HTMLElement).queryByRole("checkbox")).toBeNull();
    const confirms = within(panel as HTMLElement).getAllByRole("button");
    expect(confirms).toHaveLength(1);

    await user.click(screen.getByRole("button", { name: CONFIRM_LABEL }));

    await waitFor(() => {
      expect(api.calls.sign).toHaveLength(1);
    });
    expect(api.calls.sign[0]?.accept_baseline).toBe(true);
  });

  it("takes one confirmation for a policy change against an unremarkable tree", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(POLICY_CHANGED);
    const session = sessionOf(store);
    expect(session.policy.changed_since_signed).toBe(true);
    expect(session.items).toHaveLength(0);

    api.setSignResult({
      state: "signed",
      surface_digest: session.surface_digest,
      sequence: 9,
      signer_pubkey: "npub1example",
      revision: session.revision + 1,
    });

    render(<SignButton store={store} />);
    await user.click(signButton());
    expect(api.calls.sign).toHaveLength(0);

    expect(await screen.findByText(new RegExp(POLICY_CONFIRMATION.slice(0, 40)))).toBeInTheDocument();
    // The reviewer is told which fields moved; an empty diff must not hide it.
    for (const field of session.policy.changed_fields) {
      expect(screen.getByText(new RegExp(escapeRegExp(field)))).toBeInTheDocument();
    }

    await user.click(screen.getByRole("button", { name: CONFIRM_LABEL }));
    await waitFor(() => {
      expect(api.calls.sign).toHaveLength(1);
    });
    expect(api.calls.sign[0]?.accept_policy_change).toBe(true);
  });

  // -- the four results ---------------------------------------------------

  it("signed: confirms concisely and updates to the new session", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    const before = sessionOf(store).revision;
    api.setSignResult({
      state: "signed",
      surface_digest: "b".repeat(64),
      sequence: 12,
      signer_pubkey: "npub1example",
      revision: before + 1,
    });

    render(
      <>
        <SignButton store={store} />
        <Toaster />
      </>,
    );
    await user.click(signButton());

    expect(await screen.findByText("Signed")).toBeInTheDocument();
    // "stored", not "verified": completing a signature writes evidence and
    // does not check the key against a trusted one. Authorization is `verify`'s,
    // against a key named from outside the repository.
    expect(screen.getByText(/Evidence stored at approval sequence 12\./)).toBeInTheDocument();
    // The store refetched the complete session after signing.
    expect(api.calls.getSession).toBeGreaterThan(1);
  });

  it("blocked: shows the concrete reason and does not sign", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    api.setSignResult({
      state: "blocked",
      readiness: {
        ready: false,
        pending: ["item-3"],
        feedback_requested: [],
        incomplete: [],
        blocking_reason: "1 item became pending during the final rescan.",
      },
      message: "The session is not ready to sign.",
    });

    render(
      <>
        <SignButton store={store} />
        <Toaster />
      </>,
    );
    await user.click(signButton());

    expect(await screen.findByText("Not signed")).toBeInTheDocument();
    expect(
      screen.getByText("1 item became pending during the final rescan."),
    ).toBeInTheDocument();
  });

  it("stale: stops, refreshes, and leaves the replacement items open", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    const signedRevision = sessionOf(store).revision;

    // The rescan produced different work. That is the same 409 a stale approve
    // gets — the client's view is out of date and the page must re-read — so it
    // arrives as a rejected request rather than as a `SignResult`.
    api.setSignFailure(
      new ApiError(
        "session_stale",
        "The source changed while the session was being validated.",
      ),
    );
    api.setSession(NOT_READY);

    render(
      <>
        <SignButton store={store} />
        <Toaster />
      </>,
    );
    await user.click(signButton());

    await waitFor(() => {
      expect(
        screen.getByText(/The source changed while the session was being validated./),
      ).toBeInTheDocument();
    });
    // Exactly one signing request, made against the revision that was shown.
    expect(api.calls.sign).toHaveLength(1);
    expect(api.calls.sign[0]?.session_revision).toBe(signedRevision);

    // The app is now on the replacement session, whose items are reopened.
    await waitFor(() => {
      expect(sessionOf(store).readiness.ready).toBe(false);
    });
    expect(sessionOf(store).readiness.pending.length).toBeGreaterThan(0);
    expect(signButton()).toHaveAttribute("aria-disabled", "true");
  });

  it("signer_failed: keeps every decision byte-identical and claims no evidence", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    const decisionsBefore = JSON.stringify(sessionOf(store).items);
    api.setSignResult(SIGNER_FAILURE);

    render(
      <>
        <SignButton store={store} />
        <Toaster />
      </>,
    );
    await user.click(signButton());

    expect(await screen.findByText("The signer did not complete")).toBeInTheDocument();
    expect(screen.getByText(new RegExp(escapeRegExp(SIGNER_FAILURE.message)))).toBeInTheDocument();

    // No approval is claimed, in any wording.
    expect(screen.queryByText(/^Signed$/)).toBeNull();
    expect(screen.queryByText(/approval sequence/i)).toBeNull();
    expect(screen.queryByText(/surface_digest|signature stored/i)).toBeNull();

    // Byte-identical decisions, before and after.
    await waitFor(() => {
      expect(JSON.stringify(sessionOf(store).items)).toBe(decisionsBefore);
    });
  });

  // -- progress -----------------------------------------------------------

  it("announces that the signer is working without blocking anything", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);

    let release: (result: SignResult) => void = () => {};
    api.setSignResult(
      new Promise<SignResult>((resolve) => {
        release = resolve;
      }),
    );

    render(<SignButton store={store} />);
    await user.click(signButton());

    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent(SIGNING_STATUS);
    });
    expect(signButton()).toHaveAttribute("aria-busy", "true");
    // No overlay, no modal: the reviewer can keep reading the tree while a
    // hardware key waits for a touch.
    expect(screen.queryByRole("dialog")).toBeNull();
    // And nothing claims success while it is still waiting.
    expect(screen.queryByText(/^Signed$/)).toBeNull();

    release(SIGNER_FAILURE);
    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("");
    });
  });

  // -- secrets ------------------------------------------------------------

  it("puts no signer or key material in the DOM or in any logged value", async () => {
    const user = userEvent.setup();
    const { store, api } = await mountStore(READY);
    api.setSignResult(SIGNER_FAILURE);

    const { container } = render(
      <>
        <SignButton store={store} />
        <Toaster />
      </>,
    );
    await user.click(signButton());
    await screen.findByText("The signer did not complete");

    const html = container.innerHTML + document.body.innerHTML;
    for (const secret of FORBIDDEN) {
      expect(html).not.toContain(secret);
    }

    // Nothing was logged at all, so nothing logged can carry a transcript.
    expect(logs).toHaveLength(0);
  });

  it("renders nothing at all when the session is blocked", async () => {
    const { store } = await mountStore(BLOCKED);
    expect(store.getState().phase.kind).toBe("blocked");

    const { container } = render(<SignButton store={store} />);
    expect(container).toBeEmptyDOMElement();
  });

  // -- accessibility ------------------------------------------------------

  it("has no accessibility violations when unavailable", async () => {
    const { store } = await mountStore(NOT_READY);
    const { container } = render(<SignButton store={store} />);
    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no accessibility violations while the baseline confirmation is open", async () => {
    const user = userEvent.setup();
    const { store } = await mountStore(readyBaseline());
    const { container } = render(<SignButton store={store} />);

    await user.click(screen.getByRole("button", { name: SIGN_BASELINE_LABEL }));
    await screen.findByText(BASELINE_CONFIRMATION);

    expect(await axe(document.body)).toHaveNoViolations();
    expect(await axe(container)).toHaveNoViolations();
  });
});

/**
 * A baseline session that is ready to sign.
 *
 * `rust-baseline.json` is deliberately mid-review, so its `Sign baseline` is
 * correctly inert and the confirmation can never be reached. Rather than invent
 * a session, this composes the two real fixtures: the baseline document's own
 * repository, mode and revision, with `ready-to-sign.json`'s readiness. Replace
 * it with `fixtures/baseline-ready.json` the moment that file exists.
 */
function readyBaseline(): SessionResponse {
  const baseline = BASELINE as Extract<SessionResponse, { state: "ready" }>;
  const ready = READY as Extract<SessionResponse, { state: "ready" }>;
  return {
    ...baseline,
    session: {
      ...baseline.session,
      readiness: ready.session.readiness,
      items: baseline.session.items.map((item) => ({
        ...item,
        decision: "approved" as const,
        feedback: null,
      })),
    },
  };
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}
