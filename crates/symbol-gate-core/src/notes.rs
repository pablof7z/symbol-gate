//! Symbol-owned Markdown notes.
//!
//! One note per canonical symbol key, stored under a portable hashed filename
//! with machine-readable front matter. Notes are collaborative agent-editable
//! artifacts; they are never approval evidence and never part of the signed
//! surface.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::store::RepoPaths;
use crate::symbol::SymbolKey;

/// Schema version of note front matter.
pub const NOTE_SCHEMA_VERSION: u32 = 1;

/// A symbol note's parsed front matter and body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolNote {
    /// Front matter schema version.
    pub schema_version: u32,
    /// The exact canonical symbol key this note belongs to.
    pub symbol_key: SymbolKey,
    /// The hashed filename stem, so a moved file can be traced back.
    pub key_hash: String,
    /// Markdown body after the front matter block.
    pub body: String,
}

/// Where a symbol's note lives and whether it exists yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteLocation {
    /// The canonical symbol key.
    pub symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Whether the file currently exists.
    pub exists: bool,
    /// SHA-256 of the note file's exact bytes, absent when the note does not exist.
    ///
    /// Clients use this as an ETag for conditional writes, so two reviewers — or
    /// a reviewer and a coding agent — cannot silently overwrite each other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
}

/// The front matter keys, in the exact order `render` writes them.
const FRONT_MATTER_KEYS: [&str; 3] = ["schema_version", "symbol_key", "key_hash"];

/// The delimiter line that opens and closes the front matter block.
const DELIMITER: &str = "---";

/// Resolve a symbol's note location without creating it.
pub fn locate(paths: &RepoPaths, key: &SymbolKey) -> Result<NoteLocation> {
    let absolute = absolute_path(paths, key);
    let bytes = match std::fs::read(&absolute) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(Error::io(&absolute, err)),
    };
    Ok(NoteLocation {
        symbol_key: key.clone(),
        path: paths.relativize(&absolute)?,
        exists: bytes.is_some(),
        content_digest: bytes.as_deref().map(crate::canonical::sha256_hex),
    })
}

/// Read a symbol's note, returning `None` when it does not exist.
///
/// A note that exists but is unreadable or garbled is an error, never an empty
/// note: silently discarding a reviewer's prose would be indistinguishable from
/// never having written it.
pub fn read(paths: &RepoPaths, key: &SymbolKey) -> Result<Option<SymbolNote>> {
    let absolute = absolute_path(paths, key);
    let bytes = match std::fs::read(&absolute) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(Error::io(&absolute, err)),
    };
    let note = parse(&bytes).map_err(|err| {
        err.with_detail(ErrorDetail::File(paths.relativize(&absolute).unwrap_or_default()))
    })?;
    if &note.symbol_key != key {
        return Err(malformed(format!(
            "note at {} claims symbol {} but is filed under {key}",
            absolute.display(),
            note.symbol_key
        ))
        .with_detail(ErrorDetail::Symbol(key.to_string())));
    }
    Ok(Some(note))
}

/// Create a symbol's note with identifying front matter if it is absent.
pub fn ensure(paths: &RepoPaths, key: &SymbolKey) -> Result<NoteLocation> {
    let location = locate(paths, key)?;
    if location.exists {
        return Ok(location);
    }
    write_note(paths, key, &empty_body(key))
}

/// Write a note's body, preserving and repairing its front matter.
///
/// Front matter is rewritten from the key rather than from the file, so a note
/// whose header an agent mangled is repaired instead of propagated.
pub fn write_body(paths: &RepoPaths, key: &SymbolKey, body: &str) -> Result<NoteLocation> {
    write_note(paths, key, body)
}

/// Write a note's body only when its current bytes match `expect_digest`.
///
/// `expect_digest` of `None` writes unconditionally. `Some(d)` requires the note
/// to hash to `d` right now, and `Some` against a note that does not exist — or
/// `None` where the caller believed there was none — is a stale write. Notes are
/// collaborative and agent-editable, so a lost-update here silently discards a
/// reviewer's prose.
pub fn write_body_if_unchanged(
    paths: &RepoPaths,
    key: &SymbolKey,
    body: &str,
    expect_digest: Option<&str>,
) -> Result<NoteLocation> {
    if let Some(expected) = expect_digest {
        let current = locate(paths, key)?;
        match current.content_digest.as_deref() {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return Err(Error::new(
                    ErrorCode::NoteStale,
                    format!(
                        "note for {key} changed since it was read (expected {expected}, found {actual})"
                    ),
                )
                .with_detail(ErrorDetail::Symbol(key.to_string()))
                .with_detail(ErrorDetail::File(current.path)))
            }
            None => {
                return Err(Error::new(
                    ErrorCode::NoteStale,
                    format!("note for {key} does not exist but a prior version was expected"),
                )
                .with_detail(ErrorDetail::Symbol(key.to_string())))
            }
        }
    }
    write_body(paths, key, body)
}

/// Copy an old symbol's note to a new symbol key, preserving the original.
///
/// Explicit: Symbol Gate never assumes a removal plus an addition is a rename.
/// The old note stays on disk as history, and an existing destination is never
/// overwritten — losing a note the reviewer already wrote is worse than
/// refusing the copy.
pub fn migrate(paths: &RepoPaths, from: &SymbolKey, to: &SymbolKey) -> Result<NoteLocation> {
    let destination = locate(paths, to)?;
    if destination.exists {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("{to} already has a note at {}; refusing to overwrite it", destination.path),
        )
        .with_detail(ErrorDetail::Symbol(to.to_string())));
    }
    let source = read(paths, from)?.ok_or_else(|| {
        Error::new(ErrorCode::InvalidArgument, format!("{from} has no note to migrate"))
            .with_detail(ErrorDetail::Symbol(from.to_string()))
    })?;
    write_note(paths, to, &source.body)
}

/// Render note file bytes for a key and body.
pub fn render(key: &SymbolKey, body: &str) -> String {
    let mut out = String::new();
    out.push_str(DELIMITER);
    out.push('\n');
    out.push_str(&format!("{}: {}\n", FRONT_MATTER_KEYS[0], NOTE_SCHEMA_VERSION));
    out.push_str(&format!("{}: {}\n", FRONT_MATTER_KEYS[1], quote(key.as_str())));
    out.push_str(&format!("{}: {}\n", FRONT_MATTER_KEYS[2], quote(&key.note_stem())));
    out.push_str(DELIMITER);
    out.push_str("\n\n");
    out.push_str(body);
    out
}

/// Parse note file bytes into front matter and body.
///
/// Rejects anything it cannot read exactly: a missing or garbled block, keys out
/// of order, an unsupported schema version, or a `key_hash` that disagrees with
/// `symbol_key`. A note that lies about which symbol it belongs to would attach
/// one symbol's review context to another.
pub fn parse(bytes: &[u8]) -> Result<SymbolNote> {
    let text = std::str::from_utf8(bytes)
        .map_err(|err| malformed(format!("note is not valid UTF-8: {err}")))?;
    let mut cursor = strip_line(text, DELIMITER)
        .ok_or_else(|| malformed("note does not open with a `---` front matter block"))?;

    let mut fields: Vec<(String, String)> = Vec::new();
    let body = loop {
        let (line, rest) = take_line(cursor)
            .ok_or_else(|| malformed("note front matter block is never closed by `---`"))?;
        if line == DELIMITER {
            break take_blank_separator(rest)?;
        }
        if fields.len() == FRONT_MATTER_KEYS.len() {
            return Err(malformed(format!(
                "note front matter has more than {} entries",
                FRONT_MATTER_KEYS.len()
            )));
        }
        let (name, value) = line
            .split_once(": ")
            .ok_or_else(|| malformed(format!("note front matter line is not `name: value`: {line}")))?;
        fields.push((name.to_string(), value.to_string()));
        cursor = rest;
    };

    if fields.len() != FRONT_MATTER_KEYS.len() {
        return Err(malformed(format!(
            "note front matter has {} entries, expected {}",
            fields.len(),
            FRONT_MATTER_KEYS.len()
        )));
    }
    for (index, expected) in FRONT_MATTER_KEYS.iter().enumerate() {
        if fields[index].0 != *expected {
            return Err(malformed(format!(
                "note front matter entry {} is `{}`, expected `{expected}`",
                index + 1,
                fields[index].0
            )));
        }
    }

    let schema_version: u32 = serde_json::from_str(&fields[0].1)
        .map_err(|err| malformed(format!("note schema_version is not a number: {err}")))?;
    if schema_version != NOTE_SCHEMA_VERSION {
        return Err(malformed(format!(
            "note schema_version {schema_version} is not supported (expected {NOTE_SCHEMA_VERSION})"
        )));
    }
    let symbol_key: String = serde_json::from_str(&fields[1].1)
        .map_err(|err| malformed(format!("note symbol_key is not a quoted string: {err}")))?;
    let key_hash: String = serde_json::from_str(&fields[2].1)
        .map_err(|err| malformed(format!("note key_hash is not a quoted string: {err}")))?;

    let symbol_key = SymbolKey::new(symbol_key);
    let expected_hash = symbol_key.note_stem();
    if key_hash != expected_hash {
        return Err(malformed(format!(
            "note key_hash {key_hash} does not match {symbol_key} (expected {expected_hash})"
        ))
        .with_detail(ErrorDetail::Symbol(symbol_key.to_string())));
    }

    Ok(SymbolNote { schema_version, symbol_key, key_hash, body: body.to_string() })
}

/// Absolute path of a symbol's note.
pub fn absolute_path(paths: &RepoPaths, key: &SymbolKey) -> PathBuf {
    paths.note(key)
}

/// Write rendered note bytes atomically and report the resulting location.
fn write_note(paths: &RepoPaths, key: &SymbolKey, body: &str) -> Result<NoteLocation> {
    let absolute = absolute_path(paths, key);
    let bytes = render(key, body).into_bytes();
    crate::store::write_atomic(&absolute, &bytes)?;
    Ok(NoteLocation {
        symbol_key: key.clone(),
        path: paths.relativize(&absolute)?,
        exists: true,
        content_digest: Some(crate::canonical::sha256_hex(&bytes)),
    })
}

/// The starting body of a fresh note: one comment naming its symbol.
fn empty_body(key: &SymbolKey) -> String {
    format!("<!-- Review notes for {key}. Replace this line. -->\n")
}

/// JSON-escape and quote a front matter string value.
fn quote(value: &str) -> String {
    serde_json::Value::String(value.to_string()).to_string()
}

/// Split off the first line, tolerating a CRLF authoring environment.
fn take_line(text: &str) -> Option<(&str, &str)> {
    let (line, rest) = text.split_once('\n')?;
    Some((line.strip_suffix('\r').unwrap_or(line), rest))
}

/// Consume one exact line, returning the remainder.
fn strip_line<'a>(text: &'a str, expected: &str) -> Option<&'a str> {
    let (line, rest) = take_line(text)?;
    (line == expected).then_some(rest)
}

/// Consume the single blank line that separates front matter from the body.
///
/// Everything after it is the body, byte for byte.
fn take_blank_separator(text: &str) -> Result<&str> {
    if text.is_empty() {
        return Ok(text);
    }
    if let Some(rest) = text.strip_prefix("\r\n") {
        return Ok(rest);
    }
    text.strip_prefix('\n')
        .ok_or_else(|| malformed("note front matter is not followed by a blank line"))
}

/// A `Malformed` error, the classification every unreadable note gets.
fn malformed(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Malformed, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> (tempfile::TempDir, RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let paths = RepoPaths::new(&root);
        (dir, paths)
    }

    fn key() -> SymbolKey {
        SymbolKey::new("rust::pkg:a/struct:B")
    }

    #[test]
    fn render_and_parse_round_trip() {
        let key = key();
        let body = "A note.\n\nWith two paragraphs.\n";
        let rendered = render(&key, body);
        assert!(rendered.starts_with("---\nschema_version: 1\nsymbol_key: \""));
        let parsed = parse(rendered.as_bytes()).unwrap();
        assert_eq!(parsed.schema_version, NOTE_SCHEMA_VERSION);
        assert_eq!(parsed.symbol_key, key);
        assert_eq!(parsed.key_hash, key.note_stem());
        assert_eq!(parsed.body, body);
    }

    #[test]
    fn body_is_preserved_byte_for_byte() {
        let key = key();
        // Trailing blank lines, non-ASCII, and an embedded delimiter all survive.
        let body = "café — ünïcode ✅\n\n---\nnot front matter\n\n\n";
        let rendered = render(&key, body);
        assert_eq!(parse(rendered.as_bytes()).unwrap().body, body);
        assert_eq!(rendered.as_bytes(), render(&key, body).as_bytes());
    }

    #[test]
    fn empty_body_round_trips() {
        let rendered = render(&key(), "");
        assert_eq!(parse(rendered.as_bytes()).unwrap().body, "");
    }

    #[test]
    fn a_lying_key_hash_is_rejected() {
        let key = key();
        let honest = render(&key, "body\n");
        let liar = honest.replace(&key.note_stem(), &SymbolKey::new("rust::pkg:a/struct:C").note_stem());
        assert_ne!(honest, liar);
        let err = parse(liar.as_bytes()).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
    }

    #[test]
    fn garbled_front_matter_is_rejected() {
        let key = key();
        let good = render(&key, "body\n");
        for broken in [
            good.replacen("---\n", "", 1),
            good.replacen("schema_version: 1", "schema_version: one", 1),
            good.replacen("schema_version: 1", "schema_version: 2", 1),
            good.replacen("symbol_key:", "symbolkey:", 1),
            good.replacen("---\n\n", "\n", 1),
            format!("---\nsymbol_key: {}\nschema_version: 1\nkey_hash: {}\n---\n\nbody\n", quote(key.as_str()), quote(&key.note_stem())),
            "---\nschema_version: 1\n".to_string(),
        ] {
            let err = parse(broken.as_bytes()).unwrap_err();
            assert_eq!(err.code, ErrorCode::Malformed, "accepted garbled note: {broken:?}");
        }
    }

    #[test]
    fn extra_front_matter_entries_are_rejected() {
        let key = key();
        let extra = render(&key, "body\n").replacen(
            "key_hash:",
            "trusted_key: \"/etc/attacker\"\nkey_hash:",
            1,
        );
        assert_eq!(parse(extra.as_bytes()).unwrap_err().code, ErrorCode::Malformed);
    }

    #[test]
    fn locate_never_creates_the_file() {
        let (_dir, paths) = repo();
        let location = locate(&paths, &key()).unwrap();
        assert!(!location.exists);
        assert!(!absolute_path(&paths, &key()).exists());
        assert_eq!(location.path, format!(".symbol-gate/notes/{}.md", key().note_stem()));
    }

    #[test]
    fn read_of_a_missing_note_is_none() {
        let (_dir, paths) = repo();
        assert!(read(&paths, &key()).unwrap().is_none());
    }

    #[test]
    fn ensure_is_idempotent() {
        let (_dir, paths) = repo();
        let first = ensure(&paths, &key()).unwrap();
        assert!(first.exists);
        let created = std::fs::read(absolute_path(&paths, &key())).unwrap();
        assert!(String::from_utf8_lossy(&created).contains("rust::pkg:a/struct:B"));

        write_body(&paths, &key(), "reviewer prose\n").unwrap();
        let second = ensure(&paths, &key()).unwrap();
        assert_eq!(first.path, second.path);
        assert_eq!(read(&paths, &key()).unwrap().unwrap().body, "reviewer prose\n");
    }

    #[test]
    fn write_body_repairs_mangled_front_matter() {
        let (_dir, paths) = repo();
        ensure(&paths, &key()).unwrap();
        std::fs::write(absolute_path(&paths, &key()), b"total garbage\n").unwrap();
        assert!(read(&paths, &key()).is_err());

        write_body(&paths, &key(), "recovered\n").unwrap();
        let note = read(&paths, &key()).unwrap().unwrap();
        assert_eq!(note.body, "recovered\n");
        assert_eq!(note.key_hash, key().note_stem());
    }

    #[test]
    fn migrate_preserves_the_original_and_refuses_to_clobber() {
        let (_dir, paths) = repo();
        let from = key();
        let to = SymbolKey::new("rust::pkg:a/struct:Renamed");
        write_body(&paths, &from, "why this exists\n").unwrap();

        let moved = migrate(&paths, &from, &to).unwrap();
        assert!(moved.exists);
        assert_eq!(read(&paths, &to).unwrap().unwrap().body, "why this exists\n");
        // The old note stays as history.
        assert_eq!(read(&paths, &from).unwrap().unwrap().body, "why this exists\n");

        write_body(&paths, &to, "edited at the destination\n").unwrap();
        let err = migrate(&paths, &from, &to).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(read(&paths, &to).unwrap().unwrap().body, "edited at the destination\n");
    }

    #[test]
    fn migrate_without_a_source_note_fails() {
        let (_dir, paths) = repo();
        let err = migrate(&paths, &key(), &SymbolKey::new("rust::pkg:a/struct:C")).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn a_note_filed_under_the_wrong_stem_is_rejected() {
        let (_dir, paths) = repo();
        let other = SymbolKey::new("rust::pkg:a/struct:C");
        // A well-formed note for `other`, placed at `key`'s path.
        std::fs::create_dir_all(paths.notes_dir()).unwrap();
        std::fs::write(absolute_path(&paths, &key()), render(&other, "smuggled\n")).unwrap();
        let err = read(&paths, &key()).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
    }

    #[test]
    fn crlf_front_matter_still_parses_with_an_intact_body() {
        let key = key();
        let file = format!(
            "---\r\nschema_version: 1\r\nsymbol_key: {}\r\nkey_hash: {}\r\n---\r\n\r\nbody\r\nmore\n",
            quote(key.as_str()),
            quote(&key.note_stem())
        );
        assert_eq!(parse(file.as_bytes()).unwrap().body, "body\r\nmore\n");
    }
}
