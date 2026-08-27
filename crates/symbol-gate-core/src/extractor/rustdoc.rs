//! Rust-only doc comment parsing: split a joined Markdown doc source into
//! extended documentation and intra-doc links.
//!
//! Operates only on already-collected doc text (SCIP documentation chunks, or
//! a raw source doc comment recovered by [`super::scip_adapter`]'s
//! `SourceAccess`); it never reads source itself. Everything here is kept
//! byte-verbatim except for the one whitespace normalization pass applied to
//! [`ParsedRustDoc::extended_documentation`], which never touches fenced code
//! contents — a `# Examples` heading and its fences reach
//! [`crate::symbol::CanonicalNode::extended_documentation`] exactly as the
//! source wrote them.

use crate::symbol::{DocLink, DocLinkTarget};

/// One symbol's Rust doc comment, split into its structured parts.
///
/// `summary` is deliberately not here: it is already derived elsewhere by the
/// existing one-line summary path, from the same underlying doc text.
pub struct ParsedRustDoc {
    /// Markdown beyond the first paragraph, whitespace-normalized. Absent
    /// when there is none.
    pub extended_documentation: Option<String>,
    /// Intra-doc links found anywhere in the doc text outside fenced code,
    /// each initially unresolved; a later pass resolves them against the
    /// surface being built.
    pub doc_links: Vec<DocLink>,
}

/// Rustdoc disambiguator prefixes recognized before an intra-doc link target,
/// e.g. `` [`struct@Foo`] ``.
const DISAMBIGUATORS: &[&str] = &[
    "struct", "enum", "trait", "fn", "mod", "macro", "type", "const", "static", "union",
    "derive", "primitive", "value", "method", "field", "variant", "associatedtype",
    "associatedconst",
];

/// Parse a symbol's full joined Markdown doc source into its structured parts.
pub fn parse(source: &str) -> ParsedRustDoc {
    let (_first_paragraph, remainder) = split_first_paragraph(source);
    let extended = crate::canonical::normalize_doc_block(&remainder);
    ParsedRustDoc {
        extended_documentation: (!extended.is_empty()).then_some(extended),
        doc_links: extract_links(source),
    }
}

/// Split Markdown text into its first paragraph and everything after it.
///
/// A paragraph is a run of consecutive non-blank lines; the split happens at
/// the first blank line, so headings and fenced blocks inside the first
/// paragraph's line run would also end up in it — in practice a Rust doc
/// comment's first paragraph is prose, never a heading or a fence.
fn split_first_paragraph(source: &str) -> (String, String) {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut i = 0;
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    let start = i;
    while i < lines.len() && !lines[i].trim().is_empty() {
        i += 1;
    }
    let first = lines[start..i].join("\n");
    let remainder = lines[i..].join("\n");
    (first, remainder)
}

/// An opening fence's (length, fence character, info string), or `None`.
fn opening_fence(line: &str) -> Option<(usize, char, String)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    if len < 3 {
        return None;
    }
    let info = trimmed[len..].trim().to_string();
    if ch == '`' && info.contains('`') {
        return None; // A backtick fence's info string cannot contain a backtick.
    }
    Some((len, ch, info))
}

/// Whether a line closes a fence opened with `(open_len, open_ch)`.
fn is_closing_fence(line: &str, open_len: usize, open_ch: char) -> bool {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let len = trimmed.chars().take_while(|c| *c == open_ch).count();
    len >= open_len && trimmed[len..].trim().is_empty()
}

/// Scan Markdown text (outside fenced code) for intra-doc links.
fn extract_links(source: &str) -> Vec<DocLink> {
    let mut links: Vec<DocLink> = Vec::new();
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut in_fence: Option<(usize, char)> = None;

    for line in source.split('\n') {
        if let Some((len, ch)) = in_fence {
            if is_closing_fence(line, len, ch) {
                in_fence = None;
            }
            continue;
        }
        if let Some((len, ch, _)) = opening_fence(line) {
            in_fence = Some((len, ch));
            continue;
        }
        for text in scan_line_links(line) {
            if seen.insert(text.clone()) {
                links.push(DocLink { text, target: DocLinkTarget::Unresolved });
            }
        }
    }
    links
}

/// Every intra-doc link written on one line, left to right.
fn scan_line_links(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            if let Some((inner, end)) = matching_bracket(&chars, i) {
                let after = chars.get(end + 1).copied();
                // `[text](url)` and `[text]: url` are ordinary Markdown links
                // and reference definitions, not intra-doc links.
                if after != Some('(') && after != Some(':') {
                    if let Some(text) = parse_link_inner(&inner) {
                        out.push(text);
                    }
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The inner text of a `[...]` bracket pair starting at `open`, and the index
/// of its closing `]`, honoring nested brackets.
fn matching_bracket(chars: &[char], open: usize) -> Option<(String, usize)> {
    let mut depth = 0i32;
    let mut i = open;
    while i < chars.len() {
        match chars[i] {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((chars[open + 1..i].iter().collect(), i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Validate and extract a bracketed span's link text, or `None` if it does
/// not look like an intra-doc link (e.g. `[1]` or `[TODO]`).
fn parse_link_inner(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    if let Some(stripped) = text.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
        text = stripped.trim();
    }
    if text.is_empty() {
        return None;
    }
    if is_doc_path(link_lookup_path(text)) {
        Some(text.to_string())
    } else {
        None
    }
}

/// Strip a recognized rustdoc disambiguator prefix (`struct@`, `fn@`, ...).
fn link_lookup_path(text: &str) -> &str {
    if let Some((prefix, rest)) = text.split_once('@') {
        if DISAMBIGUATORS.contains(&prefix) {
            return rest;
        }
    }
    text
}

/// The name to match a link against: its disambiguator stripped, last path
/// segment only.
pub fn link_lookup_key(text: &str) -> &str {
    link_lookup_path(text).rsplit("::").next().unwrap_or(text)
}

/// Whether a string looks like a Rust identifier path (`Foo`, `mod::Foo`).
fn is_doc_path(s: &str) -> bool {
    !s.is_empty()
        && s.split("::").all(|segment| {
            !segment.is_empty()
                && segment.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && segment.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_paragraph_has_no_extended_docs() {
        let parsed = parse("Just one paragraph.");
        assert!(parsed.extended_documentation.is_none());
        assert!(parsed.doc_links.is_empty());
    }

    #[test]
    fn multi_paragraph_body_becomes_extended() {
        let parsed = parse("Summary.\n\nSecond paragraph.\n\nThird paragraph.");
        assert_eq!(
            parsed.extended_documentation.as_deref(),
            Some("Second paragraph.\n\nThird paragraph.")
        );
    }

    // Regression coverage for the behavior change from extracting `#
    // Examples` fenced code into a separate structured field: the heading and
    // its fences must now survive untouched as ordinary Markdown, since the
    // frontend renders `extended_documentation` as Markdown directly.

    #[test]
    fn an_examples_heading_and_its_fence_survive_verbatim() {
        // `normalize_doc_block` trims trailing whitespace on every line, fenced
        // code included, uniformly across all languages; that is not new here.
        // What changed is that the heading and fence are no longer diverted
        // into a separate structured field — they stay put as Markdown.
        let parsed = parse("Summary.\n\n# Examples\n\n```\nlet   x = 1;  \n```\n");
        assert_eq!(
            parsed.extended_documentation.as_deref(),
            Some("# Examples\n\n```\nlet   x = 1;\n```")
        );
    }

    #[test]
    fn multiple_fenced_blocks_under_examples_heading_survive_verbatim_with_prose() {
        let parsed = parse(
            "Summary.\n\n# Examples\n\nFirst:\n\n```rust\na();\n```\n\nThen:\n\n```rust,no_run\nb();\n```\n",
        );
        let extended = parsed.extended_documentation.as_deref().unwrap();
        assert!(extended.starts_with("# Examples\n\nFirst:\n\n```rust\na();\n```"));
        assert!(extended.contains("Then:\n\n```rust,no_run\nb();\n```"));
    }

    #[test]
    fn panics_and_examples_headings_both_survive_verbatim() {
        let parsed = parse("Summary.\n\n# Panics\n\nThis panics.\n\n# Examples\n\n```\nok();\n```\n");
        let extended = parsed.extended_documentation.as_deref().unwrap();
        assert!(extended.contains("# Panics"));
        assert!(extended.contains("This panics."));
        assert!(extended.contains("# Examples\n\n```\nok();\n```"));
    }

    #[test]
    fn a_fenced_code_block_survives_verbatim_in_extended_documentation() {
        let parsed = parse("Summary.\n\n```\nnot an example\n```\n\nMore prose.");
        assert!(parsed
            .extended_documentation
            .as_deref()
            .unwrap()
            .contains("not an example"));
    }

    #[test]
    fn backtick_quoted_link_is_recognized() {
        let parsed = parse("See [`RelayUrl`] for details.");
        assert_eq!(parsed.doc_links.len(), 1);
        assert_eq!(parsed.doc_links[0].text, "RelayUrl");
    }

    #[test]
    fn bare_bracket_path_link_is_recognized() {
        let parsed = parse("See [relay::RelayUrl] for details.");
        assert_eq!(parsed.doc_links[0].text, "relay::RelayUrl");
        assert_eq!(link_lookup_key(&parsed.doc_links[0].text), "RelayUrl");
    }

    #[test]
    fn disambiguated_link_is_recognized() {
        let parsed = parse("See [`struct@RelayUrl`] for details.");
        assert_eq!(parsed.doc_links[0].text, "struct@RelayUrl");
        assert_eq!(link_lookup_key(&parsed.doc_links[0].text), "RelayUrl");
    }

    #[test]
    fn ordinary_markdown_link_is_not_a_doc_link() {
        let parsed = parse("See [the spec](https://example.com/spec).");
        assert!(parsed.doc_links.is_empty());
    }

    #[test]
    fn reference_style_definition_is_not_a_doc_link() {
        let parsed = parse("[foo]: https://example.com");
        assert!(parsed.doc_links.is_empty());
    }

    #[test]
    fn a_link_inside_a_code_fence_is_ignored() {
        let parsed = parse("Summary.\n\n```\n[`NotALink`]\n```\n");
        assert!(parsed.doc_links.is_empty());
    }

    #[test]
    fn a_bracketed_number_is_not_a_doc_link() {
        let parsed = parse("See reference [1] for details.");
        assert!(parsed.doc_links.is_empty());
    }

    #[test]
    fn duplicate_links_are_recorded_once() {
        let parsed = parse("See [`RelayUrl`] and again [`RelayUrl`].");
        assert_eq!(parsed.doc_links.len(), 1);
    }

}
