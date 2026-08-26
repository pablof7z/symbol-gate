import { beforeEach, describe, expect, it, vi } from "vitest";

import type * as TokenModule from "./token";

/**
 * The token module reads the fragment once, at module evaluation. Every test
 * therefore sets the URL first and then imports a fresh copy of the module.
 */
async function loadTokenModule(hash: string): Promise<typeof TokenModule> {
  // `replaceState` rather than assigning `location.hash`, so jsdom does not log
  // a navigation warning and the starting URL is exactly what is asked for.
  window.history.replaceState(null, "", `/${hash}`);
  vi.resetModules();
  return import("./token");
}

describe("session token custody", () => {
  beforeEach(() => {
    window.localStorage.clear();
    window.sessionStorage.clear();
  });

  it("reads the token from the URL fragment", async () => {
    const module = await loadTokenModule("#t=Tzt7k9QpX2mA");

    expect(module.hasToken()).toBe(true);
    expect(module.tokenState()).toBe("present");
    expect(module.getToken()).toBe("Tzt7k9QpX2mA");
  });

  it("strips the fragment from the address bar immediately", async () => {
    const module = await loadTokenModule("#t=Tzt7k9QpX2mA");

    expect(module.isFragmentStripped()).toBe(true);
    expect(window.location.hash).toBe("");
    expect(window.location.href).not.toContain("Tzt7k9QpX2mA");
  });

  it("strips a fragment that carries other parameters alongside the token", async () => {
    const module = await loadTokenModule("#t=Tzt7k9QpX2mA&debug=1");

    expect(module.getToken()).toBe("Tzt7k9QpX2mA");
    expect(window.location.hash).toBe("");
    expect(window.location.href).not.toContain("debug=1");
  });

  it("never writes the token to localStorage or sessionStorage", async () => {
    const module = await loadTokenModule("#t=Tzt7k9QpX2mA");
    expect(module.getToken()).toBe("Tzt7k9QpX2mA");

    const stored: string[] = [];
    for (let index = 0; index < window.localStorage.length; index += 1) {
      const key = window.localStorage.key(index);
      if (key !== null) stored.push(key, window.localStorage.getItem(key) ?? "");
    }
    for (let index = 0; index < window.sessionStorage.length; index += 1) {
      const key = window.sessionStorage.key(index);
      if (key !== null) stored.push(key, window.sessionStorage.getItem(key) ?? "");
    }

    expect(window.localStorage.length).toBe(0);
    expect(window.sessionStorage.length).toBe(0);
    expect(stored.join("|")).not.toContain("Tzt7k9QpX2mA");
    expect(document.cookie).not.toContain("Tzt7k9QpX2mA");
  });

  it("treats a missing fragment as a distinct unrecoverable condition", async () => {
    const module = await loadTokenModule("");

    expect(module.hasToken()).toBe(false);
    expect(module.tokenState()).toBe("missing");

    const { isMissingSessionTokenError } = await import("./errors");
    let thrown: unknown;
    try {
      module.getToken();
    } catch (error) {
      thrown = error;
    }
    expect(isMissingSessionTokenError(thrown)).toBe(true);
    // Unrecoverable, not a retry: the message must send the reviewer back to the
    // URL the CLI printed rather than suggest trying again.
    expect((thrown as Error).message).toMatch(/symbol-gate review/);
  });

  it("treats an empty or whitespace token as missing", async () => {
    const empty = await loadTokenModule("#t=");
    expect(empty.hasToken()).toBe(false);

    const blank = await loadTokenModule("#t=%20%20");
    expect(blank.hasToken()).toBe(false);
  });

  it("treats a fragment without the token parameter as missing", async () => {
    const module = await loadTokenModule("#something=else");

    expect(module.hasToken()).toBe(false);
    expect(window.location.hash).toBe("");
  });

  it("exposes no setter", async () => {
    const module = await loadTokenModule("#t=Tzt7k9QpX2mA");
    const exported = Object.keys(module).sort();

    expect(exported).toEqual(["getToken", "hasToken", "isFragmentStripped", "tokenState"]);
  });
});
