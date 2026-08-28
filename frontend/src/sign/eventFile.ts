/**
 * Turning a signed event into the file that belongs in the repository.
 *
 * The hosted page has no server and writes nothing. What it produces is exactly
 * the file `.symbol-gate/approved/events/<name>.json` holds — one signed NIP-01
 * event, byte for byte what the extension returned — and hands it to the
 * reviewer to commit. `symbol-gate verify` reads that directory and nothing
 * else, so a file dropped in by hand is indistinguishable from one the local
 * review app wrote, and neither is believed until the signature is checked.
 *
 * # The name
 *
 * The store's own names are three ordinary words picked at random, retried
 * until the directory has no such file. This page cannot see the directory, so
 * it cannot retry — and the store is append-only, so a name that collided would
 * quietly destroy somebody else's approval evidence when the reviewer moved the
 * file in. Sixteen cubed is four thousand names, which a repository with a few
 * hundred events collides with often enough to matter.
 *
 * So the name is three words derived from the event id, plus eight characters
 * of that id. It reads like the others when someone asks which file, and it
 * cannot collide with anything, including a second download of the same
 * signature — which reproduces the same name rather than a second file saying
 * exactly what the first one says.
 */

import type { SignedEvent } from "@/api/types";

/**
 * The word lists, mirrored from `symbol_gate_core::approval::random_words`.
 *
 * Adjective, colour, noun — easy to read out loud when someone asks which file.
 * They are copied rather than shared because there is nothing to share them
 * through: this page never runs alongside the binary. If the Rust lists change,
 * these do not have to; nothing derives meaning from a name, and the two only
 * need to look like each other.
 */
const ADJECTIVES = [
  "quiet", "brisk", "amber", "hollow", "tidy", "eager", "narrow", "plain",
  "steady", "wry", "brave", "clear", "fond", "keen", "mild", "swift",
] as const;

const COLOURS = [
  "brass", "slate", "olive", "cobalt", "ivory", "rust", "teal", "umber",
  "ochre", "indigo", "sage", "coral", "flint", "linen", "maroon", "pewter",
] as const;

const NOUNS = [
  "lantern", "harbor", "meadow", "anchor", "beacon", "cotton", "ferry",
  "garden", "kettle", "ladder", "marble", "orchard", "pigeon", "ribbon",
  "sparrow", "thimble",
] as const;

/** The directory a downloaded event belongs in, for the instructions on screen. */
export const EVENTS_DIRECTORY = ".symbol-gate/approved/events/";

/**
 * The file name for one signed event.
 *
 * Deterministic in the event id, so the same signature always names the same
 * file however many times it is downloaded.
 */
export function eventFileName(event: SignedEvent): string {
  const id = event.id.toLowerCase();
  const adjective = ADJECTIVES[nibble(id, 0) % ADJECTIVES.length] ?? "quiet";
  const colour = COLOURS[nibble(id, 1) % COLOURS.length] ?? "brass";
  const noun = NOUNS[nibble(id, 2) % NOUNS.length] ?? "lantern";
  // Eight characters of the id, which is what makes the name unique. An event
  // id with fewer is not one this page produced, and the name is still a name.
  const suffix = id.slice(0, 8).padEnd(8, "0");
  return `${adjective}-${colour}-${noun}-${suffix}.json`;
}

/** One hex digit of the id as a number, or 0 when the id is shorter than that. */
function nibble(id: string, index: number): number {
  const parsed = Number.parseInt(id.charAt(index), 16);
  return Number.isNaN(parsed) ? 0 : parsed;
}

/**
 * The file's contents.
 *
 * Every field the extension returned, in the order the store writes them, and
 * nothing added. The event is **not** re-derived: its id is the SHA-256 of the
 * NIP-01 serialization of `kind`, `created_at`, `tags` and `content`, so
 * changing any of them here would produce a file whose signature covers
 * something else. Pretty-printed because a person is going to read this file in
 * a diff; JSON whitespace is not part of what was signed.
 */
export function eventFileContents(event: SignedEvent): string {
  return `${JSON.stringify(
    {
      id: event.id,
      pubkey: event.pubkey,
      created_at: event.created_at,
      kind: event.kind,
      tags: event.tags,
      content: event.content,
      sig: event.sig,
    },
    null,
    2,
  )}\n`;
}

/**
 * Hand the reviewer the file.
 *
 * A blob URL and a synthetic click: the page is static, so there is nowhere to
 * post this and nothing to post it to. The URL is revoked immediately after —
 * it names a signature, and a document that keeps live object URLs around keeps
 * them for the lifetime of the page.
 *
 * `documentRef` is injectable so tests can watch what was produced without a
 * download landing in someone's home directory.
 */
export function downloadEventFile(event: SignedEvent, documentRef: Document = document): void {
  const blob = new Blob([eventFileContents(event)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const anchor = documentRef.createElement("a");
  anchor.href = url;
  anchor.download = eventFileName(event);
  anchor.rel = "noopener";
  documentRef.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}
