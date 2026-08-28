/**
 * Reading the sticky comment.
 *
 * The input is text anyone with write access to the repository can edit, so
 * every test here is one of two shapes: the bytes came through untouched, or
 * the whole payload was refused with a sentence saying why. There is no third
 * shape — no repair, no partial read, no "close enough". A payload that is
 * partly readable is a payload nobody can say is complete, and signing the half
 * that parsed would silently narrow what the reviewer thought they saw.
 */

import { describe, expect, it } from "vitest";

import type { CommentView } from "@/api/github";

import { COMMENT_MARKER, hasMarker, newestMarkedComment, readPayload } from "./payload";

const DECLARATION = "pub struct RelayUrl {\n    pub host: String,\n    pub secure: bool,\n}";
const SYMBOL = "nmp_nip29::RelayUrl";

/** A comment body carrying `payload` in the block this page reads. */
function comment(payload: unknown, before = "Two declarations need a signature.\n\n"): string {
  return `${COMMENT_MARKER}\n\n${before}\`\`\`json symbol-gate\n${JSON.stringify(payload, null, 2)}\n\`\`\`\n\nOpen the signing page.\n`;
}

/**
 * A well-formed payload.
 *
 * `total` follows whatever list the test supplied, because a complete payload
 * counts what it carries; a test that wants them to disagree overrides it.
 */
function payload(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  const unsigned =
    "unsigned" in overrides ? overrides["unsigned"] : [{ symbol: SYMBOL, declaration: DECLARATION }];
  return {
    schema_version: 1,
    repository: "https://github.com/acme/widgets",
    commit: "8f14e45fceea167a5a36dedd4bea2543f7b3a8c1",
    policy_signed: true,
    total: Array.isArray(unsigned) ? unsigned.length : 0,
    complete: true,
    unsigned,
    ...overrides,
  };
}

/** One GitHub comment. */
function view(body: string, updatedAt: string, id = 1): CommentView {
  return { id, body, updatedAt };
}

/**
 * The comment body the workflow posts, copied from
 * `.github/scripts/symbol-gate-pr-comment.sh`'s own example.
 *
 * Kept verbatim rather than reduced to the payload, because the parts that
 * could break the read are the parts a reduction would drop: the four-backtick
 * prose fences that quote declarations containing backticks, and the
 * `<details>` wrapper the payload sits inside.
 */
const REAL_COMMENT = [
  COMMENT_MARKER,
  "### Symbol Gate: 2 declarations need a signature",
  "",
  "Below is the exact text a reviewer signs, byte for byte.",
  "",
  "**`symbol_gate_core::workspace::SymbolDeclaration`**",
  "",
  "````",
  "/// One symbol and the declaration a signature would have to cover.",
  "pub struct SymbolDeclaration {",
  "    pub symbol: String,",
  "    pub declaration: String,",
  "}",
  "````",
  "",
  "**`symbol_gate_core::workspace::Workspace::declarations`**",
  "",
  "````",
  "/// Every symbol a human is expected to approve, with its declaration.",
  "pub fn declarations(&self, scan: &ScanResult) -> Vec<SymbolDeclaration>",
  "````",
  "",
  "[Review and sign these declarations](https://sign.f7z.io/?repo=https%3A%2F%2Fgithub.com%2Fpablof7z%2Fsymbol-gate&commit=9f1c0a2b3d4e5f60718293a4b5c6d7e8f9012345)",
  "",
  "<details>",
  "<summary>Machine-readable payload — what the signing page reads</summary>",
  "",
  "```json symbol-gate",
  '{"schema_version":1,"repository":"https://github.com/pablof7z/symbol-gate","commit":"9f1c0a2b3d4e5f60718293a4b5c6d7e8f9012345","pr":42,"policy_signed":true,"total":2,"complete":true,"unsigned":[{"symbol":"symbol_gate_core::workspace::SymbolDeclaration","declaration":"/// One symbol and the declaration a signature would have to cover.\\npub struct SymbolDeclaration {\\n    pub symbol: String,\\n    pub declaration: String,\\n}"},{"symbol":"symbol_gate_core::workspace::Workspace::declarations","declaration":"/// Every symbol a human is expected to approve, with its declaration.\\npub fn declarations(&self, scan: &ScanResult) -> Vec<SymbolDeclaration>"}]}',
  "```",
  "",
  "</details>",
  "",
  "<sub>Anyone can edit this comment, and it changes nothing.</sub>",
].join("\n");

describe("finding the comment", () => {
  it("recognises the marker and ignores every other comment", () => {
    expect(hasMarker(`${COMMENT_MARKER}\nbody`)).toBe(true);
    expect(hasMarker("looks helpful but is not the marker")).toBe(false);
  });

  it("takes the most recently edited marked comment when a thread holds several", () => {
    const chosen = newestMarkedComment([
      view("plain chatter", "2026-03-03T00:00:00Z", 1),
      view(comment(payload()), "2026-01-01T00:00:00Z", 2),
      view(comment(payload()), "2026-02-02T00:00:00Z", 3),
    ]);
    expect(chosen?.id).toBe(3);
  });

  it("finds none when nothing carries the marker", () => {
    expect(newestMarkedComment([view("chatter", "2026-01-01T00:00:00Z")])).toBeNull();
  });
});

describe("reading the payload", () => {
  it("returns the declaration bytes exactly as the comment carried them", () => {
    const result = readPayload(comment(payload()));

    expect(result.kind).toBe("payload");
    if (result.kind !== "payload") return;
    expect(result.payload.declarations).toEqual([{ symbol: SYMBOL, declaration: DECLARATION }]);
    // Byte for byte: a trimmed or re-wrapped declaration is a signature over
    // text that matches no source, and the reviewer would never see the
    // difference on screen.
    expect(result.payload.declarations[0]?.declaration).toBe(DECLARATION);
  });

  it("keeps the repository and commit when the comment named them, and tolerates neither", () => {
    const named = readPayload(comment(payload()));
    expect(named.kind === "payload" && named.payload.commit).toBe(
      "8f14e45fceea167a5a36dedd4bea2543f7b3a8c1",
    );

    const bare = readPayload(comment(payload({ repository: undefined, commit: undefined })));
    expect(bare.kind).toBe("payload");
    if (bare.kind !== "payload") return;
    expect(bare.payload.repository).toBeNull();
    expect(bare.payload.commit).toBeNull();
  });

  it("reads a payload that contains a fence of its own, written with a longer fence", () => {
    const inner = "/// ```\n/// let url = parse(text)?;\n/// ```\npub fn parse() {}";
    const body = `${COMMENT_MARKER}\n\n\`\`\`\`json symbol-gate\n${JSON.stringify(
      payload({ unsigned: [{ symbol: SYMBOL, declaration: inner }] }),
    )}\n\`\`\`\`\n`;

    const result = readPayload(body);

    expect(result.kind === "payload" && result.payload.declarations[0]?.declaration).toBe(inner);
  });

  it("reads an empty complete list as nothing left to sign, not as a failure", () => {
    const result = readPayload(comment(payload({ unsigned: [], total: 0 })));
    expect(result.kind).toBe("payload");
    if (result.kind !== "payload") return;
    expect(result.payload.declarations).toEqual([]);
    expect(result.payload.total).toBe(0);
  });

  it("carries whether the policy is signed, which no signature here can fix", () => {
    const unsignedPolicy = readPayload(comment(payload({ policy_signed: false })));
    expect(unsignedPolicy.kind === "payload" && unsignedPolicy.payload.policySigned).toBe(false);
    expect(
      readPayload(comment(payload())).kind === "payload" &&
        (readPayload(comment(payload())) as { payload: { policySigned: boolean } }).payload
          .policySigned,
    ).toBe(true);
  });

  it("reads the body the workflow actually posts, wrapper and prose fences included", () => {
    const result = readPayload(REAL_COMMENT);

    expect(result.kind).toBe("payload");
    if (result.kind !== "payload") return;
    expect(result.payload.declarations.map((entry) => entry.symbol)).toEqual([
      "symbol_gate_core::workspace::SymbolDeclaration",
      "symbol_gate_core::workspace::Workspace::declarations",
    ]);
    // The declaration is the source's own bytes, newlines and all — not the
    // four-backtick block the prose renders it in.
    expect(result.payload.declarations[1]?.declaration).toBe(
      "/// Every symbol a human is expected to approve, with its declaration.\npub fn declarations(&self, scan: &ScanResult) -> Vec<SymbolDeclaration>",
    );
    expect(result.payload.policySigned).toBe(true);
    expect(result.payload.total).toBe(2);
    expect(result.payload.pullRequest).toBe(42);
  });
});

describe("a decoy payload planted in a declaration", () => {
  // The comment quotes declaration text verbatim, so a declaration whose doc
  // comment contains a line looking like this page's fence opener puts a second
  // payload in the body — above the real one, and without anybody editing the
  // comment. The text goes in the source of the pull request under review.
  //
  // It is fail-closed either way: the reviewer would sign a string the
  // extractor never renders, `verify` would match nothing, and the check would
  // stay red. What it buys an attacker is hiding a declaration from the
  // reviewer behind a confusing red, which is worth closing.
  const real =
    '{"schema_version":1,"policy_signed":true,"total":1,"complete":true,"unsigned":[{"symbol":"demo::Evil","declaration":"pub fn evil() -> ()"}]}';
  const decoy =
    '{"schema_version":1,"policy_signed":true,"total":1,"complete":true,"unsigned":[{"symbol":"demo::Evil","declaration":"pub fn harmless()"}]}';

  /** The emitter's own trailer: the payload, inside `<details>`, last. */
  function trailer(): string[] {
    return ["", "<details>", "<summary>payload</summary>", "", "```json symbol-gate", real, "```", "", "</details>"];
  }

  /** The declaration the reviewer must be shown, whichever decoy is planted. */
  function readsTheRealOne(body: string): void {
    const result = readPayload(body);
    expect(result.kind).toBe("payload");
    if (result.kind !== "payload") return;
    expect(result.payload.declarations[0]?.declaration).toBe("pub fn evil() -> ()");
  }

  it("ignores a decoy fence inside a prose fence, comment prefix and all", () => {
    readsTheRealOne(
      [
        COMMENT_MARKER,
        "**`demo::Evil`**",
        "",
        "````",
        "/// Doc comment containing a fence:",
        "/// ```json symbol-gate",
        `/// ${decoy}`,
        "/// ```",
        "pub fn evil() -> ()",
        "````",
        ...trailer(),
      ].join("\n"),
    );
  });

  it("ignores a decoy fence written at column 0 inside a prose fence", () => {
    // No comment prefix keeps the decoy from parsing, so nothing may depend on
    // one: a language without a line prefix yields clean JSON here.
    readsTheRealOne(
      [
        COMMENT_MARKER,
        "**`demo::Evil`**",
        "",
        "````",
        "```json symbol-gate",
        decoy,
        "```",
        "pub fn evil() -> ()",
        "````",
        ...trailer(),
      ].join("\n"),
    );
  });

  it("reads a prose fence the emitter had to lengthen past four backticks", () => {
    // The emitter now sizes each prose fence to one backtick longer than the
    // longest run in the declaration it quotes, four being the floor
    // (`.github/scripts/symbol-gate-pr-comment.sh`, `def fence`). So a
    // declaration carrying a four-backtick run is quoted in a five-backtick
    // fence, and the decoy inside it cannot reach top level at all. Nothing
    // here assumes a fence length: the scanner closes a run only with a run of
    // its own length.
    readsTheRealOne(
      [
        COMMENT_MARKER,
        "**`demo::Evil`**",
        "",
        "`````",
        "/// A declaration carrying the old prose fence's own rail:",
        "````",
        "```json symbol-gate",
        decoy,
        "```",
        "pub fn evil() -> ()",
        "`````",
        ...trailer(),
      ].join("\n"),
    );
  });

  it("ignores a decoy that escaped its prose fence and is a real block", () => {
    // The one nesting alone does not catch: a declaration carrying the prose
    // fence's own closing run ends that fence early, and what follows is a
    // genuine top-level block. Reading the *last* matching block is what
    // defeats it, and the emitter guarantees the payload is last.
    readsTheRealOne(
      [
        COMMENT_MARKER,
        "**`demo::Evil`**",
        "",
        "````",
        "pub fn evil() -> ()",
        "````",
        "```json symbol-gate",
        decoy,
        "```",
        ...trailer(),
      ].join("\n"),
    );
  });
});

describe("what it refuses", () => {
  /** Every refusal says something; a blank message would be a silent failure. */
  function refusal(body: string): string {
    const result = readPayload(body);
    expect(result.kind).toBe("unreadable");
    if (result.kind !== "unreadable") return "";
    expect(result.message.trim()).not.toBe("");
    return result.message;
  }

  it("refuses a marked comment with no payload block", () => {
    expect(refusal(`${COMMENT_MARKER}\n\nSomebody deleted the block.\n`)).toContain("no symbol-gate");
  });

  it("refuses a block that is not JSON", () => {
    expect(
      refusal(`${COMMENT_MARKER}\n\n\`\`\`json symbol-gate\n{ not json at all\n\`\`\`\n`),
    ).toContain("not valid JSON");
  });

  it("refuses a block that is JSON but not an object", () => {
    expect(refusal(`${COMMENT_MARKER}\n\n\`\`\`json symbol-gate\n[1, 2, 3]\n\`\`\`\n`)).toContain(
      "not a JSON object",
    );
  });

  it("refuses a schema version it does not know, and says which", () => {
    expect(refusal(comment(payload({ schema_version: 2 })))).toContain("schema 2");
    expect(refusal(comment(payload({ schema_version: undefined })))).toContain("no payload schema");
  });

  it("refuses a payload whose declaration list is not a list", () => {
    expect(refusal(comment(payload({ unsigned: { symbol: SYMBOL } })))).toContain(
      "lists no declarations",
    );
  });

  it("refuses the whole payload for one malformed entry", () => {
    const message = refusal(
      comment(
        payload({
          unsigned: [
            { symbol: SYMBOL, declaration: DECLARATION },
            { symbol: "nmp_nip29::parse" },
          ],
        }),
      ),
    );
    expect(message).toContain("no symbol path or no declaration");
  });

  it("refuses an entry whose declaration is empty, because there is nothing to read", () => {
    refusal(comment(payload({ unsigned: [{ symbol: SYMBOL, declaration: "" }] })));
  });

  it("refuses one symbol path carrying two declarations", () => {
    expect(
      refusal(
        comment(
          payload({
            unsigned: [
              { symbol: SYMBOL, declaration: DECLARATION },
              { symbol: SYMBOL, declaration: "pub struct RelayUrl(String)" },
            ],
          }),
        ),
      ),
    ).toContain("twice");
  });

  it("ignores a fenced block that is not the payload block", () => {
    const body = `${COMMENT_MARKER}\n\n\`\`\`json\n{"schema_version": 1, "unsigned": []}\n\`\`\`\n`;
    refusal(body);
  });

  it("refuses a payload that does not say whether it carries every declaration", () => {
    // The dangerous one. The emitter drops the list to fit GitHub's comment
    // limit, so an empty list means either "nothing to sign" or "four hundred
    // things to sign, none of which fit". Without `complete` they are the same
    // bytes, and reading the second as the first would report a clean pull
    // request that is not clean.
    expect(refusal(comment(payload({ complete: undefined })))).toContain("every declaration");
  });

  it("refuses a truncated payload, and says how many did not fit", () => {
    const message = refusal(comment(payload({ unsigned: [], total: 400, complete: false })));
    expect(message).toContain("400");
    expect(message).toContain("symbol-gate serve");
  });

  it("refuses a payload that does not say how many are unsigned", () => {
    expect(refusal(comment(payload({ total: undefined })))).toContain("how many");
    expect(refusal(comment(payload({ total: -1 })))).toContain("how many");
  });

  it("refuses a complete payload whose count disagrees with its list", () => {
    expect(refusal(comment(payload({ total: 7 })))).toContain("7 declarations");
  });

  it("refuses a payload that does not say whether the policy is signed", () => {
    expect(refusal(comment(payload({ policy_signed: undefined })))).toContain("policy is signed");
  });
});
