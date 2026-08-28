/**
 * The file a signature becomes.
 *
 * Two properties carry everything. The contents are the event the extension
 * returned and nothing else, because a re-derived field is a signature over
 * different bytes. And the name cannot collide: the store is append-only, and a
 * file that landed on an existing name would destroy approval evidence for a
 * symbol nobody touched — silently, on a reviewer's `mv`.
 */

import { describe, expect, it, vi } from "vitest";

import type { SignedEvent } from "@/api/nostr";

import { downloadEventFile, eventFileContents, eventFileName } from "./eventFile";

const EVENT: SignedEvent = {
  id: "2f7a91c4de08b6153a7c9f21e4d8b0a6c53f19e7b28d4a06f1c9e3b7d5a20486",
  pubkey: "e1c0b4d2a9f38571c6402e9db83f71a5c04e6b28d19f3a750c8e42bd63f19a07",
  created_at: 1735689600,
  kind: 29999,
  tags: [["symbol", "nmp_nip29::RelayUrl"]],
  content: "pub struct RelayUrl {\n    pub host: String,\n    pub secure: bool,\n}",
  sig: "9b41f6a3".repeat(16),
};

describe("eventFileName", () => {
  it("reads like the names the store writes, and can be said out loud", () => {
    expect(eventFileName(EVENT)).toMatch(/^[a-z]+-[a-z]+-[a-z]+-[0-9a-f]{8}\.json$/);
  });

  it("is the same file every time, so downloading twice is not two approvals", () => {
    expect(eventFileName(EVENT)).toBe(eventFileName({ ...EVENT }));
  });

  it("cannot collide, because the page cannot see the directory to retry against", () => {
    const names = new Set<string>();
    for (let index = 0; index < 500; index += 1) {
      // Real event ids are a hash, so they differ from the first character.
      const id = index.toString(16).padStart(8, "0").padEnd(64, "a");
      names.add(eventFileName({ ...EVENT, id }));
    }
    expect(names.size).toBe(500);
  });
});

describe("eventFileContents", () => {
  it("writes every signed field back, unchanged", () => {
    expect(JSON.parse(eventFileContents(EVENT))).toEqual(EVENT);
  });

  it("adds nothing of its own — no repository, no commit, no marker", () => {
    expect(Object.keys(JSON.parse(eventFileContents(EVENT)) as object).sort()).toEqual([
      "content",
      "created_at",
      "id",
      "kind",
      "pubkey",
      "sig",
      "tags",
    ]);
  });

  it("keeps the declaration's own whitespace, which is what was signed", () => {
    expect(JSON.parse(eventFileContents(EVENT)).content).toBe(EVENT.content);
  });
});

describe("downloadEventFile", () => {
  it("hands over the file and leaves no live object URL behind", () => {
    const create = vi.fn(() => "blob:sign-test");
    const revoke = vi.fn();
    // Only the two static methods are added: replacing the whole `URL` global
    // would break every `new URL(...)` in the bundle.
    const urls = URL as unknown as { createObjectURL?: unknown; revokeObjectURL?: unknown };
    urls.createObjectURL = create;
    urls.revokeObjectURL = revoke;

    const clicks: string[] = [];
    const anchor = document.createElement("a");
    anchor.click = () => clicks.push(anchor.download);
    const fake = {
      createElement: () => anchor,
      body: document.body,
    } as unknown as Document;

    downloadEventFile(EVENT, fake);

    expect(clicks).toEqual([eventFileName(EVENT)]);
    expect(revoke).toHaveBeenCalledWith("blob:sign-test");
    expect(document.body.contains(anchor)).toBe(false);

    delete urls.createObjectURL;
    delete urls.revokeObjectURL;
  });
});
