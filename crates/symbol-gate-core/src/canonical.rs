//! Deterministic canonical JSON serialization, text normalization, and digests.
//!
//! Canonical form is the only thing Symbol Gate ever hashes or signs. It is a
//! JCS-style profile of JSON: object members sorted by UTF-16 code unit, no
//! insignificant whitespace, no floating point, LF-only strings, NFC text.

use serde::Serialize;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::error::{Error, ErrorCode, Result};

/// Normalization contract version. Bumping it invalidates every signed surface
/// because it is part of the signed policy.
pub const NORMALIZATION_VERSION: u32 = 1;

/// Normalize arbitrary source-derived text for canonical storage.
///
/// Applies NFC, converts CRLF/CR to LF, strips a UTF-8 BOM, expands tabs to a
/// single space, and trims trailing whitespace on every line.
pub fn normalize_text(input: &str) -> String {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let unified = stripped.replace("\r\n", "\n").replace('\r', "\n");
    let nfc: String = unified.nfc().collect();
    nfc.split('\n')
        .map(|line| line.replace('\t', " ").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replace every invisible formatting character with a visible `\u{XXXX}` escape.
///
/// A declaration named `admin\u{200B}Check` renders in a terminal as
/// `adminCheck`, and `getUser\u{202E}` reverses the visual order of the rest of
/// the review line. The reviewer approves what they read, so what they read must
/// be what is declared. Escaping rather than rejecting is deliberate: ECMAScript
/// identifiers legitimately permit U+200C and U+200D, and rejecting those would
/// make valid TypeScript unreviewable. An escaped name is still a distinct,
/// distinguishable symbol — it is merely one the reviewer can see.
///
/// The set is every general-category `Cf` code point in Unicode 15.1's
/// `DerivedGeneralCategory.txt`, which subsumes every bidi formatting control
/// (U+061C, U+200E/200F, U+202A–U+202E, U+2066–U+2069). U+200B ZERO WIDTH SPACE
/// is called out below because it reads as a space rather than as a format
/// character and is the most common deception in practice; it has been `Cf`
/// since Unicode 4.0.1, so the U+200B–U+200F range already covers it.
///
/// Enumerated here rather than pulled from a Unicode table crate because the
/// workspace adds no dependencies and the set is small. Unicode only ever adds
/// to `Cf`, so a code point this build does not know is one that renders
/// visibly today — worth revisiting when the normalization version is next
/// bumped, not a hole in what is escaped now.
pub fn escape_deceptive(input: &str) -> String {
    if !input.chars().any(is_deceptive) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if is_deceptive(ch) {
            out.push_str(&format!("\\u{{{:04X}}}", ch as u32));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Whether a character is invisible enough to misrepresent what is declared.
fn is_deceptive(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD                  // SOFT HYPHEN
            | 0x0600..=0x0605   // Arabic number/subtending signs
            | 0x061C            // ARABIC LETTER MARK (bidi)
            | 0x06DD            // ARABIC END OF AYAH
            | 0x070F            // SYRIAC ABBREVIATION MARK
            | 0x0890..=0x0891   // Arabic pound and piastre marks above
            | 0x08E2            // ARABIC DISPUTED END OF AYAH
            | 0x180E            // MONGOLIAN VOWEL SEPARATOR
            | 0x200B..=0x200F   // ZWSP, ZWNJ, ZWJ, LRM, RLM
            | 0x202A..=0x202E   // LRE, RLE, PDF, LRO, RLO (bidi overrides)
            | 0x2060..=0x2064   // word joiner, invisible operators
            | 0x2066..=0x206F   // LRI, RLI, FSI, PDI, deprecated format chars
            | 0xFEFF            // ZERO WIDTH NO-BREAK SPACE / BOM
            | 0xFFF9..=0xFFFB   // interlinear annotation
            | 0x110BD           // KAITHI NUMBER SIGN
            | 0x110CD           // KAITHI NUMBER SIGN ABOVE
            | 0x13430..=0x1343F // Egyptian hieroglyph format controls
            | 0x1BCA0..=0x1BCA3 // shorthand format controls
            | 0x1D173..=0x1D17A // musical notation format controls
            | 0xE0001           // LANGUAGE TAG
            | 0xE0020..=0xE007F // tag characters
    )
}

/// Normalize text into exactly one line, collapsing internal whitespace runs.
///
/// Used for one-line summaries and for normalized declaration shape text, where
/// wrapping differences in source must not change the surface.
///
/// Unlike [`normalize_text`], this also escapes invisible formatting characters
/// (see [`escape_deceptive`]). Everything it normalizes is source-derived text
/// that a reviewer reads on one line and decides about; `normalize_text` stays
/// permissive because it also normalizes the reviewer's own feedback prose.
pub fn normalize_one_line(input: &str) -> String {
    let normalized = escape_deceptive(&normalize_text(input));
    let collapsed: String = normalized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed
}

/// Normalize a multi-line Markdown block deterministically, preserving
/// paragraph and block structure while treating a paragraph's own internal
/// line breaks as insignificant.
///
/// Used for extended documentation, where a doc comment's Markdown must be
/// signed as written, but reflowing whitespace — including rewrapping a
/// prose paragraph at a different line width, which is what `rustfmt` and
/// hand-editing both do to `///` comments — must not change the surface.
///
/// Splits the input into blank-line-separated blocks. A block that looks
/// like a fenced code block, an ATX heading, a blockquote, or a list item is
/// left with its own line breaks intact, since those *are* significant; any
/// other block is treated as one prose paragraph and its internal line
/// breaks are collapsed to single spaces (CommonMark already treats a
/// paragraph's soft line breaks as insignificant, so this does not change
/// what the Markdown means). Blocks are then rejoined with exactly one blank
/// line between them, and leading/trailing blank blocks are trimmed.
///
/// This does not rewrap prose to a new width, reformat lists, or otherwise
/// rewrite Markdown syntax — only whitespace that was already insignificant
/// to a Markdown reader is normalized away.
pub fn normalize_doc_block(input: &str) -> String {
    let normalized = escape_deceptive(&normalize_text(input));
    let lines: Vec<&str> = normalized.split('\n').collect();

    let mut blocks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        if let Some((fence_len, fence_char)) = doc_block_opening_fence(lines[i]) {
            let mut fence_lines = vec![lines[i]];
            i += 1;
            while i < lines.len() {
                fence_lines.push(lines[i]);
                let closed = doc_block_is_closing_fence(lines[i], fence_len, fence_char);
                i += 1;
                if closed {
                    break;
                }
            }
            blocks.push(fence_lines.join("\n"));
            continue;
        }
        let mut paragraph: Vec<&str> = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() && doc_block_opening_fence(lines[i]).is_none()
        {
            paragraph.push(lines[i]);
            i += 1;
        }
        blocks.push(join_doc_paragraph(&paragraph));
    }
    blocks.join("\n\n")
}

/// Whether a paragraph's lines are structural (heading, blockquote, list
/// item) rather than plain prose, and so must keep their own line breaks.
fn is_structural_doc_line(line: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with('#') || t.starts_with('>') {
        return true;
    }
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return true;
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let rest = &t[digits.len()..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

/// Join one blank-line-delimited block's lines: verbatim (one per line) if
/// any line is structural, otherwise soft-wrap collapsed into one paragraph.
fn join_doc_paragraph(lines: &[&str]) -> String {
    if lines.iter().any(|l| is_structural_doc_line(l)) {
        lines.iter().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
    } else {
        lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ")
    }
}

/// An opening Markdown fence's (length, fence character), or `None`.
fn doc_block_opening_fence(line: &str) -> Option<(usize, char)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((len, ch))
}

/// Whether a line closes a fence opened with `(open_len, open_ch)`.
fn doc_block_is_closing_fence(line: &str, open_len: usize, open_ch: char) -> bool {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let len = trimmed.chars().take_while(|c| *c == open_ch).count();
    len >= open_len && trimmed[len..].trim().is_empty()
}

/// Serialize a value to canonical JSON bytes.
pub fn to_canonical_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let raw = serde_json::to_value(value)?;
    let mut out = String::new();
    write_canonical(&raw, &mut out, None, 0)?;
    Ok(out.into_bytes())
}

/// Spaces one nesting level adds to indented canonical JSON.
const INDENT_WIDTH: usize = 2;

/// Serialize a value to canonical JSON bytes a person can read.
///
/// Byte-for-byte the same rules as [`to_canonical_bytes`] — members sorted by
/// UTF-16 code unit, integers only, the same string escaping — with two-space
/// indentation and LF line breaks added. Indentation is a pure function of
/// nesting depth, so the same value still produces the same bytes on every
/// machine and the result is exactly as signable as the minified form.
///
/// Used for the approval statement, and only for it. The statement is the
/// document a reviewer reads in their signer's prompt before committing a key
/// to it, so it is the one canonical artifact whose legibility is part of what
/// it is for. Everything that is hashed rather than read — the surface, the
/// policy projection, the review session — stays minified, where whitespace
/// would be bytes nobody ever looks at.
pub fn to_canonical_indented_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let raw = serde_json::to_value(value)?;
    let mut out = String::new();
    write_canonical(&raw, &mut out, Some(INDENT_WIDTH), 0)?;
    Ok(out.into_bytes())
}

/// Serialize a value to an indented canonical JSON string.
pub fn to_canonical_indented_string<T: Serialize>(value: &T) -> Result<String> {
    Ok(String::from_utf8(to_canonical_indented_bytes(value)?).expect("canonical JSON is UTF-8"))
}

/// Serialize a value to a canonical JSON string.
pub fn to_canonical_string<T: Serialize>(value: &T) -> Result<String> {
    Ok(String::from_utf8(to_canonical_bytes(value)?).expect("canonical JSON is UTF-8"))
}

/// Canonical JSON bytes plus their lowercase hex SHA-256 digest.
pub fn canonicalize_and_digest<T: Serialize>(value: &T) -> Result<(Vec<u8>, String)> {
    let bytes = to_canonical_bytes(value)?;
    let digest = sha256_hex(&bytes);
    Ok((bytes, digest))
}

/// Lowercase hex SHA-256 of raw bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Lowercase hex SHA-256 of a value's canonical JSON form.
pub fn digest_of<T: Serialize>(value: &T) -> Result<String> {
    Ok(canonicalize_and_digest(value)?.1)
}

/// Write one canonical JSON value.
///
/// `indent` is `None` for the minified form and `Some(width)` for the indented
/// one; `depth` is the current nesting level. The two forms differ only in
/// insignificant whitespace, so member order, number rendering, and string
/// escaping are decided in exactly one place and cannot drift apart.
fn write_canonical(
    value: &serde_json::Value,
    out: &mut String,
    indent: Option<usize>,
    depth: usize,
) -> Result<()> {
    // An empty array or object is `[]` / `{}` in both forms: a line break around
    // nothing is whitespace with no content to separate.
    let open = |out: &mut String, empty: bool| {
        if let (Some(width), false) = (indent, empty) {
            out.push('\n');
            out.push_str(&" ".repeat(width * (depth + 1)));
        }
    };
    let separate = |out: &mut String| {
        out.push(',');
        if let Some(width) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(width * (depth + 1)));
        }
    };
    let close = |out: &mut String, empty: bool| {
        if let (Some(width), false) = (indent, empty) {
            out.push('\n');
            out.push_str(&" ".repeat(width * depth));
        }
    };

    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(true) => out.push_str("true"),
        serde_json::Value::Bool(false) => out.push_str("false"),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else {
                return Err(Error::new(
                    ErrorCode::Malformed,
                    "canonical JSON forbids floating point numbers",
                ));
            }
        }
        serde_json::Value::String(s) => write_canonical_string(s, out),
        serde_json::Value::Array(items) => {
            out.push('[');
            open(out, items.is_empty());
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    separate(out);
                }
                write_canonical(item, out, indent, depth + 1)?;
            }
            close(out, items.is_empty());
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| utf16_cmp(a, b));
            out.push('{');
            open(out, keys.is_empty());
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    separate(out);
                }
                write_canonical_string(key, out);
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_canonical(&map[*key], out, indent, depth + 1)?;
            }
            close(out, keys.is_empty());
            out.push('}');
        }
    }
    Ok(())
}

/// Compare two strings by UTF-16 code unit, as RFC 8785 requires.
fn utf16_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn write_canonical_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Render canonical bytes as an indented, human-inspectable string.
///
/// Never used for hashing; inspection only.
pub fn pretty(bytes: &[u8]) -> Result<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    Ok(serde_json::to_string_pretty(&value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_keys_sort_by_utf16() {
        let value = serde_json::json!({ "b": 1, "a": 2, "\u{00e9}": 3, "Z": 4 });
        assert_eq!(to_canonical_string(&value).unwrap(), r#"{"Z":4,"a":2,"b":1,"é":3}"#);
    }

    /// The indented form is the minified form plus whitespace, and nothing else.
    #[test]
    fn indented_canonical_json_sorts_and_escapes_identically() {
        let value = serde_json::json!({
            "b": [1, 2],
            "a": { "z": "x\ty", "\u{00e9}": null },
            "empty_object": {},
            "empty_array": [],
        });
        assert_eq!(
            to_canonical_indented_string(&value).unwrap(),
            concat!(
                "{\n",
                "  \"a\": {\n",
                "    \"z\": \"x\\ty\",\n",
                "    \"\u{00e9}\": null\n",
                "  },\n",
                "  \"b\": [\n",
                "    1,\n",
                "    2\n",
                "  ],\n",
                "  \"empty_array\": [],\n",
                "  \"empty_object\": {}\n",
                "}"
            )
        );
        // Same document, same members, same order — only whitespace differs.
        let minified: serde_json::Value =
            serde_json::from_str(&to_canonical_indented_string(&value).unwrap()).unwrap();
        assert_eq!(to_canonical_string(&minified).unwrap(), to_canonical_string(&value).unwrap());
    }

    /// A scalar has no nesting, so the two forms coincide.
    #[test]
    fn indented_scalars_are_unchanged() {
        for value in [serde_json::json!(1), serde_json::json!("a"), serde_json::json!(null)] {
            assert_eq!(
                to_canonical_indented_string(&value).unwrap(),
                to_canonical_string(&value).unwrap()
            );
        }
    }

    #[test]
    fn floats_are_rejected() {
        let value = serde_json::json!({ "a": 1.5 });
        assert!(to_canonical_bytes(&value).is_err());
    }

    #[test]
    fn crlf_and_bom_normalize_away() {
        assert_eq!(normalize_text("\u{feff}a\r\nb\r\n"), "a\nb\n");
    }

    #[test]
    fn one_line_collapses_wrapping() {
        assert_eq!(normalize_one_line("a\n   b\t c  "), "a b c");
    }

    #[test]
    fn a_zero_width_character_survives_as_a_visible_escape() {
        assert_eq!(normalize_one_line("admin\u{200b}Check"), "admin\\u{200B}Check");
        // The reviewer sees the override rather than the text it reorders.
        assert_eq!(normalize_one_line("getUser\u{202e}xyz"), "getUser\\u{202E}xyz");
    }

    #[test]
    fn names_differing_only_by_an_invisible_character_stay_distinguishable() {
        let plain = normalize_one_line("adminCheck");
        let deceptive = normalize_one_line("admin\u{200b}Check");
        assert_ne!(plain, deceptive);
        // Distinguishable to a reader, not merely to a byte comparison.
        assert!(deceptive.contains("200B"), "{deceptive}");
    }

    #[test]
    fn escaping_is_idempotent() {
        let once = normalize_one_line("a\u{200b}b\u{202e}c");
        assert_eq!(normalize_one_line(&once), once);
        assert_eq!(escape_deceptive(&once), once);
    }

    #[test]
    fn every_listed_format_character_is_escaped() {
        // One representative from each range in the documented Cf set, plus the
        // bidi controls the review line depends on.
        for c in [
            '\u{00ad}', '\u{0600}', '\u{0605}', '\u{061c}', '\u{06dd}', '\u{070f}',
            '\u{0890}', '\u{0891}', '\u{08e2}', '\u{180e}', '\u{200b}', '\u{200c}',
            '\u{200d}', '\u{200e}',
            '\u{200f}', '\u{202a}', '\u{202e}', '\u{2060}', '\u{2064}', '\u{2066}',
            '\u{2069}', '\u{206f}', '\u{feff}', '\u{fff9}', '\u{fffb}', '\u{110bd}',
            '\u{110cd}', '\u{13430}', '\u{13438}', '\u{1343f}', '\u{1bca0}', '\u{1bca3}',
            '\u{1d173}', '\u{1d17a}', '\u{e0001}', '\u{e0020}', '\u{e007f}',
        ] {
            let escaped = escape_deceptive(&format!("x{c}y"));
            assert_eq!(escaped, format!("x\\u{{{:04X}}}y", c as u32), "U+{:04X}", c as u32);
        }
    }

    #[test]
    fn ordinary_text_passes_through_escaping_untouched() {
        for text in ["adminCheck", "caf\u{e9}", "日本語", "a b\tc", "T<'a, U>", ""] {
            assert_eq!(escape_deceptive(text), text, "{text}");
        }
    }

    #[test]
    fn reviewer_prose_normalization_stays_permissive() {
        // `normalize_text` also normalizes the reviewer's own feedback, which is
        // their text, not the repository's.
        assert_eq!(normalize_text("a\u{200b}b"), "a\u{200b}b");
    }

    #[test]
    fn digest_is_stable_across_map_order() {
        let a = serde_json::json!({ "x": 1, "y": [1, 2] });
        let b = serde_json::json!({ "y": [1, 2], "x": 1 });
        assert_eq!(digest_of(&a).unwrap(), digest_of(&b).unwrap());
    }

    #[test]
    fn doc_block_preserves_paragraphs_and_markdown() {
        assert_eq!(
            normalize_doc_block("First paragraph.\n\nSecond paragraph with `code`."),
            "First paragraph.\n\nSecond paragraph with `code`."
        );
    }

    #[test]
    fn doc_block_collapses_blank_line_runs() {
        assert_eq!(
            normalize_doc_block("A.\n\n\n\nB."),
            "A.\n\nB."
        );
    }

    #[test]
    fn doc_block_trims_leading_and_trailing_blank_lines() {
        // Leading indentation on a line is Markdown-significant (list items,
        // nested content) and is left alone; only trailing whitespace and
        // wholly-blank surrounding lines are trimmed.
        assert_eq!(normalize_doc_block("\n\nA.  \n\n"), "A.");
    }

    #[test]
    fn doc_block_normalizes_line_endings_and_trailing_whitespace() {
        // No blank line separates them, so they are one soft-wrapped
        // paragraph and their internal line break collapses to a space —
        // the same treatment a rewrapped paragraph gets.
        assert_eq!(
            normalize_doc_block("A.  \r\nB.\t\r\n"),
            "A. B."
        );
    }

    #[test]
    fn doc_block_collapses_a_rewrapped_paragraph() {
        assert_eq!(
            normalize_doc_block("Held by value everywhere so that a relay set\nis a plain `Vec<RelayUrl>`."),
            normalize_doc_block("Held by value everywhere so that a relay set is a plain `Vec<RelayUrl>`.")
        );
    }

    #[test]
    fn doc_block_keeps_list_items_on_their_own_lines() {
        assert_eq!(
            normalize_doc_block("- one\n- two\n- three"),
            "- one\n- two\n- three"
        );
    }

    #[test]
    fn doc_block_keeps_a_fenced_block_verbatim() {
        let input = "Prose.\n\n```\nlet x  =  1;\n```\n\nMore prose.";
        assert_eq!(normalize_doc_block(input), "Prose.\n\n```\nlet x  =  1;\n```\n\nMore prose.");
    }

    #[test]
    fn whitespace_only_reflow_produces_identical_doc_blocks() {
        let a = normalize_doc_block("A.\n  \nB.\n");
        let b = normalize_doc_block("A.\r\n\r\nB.\r\n");
        assert_eq!(a, b);
    }

    #[test]
    fn doc_block_escapes_deceptive_characters() {
        let normalized = normalize_doc_block("admin\u{200b}Check.");
        assert!(normalized.contains("200B"), "{normalized}");
    }

    #[test]
    fn doc_block_is_idempotent() {
        let once = normalize_doc_block("A.\n\n\nB.  \n");
        assert_eq!(normalize_doc_block(&once), once);
    }
}
