//! `symbol-gate notes`.

use std::io::Read;
use std::path::Path;

use serde::Serialize;
use symbol_gate_core::notes;
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::workspace::Workspace;
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::cli::NotesCommand;
use crate::commands::{workspace, Ctx};
use crate::json::Outcome;

/// Dispatch one `notes` subcommand.
pub fn run(ctx: &Ctx, command: &NotesCommand) -> Result<Outcome> {
    match command {
        NotesCommand::Path { symbol_key } => path(symbol_key),
        NotesCommand::Show { symbol_key } => show(symbol_key),
        NotesCommand::Edit { symbol_key, body_file, if_unchanged } => {
            edit(ctx, symbol_key, body_file, if_unchanged.as_deref())
        }
        NotesCommand::Migrate { from_symbol_key, to_symbol_key } => {
            migrate(ctx, from_symbol_key, to_symbol_key)
        }
    }
}

/// Where a symbol's note lives.
#[derive(Debug, Serialize)]
struct NotePathResult {
    /// The canonical symbol key, exactly as given.
    symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    path: String,
    /// Whether the note file currently exists.
    exists: bool,
    /// SHA-256 of the note's exact bytes, absent when it does not exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<String>,
    /// Whether the key was found in the evidence named by `known_symbol_evidence`.
    ///
    /// A note is keyed by the string, so an unknown key still resolves to a path.
    known_symbol: bool,
    /// What `known_symbol` was decided against, without rerunning extractors.
    known_symbol_evidence: String,
}

/// A symbol note's contents.
#[derive(Debug, Serialize)]
struct NoteShowResult {
    /// The canonical symbol key.
    symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    path: String,
    /// Whether the note file exists.
    exists: bool,
    /// SHA-256 of the note's exact bytes, absent when it does not exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<String>,
    /// The Markdown body, absent when the note does not exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

/// The result of writing a note body.
#[derive(Debug, Serialize)]
struct NoteEditResult {
    /// The canonical symbol key.
    symbol_key: SymbolKey,
    /// Repository-relative path with `/` separators.
    path: String,
    /// SHA-256 of the note's exact bytes after the write.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<String>,
    /// Number of body bytes written.
    body_bytes: usize,
}

/// Report a symbol's portable note path.
fn path(key: &SymbolKey) -> Result<Outcome> {
    let workspace = workspace()?;
    let location = workspace.note(key)?;
    let (known_symbol, evidence) = known_symbol(&workspace, key)?;

    let mut lines = vec![location.path.clone()];
    if !known_symbol {
        lines.push(format!(
            "warning: {key} is not in {evidence}; the note is keyed by the string as given"
        ));
    }
    Outcome::lines(
        &NotePathResult {
            symbol_key: key.clone(),
            path: location.path,
            exists: location.exists,
            content_digest: location.content_digest,
            known_symbol,
            known_symbol_evidence: evidence,
        },
        lines,
    )
}

/// Print a symbol's note.
fn show(key: &SymbolKey) -> Result<Outcome> {
    let workspace = workspace()?;
    let location = workspace.note(key)?;
    let note = notes::read(workspace.paths(), key)?;

    let lines = match &note {
        Some(note) => vec![note.body.clone()],
        None => vec![format!("no note at {}", location.path)],
    };
    Outcome::lines(
        &NoteShowResult {
            symbol_key: key.clone(),
            path: location.path,
            exists: location.exists,
            content_digest: location.content_digest,
            body: note.map(|note| note.body),
        },
        lines,
    )
}

/// Replace a symbol note's body with the contents of a file.
fn edit(
    ctx: &Ctx,
    key: &SymbolKey,
    body_file: &Path,
    if_unchanged: Option<&str>,
) -> Result<Outcome> {
    let body = read_body(body_file)?;
    let workspace = workspace()?;
    // `write_note` fails `note_stale` when the note moved under a caller that
    // supplied a digest; without one the write is deliberately unconditional.
    let location = workspace.write_note(key, &body, if_unchanged)?;
    ctx.progress(format!("wrote {}", location.path));

    Outcome::lines(
        &NoteEditResult {
            symbol_key: key.clone(),
            path: location.path.clone(),
            content_digest: location.content_digest,
            body_bytes: body.len(),
        },
        vec![location.path],
    )
}

/// What copying a note to another symbol did.
#[derive(Debug, Serialize)]
struct NoteMigrateResult {
    /// The symbol whose note was copied.
    from_symbol_key: SymbolKey,
    /// The symbol that received the copy.
    to_symbol_key: SymbolKey,
    /// Repository-relative path of the new note.
    path: String,
    /// SHA-256 of the new note's exact bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<String>,
    /// Always true: the original note stays on disk as history.
    source_preserved: bool,
    /// What migrating does and does not assert.
    note: &'static str,
}

/// What a migration asserts, stated wherever one happens.
const MIGRATE_NOTE: &str = "the original note is preserved as history rather than moved. Migrating records the reviewer's assertion that two symbols are connected; it is not a claim by Symbol Gate that they are the same declaration, because a rename is a removal plus an addition and nothing here detects renames.";

/// Copy one symbol's note to another symbol key.
fn migrate(ctx: &Ctx, from: &SymbolKey, to: &SymbolKey) -> Result<Outcome> {
    let workspace = workspace()?;
    // An existing destination note is refused rather than overwritten, and a
    // missing source is refused rather than silently creating an empty note.
    let location = notes::migrate(workspace.paths(), from, to)?;
    ctx.progress(format!("wrote {}", location.path));

    let source = notes::locate(workspace.paths(), from)?;
    Outcome::lines(
        &NoteMigrateResult {
            from_symbol_key: from.clone(),
            to_symbol_key: to.clone(),
            path: location.path.clone(),
            content_digest: location.content_digest,
            source_preserved: source.exists,
            note: MIGRATE_NOTE,
        },
        vec![
            format!("copied {from} note to {to}"),
            location.path,
            format!("{} still has its own note", from),
            "this records your assertion that the two are connected, not a rename".to_string(),
        ],
    )
}

/// Read a note body from a file, or from standard input for `-`.
fn read_body(body_file: &Path) -> Result<String> {
    if body_file == Path::new("-") {
        let mut body = String::new();
        std::io::stdin()
            .read_to_string(&mut body)
            .map_err(|e| Error::new(ErrorCode::Io, format!("cannot read the note body from stdin: {e}")))?;
        return Ok(body);
    }
    let bytes = std::fs::read(body_file).map_err(|e| Error::io(body_file, e))?;
    String::from_utf8(bytes).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("{} is not valid UTF-8: {e}", body_file.display()),
        )
        .with_detail(ErrorDetail::File(body_file.display().to_string()))
    })
}

/// Whether a key is a symbol this repository knows about, and on what evidence.
///
/// Deliberately does not rerun extractors: resolving a note path must stay cheap
/// enough for an agent to call per symbol. The answer is therefore a claim about
/// the stored evidence it names, not about a freshly built surface.
fn known_symbol(workspace: &Workspace, key: &SymbolKey) -> Result<(bool, String)> {
    let mut sources: Vec<&str> = Vec::new();
    let mut known = false;

    if let Some(surface) = workspace.approved_surface()? {
        sources.push("the approved surface");
        known |= surface.get(key).is_some();
    }
    if let Some(session) = workspace.session()? {
        sources.push("the current review session");
        known |= session.items.iter().any(|item| &item.symbol_key == key);
    }

    let evidence = match sources.len() {
        0 => "no approved surface or review session".to_string(),
        1 => sources[0].to_string(),
        _ => sources.join(" or "),
    };
    Ok((known, evidence))
}
