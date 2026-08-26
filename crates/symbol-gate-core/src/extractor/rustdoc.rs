//! Rust-only doc comment parsing: split a joined Markdown doc source into
//! extended documentation, `# Examples` fenced code blocks, and intra-doc
//! links.
//!
//! Operates only on already-collected doc text (SCIP documentation chunks, or
//! a raw source doc comment recovered by [`super::scip_adapter`]'s
//! `SourceAccess`); it never reads source itself. Everything here is kept
//! byte-verbatim except for the one whitespace normalization pass applied to
//! [`ParsedRustDoc::extended_documentation`] — an example's code must reach
//! [`crate::symbol::DocExample`] exactly as the source wrote it, so it stays
//! valid `rustdoc`/doctest input.

use crate::symbol::{DocExample, DocLink, DocLinkTarget};

/// One symbol's Rust doc comment, split into its structured parts.
///
/// `summary` is deliberately not here: it is already derived elsewhere by the
/// existing one-line summary path, from the same underlying doc text.
pub struct ParsedRustDoc {
    /// Markdown beyond the first paragraph, excluding any `# Examples`
    /// section, whitespace-normalized. Absent when there is none.
    pub extended_documentation: Option<String>,
    /// Fenced code blocks found under a `# Examples` heading, in source order.
    pub examples: Vec<DocExample>,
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
    let (examples, prose) = extract_examples(&remainder);
    let extended = crate::canonical::normalize_doc_block(&prose);
    ParsedRustDoc {
        extended_documentation: (!extended.is_empty()).then_some(extended),
        examples,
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

/// The heading level (1-6) of an ATX Markdown heading line, or `None`.
fn heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None; // 4+ leading spaces is an indented code block, not a heading.
    }
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some(hashes)
}

/// The trimmed heading text of an ATX heading line, ignoring a closing `#` run.
fn heading_text(line: &str) -> &str {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    trimmed[hashes..].trim().trim_end_matches('#').trim()
}

/// The heading level of an `# Examples` heading line, or `None`.
fn examples_heading_level(line: &str) -> Option<usize> {
    let level = heading_level(line)?;
    (heading_text(line) == "Examples").then_some(level)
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

/// Extract every fenced code block under an `# Examples` heading, and return
/// the remaining prose with the heading and its examples removed.
fn extract_examples(remainder: &str) -> (Vec<DocExample>, String) {
    let lines: Vec<&str> = remainder.split('\n').collect();
    let mut i = 0;
    let mut prose: Vec<&str> = Vec::new();
    let mut examples: Vec<DocExample> = Vec::new();

    while i < lines.len() {
        let line = lines[i];
        if let Some((fence_len, fence_char, _info)) = opening_fence(line) {
            // A fence outside `# Examples` is prose context, kept verbatim.
            prose.push(line);
            i += 1;
            while i < lines.len() {
                prose.push(lines[i]);
                let closed = is_closing_fence(lines[i], fence_len, fence_char);
                i += 1;
                if closed {
                    break;
                }
            }
            continue;
        }
        if let Some(level) = examples_heading_level(line) {
            i += 1;
            i = consume_examples_section(&lines, i, level, &mut examples);
            continue;
        }
        prose.push(line);
        i += 1;
    }

    (examples, prose.join("\n"))
}

/// Consume an `# Examples` section starting at `i`, collecting every fenced
/// code block until a heading of equal or higher level (or end of input).
/// Returns the index just past the section.
fn consume_examples_section(
    lines: &[&str],
    mut i: usize,
    level: usize,
    examples: &mut Vec<DocExample>,
) -> usize {
    while i < lines.len() {
        let line = lines[i];
        if let Some(next_level) = heading_level(line) {
            if next_level <= level {
                break;
            }
        }
        if let Some((fence_len, fence_char, info)) = opening_fence(line) {
            i += 1;
            let mut code: Vec<&str> = Vec::new();
            while i < lines.len() && !is_closing_fence(lines[i], fence_len, fence_char) {
                code.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1; // consume the closing fence line
            }
            examples.push(DocExample { info_string: info, code: code.join("\n") });
            continue;
        }
        i += 1;
    }
    i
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
        assert!(parsed.examples.is_empty());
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

    #[test]
    fn examples_section_with_one_block() {
        let parsed = parse("Summary.\n\n# Examples\n\n```\nlet x = 1;\n```\n");
        assert_eq!(parsed.examples.len(), 1);
        assert_eq!(parsed.examples[0].info_string, "");
        assert_eq!(parsed.examples[0].code, "let x = 1;");
        assert!(parsed.extended_documentation.is_none());
    }

    #[test]
    fn examples_section_with_multiple_blocks_and_prose() {
        let parsed = parse(
            "Summary.\n\n# Examples\n\nFirst:\n\n```rust\na();\n```\n\nThen:\n\n```rust,no_run\nb();\n```\n",
        );
        assert_eq!(parsed.examples.len(), 2);
        assert_eq!(parsed.examples[0].info_string, "rust");
        assert_eq!(parsed.examples[0].code, "a();");
        assert_eq!(parsed.examples[1].info_string, "rust,no_run");
        assert_eq!(parsed.examples[1].code, "b();");
    }

    #[test]
    fn no_examples_section_leaves_prose_as_extended() {
        let parsed = parse("Summary.\n\nJust prose, no heading.");
        assert_eq!(parsed.extended_documentation.as_deref(), Some("Just prose, no heading."));
        assert!(parsed.examples.is_empty());
    }

    #[test]
    fn a_fence_outside_examples_is_not_mistaken_for_an_example() {
        let parsed = parse("Summary.\n\n```\nnot an example\n```\n\nMore prose.");
        assert!(parsed.examples.is_empty());
        assert!(parsed
            .extended_documentation
            .as_deref()
            .unwrap()
            .contains("not an example"));
    }

    #[test]
    fn example_code_is_verbatim() {
        let parsed = parse("Summary.\n\n# Examples\n\n```\nlet   x = 1;  \n```\n");
        assert_eq!(parsed.examples[0].code, "let   x = 1;  ");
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

    #[test]
    fn examples_heading_at_a_deeper_level_is_still_found() {
        let parsed = parse("Summary.\n\n## Examples\n\n```\ncode();\n```\n");
        assert_eq!(parsed.examples.len(), 1);
    }

    #[test]
    fn a_non_examples_heading_is_not_mistaken_for_one() {
        let parsed = parse("Summary.\n\n# Panics\n\nThis panics.\n\n# Examples\n\n```\nok();\n```\n");
        assert_eq!(parsed.examples.len(), 1);
        assert!(parsed.extended_documentation.as_deref().unwrap().contains("This panics."));
    }
}
