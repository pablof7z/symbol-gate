//! End-to-end library lifecycle over a scripted native extractor.
//!
//! `extractor::native` accepts a JSON document on a process's stdout, so the
//! whole product — policy, inventory, coverage, extraction, canonical surface,
//! diff, review, statement, signature, verification — can be driven by a
//! `/bin/sh` script. No language indexer is involved, so what these tests
//! observe is Symbol Gate's own behavior rather than rust-analyzer's.
//!
//! The scripted document is the *only* thing that defines the surface. Source
//! files exist so the inventory has something to classify; their contents are
//! deliberately irrelevant, which is exactly what section 8.5 asserts.

use std::collections::BTreeSet;
use std::path::PathBuf;

use symbol_gate_core::approval::{
    build_statement, ApprovalKind, ApprovalStatement, ApprovedState,
};
use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::diff::{DiffOp, SurfaceDiff};
use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::extractor::native::NativeExtractorDocument;
use symbol_gate_core::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
use symbol_gate_core::feedback::{FeedbackExport, FeedbackRecord, FEEDBACK_SCHEMA_VERSION};
use symbol_gate_core::notes;
use symbol_gate_core::policy::{
    default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
    GeneratedCodePolicy, LabelBinding, Policy, SymbolKindPolicy, UnindexedFilePolicy,
    POLICY_FORMAT_VERSION,
};
use symbol_gate_core::review::{Completeness, Decision, ReviewSession};
use symbol_gate_core::scan::{self, ScanResult};
use symbol_gate_core::signing::TrustedKeys;
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SourceLocation, SymbolKey, SymbolKind, TypeRefRole,
    TypeRefTarget, TypeReference, Visibility,
};
use symbol_gate_core::verify::{verify, VerifyOptions, PROOF_NOTE};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// Repository-relative source files the scripted extractor claims.
const SOURCE_FILES: [&str; 2] = ["src/core.rs", "src/lib.rs"];

/// A temporary repository plus the scripted extractor that feeds it.
struct Fixture {
    repo: tempfile::TempDir,
    /// Holds the extractor script, its candidate document, and any test keys.
    /// Kept outside the repository so it can never perturb scope.
    tools: tempfile::TempDir,
    paths: RepoPaths,
    policy: Policy,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::with_policy(|_| {})
    }

    fn with_policy(adjust: impl FnOnce(&mut Policy)) -> Fixture {
        let repo = tempfile::tempdir().expect("repository temp dir");
        let tools = tempfile::tempdir().expect("tools temp dir");

        for path in SOURCE_FILES {
            write_repo_file(repo.path(), path, "// placeholder\n");
        }

        let document = tools.path().join("candidates.json");
        let script = tools.path().join("extract.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\nexec cat {}\n", shell_quote(&document)),
        )
        .expect("write extractor script");
        make_executable(&script);

        let mut policy = Policy {
            include_test_code: false,
        reviewable: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-lifecycle-test".into(),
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
                // Empty on purpose: `resolve_version` then reports the pinned
                // version verbatim, so no external tool identity is involved.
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
            labels: Vec::new(),
        };
        adjust(&mut policy);
        let policy = policy.normalized();

        let fixture = Fixture {
            paths: RepoPaths::new(repo.path()),
            repo,
            tools,
            policy,
        };
        fixture.save_policy();
        fixture.set_nodes(base_nodes());
        fixture
    }

    fn document_path(&self) -> PathBuf {
        self.tools.path().join("candidates.json")
    }

    fn save_policy(&self) {
        self.policy.save(&self.paths.policy()).expect("save policy");
    }

    /// Replace the policy in force, rewriting `policy.toml` so `verify` sees it.
    fn set_policy(&mut self, adjust: impl FnOnce(&mut Policy)) {
        adjust(&mut self.policy);
        self.policy = self.policy.clone().normalized();
        self.save_policy();
    }

    /// Replace what the scripted extractor reports.
    fn set_candidates(&self, candidates: Vec<SymbolCandidate>) {
        let document = NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: self.policy.extractors[0].pinned_version.clone(),
            processed_files: SOURCE_FILES.iter().map(|p| (*p).to_string()).collect(),
            candidates,
            diagnostics: Vec::new(),
            supports_generated_origin: true,
            fatal_errors: Vec::new(),
        };
        std::fs::write(
            self.document_path(),
            serde_json::to_vec(&document).expect("serialize extractor document"),
        )
        .expect("write extractor document");
    }

    fn set_nodes(&self, nodes: Vec<CanonicalNode>) {
        self.set_candidates(nodes.into_iter().map(candidate).collect());
    }

    /// Rewrite a source file's contents. Never changes the reported surface.
    fn set_source(&self, relative: &str, contents: &str) {
        write_repo_file(self.repo.path(), relative, contents);
    }

    fn scan(&self) -> ScanResult {
        scan::scan(&self.paths, &self.policy).expect("scan succeeds")
    }
}

fn write_repo_file(root: &std::path::Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("file has a parent")).expect("create dirs");
    std::fs::write(path, contents).expect("write source file");
}

fn make_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod extractor script");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Single-quote a path for `/bin/sh`.
fn shell_quote(path: &std::path::Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

// ---------------------------------------------------------------------------
// Candidate construction
// ---------------------------------------------------------------------------

fn candidate(node: CanonicalNode) -> SymbolCandidate {
    SymbolCandidate { node, location: None , is_test: false}
}

/// Build a candidate node from its canonical key.
///
/// `parent_key` is always the key's own parent, which is what
/// `native::validate_candidate` demands. For a top-level symbol that is the
/// language root `rust::`, which is never itself a declaration — `build_surface`
/// reparents those to `None`, and `top_level_nodes_lose_the_language_root_parent`
/// pins that.
fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
    let key = SymbolKey::new(key);
    // `CanonicalNode::validate` re-renders `<kind-tag>:<name>` from the node's
    // own fields and compares it to the key's last segment, so the name has to
    // be derived the same way the key was built. The `<language>::` prefix is
    // stripped first: a top-level key has no `/`, and splitting it on `:`
    // without that step would take the language as part of the name.
    let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let raw = segment.split_once(':').map_or("", |(_, name)| name);
    let name = raw.split('#').next().unwrap_or(raw).to_string();
    CanonicalNode {
        language: "rust".into(),
        parent_key: key.parent(),
        name,
        key,
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        // Context-bearing kinds owe a summary; giving them one by default keeps
        // every test that is not *about* summaries out of `MissingSummary`.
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

fn typed(key: &str, kind: SymbolKind, declared_type: &str) -> CanonicalNode {
    let mut node = node(key, kind);
    node.shape.declared_type = Some(declared_type.into());
    node
}

fn parameter(key: &str, position: u32, declared_type: &str) -> CanonicalNode {
    let mut node = typed(key, SymbolKind::Parameter, declared_type);
    node.position_within_parent = Some(position);
    node
}

const PKG: &str = "rust::pkg:demo";
const CORE: &str = "rust::pkg:demo/mod:core";
const READER: &str = "rust::pkg:demo/mod:core/struct:Reader";
const READER_SOURCE: &str = "rust::pkg:demo/mod:core/struct:Reader/field:source";
const MODE: &str = "rust::pkg:demo/mod:core/enum:Mode";
const MODE_FAST: &str = "rust::pkg:demo/mod:core/enum:Mode/variant:Fast";
const RUN: &str = "rust::pkg:demo/mod:core/fn:run";
const RUN_INPUT: &str = "rust::pkg:demo/mod:core/fn:run/param:input";

/// The starting vocabulary every test begins from.
fn base_nodes() -> Vec<CanonicalNode> {
    vec![
        node(PKG, SymbolKind::Package),
        node(CORE, SymbolKind::Module),
        node(MODE, SymbolKind::Enum),
        node(MODE_FAST, SymbolKind::EnumVariant),
        node(RUN, SymbolKind::Function),
        parameter(RUN_INPUT, 0, "String"),
        node(READER, SymbolKind::Struct),
        typed(READER_SOURCE, SymbolKind::Field, "String"),
    ]
}

fn find<'a>(nodes: &'a mut [CanonicalNode], key: &str) -> &'a mut CanonicalNode {
    nodes
        .iter_mut()
        .find(|node| node.key.as_str() == key)
        .unwrap_or_else(|| panic!("{key} is not in the node set"))
}

// ---------------------------------------------------------------------------
// Review helpers
// ---------------------------------------------------------------------------

/// A deterministic signing key and the trust set that accepts it.
///
/// No external tool and no randomness, so these tests never skip.
struct Keypair {
    signing: k256::schnorr::SigningKey,
    trusted: TrustedKeys,
}

fn keypair(_fixture: &Fixture) -> Option<Keypair> {
    keypair_with_seed(41)
}

/// A second, genuinely different key, for tests that need an unauthorized signer.
fn other_keypair() -> Keypair {
    keypair_with_seed(99).expect("a valid scalar")
}

fn keypair_with_seed(seed: u8) -> Option<Keypair> {
    let mut bytes = [seed; 32];
    bytes[0] = 0x01;
    let signing = k256::schnorr::SigningKey::from_bytes(&bytes.into()).expect("valid scalar");
    let public = symbol_gate_core::nostr::PublicKey::from_bytes(&signing.verifying_key().to_bytes())
        .expect("valid public key");
    Some(Keypair {
        signing,
        trusted: TrustedKeys {
            keys: vec![symbol_gate_core::signing::TrustedKey {
                key: public,
                fingerprint: public.to_npub(),
                source: "test".to_string(),
            }],
            source: symbol_gate_core::signing::TrustSource::Caller,
        },
    })
}

/// Sign a scan's surface and store the evidence, as `review sign` would.
fn sign_and_store(
    fixture: &Fixture,
    keys: &Keypair,
    scan: &ScanResult,
    previous: Option<&ApprovalStatement>,
) -> ApprovalStatement {
    let statement = build_statement(
        &fixture.policy.repository_id,
        &scan.policy_digest,
        &scan.surface_digest,
        previous,
        None,
        Vec::new(),
    );
    let bytes = statement.signing_bytes().expect("statement bytes");
    let json = String::from_utf8(bytes.clone()).expect("canonical JSON is UTF-8");
    let unsigned = symbol_gate_core::nostr::UnsignedEvent::approval(
        &fixture.policy.repository_id,
        &json,
        1_735_689_600,
    );
    let pubkey = hex::encode(keys.signing.verifying_key().to_bytes());
    let id = unsigned.id_for(&pubkey);
    let sig = keys
        .signing
        .sign_raw(&hex_decode(&id), &[0u8; 32])
        .expect("sign the event id");
    let event = symbol_gate_core::nostr::Event {
        id,
        pubkey,
        created_at: unsigned.created_at,
        kind: unsigned.kind,
        tags: unsigned.tags,
        content: unsigned.content,
        sig: hex::encode(sig.to_bytes()),
    };
    ApprovedState::store(
        &fixture.paths,
        &scan.surface_bytes,
        &bytes,
        &event.to_json().expect("event JSON"),
    )
    .expect("store approval evidence");
    statement
}

/// Derive a review session from a scan, exactly as `review start` would.
fn derive(
    fixture: &Fixture,
    scan: &ScanResult,
    signed: Option<&Surface>,
    previous: Option<&ReviewSession>,
    baseline_grandfathering: bool,
) -> ReviewSession {
    let diff = SurfaceDiff::compute(
        signed.unwrap_or(&Surface::empty(NORMALIZATION_VERSION)),
        &scan.surface,
    )
    .expect("diff");
    ReviewSession::derive(
        &fixture.policy.repository_id,
        &scan.policy_digest,
        signed,
        &scan.surface,
        &diff,
        previous,
        &fixture.paths,
        baseline_grandfathering,
    )
    .expect("derive session")
}

/// The canonical keys of a diff's items for one operation, sorted.
fn diff_keys(diff: &SurfaceDiff, operation: DiffOp) -> Vec<String> {
    let mut keys: Vec<String> = diff
        .items
        .iter()
        .filter(|item| item.operation == operation)
        .map(|item| item.symbol_key.to_string())
        .collect();
    keys.sort();
    keys
}

/// Approve every item in a session, as a reviewer working through the list would.
fn approve_all(session: &mut ReviewSession) {
    let ids: Vec<String> = session.items.iter().map(|item| item.id.clone()).collect();
    for id in ids {
        session.approve(&id).expect("approve item");
    }
}

/// The canonical keys of a session's items, sorted.
fn item_keys(session: &ReviewSession) -> Vec<String> {
    let mut keys: Vec<String> =
        session.items.iter().map(|item| item.symbol_key.to_string()).collect();
    keys.sort();
    keys
}

/// Decode lowercase hex that this file produced itself.
fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

// ---------------------------------------------------------------------------
// 8.1 baseline
// ---------------------------------------------------------------------------

#[test]
fn baseline_session_is_every_symbol_and_nothing_is_approved_yet() {
    let fixture = Fixture::new();
    let scan = fixture.scan();

    assert_eq!(scan.surface.len(), base_nodes().len());
    assert_eq!(scan.policy_digest, fixture.policy.digest().unwrap());
    assert!(ApprovedState::load(&fixture.paths).unwrap().is_none());

    let session = derive(&fixture, &scan, None, None, false);
    assert_eq!(session.approval_kind, ApprovalKind::Baseline);
    assert_eq!(session.previous_surface_digest, None);
    assert_eq!(session.current_surface_digest, scan.surface_digest);
    assert_eq!(session.items.len(), base_nodes().len());
    assert!(session.items.iter().all(|item| item.operation == DiffOp::Added));
    assert!(session.items.iter().all(|item| item.decision == Decision::Pending));

    let readiness = session.readiness();
    assert!(!readiness.ready);
    assert_eq!(readiness.pending.len(), session.items.len());

    // A baseline statement is sequence 1 with no predecessor.
    let statement = build_statement(
        &fixture.policy.repository_id,
        &scan.policy_digest,
        &scan.surface_digest,
        None,
        None,
        Vec::new(),
    );
    assert_eq!(statement.approval_kind, ApprovalKind::Baseline);
    assert_eq!(statement.sequence, 1);
    assert_eq!(statement.previous_surface_sha256, None);

    // Nothing is approved until evidence exists, whatever the session says.
    let mut approved = derive(&fixture, &scan, None, None, false);
    approve_all(&mut approved);
    assert!(approved.readiness().ready);
    assert!(ApprovedState::load(&fixture.paths).unwrap().is_none());
}

#[test]
fn top_level_nodes_lose_the_language_root_parent() {
    // The extractor reports `rust::` as the package's parent because that is what
    // the key derives from; no such declaration exists, so filtering drops it.
    let fixture = Fixture::new();
    let surface = fixture.scan().surface;
    assert_eq!(surface.get(&SymbolKey::new(PKG)).unwrap().parent_key, None);
    assert_eq!(
        surface.get(&SymbolKey::new(CORE)).unwrap().parent_key,
        Some(SymbolKey::new(PKG))
    );
}

// ---------------------------------------------------------------------------
// 8.2 additions
// ---------------------------------------------------------------------------

const NEW_PKG: &str = "rust::pkg:tools";
// A package enters the surface only if something survives inside it, so the
// added package brings the declaration that makes it a package at all.
const NEW_PKG_STRUCT: &str = "rust::pkg:tools/struct:Formatter";
const NEW_MOD: &str = "rust::pkg:demo/mod:extra";
const NEW_STRUCT: &str = "rust::pkg:demo/mod:extra/struct:Writer";
const NEW_ENUM: &str = "rust::pkg:demo/mod:extra/enum:Level";
const NEW_TRAIT: &str = "rust::pkg:demo/mod:core/trait:Sink";
const NEW_VARIANT: &str = "rust::pkg:demo/mod:core/enum:Mode/variant:Slow";
const NEW_METHOD: &str = "rust::pkg:demo/mod:core/struct:Reader/method:read";
const NEW_FIELD: &str = "rust::pkg:demo/mod:core/struct:Reader/field:limit";
const NEW_PARAM: &str = "rust::pkg:demo/mod:core/fn:run/param:retries";

fn nodes_with_additions() -> Vec<CanonicalNode> {
    let mut nodes = base_nodes();
    nodes.extend([
        node(NEW_PKG, SymbolKind::Package),
        node(NEW_PKG_STRUCT, SymbolKind::Struct),
        node(NEW_MOD, SymbolKind::Module),
        node(NEW_STRUCT, SymbolKind::Struct),
        node(NEW_ENUM, SymbolKind::Enum),
        node(NEW_TRAIT, SymbolKind::Trait),
        node(NEW_VARIANT, SymbolKind::EnumVariant),
        node(NEW_METHOD, SymbolKind::Method),
        typed(NEW_FIELD, SymbolKind::Field, "usize"),
        parameter(NEW_PARAM, 1, "u8"),
    ]);
    nodes
}

#[test]
fn each_added_symbol_is_exactly_one_review_item_with_a_real_ancestor_chain() {
    let fixture = Fixture::new();
    let baseline = fixture.scan();

    fixture.set_nodes(nodes_with_additions());
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    let (added, removed, changed) = diff.counts();
    assert_eq!(
        (added, removed, changed),
        (10, 0, 0),
        "{:?}",
        diff_keys(&diff, DiffOp::Changed)
    );

    let expected: BTreeSet<String> = [
        NEW_PKG, NEW_PKG_STRUCT, NEW_MOD, NEW_STRUCT, NEW_ENUM, NEW_TRAIT, NEW_VARIANT,
        NEW_METHOD, NEW_FIELD, NEW_PARAM,
    ]
    .iter()
    .map(|k| (*k).to_string())
    .collect();
    assert_eq!(
        diff_keys(&diff, DiffOp::Added).into_iter().collect::<BTreeSet<_>>(),
        expected
    );

    let session = derive(&fixture, &current, Some(&baseline.surface), None, false);
    assert_eq!(session.approval_kind, ApprovalKind::Change);
    assert_eq!(session.previous_surface_digest, Some(baseline.surface_digest.clone()));
    assert_eq!(session.items.len(), 10);

    // The variant's item carries its real source hierarchy as context, and the
    // enum itself is context — never an item.
    let variant = session
        .items
        .iter()
        .find(|item| item.symbol_key.as_str() == NEW_VARIANT)
        .expect("the new variant is an item");
    assert_eq!(
        variant.ancestors.iter().map(|a| a.key.to_string()).collect::<Vec<_>>(),
        vec![MODE.to_string(), CORE.to_string(), PKG.to_string()]
    );

    let method = session
        .items
        .iter()
        .find(|item| item.symbol_key.as_str() == NEW_METHOD)
        .expect("the new method is an item");
    assert_eq!(
        method.ancestors.iter().map(|a| a.key.to_string()).collect::<Vec<_>>(),
        vec![READER.to_string(), CORE.to_string(), PKG.to_string()]
    );
    // Ancestor context carries the source-owned summary, never an item id.
    assert!(method.ancestors[0].summary.is_some());
}

#[test]
fn adding_a_variant_leaves_its_enum_alone_and_adding_a_parameter_leaves_its_callable_alone() {
    let fixture = Fixture::new();
    let baseline = fixture.scan();

    let mut nodes = base_nodes();
    nodes.push(node(NEW_VARIANT, SymbolKind::EnumVariant));
    nodes.push(parameter(NEW_PARAM, 1, "u8"));
    fixture.set_nodes(nodes);
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    assert_eq!(
        item_keys(&derive(&fixture, &current, Some(&baseline.surface), None, false)),
        vec![NEW_VARIANT.to_string(), NEW_PARAM.to_string()],
    );
    assert_eq!(diff.items.len(), 2);
    // The parent nodes are byte-identical across the two surfaces.
    for parent in [MODE, RUN] {
        let key = SymbolKey::new(parent);
        assert_eq!(baseline.surface.get(&key), current.surface.get(&key), "{parent}");
    }
}

#[test]
fn no_callable_field_counts_its_own_parameters() {
    // This test used to pin the opposite: `Shape` carried an `arity`, so adding
    // one parameter produced two review items — the parameter, and the callable
    // whose count had moved. That is exactly the redundant parent approval the
    // child-independent design exists to prevent, so the field was removed. Any
    // future parent field derived from children would reintroduce it, which is
    // what this test now guards.
    let fixture = Fixture::new();
    fixture.set_nodes(base_nodes());
    let baseline = fixture.scan();

    let mut after = base_nodes();
    after.push(parameter(NEW_PARAM, 1, "u8"));
    fixture.set_nodes(after);
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    assert_eq!(diff_keys(&diff, DiffOp::Added), vec![NEW_PARAM.to_string()]);
    assert!(
        diff_keys(&diff, DiffOp::Changed).is_empty(),
        "adding a parameter must not reopen its callable"
    );
    // Not vacuous: the callable is present on both sides and byte-identical.
    let run = SymbolKey::new(RUN);
    assert!(current.surface.get(&run).is_some());
    assert_eq!(baseline.surface.get(&run), current.surface.get(&run));
}

// ---------------------------------------------------------------------------
// 8.3 feedback blocks signing
// ---------------------------------------------------------------------------

#[test]
fn feedback_blocks_signing_and_is_retrievable_as_an_actionable_record() {
    let fixture = Fixture::new();
    let scan = fixture.scan();
    let mut session = derive(&fixture, &scan, None, None, false);
    approve_all(&mut session);
    assert!(session.readiness().ready);

    let target = session
        .items
        .iter()
        .find(|item| item.symbol_key.as_str() == READER)
        .expect("Reader is under review")
        .clone();
    session
        .request_feedback(&target.id, "Name the units this reader counts in.")
        .expect("attach feedback");

    let readiness = session.readiness();
    assert!(!readiness.ready);
    assert_eq!(readiness.feedback_requested, vec![target.id.clone()]);
    assert!(readiness.pending.is_empty());

    let item = session.item(&target.id).expect("item survives feedback");
    assert_eq!(item.decision, Decision::FeedbackRequested);
    let feedback = item.feedback.as_ref().expect("feedback is stored");
    assert_eq!(feedback.item_digest, item.digest);

    // There is no library constructor for this; every caller assembles it.
    let record = FeedbackRecord {
        item_id: item.id.clone(),
        symbol_key: item.symbol_key.clone(),
        ancestors: item.ancestors.iter().map(|a| a.key.clone()).collect(),
        message: feedback.message.clone(),
        item_digest: item.digest.clone(),
        note_path: item.note_path.clone(),
        current: feedback.item_digest == item.digest,
    };
    assert_eq!(record.symbol_key.as_str(), READER);
    assert_eq!(
        record.ancestors.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
        vec![CORE.to_string(), PKG.to_string()]
    );
    assert_eq!(record.message, "Name the units this reader counts in.");
    assert!(record.current);
    assert!(record.note_path.starts_with(".symbol-gate/notes/"));
    assert!(record.note_path.ends_with(".md"));

    let export = FeedbackExport {
        schema_version: FEEDBACK_SCHEMA_VERSION,
        repository_id: fixture.policy.repository_id.clone(),
        surface_digest: scan.surface_digest.clone(),
        records: vec![record.clone()],
    };
    export.write(&fixture.paths).expect("write export");
    assert_eq!(
        FeedbackExport::read(&fixture.paths).unwrap().expect("export round-trips"),
        export
    );

    // The note lives at the path the record named, and writing it does not
    // unblock signing: notes are collaboration, not approval.
    let key = SymbolKey::new(READER);
    let created = notes::ensure(&fixture.paths, &key).expect("create note");
    assert_eq!(created.path, record.note_path);
    notes::write_body(&fixture.paths, &key, "Counts records, not bytes.\n")
        .expect("write note body");
    let stored = notes::read(&fixture.paths, &key).unwrap().expect("note exists");
    assert_eq!(stored.symbol_key, key);
    assert_eq!(stored.body, "Counts records, not bytes.\n");
    assert!(!session.readiness().ready);

    // Withdrawing the concern returns the item to pending, never to approved.
    session.clear_feedback(&target.id).expect("clear feedback");
    assert_eq!(session.item(&target.id).unwrap().decision, Decision::Pending);
    assert!(!session.readiness().ready);
}

// ---------------------------------------------------------------------------
// 8.4 approve, sign, verify
// ---------------------------------------------------------------------------

#[test]
fn an_approved_and_signed_baseline_verifies_against_the_trusted_key() {
    let fixture = Fixture::new();
    let Some(keys) = keypair(&fixture) else { return };

    let scan = fixture.scan();
    let mut session = derive(&fixture, &scan, None, None, false);
    approve_all(&mut session);
    let readiness = session.readiness();
    assert!(readiness.ready, "{readiness:?}");

    let statement = sign_and_store(&fixture, &keys, &scan, None);
    assert_eq!(statement.approval_kind, ApprovalKind::Baseline);
    assert_eq!(statement.sequence, 1);

    let outcome = verify(&fixture.paths, &keys.trusted, &VerifyOptions::default())
        .expect("verification succeeds");
    assert_eq!(outcome.surface_digest, scan.surface_digest);
    assert_eq!(outcome.policy_digest, scan.policy_digest);
    assert_eq!(outcome.repository_id, fixture.policy.repository_id);
    assert_eq!(outcome.sequence, 1);
    assert_eq!(outcome.covered_files, SOURCE_FILES.len());
    // The namespace defense is now the event kind plus the marker tag: a Nostr
    // event signed for any other purpose must never verify as an approval.
    assert_eq!(
        outcome.signature.namespace,
        format!("kind {} / symbol-gate", symbol_gate_core::nostr::APPROVAL_KIND)
    );
    assert_eq!(outcome.signature.fingerprint, keys.trusted.keys[0].fingerprint);
    assert_eq!(outcome.signature.trusted_key_source, keys.trusted.keys[0].source);

    // The proof note claims key possession and nothing about a person.
    assert_eq!(outcome.proof_note, PROOF_NOTE);
    assert!(outcome.proof_note.contains("not that any particular person"));
    for word in ["reviewed by", "approved by", "human reviewed"] {
        assert!(!outcome.proof_note.contains(word), "{word}");
    }

    // An untrusted key is untrusted even though the signature is valid.
    let other = other_keypair();
    let err = verify(&fixture.paths, &other.trusted, &VerifyOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrorCode::SignerUntrusted);
}

#[test]
fn signing_then_rescanning_an_unchanged_repository_stays_verified_with_an_empty_diff() {
    let fixture = Fixture::new();
    let Some(keys) = keypair(&fixture) else { return };

    let first = fixture.scan();
    let mut session = derive(&fixture, &first, None, None, false);
    approve_all(&mut session);
    sign_and_store(&fixture, &keys, &first, None);

    let second = fixture.scan();
    assert_eq!(second.surface_bytes, first.surface_bytes);

    let approved = ApprovedState::load(&fixture.paths).unwrap().expect("evidence exists");
    let diff = SurfaceDiff::compute(&approved.surface, &second.surface).unwrap();
    assert!(diff.is_empty(), "{:?}", diff.items);

    verify(&fixture.paths, &keys.trusted, &VerifyOptions::default()).expect("still verifies");

    // The rederived session has no work in it at all.
    let rederived = derive(&fixture, &second, Some(&approved.surface), Some(&session), false);
    assert!(rederived.items.is_empty());
    assert!(rederived.readiness().ready);
}

// ---------------------------------------------------------------------------
// 8.5 body-only change
// ---------------------------------------------------------------------------

#[test]
fn changing_implementation_bodies_changes_nothing_a_reviewer_must_see() {
    let fixture = Fixture::new();
    let Some(keys) = keypair(&fixture) else { return };

    let before = fixture.scan();
    let mut session = derive(&fixture, &before, None, None, false);
    approve_all(&mut session);
    sign_and_store(&fixture, &keys, &before, None);

    // Rewrite every source file wholesale. The declared vocabulary is unchanged,
    // so the extractor reports the same candidates.
    fixture.set_source("src/lib.rs", "// rewritten\npub fn helper() { let x = 1; }\n");
    fixture.set_source("src/core.rs", "// rewritten too\nfn private_detail() {}\n");

    let after = fixture.scan();
    assert_eq!(after.surface_digest, before.surface_digest);
    assert_eq!(after.surface_bytes, before.surface_bytes);

    let diff = SurfaceDiff::compute(&before.surface, &after.surface).unwrap();
    assert!(diff.is_empty());

    verify(&fixture.paths, &keys.trusted, &VerifyOptions::default())
        .expect("approval survives implementation edits");
}

// ---------------------------------------------------------------------------
// 8.6 parameter rename and retype
// ---------------------------------------------------------------------------

#[test]
fn retyping_a_parameter_reopens_the_parameter_alone_and_keeps_every_other_approval() {
    let fixture = Fixture::new();
    let baseline = fixture.scan();
    let mut approved = derive(&fixture, &baseline, None, None, false);
    approve_all(&mut approved);

    let mut nodes = base_nodes();
    find(&mut nodes, RUN_INPUT).shape.declared_type = Some("Vec<u8>".into());
    fixture.set_nodes(nodes);
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    assert_eq!(diff.items.len(), 1);
    let item = &diff.items[0];
    assert_eq!(item.operation, DiffOp::Changed);
    assert_eq!(item.symbol_key.as_str(), RUN_INPUT);
    assert!(item.changed_fields.contains(&"shape.declared_type".to_string()));
    // The callable itself is byte-identical.
    let run = SymbolKey::new(RUN);
    assert_eq!(baseline.surface.get(&run), current.surface.get(&run));

    // Rederiving against the prior session: the changed item is new work, and its
    // approval did not follow the digest.
    let session = derive(&fixture, &current, Some(&baseline.surface), Some(&approved), false);
    assert_eq!(session.items.len(), 1);
    assert_eq!(session.items[0].decision, Decision::Pending);
    assert_ne!(
        session.items[0].digest,
        approved
            .items
            .iter()
            .find(|i| i.symbol_key.as_str() == RUN_INPUT)
            .unwrap()
            .digest
    );
    // The parameter sits under its callable, which is unchanged context.
    assert_eq!(session.items[0].ancestors[0].key.as_str(), RUN);

    // Every other approval survives: rescanning the *unchanged* baseline against
    // the same prior session leaves all eight items approved.
    fixture.set_nodes(base_nodes());
    let unchanged = fixture.scan();
    let carried = derive(&fixture, &unchanged, None, Some(&approved), false);
    assert_eq!(carried.items.len(), base_nodes().len());
    assert!(carried.items.iter().all(|item| item.decision == Decision::Approved));
    assert!(carried.readiness().ready);
}

#[test]
fn renaming_a_parameter_is_a_removal_and_an_addition_confined_to_that_parameter() {
    const RENAMED: &str = "rust::pkg:demo/mod:core/fn:run/param:source_text";

    let fixture = Fixture::new();
    let baseline = fixture.scan();
    let mut approved = derive(&fixture, &baseline, None, None, false);
    approve_all(&mut approved);

    let mut nodes = base_nodes();
    nodes.retain(|node| node.key.as_str() != RUN_INPUT);
    nodes.push(parameter(RENAMED, 0, "String"));
    fixture.set_nodes(nodes);
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    // Symbol Gate never guesses that a removal plus an addition is a rename.
    assert_eq!(diff.counts(), (1, 1, 0));
    assert_eq!(diff_keys(&diff, DiffOp::Added), vec![RENAMED.to_string()]);
    assert_eq!(diff_keys(&diff, DiffOp::Removed), vec![RUN_INPUT.to_string()]);

    let run = SymbolKey::new(RUN);
    assert_eq!(baseline.surface.get(&run), current.surface.get(&run));

    let session = derive(&fixture, &current, Some(&baseline.surface), Some(&approved), false);
    assert_eq!(session.items.len(), 2);
    assert!(session.items.iter().all(|item| item.decision == Decision::Pending));
    for item in &session.items {
        assert_eq!(item.ancestors[0].key.as_str(), RUN, "{}", item.symbol_key);
    }
}

// ---------------------------------------------------------------------------
// 8.7 summary and label changes
// ---------------------------------------------------------------------------

#[test]
fn changing_a_containers_summary_reopens_exactly_that_container() {
    let fixture = Fixture::new();
    let baseline = fixture.scan();
    let mut approved = derive(&fixture, &baseline, None, None, false);
    approve_all(&mut approved);

    let mut nodes = base_nodes();
    find(&mut nodes, CORE).summary = Some("Reading and decoding primitives.".into());
    fixture.set_nodes(nodes);
    let current = fixture.scan();

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    assert_eq!(diff.counts(), (0, 0, 1));
    assert_eq!(diff.items[0].symbol_key.as_str(), CORE);
    assert_eq!(diff.items[0].changed_fields, vec!["summary".to_string()]);

    let session = derive(&fixture, &current, Some(&baseline.surface), Some(&approved), false);
    assert_eq!(item_keys(&session), vec![CORE.to_string()]);
    assert_eq!(session.items[0].decision, Decision::Pending);
    // Children of the reopened module are untouched.
    for child in [READER, MODE, RUN] {
        let key = SymbolKey::new(child);
        assert_eq!(baseline.surface.get(&key), current.surface.get(&key), "{child}");
    }
}

#[test]
fn a_signed_label_reopens_its_symbol_and_never_becomes_a_parent() {
    const LABEL: &str = "public-api";

    let mut fixture = Fixture::new();
    let baseline = fixture.scan();
    let mut approved = derive(&fixture, &baseline, None, None, false);
    approve_all(&mut approved);

    fixture.set_policy(|policy| {
        policy.labels = vec![LabelBinding {
            symbol_key: SymbolKey::new(READER),
            values: vec![LABEL.into()],
        }];
    });
    let current = fixture.scan();

    // Labels are part of the policy digest, so this also forces reapproval.
    assert_ne!(current.policy_digest, baseline.policy_digest);

    let diff = SurfaceDiff::compute(&baseline.surface, &current.surface).unwrap();
    assert_eq!(diff.counts(), (0, 0, 1));
    assert_eq!(diff.items[0].symbol_key.as_str(), READER);
    assert_eq!(diff.items[0].changed_fields, vec!["labels".to_string()]);
    assert_eq!(
        current.surface.get(&SymbolKey::new(READER)).unwrap().labels,
        vec![LABEL.to_string()]
    );

    let session = derive(&fixture, &current, Some(&baseline.surface), Some(&approved), false);
    assert_eq!(item_keys(&session), vec![READER.to_string()]);

    // No synthetic hierarchy anywhere: the label is not a key segment, not a
    // node name, and not anybody's parent.
    assert_eq!(current.surface.len(), baseline.surface.len());
    for node in &current.surface.nodes {
        assert!(!node.key.as_str().contains(LABEL), "{}", node.key);
        assert_ne!(node.name, LABEL);
        assert!(
            !node
                .parent_key
                .as_ref()
                .is_some_and(|parent| parent.as_str().contains(LABEL)),
            "{}",
            node.key
        );
    }
    // The label's own children are unchanged: labels attach, they do not cascade.
    let field = SymbolKey::new(READER_SOURCE);
    assert_eq!(baseline.surface.get(&field), current.surface.get(&field));
    assert!(current.surface.get(&field).unwrap().labels.is_empty());
}

// ---------------------------------------------------------------------------
// Determinism, filtering, summaries
// ---------------------------------------------------------------------------

#[test]
fn a_second_scan_of_an_unchanged_repository_is_byte_identical() {
    let fixture = Fixture::new();
    let first = fixture.scan();
    let second = fixture.scan();
    assert_eq!(first.surface_bytes, second.surface_bytes);
    assert_eq!(first.surface_digest, second.surface_digest);
    assert_eq!(first.policy_digest, second.policy_digest);
    assert_eq!(first.locations, second.locations);
    assert_eq!(first.resolved_versions["rust"], "scripted-native 1.0.0");
}

#[test]
fn a_local_binding_never_becomes_review_work() {
    let fixture = Fixture::new();
    let mut nodes = base_nodes();
    nodes.push(node("rust::pkg:demo/mod:core/fn:run/local:buffer", SymbolKind::Local));
    fixture.set_nodes(nodes);

    let scan = fixture.scan();
    assert_eq!(scan.surface.len(), base_nodes().len());
    assert!(scan.surface.nodes.iter().all(|node| node.kind != SymbolKind::Local));

    let session = derive(&fixture, &scan, None, None, false);
    assert!(session
        .items
        .iter()
        .all(|item| !item.symbol_key.as_str().contains("local:")));
}

#[test]
fn a_new_context_bearing_symbol_without_a_summary_cannot_be_approved() {
    let fixture = Fixture::new();
    let baseline = fixture.scan();

    let mut nodes = base_nodes();
    let mut undocumented = node(NEW_STRUCT, SymbolKind::Struct);
    undocumented.summary = None;
    nodes.push(node(NEW_MOD, SymbolKind::Module));
    nodes.push(undocumented);
    fixture.set_nodes(nodes);
    let current = fixture.scan();

    let mut session = derive(&fixture, &current, Some(&baseline.surface), None, false);
    let item = session
        .items
        .iter()
        .find(|item| item.symbol_key.as_str() == NEW_STRUCT)
        .expect("the undocumented struct is an item")
        .clone();
    assert_eq!(
        item.completeness,
        Completeness::MissingSummary { symbol_key: SymbolKey::new(NEW_STRUCT) }
    );

    let err = session.approve(&item.id).unwrap_err();
    assert_eq!(err.code, ErrorCode::SummaryMissing);
    assert!(err.message.contains(NEW_STRUCT), "{}", err.message);

    let readiness = session.readiness();
    assert!(!readiness.ready);
    assert_eq!(readiness.incomplete, vec![item.id.clone()]);

    // The omission stays visible: the symbol is still under review, not dropped.
    assert!(session.items.iter().any(|i| i.symbol_key.as_str() == NEW_STRUCT));

    // Under an explicit initial baseline, the same omission is grandfathered.
    let mut grandfathered = derive(&fixture, &current, None, None, true);
    let same = grandfathered
        .items
        .iter()
        .find(|item| item.symbol_key.as_str() == NEW_STRUCT)
        .expect("still an item")
        .id
        .clone();
    assert_eq!(grandfathered.item(&same).unwrap().completeness, Completeness::Complete);
    approve_all(&mut grandfathered);
    assert!(grandfathered.readiness().ready);
}

#[test]
fn generated_declarations_follow_the_signed_generated_code_policy() {
    const WIRE: &str = "rust::pkg:demo/mod:core/struct:Wire";

    let mut fixture = Fixture::new();
    let mut nodes = base_nodes();
    let mut generated = node(WIRE, SymbolKind::Struct);
    generated.origin = Origin::Generated { generator: Some("prost".into()) };
    nodes.push(generated);
    fixture.set_nodes(nodes);

    let excluded = fixture.scan();
    assert!(excluded.surface.get(&SymbolKey::new(WIRE)).is_none());

    fixture.set_policy(|policy| policy.generated_code = GeneratedCodePolicy::Include);
    let included = fixture.scan();
    assert!(included.surface.get(&SymbolKey::new(WIRE)).is_some());
    assert_ne!(included.surface_digest, excluded.surface_digest);
    assert_ne!(included.policy_digest, excluded.policy_digest);
}

#[test]
fn an_unresolvable_type_reference_stays_visible_as_external() {
    let mut fixture = Fixture::with_policy(|policy| {
        // Drop enums from scope so a live reference to one loses its target.
        policy.symbol_kinds.included.retain(|kind| *kind != SymbolKind::Enum);
    });
    let mut nodes = base_nodes();
    nodes.retain(|node| node.key.as_str() != MODE_FAST);
    find(&mut nodes, READER_SOURCE).resolved_type_references = vec![TypeReference {
        role: TypeRefRole::DeclaredType,
        text: "Mode".into(),
        target: TypeRefTarget::Resolved { symbol_key: SymbolKey::new(MODE) },
    }];
    fixture.set_nodes(nodes);

    let scan = fixture.scan();
    assert!(scan.surface.get(&SymbolKey::new(MODE)).is_none());
    let field = scan.surface.get(&SymbolKey::new(READER_SOURCE)).unwrap();
    assert_eq!(field.resolved_type_references.len(), 1);
    assert_eq!(field.resolved_type_references[0].text, "Mode");
    assert_eq!(
        field.resolved_type_references[0].target,
        TypeRefTarget::External { moniker: MODE.to_string() }
    );

    // Restoring enums to scope resolves it again.
    fixture.set_policy(|policy| {
        policy.symbol_kinds = SymbolKindPolicy::default();
    });
    let restored = fixture.scan();
    assert_eq!(
        restored
            .surface
            .get(&SymbolKey::new(READER_SOURCE))
            .unwrap()
            .resolved_type_references[0]
            .target,
        TypeRefTarget::Resolved { symbol_key: SymbolKey::new(MODE) }
    );
}

// ---------------------------------------------------------------------------
// Coverage, locations, and user-local state
// ---------------------------------------------------------------------------

#[test]
fn an_in_scope_file_no_extractor_reported_fails_the_scan() {
    let fixture = Fixture::new();
    fixture.scan();

    // A new source file the script does not list as processed.
    fixture.set_source("src/added.rs", "pub fn added() {}\n");
    let err = scan::scan(&fixture.paths, &fixture.policy).unwrap_err();
    assert_eq!(err.code, ErrorCode::CoverageUnindexed);
    assert!(err.message.contains("src/added.rs"), "{}", err.message);
}

#[test]
fn inspection_locations_are_available_but_never_reach_the_signed_surface() {
    let fixture = Fixture::new();
    let mut candidates: Vec<SymbolCandidate> = base_nodes().into_iter().map(candidate).collect();
    for (index, candidate) in candidates.iter_mut().enumerate() {
        candidate.location = Some(SourceLocation {
            path: "src/core.rs".into(),
            start_line: index as u32,
            start_column: 0,
        });
    }
    fixture.set_candidates(candidates.clone());
    let first = fixture.scan();
    assert_eq!(first.locations.len(), base_nodes().len());
    assert_eq!(first.locations[&SymbolKey::new(PKG)].path, "src/core.rs".to_string());

    // Moving every declaration in the file changes no signed byte.
    for candidate in &mut candidates {
        let location = candidate.location.as_mut().unwrap();
        location.path = "src/lib.rs".into();
        location.start_line += 1000;
    }
    fixture.set_candidates(candidates);
    let second = fixture.scan();
    assert_eq!(second.surface_bytes, first.surface_bytes);
    assert_ne!(second.locations, first.locations);

    let text = String::from_utf8(second.surface_bytes.clone()).unwrap();
    assert!(!text.contains("src/lib.rs"), "{text}");
    assert!(!text.contains("start_line"), "{text}");

    // The sidecar carries them, keyed to the digest it describes.
    let sidecar = scan::read_sidecar(&fixture.paths, &second.surface_digest)
        .unwrap()
        .expect("sidecar for the current surface");
    assert_eq!(sidecar.locations, second.locations);
    // The digest gate is what makes a stale sidecar unusable. Note that it does
    // not distinguish these two scans from each other: locations are outside the
    // digest by design, so both scans share one, and the sidecar simply carries
    // the newer locations for the same surface.
    assert_eq!(first.surface_digest, second.surface_digest);
    assert!(scan::read_sidecar(&fixture.paths, &"0".repeat(64)).unwrap().is_none());

    // Nothing in the library joins these onto review items; a caller must.
    let session = derive(&fixture, &second, None, None, false);
    assert!(session.items.iter().all(|item| item.location.is_none()));
}

#[test]
fn a_session_round_trips_through_user_local_state() {
    // `UserPaths` is constructed directly rather than through `resolve()`, which
    // reads the process-global `SYMBOL_GATE_HOME`. Setting that in one test would
    // change it for every test running in parallel in this binary.
    let home = tempfile::tempdir().unwrap();
    let user = UserPaths { root: home.path().to_path_buf() };

    let fixture = Fixture::new();
    let scan = fixture.scan();
    let mut session = derive(&fixture, &scan, None, None, false);
    let target = session.items[0].id.clone();
    session.approve(&target).unwrap();
    session.save(&user).expect("save session");

    let loaded = ReviewSession::load(&user, &fixture.policy.repository_id)
        .unwrap()
        .expect("session round-trips");
    assert_eq!(loaded, session);
    assert_eq!(loaded.item(&target).unwrap().decision, Decision::Approved);
    assert_eq!(loaded.item_digests(), session.item_digests());

    // A different repository id has no session, even in the same home.
    assert!(ReviewSession::load(&user, "sg-someone-else").unwrap().is_none());
}
