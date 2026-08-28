//! Repository and user-local storage layout, and atomic file writes.
//!
//! Repository state under `.symbol-gate/` is untrusted: every approval in it is
//! checked against a trusted key before it is believed, and an event that
//! cannot be is simply inert. Nothing user-local is ever authority.

use std::path::{Path, PathBuf};

use crate::error::{Error, ErrorCode, Result};

/// Directory name Symbol Gate owns inside a repository.
pub const REPO_DIR: &str = ".symbol-gate";

/// The trusted-key file's name inside [`REPO_DIR`].
pub const TRUSTED_KEYS: &str = "trusted_keys";

/// The trusted-key file as a reader sees it written: repository-relative, with
/// `/` separators on every platform.
///
/// Verification reports which line of this file held the key that signed, and
/// that report should read the same whoever ran it and from wherever, so the
/// path is spelled rather than derived from the absolute root.
pub const TRUSTED_KEYS_DISPLAY: &str = ".symbol-gate/trusted_keys";

/// Repository-side layout rooted at a working tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPaths {
    /// Absolute path to the repository root.
    pub root: PathBuf,
}

impl RepoPaths {
    /// Layout for an explicit repository root.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Walk up from `start` to the nearest ancestor containing `.symbol-gate/policy.toml`.
    pub fn discover(start: &Path) -> Result<Self> {
        let start = start
            .canonicalize()
            .map_err(|e| Error::io(start, e))?;
        for candidate in start.ancestors() {
            if candidate.join(REPO_DIR).join("policy.toml").is_file() {
                return Ok(Self::new(candidate));
            }
        }
        Err(Error::new(
            ErrorCode::NotInitialized,
            format!(
                "no {REPO_DIR}/policy.toml found in {} or any parent; run `symbol-gate init`",
                start.display()
            ),
        ))
    }

    /// The `.symbol-gate` directory.
    pub fn base(&self) -> PathBuf {
        self.root.join(REPO_DIR)
    }

    /// The signed extraction policy.
    pub fn policy(&self) -> PathBuf {
        self.base().join("policy.toml")
    }

    /// The public keys verification accepts approvals from.
    ///
    /// The one trust source there is. Committed with the code, read from the
    /// repository under review, and named nowhere else in the codebase so the
    /// location has a single definition.
    pub fn trusted_keys(&self) -> PathBuf {
        self.base().join(TRUSTED_KEYS)
    }

    /// The approved-state directory.
    pub fn approved_dir(&self) -> PathBuf {
        self.base().join("approved")
    }

    /// The directory holding one file per signed approval event.
    ///
    /// Append-only. Signing a symbol today must not disturb the evidence that
    /// covers a symbol nobody has touched, so nothing here is ever overwritten.
    pub fn events_dir(&self) -> PathBuf {
        self.approved_dir().join("events")
    }

    /// The symbol-path lookup for approvals, notes, and open questions.
    ///
    /// A convenience for finding files, never an authority: the events are the
    /// evidence, and this is rebuilt whenever it disagrees with them.
    pub fn approval_index(&self) -> PathBuf {
        self.approved_dir().join("index.json")
    }

    /// The directory holding one Markdown note per symbol.
    ///
    /// Written by an agent with an ordinary file write, read by the review
    /// application. Nothing in this crate mediates it.
    pub fn notes_dir(&self) -> PathBuf {
        self.base().join("notes")
    }

    /// One note file by its name, as `index.json` records it.
    pub fn note_file(&self, file: &str) -> PathBuf {
        self.notes_dir().join(file)
    }

    /// Working directory for extractor output, ignored by scope and never signed.
    pub fn work_dir(&self) -> PathBuf {
        self.base().join("work")
    }

    /// Make an absolute path repository-relative with `/` separators.
    pub fn relativize(&self, path: &Path) -> Result<String> {
        let relative = path.strip_prefix(&self.root).map_err(|_| {
            Error::new(
                ErrorCode::InvalidArgument,
                format!("{} is outside repository root {}", path.display(), self.root.display()),
            )
        })?;
        Ok(to_slash(relative))
    }
}

/// User-local layout, outside candidate repository authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPaths {
    /// Root of Symbol Gate's user-local state.
    pub root: PathBuf,
}

impl UserPaths {
    /// Resolve user-local state, honoring `SYMBOL_GATE_HOME` for tests and CI.
    pub fn resolve() -> Result<Self> {
        if let Some(explicit) = std::env::var_os("SYMBOL_GATE_HOME") {
            return Ok(Self { root: PathBuf::from(explicit) });
        }
        let base = dirs::data_dir().ok_or_else(|| {
            Error::new(
                ErrorCode::Io,
                "cannot determine a user data directory; set SYMBOL_GATE_HOME",
            )
        })?;
        Ok(Self { root: base.join("symbol-gate") })
    }

    /// Per-repository user-local state directory.
    pub fn repo_dir(&self, repository_id: &str) -> PathBuf {
        self.root.join("repos").join(sanitize_id(repository_id))
    }

    /// The user-local signer configuration.
    pub fn signer_config(&self) -> PathBuf {
        self.root.join("signer.json")
    }

    /// A collision-free user-local directory for one client's own state.
    ///
    /// Clients layered on the core — a review web application, an editor
    /// integration — keep their preferences here rather than in the repository,
    /// where a coding agent could edit them. Nothing stored here is approval
    /// evidence or reviewer state.
    pub fn client_dir(&self, client: &str) -> PathBuf {
        self.root.join("clients").join(sanitize_id(client))
    }
}

/// A collision-free, path-safe component for an arbitrary identifier.
///
/// Hashed rather than character-substituted: substitution mapped `a.b`, `a/b`,
/// and `a_b` onto one directory, so two repositories could share a user-local
/// session. The empty id is the one exception — it adds no component and names
/// the parent directory itself, which `Policy::validate` already prevents by
/// rejecting an empty `repository_id`.
fn sanitize_id(id: &str) -> String {
    if id.is_empty() {
        return String::new();
    }
    crate::canonical::sha256_hex(id.as_bytes())[..32].to_string()
}

/// Render a path with `/` separators regardless of host platform.
pub fn to_slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Write bytes durably: temp file in the same directory, fsync, then rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;

    let parent = path.parent().ok_or_else(|| {
        Error::new(ErrorCode::InvalidArgument, format!("{} has no parent directory", path.display()))
    })?;
    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;

    let temp = parent.join(format!(
        ".{}.tmp{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    {
        let mut file = std::fs::File::create(&temp).map_err(|e| Error::io(&temp, e))?;
        file.write_all(bytes).map_err(|e| Error::io(&temp, e))?;
        file.sync_all().map_err(|e| Error::io(&temp, e))?;
    }
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        Error::io(path, e)
    })?;
    sync_directory(parent);
    Ok(())
}

/// Flush a directory entry so a completed rename survives a crash.
///
/// `sync_all` on the file makes its *contents* durable; without this the rename
/// that published them can still be lost, which is how approval evidence
/// disappears after a write that reported success. Best effort: on platforms
/// where a directory cannot be opened as a file this is a no-op, and a sync
/// failure is not a reason to fail a write that already landed.
fn sync_directory(parent: &Path) {
    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
}

/// Write a set of files so that either all of them land or none do.
///
/// Every temp file is written and fsynced first; renames happen only after all
/// writes succeed. A crash between renames can leave a partial set, which
/// verification detects as invalid approval evidence rather than trusting it.
pub fn write_all_atomic(files: &[(PathBuf, Vec<u8>)]) -> Result<()> {
    use std::io::Write;

    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| -> Result<()> {
        for (path, bytes) in files {
            let parent = path.parent().ok_or_else(|| {
                Error::new(
                    ErrorCode::InvalidArgument,
                    format!("{} has no parent directory", path.display()),
                )
            })?;
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
            let temp = parent.join(format!(
                ".{}.tmp{}",
                path.file_name().unwrap_or_default().to_string_lossy(),
                std::process::id()
            ));
            let mut file = std::fs::File::create(&temp).map_err(|e| Error::io(&temp, e))?;
            file.write_all(bytes).map_err(|e| Error::io(&temp, e))?;
            file.sync_all().map_err(|e| Error::io(&temp, e))?;
            staged.push((temp, path.clone()));
        }
        Ok(())
    })();

    if let Err(err) = result {
        for (temp, _) in &staged {
            let _ = std::fs::remove_file(temp);
        }
        return Err(err);
    }

    for (temp, final_path) in &staged {
        std::fs::rename(temp, final_path).map_err(|e| Error::io(final_path, e))?;
        if let Some(parent) = final_path.parent() {
            sync_directory(parent);
        }
    }
    Ok(())
}

/// Read a file, mapping absence to a typed error.
pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::io(path, e))
}

/// Generate a fresh repository identity that no repository content can forge into another's.
pub fn new_repository_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).map_err(|e| {
        Error::new(ErrorCode::Io, format!("cannot obtain randomness for repository id: {e}"))
    })?;
    Ok(format!("sg-{}", hex::encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn write_all_atomic_leaves_nothing_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.json");
        let bad = PathBuf::from("/");
        let err = write_all_atomic(&[(good.clone(), b"x".to_vec()), (bad, b"y".to_vec())]);
        assert!(err.is_err());
        assert!(!good.exists());
    }

    #[test]
    fn repository_ids_are_unique() {
        assert_ne!(new_repository_id().unwrap(), new_repository_id().unwrap());
    }

    #[test]
    fn distinct_repository_ids_never_share_a_directory() {
        // Character substitution mapped all three of these onto `a_b`, so two
        // repositories could share one user-local session.
        let paths = UserPaths { root: PathBuf::from("/state") };
        let dirs: Vec<PathBuf> =
            ["a.b", "a/b", "a_b", "A_B"].iter().map(|id| paths.repo_dir(id)).collect();
        let mut unique = dirs.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), dirs.len(), "ids collided: {dirs:?}");

        // Still exactly one path-safe component below `repos`.
        for dir in &dirs {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(name.len(), 32);
            assert!(name.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        }
    }

    #[test]
    fn an_empty_repository_id_adds_no_component() {
        // The degenerate case `Policy::validate` already rejects upstream; kept
        // so the user-state layout has no surprising empty-hash directory.
        let paths = UserPaths { root: PathBuf::from("/state") };
        assert_eq!(paths.repo_dir(""), PathBuf::from("/state").join("repos"));
    }

    #[test]
    fn repository_ids_map_stably_across_runs() {
        let paths = UserPaths { root: PathBuf::from("/state") };
        assert_eq!(paths.repo_dir("sg-abc"), paths.repo_dir("sg-abc"));
    }

    /// A note file name is chosen by the tool, not derived from a symbol, so
    /// nothing about a symbol path can make one unrepresentable.
    #[test]
    fn note_paths_stay_under_the_notes_directory() {
        let paths = RepoPaths::new("/repo");
        let note = paths.note_file("quiet-brass-lantern.md");
        assert!(note.starts_with(paths.notes_dir()));
        assert_eq!(note.file_name().unwrap(), "quiet-brass-lantern.md");
    }
}
