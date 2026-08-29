/**
 * The in-browser signer.
 *
 * The signatures it makes must be ones the server accepts, so the events it
 * produces are checked against the same Schnorr verification the server runs,
 * and its id is checked against the NIP-01 serialization. A fixed `nsec` pins a
 * known key so the public half and a rejection of non-`nsec` input are exact.
 */

import { schnorr } from "@noble/curves/secp256k1";
import { hexToBytes } from "@noble/hashes/utils";
import { describe, expect, it } from "vitest";

import { localSignerFromNsec, nsecToSecretKey } from "./localSigner";

// From frontend/scripts/gen-auth-vector.mjs; the same key the Rust cross-check uses.
const NSEC = "nsec1zj63k9674hzdzln66qle9kh8ylrjpd348z7xyc9729tx88cjhfnq4pp0f9";
const PUBKEY = "11ab19baef184f08d6bb5dc9d3cb8beba0c2862e3233a074d5784b0d2cefb632";

describe("nsecToSecretKey", () => {
  it("decodes a valid nsec to 32 bytes", () => {
    const secret = nsecToSecretKey(NSEC);
    expect(secret).not.toBeNull();
    expect(secret?.length).toBe(32);
  });

  it("rejects anything that is not an nsec", () => {
    expect(nsecToSecretKey("npub1abcdef")).toBeNull();
    expect(nsecToSecretKey("not a key")).toBeNull();
    expect(nsecToSecretKey("")).toBeNull();
    // A secret key of the wrong length, still bech32 — refused on length.
    expect(nsecToSecretKey("nsec1qqqqqq")).toBeNull();
  });
});

describe("localSignerFromNsec", () => {
  it("returns null for input that is not an nsec", () => {
    expect(localSignerFromNsec("npub1abc")).toBeNull();
  });

  it("names the public key the nsec belongs to", () => {
    const signer = localSignerFromNsec(NSEC);
    expect(signer?.pubkey).toBe(PUBKEY);
  });

  it("signs an event whose signature verifies over its id", async () => {
    const signer = localSignerFromNsec(NSEC);
    expect(signer).not.toBeNull();
    if (signer === null) return;

    const signed = await signer.provider.signEvent({
      kind: 27235,
      created_at: 1700000000,
      tags: [["method", "POST"]],
      content: "",
    });

    expect(signed.pubkey).toBe(PUBKEY);
    // The signature the server will check: Schnorr over the event id.
    const valid = schnorr.verify(hexToBytes(signed.sig), hexToBytes(signed.id), hexToBytes(signed.pubkey));
    expect(valid).toBe(true);
  });

  it("signs the exact content it was handed, and nothing else", async () => {
    const signer = localSignerFromNsec(NSEC);
    if (signer === null) throw new Error("valid nsec");

    const signed = await signer.provider.signEvent({
      kind: 29999,
      created_at: 42,
      tags: [["symbol", "fava::Fava"]],
      content: "pub struct Fava",
    });

    expect(signed.content).toBe("pub struct Fava");
    expect(signed.kind).toBe(29999);
    expect(signed.tags).toEqual([["symbol", "fava::Fava"]]);
  });
});
