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

/// Normalize text into exactly one line, collapsing internal whitespace runs.
///
/// Used for one-line summaries and for normalized declaration shape text, where
/// wrapping differences in source must not change the surface.
pub fn normalize_one_line(input: &str) -> String {
    let normalized = normalize_text(input);
    let collapsed: String = normalized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed
}

/// Serialize a value to canonical JSON bytes.
pub fn to_canonical_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let raw = serde_json::to_value(value)?;
    let mut out = String::new();
    write_canonical(&raw, &mut out)?;
    Ok(out.into_bytes())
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

fn write_canonical(value: &serde_json::Value, out: &mut String) -> Result<()> {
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
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| utf16_cmp(a, b));
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_string(key, out);
                out.push(':');
                write_canonical(&map[*key], out)?;
            }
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
    fn digest_is_stable_across_map_order() {
        let a = serde_json::json!({ "x": 1, "y": [1, 2] });
        let b = serde_json::json!({ "y": [1, 2], "x": 1 });
        assert_eq!(digest_of(&a).unwrap(), digest_of(&b).unwrap());
    }
}
