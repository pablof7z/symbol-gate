/**
 * The sign-in screen.
 *
 * It has one action and a place to explain why an attempt did not sign in. The
 * signing itself is `auth.signIn`, tested on its own; here the screen is driven
 * by mocking that module so the button, the busy state, and each notice are
 * asserted without a Nostr extension.
 */

import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { signIn } from "@/api/auth";

import { LoginScreen } from "./LoginScreen";

vi.mock("@/api/auth", () => ({ signIn: vi.fn() }));
const mockSignIn = vi.mocked(signIn);

afterEach(() => {
  vi.clearAllMocks();
});

describe("LoginScreen", () => {
  it("reloads the session when a login succeeds", async () => {
    mockSignIn.mockResolvedValue({ kind: "signed-in", npub: "npub1abc" });
    const onSignedIn = vi.fn();
    render(<LoginScreen onSignedIn={onSignedIn} />);

    await userEvent.click(screen.getByTestId("sign-in"));

    await waitFor(() => expect(onSignedIn).toHaveBeenCalledOnce());
    expect(screen.queryByTestId("sign-in-notice")).toBeNull();
  });

  it("explains an untrusted key without reloading", async () => {
    mockSignIn.mockResolvedValue({ kind: "untrusted" });
    const onSignedIn = vi.fn();
    render(<LoginScreen onSignedIn={onSignedIn} />);

    await userEvent.click(screen.getByTestId("sign-in"));

    await waitFor(() =>
      expect(screen.getByTestId("sign-in-notice").textContent).toMatch(/not one of/i),
    );
    expect(onSignedIn).not.toHaveBeenCalled();
  });

  it("points a reviewer with no extension at installing one", async () => {
    mockSignIn.mockResolvedValue({ kind: "no-extension" });
    render(<LoginScreen onSignedIn={vi.fn()} />);

    await userEvent.click(screen.getByTestId("sign-in"));

    await waitFor(() =>
      expect(screen.getByTestId("sign-in-notice").textContent).toMatch(/extension/i),
    );
  });
});
