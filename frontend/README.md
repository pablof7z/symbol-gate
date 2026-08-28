# Symbol Gate frontend

The browser half of `symbol-gate review`. React 19 + TypeScript + Vite 6 +
Tailwind CSS 3, built to a static bundle that is embedded in the `symbol-gate`
Rust binary and served from `127.0.0.1` by the local review process.

The product is the symbol tree. Read
`openspec/changes/build-symbol-gate-webapp/design.md` and
`docs/WEBAPP-WORKER-CONTRACT.md` before adding anything to this directory.

## Develop

```sh
npm install
npm run dev        # vite dev server on http://127.0.0.1:5173
npm run typecheck  # tsc --noEmit over src, then over the build configs
npm run lint       # eslint (flat config)
npm test           # vitest run
npm run build      # production bundle into ./dist
npm run preview    # serve ./dist locally
npm run e2e        # tsc over e2e/, then Playwright against the built bundle

npm run dev:sign   # the hosted signing page, on http://127.0.0.1:5175
npm run build:sign # the hosted signing page into ./dist-sign
```

`npm run e2e` serves `dist/` from its own loopback origin, so run
`npm run build` first — the harness tests the production bundle, never the dev
server.

There is **no Node.js requirement at runtime**. Node exists only to produce
`dist/`.

## The hosted signing page — a second entry point

`sign/index.html` + `src/sign/**` + `vite.sign.config.ts` build a **separate**
static page into `dist-sign/`. It is the pull request case: a reviewer looking
at somebody else's branch, on a machine with no checkout. It reads the
workflow's sticky comment through GitHub's public API, shows each unsigned
declaration, and signs with the same `src/api/nostr.ts` boundary the review app
uses.

    https://sign.f7z.io/?repo=<repo-url>&commit=<sha>[&pr=<number>]

**It is not a route in the review app, and must not become one.** The review
app's Content Security Policy is `connect-src 'self'`, sent as a real header by
the local Rust process; this page must reach `https://api.github.com`. Sharing
one bundle would mean widening the local app's policy for a page the local app
never serves. Beyond that, every path in the review app assumes a local server —
the versioned API, the session store, the event stream, the write endpoints —
and none of it exists here. `dist/` is embedded into the `symbol-gate` binary
and hashed by the Rust build; `dist-sign/` is deployed to a static host and
stays out of it.

What holds across both:

- **The private key never leaves the extension.** `src/api/nostr.ts` is the only
  NIP-07 boundary and there is no second one.
- **The declaration renders in a `<pre>`** and reaches the extension byte for
  byte. Re-serializing it would sign different bytes.
- **Nothing says approved or verified.** A signature here is not even stored:
  the page has no server, so it hands the reviewer the event file to commit.
- **No remote assets.** The one origin is `api.github.com`, in `connect-src`.

Two things are specific to it:

- **Everything it reads is untrusted, on purpose.** A sticky comment is text
  anyone with write access can edit. `symbol-gate verify` re-derives every
  declaration from the source and compares byte for byte against a key named
  outside the repository, so a signature over doctored text matches no
  declaration and the gate stays red. The page says this in one line
  (`UNTRUSTED_NOTE`); it is not a banner and not a dialog, because it is the
  design rather than an alarm.
- **Requests are scarce.** GitHub's unauthenticated API allows roughly sixty an
  hour for the whole IP address. A load costs two requests, or one when the link
  carries `&pr=`. **Nothing retries** — when the budget is spent the page says
  so, says when GitHub said it returns, and waits for the reviewer to press
  `Try again`.

The comment format is shared with
`.github/scripts/symbol-gate-pr-comment.sh`, which owns the emitting side.
`src/sign/payload.ts` is the whole reader, and three of its rules exist because
getting them wrong would report a clean pull request that is not clean:

- **`complete: false` is refused, not read as an empty list.** The emitter drops
  the declaration list to fit GitHub's 65536-character comment limit, so
  `unsigned: []` means either "nothing to sign" or "four hundred things to sign,
  none of which fit". `complete` is the only thing separating them, and a
  payload without it is refused rather than guessed at.
- **`policy_signed: false` is stated and does not block.** `verify` refuses
  before running an extractor without a trusted signature over the current
  policy, and that policy event's content is the canonical policy projection —
  which the comment does not carry, so this page cannot offer to sign it. The
  declarations stay signable because those signatures keep counting once
  somebody signs the policy with `symbol-gate serve`.
- **The `symbol` field goes on the event's tag verbatim.** It is
  `symbol_path()` output (`symbol_gate_core::workspace::SymbolDeclaration`), not
  the internal `SymbolKey`. Nothing here reconstructs it from a shape.
- **The payload is the _last_ fenced `symbol-gate` block, never the first.** The
  comment quotes declaration text verbatim, so a declaration whose doc comment
  contains a line looking like the fence opener plants a decoy payload above the
  real one — from the source of the pull request under review, with no comment
  editing at all. Fence nesting handles a decoy inside a prose fence; a
  declaration carrying the prose fence's own closing run escapes it, and reading
  the last block is what catches that. The emitter guarantees the payload is
  last, inside `<details>`, with only a `<sub>` disclaimer after it.

An absent comment never means "nothing to sign": a pull request from a fork gets
a read-only token and no comment at all, and a run whose `review list` failed
posts none either.

## How the bundle reaches the Rust binary

`crates/symbol-gate-web/build.rs` (owned by W-ASSETS) reads `frontend/dist` and
generates the embedded asset table compiled into `assets.rs`. The Rust build
hashes the bundle, so **the production build must be byte-reproducible**.

What keeps it reproducible:

- asset filenames are `[name]-[hash]` where the hash is content-derived
  (`vite.config.ts`), never a timestamp or counter;
- `build.sourcemap: false`;
- every dependency in `package.json` is pinned to an exact version — no `^`,
  no `~` — and `package-lock.json` is committed;
- nothing in the source reads the clock, the environment, or a random number at
  build time.

Re-verify determinism after any dependency or config change:

```sh
npx vite build --outDir dist-a --emptyOutDir
npx vite build --outDir dist-b --emptyOutDir
(cd dist-a && find . -type f | sort | xargs shasum -a 256 | shasum -a 256)
(cd dist-b && find . -type f | sort | xargs shasum -a 256 | shasum -a 256)
```

The two digests must match. If they do not, the Rust asset embedding will
produce a different binary on every build; fix the cause, do not paper over it.

## No remote assets

The app loads no remote script, stylesheet, font, image, or analytics — ever.

- Fonts are **system stacks only** (`tailwind.config.ts` → `fontFamily`). Do not
  self-host a webfont and do not link one.
- Icons come from `lucide-react`, which compiles to inline SVG components. Do
  not add an icon library that fetches a sprite sheet.
- The favicon in `index.html` is an inline `data:` URI.
- No `<link rel="preconnect">`, no CDN `<script>`, no `@import url(...)`.

Re-verify after any dependency change, from `dist/`:

```sh
grep -roE "https?://[^\"' )]+" .
grep -rnoE "//fonts\.|cdn\.|googleapis|gstatic|unpkg|jsdelivr|cdnjs|preconnect|dns-prefetch|@import|analytics|gtag|@font-face|url\(//|url\(http" .
```

Expected output today, and the only output that may be accepted without
investigation:

- `http://www.w3.org/...` XML namespace URIs (SVG/MathML namespaces; never
  fetched);
- `https://react.dev/errors/` inside React's minified error message text;
- `preconnect` / `dns-prefetch` as the names of React DOM's
  `ReactDOM.preconnect` / `ReactDOM.prefetchDNS` APIs, which this application
  never calls;
- `https://github.com/highlightjs/...` inside highlight.js's own minified
  warning/error message text, never fetched.

Anything else is a regression.

## Content Security Policy

The Rust server sends this as a real response header on every HTML response and
**the header is the authority** (`docs/REVIEW-API.md`). `index.html` carries the
same policy in a `<meta http-equiv>` as defence in depth, so that a bundle
opened outside the server is still constrained.

```
default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:;
font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none';
frame-ancestors 'none'
```

`style-src` has **no `'unsafe-inline'`**. That is a real constraint on what you
may add, and it was verified against Chrome rather than assumed:

- ✅ **React inline `style` props are fine.** React applies them through CSSOM
  (`element.style.foo = …`), which CSP does not police. Radix's positioning
  transforms and `--radix-*` variables work normally.
- ✅ **Tailwind is fine.** It compiles to a stylesheet file served from `self`.
- ❌ **A `<style>` element injected at runtime is blocked**, however it was
  created. Do not add a CSS-in-JS library (styled-components, emotion, sonner's
  bundled stylesheet, …). If a candidate library injects `<style>`, drop the
  library; do not add `'unsafe-inline'`.

Two libraries in the tree contain such an injection path:

| Path | Status |
| --- | --- |
| `react-resizable-panels` global drag cursor | **Neutralised.** `src/components/ui/resizable.tsx` calls `disableGlobalCursorStyles()` at module load and puts `cursor-col-resize` / `cursor-row-resize` on the handle instead. Verified absent from the built bundle's live code path. |
| `@radix-ui/react-scroll-area` viewport scrollbar hiding | **Neutralised.** The primitive mounts a `<style>` with every viewport (`ScrollAreaViewportStyle`, `dangerouslySetInnerHTML`); it is dropped, and without it the native scrollbars stay visible next to Radix's own. The same four declarations now live in `globals.css` under `[data-radix-scroll-area-viewport]` — plain attribute selectors that behave identically from a stylesheet — so the primitive's blocked copy is inert. Do not delete them: this breaks in production only, and no test will catch it. |
| `react-style-singleton`, via `react-remove-scroll`, via `@radix-ui/react-dialog` | **Live, and blocked by the policy** when a *modal* Dialog opens — that is `Sheet` and `CommandDialog`. Consequence is limited to background scroll-lock and scrollbar-gutter compensation, plus one console CSP report. Focus trapping, dismissal, `aria-modal` and keyboard behaviour are unaffected. Radix's non-modal branch (`<Dialog modal={false}>`) renders no overlay and no `RemoveScroll` at all, so it avoids the injection entirely — at the cost of the focus trap. Do not switch to it without a decision on the accessibility trade-off. |

Nothing else in the bundle creates a stylesheet at runtime. React DOM contains a
`<style href precedence>` code path that this application never triggers.

## Owned shadcn primitives

`src/components/ui/**` is checked in and owned by this repository. Regenerate a
file only deliberately; a few have local edits (see above and below).

**One primitive family: Radix UI.** Do not introduce Base UI or React Aria.

Installed on purpose:

`Button`, `Textarea`, `Tabs`, `Popover`, `Command`, `Tooltip`, `ScrollArea`,
`Collapsible`, `Resizable`, `Sheet`, `Toast` (+ `Toaster`, `useToast`).

Pulled in transitively and kept only for that reason:

- `dialog.tsx` — `Sheet` and `CommandDialog` are both built on
  `@radix-ui/react-dialog`.
- `src/hooks/use-toast.ts` — the state store the shadcn `Toast` requires.

**Do not add** `Sidebar`, `Card`, `Data Table`, `Breadcrumb`, `Badge`,
`Accordion`, `Alert`, `Avatar`, or a `Dialog`-as-confirmation. They are excluded
because they are generic application chrome that does not represent anything in
the symbol model: the design forbids sidebars, cards, tables, breadcrumbs,
persistent counters and decorative badges on the review surface, and the signing
flow deliberately has no confirmation dialog. Wanting one "for later" is not a
reason.

Local edits to generated files:

- `resizable.tsx` — `disableGlobalCursorStyles()` plus cursor classes (CSP).
- `hooks/use-toast.ts` — `toastId?: … | undefined` for
  `exactOptionalPropertyTypes`.

## Design tokens

Restraint is the design. No gradients, no decorative shadows, no rounded-card
aesthetic (`--radius` is 2px and nothing may raise it). Hierarchy comes from
type scale, weight and a low-chroma neutral palette.

All tokens live in `src/styles/globals.css`. `index.html` links that file
directly, so **do not import `globals.css` from `main.tsx`** — it would ship
twice.

### Theme

shadcn's own token names (`--background`, `--foreground`, `--muted`,
`--popover`, `--border`, `--input`, `--primary`, `--secondary`, `--accent`,
`--destructive`, `--ring`, `--radius`) are defined so the primitives work
unmodified. Values are HSL triplets, consumed as `hsl(var(--token))`.

Dark mode is supported three ways at once, and `dark:` utilities fire for all
three: `prefers-color-scheme: dark` (system default), an explicit `.dark` class,
and an explicit `.light` class that opts back out of the system preference.

### Content roles — use these, do not invent your own

| Token | Tailwind | Use |
| --- | --- | --- |
| `--sg-name` | `text-sg-name` + `text-sg-name` size | Symbol names. The dominant content. |
| `--sg-type` | `text-sg-type` + `text-sg-type` size | Type references and declaration shapes. Dominant with names. |
| `--sg-secondary` | `text-sg-secondary` | Declaration kind, labels, section headings. Must stay quieter than names. |
| `--sg-muted` | `text-sg-muted` | Fact labels, and the empty marker slot. |

Type scale (`fontSize`): `sg-name` (0.8125rem/600), `sg-type` (0.8125rem/400),
`sg-summary` (0.75rem), `sg-secondary` (0.6875rem), `sg-ui` (0.8125rem/500).
Names and types are set in `font-mono`; prose is `font-sans`.

Spacing: `sg-row` (row height), `sg-indent` (one hierarchy level),
`sg-gutter`.

### State roles — colour is redundant, the glyph is required

Row state must **never** be communicated by colour alone. Each state ships as a
paired token and glyph; `.sg-marker` sizes the slot and the component writes the
glyph as a real text node, so it reaches the accessibility tree, the clipboard
and a test's rendered output rather than existing only where a stylesheet was
applied:

| State | Glyph | Colour token | Accessible word |
| --- | --- | --- | --- |
| selected for signing | `◆` | `--sg-selected` | `selected for signing` |
| signature stored | `✓` | `--sg-signed` | `signature stored` |
| question asked | `?` | `--sg-asked` | `question asked` |
| answered | `!` | `--sg-asked` | `answered` |

There are only three states and the absence of each is the fourth; an untouched
row carries no marker at all and must stay visually empty.

**`signature stored` is not `approved`.** It says an event covering this exact
declaration text is in the repository. Nothing in the browser checked who signed
it, and a coding agent with write access can produce such an event at will;
`symbol-gate verify` decides, against a key named from outside the repository.
No string anywhere in this application may say a symbol is approved or verified.

The marker is decorative: give it `aria-hidden` and put the accessible name on
the row itself, so assistive technology hears the state once, from the tree
semantics, rather than twice.

Every `--sg-*` foreground token clears 4.5:1 against both `--background` and
`--accent`, which is the fill of the row the cursor is on. A row a reviewer is
looking at must not be the one whose kind label they cannot read.

### Motion

`prefers-reduced-motion: reduce` disables animations, transitions and smooth
scrolling globally in `globals.css`. Do not re-enable motion locally.

## Test harness

Vitest, `environment: "jsdom"`, `globals: true`. `vitest.setup.ts` registers
`@testing-library/jest-dom`, React Testing Library's `cleanup`, and the
`vitest-axe` matchers (`expect(await axe(container)).toHaveNoViolations()`).
`vitest.config.ts` merges `vite.config.ts`, so the `@/*` alias and the React
plugin can never drift between the app build and the tests.

Colocate component tests next to the component (`*.test.tsx`).
`src/lib/utils.test.ts` is only a harness smoke test.

jsdom implements no layout, so `vitest.setup.ts` also installs inert stubs for
the DOM APIs our primitives call on mount. Each has a real consumer — do not add
your own copy, and do not assume they do anything:

| Stub | Reached by |
| --- | --- |
| `ResizeObserver` | Radix `ScrollArea`, Radix `use-size` (Toast, Popover), cmdk `CommandList` |
| `Element.prototype.scrollIntoView` | cmdk, on every selection change |
| `hasPointerCapture` / `setPointerCapture` / `releasePointerCapture` | Radix `ScrollArea`, Radix `Toast` |
| `matchMedia` | `react-resizable-panels` (coarse-pointer query) |

They report no geometry and never fire. A test that needs real layout needs
Playwright (`e2e/`), not a richer fake.

## Path alias

`@/*` → `./src/*`, wired identically in `tsconfig.json`, `tsconfig.node.json`,
`vite.config.ts` and (through the merge) `vitest.config.ts`.
