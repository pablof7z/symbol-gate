/**
 * Signing in the browser with a private key held in memory.
 *
 * The fallback for when no NIP-07 extension is present: the reviewer pastes an
 * `nsec`, and this derives a signer from it that produces the same signed events
 * an extension would. The secret is decoded once into the closure of
 * {@link LocalSigner.provider} and never leaves it — not to storage, not to the
 * server. Only signatures and public keys, exactly as with an extension, ever
 * go anywhere. When the signer is dropped, so is the key; nothing persists it,
 * so a reload asks for it again.
 *
 * The crypto is the audited @noble/@scure primitives, the same ones the Nostr
 * ecosystem builds on. The event id is the NIP-01 serialization hashed with
 * SHA-256, byte-for-byte what an extension and the server both recompute.
 */

import { schnorr } from "@noble/curves/secp256k1";
import { sha256 } from "@noble/hashes/sha256";
import { bytesToHex, hexToBytes, utf8ToBytes } from "@noble/hashes/utils";
import { bech32 } from "@scure/base";

import type { NostrProvider } from "./nostr";
import type { SignedEvent, UnsignedEvent } from "./types";

/** The human-readable prefix of a Nostr secret key. */
const NSEC_PREFIX = "nsec";

/**
 * Decode an `nsec` into its 32-byte secret, or `null` if it is not one.
 *
 * Anything that is not a well-formed `nsec` — an `npub`, a hex string, a typo —
 * returns `null` rather than throwing, so the caller shows "not a private key"
 * instead of a stack trace. The bytes are the caller's to guard from here.
 */
export function nsecToSecretKey(nsec: string): Uint8Array | null {
  const trimmed = nsec.trim();
  if (!trimmed.startsWith(`${NSEC_PREFIX}1`)) return null;
  try {
    const decoded = bech32.decode(trimmed as `${string}1${string}`, 1000);
    if (decoded.prefix !== NSEC_PREFIX) return null;
    const bytes = bech32.fromWords(decoded.words);
    if (bytes.length !== 32) return null;
    return Uint8Array.from(bytes);
  } catch {
    return null;
  }
}

/** The NIP-01 event id: SHA-256 of the canonical `[0, …]` serialization. */
function eventId(pubkey: string, event: UnsignedEvent): string {
  const serialized = JSON.stringify([
    0,
    pubkey,
    event.created_at,
    event.kind,
    event.tags,
    event.content,
  ]);
  return bytesToHex(sha256(utf8ToBytes(serialized)));
}

/** A signer holding a secret key in memory, and the key's public half. */
export interface LocalSigner {
  /** The signer to hand to the login flow and the approval path. */
  provider: NostrProvider;
  /** The x-only public key, lowercase hex — what the signatures will name. */
  pubkey: string;
}

/**
 * Build an in-memory signer from an `nsec`, or `null` if it is not valid.
 *
 * The returned `provider` closes over the secret; nothing else can reach it.
 * Each `signEvent` computes the id from the content it is given and signs that,
 * so — like an extension — it can only ever produce a signature over exactly the
 * declaration it was handed.
 */
export function localSignerFromNsec(nsec: string): LocalSigner | null {
  const secret = nsecToSecretKey(nsec);
  if (secret === null) return null;

  const pubkey = bytesToHex(schnorr.getPublicKey(secret));
  const provider: NostrProvider = {
    async signEvent(unsigned: UnsignedEvent): Promise<SignedEvent> {
      const id = eventId(pubkey, unsigned);
      const sig = bytesToHex(schnorr.sign(hexToBytes(id), secret));
      return { ...unsigned, id, pubkey, sig };
    },
  };
  return { provider, pubkey };
}
