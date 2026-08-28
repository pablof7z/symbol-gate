/**
 * The hosted signing page, end to end with only the network and the extension
 * faked.
 *
 * The reviewer here has no checkout. Everything they are shown came out of a
 * pull request comment that anyone with write access could have edited, and the
 * page's whole job is to put those exact bytes in front of them and let them
 * decide. So the tests are about what it shows and what it refuses to claim:
 * the declaration reaches the extension byte for byte, no string says approved
 * or verified, a spent rate limit is stated rather than retried around, and a
 * comment nobody can parse produces a sentence rather than an empty page.
 */

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { axe } from "vitest-axe";

import type { Fetcher } from "@/api/github";
import type { NostrProvider, SignedEvent, UnsignedEvent } from "@/api/nostr";
import { APPROVAL_KIND, NO_EXTENSION_MESSAGE } from "@/api/nostr";

import { SIGNING_STATUS } from "./DeclarationSigner";
import { EVENTS_DIRECTORY } from "./eventFile";
import { COMMENT_MARKER } from "./payload";
import { RETRY_LABEL, SignPage, UNTRUSTED_NOTE } from "./SignPage";

const SHA = "8f14e45fceea167a5a36dedd4bea2543f7b3a8c1";
const SEARCH = `?repo=https%3A%2F%2Fgithub.com%2Facme%2Fwidgets&commit=${SHA}`;
const RELAY_URL = "symbol_gate_core::workspace::SymbolDeclaration";
const RELAY_DECLARATION = "pub struct RelayUrl {\n    pub host: String,\n    pub secure: bool,\n}";
const PARSE = "symbol_gate_core::workspace::Workspace::declarations";
const PARSE_DECLARATION = "pub fn parse(text: &str) -> Result<RelayUrl>";

/** The sticky comment body, with whatever payload a test wants inside it. */
function stickyComment(payload: unknown): string {
  return [
    COMMENT_MARKER,
    "",
    "## Symbol Gate",
    "",
    "Two declarations have no signature over their current text.",
    "",
    "```json symbol-gate",
    typeof payload === "string" ? payload : JSON.stringify(payload, null, 2),
    "```",
    "",
  ].join("\n");
}

/** A payload listing both declarations. */
function payload(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  const unsigned =
    "unsigned" in overrides
      ? overrides["unsigned"]
      : [
          { symbol: RELAY_URL, declaration: RELAY_DECLARATION },
          { symbol: PARSE, declaration: PARSE_DECLARATION },
        ];
  return {
    schema_version: 1,
    repository: "https://github.com/acme/widgets",
    commit: SHA,
    policy_signed: true,
    total: Array.isArray(unsigned) ? unsigned.length : 0,
    complete: true,
    unsigned,
    ...overrides,
  };
}

/** How one fake GitHub answers. */
interface FakeGithub {
  /** The pull requests the commit belongs to. */
  pulls?: number[];
  /** The comment bodies on that pull request. */
  bodies?: string[];
  /** A response to answer every request with instead. */
  always?: () => Response;
}

/** A `fetch` that answers the two endpoints this page reads, and counts calls. */
function githubAnswering(github: FakeGithub): Fetcher & { calls: string[] } {
  const calls: string[] = [];
  const fetcher = (async (input: RequestInfo | URL) => {
    const url = String(input);
    calls.push(url);
    if (github.always !== undefined) return github.always();
    if (url.includes("/pulls")) {
      return jsonResponse((github.pulls ?? [12]).map((number) => ({ number })));
    }
    if (url.includes("/comments")) {
      return jsonResponse(
        (github.bodies ?? []).map((body, index) => ({
          id: index + 1,
          body,
          updated_at: `2026-0${index + 1}-01T00:00:00Z`,
        })),
      );
    }
    throw new Error(`unexpected request: ${url}`);
  }) as Fetcher & { calls: string[] };
  fetcher.calls = calls;
  return fetcher;
}

/** A 200 with a JSON body. */
function jsonResponse(body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "content-type": "application/json" },
  });
}

/** An extension that signs whatever it is handed, unmodified. */
function honestSigner(): NostrProvider & { seen: UnsignedEvent[] } {
  const seen: UnsignedEvent[] = [];
  return {
    seen,
    async signEvent(event: UnsignedEvent): Promise<SignedEvent> {
      seen.push(event);
      return {
        ...event,
        id: "2f7a91c4de08b6153a7c9f21e4d8b0a6c53f19e7b28d4a06f1c9e3b7d5a20486",
        pubkey: "e1c0b4d2a9f38571c6402e9db83f71a5c04e6b28d19f3a750c8e42bd63f19a07",
        sig: "9b41f6a3".repeat(16),
      };
    },
  };
}

/** An extension whose prompt the reviewer dismissed. */
function decliningSigner(): NostrProvider {
  return {
    async signEvent(): Promise<SignedEvent> {
      throw new Error("User rejected the request.");
    },
  };
}

// jsdom implements no object URLs, and replacing the whole `URL` global would
// break `new URL(...)` — which `parseRepository` uses. Only the two static
// methods are added, and they are taken away again.
type ObjectUrls = { createObjectURL?: unknown; revokeObjectURL?: unknown };

beforeEach(() => {
  (URL as unknown as ObjectUrls).createObjectURL = () => "blob:sign-test";
  (URL as unknown as ObjectUrls).revokeObjectURL = () => undefined;
});

afterEach(() => {
  delete (URL as unknown as ObjectUrls).createObjectURL;
  delete (URL as unknown as ObjectUrls).revokeObjectURL;
  delete window.nostr;
});

/** Wait until the page has finished its GitHub read. */
async function settled(): Promise<void> {
  await waitFor(() => {
    expect(screen.queryByTestId("sign-loading")).toBeNull();
  });
}

describe("reading the pull request", () => {
  it("shows each unsigned declaration exactly as the comment carried it", async () => {
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(payload())] })} />);
    await settled();

    const rendered = screen.getAllByTestId("declaration-text").map((node) => node.textContent);
    expect(rendered).toEqual([RELAY_DECLARATION, PARSE_DECLARATION]);
    expect(screen.getAllByTestId("unsigned-symbol").map((node) => node.textContent)).toEqual([
      RELAY_URL,
      PARSE,
    ]);
  });

  it("says in one line that the text is a comment anyone can edit", async () => {
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(payload())] })} />);
    await settled();

    const note = screen.getByTestId("untrusted-note");
    expect(note.textContent).toBe(UNTRUSTED_NOTE);
    // One line of prose, not a dialog and not an alert to dismiss.
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(note.textContent).toContain("symbol-gate verify");
  });

  it("spends one request when the link names the pull request, two when it does not", async () => {
    const withPr = githubAnswering({ bodies: [stickyComment(payload())] });
    render(<SignPage search={`${SEARCH}&pr=12`} fetcher={withPr} />);
    await settled();
    expect(withPr.calls).toHaveLength(1);

    const withoutPr = githubAnswering({ bodies: [stickyComment(payload())] });
    render(<SignPage search={SEARCH} fetcher={withoutPr} />);
    await settled();
    expect(withoutPr.calls).toHaveLength(2);
  });

  it("ignores every comment that is not the marked one", async () => {
    const fetcher = githubAnswering({
      bodies: ["Looks good to me", stickyComment(payload()), "Another opinion"],
    });
    render(<SignPage search={SEARCH} fetcher={fetcher} />);
    await settled();

    expect(screen.getAllByTestId("unsigned-declaration")).toHaveLength(2);
  });

  it("does not let a missing comment look like nothing left to sign", async () => {
    // The one place this design could quietly tell somebody their work is done
    // when it is not. The two states must not render the same way.
    const missing = githubAnswering({ bodies: ["nothing here"] });
    const { unmount } = render(<SignPage search={SEARCH} fetcher={missing} />);
    await settled();
    const whenMissing = document.body.textContent ?? "";
    unmount();

    render(
      <SignPage
        search={SEARCH}
        fetcher={githubAnswering({ bodies: [stickyComment(payload({ unsigned: [], total: 0 }))] })}
      />,
    );
    await settled();
    const whenEmpty = document.body.textContent ?? "";

    expect(whenMissing).not.toBe(whenEmpty);
    expect(whenMissing).toContain("no Symbol Gate comment");
    expect(whenMissing).not.toContain("lists no unsigned declarations");
  });

  it("mentions a comment written for a different pull request", async () => {
    const elsewhere = payload({ pr: 99 });
    render(
      <SignPage
        search={`${SEARCH}&pr=12`}
        fetcher={githubAnswering({ bodies: [stickyComment(elsewhere)] })}
      />,
    );
    await settled();

    const drift = screen.getByTestId("pull-request-drift").textContent ?? "";
    expect(drift).toContain("#99");
    expect(drift).toContain("#12");
  });

  it("says nothing about the pull request when the comment agrees with the link", async () => {
    render(
      <SignPage
        search={`${SEARCH}&pr=12`}
        fetcher={githubAnswering({ bodies: [stickyComment(payload({ pr: 12 }))] })}
      />,
    );
    await settled();

    expect(screen.queryByTestId("pull-request-drift")).toBeNull();
  });

  it("says so when the pull request has no Symbol Gate comment", async () => {
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: ["nothing here"] })} />);
    await settled();

    const blocked = screen.getByTestId("sign-blocked").textContent ?? "";
    expect(blocked).toContain("no Symbol Gate comment");
    // A fork's pull request gets a read-only token and no comment at all, so an
    // absent comment must not read as "this branch is clean".
    expect(blocked).toContain("fork");
  });

  it("says so when the comment lists nothing left to sign", async () => {
    const empty = payload({ unsigned: [], total: 0 });
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(empty)] })} />);
    await settled();

    expect(screen.getByTestId("nothing-unsigned")).toBeInTheDocument();
    expect(screen.queryByTestId("unsigned-declaration")).toBeNull();
  });

  it("does not read a payload too large to fit the comment as nothing to sign", async () => {
    // The same empty array as the test above, and the opposite situation. Only
    // `complete` separates them, and reading this one as "nothing to sign"
    // would report a clean pull request that has four hundred unsigned
    // declarations in it.
    const truncated = payload({ unsigned: [], total: 400, complete: false });
    render(
      <SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(truncated)] })} />,
    );
    await settled();

    expect(screen.queryByTestId("nothing-unsigned")).toBeNull();
    const blocked = screen.getByTestId("sign-blocked").textContent ?? "";
    expect(blocked).toContain("400");
    expect(blocked).toContain("symbol-gate serve");
  });

  it("says an unsigned policy fails the check whatever is signed here", async () => {
    const unsignedPolicy = payload({ policy_signed: false });
    render(
      <SignPage
        search={SEARCH}
        fetcher={githubAnswering({ bodies: [stickyComment(unsignedPolicy)] })}
      />,
    );
    await settled();

    expect(screen.getByTestId("policy-unsigned").textContent).toContain("symbol-gate serve");
    // And the declarations stay signable: those signatures are real evidence
    // and keep counting once somebody signs the policy.
    expect(screen.getAllByTestId("declaration-sign")).toHaveLength(2);
  });

  it("says nothing about the policy when a trusted key has signed it", async () => {
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(payload())] })} />);
    await settled();

    expect(screen.queryByTestId("policy-unsigned")).toBeNull();
  });

  it("mentions a comment that describes a different commit than the link", async () => {
    const drifted = payload({ commit: "0".repeat(40) });
    render(
      <SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(drifted)] })} />,
    );
    await settled();

    expect(screen.getByTestId("commit-drift")).toBeInTheDocument();
    // And it changes nothing: a signature covers declaration text, not a commit.
    expect(screen.getAllByTestId("declaration-sign")).toHaveLength(2);
  });
});

describe("a comment it cannot read", () => {
  it("says what is wrong with it rather than showing an empty page", async () => {
    const fetcher = githubAnswering({ bodies: [stickyComment("{ this is not json")] });
    render(<SignPage search={SEARCH} fetcher={fetcher} />);
    await settled();

    expect(screen.getByTestId("sign-blocked").textContent).toContain("not valid JSON");
    expect(screen.queryByTestId("unsigned-declaration")).toBeNull();
  });

  it("refuses the whole payload when one entry is malformed", async () => {
    const half = payload({
      unsigned: [{ symbol: RELAY_URL, declaration: RELAY_DECLARATION }, { symbol: PARSE }],
    });
    render(<SignPage search={SEARCH} fetcher={githubAnswering({ bodies: [stickyComment(half)] })} />);
    await settled();

    // Not one of the two: showing the entry that happened to parse would
    // silently narrow what the reviewer thinks they are looking at.
    expect(screen.queryByTestId("unsigned-declaration")).toBeNull();
    expect(screen.getByTestId("sign-blocked").textContent).toContain("no symbol path");
  });

  it("refuses a link it cannot act on, and names the parameter", async () => {
    const fetcher = githubAnswering({ bodies: [] });
    render(<SignPage search="?repo=acme/widgets" fetcher={fetcher} />);

    expect(screen.getByTestId("sign-blocked").textContent).toContain("no commit");
    // Nothing was requested, so a broken link costs no request at all.
    expect(fetcher.calls).toHaveLength(0);
  });
});

describe("running out of GitHub requests", () => {
  /** A GitHub that answers everything with a spent budget. */
  function exhausted(reset: number): Fetcher & { calls: string[] } {
    return githubAnswering({
      always: () =>
        new Response(JSON.stringify({ message: "API rate limit exceeded" }), {
          status: 403,
          headers: { "x-ratelimit-remaining": "0", "x-ratelimit-reset": `${reset}` },
        }),
    });
  }

  it("says the budget is spent, when it returns, and that nothing is being retried", async () => {
    const fetcher = exhausted(Math.floor(Date.now() / 1000) + 900);
    render(<SignPage search={SEARCH} fetcher={fetcher} />);
    await settled();

    const text = screen.getByTestId("sign-blocked").textContent ?? "";
    expect(text).toContain("sixty requests an hour");
    expect(text).toContain("Nothing is being retried");
    expect(fetcher.calls).toHaveLength(1);
  });

  it("retries only when the reviewer asks, and spends exactly one more request", async () => {
    const user = userEvent.setup();
    const fetcher = exhausted(Math.floor(Date.now() / 1000) + 900);
    render(<SignPage search={`${SEARCH}&pr=12`} fetcher={fetcher} />);
    await settled();
    expect(fetcher.calls).toHaveLength(1);

    await user.click(screen.getByRole("button", { name: RETRY_LABEL }));

    await waitFor(() => {
      expect(fetcher.calls).toHaveLength(2);
    });
  });

  it("does not offer to try again for a link that will never work", async () => {
    render(<SignPage search="?repo=acme/widgets" fetcher={githubAnswering({})} />);
    expect(screen.queryByRole("button", { name: RETRY_LABEL })).toBeNull();
  });
});

describe("signing", () => {
  /** Render the page with the comment read and one extension in place. */
  async function mount(provider?: NostrProvider): Promise<void> {
    render(
      <SignPage
        search={`${SEARCH}&pr=12`}
        fetcher={githubAnswering({ bodies: [stickyComment(payload())] })}
        provider={provider}
      />,
    );
    await settled();
  }

  it("hands the extension the exact declaration, under the approval kind", async () => {
    const user = userEvent.setup();
    const signer = honestSigner();
    await mount(signer);

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);

    await waitFor(() => {
      expect(signer.seen).toHaveLength(1);
    });
    expect(signer.seen[0]).toMatchObject({
      kind: APPROVAL_KIND,
      tags: [["symbol", RELAY_URL]],
      content: RELAY_DECLARATION,
    });
  });

  it("hands the reviewer the file, named the way the store names one", async () => {
    const user = userEvent.setup();
    await mount(honestSigner());

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);

    const file = await screen.findByTestId("signed-file");
    const json = within(file).getByTestId("signed-event-json").textContent ?? "";
    // The file's contents are the event, and the event's content is the
    // declaration verbatim — not a re-rendering of it.
    expect(JSON.parse(json)).toMatchObject({ kind: APPROVAL_KIND, content: RELAY_DECLARATION });
    expect(within(file).getByRole("button", { name: /Download .*\.json/ }).textContent).toMatch(
      /^Download [a-z]+-[a-z]+-[a-z]+-[0-9a-f]{8}\.json$/,
    );
    expect(file.textContent).toContain(".symbol-gate/approved/events/");
  });

  it("never says approved or verified, and does not claim the repository has it", async () => {
    const user = userEvent.setup();
    await mount(honestSigner());

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);
    await screen.findByTestId("signed-file");

    // The store's directory is literally named `approved`, and saying where to
    // put the file means printing that path. Everything else on the page is
    // prose, and none of it may claim an approval this browser cannot know
    // about: `symbol-gate verify` decides, against a key named outside the
    // repository.
    const text = (document.body.textContent ?? "").replaceAll(EVENTS_DIRECTORY, "");
    expect(text).not.toMatch(/\bapproved\b/i);
    expect(text).not.toMatch(/\bverified\b/i);
    // The page has no server, so nothing here may claim the repository has it.
    expect(screen.getByTestId("signed-file").textContent).toContain("Not yet in the repository");
  });

  it("tells a reviewer with no extension what is missing, and asks GitHub for nothing more", async () => {
    const user = userEvent.setup();
    await mount(undefined);

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);

    const failure = await screen.findByTestId("sign-failure");
    expect(failure.textContent).toContain(NO_EXTENSION_MESSAGE);
    expect(failure.textContent).toContain("No signing extension");
  });

  it("leaves the declaration signable when the reviewer dismisses the prompt", async () => {
    const user = userEvent.setup();
    await mount(decliningSigner());

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);

    const failure = await screen.findByTestId("sign-failure");
    expect(failure.textContent).toContain("Not signed");
    expect(failure.textContent).toContain("User rejected the request.");
    // Declining is a decision, not a dead end: the control is still there.
    expect(screen.getAllByTestId("declaration-sign")[0]).toHaveAttribute(
      "data-sign-state",
      "ready",
    );
    expect(screen.queryByTestId("signed-file")).toBeNull();
  });

  it("signs one declaration at a time, because the extension prompts for one", async () => {
    const user = userEvent.setup();
    // A hardware key can hold the prompt for minutes; this one holds it forever.
    const held: NostrProvider = { signEvent: () => new Promise<SignedEvent>(() => undefined) };
    await mount(held);

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);

    await waitFor(() => {
      expect(screen.getAllByTestId("declaration-sign")[0]).toHaveAttribute(
        "data-sign-state",
        "signing",
      );
    });
    expect(screen.getAllByTestId("declaration-sign")[1]).toHaveAttribute(
      "data-sign-state",
      "blocked",
    );
    // `aria-disabled`, never `disabled`: the reason must stay reachable by keyboard.
    expect(screen.getAllByTestId("declaration-sign")[1]).not.toBeDisabled();
    expect(screen.getByText(SIGNING_STATUS)).toBeInTheDocument();
  });

  it("does not sign the declaration under a blocked control", async () => {
    const user = userEvent.setup();
    const signer = honestSigner();
    const held = new Promise<never>(() => undefined);
    let first = true;
    const provider: NostrProvider = {
      signEvent: (event) => {
        if (first) {
          first = false;
          return held;
        }
        return signer.signEvent(event);
      },
    };
    await mount(provider);

    await user.click(screen.getAllByTestId("declaration-sign")[0] as HTMLElement);
    await waitFor(() => {
      expect(screen.getAllByTestId("declaration-sign")[1]).toHaveAttribute(
        "data-sign-state",
        "blocked",
      );
    });
    await user.click(screen.getAllByTestId("declaration-sign")[1] as HTMLElement);

    expect(signer.seen).toHaveLength(0);
  });
});

describe("the rendered surface", () => {
  it("has no accessibility violations once the declarations are up", async () => {
    const { container } = render(
      <SignPage
        search={`${SEARCH}&pr=12`}
        fetcher={githubAnswering({ bodies: [stickyComment(payload())] })}
        provider={honestSigner()}
      />,
    );
    await settled();

    expect(await axe(container)).toHaveNoViolations();
  });

  it("has no accessibility violations when it is blocked", async () => {
    const { container } = render(<SignPage search="?repo=acme/widgets" fetcher={githubAnswering({})} />);
    expect(await axe(container)).toHaveNoViolations();
  });
});
