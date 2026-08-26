# `change-examples` (Rust)

**One line:** adds a `# Examples` section with two fenced code blocks — one plain, one `no_run` — to `ReadRequest`, leaving its summary untouched and adding no other prose.

Drives tasks.md 3.2 and 4.1 (`add-rustdoc-support`).

## What it changes

`crates/nmp-query/src/query.rs` only: adds an `# Examples` section between the
summary and the `#[derive(...)]` attribute, containing a plain fenced block
and a second, `no_run`-annotated block that references `ReadRequest::new`.

## Expected surface effect

`changed`:
- `pkg:nmp-query/mod:query/struct:ReadRequest` — `examples` only. `summary` is unchanged, and the only prose in the doc comment sits inside the `# Examples` section (a one-line lead-in to the second block), which is not itself promoted anywhere — the section's fenced code is what becomes reviewable, not its connective prose — so `extended_documentation` stays absent.
- Two examples, in source order: the first with an empty info string, the second with info string `no_run`.

`added` / `removed`: none. No other symbol reopens.
