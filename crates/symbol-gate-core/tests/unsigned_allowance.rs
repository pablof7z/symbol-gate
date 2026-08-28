//! The signed allowance for unsigned declarations, end to end.
//!
//! `verify` normally fails on the first reviewable declaration nobody has
//! signed. A repository that ships API from agents cannot live with that: five
//! new public functions turn the build red until a human sits down with a
//! browser extension. So a policy may grant an allowance — a fixed number of
//! *unreviewed* declarations that may stand — and this file drives that grant
//! through the real code path, from a policy file to a verdict.
//!
//! What is asserted here is the reason the allowance is safe to have at all:
//!
//! 1. **Nothing is tolerated by default.** A policy that says nothing behaves
//!    exactly as it did before the field existed.
//! 2. **The grant is signed.** Raising the count moves the policy digest, and
//!    `verify` refuses until a trusted key signs the new policy. A repository
//!    cannot widen its own gate.
//! 3. **It is a count, and the count binds.** One declaration over, and the run
//!    fails — naming the allowance it exceeded, so nobody has to guess why a
//!    tolerance did not apply.
//! 4. **The grant expires.** Past its date the allowance is zero, and the
//!    failure says which date, because "you had five until March" and "you never
//!    had any" call for different actions.
//! 5. **Bad evidence is never a backlog.** A declaration signed by an untrusted
//!    key is not tolerated at any allowance.
//! 6. **A passing run still names the debt.** The outcome lists every symbol it
//!    tolerated, so the number is visible on every run rather than on the run
//!    where it finally binds.
//!
//! Driven by a `/bin/sh` native-protocol extractor, so no language indexer is
//! involved and the surface is exactly what each test says it is.

#![cfg(unix)]

use std::path::Path;

use k256::schnorr::SigningKey;
use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::extractor::native::NativeExtractorDocument;
use symbol_gate_core::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
use symbol_gate_core::nostr::{Event, UnsignedEvent};
use symbol_gate_core::policy::{
    default_exclude_globs, default_source_globs, CivilDate, ExtractorConfig, ExtractorProtocol,
    GeneratedCodePolicy, Policy, SymbolKindPolicy, UnindexedFilePolicy, UnsignedAllowance,
    POLICY_FORMAT_VERSION,
};
use symbol_gate_core::signing::Signer;
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
};
use symbol_gate_core::verify::{verify, UnapprovedReason, VerificationOutcome};
use symbol_gate_core::workspace::Workspace;
use symbol_gate_core::{Error, Result};

// ---------------------------------------------------------------------------
// A reviewer with a key
// ---------------------------------------------------------------------------

/// A signer holding a key in process, for tests only.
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

const SOURCE_FILES: [&str; 1] = ["src/lib.rs"];

/// A temporary repository, its scripted extractor, and the reviewer's key.
struct Fixture {
    repo: tempfile::TempDir,
    tools: tempfile::TempDir,
    paths: RepoPaths,
    policy: Policy,
    reviewer: Reviewer,
}

impl Fixture {
    fn new() -> Fixture {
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
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-allowance-test".into(),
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
            unsigned_allowance: UnsignedAllowance::default(),
        }
        .normalized();

        let reviewer = Reviewer::new(7);
        let paths = RepoPaths::new(repo.path());
        write_file(&paths.trusted_keys(), &format!("{}\n", reviewer.hex()));

        let fixture = Fixture { paths, repo, tools, policy, reviewer };
        fixture.save_policy();
        fixture.set_nodes(&structs(&["Widget"]));
        fixture
    }

    /// Grant an allowance of `count`, expiring `days` from today.
    ///
    /// Must be called before signing: the policy is signed too, so changing it
    /// afterwards is a policy change like any other.
    fn allow(&mut self, count: usize, days: i64) -> &mut Fixture {
        self.policy.unsigned_allowance =
            UnsignedAllowance { count, expires: Some(date_offset(days)) };
        self.save_policy();
        self
    }

    fn save_policy(&self) {
        self.policy.save(&self.paths.policy()).expect("save policy");
    }

    /// Replace what the scripted extractor reports — the only thing that
    /// defines the surface.
    fn set_nodes(&self, nodes: &[CanonicalNode]) {
        let document = NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: self.policy.extractors[0].pinned_version.clone(),
            processed_files: SOURCE_FILES.iter().map(|p| (*p).to_string()).collect(),
            candidates: nodes
                .iter()
                .cloned()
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

    /// Sign the policy and every declaration currently in the surface.
    fn sign_everything(&self) {
        self.workspace().sign(&self.reviewer).expect("signs");
    }

    /// Sign with a key the repository does not trust.
    fn sign_everything_as_a_stranger(&self) {
        self.workspace().sign(&Reviewer::new(199)).expect("signs");
    }

    fn verify(&self) -> Result<VerificationOutcome> {
        verify(&self.paths)
    }

    fn expect_failure(&self) -> Error {
        self.verify().expect_err("this run was supposed to fail")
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

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// `YYYY-MM-DD` for the day `offset` days from today.
///
/// Hinnant's `civil_from_days`, the independent inverse of the conversion
/// `CivilDate::parse` performs, so "yesterday" cannot come out right by making
/// the same arithmetic mistake at both ends.
fn date_offset(offset: i64) -> String {
    let epoch = CivilDate::parse("1970-01-01").expect("the epoch parses");
    let z = CivilDate::today_utc().days_since(epoch) + offset + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

// ---------------------------------------------------------------------------
// Declarations under test
// ---------------------------------------------------------------------------

/// The package, plus one public struct per name — each its own review item.
fn structs(names: &[&str]) -> Vec<CanonicalNode> {
    let mut nodes = vec![node("rust::pkg:demo", SymbolKind::Package)];
    for name in names {
        nodes.push(node(&format!("rust::pkg:demo/struct:{name}"), SymbolKind::Struct));
    }
    nodes
}

/// One public field, which renders inside its owner's declaration rather than
/// becoming a review item of its own.
fn field(key: &str, declared_type: &str) -> CanonicalNode {
    let mut node = node(key, SymbolKind::Field);
    node.position_within_parent = Some(0);
    node.summary = None;
    node.shape = Shape {
        form: ShapeForm::DataMember,
        declared_type: Some(declared_type.into()),
        ..Shape::default()
    };
    node
}

fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
    let key = SymbolKey::new(key);
    let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let name = segment.split_once(':').map_or("", |(_, name)| name);
    CanonicalNode {
        language: "rust".into(),
        parent_key: key.parent(),
        name: name.to_string(),
        key,
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        summary: Some(format!("{kind:?} summary.")),
        extended_documentation: None,
        doc_links: Vec::new(),
        shape: Shape {
            form: match kind {
                SymbolKind::Package => ShapeForm::Container,
                _ => ShapeForm::TypeDecl,
            },
            ..Shape::default()
        },
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

// ---------------------------------------------------------------------------
// 1. Nothing is tolerated by default
// ---------------------------------------------------------------------------

#[test]
fn the_default_policy_tolerates_no_unsigned_declaration() {
    let fixture = Fixture::new();
    fixture.sign_everything();
    assert!(fixture.verify().is_ok(), "a fully signed repository verifies");

    // One new declaration nobody has reviewed.
    fixture.set_nodes(&structs(&["Widget", "Gadget"]));
    let err = fixture.expect_failure();
    assert_eq!(err.code, ErrorCode::SurfaceMismatch);
    assert_eq!(err.code.exit_code(), 2, "the CI contract for `go and sign something`");
}

// ---------------------------------------------------------------------------
// 2. The grant is signed
// ---------------------------------------------------------------------------

/// The point of putting the allowance in the policy: a repository cannot widen
/// its own gate. Editing the number without signing the policy stops `verify`
/// before it looks at a single symbol.
#[test]
fn raising_the_allowance_without_signing_it_fails_closed() {
    let mut fixture = Fixture::new();
    fixture.sign_everything();
    fixture.set_nodes(&structs(&["Widget", "Gadget"]));

    // The unsigned edit an attacker — or an impatient commit — would make.
    fixture.allow(5, 30);

    let err = fixture.expect_failure();
    assert_eq!(err.code, ErrorCode::PolicyChanged);
    assert_eq!(err.code.exit_code(), 5, "a configuration failure, not a review backlog");
}

/// And once it is signed, it works. Two unreviewed declarations under an
/// allowance of three: the run passes, and says what it spent.
#[test]
fn a_signed_allowance_tolerates_unreviewed_declarations() {
    let mut fixture = Fixture::new();
    fixture.allow(3, 30);
    fixture.sign_everything();

    fixture.set_nodes(&structs(&["Widget", "Gadget", "Sprocket"]));
    let outcome = fixture.verify().expect("two unsigned under an allowance of three");

    assert_eq!(outcome.allowance, 3);
    assert_eq!(outcome.allowance_expires_in_days, Some(30));
    let tolerated: Vec<&str> = outcome.tolerated.iter().map(|u| u.symbol.as_str()).collect();
    assert_eq!(
        tolerated.len(),
        2,
        "both new declarations are named, not counted: {tolerated:?}"
    );
    assert!(
        outcome.tolerated.iter().all(|u| u.reason == UnapprovedReason::NeverSigned),
        "{:?}",
        outcome.tolerated
    );
    assert_eq!(outcome.approved, 2, "the package and Widget are still approved");
}

// ---------------------------------------------------------------------------
// 3. The count binds
// ---------------------------------------------------------------------------

#[test]
fn one_declaration_past_the_allowance_fails_the_run() {
    let mut fixture = Fixture::new();
    fixture.allow(1, 30);
    fixture.sign_everything();

    fixture.set_nodes(&structs(&["Widget", "Gadget", "Sprocket"]));
    let err = fixture.expect_failure();

    assert_eq!(err.code, ErrorCode::SurfaceMismatch);
    assert!(err.message.contains("tolerates 1"), "{}", err.message);
    assert!(err.message.contains("2 stand unsigned"), "{}", err.message);
    assert!(
        err.message.contains(fixture.policy.unsigned_allowance.expires.as_deref().unwrap()),
        "the reader needs the date to know whether to sign or to renew: {}",
        err.message
    );
}

// ---------------------------------------------------------------------------
// 4. The grant expires
// ---------------------------------------------------------------------------

/// Yesterday's allowance tolerates nothing today, and the failure says so.
/// Without this, an allowance signed once would be a gate switched off forever.
#[test]
fn an_expired_allowance_tolerates_nothing() {
    let mut fixture = Fixture::new();
    fixture.allow(5, -1);
    fixture.sign_everything();

    fixture.set_nodes(&structs(&["Widget", "Gadget"]));
    let err = fixture.expect_failure();

    assert_eq!(err.code, ErrorCode::SurfaceMismatch);
    assert!(err.message.contains("expired on"), "{}", err.message);
    assert!(err.message.contains("none is tolerated"), "{}", err.message);
}

/// The last day of the grant is still inside it — an off-by-one here would
/// fail a build a whole day early, on a date nobody wrote down.
#[test]
fn the_last_day_of_the_grant_still_grants() {
    let mut fixture = Fixture::new();
    fixture.allow(2, 0);
    fixture.sign_everything();

    fixture.set_nodes(&structs(&["Widget", "Gadget"]));
    let outcome = fixture.verify().expect("today is not yet past today");
    assert_eq!(outcome.allowance, 2);
    assert_eq!(outcome.allowance_expires_in_days, Some(0));
}

// ---------------------------------------------------------------------------
// 5. Bad evidence is never a backlog
// ---------------------------------------------------------------------------

/// A generous allowance still fails on a declaration signed by a key nobody
/// trusts. The allowance is for work not yet reviewed; this is work reviewed by
/// the wrong person, and raising the number is not the fix.
#[test]
fn an_untrusted_signature_is_not_tolerated_at_any_allowance() {
    let mut fixture = Fixture::new();
    fixture.allow(50, 30);
    fixture.sign_everything();
    assert!(fixture.verify().is_ok(), "the trusted key signed the policy and Widget");

    // One new declaration, signed by somebody the repository does not trust.
    // Signing only ever adds what is missing, so this covers `Gadget` alone.
    fixture.set_nodes(&structs(&["Widget", "Gadget"]));
    fixture.sign_everything_as_a_stranger();

    let err = fixture.expect_failure();
    assert_eq!(
        err.code,
        ErrorCode::SurfaceMismatch,
        "an allowance of 50 must not absorb one untrusted signature"
    );
    assert!(err.message.contains("no allowance covers"), "{}", err.message);
    assert!(err.message.contains("not trusted"), "{}", err.message);
}

// ---------------------------------------------------------------------------
// 6. Debt is visible on a passing run
// ---------------------------------------------------------------------------

/// The number is reported even when nothing is owed, so the ceiling is on the
/// output of every run rather than only the one where it binds.
#[test]
fn a_clean_run_still_reports_the_allowance() {
    let mut fixture = Fixture::new();
    fixture.allow(5, 14);
    fixture.sign_everything();

    let outcome = fixture.verify().expect("everything is signed");
    assert_eq!(outcome.allowance, 5);
    assert_eq!(outcome.allowance_expires_in_days, Some(14));
    assert!(outcome.tolerated.is_empty());
}

/// A declaration that was signed and then edited is a backlog item like any
/// other: the allowance covers it, and the outcome says which kind of debt it
/// is rather than lumping it in with code nobody has ever read.
#[test]
fn an_edited_declaration_is_tolerable_and_says_why() {
    let mut fixture = Fixture::new();
    fixture.allow(1, 30);
    fixture.sign_everything();

    // Same symbol, different declaration: a field renders inside its struct, so
    // adding one rewrites `Widget`'s declaration without adding a review item.
    let mut edited = structs(&["Widget"]);
    edited.push(field("rust::pkg:demo/struct:Widget/field:size", "usize"));
    fixture.set_nodes(&edited);

    let outcome = fixture.verify().expect("one edited declaration under an allowance of one");
    assert_eq!(outcome.tolerated.len(), 1);
    assert_eq!(outcome.tolerated[0].reason, UnapprovedReason::DeclarationChanged);
}
