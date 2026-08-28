/**
 * Reading the unsigned declarations out of a pull request's sticky comment.
 *
 * The input is a Markdown comment body fetched from GitHub's public API. It is
 * **text anyone with write access to the repository can edit**, and this module
 * treats it that way: it parses, it refuses, and it never repairs. Every
 * failure is a value with a sentence in it, because a reviewer who is shown
 * nothing cannot tell a pull request with no unsigned declarations from a page
 * that failed to read one.
 *
 * # Why reading untrusted text is safe here
 *
 * Nothing downstream believes it. The declaration text becomes a Nostr event's
 * `content` verbatim, and `symbol-gate verify` re-derives every declaration
 * from source and compares byte for byte against a key named outside the
 * repository. A signature over text somebody doctored matches no declaration:
 * the symbol stays unapproved and the gate stays red. So the worst a tampered
 * comment achieves is wasting a reviewer's signature on text that approves
 * nothing — visible, not silent, and not a path to approval.
 *
 * What this module must therefore get right is narrow and total: the bytes it
 * reports are exactly the bytes that were in the comment. It does not trim
 * them, does not normalize line endings, and does not re-serialize them.
 */

import type { CommentView } from "@/api/github";

/**
 * The hidden marker the workflow writes into its sticky comment.
 *
 * Shared with `.github/scripts/symbol-gate-pr-comment.sh`, which writes it as
 * the literal first line of the body. It is an HTML comment, so it is invisible
 * in the rendered thread and survives GitHub's Markdown untouched. Finding the
 * comment by marker rather than by author or position means a thread with a
 * hundred other comments in it costs nothing.
 *
 * It does not say "unsigned": the same comment is edited down to a payload with
 * nothing left to sign rather than being deleted, so the marker names the
 * comment rather than its current contents.
 */
export const COMMENT_MARKER = "<!-- symbol-gate:pr-comment:v1 -->";

/** The payload schema this page can read. A newer one is refused, not guessed at. */
export const PAYLOAD_SCHEMA_VERSION = 1;

/** One declaration a reviewer has not signed yet. */
export interface UnsignedDeclaration {
  /** The readable symbol path. Becomes the event's `["symbol", …]` tag. */
  symbol: string;
  /** The declaration, verbatim. Becomes the event's `content`, unmodified. */
  declaration: string;
}

/** Everything the sticky comment carries. */
export interface UnsignedPayload {
  /** The repository the comment was written for, when it named one. */
  repository: string | null;
  /** The commit the declarations were extracted from, when it named one. */
  commit: string | null;
  /**
   * The pull request the comment was written for, when it named one.
   *
   * It cannot be used to find the comment — the comment is where it is read
   * from — so it is only ever a cross-check against the link the reviewer
   * followed.
   */
  pullRequest: number | null;
  /**
   * Whether a trusted key has signed the current extraction policy.
   *
   * `false` is a blocker no signature produced here can clear. The policy is
   * signed as its own event whose content is the canonical policy projection,
   * `verify` refuses before running an extractor without it, and that
   * projection is not in this payload — so the page cannot construct the event
   * and cannot offer to sign it. It says so and names the command that can.
   */
  policySigned: boolean;
  /** How many declarations the comment says are unsigned. */
  total: number;
  /** The declarations, in the order the comment listed them. */
  declarations: UnsignedDeclaration[];
}

/** What reading a comment body produced. */
export type PayloadResult =
  | { kind: "payload"; payload: UnsignedPayload }
  /** The body is not something this page can read, and here is why in one line. */
  | { kind: "unreadable"; message: string };

/** Whether a comment body carries the marker. */
export function hasMarker(body: string): boolean {
  return body.includes(COMMENT_MARKER);
}

/**
 * The marked comment to read, of however many there are.
 *
 * A sticky comment is edited in place, so there should be exactly one. If a
 * thread somehow holds several — a workflow that ran under two configurations,
 * a comment somebody copied — the most recently edited one is the one that
 * describes the commit now, and picking it deterministically beats picking
 * whichever GitHub happened to list first.
 */
export function newestMarkedComment(comments: readonly CommentView[]): CommentView | null {
  let best: CommentView | null = null;
  for (const comment of comments) {
    if (!hasMarker(comment.body)) continue;
    if (best === null || comment.updatedAt > best.updatedAt) best = comment;
  }
  return best;
}

/**
 * Read the payload out of one comment body.
 *
 * Refuses the whole comment rather than reading part of it. A payload with one
 * malformed entry is a payload nobody can say is complete, and signing the
 * entries that happened to parse would silently narrow what the reviewer
 * thought they were looking at.
 */
export function readPayload(body: string): PayloadResult {
  const block = findPayloadBlock(body);
  if (block === null) {
    return {
      kind: "unreadable",
      message: "The comment carries the Symbol Gate marker but no symbol-gate JSON block.",
    };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(block);
  } catch {
    return { kind: "unreadable", message: "The comment's symbol-gate block is not valid JSON." };
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return { kind: "unreadable", message: "The comment's symbol-gate block is not a JSON object." };
  }
  const record = parsed as Record<string, unknown>;

  const version = record["schema_version"];
  if (version !== PAYLOAD_SCHEMA_VERSION) {
    return {
      kind: "unreadable",
      message:
        typeof version === "number"
          ? `This comment was written for payload schema ${version}; this page reads ${PAYLOAD_SCHEMA_VERSION}.`
          : "The comment's symbol-gate block names no payload schema version.",
    };
  }

  // `complete` is load-bearing and is therefore required rather than defaulted.
  // The emitter drops the declaration list to fit GitHub's 65536-character
  // comment limit, and an empty list means two opposite things: nothing is left
  // to sign, or four hundred things are and none of them fit. A payload with no
  // `complete` cannot be told apart, so it is refused rather than guessed at.
  const complete = record["complete"];
  if (typeof complete !== "boolean") {
    return {
      kind: "unreadable",
      message:
        "The comment's symbol-gate block does not say whether it carries every declaration.",
    };
  }
  const total = record["total"];
  if (typeof total !== "number" || !Number.isInteger(total) || total < 0) {
    return {
      kind: "unreadable",
      message: "The comment's symbol-gate block does not say how many declarations are unsigned.",
    };
  }
  if (!complete) {
    return {
      kind: "unreadable",
      message: `This pull request has ${total} unsigned declarations, too many for one GitHub comment to carry. Review them with symbol-gate serve in a checkout.`,
    };
  }

  const policySigned = record["policy_signed"];
  if (typeof policySigned !== "boolean") {
    return {
      kind: "unreadable",
      message: "The comment's symbol-gate block does not say whether the policy is signed.",
    };
  }

  const entries = record["unsigned"];
  if (!Array.isArray(entries)) {
    return { kind: "unreadable", message: "The comment's symbol-gate block lists no declarations." };
  }
  if (entries.length !== total) {
    // A complete payload counts what it carries. A disagreement means somebody
    // edited one of the two, and there is no way to tell which.
    return {
      kind: "unreadable",
      message: `The comment says ${total} declarations are unsigned and lists ${entries.length}.`,
    };
  }

  const declarations: UnsignedDeclaration[] = [];
  const seen = new Set<string>();
  for (const entry of entries) {
    const declaration = readDeclaration(entry);
    if (declaration === null) {
      return {
        kind: "unreadable",
        message: "The comment lists an entry with no symbol path or no declaration text.",
      };
    }
    if (seen.has(declaration.symbol)) {
      // One symbol path with two declarations makes "sign this symbol"
      // ambiguous, and `verify` refuses a surface with a collision in it too.
      return {
        kind: "unreadable",
        message: "The comment lists the same symbol path twice.",
      };
    }
    seen.add(declaration.symbol);
    declarations.push(declaration);
  }

  return {
    kind: "payload",
    payload: {
      repository: optionalString(record["repository"]),
      commit: optionalString(record["commit"]),
      pullRequest: optionalPositiveInteger(record["pr"]),
      policySigned,
      total,
      declarations,
    },
  };
}

/**
 * The contents of the fenced block carrying the payload.
 *
 * Two rules, and both exist because the comment quotes declaration text
 * verbatim — so a declaration whose doc comment contains a line that looks like
 * this page's own fence opener puts a **decoy payload in the body, above the
 * real one**. Nobody has to edit the comment to do it: the text goes in the
 * source of the pull request under review.
 *
 * **Fences nest, and a run of backticks only closes the run that opened it.**
 * The expression matches an opening run, then the shortest content ending at a
 * closing run of the same length, and consumes the whole block before looking
 * for the next opener. So a three-backtick decoy inside a four-backtick prose
 * fence is content, never an opener — which is the case whether or not the
 * decoy's lines carry a comment prefix.
 *
 * **The last matching block wins, not the first.** Nesting alone is not enough:
 * a declaration containing the prose fence's own closing run escapes that
 * fence, and its decoy is then a real top-level block. Every such decoy sits in
 * the prose, which the emitter writes above the `<details>` block, and
 * `.github/scripts/symbol-gate-pr-comment.sh` guarantees the payload is the
 * last fenced block in the body — nothing but a `<sub>` disclaimer follows it.
 * Reading the last one defeats every decoy that can be planted from source.
 *
 * A fence written with more than three backticks is honoured throughout,
 * because GitHub honours it and the emitter uses four for prose.
 */
function findPayloadBlock(body: string): string | null {
  const fence = /(^|\n)(`{3,})([^\n]*)\n([\s\S]*?)\n\2[ \t]*(?=\n|$)/g;
  let found: string | null = null;
  for (const match of body.matchAll(fence)) {
    const info = (match[3] ?? "").trim().split(/\s+/);
    if (info.includes("symbol-gate")) found = match[4] ?? null;
  }
  return found;
}

/** One entry, or `null` if it is not one. */
function readDeclaration(entry: unknown): UnsignedDeclaration | null {
  if (typeof entry !== "object" || entry === null || Array.isArray(entry)) return null;
  const record = entry as Record<string, unknown>;
  const symbol = record["symbol"];
  const declaration = record["declaration"];
  if (typeof symbol !== "string" || symbol.trim() === "") return null;
  // An empty declaration is refused: there would be nothing on screen for the
  // reviewer to read, and a signature over "" is a signature over nothing.
  if (typeof declaration !== "string" || declaration === "") return null;
  return { symbol, declaration };
}

/** A string field, or `null` when absent or of the wrong type. */
function optionalString(value: unknown): string | null {
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

/** A positive integer field, or `null` when absent or not one. */
function optionalPositiveInteger(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : null;
}
