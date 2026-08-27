# Rust syntax Symbol Gate extracts

Only the forms below are read. Anything else is not extracted — including a trailing `// comment` on the same line as a declaration, which no indexer reports and Symbol Gate therefore never sees.

## Where a description goes

`///` above a declaration describes that declaration. `//!` at the top of a file describes the module. A crate's `description` in `Cargo.toml` describes the package when no `//!` gives it one.

```rust
//! Relay addressing and NIP-29 group vocabulary.

/// A validated relay websocket address.
pub struct RelayUrl {
    /// Host portion, without a scheme.
    pub host: String,
}

/// A group identifier scoped to the relay that hosts it.
pub enum Scope {
    /// Every relay the client knows.
    Everything,
}
```

The first non-empty paragraph becomes the summary. Everything after it, excluding `# Examples`, becomes extended documentation. Both are signed.

## Parameters, generics, lifetimes

These have no doc comment of their own. Describe them in the declaring item's section; entries are matched to children by name.

```rust
/// Route a read to its destinations.
///
/// # Arguments
///
/// * `destination_relays` - where the read is sent, in priority order
/// * `page_size` - maximum events per relay
///
/// # Type Parameters
///
/// * `T` - element type the cursor yields
/// * `'a` - borrow of the backing buffer
pub fn route<'a, T>(destination_relays: Vec<RelayUrl>, page_size: u32) -> Cursor<'a, T> { … }
```

Accepted headings, case-insensitive: `Arguments`, `Parameters`, `Params`, `Args`, `Type Parameters`, `Type Params`, `Generics`, `Lifetimes`. Which heading a name appears under does not matter; matching is by name.

Accepted entry forms: bullets `*`, `-`, or `+`; the name bare or in backticks; the separator `-`, `--`, `–`, `—`, or `:`. A lifetime keeps its tick. Text may wrap onto continuation lines and is joined into one line.

```rust
/// * `budget` - how many events the read may return
/// * budget: how many events the read may return
/// - `budget` -- how many events the read may return
```

An entry naming a parameter the item does not declare is dropped, not matched approximately. A parameter with no entry keeps no description. The section is removed from the item's own extended documentation, so one sentence is signed once.

`self` is never described.

## Examples

A `# Examples` heading, exactly that spelling, capital E. Fenced blocks under it are extracted verbatim and signed.

```rust
/// Build a relay address from its host and transport security.
///
/// # Examples
///
/// ```
/// let relay = RelayUrl::new("relay.example".into(), true);
/// assert_eq!(relay.as_url(), "wss://relay.example");
/// ```
pub fn new(host: String, secure: bool) -> Self { … }
```

The fence info string is preserved, so `no_run`, `ignore`, and `should_panic` survive. These are doctests: they compile and run under `cargo test --doc`. Write them against the real API and let the test suite prove they work.

## Intra-doc links

`` [`RelayUrl`] `` and `[RelayUrl]` are recorded and resolved to the symbol when it is in the same surface. Rustdoc disambiguator prefixes are understood: `` [`struct@RelayUrl`] ``, `fn@`, `mod@`, and the rest.

## What changes a signed surface

Editing a summary, extended documentation, an example, a link, a parameter description, a name, a type, a visibility, a parameter's position, or a label reopens that symbol for review.

Reflowing a paragraph, rewrapping a description, changing whitespace, moving a declaration between lines, and editing a function body do not.

## Not extracted

Trailing comments after a declaration. Non-doc `//` comments. Comments inside a body. Attribute contents. Anything under `#[cfg(test)]`, in a `tests`/`benches` directory, or in a file named `tests.rs` — test code is excluded from the surface entirely.
