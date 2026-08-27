//! Declaration conformance, driven by real language indexers.
//!
//! What the product promises, end to end, in two languages:
//!
//! 1. every reviewable symbol renders one declaration, and the members of that
//!    declaration are inside it rather than beside it;
//! 2. signing every declaration makes `verify` pass;
//! 3. an edit that does not change a declaration changes nothing — a rewritten
//!    body, a reflowed file, a rewritten doc comment. **Documentation is the
//!    one that matters**: an agent answering a reviewer's question rewrites
//!    documentation, and if that invalidated a signature the question channel
//!    would be unusable;
//! 4. an edit that does change one declaration costs that symbol its approval
//!    and costs no other symbol anything.
//!
//! # These tests derive what they expect
//!
//! Almost nothing below names a symbol. A test that hard-codes
//! `nmp_query::query::ReadRequest::route` asserts a fixture snapshot; a test that asks
//! "which declarations changed?" and compares that to "which approvals were
//! lost?" asserts the *rule*, survives a fixture regeneration, and cannot be
//! made to pass by editing a list. Where a name is unavoidable it is derived
//! from the surface itself — the first callable with parameters, the enum with
//! the most variants — never written down.
//!
//! Every test runs the same code path for both languages. The only
//! language-specific input is the preset id and the fixture directory; nothing
//! here branches on `Lang::id`, and no core rendering, signing or verification
//! code is reached by a language-conditional route.
//!
//! Each test skips with an `eprintln!` — never a failure — when its fixture or
//! its indexer is unavailable, so a machine without `rust-analyzer` or `npx`
//! still runs the rest of the suite.
//!
//! `approval_lifecycle.rs` covers the same rules against a scripted extractor,
//! deterministically and in milliseconds. This file exists to prove they hold
//! against what a real indexer actually emits, which is the part a hand-written
//! surface cannot tell us.
//!
//! # One invariant, stated once
//!
//! **Nothing that appears inside another symbol's rendered declaration is
//! itself independently signable.** Fields, properties, parameters, variants, a
//! variant's own fields, type parameters, lifetime parameters. Four separate
//! defects — a TypeScript class rendering as `{}`, a variant's fields orphaned,
//! a type's generics orphaned, and every one of them separately signable — were
//! four violations of that one rule, so it is asserted as a property over both
//! fixtures rather than re-derived per kind.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use k256::schnorr::SigningKey;
use symbol_gate_core::declaration::{hosts_member, symbol_path};
use symbol_gate_core::error::{ErrorCode, ErrorDetail};
use symbol_gate_core::extractor::presets::{RUST_PRESET, TYPESCRIPT_PRESET};
use symbol_gate_core::nostr::{Event, PublicKey, UnsignedEvent};
use symbol_gate_core::onboarding::{init, InitOptions};
use symbol_gate_core::signing::{Signer, TrustedKeys};
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{CanonicalNode, SymbolKind};
use symbol_gate_core::workspace::{Status, SymbolDeclaration, Workspace};

// ---------------------------------------------------------------------------
// Language descriptors — data, never a branch
// ---------------------------------------------------------------------------

struct Lang {
    id: &'static str,
    preset: &'static str,
    fixture: &'static str,
    mutations: &'static str,
    /// Program that must resolve on PATH for the indexer to run.
    indexer: &'static str,
    /// A repository-relative path no configured extractor claims.
    uncovered_file: &'static str,
}

const RUST: Lang = Lang {
    id: "rust",
    preset: RUST_PRESET,
    fixture: "rust-basic",
    mutations: "rust-basic-mutations",
    indexer: "rust-analyzer",
    uncovered_file: "crates/nmp-query/hidden.py",
};

const TYPESCRIPT: Lang = Lang {
    id: "typescript",
    preset: TYPESCRIPT_PRESET,
    fixture: "ts-basic",
    mutations: "ts-basic-mutations",
    indexer: "npx",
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

/// Copy a fixture, generate a key, and `init` — or `None` to skip.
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
/// directory rather than the checkout.
fn keygen(base: &Path) -> (SigningKey, String, TrustedKeys) {
    let mut bytes = [0x33u8; 32];
    bytes[0] = 0x01;
    let signing = SigningKey::from_bytes(&bytes.into()).expect("valid scalar");
    let hex: String =
        signing.verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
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
        let pubkey: String =
            self.key.verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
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
        Workspace::open_at(&self.root).expect("workspace opens").with_user(self.user.clone())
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

    fn surface(&self) -> Surface {
        self.workspace().scan().expect("scan succeeds").surface
    }

    /// Every reviewable symbol and the declaration a signature must cover.
    fn declarations(&self) -> Vec<SymbolDeclaration> {
        let workspace = self.workspace();
        let scan = workspace.scan().expect("scan succeeds");
        workspace.declarations(&scan)
    }

    /// Declaration text by symbol path.
    ///
    /// Keyed the way the approval store is keyed, so what these tests compare is
    /// what `verify` will compare. `section_paths_are_unique` asserts the map
    /// loses nothing.
    fn by_symbol(&self) -> BTreeMap<String, String> {
        self.declarations().into_iter().map(|e| (e.symbol, e.declaration)).collect()
    }

    fn status(&self) -> Status {
        self.workspace().status().expect("status succeeds")
    }

    /// Sign every declaration no stored event covers, and the policy with them.
    fn sign_everything(&self) -> usize {
        let signer = TestSigner { key: self.signing.clone(), npub: self.npub.clone() };
        self.workspace().sign(&signer).expect("signing succeeds").symbols
    }

    /// Sign everything, then prove `verify` accepts it.
    fn adopt(&self) {
        self.sign_everything();
        let outcome = self.workspace().verify(&self.trusted).expect("the surface verifies");
        assert!(outcome.approved > 0, "nothing was approved");
    }

    /// The symbols `verify` reports as lacking a trusted signature, sorted.
    fn unapproved(&self) -> Vec<String> {
        match self.workspace().verify(&self.trusted) {
            Ok(_) => Vec::new(),
            Err(error) => {
                assert_eq!(
                    error.code,
                    ErrorCode::SurfaceMismatch,
                    "expected a surface mismatch, got {:?}: {}",
                    error.code,
                    error.message
                );
                let mut out: Vec<String> = error
                    .details
                    .iter()
                    .filter_map(|detail| match detail {
                        ErrorDetail::Symbol(symbol) => Some(symbol.clone()),
                        _ => None,
                    })
                    .collect();
                out.sort();
                out.dedup();
                out
            }
        }
    }
}

/// The symbol paths whose declaration text differs between two scans, sorted.
fn changed_between(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut out: Vec<String> = after
        .iter()
        .filter(|(symbol, declaration)| before.get(*symbol) != Some(declaration))
        .map(|(symbol, _)| symbol.clone())
        .collect();
    out.sort();
    out
}

/// One node of `kind` from the surface, chosen deterministically by key.
///
/// Deterministic so a failure names the same symbol on every run, and derived
/// so a fixture regeneration cannot silently make a test vacuous.
fn first_of_kind(surface: &Surface, kind: SymbolKind) -> Option<&CanonicalNode> {
    let mut found: Vec<&CanonicalNode> =
        surface.nodes.iter().filter(|node| node.kind == kind).collect();
    found.sort_by(|a, b| a.key.as_str().cmp(b.key.as_str()));
    found.into_iter().next()
}

/// The members `hosts_member` folds into `owner`, in declaration order.
fn members_of<'a>(surface: &'a Surface, owner: &CanonicalNode) -> Vec<&'a CanonicalNode> {
    symbol_gate_core::declaration::members_of(surface, owner)
}

// ---------------------------------------------------------------------------
// One declaration per reviewable symbol
// ---------------------------------------------------------------------------

fn section_declarations(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let entries = repo.declarations();
    assert!(!entries.is_empty(), "[{}] the fixture offers nothing for review", lang.id);

    // Nothing is offered with an empty declaration: a signature over nothing
    // would approve nothing while looking like an approval.
    for entry in &entries {
        assert!(
            !entry.declaration.trim().is_empty(),
            "[{}] `{}` has an empty declaration",
            lang.id,
            entry.symbol
        );
        assert!(
            !entry.symbol.trim().is_empty(),
            "[{}] a declaration has no symbol path to be tagged with",
            lang.id
        );
    }

    // A declaration never carries documentation. Asserted against what the real
    // indexers emit, because this is the rule the question channel rests on and
    // a renderer that read a summary would break it silently.
    let surface = repo.surface();
    for node in &surface.nodes {
        let Some(summary) = node.summary.as_ref() else { continue };
        if summary.len() < 12 {
            continue;
        }
        let symbol = symbol_path(&node.key);
        if let Some(entry) = entries.iter().find(|e| e.symbol == symbol) {
            assert!(
                !entry.declaration.contains(summary.as_str()),
                "[{}] `{symbol}`'s declaration contains its summary:\n{}",
                lang.id,
                entry.declaration
            );
        }
    }
}

/// No two symbols share a path.
///
/// An approval is filed under the path, so two symbols sharing one are one
/// symbol as far as approval is concerned. `verify` refuses outright rather
/// than answering; this asserts the surface never puts it in that position.
fn section_paths_are_unique(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let entries = repo.declarations();

    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for entry in &entries {
        *seen.entry(entry.symbol.clone()).or_default() += 1;
    }
    let shared: Vec<(&String, &usize)> = seen.iter().filter(|(_, n)| **n > 1).collect();
    assert!(shared.is_empty(), "[{}] symbol paths shared by two declarations: {shared:?}", lang.id);
    assert_eq!(seen.len(), entries.len());
}

#[test]
fn rust_every_symbol_has_a_path_of_its_own() {
    section_paths_are_unique(&RUST);
}

#[test]
fn typescript_every_symbol_has_a_path_of_its_own() {
    section_paths_are_unique(&TYPESCRIPT);
}

#[test]
fn rust_every_reviewable_symbol_renders_one_declaration() {
    section_declarations(&RUST);
}

#[test]
fn typescript_every_reviewable_symbol_renders_one_declaration() {
    section_declarations(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Members are inside the declaration, never beside it
// ---------------------------------------------------------------------------

/// The invariant, as a property over the whole surface.
///
/// For every symbol offered for review, no *other* reviewable symbol's name
/// appears inside its declaration text as a member. Stated the other way: if a
/// reviewer can read a name inside a declaration they are approving, that name
/// does not also have a signature of its own to collect.
///
/// This is the check that would have caught all four member defects at once,
/// and it is derived from the surface rather than from a list of names, so a
/// fixture that grows a new kind of member is covered without an edit here.
fn section_nothing_rendered_is_also_signable(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let surface = repo.surface();
    let by_symbol = repo.by_symbol();

    let mut checked = 0usize;
    for node in &surface.nodes {
        let Some(parent) = node.parent_key.as_ref().and_then(|key| surface.get(key)) else {
            continue;
        };
        if !hosts_member(parent.kind, node.kind) {
            continue;
        }
        checked += 1;

        // Folded in, so: not separately approvable...
        let path = symbol_path(&node.key);
        assert!(
            !by_symbol.contains_key(&path),
            "[{}] `{}` is folded into `{}` and must not be separately approvable",
            lang.id,
            node.key.as_str(),
            parent.key.as_str()
        );

        // ...and actually rendered somewhere up the chain, or it is a name
        // nobody ever approves. A variant's field reaches the enum through the
        // variant, so the owner to look at is the outermost non-member.
        let mut owner = parent;
        while let Some(grandparent) = owner.parent_key.as_ref().and_then(|key| surface.get(key)) {
            if !hosts_member(grandparent.kind, owner.kind) {
                break;
            }
            owner = grandparent;
        }
        if let Some(declaration) = by_symbol.get(&symbol_path(&owner.key)) {
            assert!(
                declaration.contains(node.name.as_str()),
                "[{}] `{}` is folded in but appears in no declaration; `{}` reads:\n{declaration}",
                lang.id,
                node.name,
                owner.key.as_str()
            );
        }
    }

    assert!(checked > 0, "[{}] the fixture declares no members at all", lang.id);
}

#[test]
fn rust_nothing_rendered_in_a_declaration_is_also_signable() {
    section_nothing_rendered_is_also_signable(&RUST);
}

#[test]
fn typescript_nothing_rendered_in_a_declaration_is_also_signable() {
    section_nothing_rendered_is_also_signable(&TYPESCRIPT);
}

/// Every member the surface holds is inside its owner's declaration, and none
/// is separately approvable.
fn section_members(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let surface = repo.surface();
    let by_symbol = repo.by_symbol();

    let mut checked = 0usize;
    for node in &surface.nodes {
        let members = members_of(&surface, node);
        if members.is_empty() {
            continue;
        }
        let owner_symbol = symbol_path(&node.key);
        let Some(declaration) = by_symbol.get(&owner_symbol) else {
            // The owner is not itself reviewable — the policy excludes it — so
            // there is nothing to be inside.
            continue;
        };

        for member in members {
            assert!(
                declaration.contains(member.name.as_str()),
                "[{}] `{}` must be inside `{owner_symbol}`'s declaration:\n{declaration}",
                lang.id,
                member.name
            );
            assert!(
                !by_symbol.contains_key(&symbol_path(&member.key)),
                "[{}] `{}` is a member of `{owner_symbol}` and must not be separately approvable",
                lang.id,
                member.key.as_str()
            );
            checked += 1;
        }
    }

    assert!(checked > 0, "[{}] the fixture declares no members at all", lang.id);
}

#[test]
fn rust_members_are_inside_the_declaration_that_owns_them() {
    section_members(&RUST);
}

#[test]
fn typescript_members_are_inside_the_declaration_that_owns_them() {
    section_members(&TYPESCRIPT);
}

/// The members that *are* folded today are inside their owner's text.
///
/// The other half of the claim above: whatever `hosts_member` currently
/// folds must actually appear in the declaration. This passes today and would
/// catch a renderer that dropped a parameter.
fn section_folded_members(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let surface = repo.surface();
    let by_symbol = repo.by_symbol();

    let mut checked = 0usize;
    for node in &surface.nodes {
        let Some(declaration) = by_symbol.get(&symbol_path(&node.key)) else { continue };
        for member in members_of(&surface, node) {
            assert!(
                declaration.contains(member.name.as_str()),
                "[{}] `{}` is folded into `{}` but is not in its text:\n{declaration}",
                lang.id,
                member.name,
                node.key.as_str()
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "[{}] nothing is folded at all", lang.id);
}

#[test]
fn rust_folded_members_appear_in_their_owners_text() {
    section_folded_members(&RUST);
}

#[test]
fn typescript_folded_members_appear_in_their_owners_text() {
    section_folded_members(&TYPESCRIPT);
}

/// A member is never offered for review on its own.
///
/// The half of the member rule that holds today for what is folded: whatever
/// `hosts_member` folds is absent from `declarations()`.
fn section_members_are_not_reviewable(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let surface = repo.surface();
    let by_symbol = repo.by_symbol();

    for node in &surface.nodes {
        let Some(parent) = node.parent_key.as_ref().and_then(|key| surface.get(key)) else {
            continue;
        };
        if !hosts_member(parent.kind, node.kind) {
            continue;
        }
        assert!(
            !by_symbol.contains_key(&symbol_path(&node.key)),
            "[{}] `{}` is a member of `{}` and must not be separately approvable",
            lang.id,
            node.key.as_str(),
            parent.key.as_str()
        );
    }
}

#[test]
fn rust_a_folded_member_is_never_separately_approvable() {
    section_members_are_not_reviewable(&RUST);
}

#[test]
fn typescript_a_folded_member_is_never_separately_approvable() {
    section_members_are_not_reviewable(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Sign everything, and verify
// ---------------------------------------------------------------------------

fn section_sign_and_verify(lang: &Lang) {
    let repo = repo_or_skip!(lang);

    // Nothing is approved before anything is signed, and `status` says so
    // without consulting a key.
    let before = repo.status();
    assert_eq!(before.signed, 0, "[{}] a fresh repository has no approvals", lang.id);
    assert_eq!(before.unsigned.len(), before.symbols);
    assert!(!before.policy_signed, "[{}] the policy starts unsigned", lang.id);

    // And `verify` refuses, naming the policy rather than the symbols: an
    // unsigned policy decides which symbols are reviewable at all, so it is
    // checked before a single extractor runs.
    let refusal = repo.workspace().verify(&repo.trusted).expect_err("an unsigned repo fails");
    assert_eq!(refusal.code, ErrorCode::PolicyChanged);

    let signed = repo.sign_everything();
    assert_eq!(signed, before.symbols, "[{}] every declaration is signed once", lang.id);

    let after = repo.status();
    assert_eq!(after.unsigned, Vec::<String>::new(), "[{}] nothing is left unsigned", lang.id);
    assert!(after.policy_signed);

    let outcome = repo.workspace().verify(&repo.trusted).expect("the surface verifies");
    assert_eq!(outcome.approved, before.symbols);
    assert_eq!(outcome.repository_id, before.repository_id);
    // What a valid signature does and does not prove, said in the result.
    assert!(outcome.proof_note.contains("possession"));
    assert!(!outcome.signers.is_empty());

    // Signing again signs nothing: the declarations are already covered.
    assert_eq!(repo.sign_everything(), 0, "[{}] a second run re-signs nothing", lang.id);
}

#[test]
fn rust_signing_every_declaration_makes_verify_pass() {
    section_sign_and_verify(&RUST);
}

#[test]
fn typescript_signing_every_declaration_makes_verify_pass() {
    section_sign_and_verify(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Edits that change no declaration
// ---------------------------------------------------------------------------

/// Apply `mutation` to an adopted repository and assert every signature holds.
fn assert_invisible(lang: &Lang, mutation: &str) {
    let repo = repo_or_skip!(lang);
    let before = repo.by_symbol();
    repo.adopt();

    repo.apply(mutation);

    assert_eq!(
        changed_between(&before, &repo.by_symbol()),
        Vec::<String>::new(),
        "[{}] `{mutation}` changed a declaration and should not have",
        lang.id
    );
    repo.workspace()
        .verify(&repo.trusted)
        .unwrap_or_else(|e| panic!("[{}] `{mutation}` cost an approval: {}", lang.id, e.message));
}

#[test]
fn rust_rewriting_a_body_costs_no_approval() {
    assert_invisible(&RUST, "body-only");
}

#[test]
fn typescript_rewriting_a_body_costs_no_approval() {
    assert_invisible(&TYPESCRIPT, "body-only");
}

#[test]
fn rust_reformatting_a_file_costs_no_approval() {
    assert_invisible(&RUST, "format-only");
}

#[test]
fn typescript_reformatting_a_file_costs_no_approval() {
    assert_invisible(&TYPESCRIPT, "format-only");
}

// ---------------------------------------------------------------------------
// Documentation is not signed
// ---------------------------------------------------------------------------

/// The claim the question channel rests on.
///
/// A reviewer asks about a symbol; an agent answers by rewriting that symbol's
/// documentation. If the answer invalidated the signature, the reviewer would
/// have to re-approve a declaration that did not change, and every answer would
/// look like a change to the API. So the declaration renderer never reads
/// documentation, and this asserts it against what the indexers actually emit.
fn section_documentation(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let before = repo.by_symbol();
    let summaries_before: BTreeMap<String, Option<String>> = repo
        .surface()
        .nodes
        .iter()
        .map(|node| (node.key.as_str().to_string(), node.summary.clone()))
        .collect();
    repo.adopt();

    repo.apply("change-summary");

    // The mutation really did rewrite documentation. Without this the test
    // would pass on a mutation that did nothing at all.
    let summaries_after: BTreeMap<String, Option<String>> = repo
        .surface()
        .nodes
        .iter()
        .map(|node| (node.key.as_str().to_string(), node.summary.clone()))
        .collect();
    assert_ne!(
        summaries_before, summaries_after,
        "[{}] `change-summary` must actually change a summary",
        lang.id
    );

    // And no declaration moved, so every signature still holds.
    assert_eq!(
        changed_between(&before, &repo.by_symbol()),
        Vec::<String>::new(),
        "[{}] rewriting documentation changed a declaration",
        lang.id
    );
    repo.workspace().verify(&repo.trusted).unwrap_or_else(|e| {
        panic!("[{}] answering a question cost an approval: {}", lang.id, e.message)
    });
}

#[test]
fn rust_rewriting_documentation_costs_no_approval() {
    section_documentation(&RUST);
}

#[test]
fn typescript_rewriting_documentation_costs_no_approval() {
    section_documentation(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Edits that change one declaration
// ---------------------------------------------------------------------------

/// Apply `mutation` and assert that exactly the symbols whose declarations
/// changed are the symbols that lost their approval.
///
/// Both halves matter, and neither is written down: the expectation is derived
/// from the declarations themselves. A symbol whose text moved must lose its
/// signature — otherwise a changed API ships approved — and a symbol whose text
/// did not move must keep it, because approval is derived per symbol and there
/// is no rule by which one symbol's change could reach another's.
fn assert_reopens_exactly_what_changed(lang: &Lang, mutation: &str) {
    let repo = repo_or_skip!(lang);
    let before = repo.by_symbol();
    repo.adopt();

    repo.apply(mutation);

    let after = repo.by_symbol();
    let changed = changed_between(&before, &after);
    assert!(!changed.is_empty(), "[{}] `{mutation}` changed no declaration", lang.id);

    assert_eq!(
        repo.unapproved(),
        changed,
        "[{}] `{mutation}`: the symbols that lost approval are not the symbols that changed",
        lang.id
    );

    // Re-signing exactly those is enough. Nothing else was waiting.
    repo.sign_everything();
    repo.workspace()
        .verify(&repo.trusted)
        .unwrap_or_else(|e| panic!("[{}] re-signing was not enough: {}", lang.id, e.message));
}

#[test]
fn rust_renaming_a_parameter_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&RUST, "rename-parameter");
}

#[test]
fn typescript_renaming_a_parameter_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&TYPESCRIPT, "rename-parameter");
}

#[test]
fn rust_retyping_a_parameter_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&RUST, "retype-parameter");
}

#[test]
fn typescript_retyping_a_parameter_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&TYPESCRIPT, "retype-parameter");
}

/// Adding a module makes an untouched symbol lose its approval.
///
/// `add-symbols` adds a module to `nmp-query`. Its symbol path is the package's,
/// because `symbol_path` drops module segments — so the new module and the
/// package are one entry in the approval store, and `verify` reports the package
/// unapproved even though nothing about the package changed.
///
/// Observed: `verify` names `nmp_query`, and no declaration under that path
/// differs from what was signed. Same for `@nmp%2Fquery` in TypeScript.
#[test]
fn rust_adding_declarations_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&RUST, "add-symbols");
}

#[test]
fn typescript_adding_declarations_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&TYPESCRIPT, "add-symbols");
}

/// Moving a declaration to another module is invisible to approval.
///
/// The sharpest form of the collision. `move-declaration` moves `QueryId` from
/// one module to another. Its canonical key changes; its symbol path does not,
/// because module segments are dropped; and its declaration text does not,
/// because a declaration does not name its module. So the signature over the old
/// location matches the new one exactly, and **a public type can be moved
/// between modules with its approval silently following it.**
///
/// Observed: `changed_between` finds nothing at all, and `verify` passes.
#[test]
fn rust_moving_a_declaration_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&RUST, "move-declaration");
}

#[test]
fn typescript_moving_a_declaration_reopens_exactly_what_changed() {
    assert_reopens_exactly_what_changed(&TYPESCRIPT, "move-declaration");
}

/// A renamed parameter is visible in the text the reviewer is asked to re-sign.
///
/// The point of losing an approval is that a human reads the new text. If the
/// rename were not in it, the reviewer would be re-signing something that looks
/// identical to what they signed before.
fn section_rename_is_visible(lang: &Lang) {
    let repo = repo_or_skip!(lang);
    let before = repo.by_symbol();
    repo.adopt();
    repo.apply("rename-parameter");
    let after = repo.by_symbol();

    let changed = changed_between(&before, &after);
    assert_eq!(changed.len(), 1, "[{}] `rename-parameter` moved {changed:?}", lang.id);
    let symbol = &changed[0];

    let old = before.get(symbol).expect("the symbol existed before");
    let new = after.get(symbol).expect("and still does");
    assert_ne!(old, new, "[{}] `{symbol}` must read differently", lang.id);

    // The parameter list is what moved: same name, same kind, different members.
    let stripped_old: String = old.chars().filter(|c| !c.is_whitespace()).collect();
    let stripped_new: String = new.chars().filter(|c| !c.is_whitespace()).collect();
    assert_ne!(
        stripped_old, stripped_new,
        "[{}] `{symbol}` differs only by whitespace, which is not a rename",
        lang.id
    );
}

#[test]
fn rust_a_renamed_parameter_is_in_the_text_to_re_sign() {
    section_rename_is_visible(&RUST);
}

#[test]
fn typescript_a_renamed_parameter_is_in_the_text_to_re_sign() {
    section_rename_is_visible(&TYPESCRIPT);
}

// ---------------------------------------------------------------------------
// Determinism
// ---------------------------------------------------------------------------

/// The same source at two checkout paths renders the same declarations.
///
/// A declaration that carried the path would make every signature specific to
/// one machine's directory layout, which is the one thing a signature over
/// source vocabulary must not be.
fn section_determinism(lang: &Lang) {
    let first = repo_or_skip!(lang);
    let second = repo_or_skip!(lang);
    assert_ne!(first.root, second.root, "the two checkouts must differ");

    assert_eq!(
        first.declarations(),
        second.declarations(),
        "[{}] declarations depend on the checkout path",
        lang.id
    );
}

#[test]
fn rust_declarations_are_independent_of_the_checkout_path() {
    section_determinism(&RUST);
}

#[test]
fn typescript_declarations_are_independent_of_the_checkout_path() {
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
        .verify(&repo.trusted)
        .expect_err("an unclaimed source file must fail closed");
    assert_eq!(error.code, ErrorCode::CoverageUncovered);
    assert!(
        error.message.contains(lang.uncovered_file),
        "[{}] the failure must name the file: {}",
        lang.id,
        error.message
    );
    assert_eq!(error.code.exit_code(), 3, "coverage failures are exit-code band 3");

    // It is a scope failure, not a declaration comparison: no symbol is named,
    // because no comparison was reached.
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
// What the fixtures happen to declare
// ---------------------------------------------------------------------------

/// Every declaration class the fixture exercises reaches the surface.
///
/// Kinds, not keys: a fixture regeneration that renamed every symbol would
/// still have to keep declaring a struct, an enum, a trait and a function, and
/// that is what makes the tests above cover the language rather than a list.
fn section_kinds(lang: &Lang, kinds: &[SymbolKind]) {
    let repo = repo_or_skip!(lang);
    let surface = repo.surface();
    for kind in kinds {
        assert!(
            first_of_kind(&surface, *kind).is_some(),
            "[{}] the fixture must declare a {kind:?} for this suite to mean anything",
            lang.id
        );
    }
}

#[test]
fn rust_fixture_exercises_every_declaration_class() {
    section_kinds(
        &RUST,
        &[
            SymbolKind::Package,
            SymbolKind::Module,
            SymbolKind::Struct,
            SymbolKind::Enum,
            SymbolKind::EnumVariant,
            SymbolKind::Field,
            SymbolKind::Trait,
            SymbolKind::Method,
            SymbolKind::Function,
            SymbolKind::Parameter,
            SymbolKind::TypeAlias,
            SymbolKind::Constant,
            SymbolKind::Static,
            SymbolKind::TypeParameter,
            SymbolKind::LifetimeParameter,
        ],
    );
}

#[test]
fn typescript_fixture_exercises_every_declaration_class() {
    section_kinds(
        &TYPESCRIPT,
        &[
            SymbolKind::Package,
            SymbolKind::Class,
            SymbolKind::Interface,
            SymbolKind::Enum,
            SymbolKind::EnumVariant,
            SymbolKind::Method,
            SymbolKind::Function,
            SymbolKind::Constructor,
            SymbolKind::Parameter,
            SymbolKind::TypeAlias,
            SymbolKind::Constant,
            SymbolKind::TypeParameter,
        ],
    );
}
