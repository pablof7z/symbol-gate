//! The whole product, end to end, and the ways it can be attacked.
//!
//! Scan the repository, render each declaration, sign the ones that look right,
//! write the events into the repository, and ask — from the files alone —
//! whether each symbol's current declaration carries a trusted signature.
//!
//! `extractor::native` accepts a JSON document on a process's stdout, so the
//! whole product can be driven by a `/bin/sh` script. No language indexer is
//! involved, so what these tests observe is Symbol Gate's own behaviour rather
//! than rust-analyzer's, and every one of them runs on any machine.
//!
//! # The properties under test
//!
//! 1. **Signing then verifying works**, offline, from a copy of the files.
//! 2. **An untouched declaration stays approved** across rescans, with no
//!    further action. This is what makes the tool usable at all: a reviewer
//!    approves a symbol once, not once per commit.
//! 3. **A changed declaration loses its approval, and only its own.** An event
//!    is a container for one symbol; it is never a unit of validity.
//! 4. **Documentation is not part of a declaration**, so an agent answering a
//!    reviewer's question can never invalidate a signature.
//! 5. **Nothing the repository controls can forge an approval**, because the
//!    only authority is a key from outside it.

#![cfg(unix)]

use std::path::Path;

use k256::schnorr::SigningKey;
use symbol_gate_core::approval::{ApprovalStore, POLICY_TAG, SYMBOL_TAG};
use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::extractor::native::NativeExtractorDocument;
use symbol_gate_core::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
use symbol_gate_core::nostr::{Event, UnsignedEvent};
use symbol_gate_core::policy::{
    default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
    GeneratedCodePolicy, Policy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
};
use symbol_gate_core::signing::Signer;
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
};
use symbol_gate_core::verify::{verify, UnapprovedReason};
use symbol_gate_core::workspace::{SignOutcome, Workspace};
use symbol_gate_core::Result;

// ---------------------------------------------------------------------------
// A reviewer with a key
// ---------------------------------------------------------------------------

/// A signer that holds a key in process.
///
/// Test-only, and the shipping crate has no equivalent: production signing is a
/// NIP-07 extension or an external command, and neither ever hands this process
/// a private key.
struct Reviewer(SigningKey);

impl Reviewer {
    fn new(seed: u8) -> Reviewer {
        let mut bytes = [seed; 32];
        bytes[0] = 0x01;
        Reviewer(SigningKey::from_bytes(&bytes.into()).expect("valid scalar"))
    }

    fn hex(&self) -> String {
        hex::encode(self.0.verifying_key().to_bytes())
    }
}

impl Signer for Reviewer {
    fn sign(&self, unsigned: &UnsignedEvent) -> Result<Event> {
        let pubkey = self.hex();
        let id = unsigned.id_for(&pubkey);
        let sig = self.0.sign_raw(&hex::decode(&id).expect("hex id"), &[0u8; 32]).expect("sign");
        Ok(Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags.clone(),
            content: unsigned.content.clone(),
            sig: hex::encode(sig.to_bytes()),
        })
    }

    fn hint(&self) -> Option<String> {
        None
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// Repository-relative source files the scripted extractor claims.
const SOURCE_FILES: [&str; 1] = ["src/lib.rs"];

/// A temporary repository, the scripted extractor that feeds it, and a key.
///
/// The reviewer's public key is committed inside the repository at
/// `.symbol-gate/trusted_keys`, which is the only place `verify` reads one.
/// `tools` holds the extractor script and its candidate document, outside the
/// repository so they cannot perturb scope.
struct Fixture {
    repo: tempfile::TempDir,
    tools: tempfile::TempDir,
    paths: RepoPaths,
    policy: Policy,
    reviewer: Reviewer,
}

impl Fixture {
    fn new(nodes: Vec<CanonicalNode>) -> Fixture {
        let repo = tempfile::tempdir().expect("repository temp dir");
        let tools = tempfile::tempdir().expect("tools temp dir");

        for path in SOURCE_FILES {
            write_file(&repo.path().join(path), "// placeholder\n");
        }

        let document = tools.path().join("candidates.json");
        let script = tools.path().join("extract.sh");
        write_file(&script, &format!("#!/bin/sh\nexec cat {}\n", shell_quote(&document)));
        make_executable(&script);

        let policy = Policy {
            unsigned_allowance: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-approval-test".into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: vec!["src".into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![ExtractorConfig {
                id: "rust".into(),
                language: "rust".into(),
                preset: None,
                protocol: ExtractorProtocol::Native,
                command: vec![script.display().to_string()],
                version_command: Vec::new(),
                pinned_version: "scripted-native 1.0.0".into(),
                output_path: None,
                claims: vec!["**/*.rs".into()],
                timeout_secs: 60,
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }],
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            include_test_code: false,
            reviewable: Default::default(),
            labels: Vec::new(),
        }
        .normalized();

        let reviewer = Reviewer::new(7);
        let paths = RepoPaths::new(repo.path());
        write_file(&paths.trusted_keys(), &format!("{}\n", reviewer.hex()));

        let fixture = Fixture { paths, repo, tools, policy, reviewer };
        fixture.save_policy();
        fixture.set_nodes(nodes);
        fixture
    }

    fn save_policy(&self) {
        self.policy.save(&self.paths.policy()).expect("save policy");
    }

    /// Replace what the scripted extractor reports — the only thing that
    /// defines the surface.
    fn set_nodes(&self, nodes: Vec<CanonicalNode>) {
        let document = NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: self.policy.extractors[0].pinned_version.clone(),
            processed_files: SOURCE_FILES.iter().map(|p| (*p).to_string()).collect(),
            candidates: nodes
                .into_iter()
                .map(|node| SymbolCandidate { node, location: None, is_test: false })
                .collect(),
            diagnostics: Vec::new(),
            supports_generated_origin: true,
            fatal_errors: Vec::new(),
        };
        write_bytes(
            &self.tools.path().join("candidates.json"),
            &serde_json::to_vec(&document).expect("serialize extractor document"),
        );
    }

    fn workspace(&self) -> Workspace {
        Workspace::open_at(self.repo.path())
            .expect("open")
            .with_user(UserPaths { root: self.tools.path().join("home") })
    }

    /// Replace the committed key file with somebody else's key entirely.
    ///
    /// The repository is the only trust source, so making the reviewer a
    /// stranger means editing the file the repository carries.
    fn trust_only_a_stranger(&self) {
        write_file(&self.paths.trusted_keys(), &format!("{}\n", Reviewer::new(199).hex()));
    }

    fn sign(&self) -> SignOutcome {
        self.workspace().sign(&self.reviewer).expect("signs")
    }

    fn store(&self) -> ApprovalStore {
        ApprovalStore::load(&self.paths).expect("store loads")
    }

    /// Copy the repository somewhere else, as `git clone` would.
    fn clone_repo(&self) -> (tempfile::TempDir, RepoPaths) {
        let dir = tempfile::tempdir().expect("tempdir");
        copy_tree(self.repo.path(), dir.path());
        let paths = RepoPaths::new(dir.path());
        (dir, paths)
    }
}

fn write_file(path: &Path, contents: &str) {
    write_bytes(path, contents.as_bytes());
}

fn write_bytes(path: &Path, contents: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create dirs");
    std::fs::write(path, contents).expect("write file");
}

fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// Single-quote a path for `/bin/sh`.
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for entry in std::fs::read_dir(from).expect("read_dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file_type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

// ---------------------------------------------------------------------------
// Declarations under test
// ---------------------------------------------------------------------------

const PKG: &str = "rust::pkg:demo";
const WIDGET: &str = "rust::pkg:demo/struct:Widget";
const WIDGET_SIZE: &str = "rust::pkg:demo/struct:Widget/field:size";
const GADGET: &str = "rust::pkg:demo/struct:Gadget";

fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
    let key = SymbolKey::new(key);
    let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let raw = segment.split_once(':').map_or("", |(_, name)| name);
    CanonicalNode {
        language: "rust".into(),
        parent_key: key.parent(),
        name: raw.split('#').next().unwrap_or(raw).to_string(),
        key,
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        summary: kind.is_context_bearing().then(|| format!("{kind:?} summary.")),
        extended_documentation: None,
        doc_links: Vec::new(),
        shape: Shape { form: form_for(kind), ..Shape::default() },
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

fn form_for(kind: SymbolKind) -> ShapeForm {
    use SymbolKind::*;
    match kind {
        Repository | Package | Module | Namespace => ShapeForm::Container,
        Struct | Class | Enum | Union | TypeAlias => ShapeForm::TypeDecl,
        Interface | Trait => ShapeForm::ContractDecl,
        Function | Method | Constructor => ShapeForm::Callable,
        Field | Property | Constant | Static => ShapeForm::DataMember,
        EnumVariant => ShapeForm::Variant,
        Parameter | TypeParameter | LifetimeParameter => ShapeForm::ParameterDecl,
        Macro => ShapeForm::MacroDecl,
        Local | Other => ShapeForm::Unclassified,
    }
}

fn field(key: &str, declared_type: &str, position: u32) -> CanonicalNode {
    let mut node = node(key, SymbolKind::Field);
    node.shape.declared_type = Some(declared_type.into());
    node.position_within_parent = Some(position);
    node
}

/// One package, one struct with one field.
fn one_struct() -> Vec<CanonicalNode> {
    vec![
        node(PKG, SymbolKind::Package),
        node(WIDGET, SymbolKind::Struct),
        field(WIDGET_SIZE, "usize", 0),
    ]
}

/// The same, plus a second struct.
fn two_structs() -> Vec<CanonicalNode> {
    let mut nodes = one_struct();
    nodes.push(node(GADGET, SymbolKind::Struct));
    nodes
}

/// The node set with one field retyped.
fn retyped_field(nodes: Vec<CanonicalNode>) -> Vec<CanonicalNode> {
    let mut nodes = nodes;
    nodes
        .iter_mut()
        .find(|node| node.key.as_str() == WIDGET_SIZE)
        .expect("the field is in the set")
        .shape
        .declared_type = Some("u64".into());
    nodes
}

// ---------------------------------------------------------------------------
// 1. Signing, then verifying, offline
// ---------------------------------------------------------------------------

#[test]
fn a_signed_repository_verifies_from_a_copy_with_no_server() {
    let fixture = Fixture::new(one_struct());
    let outcome = fixture.sign();
    assert!(outcome.policy, "the policy was not signed");
    assert!(outcome.symbols > 0, "nothing was signed");

    // Everything `verify` needs travels with the repository: no server, no
    // session, no sequence, no user-local state.
    let (_dir, clone) = fixture.clone_repo();
    let verified = verify(&clone).expect("a copy verifies on its own");
    assert_eq!(verified.approved, outcome.symbols);
    assert!(verified.proof_note.contains("key possession"));
}

#[test]
fn an_unsigned_policy_is_refused_before_any_symbol_is_considered() {
    let fixture = Fixture::new(one_struct());
    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::PolicyChanged);
    assert!(err.message.contains("no trusted key has signed"), "{}", err.message);
}

/// A field is part of its struct's declaration, so it is covered by the
/// struct's signature and never signed on its own.
#[test]
fn a_field_is_covered_by_its_struct_and_never_signed_separately() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    let store = fixture.store();
    let symbols: Vec<&str> = store.symbols().collect();
    assert!(symbols.contains(&"demo::Widget"), "{symbols:?}");
    assert!(
        !symbols.contains(&"demo::Widget::size"),
        "a field was signed on its own: {symbols:?}"
    );

    // And the struct's signed text carries the field.
    let signed = &store.for_symbol("demo::Widget")[0].event.content;
    assert!(signed.contains("size: usize"), "{signed}");
}

// ---------------------------------------------------------------------------
// 2 and 3. What a change does, and what it does not
// ---------------------------------------------------------------------------

/// The property that makes the tool usable: approve a symbol once, not once per
/// commit.
#[test]
fn an_untouched_declaration_stays_approved_and_a_new_one_does_not() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();
    verify(&fixture.paths).expect("verifies");

    fixture.set_nodes(two_structs());

    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::SurfaceMismatch);
    assert!(err.message.contains("demo::Gadget"), "{}", err.message);
    assert!(
        !err.message.contains("demo::Widget"),
        "an untouched declaration lost its approval: {}",
        err.message
    );

    // Signing again covers only what was not already covered.
    let second = fixture.sign();
    assert_eq!(second.symbols, 1, "an already-approved declaration was signed again");
    assert!(!second.policy, "the policy was signed twice");
    verify(&fixture.paths).expect("now everything is approved");
}

/// Changing a member changes its owner's declaration, and only its owner's.
#[test]
fn changing_a_field_reopens_its_struct_and_nothing_else() {
    let fixture = Fixture::new(two_structs());
    fixture.sign();
    verify(&fixture.paths).expect("verifies");

    fixture.set_nodes(retyped_field(two_structs()));

    let err = verify(&fixture.paths).unwrap_err();
    assert!(err.message.contains("demo::Widget"), "{}", err.message);
    assert!(!err.message.contains("demo::Gadget"), "{}", err.message);
    // Exactly one symbol, named: the struct, not the field.
    assert_eq!(err.details.len(), 1, "{:?}", err.details);
}

/// Reverting to a previously signed declaration makes the old signature valid
/// again. Documented, deliberate, and pinned here so it cannot change silently.
#[test]
fn reverting_a_declaration_restores_its_earlier_approval() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    fixture.set_nodes(retyped_field(one_struct()));
    fixture.sign();
    verify(&fixture.paths).expect("the edited form verifies");

    // Back to the original. Nothing re-signed it; the first signature still
    // covers it, because it covers that text.
    fixture.set_nodes(one_struct());
    verify(&fixture.paths)
        .expect("the reverted declaration is covered by its original signature");
}

// ---------------------------------------------------------------------------
// 4. Documentation is not a declaration
// ---------------------------------------------------------------------------

/// The property that makes the question-and-answer loop terminate. An agent
/// answering "what is this?" writes a doc comment; if that invalidated the
/// signature, every answer would undo the approval it was meant to earn.
#[test]
fn documenting_a_symbol_never_invalidates_its_approval() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    let mut documented = one_struct();
    for node in &mut documented {
        node.summary = Some("An entirely new explanation.".into());
        node.extended_documentation = Some("# Examples\n\n```\nlet w = Widget;\n```".into());
    }
    fixture.set_nodes(documented);

    verify(&fixture.paths)
        .expect("documentation is not part of the signed declaration");
}

// ---------------------------------------------------------------------------
// 5. What the repository cannot do
// ---------------------------------------------------------------------------

/// The repository holds the events. It does not hold the authority.
#[test]
fn an_approval_signed_by_an_untrusted_key_approves_nothing() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    // Storing succeeded — nothing validates on the way in — and against a trust
    // set that does not name this key it bought exactly nothing.
    assert!(!fixture.store().is_empty());
    fixture.trust_only_a_stranger();
    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::PolicyChanged);
}

#[test]
fn tampering_with_a_stored_declaration_breaks_its_own_signature() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    // Rewrite one event's content to approve something else. The signature no
    // longer covers the event's own fields, so the recomputed id fails.
    let store = fixture.store();
    let stored = &store.for_symbol("demo::Widget")[0];
    let mut forged = stored.event.clone();
    forged.content = "pub struct Widget {\n    pub size: u64,\n}".into();
    write_bytes(&fixture.paths.events_dir().join(&stored.file), &forged.to_json().unwrap());

    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::SurfaceMismatch);
    assert!(err.message.contains("demo::Widget"), "{}", err.message);
}

/// A signature over a declaration is not a signature over the policy, and the
/// policy decides which symbols are reviewable at all.
#[test]
fn an_edited_policy_is_no_longer_signed() {
    let mut fixture = Fixture::new(one_struct());
    fixture.sign();
    verify(&fixture.paths).expect("verifies");

    // Excluding a kind removes symbols from review entirely. Unsigned, that
    // would be an attacker's cheapest possible move.
    fixture.policy.reviewable.excluded_kinds.push(SymbolKind::Struct);
    fixture.policy = fixture.policy.clone().normalized();
    fixture.save_policy();

    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::PolicyChanged);
}

/// The trusted key is committed alongside the code it approves, and that file is
/// the only thing consulted: with it gone, no copy anywhere else stands in.
#[test]
fn the_key_comes_from_the_repository_and_no_copy_elsewhere_substitutes() {
    let fixture = Fixture::new(one_struct());
    let signed = fixture.sign();

    // The committed file is what makes this verify.
    let outcome = verify(&fixture.paths).expect("verifies against the committed key");
    assert_eq!(outcome.approved, signed.symbols);

    // Put the very same key everywhere else it could plausibly be looked for,
    // then take away the committed one.
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    let key_line = format!("{}\n", fixture.reviewer.hex());
    write_file(&elsewhere.path().join("trusted_keys"), &key_line);
    write_file(&fixture.paths.root.join("trusted_keys"), &key_line);
    write_file(&fixture.paths.base().join("keys.pub"), &key_line);
    std::fs::remove_file(fixture.paths.trusted_keys()).expect("remove the committed key file");

    let err = verify(&fixture.paths).unwrap_err();
    assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    assert!(err.message.contains(".symbol-gate/trusted_keys"), "{}", err.message);
}

// ---------------------------------------------------------------------------
// The event shape
// ---------------------------------------------------------------------------

#[test]
fn a_symbol_event_is_a_kind_29999_event_tagged_with_the_symbol_path() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    let store = fixture.store();
    let event = &store.for_symbol("demo::Widget")[0].event;

    assert_eq!(event.kind, 29999);
    assert_eq!(event.tag(SYMBOL_TAG), Some("demo::Widget"));
    // No repository binding and no protocol marker: both were considered and
    // rejected. A signature says a trusted key approved this text, which is
    // true wherever the text appears.
    assert_eq!(event.tag("d"), None);
    assert_eq!(event.tags.len(), 1, "{:?}", event.tags);
    // The content is the declaration a person read, not a digest of it.
    assert_eq!(event.content, "pub struct Widget {\n    pub size: usize,\n}");
}

#[test]
fn a_policy_event_carries_the_policy_a_person_would_read() {
    let fixture = Fixture::new(one_struct());
    fixture.sign();

    let store = fixture.store();
    let policy = &store.policy()[0];
    assert_eq!(policy.event.tag(POLICY_TAG), Some(policy.subject.as_str()));
    assert!(policy.event.content.contains("repository_id"), "{}", policy.event.content);
    assert!(policy.event.content.contains('\n'), "a policy a person reads is indented");
}

// ---------------------------------------------------------------------------
// Diagnosis and housekeeping
// ---------------------------------------------------------------------------

#[test]
fn the_reason_a_symbol_is_unapproved_tells_the_reader_what_to_do() {
    for (reason, expected) in [
        (UnapprovedReason::NeverSigned, "never signed"),
        (UnapprovedReason::DeclarationChanged, "changed"),
        (UnapprovedReason::UntrustedSigner, "not trusted"),
    ] {
        assert!(reason.describe().contains(expected), "{reason:?}");
    }
}

#[test]
fn a_damaged_event_file_is_reported_and_costs_no_other_symbol_its_approval() {
    let fixture = Fixture::new(two_structs());
    fixture.sign();

    write_file(&fixture.paths.events_dir().join("broken.json"), "{ not json");

    let store = fixture.store();
    assert_eq!(store.unreadable().len(), 1);
    assert_eq!(store.unreadable()[0].0, "broken.json");
    // And everything whose evidence is intact still verifies.
    verify(&fixture.paths).expect("one broken file is not a verdict");
}

/// Signing is idempotent: a second run over an unchanged repository writes
/// nothing, so the store does not grow on every CI invocation.
#[test]
fn signing_an_unchanged_repository_writes_nothing() {
    let fixture = Fixture::new(two_structs());
    let first = fixture.sign();
    let before = fixture.store().len();

    let second = fixture.sign();
    assert_eq!(second.symbols, 0);
    assert!(!second.policy);
    assert_eq!(fixture.store().len(), before);
    assert!(first.symbols > 0);
}

/// The path on the event is the one a person would use to name the symbol.
#[test]
fn symbol_paths_read_like_the_code_they_name() {
    let fixture = Fixture::new(two_structs());
    fixture.sign();
    let store = fixture.store();
    let mut symbols: Vec<&str> = store.symbols().collect();
    symbols.sort();
    assert_eq!(symbols, vec!["demo", "demo::Gadget", "demo::Widget"]);
}

/// Status reports stored evidence, and says so: it never consults a key.
#[test]
fn status_counts_what_is_stored_and_never_claims_authorization() {
    let fixture = Fixture::new(two_structs());
    let before = fixture.workspace().status().expect("status");
    assert!(!before.policy_signed);
    assert_eq!(before.signed, 0);
    assert_eq!(before.unsigned.len(), before.symbols);

    fixture.sign();
    let after = fixture.workspace().status().expect("status");
    assert!(after.policy_signed);
    assert!(after.unsigned.is_empty(), "{:?}", after.unsigned);
    assert_eq!(after.signed, after.symbols);
}
