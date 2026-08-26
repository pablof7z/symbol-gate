//! Path, identity, and atomic-write behaviour that has to hold on every host.
//!
//! Symbol Gate's stored state is copied between machines and filesystems: a
//! repository is cloned onto Windows, a note file lands on a case-insensitive
//! APFS volume, a repository id arrives from an untrusted repository. Anything
//! that reaches a digest must be host-independent, and anything that reaches the
//! filesystem must not be able to escape the directory it was given.
//!
//! Assertions here are written to hold on every platform wherever the behaviour
//! is genuinely the same; `#[cfg]` appears only where it genuinely differs.

use std::path::{Path, PathBuf};

use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::notes;
use symbol_gate_core::store::{
    read_file, to_slash, write_all_atomic, write_atomic, RepoPaths, UserPaths, REPO_DIR,
};
use symbol_gate_core::symbol::SymbolKey;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Build a path from components using the host's native separator.
///
/// The point of every `to_slash` assertion below: the input is native, the
/// output must not be.
fn native(parts: &[&str]) -> PathBuf {
    parts.iter().collect()
}

fn init_repo(root: &Path) {
    std::fs::create_dir_all(root.join(REPO_DIR)).unwrap();
    std::fs::write(root.join(REPO_DIR).join("policy.toml"), b"# fixture\n").unwrap();
}

/// Every temp file `write_atomic` could have left behind, anywhere under `root`.
fn temp_leftovers(root: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        // `min_depth(1)` skips the root itself: a `tempfile` directory is named
        // `.tmpXXXXXX`, and matching it would make this helper always fire.
        .min_depth(1)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().to_path_buf())
        .filter(|path| path.file_name().is_some_and(|n| n.to_string_lossy().contains(".tmp")))
        .collect()
}

// ---------------------------------------------------------------------------
// to_slash
// ---------------------------------------------------------------------------

#[test]
fn to_slash_renders_native_separators_as_forward_slashes() {
    assert_eq!(to_slash(&native(&["crates", "core", "src", "lib.rs"])), "crates/core/src/lib.rs");
    assert_eq!(to_slash(&native(&["a", "b"])), "a/b");
    assert_eq!(to_slash(Path::new("a")), "a");
    assert_eq!(to_slash(Path::new("")), "");

    // The native path really did use a native separator, so on Windows this is
    // a backslash-to-slash conversion and not a no-op.
    #[cfg(windows)]
    assert!(native(&["a", "b"]).to_string_lossy().contains('\\'));
    #[cfg(unix)]
    assert_eq!(native(&["a", "b"]).to_string_lossy(), "a/b");
}

#[test]
fn to_slash_is_idempotent() {
    // Output feeds back into globs and manifests, so re-rendering must be a
    // fixed point or a path could drift each time it round-trips.
    for parts in [vec!["a"], vec!["a", "b", "c"], vec!["a b", "c-d.rs"]] {
        let once = to_slash(&native(&parts));
        assert_eq!(to_slash(Path::new(&once)), once);
    }
}

#[test]
fn to_slash_preserves_names_that_are_not_separators() {
    assert_eq!(to_slash(&native(&["a b", "c.d", "e-f"])), "a b/c.d/e-f");
    assert_eq!(to_slash(&native(&["\u{e9}t\u{e9}", "mod.rs"])), "\u{e9}t\u{e9}/mod.rs");
}

// ---------------------------------------------------------------------------
// RepoPaths::relativize
// ---------------------------------------------------------------------------

#[test]
fn relativize_renders_repository_relative_slash_paths() {
    let paths = RepoPaths::new(native(&["repo"]));
    assert_eq!(
        paths.relativize(&native(&["repo", "crates", "core", "src", "lib.rs"])).unwrap(),
        "crates/core/src/lib.rs"
    );
    // The root itself relativizes to the empty path, not to an error.
    assert_eq!(paths.relativize(&native(&["repo"])).unwrap(), "");
}

#[test]
fn relativize_tolerates_a_root_written_with_a_trailing_separator() {
    let trailing = PathBuf::from(format!("{}{}", to_slash(&native(&["repo"])), "/"));
    let paths = RepoPaths::new(trailing);
    assert_eq!(paths.relativize(&native(&["repo", "src", "lib.rs"])).unwrap(), "src/lib.rs");
}

#[test]
fn relativize_rejects_a_path_outside_the_root() {
    let paths = RepoPaths::new(native(&["repo"]));
    let err = paths.relativize(&native(&["elsewhere", "src", "lib.rs"])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[test]
fn relativize_rejects_a_sibling_whose_name_starts_with_the_root() {
    // A textual prefix test would accept `/repository/...` under root `/repo`.
    // Stripping by component is what makes this an error.
    let paths = RepoPaths::new(native(&["repo"]));
    let err = paths.relativize(&native(&["repository", "src", "lib.rs"])).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

// ---------------------------------------------------------------------------
// RepoPaths::discover
// ---------------------------------------------------------------------------

#[test]
fn discover_walks_up_to_the_repository_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    init_repo(&root);
    let nested = root.join("crates").join("core").join("src");
    std::fs::create_dir_all(&nested).unwrap();

    assert_eq!(RepoPaths::discover(&nested).unwrap().root, root);
    assert_eq!(RepoPaths::discover(&root).unwrap().root, root);
}

#[test]
fn discover_reports_not_initialized_when_no_policy_exists() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    std::fs::create_dir_all(&nested).unwrap();

    // A `.symbol-gate` directory without a policy is not an initialized
    // repository: the policy file is what `init` writes and what is signed.
    std::fs::create_dir_all(nested.join(REPO_DIR)).unwrap();

    let err = RepoPaths::discover(&nested).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotInitialized);
}

#[test]
fn discover_picks_the_nearest_ancestor_when_repositories_nest() {
    let dir = tempfile::tempdir().unwrap();
    let outer = dir.path().canonicalize().unwrap();
    init_repo(&outer);
    let inner = outer.join("vendor").join("embedded");
    std::fs::create_dir_all(&inner).unwrap();
    init_repo(&inner);
    let deep = inner.join("src").join("deep");
    std::fs::create_dir_all(&deep).unwrap();

    // The nearer policy wins, so a vendored repository governs its own files
    // rather than silently inheriting the outer repository's signed policy.
    assert_eq!(RepoPaths::discover(&deep).unwrap().root, inner);
    assert_eq!(RepoPaths::discover(&outer.join("vendor")).unwrap().root, outer);
}

#[test]
fn discover_reports_io_for_a_start_path_that_does_not_exist() {
    let dir = tempfile::tempdir().unwrap();
    let err = RepoPaths::discover(&dir.path().join("missing")).unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
}

// ---------------------------------------------------------------------------
// Repository layout
// ---------------------------------------------------------------------------

#[test]
fn repository_layout_stays_under_the_symbol_gate_directory() {
    let paths = RepoPaths::new(native(&["repo"]));
    let base = paths.base();
    for path in [
        paths.policy(),
        paths.approved_dir(),
        paths.approved_surface(),
        paths.statement(),
        paths.signature(),
        paths.notes_dir(),
        paths.feedback_dir(),
        paths.feedback_export(),
        paths.work_dir(),
        paths.note(&SymbolKey::new("rust::struct:A")),
    ] {
        assert!(path.starts_with(&base), "{} escaped {}", path.display(), base.display());
    }
    assert_eq!(base.file_name().unwrap(), REPO_DIR);
}

// ---------------------------------------------------------------------------
// Note file names
// ---------------------------------------------------------------------------

fn note_name(paths: &RepoPaths, key: &str) -> String {
    paths
        .note(&SymbolKey::new(key))
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Symbol keys that would be hostile, ambiguous, or unrepresentable as filenames.
const HOSTILE_KEYS: &[&str] = &[
    "rust::pkg:a/struct:B",
    "rust::pkg:a/struct:b",
    "rust::pkg:a/struct:B/method:read#0",
    "ts::ns:a/iface:With Spaces",
    "rust::pkg:\u{e9}t\u{e9}/struct:Caf\u{e9}",
    "rust::pkg:e\u{301}te\u{301}/struct:Cafe\u{301}",
    "rust::pkg:a/struct:..",
    "rust::pkg:a/struct:CON",
    "rust::pkg:a/struct:a:b\\c",
];

#[test]
fn note_names_are_thirty_two_lowercase_hex_digits_and_md() {
    let paths = RepoPaths::new(native(&["repo"]));
    for key in HOSTILE_KEYS {
        let name = note_name(&paths, key);
        let stem = name.strip_suffix(".md").expect("note files are Markdown");
        assert_eq!(stem.len(), 32, "{key} produced {name}");
        assert!(
            stem.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
            "{key} produced {name}, which is not lowercase hex"
        );
        // No separator, no drive letter, no Unicode, nothing a filesystem or a
        // shell could reinterpret.
        assert!(!name.contains('/') && !name.contains('\\') && !name.contains(':'));
        assert!(name.is_ascii());
        assert_eq!(name, name.to_lowercase());
    }
}

#[test]
fn note_names_are_stable_and_never_collide() {
    let paths = RepoPaths::new(native(&["repo"]));
    let mut seen: Vec<(String, &str)> = Vec::new();
    for key in HOSTILE_KEYS {
        let name = note_name(&paths, key);
        // Stable across calls: a note written yesterday is found today.
        assert_eq!(name, note_name(&paths, key));
        if let Some((_, other)) = seen.iter().find(|(existing, _)| existing == &name) {
            panic!("{key} and {other} share note file {name}");
        }
        seen.push((name, key));
    }
    assert_eq!(seen.len(), HOSTILE_KEYS.len());
}

#[test]
fn note_names_distinguish_keys_that_differ_only_by_case() {
    // Case-insensitive filesystems are the hazard: `B` and `b` are different
    // symbols and must not land in the same file on APFS or NTFS.
    let paths = RepoPaths::new(native(&["repo"]));
    let upper = note_name(&paths, "rust::pkg:a/struct:B");
    let lower = note_name(&paths, "rust::pkg:a/struct:b");
    assert_ne!(upper, lower);
    assert_ne!(upper.to_lowercase(), lower.to_lowercase());
}

#[test]
fn note_names_are_independent_of_the_repository_root() {
    // The stem hashes the symbol key alone, so a checkout at a different path
    // finds the same note.
    let a = RepoPaths::new(native(&["one", "repo"]));
    let b = RepoPaths::new(native(&["another", "place", "repo"]));
    assert_eq!(note_name(&a, "rust::struct:A"), note_name(&b, "rust::struct:A"));
}

#[test]
fn note_files_round_trip_through_a_real_filesystem() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    for key in HOSTILE_KEYS {
        let note = paths.note(&SymbolKey::new(*key));
        write_atomic(&note, key.as_bytes()).unwrap();
    }
    for key in HOSTILE_KEYS {
        let note = paths.note(&SymbolKey::new(*key));
        assert_eq!(read_file(&note).unwrap(), key.as_bytes(), "{key} was overwritten");
    }
    let written = std::fs::read_dir(paths.notes_dir()).unwrap().count();
    assert_eq!(written, HOSTILE_KEYS.len(), "two keys collided on this filesystem");
}

// ---------------------------------------------------------------------------
// UserPaths
// ---------------------------------------------------------------------------

#[test]
fn user_layout_stays_under_its_root() {
    let paths = UserPaths { root: native(&["home", "state", "symbol-gate"]) };
    for path in [
        paths.repo_dir("sg-abc"),
        paths.session("sg-abc"),
        paths.trust_store(),
        paths.signer_config(),
    ] {
        assert!(path.starts_with(&paths.root), "{} escaped its root", path.display());
    }
    assert_eq!(paths.session("sg-abc").parent().unwrap(), paths.repo_dir("sg-abc"));
}

/// Repository ids arrive from `.symbol-gate/policy.toml`, which a hostile
/// repository controls completely. None of them may reach outside the user's
/// state directory or collapse two repositories into one directory.
const HOSTILE_IDS: &[&str] = &[
    "..",
    "../..",
    "../../../etc/passwd",
    "sg-a/../../b",
    "/absolute",
    "C:\\Windows\\System32",
    "a\0b",
    "a\nb",
    ".",
    "",
    "con",
    "sg-\u{e9}",
];

#[test]
fn a_hostile_repository_id_cannot_escape_the_user_state_directory() {
    let paths = UserPaths { root: native(&["home", "state", "symbol-gate"]) };
    let repos = paths.root.join("repos");
    for id in HOSTILE_IDS {
        let dir = paths.repo_dir(id);
        assert!(dir.starts_with(&repos), "{id:?} produced {}", dir.display());
        assert!(paths.session(id).starts_with(&repos));

        // At most one component below `repos`: the id can neither climb out nor
        // fan out into a subtree. The empty id is the degenerate case — it adds
        // no component and names `repos` itself — and `Policy::validate` rejects
        // an empty `repository_id` before it can ever reach here.
        let tail: Vec<_> = dir.strip_prefix(&repos).unwrap().components().collect();
        if id.is_empty() {
            assert!(tail.is_empty());
            continue;
        }
        assert_eq!(tail.len(), 1, "{id:?} produced {} components", tail.len());
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{id:?} produced component {name}"
        );
        assert!(!name.contains(std::path::MAIN_SEPARATOR));
    }
}

#[test]
fn a_hostile_repository_id_writes_only_where_it_is_allowed_to() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let paths = UserPaths { root: root.clone() };

    for id in HOSTILE_IDS {
        let session = paths.session(id);
        write_atomic(&session, b"{}").unwrap();
        assert!(session.canonicalize().unwrap().starts_with(&root));
    }
    // Nothing landed outside `repos/`.
    let stray = walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .any(|e| !e.path().starts_with(root.join("repos")));
    assert!(!stray, "a hostile id wrote outside repos/");
}

#[test]
fn user_paths_resolve_honours_the_environment_then_the_platform_data_dir() {
    // The only test in this file that touches the process environment. Cargo
    // runs tests as threads in one process, so `set_var` is global: keep both
    // branches here, and do not read SYMBOL_GATE_HOME from any other test.
    let previous = std::env::var_os("SYMBOL_GATE_HOME");

    let explicit = native(&["custom", "symbol-gate-home"]);
    std::env::set_var("SYMBOL_GATE_HOME", &explicit);
    assert_eq!(UserPaths::resolve().unwrap().root, explicit);

    std::env::remove_var("SYMBOL_GATE_HOME");
    let fallback = UserPaths::resolve();
    match dirs::data_dir() {
        Some(data) => assert_eq!(fallback.unwrap().root, data.join("symbol-gate")),
        // A host with no data directory must say so rather than guessing a path.
        None => assert_eq!(fallback.unwrap_err().code, ErrorCode::Io),
    }

    match previous {
        Some(value) => std::env::set_var("SYMBOL_GATE_HOME", value),
        None => std::env::remove_var("SYMBOL_GATE_HOME"),
    }
}

// ---------------------------------------------------------------------------
// write_atomic
// ---------------------------------------------------------------------------

#[test]
fn write_atomic_creates_missing_parents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a").join("b").join("c").join("surface.json");
    write_atomic(&path, b"{}").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_atomic_replaces_an_existing_file_without_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("surface.json");
    write_atomic(&path, b"first").unwrap();
    write_atomic(&path, b"second").unwrap();
    write_atomic(&path, b"third").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"third");
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_atomic_writes_empty_and_binary_content_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    write_atomic(&empty, b"").unwrap();
    assert_eq!(std::fs::read(&empty).unwrap(), b"");

    // Signature files are binary; nothing may translate line endings.
    let binary = dir.path().join("statement.sig");
    let bytes: Vec<u8> = (0u8..=255).collect();
    write_atomic(&binary, &bytes).unwrap();
    assert_eq!(std::fs::read(&binary).unwrap(), bytes);
    let crlf = dir.path().join("crlf");
    write_atomic(&crlf, b"a\r\nb").unwrap();
    assert_eq!(std::fs::read(&crlf).unwrap(), b"a\r\nb");
}

#[test]
fn write_atomic_leaves_the_target_untouched_when_the_rename_fails() {
    let dir = tempfile::tempdir().unwrap();
    // A directory standing where the file should go: the rename cannot succeed.
    let target = dir.path().join("occupied");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("keep.txt"), b"kept").unwrap();

    let err = write_atomic(&target, b"replacement").unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
    assert!(target.is_dir(), "the existing target was destroyed");
    assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"kept");
    // The staged temp file is cleaned up even on the failing path.
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_atomic_rejects_a_path_with_no_parent() {
    let err = write_atomic(Path::new(""), b"x").unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

// ---------------------------------------------------------------------------
// write_all_atomic
// ---------------------------------------------------------------------------

#[test]
fn write_all_atomic_lands_every_file_and_creates_parents() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    let files = vec![
        (paths.approved_surface(), b"surface".to_vec()),
        (paths.statement(), b"statement".to_vec()),
        (paths.signature(), b"signature".to_vec()),
        (paths.notes_dir().join("deep").join("note.md"), b"note".to_vec()),
    ];
    write_all_atomic(&files).unwrap();

    for (path, expected) in &files {
        assert_eq!(&std::fs::read(path).unwrap(), expected);
    }
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_all_atomic_replaces_a_whole_set_of_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    let first = vec![
        (paths.approved_surface(), b"old surface".to_vec()),
        (paths.statement(), b"old statement".to_vec()),
    ];
    write_all_atomic(&first).unwrap();
    let second = vec![
        (paths.approved_surface(), b"new surface".to_vec()),
        (paths.statement(), b"new statement".to_vec()),
    ];
    write_all_atomic(&second).unwrap();

    assert_eq!(std::fs::read(paths.approved_surface()).unwrap(), b"new surface");
    assert_eq!(std::fs::read(paths.statement()).unwrap(), b"new statement");
    assert_eq!(std::fs::read_dir(paths.approved_dir()).unwrap().count(), 2);
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_all_atomic_lands_nothing_when_one_member_cannot_be_staged() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    write_all_atomic(&[(paths.approved_surface(), b"signed surface".to_vec())]).unwrap();

    // Every temp file is staged before any rename, so a failure on the second
    // member must leave the first member's target exactly as it was.
    let err = write_all_atomic(&[
        (paths.approved_surface(), b"replacement surface".to_vec()),
        (PathBuf::from(""), b"unwritable".to_vec()),
        (paths.statement(), b"statement".to_vec()),
    ])
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    assert_eq!(std::fs::read(paths.approved_surface()).unwrap(), b"signed surface");
    assert!(!paths.statement().exists());
    assert!(temp_leftovers(dir.path()).is_empty());
}

#[test]
fn write_all_atomic_accepts_an_empty_set() {
    write_all_atomic(&[]).unwrap();
}

// ---------------------------------------------------------------------------
// NoteLocation identity
// ---------------------------------------------------------------------------

#[test]
fn locate_reports_an_absent_note_without_a_digest() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    let key = SymbolKey::new("rust::pkg:a/struct:B");

    let location = notes::locate(&paths, &key).unwrap();
    assert!(!location.exists);
    assert_eq!(location.content_digest, None);
    assert_eq!(location.symbol_key, key);
    // The reported path is repository-relative with `/`, on every host.
    assert!(!location.path.contains('\\'));
    assert_eq!(location.path, format!(".symbol-gate/notes/{}.md", key.note_stem()));
}

#[test]
fn a_note_content_digest_matches_the_bytes_on_disk_and_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    let key = SymbolKey::new("rust::pkg:a/struct:B");

    let written = notes::write_body(&paths, &key, "Reviewed: the relay field is intentional.")
        .unwrap();
    assert!(written.exists);
    let digest = written.content_digest.clone().unwrap();
    let on_disk = std::fs::read(dir.path().join(&written.path)).unwrap();
    assert_eq!(digest, symbol_gate_core::canonical::sha256_hex(&on_disk));

    // Stable across runs: re-locating an untouched note yields the same digest.
    assert_eq!(notes::locate(&paths, &key).unwrap().content_digest, Some(digest.clone()));
    assert_eq!(notes::locate(&paths, &key).unwrap().content_digest, Some(digest.clone()));

    // And moves when the body does.
    let edited = notes::write_body(&paths, &key, "Reviewed again.").unwrap();
    assert_ne!(edited.content_digest.unwrap(), digest);
}

#[test]
fn two_symbols_never_share_a_note_path_or_a_content_digest() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());

    let mut paths_seen: Vec<(String, &str)> = Vec::new();
    let mut digests_seen: Vec<(String, &str)> = Vec::new();
    for raw in HOSTILE_KEYS {
        let key = SymbolKey::new(*raw);
        // Identical bodies on purpose: the digest must still differ, because
        // front matter binds each note to its own symbol key.
        let location = notes::write_body(&paths, &key, "Same body everywhere.").unwrap();
        let digest = location.content_digest.clone().unwrap();

        if let Some((_, other)) = paths_seen.iter().find(|(p, _)| p == &location.path) {
            panic!("{raw} and {other} share note path {}", location.path);
        }
        if let Some((_, other)) = digests_seen.iter().find(|(d, _)| d == &digest) {
            panic!("{raw} and {other} share content digest {digest}");
        }
        paths_seen.push((location.path, raw));
        digests_seen.push((digest, raw));
    }
    assert_eq!(paths_seen.len(), HOSTILE_KEYS.len());
    assert_eq!(digests_seen.len(), HOSTILE_KEYS.len());
}

#[test]
fn a_conditional_note_write_refuses_a_stale_digest() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RepoPaths::new(dir.path());
    let key = SymbolKey::new("rust::pkg:a/struct:B");

    // Expecting a prior version of a note that does not exist is stale.
    let err = notes::write_body_if_unchanged(&paths, &key, "body", Some(&"0".repeat(64)))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NoteStale);

    let first = notes::write_body(&paths, &key, "first").unwrap();
    let digest = first.content_digest.unwrap();

    // The digest a reader saw still matches, so the write lands.
    let second =
        notes::write_body_if_unchanged(&paths, &key, "second", Some(&digest)).unwrap();
    assert_ne!(second.content_digest.as_deref(), Some(digest.as_str()));

    // The same digest is now stale: someone else wrote in between.
    let err = notes::write_body_if_unchanged(&paths, &key, "third", Some(&digest)).unwrap_err();
    assert_eq!(err.code, ErrorCode::NoteStale);
    assert!(notes::read(&paths, &key).unwrap().unwrap().body.contains("second"));
}
