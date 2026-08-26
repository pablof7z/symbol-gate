//! End-to-end lifecycle driven by real language indexers.
//!
//! Everything here runs the same code path for both languages: the only
//! language-specific input is the preset id and the *data* naming the
//! declarations each fixture happens to declare. If a branch on language ever
//! becomes necessary outside `presets::instantiate`, that is a design failure,
//! not a test detail.
//!
//! Every test skips with an `eprintln!` — never a failure — when its fixture or
//! its indexer is unavailable, so a machine without `rust-analyzer` or `npx`
//! still runs the rest of the suite.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::extractor::presets::{RUST_PRESET, TYPESCRIPT_PRESET};
use symbol_gate_core::onboarding::{init, InitOptions};
use symbol_gate_core::scan::ScanResult;
use symbol_gate_core::signing::{signer_for, SignerConfig, TrustedKeys};
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::workspace::{SignOptions, Workspace};

// ---------------------------------------------------------------------------
// Language descriptors
// ---------------------------------------------------------------------------

/// One language's fixture, preset, and the declarations it happens to declare.
///
/// Everything here is data. No test branches on `id`.
struct Lang {
    id: &'static str,
    preset: &'static str,
    fixture: &'static str,
    mutations: &'static str,
    /// Program that must resolve on PATH for the indexer to run.
    indexer: &'static str,
}

const RUST: Lang = Lang {
    id: "rust",
    preset: RUST_PRESET,
    fixture: "rust-basic",
    mutations: "rust-basic-mutations",
    indexer: "rust-analyzer",
};

const TYPESCRIPT: Lang = Lang {
    id: "typescript",
    preset: TYPESCRIPT_PRESET,
    fixture: "ts-basic",
    mutations: "ts-basic-mutations",
    indexer: "npx",
};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("fixtures")
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

/// A fixture copied into a temp dir, initialized, with its own keys.
struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    user: UserPaths,
    private_key: PathBuf,
    trusted: TrustedKeys,
    mutations: PathBuf,
}

/// Copy a fixture, generate keys, and `init` — or `None` to skip.
fn setup(lang: &Lang) -> Option<Repo> {
    let source = fixtures_dir().join(lang.fixture);
    if !source.is_dir() {
        eprintln!("skipping {}: fixture {} is absent", lang.id, source.display());
        return None;
    }
    if !on_path(lang.indexer) {
        eprintln!("skipping {}: `{}` is not on PATH", lang.id, lang.indexer);
        return None;
    }
    let mutations = fixtures_dir().join(lang.mutations);

    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("repo");
    copy_tree(&source, &root);
    let root = root.canonicalize().expect("canonical root");

    let (private_key, trusted) = keygen(dir.path())?;
    let user = UserPaths { root: dir.path().join("user") };

    let paths = RepoPaths::new(&root);
    let outcome = init(
        &paths,
        &InitOptions {
            roots: Vec::new(),
            presets: vec![lang.preset.to_string()],
            force: false,
        },
    )
    .expect("init succeeds");

    if outcome.extractors.is_empty() {
        for request in &outcome.needs_confirmation {
            eprintln!("skipping {}: {} — {}", lang.id, request.subject, request.reason);
        }
        return None;
    }

    Some(Repo { _dir: dir, root, user, private_key, trusted, mutations })
}

/// Every test opens with this.
macro_rules! repo_or_skip {
    ($lang:expr) => {
        match setup($lang) {
            Some(repo) => repo,
            None => return,
        }
    };
}

fn keygen(base: &Path) -> Option<(PathBuf, TrustedKeys)> {
    if !on_path("ssh-keygen") {
        eprintln!("skipping: ssh-keygen is not on PATH");
        return None;
    }
    let dir = base.join("keys");
    std::fs::create_dir_all(&dir).expect("key dir");
    let private = dir.join("approver");
    let status = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "e2e@symbol-gate"])
        .arg("-f")
        .arg(&private)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if !status.success() {
        eprintln!("skipping: ssh-keygen could not generate a key");
        return None;
    }
    let trusted = TrustedKeys::from_path(&private.with_extension("pub")).expect("trusted key");
    Some((private, trusted))
}

/// Recursive copy. `node_modules` is symlinked rather than copied: it is 22 MB
/// of dependency, excluded from scope by signed policy, and copying it per test
/// would dominate the runtime.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create dir");
    for entry in std::fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name();
        let src = entry.path();
        let dst = to.join(&name);
        if name == "node_modules" {
            std::os::unix::fs::symlink(&src, &dst).expect("symlink node_modules");
        } else if src.is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).expect("copy file");
        }
    }
}

impl Repo {
    fn workspace(&self) -> Workspace {
        Workspace::open_at(&self.root)
            .expect("workspace opens")
            .with_user(self.user.clone())
    }

    /// Overlay one mutation's files onto the working copy.
    fn apply(&self, mutation: &str) {
        let overlay = self.mutations.join(mutation).join("overlay");
        assert!(overlay.is_dir(), "no overlay for mutation `{mutation}` at {}", overlay.display());
        assert!(
            !self.mutations.join(mutation).join("remove.txt").exists(),
            "mutation `{mutation}` removes files; the harness does not implement that yet"
        );
        overlay_tree(&overlay, &self.root);
    }

    fn sign(&self, allow_baseline: bool) -> symbol_gate_core::Result<()> {
        let signer = signer_for(&SignerConfig::Ssh {
            key_path: self.private_key.clone(),
            use_agent: false,
        })
        .expect("signer builds");
        self.workspace()
            .sign(signer.as_ref(), &SignOptions { allow_baseline, signer_hint: None })
            .map(|_| ())
    }
}

fn overlay_tree(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).expect("read overlay dir") {
        let entry = entry.expect("dir entry");
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            std::fs::create_dir_all(&dst).expect("create overlay dir");
            overlay_tree(&src, &dst);
        } else {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).expect("create overlay parent");
            }
            std::fs::copy(&src, &dst).expect("copy overlay file");
        }
    }
}

/// Keys in the surface, as plain strings, for assertions and diagnostics.
fn keys(surface: &Surface) -> Vec<String> {
    surface.nodes.iter().map(|n| n.key.as_str().to_string()).collect()
}

fn node<'a>(surface: &'a Surface, key: &str) -> &'a symbol_gate_core::symbol::CanonicalNode {
    surface.get(&SymbolKey::new(key)).unwrap_or_else(|| {
        panic!(
            "no node `{key}` in the surface; it declares:\n{}",
            keys(surface).join("\n")
        )
    })
}

// ---------------------------------------------------------------------------
// PROBE: what the real indexers actually produce
// ---------------------------------------------------------------------------

fn probe(lang: &Lang, mutation: Option<&str>) {
    let repo = repo_or_skip!(lang);
    let started = std::time::Instant::now();
    let workspace = repo.workspace();
    eprintln!("=== {} roots={:?}", lang.id, workspace.policy().roots);
    let base = match workspace.scan() {
        Ok(r) => r,
        Err(e) => { eprintln!("=== {} SCAN FAILED {:?}: {}", lang.id, e.code, e.message); return; }
    };
    eprintln!("=== {} indexed in {:?}; {} files, {} nodes",
        lang.id, started.elapsed(), base.coverage.files.len(), base.surface.len());

    // Package-level and parentage facts.
    for n in &base.surface.nodes {
        if n.parent_key.is_none() {
            eprintln!("  ROOTLESS {} ({:?})", n.key.as_str(), n.kind);
        }
    }
    for n in &base.surface.nodes {
        if n.key.as_str().contains("alias:Plan") {
            eprintln!("  FULLSUM {} -> {:?}", n.key.as_str(), n.summary);
        }
    }
    let missing: Vec<&str> = base.surface.nodes.iter()
        .filter(|n| !n.has_required_summary())
        .map(|n| n.key.as_str()).collect();
    eprintln!("  MISSING-SUMMARY ({}): {:?}", missing.len(), missing);

    let Some(mutation) = mutation else { return };
    repo.apply(mutation);
    let after = workspace.scan().expect("rescan succeeds");
    let diff = symbol_gate_core::diff::SurfaceDiff::compute(&base.surface, &after.surface)
        .expect("diff");
    eprintln!("=== {} after `{}`: {:?} (added, removed, changed)", lang.id, mutation, diff.counts());
    for item in &diff.items {
        eprintln!("  {:?} {} fields={:?}", item.operation, item.symbol_key.as_str(), item.changed_fields);
    }
}

#[test]
#[ignore = "diagnostic probe"]
fn probe_rust_add() { probe(&RUST, Some("add-symbols")); }

#[test]
#[ignore = "diagnostic probe"]
fn probe_ts_add() { probe(&TYPESCRIPT, Some("add-symbols")); }

#[test]
fn placeholder_so_the_file_has_a_running_test() {
    assert_ne!(ErrorCode::SurfaceMismatch.exit_code(), 0);
}
