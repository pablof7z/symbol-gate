# Review-session fixtures (frontend)

Every `.json` and `.json.gz` in this directory is a **symbolic link** to
`crates/symbol-gate-web/fixtures/`. There is one copy of each fixture, so the Rust
tests and the frontend tests can never drift apart. Edit the file in
`crates/symbol-gate-web/fixtures/`; this directory follows automatically. Do not
replace a link with a copy.

The canonical documentation — what each fixture contains, which spec requirement
and task number it serves, how to regenerate the large one, the invariants the
validator enforces, and the conventions chosen where `docs/REVIEW-API.md` left a
value open — lives in
[`crates/symbol-gate-web/fixtures/README.md`](../../crates/symbol-gate-web/fixtures/README.md).

**These are review-session fixtures**: complete `SessionResponse` documents, exactly
as `GET /api/v1/session` returns them. `fixtures/` at the repository root is a
different thing — small *source repositories* the core extracts and diffs, owned by
the core build.

## Using them

```ts
import session from "../fixtures/rust-nip29.json";
```

or, when a test needs to serve one over the network:

```ts
await page.route("**/api/v1/session", (route) =>
  route.fulfill({ json: JSON.parse(readFileSync("fixtures/rust-nip29.json", "utf8")) }));
```

Every fixture is already a valid `SessionResponse`. Do not reshape one in a test
helper — if a test needs a shape none of these has, add a fixture rather than
mutating one, so what the test asserts against stays something the server could
actually send.

## The performance fixture is gzipped

`large-surface.json.gz` is 1.20 MiB compressed and 23.7 MiB expanded, which is why
only the archive is committed. It needs `node:zlib`, so it loads in Vitest and in
Playwright's Node context, not in a browser bundle:

```ts
import { gunzipSync } from "node:zlib";
import { readFileSync } from "node:fs";

const large = JSON.parse(
  gunzipSync(readFileSync(new URL("./large-surface.json.gz", import.meta.url))).toString("utf8"),
);
```

It carries 41,153 nodes and 2,980 review items. Nothing in the app may cap or omit
items to cope with it (task 11.7): the tree virtualizes rows, the item set stays
whole.

## Quick reference

| file | what it exercises |
|---|---|
| `rust-nip29.json` | the default review session: 64 nodes, 38 items, every kind, all three operations, all three decision states, resolved/external/unresolved type references, one missing required summary |
| `rust-baseline.json` | `mode: "baseline"` — `Sign baseline` wording and the single grandfathering confirmation |
| `typescript-app.json` | the same model over TypeScript, including overloads disambiguated by `#0` / `#1` in the key |
| `ready-to-sign.json` | `readiness.ready: true` — the only state in which `Sign` is enabled, and, loaded fresh, 38 *carried* approvals |
| `policy-only-change.json` | a policy edit with no symbol change: 57 context rows, no items, `Sign` enabled, `policy.changed_since_signed: true` |
| `edge-cases.json` | truncation, key escaping, bidi and combining marks, a 500-child container, a 20-level chain, duplicate short names, and a node reattached away from its key's text |
| `large-surface.json.gz` | virtualization and render budget at 40k nodes |
| `blocked-*.json` | the one blocking screen, one file per cause |
