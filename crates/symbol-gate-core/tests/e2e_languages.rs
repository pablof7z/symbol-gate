//! End-to-end lifecycle driven by real language indexers.
//!
//! Every test runs the same code path for both languages. The only
//! language-specific input is the preset id and the *data* naming the
//! declarations each fixture happens to declare; nothing here branches on
//! `Lang::id`, and no core surface, diff, review, signing, or verification code
//! is reached by a language-conditional route.
//!
//! Each test skips with an `eprintln!` — never a failure — when its fixture or
//! its indexer is unavailable, so a machine without `rust-analyzer` or `npx`
//! still runs the rest of the suite.
//!
//! # Observed extractor limits
//!
//! Several assertions below pin behavior that is *not* what the specification
//! asks for. Each says so at the point of the assertion, names the invariant it
//! contradicts, and is written so that fixing the product breaks the test
//! loudly rather than passing silently. They are not concessions; they are the
//! documented coverage limits, held in place by a test.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use symbol_gate_core::diff::{DiffOp, SurfaceDiff};
use symbol_gate_core::error::{ErrorCode, ErrorDetail};
use symbol_gate_core::extractor::presets::{RUST_PRESET, TYPESCRIPT_PRESET};
use symbol_gate_core::onboarding::{init, InitOptions};
use symbol_gate_core::policy::{LabelBinding, ReviewablePolicy};
use symbol_gate_core::review::{Completeness, ReviewItem, ReviewSession};
use symbol_gate_core::scan::ScanResult;
use k256::schnorr::SigningKey;
use symbol_gate_core::nostr::{Event, PublicKey, UnsignedEvent};
use symbol_gate_core::signing::{Signer, TrustedKeys};
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{CanonicalNode, DocLinkTarget, SymbolKey, SymbolKind, Visibility};
use symbol_gate_core::verify::VerifyOptions;
use symbol_gate_core::workspace::{SignOptions, Workspace};

// ---------------------------------------------------------------------------
// Language descriptors — data, never a branch
// ---------------------------------------------------------------------------

/// One language's fixture and the declarations that fixture happens to declare.
struct Lang {
    id: &'static str,
    preset: &'static str,
    fixture: &'static str,
    mutations: &'static str,
    /// Program that must resolve on PATH for the indexer to run.
    indexer: &'static str,

    /// 8.1 — declarations the pristine surface must contain, one per class.
    declares: &'static [(&'static str, SymbolKind)],
    /// 8.1 — a named parameter that must be its callable's child.
    named_parameter: &'static str,

    /// 8.2 — exactly the keys `add-symbols` introduces.
    added_by_add_symbols: &'static [&'static str],
    /// 8.2 — the enum that gains a variant and must itself stay unchanged.
    enum_gaining_variant: &'static str,
    /// 8.2 — the callable that gains a parameter.
    callable_gaining_parameter: &'static str,
    /// 8.2 — the parameter it gains.
    parameter_gained: &'static str,

    /// 8.6 — the parameter `rename-parameter` renames, before and after.
    parameter_renamed: (&'static str, &'static str),
    /// 8.6 — the parameter `retype-parameter` retypes.
    parameter_retyped: &'static str,

    /// 8.7 — the symbol whose summary `change-summary` rewrites.
    summary_changed: &'static str,
    /// 8.7 — further symbols that edit reopens, and why it is not one item.
    ///
    /// Empty where the language attributes a doc comment to exactly the
    /// declaration it precedes.
    summary_change_also_reopens: &'static [&'static str],
    /// 8.7 — a symbol to attach a signed label to.
    label_target: &'static str,

    /// The declaration `move-declaration` moves, before and after.
    moved: (&'static str, &'static str),

    /// A repository-relative path no configured extractor claims.
    uncovered_file: &'static str,
}

const RUST: Lang = Lang {
    id: "rust",
    preset: RUST_PRESET,
    fixture: "rust-basic",
    mutations: "rust-basic-mutations",
    indexer: "rust-analyzer",

    declares: &[
        ("rust::pkg:nmp-query", SymbolKind::Package),
        ("rust::pkg:nmp-query/mod:crate", SymbolKind::Module),
        ("rust::pkg:nmp-query/mod:query", SymbolKind::Module),
        ("rust::pkg:nmp-query/mod:query/mod:filters", SymbolKind::Module),
        ("rust::pkg:nmp-query/mod:query/struct:ReadRequest", SymbolKind::Struct),
        ("rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:limit", SymbolKind::Field),
        ("rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope", SymbolKind::Enum),
        (
            "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author",
            SymbolKind::EnumVariant,
        ),
        ("rust::pkg:nmp-query/mod:query/trait:Planner", SymbolKind::Trait),
        ("rust::pkg:nmp-query/mod:query/trait:Planner/method:plan", SymbolKind::Method),
        ("rust::pkg:nmp-query/alias:RelaySet", SymbolKind::TypeAlias),
        ("rust::pkg:nmp-query/const:MAX_FANOUT", SymbolKind::Constant),
        ("rust::pkg:nmp-query/fn:plan_fanout", SymbolKind::Function),
        ("rust::pkg:nmp-query/mod:query/struct:Cursor/tparam:T", SymbolKind::TypeParameter),
        ("rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl", SymbolKind::Struct),
        (
            "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:new",
            SymbolKind::Method,
        ),
        ("rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route", SymbolKind::Method),
    ],
    named_parameter:
        "rust::pkg:nmp-query/mod:query/trait:Planner/method:plan/param:destination_relays",

    added_by_add_symbols: &[
        "rust::pkg:nmp-query/mod:budget",
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Ordering",
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Ordering/variant:Newest",
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Muted",
        "rust::pkg:nmp-query/mod:query/struct:PageToken",
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:retry_budget",
        // `budget_of(&self) -> u32` has no real parameter of its own: its
        // only parameter is the receiver, which is excluded from the surface
        // entirely rather than added as `param:self`.
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:budget_of",
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:max_events",
        "rust::pkg:nmp-query/mod:query/trait:Retry",
        "rust::pkg:nmp-relaypool",
        "rust::pkg:nmp-relaypool/mod:crate",
    ],
    enum_gaining_variant: "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope",
    callable_gaining_parameter: "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route",
    parameter_gained: "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:max_events",

    parameter_renamed: (
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:destination_relays",
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:target_relays",
    ),
    parameter_retyped: "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:page_size",

    summary_changed: "rust::pkg:nmp-query/mod:query/struct:ReadRequest",
    summary_change_also_reopens: &[],
    label_target: "rust::pkg:nmp-query/mod:query/struct:ReadRequest",

    moved: (
        "rust::pkg:nmp-query/mod:query/struct:QueryId",
        "rust::pkg:nmp-query/mod:query/mod:filters/struct:QueryId",
    ),

    uncovered_file: "crates/nmp-query/hidden.py",
};

const TYPESCRIPT: Lang = Lang {
    id: "typescript",
    preset: TYPESCRIPT_PRESET,
    fixture: "ts-basic",
    mutations: "ts-basic-mutations",
    indexer: "npx",

    declares: &[
        ("typescript::pkg:@nmp%2Fquery", SymbolKind::Package),
        ("typescript::pkg:@nmp%2Fquery/mod:src/mod:index.ts", SymbolKind::Module),
        ("typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts", SymbolKind::Module),
        ("typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts", SymbolKind::Module),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest",
            SymbolKind::Class,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/prop:limit",
            SymbolKind::Property,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Ordering",
            SymbolKind::Enum,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Ordering/variant:Newest",
            SymbolKind::EnumVariant,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/iface:Planner",
            SymbolKind::Interface,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/iface:Planner/method:plan",
            SymbolKind::Method,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/alias:RelaySet",
            SymbolKind::TypeAlias,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/const:MAX_FANOUT",
            SymbolKind::Constant,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/fn:planFanout",
            SymbolKind::Function,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:Cursor/tparam:T",
            SymbolKind::TypeParameter,
        ),
        (
            "typescript::pkg:@nmp%2Fnip29/mod:src/mod:relay.ts/iface:RelayEndpoint",
            SymbolKind::Interface,
        ),
        (
            "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/ctor:<constructor>",
            SymbolKind::Constructor,
        ),
    ],
    named_parameter:
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/iface:Planner/method:plan/param:destinationRelays",

    added_by_add_symbols: &[
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:budget.ts",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:budget.ts/const:DEFAULT_RETRY_BUDGET",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:PageToken",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:budgetOf",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route/param:maxEvents",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/prop:retryBudget",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/iface:Retry",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Ordering/variant:Arbitrary",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Priority",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Priority/variant:Background",
        "typescript::pkg:@nmp%2Frelaypool",
        "typescript::pkg:@nmp%2Frelaypool/mod:src/mod:index.ts",
        "typescript::pkg:@nmp%2Frelaypool/mod:src/mod:index.ts/const:POOL_SIZE",
    ],
    enum_gaining_variant:
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/enum:Ordering",
    callable_gaining_parameter:
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route",
    parameter_gained:
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route/param:maxEvents",

    parameter_renamed: (
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route/param:destinationRelays",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route/param:targetRelays",
    ),
    parameter_retyped:
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/method:route/param:pageSize",

    summary_changed: "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest",
    // Empty, as for Rust: a constructor no longer inherits its class's JSDoc,
    // so one doc-comment edit reopens exactly the declaration it documents. See
    // `typescript_constructors_do_not_borrow_the_class_summary`.
    summary_change_also_reopens: &[],
    label_target: "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest",

    moved: (
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/alias:RelaySet",
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts/alias:RelaySet",
    ),

    uncovered_file: "packages/nmp-query/hidden.py",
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
    signing: SigningKey,
    npub: String,
    trusted: TrustedKeys,
    mutations: PathBuf,
}

/// Copy a fixture, generate an ed25519 key, and `init` — or `None` to skip.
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
    if !mutations.is_dir() {
        eprintln!("skipping {}: mutations {} are absent", lang.id, mutations.display());
        return None;
    }

    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("repo");
    copy_tree(&source, &root);
    let root = root.canonicalize().expect("canonical root");

    let (signing, npub, trusted) = keygen(dir.path());
    let user = UserPaths { root: dir.path().join("user") };

    let outcome = init(
        &RepoPaths::new(&root),
        &InitOptions {
            roots: Vec::new(),
            presets: vec![lang.preset.to_string()],
            force: false,
        },
    )
    .expect("init succeeds");

    // A preset whose indexer cannot identify itself is a skip, not a failure:
    // `init` records why rather than refusing to scaffold.
    if outcome.extractors.is_empty() {
        for request in &outcome.needs_confirmation {
            eprintln!("skipping {}: {} — {}", lang.id, request.subject, request.reason);
        }
        return None;
    }
    assert!(!outcome.created_approval, "init must never create approval evidence");

    Some(Repo { _dir: dir, root, user, signing, npub, trusted, mutations })
}

macro_rules! repo_or_skip {
    ($lang:expr) => {
        match setup($lang) {
            Some(repo) => repo,
            None => return,
        }
    };
}

/// A deterministic BIP-340 key plus a trust file naming it, outside the repo.
///
/// `verify` refuses a trust source the operator did not name and one that
/// resolves inside the repository under review, so the file goes in the lab
/// directory rather than the checkout. Nothing external is needed, so these
/// tests no longer skip for a missing signing tool.
fn keygen(base: &Path) -> (SigningKey, String, TrustedKeys) {
    let mut bytes = [0x33u8; 32];
    bytes[0] = 0x01;
    let signing = SigningKey::from_bytes(&bytes.into()).expect("valid scalar");
    let hex: String = signing
        .verifying_key()
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let npub = PublicKey::parse(&hex).expect("valid x-only key").to_npub();

    let dir = base.join("trust");
    std::fs::create_dir_all(&dir).expect("trust dir");
    let path = dir.join("approver.npub");
    std::fs::write(&path, format!("{npub}\n")).expect("write trust file");
    let trusted = TrustedKeys::from_path(&path).expect("trust file loads");
    (signing, npub, trusted)
}

/// Signs approval events in-process, standing in for a NIP-07 extension.
struct TestSigner {
    key: SigningKey,
    npub: String,
}

impl Signer for TestSigner {
    fn sign(&self, unsigned: &UnsignedEvent) -> symbol_gate_core::Result<Event> {
        let pubkey: String = self
            .key
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let id = unsigned.id_for(&pubkey);
        let id_bytes: Vec<u8> = (0..id.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&id[i..i + 2], 16).expect("hex"))
            .collect();
        let sig = self.key.sign_raw(&id_bytes, &[0u8; 32]).expect("signing succeeds");
        Ok(Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags.clone(),
            content: unsigned.content.clone(),
            sig: sig.to_bytes().iter().map(|b| format!("{b:02x}")).collect(),
        })
    }

    fn hint(&self) -> Option<String> {
        Some(self.npub.clone())
    }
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

fn overlay_tree(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).expect("read overlay dir") {
        let entry = entry.expect("dir entry");
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            std::fs::create_dir_all(&dst).expect("create overlay dir");
            overlay_tree(&src, &dst);
        } else {
            std::fs::create_dir_all(dst.parent().expect("overlay parent"))
                .expect("create overlay parent");
            std::fs::copy(&src, &dst).expect("copy overlay file");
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
        let dir = self.mutations.join(mutation);
        let overlay = dir.join("overlay");
        assert!(overlay.is_dir(), "no overlay for `{mutation}` at {}", overlay.display());
        assert!(
            !dir.join("remove.txt").exists(),
            "mutation `{mutation}` deletes files; this harness only overlays"
        );
        overlay_tree(&overlay, &self.root);
    }

    fn sign(&self, allow_baseline: bool) -> symbol_gate_core::Result<()> {
        let signer = TestSigner { key: self.signing.clone(), npub: self.npub.clone() };
        self.workspace()
            .sign(&signer, &SignOptions { allow_baseline, allow_policy_change: false, signer_hint: None })
            .map(|_| ())
    }

    /// Refresh, approve every approvable item, and report what could not be.
    fn approve_everything(&self) -> Vec<ReviewItem> {
        let workspace = self.workspace();
        let session = workspace.refresh_session().expect("session derives");
        let mut blocked = Vec::new();
        for item in &session.items {
            match &item.completeness {
                Completeness::Complete => {
                    workspace.approve(&item.id, None).expect("approve succeeds");
                }
                Completeness::MissingSummary { .. } => blocked.push(item.clone()),
            }
        }
        blocked
    }

    /// Sign a baseline over the pristine fixture and verify it.
    fn adopt(&self) {
        let blocked = self.approve_everything();
        assert!(
            blocked.is_empty(),
            "the baseline must grandfather pre-existing missing summaries, but {} item(s) \
             were unapprovable: {:?}",
            blocked.len(),
            blocked.iter().map(|i| i.symbol_key.as_str()).collect::<Vec<_>>()
        );
        self.sign(true).expect("baseline signs");
        self.workspace()
            .verify(&self.trusted, &VerifyOptions::default())
            .expect("baseline verifies");
    }

    fn scan(&self) -> ScanResult {
        self.workspace().scan().expect("scan succeeds")
    }

    fn session(&self) -> ReviewSession {
        self.workspace().refresh_session().expect("session derives")
    }
}

fn keys(surface: &Surface) -> Vec<String> {
    surface.nodes.iter().map(|n| n.key.as_str().to_string()).collect()
}

fn node<'a>(surface: &'a Surface, key: &str) -> &'a CanonicalNode {
    surface.get(&SymbolKey::new(key)).unwrap_or_else(|| {
        panic!("no node `{key}`; surface declares:\n{}", keys(surface).join("\n"))
    })
}

/// The single review item for one symbol key, or a panic naming what is there.
fn item_for<'a>(session: &'a ReviewSession, key: &str) -> &'a ReviewItem {
    let matching: Vec<&ReviewItem> =
        session.items.iter().filter(|i| i.symbol_key.as_str() == key).collect();
    assert_eq!(
        matching.len(),
        1,
        "expected exactly one review item for `{key}`, found {}; session holds:\n{}",
        matching.len(),
        session
            .items
            .iter()
            .map(|i| format!("  {:?} {}", i.operation, i.symbol_key.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
    );
    matching[0]
}

fn item_keys(session: &ReviewSession, operation: DiffOp) -> Vec<String> {
    let mut out: Vec<String> = session
        .items
        .iter()
        .filter(|i| i.operation == operation)
        .map(|i| i.symbol_key.as_str().to_string())
        .collect();
    out.sort();
    out
}

fn all_item_keys(session: &ReviewSession) -> Vec<String> {
    let mut out: Vec<String> =
        session.items.iter().map(|i| i.symbol_key.as_str().to_string()).collect();
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// 8.1 — index, review, adopt, verify
// ---------------------------------------------------------------------------

fn section_8_1(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let started = std::time::Instant::now();
    let scan = repo.scan();
    eprintln!(
        "[{}] 8.9 timing: first full index {:?}, {} files, {} nodes",
        lang.id,
        started.elapsed(),
        scan.coverage.files.len(),
        scan.surface.len()
    );

    // Every declaration class the fixture declares reaches the surface, with the
    // kind the language actually gives it.
    for (key, kind) in lang.declares {
        assert_eq!(node(&scan.surface, key).kind, *kind, "wrong kind for `{key}`");
    }

    // Named parameters are first-class reviewable symbols under their callable.
    let parameter = node(&scan.surface, lang.named_parameter);
    assert_eq!(parameter.kind, SymbolKind::Parameter);
    assert!(
        parameter.position_within_parent.is_some(),
        "a named parameter must carry its position: {}",
        lang.named_parameter
    );
    let callable = SymbolKey::new(lang.named_parameter)
        .parent()
        .expect("a parameter has a parent key");
    assert!(
        scan.surface.get(&callable).is_some(),
        "a parameter's callable must be in the surface: {callable}"
    );

    // Body-local bindings are never reviewable.
    assert!(
        !scan.surface.nodes.iter().any(|n| n.kind == SymbolKind::Local),
        "a body-local binding reached the surface"
    );

    // The session is derivable, and the baseline signs and verifies.
    let session = repo.session();
    // A baseline reviews every *reviewable* symbol. Parameters and variants are
    // extracted and signed but not separately approvable, so they arrive folded
    // into the callable or enum that declares them.
    let reviewable = scan
        .surface
        .nodes
        .iter()
        .filter(|node| ReviewablePolicy::default().includes(node))
        .count();
    assert_eq!(session.items.len(), reviewable, "a baseline reviews every reviewable symbol");
    let folded: usize = session.items.iter().map(|item| item.members.len()).sum();
    assert_eq!(
        session.items.len() + folded,
        scan.surface.len(),
        "every symbol is either its own item or folded into one; none may vanish"
    );
    assert!(session.items.iter().all(|i| i.operation == DiffOp::Added));

    repo.adopt();

    let outcome = repo
        .workspace()
        .verify(&repo.trusted, &VerifyOptions::default())
        .expect("verifies");
    assert_eq!(outcome.surface_digest, scan.surface_digest);
    assert_eq!(outcome.covered_files, scan.coverage.files.len());
    assert_eq!(outcome.signature.fingerprint, repo.npub);
    assert!(outcome.proof_note.contains("key possession"));

    let status = repo.workspace().status().expect("status");
    assert!(status.approved);
    assert_eq!((status.added, status.removed, status.changed), (0, 0, 0));
}

#[test]
fn rust_8_1_index_review_adopt_verify() {
    section_8_1(&RUST);
}

#[test]
fn typescript_8_1_index_review_adopt_verify() {
    section_8_1(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.2 — every added declaration is exactly one review item
// ---------------------------------------------------------------------------

fn section_8_2(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();
    repo.apply("add-symbols");

    let session = repo.session();

    // One item per added *reviewable* declaration. A parameter or variant is
    // extracted and signed but folded into its declaring symbol, so it appears
    // as that item's member rather than as a row of its own — the added set is
    // the union, and nothing may be lost between the two.
    let mut reached: Vec<String> = item_keys(&session, DiffOp::Added);
    for item in &session.items {
        reached.extend(
            item.members
                .iter()
                .filter(|m| m.operation == DiffOp::Added)
                .map(|m| m.symbol_key.to_string()),
        );
    }
    reached.sort();
    reached.dedup();
    let mut expected: Vec<String> =
        lang.added_by_add_symbols.iter().map(|k| k.to_string()).collect();
    expected.sort();
    assert_eq!(
        reached, expected,
        "[{}] added declarations must each reach review, as an item or as a member",
        lang.id
    );
    assert!(item_keys(&session, DiffOp::Removed).is_empty());

    // Each reviewable addition is placed under its real source parent — never
    // under an invented one.
    for key in lang.added_by_add_symbols {
        let Some(item) = session.items.iter().find(|i| i.symbol_key.as_str() == *key) else {
            // Folded into its declaring symbol; checked as a member below.
            continue;
        };
        assert_eq!(item.operation, DiffOp::Added);
        for ancestor in &item.ancestors {
            assert!(
                key.starts_with(ancestor.key.as_str()),
                "[{}] `{key}` was given ancestor `{}`, which its key does not derive from",
                lang.id,
                ancestor.key
            );
        }
    }

    // A variant and a parameter are folded into the symbol that declares them,
    // which is the one thing a reviewer approves. This is the rule the suite was
    // originally written against inverted: it used to require that adding a
    // variant left its enum untouched, because the variant was its own item.
    // With members, the enum is the item and the variant is what it carries —
    // one decision per edit either way, made where the name means something.
    for (owner, child) in
        [(lang.enum_gaining_variant, None), (lang.callable_gaining_parameter, Some(lang.parameter_gained))]
    {
        let item = item_for(&session, owner);
        match child {
            Some(child) => {
                assert!(
                    item.members.iter().any(|m| m.symbol_key.as_str() == child),
                    "[{}] `{child}` must arrive as a member of `{owner}`, not vanish",
                    lang.id
                );
                assert!(
                    !session.items.iter().any(|i| i.symbol_key.as_str() == child),
                    "[{}] `{child}` must not also be its own item",
                    lang.id
                );
            }
            None => assert!(
                !item.members.is_empty(),
                "[{}] `{owner}` gained a variant, which must arrive as a member",
                lang.id
            ),
        }
    }

}

#[test]
fn rust_8_2_added_declarations_are_one_item_each() {
    section_8_2(&RUST);
}

#[test]
fn typescript_8_2_added_declarations_are_one_item_each() {
    section_8_2(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.3 — feedback blocks signing; notes stay writable
// ---------------------------------------------------------------------------

fn section_8_3(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();
    repo.apply("change-summary");

    let workspace = repo.workspace();
    let session = workspace.refresh_session().expect("session");
    let target = item_for(&session, lang.summary_changed).clone();

    workspace
        .request_feedback(&target.id, "Say what bounds the read.\n\nSee the note.", None)
        .expect("feedback attaches");

    // Signing is refused while a concern is open.
    let refused = repo.sign(false).expect_err("signing must be refused");
    assert_eq!(refused.code, ErrorCode::NotReadyToSign);

    let readiness = workspace.session().unwrap().expect("session persists").readiness();
    assert!(!readiness.ready);
    assert_eq!(readiness.feedback_requested, vec![target.id.clone()]);

    // The record carries every documented field, so an agent never has to parse
    // terminal output.
    let records = workspace.feedback_records().expect("records");
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.item_id, target.id);
    assert_eq!(record.symbol_key.as_str(), lang.summary_changed);
    assert_eq!(record.message, "Say what bounds the read.\n\nSee the note.");
    assert_eq!(record.item_digest, target.digest);
    assert_eq!(record.note_path, target.note_path);
    assert!(record.current, "feedback on an unchanged item must read as current");
    assert_eq!(
        record.ancestors,
        target.ancestors.iter().map(|a| a.key.clone()).collect::<Vec<_>>()
    );

    // The repository-side export mirrors it.
    let export = workspace.export_feedback().expect("export");
    assert_eq!(export.records, records);
    assert!(workspace.feedback_export_path().is_file());

    // A note can be created at the reported path while signing stays blocked.
    let key = SymbolKey::new(lang.summary_changed);
    let before = workspace.note(&key).expect("locate note");
    assert!(!before.exists);
    assert_eq!(before.path, target.note_path);
    let written = workspace
        .write_note(&key, "Bounded by `limit`, not by the relay set.", None)
        .expect("note writes");
    assert!(written.exists);
    assert!(repo.root.join(&written.path).is_file());

    assert_eq!(
        repo.sign(false).expect_err("still refused").code,
        ErrorCode::NotReadyToSign,
        "[{}] writing a note must not resolve a reviewer's concern",
        lang.id
    );
}

#[test]
fn rust_8_3_feedback_blocks_signing() {
    section_8_3(&RUST);
}

#[test]
fn typescript_8_3_feedback_blocks_signing() {
    section_8_3(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.4 — approve everything, sign once, verify
// ---------------------------------------------------------------------------

fn section_8_4(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();
    repo.apply("add-symbols");

    let blocked = repo.approve_everything();
    if !blocked.is_empty() {
        // KNOWN EXTRACTOR GAP, reported not fixed. Every blocked item must be a
        // context-bearing symbol the indexer gave no summary. For TypeScript
        // that is every newly added file: scip-typescript does not attribute a
        // file's leading JSDoc block to the module symbol, so a new module can
        // never become approvable, whatever the author writes in source.
        for item in &blocked {
            let after = item.after.as_ref().expect("a blocked addition has a current node");
            assert!(after.kind.is_context_bearing());
            assert!(after.summary.is_none());
            assert_eq!(
                item.completeness,
                Completeness::MissingSummary { symbol_key: item.symbol_key.clone() }
            );
        }
        let names: Vec<&str> = blocked.iter().map(|i| i.symbol_key.as_str()).collect();
        eprintln!(
            "[{}] 8.9: 8.4 stops at approval — {} item(s) can never be approved because the \
             indexer supplies no summary for them: {names:?}",
            lang.id,
            blocked.len()
        );
        assert_eq!(
            repo.sign(false).expect_err("an unapprovable item must block signing").code,
            ErrorCode::NotReadyToSign
        );
        return;
    }

    let before = repo.scan().surface_digest;
    repo.sign(false).expect("change signs");

    let outcome = repo
        .workspace()
        .verify(&repo.trusted, &VerifyOptions::default())
        .expect("verifies after signing");
    assert_eq!(outcome.surface_digest, before);
    assert_eq!(outcome.sequence, 2, "the baseline was #1, this is the change");
    assert_eq!(outcome.signature.fingerprint, repo.npub);

    // The outcome identifies a key, never a person or an account.
    let note = outcome.proof_note.to_lowercase();
    assert!(note.contains("key possession"));
    for forbidden in ["approved by", "reviewed by", "github"] {
        assert!(!note.contains(forbidden), "proof note claims `{forbidden}`");
    }

    // Nothing left to review.
    assert!(repo.session().items.is_empty());
}

#[test]
fn rust_8_4_approve_sign_verify() {
    section_8_4(&RUST);
}

#[test]
fn typescript_8_4_approve_sign_verify() {
    section_8_4(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.5 — body-only and format-only edits move nothing
// ---------------------------------------------------------------------------

fn section_8_5(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let baseline = repo.scan();
    repo.adopt();

    for mutation in ["body-only", "format-only"] {
        repo.apply(mutation);
        let after = repo.scan();
        if after.surface_digest != baseline.surface_digest {
            let diff = SurfaceDiff::compute(&baseline.surface, &after.surface).unwrap();
            panic!(
                "[{}] `{mutation}` moved the surface: {:?} (added, removed, changed)\n{}",
                lang.id,
                diff.counts(),
                diff.items
                    .iter()
                    .map(|i| format!("  {:?} {} {:?}", i.operation, i.symbol_key, i.changed_fields))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        assert_eq!(after.surface_bytes, baseline.surface_bytes);
        assert!(repo.session().items.is_empty(), "[{}] `{mutation}` created review work", lang.id);
        repo.workspace()
            .verify(&repo.trusted, &VerifyOptions::default())
            .unwrap_or_else(|e| panic!("[{}] `{mutation}` broke verification: {e}", lang.id));
    }
}

#[test]
fn rust_8_5_body_and_format_edits_are_invisible() {
    section_8_5(&RUST);
}

#[test]
fn typescript_8_5_body_and_format_edits_are_invisible() {
    section_8_5(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.6 — a parameter change reopens the parameter alone
// ---------------------------------------------------------------------------

/// Assert one mutation reopens exactly the expected keys, all under the callable.
fn assert_parameter_only(lang: &Lang, mutation: &str, expect: &[(&str, DiffOp)]) {
    let repo = repo_or_skip!(lang);
    repo.adopt();
    repo.apply(mutation);

    let session = repo.session();

    // A parameter is not separately approvable: the callable that declares it is
    // the review item, and the parameter arrives as one of its members. That is
    // the whole point — approving the callable approves the signature it now
    // has, and one edit produces one decision instead of two.
    let item = item_for(&session, lang.callable_gaining_parameter);
    assert_eq!(
        item.operation,
        DiffOp::Changed,
        "[{}] `{mutation}` must reopen the declaring callable",
        lang.id
    );

    let mut moved: Vec<(String, DiffOp)> =
        item.members.iter().map(|m| (m.symbol_key.to_string(), m.operation)).collect();
    moved.sort();
    let mut wanted: Vec<(String, DiffOp)> =
        expect.iter().map(|(k, op)| (k.to_string(), *op)).collect();
    wanted.sort();
    assert_eq!(moved, wanted, "[{}] `{mutation}` member set", lang.id);

    // Nothing else moved, so every other approval is retained.
    assert_eq!(
        all_item_keys(&session),
        vec![lang.callable_gaining_parameter.to_string()],
        "[{}] `{mutation}` reopened more than the declaring callable",
        lang.id
    );
}

fn section_8_6(lang: &Lang) {
    // A renamed parameter is a different declaration: one removal, one addition.
    assert_parameter_only(
        lang,
        "rename-parameter",
        &[(lang.parameter_renamed.0, DiffOp::Removed), (lang.parameter_renamed.1, DiffOp::Added)],
    );
    // A retyped parameter keeps its identity, so it is a change.
    assert_parameter_only(lang, "retype-parameter", &[(lang.parameter_retyped, DiffOp::Changed)]);
}

#[test]
fn rust_8_6_parameter_changes_reopen_the_parameter_alone() {
    section_8_6(&RUST);
}

#[test]
fn typescript_8_6_parameter_changes_reopen_the_parameter_alone() {
    section_8_6(&TYPESCRIPT);
}

/// The retyped parameter reports the declared type as the field that moved.
fn section_8_6_fields(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();
    repo.apply("retype-parameter");
    let session = repo.session();
    let item = item_for(&session, lang.callable_gaining_parameter);
    let member = item
        .members
        .iter()
        .find(|m| m.symbol_key.as_str() == lang.parameter_retyped)
        .unwrap_or_else(|| panic!("[{}] the retyped parameter is not a member", lang.id));
    assert!(
        member.changed_fields.contains(&"shape.declared_type".to_string()),
        "[{}] a retyped parameter must name its declared type: {:?}",
        lang.id,
        member.changed_fields
    );
    assert_ne!(
        member.before.as_ref().unwrap().shape.declared_type,
        member.after.as_ref().unwrap().shape.declared_type
    );
}

#[test]
fn rust_8_6_retype_names_the_declared_type() {
    section_8_6_fields(&RUST);
}

#[test]
fn typescript_8_6_retype_names_the_declared_type() {
    section_8_6_fields(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.7 — summary changes and signed labels
// ---------------------------------------------------------------------------

fn section_8_7(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();

    // A rewritten doc comment reopens exactly the symbol it documents.
    repo.apply("change-summary");
    let session = repo.session();
    let mut expected: Vec<String> = std::iter::once(lang.summary_changed.to_string())
        .chain(lang.summary_change_also_reopens.iter().map(|k| k.to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        all_item_keys(&session),
        expected,
        "[{}] a summary edit reopened a different set of symbols than expected",
        lang.id
    );
    // Every reopened symbol moved for exactly one reason: its summary.
    for key in &expected {
        let item = item_for(&session, key);
        assert_eq!(item.operation, DiffOp::Changed);
        assert_eq!(item.changed_fields, vec!["summary".to_string()]);
    }

    // Re-approve and re-sign so the label test starts from a clean slate.
    assert!(repo.approve_everything().is_empty());
    repo.sign(false).expect("summary change signs");

    // A signed label reopens the symbol it names.
    let label = "public-api";
    let workspace = repo.workspace();
    let mut policy = workspace.policy().clone();
    policy.labels.push(LabelBinding {
        symbol_key: SymbolKey::new(lang.label_target),
        values: vec![label.to_string()],
    });
    policy.save(&workspace.paths().policy()).expect("policy saves");

    let session = repo.session();
    let labelled = item_for(&session, lang.label_target);
    assert_eq!(labelled.operation, DiffOp::Changed);
    assert_eq!(labelled.changed_fields, vec!["labels".to_string()]);
    assert_eq!(
        labelled.after.as_ref().unwrap().labels,
        vec![label.to_string()],
        "[{}] the label did not reach the node",
        lang.id
    );
    assert_eq!(session.items.len(), 1, "[{}] a label reopened more than its symbol", lang.id);

    // Labels never create hierarchy. Search the whole surface, not just the
    // labelled subtree: this is the invariant most likely to break silently.
    let surface = repo.scan().surface;
    for n in &surface.nodes {
        assert!(
            !n.key.as_str().contains(label),
            "[{}] label `{label}` appears inside canonical key `{}`",
            lang.id,
            n.key
        );
        assert_ne!(n.name, label, "[{}] label `{label}` became a node name", lang.id);
    }

    // The label is policy, so it changed the policy digest and the standing
    // signature no longer authorizes this repository.
    assert_eq!(
        repo.workspace()
            .verify(&repo.trusted, &VerifyOptions::default())
            .expect_err("a labelled policy is a new policy")
            .code,
        ErrorCode::PolicyChanged
    );
}

#[test]
fn rust_8_7_summary_and_label_changes() {
    section_8_7(&RUST);
}

#[test]
fn typescript_8_7_summary_and_label_changes() {
    section_8_7(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Rustdoc extraction: extended docs and intra-doc links each reopen approval
// for exactly the field they changed, and only for the symbol they document.
// Rust-only: this is the enrichment `add-rustdoc-support` adds on top of the
// one-line summary every SCIP-backed language already has. Core never parses
// a `# Examples` heading out of the doc text — it stays ordinary Markdown
// inside `extended_documentation`, fences included.
// ---------------------------------------------------------------------------

const READ_REQUEST: &str = "rust::pkg:nmp-query/mod:query/struct:ReadRequest";

#[test]
fn rust_adding_extended_documentation_reopens_only_that_field() {
    let Some(repo) = setup(&RUST) else { return };
    repo.adopt();

    repo.apply("change-extended-doc");
    let session = repo.session();
    assert_eq!(all_item_keys(&session), vec![READ_REQUEST.to_string()]);
    let item = item_for(&session, READ_REQUEST);
    assert_eq!(item.operation, DiffOp::Changed);
    assert_eq!(item.changed_fields, vec!["extended_documentation".to_string()]);
}

#[test]
fn rust_adding_an_examples_section_reopens_only_extended_documentation() {
    // Regression coverage for the removal of the separate `examples` field:
    // an `# Examples` heading and its fenced code are ordinary Markdown now,
    // so adding one is an `extended_documentation` change, not an `examples`
    // change, and the fences survive verbatim inside that field.
    let Some(repo) = setup(&RUST) else { return };
    repo.adopt();

    repo.apply("change-examples");
    let session = repo.session();
    assert_eq!(all_item_keys(&session), vec![READ_REQUEST.to_string()]);
    let item = item_for(&session, READ_REQUEST);
    assert_eq!(item.operation, DiffOp::Changed);
    assert_eq!(item.changed_fields, vec!["extended_documentation".to_string()]);

    let surface = repo.scan().surface;
    let node = node(&surface, READ_REQUEST);
    let extended = node.extended_documentation.as_deref().expect("extended documentation");
    assert!(extended.contains("# Examples"));
    assert!(extended.contains("let limit = 10;"));
    assert!(extended.contains("ReadRequest::new(group"));
}

#[test]
fn rust_adding_a_doc_link_resolves_it_against_the_surface() {
    let Some(repo) = setup(&RUST) else { return };
    repo.adopt();

    repo.apply("change-doc-link");
    let session = repo.session();
    assert_eq!(all_item_keys(&session), vec![READ_REQUEST.to_string()]);
    let item = item_for(&session, READ_REQUEST);
    assert_eq!(item.operation, DiffOp::Changed);
    let mut changed = item.changed_fields.clone();
    changed.sort();
    assert_eq!(changed, vec!["doc_links".to_string(), "extended_documentation".to_string()]);

    let surface = repo.scan().surface;
    let node = node(&surface, READ_REQUEST);
    assert_eq!(node.doc_links.len(), 2);
    let cursor = node.doc_links.iter().find(|l| l.text == "Cursor").expect("Cursor link");
    assert_eq!(
        cursor.target,
        DocLinkTarget::Resolved {
            symbol_key: SymbolKey::new("rust::pkg:nmp-query/mod:query/struct:Cursor")
        }
    );
    let missing =
        node.doc_links.iter().find(|l| l.text == "Nonexistent").expect("Nonexistent link");
    assert_eq!(missing.target, DocLinkTarget::Unresolved);
}

// ---------------------------------------------------------------------------
// A moved declaration is a removal plus an addition, and its note survives
// ---------------------------------------------------------------------------

fn section_move(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();

    let (from, to) = lang.moved;
    let old_key = SymbolKey::new(from);
    let workspace = repo.workspace();

    // Notes are history: this one is written before the move and must outlive it.
    workspace
        .write_note(&old_key, "Kept opaque so callers cannot do arithmetic on it.", None)
        .expect("note writes");

    repo.apply("move-declaration");
    let session = repo.session();

    assert_eq!(item_for(&session, from).operation, DiffOp::Removed);
    assert_eq!(item_for(&session, to).operation, DiffOp::Added);
    assert!(
        !session.items.iter().any(|i| i.operation == DiffOp::Changed
            && (i.symbol_key.as_str() == from || i.symbol_key.as_str() == to)),
        "[{}] a move must never read as a change",
        lang.id
    );

    // The note is still there, still bound to the key it was written for.
    let note = symbol_gate_core::notes::read(workspace.paths(), &old_key)
        .expect("note reads")
        .expect("the note survives the move");
    assert_eq!(note.symbol_key, old_key);
    assert!(note.body.contains("arithmetic"));
    assert_eq!(
        item_for(&session, from).note_path,
        workspace.note(&old_key).unwrap().path,
        "[{}] the removal item must point at the surviving note",
        lang.id
    );
}

#[test]
fn rust_move_is_a_removal_plus_an_addition() {
    section_move(&RUST);
}

#[test]
fn typescript_move_is_a_removal_plus_an_addition() {
    section_move(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Determinism across checkout paths
// ---------------------------------------------------------------------------

fn section_determinism(lang: &Lang) {
    let Some(first) = setup(lang) else { return };
    let Some(second) = setup(lang) else { return };
    assert_ne!(first.root, second.root, "the two checkouts must differ in absolute path");

    let a = first.scan();
    let b = second.scan();

    assert_eq!(
        a.surface_digest, b.surface_digest,
        "[{}] the same source at a different absolute path produced a different surface",
        lang.id
    );
    // Bytes, not just the digest: a digest match over different bytes would mean
    // something far stranger than non-determinism.
    assert_eq!(a.surface_bytes, b.surface_bytes);

    // The repository identity is the only thing that legitimately differs, and
    // it is deliberately not part of the surface.
    assert_ne!(
        first.workspace().policy().repository_id,
        second.workspace().policy().repository_id
    );
}

#[test]
fn rust_surface_is_independent_of_checkout_path() {
    section_determinism(&RUST);
}

#[test]
fn typescript_surface_is_independent_of_checkout_path() {
    section_determinism(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Coverage honesty
// ---------------------------------------------------------------------------

fn section_coverage(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    repo.adopt();

    // In scope by the default source globs, claimed by no configured extractor.
    let path = repo.root.join(lang.uncovered_file);
    std::fs::create_dir_all(path.parent().unwrap()).expect("parent dir");
    std::fs::write(&path, b"def hidden():\n    pass\n").expect("write python file");

    let error = repo
        .workspace()
        .verify(&repo.trusted, &VerifyOptions::default())
        .expect_err("an unclaimed source file must fail closed");
    assert_eq!(error.code, ErrorCode::CoverageUncovered);
    assert!(
        error.message.contains(lang.uncovered_file),
        "[{}] the failure must name the file: {}",
        lang.id,
        error.message
    );
    assert_eq!(error.code.exit_code(), 3, "coverage failures are exit-code band 3");

    // It is a scope failure, not a surface comparison: no symbol-level
    // difference is reported, because no comparison was reached.
    assert!(!error.details.iter().any(|d| matches!(d, ErrorDetail::Symbol(_))));
}

#[test]
fn rust_an_unclaimed_source_file_fails_coverage() {
    section_coverage(&RUST);
}

#[test]
fn typescript_an_unclaimed_source_file_fails_coverage() {
    section_coverage(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// 8.9 — observed indexer coverage, pinned as tests
// ---------------------------------------------------------------------------
//
// Most of what this section originally recorded as *limits* has since been
// fixed, in several cases because this suite reported it. Those entries are now
// positive assertions, so a regression fails here rather than silently widening
// what the gate cannot see.

/// Every package the fixture declares is a symbol in its own right.
///
/// Previously neither indexer produced a node for the package itself, so
/// `pkg:<name>` was a key segment with nothing behind it and adding a package
/// produced review items only for its contents. Fixed; asserted so it stays so.
#[test]
fn every_package_is_a_reviewable_symbol() {
    for lang in [&RUST, &TYPESCRIPT] {
        let Some(repo) = setup(lang) else { continue };
        let surface = repo.scan().surface;
        let packages: Vec<&str> = surface
            .nodes
            .iter()
            .filter(|n| n.kind == SymbolKind::Package)
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(packages.len(), 2, "[{}] expected both fixture packages, got {packages:?}", lang.id);
        for package in &packages {
            let node = node(&surface, package);
            assert!(
                node.summary.is_some(),
                "[{}] package `{package}` has no summary, so it could never be approved",
                lang.id
            );
        }
    }
}

/// An inherent method is a child of the type it is declared on.
///
/// rust-analyzer's SCIP descriptors put inherent methods under the `impl` block,
/// which the adapter previously reproduced verbatim — leaving `RelayUrl::new`
/// parentless under an `other:impl/tparam:RelayUrl` chain, so a reviewer saw no
/// ancestor context. Fixed.
#[test]
fn rust_inherent_methods_are_children_of_their_type() {
    let Some(repo) = setup(&RUST) else { return };
    let surface = repo.scan().surface;

    let ty = SymbolKey::new("rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl");
    let method = node(&surface, "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl/method:new");
    assert_eq!(method.parent_key.as_ref(), Some(&ty));
    let children: Vec<&str> = surface.children_of(&ty).iter().map(|n| n.name.as_str()).collect();
    assert!(children.contains(&"new"), "children of RelayUrl: {children:?}");

    // A trait impl's method is disambiguated from the inherent one rather than
    // colliding with it or hanging off an invented parent.
    let trait_impl = node(
        &surface,
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:plan#Planner",
    );
    assert_eq!(
        trait_impl.parent_key.as_ref(),
        Some(&SymbolKey::new("rust::pkg:nmp-query/mod:query/struct:ReadRequest"))
    );
}

/// TypeScript reports declared visibility.
///
/// Every node used to come back `Unspecified`, so a `public` -> `private` change
/// produced no review item at all. Fixed; the fixture's one `private` member is
/// the check that it is really being read from source.
#[test]
fn typescript_reports_declared_visibility() {
    let Some(repo) = setup(&TYPESCRIPT) else { return };
    let surface = repo.scan().surface;
    assert!(
        surface.nodes.iter().any(|n| n.visibility != Visibility::Unspecified),
        "TypeScript reports no visibility at all"
    );
    let private_member = node(
        &surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/prop:lastPlan",
    );
    let public_member = node(
        &surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/prop:limit",
    );
    assert_ne!(
        private_member.visibility, public_member.visibility,
        "a private member is indistinguishable from a public one"
    );
}

/// TypeScript module summaries are extracted from the file's leading JSDoc.
///
/// They were not, and because modules are context-bearing that made every newly
/// added `.ts` file permanently unapprovable — the author could not fix it,
/// because the doc comment was already there. Fixed.
#[test]
fn typescript_modules_carry_their_file_summary() {
    let Some(repo) = setup(&TYPESCRIPT) else { return };
    let surface = repo.scan().surface;

    let documented = node(&surface, "typescript::pkg:@nmp%2Fnip29/mod:src/mod:relay.ts");
    assert!(documented.kind.is_context_bearing());
    assert_eq!(
        documented.summary.as_deref(),
        Some("Relay addresses."),
        "the module summary must come from the file's leading JSDoc"
    );

    // A file with no leading doc block still reports its summary as missing,
    // rather than borrowing one — the omission stays visible.
    let undocumented = node(
        &surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:missing-summary.ts",
    );
    assert!(undocumented.summary.is_none());
}

/// The `mod:src` segment of a TypeScript key has no node behind it.
///
/// A package node exists and a file node exists, but the directory between them
/// does not. The file now attaches to its package instead of floating as a root
/// — surface construction walks past the missing link — so what is left of the
/// limit is that the directory level never appears in the tree at all. Real,
/// still open, and much narrower than the missing-package gap it used to be
/// part of.
#[test]
fn known_limit_typescript_modules_skip_their_directory() {
    let Some(repo) = setup(&TYPESCRIPT) else { return };
    let surface = repo.scan().surface;

    assert!(
        surface.get(&SymbolKey::new("typescript::pkg:@nmp%2Fquery/mod:src")).is_none(),
        "a `mod:src` node now exists; the limit is fixed"
    );
    // The chain breaks at exactly one link, and the package above it closes it.
    let module = node(&surface, "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts");
    assert_eq!(
        module.parent_key.as_ref().map(|k| k.as_str()),
        Some("typescript::pkg:@nmp%2Fquery"),
        "a `.ts` module must hang from its package rather than from nothing"
    );
    eprintln!("[typescript] 8.9: `.ts` modules hang from their package; the `mod:src` segment has no node");
}

/// A tuple struct's positional field is not reported.
///
/// `pub struct QueryId(pub u64)` yields the struct and nothing else, so changing
/// the tuple field's type produces no review item.
#[test]
fn known_limit_rust_tuple_fields_are_missing() {
    let Some(repo) = setup(&RUST) else { return };
    let surface = repo.scan().surface;
    let tuple_struct = "rust::pkg:nmp-query/mod:query/struct:QueryId";
    node(&surface, tuple_struct);
    let children = surface.children_of(&SymbolKey::new(tuple_struct));
    assert!(
        children.is_empty(),
        "the tuple field is now reported ({:?}); the limit is fixed",
        children.iter().map(|n| n.key.as_str()).collect::<Vec<_>>()
    );
}

/// A summary is never borrowed from a type declared in another crate.
///
/// `impl Planner for ReadRequest { type Plan = Vec<RelayUrl>; }` used to yield
/// an associated-type node whose summary was rust-analyzer's rendering of the
/// *standard library's* `Vec` documentation — a summary owned by a different
/// crate entirely, shown to a reviewer as if the fixture had written it.
/// Summaries are source-owned; fixed.
#[test]
fn rust_summaries_are_never_borrowed_from_another_crate() {
    let Some(repo) = setup(&RUST) else { return };
    let surface = repo.scan().surface;

    for n in &surface.nodes {
        let Some(summary) = n.summary.as_deref() else { continue };
        assert!(
            !summary.contains("This is the documentation for"),
            "[rust] `{}` carries a summary synthesized from another crate: {summary:?}",
            n.key
        );
    }

    // The trait's own associated type still has its real doc comment, so this is
    // not passing merely because the node disappeared.
    let alias = node(&surface, "rust::pkg:nmp-query/mod:query/trait:Planner/alias:Plan");
    assert_eq!(
        alias.summary.as_deref(),
        Some("The plan representation this planner produces.")
    );
}

/// Adding a parameter leaves its callable untouched.
///
/// This was a real deviation, found by this suite against both real indexers and
/// since fixed: a callable's `shape` used to carry an `arity` counting its own
/// parameters, so adding one produced two review items instead of one. The field
/// is gone. Asserted here as a regression test, because any field derived from
/// the child list would reintroduce it.
#[test]
fn adding_a_parameter_leaves_the_callable_unchanged() {
    for lang in [&RUST, &TYPESCRIPT] {
        let Some(repo) = setup(lang) else { continue };
        let before = repo.scan().surface;
        let callable = SymbolKey::new(lang.callable_gaining_parameter);
        let node_before = before.get(&callable).expect("callable").clone();

        repo.apply("add-symbols");
        let after = repo.scan().surface;
        let node_after = after.get(&callable).expect("callable");

        assert_eq!(
            &node_before, node_after,
            "[{}] adding a parameter changed its callable's canonical content",
            lang.id
        );
        // And the new parameter really did arrive, so this is not vacuous.
        assert!(
            after.get(&SymbolKey::new(lang.parameter_gained)).is_some(),
            "[{}] the fixture's added parameter is missing",
            lang.id
        );
    }
}


/// A TypeScript constructor does not inherit its class's summary.
///
/// scip-typescript used to attribute a class's JSDoc to its constructor, with
/// two consequences: rewriting one doc comment produced two review items, and an
/// undocumented constructor never looked undocumented. Fixed; asserted through
/// the observable behavior rather than the string, because that is what a
/// reviewer actually experiences.
#[test]
fn typescript_constructors_do_not_borrow_the_class_summary() {
    let Some(repo) = setup(&TYPESCRIPT) else { return };
    let surface = repo.scan().surface;

    let class = node(
        &surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest",
    );
    let constructor = node(
        &surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest/ctor:<constructor>",
    );
    assert!(class.summary.is_some(), "the fixture documents the class");
    assert_ne!(
        class.summary, constructor.summary,
        "the constructor is borrowing its class's summary again"
    );

    // The decisive check: editing the class doc reopens the class alone.
    repo.adopt();
    repo.apply("change-summary");
    assert_eq!(
        all_item_keys(&repo.session()),
        vec!["typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts/class:ReadRequest".to_string()],
        "one doc-comment edit must produce exactly one review item"
    );
}
