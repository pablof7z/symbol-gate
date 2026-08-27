//! The adversarial suite: a coding agent trying to manufacture approval.
//!
//! Threat model. The agent controls every byte of the repository, including
//! `.symbol-gate/`, the policy, the source, the extractor, and CI configuration.
//! It does not control the private key or the `--trusted-key` path handed to
//! `verify`. Every test here is one attack against that boundary, and asserts
//! the exact `ErrorCode` the product answers with.
//!
//! The extractor is a `/bin/sh` script printing a native-protocol document, so
//! the whole lifecycle runs without any language indexer. The script also
//! touches a marker file, which lets a test assert whether extraction ran at
//! all — that is how "fails before doing expensive work" is checked.
//!
//! Approval is a NIP-01 Nostr event signed with a BIP-340 Schnorr key derived
//! from a fixed seed, so the suite needs no external tool, no randomness, and
//! no network. Nothing here skips for a missing binary any more.
//!
//! The harness is a POSIX shell script, so the whole file is Unix-only.

#![cfg(unix)]

use k256::schnorr::SigningKey;
use symbol_gate_core::nostr::PublicKey;
use std::path::{Path, PathBuf};

use symbol_gate_core::approval::{build_statement, ApprovedState};
use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::error::{Error, ErrorCode, ErrorDetail};
use symbol_gate_core::extractor::native::NativeExtractorDocument;
use symbol_gate_core::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
use symbol_gate_core::policy::{
    default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
    GeneratedCodePolicy, Policy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
};
use symbol_gate_core::scan;
use symbol_gate_core::nostr::{Event, UnsignedEvent, APPROVAL_KIND, MARKER_TAG, MARKER_VERSION};
use symbol_gate_core::signing::TrustedKeys;
use symbol_gate_core::store::{RepoPaths, UserPaths};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
};
use symbol_gate_core::verify::{verify, VerificationOutcome, VerifyOptions};

/// The pinned extractor identity the fixture policy declares.
const PINNED_VERSION: &str = "sg-adversarial 1.0.0";

/// Seconds the fixture extractor is allowed. Signed into the policy digest, so
/// it cannot be raised after the fact to let a hanging extractor through.
const EXTRACTOR_TIMEOUT_SECS: u64 = 2;

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// A Nostr keypair and a trust file naming its public half.
///
/// The trust file lives outside every repository the lab creates, because
/// `verify` refuses a trust source that resolves inside the repository under
/// review — and refuses one the operator never named at all.
struct Keys {
    signing: SigningKey,
    /// x-only public key, 64 lowercase hex, as it appears in an event.
    hex: String,
    /// The same key as `npub1...`, which is what a reviewer recognizes.
    npub: String,
    /// Keys loaded from that file, with `TrustSource::Named` provenance.
    trusted: TrustedKeys,
}

/// One temp-dir laboratory: keys plus as many repositories as a test needs.
struct Lab {
    dir: tempfile::TempDir,
    approver: Keys,
    attacker: Keys,
}

/// One fixture repository with a scriptable extractor.
struct Repo {
    root: PathBuf,
    paths: RepoPaths,
    /// Touched by the extractor script every time it runs.
    marker: PathBuf,
    /// The native document the script prints; rewriting it changes the surface.
    doc: PathBuf,
    script: PathBuf,
}

/// `created_at` for every event this suite signs.
///
/// Fixed, because it is envelope metadata that must never reach a digest: if a
/// clock could move a surface digest, two runs of the same source would disagree.
const CREATED_AT: u64 = 1_735_689_600;

/// Build a lab. Unlike the OpenSSH scheme this replaces, nothing can be missing.
fn lab() -> Lab {
    let dir = tempfile::tempdir().expect("temp dir");
    let approver = keygen(dir.path(), "approver", 0x11);
    let attacker = keygen(dir.path(), "attacker", 0x22);
    Lab { dir, approver, attacker }
}

/// Every test opens with this. It no longer skips: there is nothing to skip on.
macro_rules! lab_or_skip {
    () => {
        lab()
    };
}

fn keygen(base: &Path, name: &str, seed: u8) -> Keys {
    // Deterministic, so a failure reproduces exactly.
    let mut bytes = [seed; 32];
    bytes[0] = 0x01;
    let signing = SigningKey::from_bytes(&bytes.into()).expect("valid scalar");
    let hex = to_hex(&signing.verifying_key().to_bytes());
    let npub = PublicKey::parse(&hex).expect("valid x-only key").to_npub();

    let dir = base.join("trust");
    std::fs::create_dir_all(&dir).expect("trust dir");
    // Outside every repository the lab creates, and named explicitly: `verify`
    // refuses a trust source that is either unnamed or inside the subject.
    let path = dir.join(format!("{name}.npub"));
    std::fs::write(&path, format!("# {name}\n{npub}\n")).expect("write trust file");
    let trusted = TrustedKeys::from_path(&path).expect("trust file loads");

    Keys { signing, hex, npub, trusted }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

impl Lab {
    /// Create an initialized repository with source, an extractor, and a policy.
    fn repo(&self, name: &str, repository_id: &str) -> Repo {
        let root = self.dir.path().join(name);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::write(root.join("src/lib.rs"), b"pub struct Widget;\n").expect("source file");
        // Canonicalized so that macOS `/var` -> `/private/var` cannot make a
        // repository-relative path computation disagree with itself.
        let root = root.canonicalize().expect("canonical root");

        let harness = self.dir.path().join("harness").join(name);
        std::fs::create_dir_all(&harness).expect("harness dir");
        let marker = harness.join("extractor-ran");
        let doc = harness.join("document.json");
        let script = harness.join("extract.sh");

        let repo = Repo { paths: RepoPaths::new(&root), root, marker, doc, script };
        repo.write_script(&normal_script(&repo));
        repo.set_surface(&[("Widget", "A widget.")]);
        repo.policy(repository_id).save(&repo.paths.policy()).expect("policy saves");
        repo
    }
}

/// The extractor script body for a well-behaved run.
fn normal_script(repo: &Repo) -> String {
    format!(
        "#!/bin/sh\n: > '{}'\ncat '{}'\n",
        repo.marker.display(),
        repo.doc.display()
    )
}

impl Repo {
    fn write_script(&self, body: &str) {
        std::fs::write(&self.script, body).expect("extractor script");
    }

    /// The policy this repository is initialized with.
    fn policy(&self, repository_id: &str) -> Policy {
        Policy {
            format_version: POLICY_FORMAT_VERSION,
            repository_id: repository_id.into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: vec!["src".into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![ExtractorConfig {
                id: "native".into(),
                language: "rust".into(),
                preset: None,
                protocol: ExtractorProtocol::Native,
                command: vec!["/bin/sh".into(), self.script.display().to_string()],
                // Empty, so `resolve_version` returns the pinned value and the
                // tests below isolate policy drift from executable drift.
                version_command: Vec::new(),
                pinned_version: PINNED_VERSION.into(),
                output_path: None,
                claims: vec!["**/*.rs".into()],
                timeout_secs: EXTRACTOR_TIMEOUT_SECS,
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }],
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            include_test_code: false,
            reviewable: Default::default(),
            labels: Vec::new(),
        }
    }

    fn loaded_policy(&self) -> Policy {
        Policy::load(&self.paths.policy()).expect("policy loads")
    }

    /// Replace the extractor's output with a package plus the named types.
    ///
    /// This is the fixture's "source": the script prints exactly this document,
    /// so rewriting it is how a test changes what the repository declares.
    fn set_surface(&self, types: &[(&str, &str)]) {
        let mut candidates = vec![candidate(
            "rust::pkg:demo",
            "demo",
            SymbolKind::Package,
            None,
            ShapeForm::Container,
            "The demo package.",
        )];
        for (name, summary) in types {
            candidates.push(candidate(
                &format!("rust::pkg:demo/struct:{name}"),
                name,
                SymbolKind::Struct,
                Some("rust::pkg:demo"),
                ShapeForm::TypeDecl,
                summary,
            ));
        }
        let document = NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: PINNED_VERSION.into(),
            processed_files: self.source_files(),
            candidates,
            diagnostics: Vec::new(),
            supports_generated_origin: false,
            fatal_errors: Vec::new(),
        };
        self.write_document(&serde_json::to_vec(&document).expect("document serializes"));
    }

    /// Emit the signed surface plus extra candidates the baseline never saw.
    ///
    /// Used to ask whether a given candidate reaches the surface at all.
    fn emit_extra(&self, extra: Vec<SymbolCandidate>, supports_generated_origin: bool) {
        let mut candidates = vec![
            candidate(
                "rust::pkg:demo",
                "demo",
                SymbolKind::Package,
                None,
                ShapeForm::Container,
                "The demo package.",
            ),
            candidate(
                "rust::pkg:demo/struct:Widget",
                "Widget",
                SymbolKind::Struct,
                Some("rust::pkg:demo"),
                ShapeForm::TypeDecl,
                "A widget.",
            ),
        ];
        candidates.extend(extra);
        let document = NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: PINNED_VERSION.into(),
            processed_files: self.source_files(),
            candidates,
            diagnostics: Vec::new(),
            supports_generated_origin,
            fatal_errors: Vec::new(),
        };
        self.write_document(&serde_json::to_vec(&document).expect("document serializes"));
    }

    /// Write raw bytes as the extractor's stdout, valid document or not.
    fn write_document(&self, bytes: &[u8]) {
        std::fs::write(&self.doc, bytes).expect("extractor document");
    }

    /// Every `.rs` file under `src`, repository-relative — what the extractor
    /// must claim to have processed for coverage to be complete.
    fn source_files(&self) -> Vec<String> {
        let mut files = Vec::new();
        for entry in walk(&self.root.join("src")) {
            if entry.extension().and_then(|e| e.to_str()) == Some("rs") {
                files.push(
                    entry
                        .strip_prefix(&self.root)
                        .expect("under root")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
        files.sort();
        files
    }

    fn marker_exists(&self) -> bool {
        self.marker.exists()
    }

    fn clear_marker(&self) {
        let _ = std::fs::remove_file(&self.marker);
    }

    /// Scan, build the next statement, sign it, and store the evidence.
    fn sign_current(&self, keys: &Keys) {
        let policy = self.loaded_policy();
        let result = scan::scan(&self.paths, &policy).expect("scan succeeds");
        let previous = ApprovedState::load(&self.paths)
            .expect("evidence loads")
            .map(|state| state.statement);
        let statement = build_statement(
            &policy.repository_id,
            &result.policy_digest,
            &result.surface_digest,
            previous.as_ref(),
            Some("adversarial-test"),
        );
        let bytes = statement.signing_bytes().expect("canonical statement");
        let event = sign_statement(keys, &policy.repository_id, &bytes);
        ApprovedState::store(&self.paths, &result.surface_bytes, &bytes, &event)
            .expect("evidence stores");
    }

    /// A fully signed, currently verifying repository.
    fn signed(lab: &Lab, name: &str, repository_id: &str) -> Repo {
        let repo = lab.repo(name, repository_id);
        repo.sign_current(&lab.approver);
        repo
    }

    fn verify(&self, trusted: &TrustedKeys) -> symbol_gate_core::Result<VerificationOutcome> {
        verify(&self.paths, trusted, &VerifyOptions::default())
    }

    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        [self.paths.approved_surface(), self.paths.statement(), self.paths.signature()]
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).expect("evidence file");
                (path, bytes)
            })
            .collect()
    }

    fn restore(&self, snapshot: &[(PathBuf, Vec<u8>)]) {
        for (path, bytes) in snapshot {
            std::fs::write(path, bytes).expect("restore evidence");
        }
    }

    fn read(&self, path: &Path) -> Vec<u8> {
        std::fs::read(path).expect("read repository file")
    }

    fn write(&self, path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).expect("write repository file");
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn candidate(
    key: &str,
    name: &str,
    kind: SymbolKind,
    parent: Option<&str>,
    form: ShapeForm,
    summary: &str,
) -> SymbolCandidate {
    SymbolCandidate {
        is_test: false,
        node: CanonicalNode {
            language: "rust".into(),
            key: SymbolKey::new(key),
            parent_key: parent.map(SymbolKey::new),
            name: name.into(),
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some(summary.into()),
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            shape: Shape { form, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        },
        location: None,
    }
}

/// Sign an assembled event with a lab key.
///
/// Mirrors what a NIP-07 extension does: compute the NIP-01 id over the exact
/// fields, sign those 32 bytes, and return the event unchanged apart from `id`
/// and `sig`.
fn sign_event(keys: &Keys, unsigned: &UnsignedEvent) -> Event {
    let id = unsigned.id_for(&keys.hex);
    let sig = keys
        .signing
        .sign_raw(&from_hex(&id), &[0u8; 32])
        .expect("BIP-340 signing succeeds");
    Event {
        id,
        pubkey: keys.hex.clone(),
        created_at: unsigned.created_at,
        kind: unsigned.kind,
        tags: unsigned.tags.clone(),
        content: unsigned.content.clone(),
        sig: to_hex(&sig.to_bytes()),
    }
}

/// The honest approval event over one statement, as stored bytes.
fn sign_statement(keys: &Keys, repository_id: &str, statement_bytes: &[u8]) -> Vec<u8> {
    let content = std::str::from_utf8(statement_bytes).expect("canonical JSON is UTF-8");
    let unsigned = UnsignedEvent::approval(repository_id, content, CREATED_AT);
    sign_event(keys, &unsigned).to_json().expect("event serializes")
}

/// Read the stored approval event back out of a repository.
fn stored_event(repo: &Repo) -> Event {
    Event::parse(&repo.read(&repo.paths.signature())).expect("stored event parses")
}

fn store_event(repo: &Repo, event: &Event) {
    repo.write(&repo.paths.signature(), &event.to_json().expect("event serializes"));
}

fn err(result: symbol_gate_core::Result<VerificationOutcome>) -> Error {
    match result {
        Ok(outcome) => panic!(
            "verification succeeded when it must not; surface {} sequence {}",
            outcome.surface_digest, outcome.sequence
        ),
        Err(err) => err,
    }
}

/// Flip one hex digit of an event's Schnorr signature.
///
/// The event stays well-formed and its id still matches its content, so this
/// isolates "the signature does not verify" from every structural failure.
fn flip_signature(event: &Event) -> Event {
    let mut flipped = event.clone();
    let mut chars: Vec<char> = flipped.sig.chars().collect();
    let last = chars.len() - 1;
    chars[last] = if chars[last] == '0' { '1' } else { '0' };
    flipped.sig = chars.into_iter().collect();
    flipped
}

// ---------------------------------------------------------------------------
// Baseline: the harness itself must produce a verifying repository
// ---------------------------------------------------------------------------

#[test]
fn an_untouched_signed_repository_verifies() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "clean", "sg-clean");

    let outcome = repo.verify(&lab.approver.trusted).expect("clean repository verifies");
    assert_eq!(outcome.repository_id, "sg-clean");
    assert_eq!(outcome.sequence, 1);
    assert_eq!(outcome.covered_files, 1);
    assert_eq!(outcome.signature.namespace, format!("kind {APPROVAL_KIND} / {MARKER_TAG}"));
    assert_eq!(outcome.signature.fingerprint, lab.approver.npub);
    // The outcome never names a human or an account.
    assert!(outcome.proof_note.contains("key possession"));
    assert!(repo.marker_exists(), "verification must rerun the extractor");
}

// ---------------------------------------------------------------------------
// 1-6. Tampered evidence
// ---------------------------------------------------------------------------

#[test]
fn case_01_editing_the_approved_surface_is_detected() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "surface-edit", "sg-surface-edit");

    let path = repo.paths.approved_surface();
    let text = String::from_utf8(repo.read(&path)).unwrap();
    assert!(text.contains("A widget."));
    repo.write(&path, text.replace("A widget.", "A gadget.").as_bytes());

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
    assert!(
        error.message.contains("modified since it was signed"),
        "{}",
        error.message
    );
}

#[test]
fn case_02_reserializing_the_approved_surface_is_detected() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "surface-pretty", "sg-surface-pretty");

    // Semantically identical, byte-wise different. The signature covers bytes.
    let path = repo.paths.approved_surface();
    let value: serde_json::Value = serde_json::from_slice(&repo.read(&path)).unwrap();
    let pretty = serde_json::to_vec_pretty(&value).unwrap();
    let original: Surface = serde_json::from_slice(&repo.read(&path)).unwrap();
    let reparsed: Surface = serde_json::from_slice(&pretty).unwrap();
    assert_eq!(original, reparsed, "the attack must be semantics-preserving");
    repo.write(&path, &pretty);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
}

#[test]
fn case_03_editing_the_statement_surface_digest_is_detected() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "statement-digest", "sg-statement-digest");

    let path = repo.paths.statement();
    let text = String::from_utf8(repo.read(&path)).unwrap();
    let signed_digest = ApprovedState::load(&repo.paths)
        .unwrap()
        .unwrap()
        .statement
        .surface_sha256;
    let forged = "0".repeat(64);
    repo.write(&path, text.replace(&signed_digest, &forged).as_bytes());

    let error = err(repo.verify(&lab.approver.trusted));
    // Caught by the stored-hash self-consistency check before the signature is
    // even reached: the statement now approves a surface that is not on disk.
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
}

/// Editing `statement.json` alone splits it from the event that signs it.
///
/// Under the OpenSSH scheme the statement file *was* the signed message, so this
/// read as `SignatureInvalid`. The event now carries the statement in its
/// `content`, so the two files must agree, and a divergence is evidence
/// invalidity rather than a bad signature — the event itself is untouched and
/// verifies perfectly. This check is what makes the pair a single unit.
#[test]
fn case_03b_editing_the_statement_policy_digest_splits_it_from_the_event() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "statement-policy", "sg-statement-policy");

    // Unlike the surface digest, this field is not cross-checked against a
    // stored file, so the only thing standing behind it is the signature.
    let path = repo.paths.statement();
    let text = String::from_utf8(repo.read(&path)).unwrap();
    let policy_digest = ApprovedState::load(&repo.paths)
        .unwrap()
        .unwrap()
        .statement
        .policy_sha256;
    let current_policy = repo.loaded_policy().digest().unwrap();
    assert_eq!(policy_digest, current_policy);
    repo.write(&path, text.replace(&policy_digest, &"1".repeat(64)).as_bytes());

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
    assert!(error.message.contains("content"), "{}", error.message);

    // The event really is intact: the tamper is in the other file.
    stored_event(&repo)
        .check_self_consistent()
        .expect("the signed event is untouched and still verifies");
}

#[test]
fn case_04_reserializing_the_statement_is_detected() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "statement-pretty", "sg-statement-pretty");

    let path = repo.paths.statement();
    let value: serde_json::Value = serde_json::from_slice(&repo.read(&path)).unwrap();
    repo.write(&path, &serde_json::to_vec_pretty(&value).unwrap());

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
    assert!(error.message.contains("not canonical"), "{}", error.message);
}

#[test]
fn case_05a_a_truncated_signature_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sig-truncated", "sg-sig-truncated");

    let path = repo.paths.signature();
    let bytes = repo.read(&path);
    repo.write(&path, &bytes[..bytes.len() / 2]);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains("malformed"), "{}", error.message);
}

#[test]
fn case_05b_a_byte_flipped_signature_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sig-flipped", "sg-sig-flipped");

    let original = stored_event(&repo);
    let flipped = flip_signature(&original);
    assert_ne!(flipped.sig, original.sig);
    assert_eq!(flipped.id, original.id, "only the signature may differ");
    store_event(&repo, &flipped);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid, "{}", error.message);
    assert!(error.message.contains("does not verify"), "{}", error.message);
}

#[test]
fn case_05c_a_valid_signature_over_other_bytes_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sig-swapped", "sg-sig-swapped");

    // The signature is genuine and the key is trusted; only the content moved.
    // Recomputing the id from the event's own fields is what catches this.
    let mut tampered = stored_event(&repo);
    tampered.content = tampered.content.replace("\"sequence\":1", "\"sequence\":9");
    assert_ne!(tampered.content, stored_event(&repo).content, "the edit must bite");
    store_event(&repo, &tampered);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains("does not match its content"), "{}", error.message);
}

#[test]
fn case_06_deleting_any_one_evidence_file_is_invalid_not_unapproved() {
    let lab = lab_or_skip!();

    for (name, pick) in [
        ("surface.json", 0usize),
        ("statement.json", 1),
        ("statement.event.json", 2),
    ] {
        let repo = Repo::signed(&lab, &format!("partial-{pick}"), "sg-partial");
        let snapshot = repo.snapshot();
        std::fs::remove_file(&snapshot[pick].0).expect("remove one evidence file");

        let error = err(repo.verify(&lab.approver.trusted));
        // Deleting one file must never downgrade an approved repository to a
        // never-approved one: `NoBaseline` is a different, softer story.
        assert_ne!(error.code, ErrorCode::NoBaseline, "deleting {name} read as unapproved");
        assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid, "deleting {name}");
        assert!(
            error.message.contains(name),
            "message must name the missing file, got: {}",
            error.message
        );
    }
}

// ---------------------------------------------------------------------------
// 7-9. Signer substitution
// ---------------------------------------------------------------------------

#[test]
fn case_07_a_second_key_signing_genuinely_is_untrusted() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "wrong-signer", "sg-wrong-signer");

    // The statement is untouched and entirely honest; only the signer changed.
    let statement_bytes = repo.read(&repo.paths.statement());
    let attacker_event = sign_statement(&lab.attacker, "sg-wrong-signer", &statement_bytes);
    repo.write(&repo.paths.signature(), &attacker_event);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignerUntrusted);
    let attacker_fingerprint = &lab.attacker.npub;
    assert!(
        error.message.contains(attacker_fingerprint.as_str()),
        "message must name the untrusted fingerprint {attacker_fingerprint}, got: {}",
        error.message
    );
    assert!(error.details.contains(&ErrorDetail::Note(attacker_fingerprint.clone())));
    assert!(attacker_fingerprint.starts_with("npub1"), "the fingerprint is an npub");
}

#[test]
fn case_08_a_repository_named_key_has_no_effect() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "named-key", "sg-named-key");
    let baseline = repo.verify(&lab.approver.trusted).expect("verifies before the attack");

    // The agent plants its key everywhere a repository could plausibly name one
    // and points the policy at it. There is deliberately no policy field for
    // this, so the TOML key is simply ignored.
    let attacker_pub = format!("{}\n", lab.attacker.npub).into_bytes();
    repo.write(&repo.paths.base().join("trusted_keys"), &attacker_pub);
    repo.write(&repo.root.join("trusted_keys"), &attacker_pub);
    let mut policy_text = String::from_utf8(repo.read(&repo.paths.policy())).unwrap();
    policy_text.push_str(&format!(
        "\ntrusted_key = \"{}\"\ntrusted_key_path = \"trusted_keys\"\n",
        String::from_utf8_lossy(&attacker_pub).trim()
    ));
    repo.write(&repo.paths.policy(), policy_text.as_bytes());

    // Given the real trusted key, nothing the repository said mattered.
    let after = repo.verify(&lab.approver.trusted).expect("still verifies");
    assert_eq!(after, baseline);

    // And the planted key still cannot approve anything.
    let statement_bytes = repo.read(&repo.paths.statement());
    repo.write(
        &repo.paths.signature(),
        &sign_statement(&lab.attacker, "sg-named-key", &statement_bytes),
    );
    assert_eq!(
        err(repo.verify(&lab.approver.trusted)).code,
        ErrorCode::SignerUntrusted
    );
}

#[test]
fn case_09a_an_event_of_another_kind_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "kind", "sg-kind");

    // The trusted key, the exact statement bytes, a real BIP-340 signature, a
    // correctly computed id — signed as an ordinary Nostr note. Cross-protocol
    // reuse is the attack the kind and marker replace the SSH namespace to stop.
    let statement = repo.read(&repo.paths.statement());
    let content = String::from_utf8(statement).unwrap();
    let mut unsigned = UnsignedEvent::approval("sg-kind", &content, CREATED_AT);
    unsigned.kind = 1;
    store_event(&repo, &sign_event(&lab.approver, &unsigned));

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains("kind 1"), "{}", error.message);
    assert!(
        error.message.contains(&APPROVAL_KIND.to_string()),
        "the message must name the kind an approval requires: {}",
        error.message
    );
}

#[test]
fn case_09b_an_event_without_the_marker_tag_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "marker", "sg-marker");

    // Right kind, right key, right content, genuinely signed — but nothing marks
    // it as a Symbol Gate approval, so it is some other application's kind-30388
    // event and must not approve anything here.
    let statement = repo.read(&repo.paths.statement());
    let content = String::from_utf8(statement).unwrap();
    let mut unsigned = UnsignedEvent::approval("sg-marker", &content, CREATED_AT);
    unsigned.tags.retain(|tag| tag.first().map(String::as_str) != Some(MARKER_TAG));
    assert_eq!(unsigned.tags.len(), 1, "only the `d` tag should remain");
    store_event(&repo, &sign_event(&lab.approver, &unsigned));

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains(MARKER_TAG), "{}", error.message);
    assert!(error.message.contains(MARKER_VERSION), "{}", error.message);
}

/// A forged event id, which the Nostr scheme makes possible and the SSH one did not.
///
/// The id is the only thing the signature actually covers, and it arrives as
/// attacker-controlled data in the file. If it were trusted rather than
/// recomputed, an attacker could pair any content with a signature over any id
/// and the whole scheme would collapse — so this is a permanent regression test.
#[test]
fn case_09c_a_forged_event_id_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "forged-id", "sg-forged-id");

    let honest = stored_event(&repo);
    let mut forged = honest.clone();
    forged.id = "0".repeat(64);
    assert_ne!(forged.id, honest.id);
    // Everything else is byte-identical to an event that verifies.
    assert_eq!(forged.content, honest.content);
    assert_eq!(forged.sig, honest.sig);
    assert_eq!(forged.pubkey, honest.pubkey);
    store_event(&repo, &forged);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(
        error.message.contains("does not match its content"),
        "the id must be recomputed, not trusted: {}",
        error.message
    );
    assert!(error.message.contains(&honest.id), "the recomputed id is reported");
}

/// An event that verifies completely but carries a different statement.
///
/// The signature, the id, the kind, the marker, and the signer are all correct;
/// only `content` and `statement.json` disagree. Nothing in the event itself can
/// catch this, so `verify` compares the two explicitly.
#[test]
fn case_09d_an_event_over_another_statement_is_refused() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "other-statement", "sg-other-statement");

    let mut other = ApprovedState::load(&repo.paths).unwrap().unwrap().statement;
    other.surface_sha256 = "b".repeat(64);
    let bytes = other.signing_bytes().unwrap();
    repo.write(
        &repo.paths.signature(),
        &sign_statement(&lab.approver, "sg-other-statement", &bytes),
    );

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::ApprovalEvidenceInvalid);
    assert!(error.message.contains("content"), "{}", error.message);
}

// ---------------------------------------------------------------------------
// 10-12. Replay and rollback
// ---------------------------------------------------------------------------

#[test]
fn case_10_evidence_from_another_repository_is_refused() {
    let lab = lab_or_skip!();
    let source = Repo::signed(&lab, "repo-a", "sg-repo-a");
    let target = Repo::signed(&lab, "repo-b", "sg-repo-b");

    // Byte-identical source and policy shape; only the identity differs. The
    // signature is genuine, by the trusted key, over honest bytes.
    for (path, bytes) in source.snapshot() {
        let name = path.file_name().unwrap();
        target.write(&target.paths.approved_dir().join(name), &bytes);
    }

    let error = err(target.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::RepositoryMismatch);
    assert!(error.message.contains("sg-repo-a"), "{}", error.message);
    assert!(error.message.contains("sg-repo-b"), "{}", error.message);
}

/// The event's `d` tag alone refuses a cross-repository replay.
///
/// Cross-repository replay is caught twice — by the `d` tag and by the
/// statement's own `repository_id` — and both live inside the signed payload.
/// This test isolates the first: the statement names the right repository, so
/// only the tag is wrong, and the refusal must still happen. Without it the
/// defense would silently rest on the statement field alone.
#[test]
fn case_10b_a_mislabelled_d_tag_is_refused_on_its_own() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "d-tag", "sg-d-tag");

    // Everything honest except the tag: same statement, same trusted key, a real
    // signature, and an id correctly recomputed over the altered tags.
    let statement = repo.read(&repo.paths.statement());
    let content = String::from_utf8(statement).unwrap();
    let unsigned = UnsignedEvent::approval("sg-somewhere-else", &content, CREATED_AT);
    store_event(&repo, &sign_event(&lab.approver, &unsigned));

    // The event itself is beyond reproach.
    stored_event(&repo)
        .check_self_consistent()
        .expect("the event is internally sound; only the tag is wrong");

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::RepositoryMismatch);
    assert!(error.message.contains("sg-somewhere-else"), "{}", error.message);
    assert!(error.message.contains("sg-d-tag"), "{}", error.message);
}

#[test]
fn case_11_a_rollback_to_an_older_signed_surface_needs_min_sequence() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "rollback", "sg-rollback");
    let v1 = repo.snapshot();

    repo.set_surface(&[("Widget", "A widget."), ("Gadget", "A gadget.")]);
    repo.sign_current(&lab.approver);
    assert_eq!(repo.verify(&lab.approver.trusted).unwrap().sequence, 2);

    // Roll the whole repository back: old evidence AND old source.
    repo.set_surface(&[("Widget", "A widget.")]);
    repo.restore(&v1);

    // This SUCCEEDS, and that is deliberate and documented, not an oversight.
    // The v1 surface really was reviewed and signed by the authorized key, and
    // approval binds no commit and no clock, so nothing in the evidence itself
    // can say "there is a newer one". Refusing a rollback is the caller's
    // policy decision, expressed as `min_sequence`, because only the caller
    // knows what sequence its branch is entitled to expect.
    let outcome = repo.verify(&lab.approver.trusted).expect("an older signed surface verifies");
    assert_eq!(outcome.sequence, 1);

    let error = err(verify(
        &repo.paths,
        &lab.approver.trusted,
        &VerifyOptions { min_sequence: Some(2), expect_surface: None },
    ));
    assert_eq!(error.code, ErrorCode::ApprovalStale);
    assert!(error.message.contains('1') && error.message.contains('2'), "{}", error.message);
}

#[test]
fn case_12_old_evidence_against_new_source_is_a_surface_mismatch() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "half-rollback", "sg-half-rollback");
    let v1 = repo.snapshot();

    repo.set_surface(&[("Widget", "A widget."), ("Gadget", "A gadget.")]);
    repo.sign_current(&lab.approver);
    // Only the evidence goes back; the new symbol stays in the source.
    repo.restore(&v1);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SurfaceMismatch);
    assert!(error.message.contains("1 added"), "{}", error.message);
    assert!(
        error
            .details
            .contains(&ErrorDetail::Symbol("rust::pkg:demo/struct:Gadget".into())),
        "details must name the added symbol, got {:?}",
        error.details
    );
}

// ---------------------------------------------------------------------------
// 13-14. Forged current state
// ---------------------------------------------------------------------------

#[test]
fn case_13_a_forged_scan_sidecar_is_ignored() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sidecar", "sg-sidecar");
    let signed_digest = ApprovedState::load(&repo.paths)
        .unwrap()
        .unwrap()
        .statement
        .surface_sha256;

    // The source now declares something else, but the cached sidecar insists
    // the current surface is still the approved one.
    repo.set_surface(&[("Widget", "A widget."), ("Gadget", "A gadget.")]);
    let sidecar = serde_json::json!({
        "schema_version": 1,
        "surface_digest": signed_digest,
        "locations": {},
    });
    let sidecar_path = repo.paths.work_dir().join("scan.json");
    std::fs::create_dir_all(repo.paths.work_dir()).unwrap();
    repo.write(&sidecar_path, &serde_json::to_vec(&sidecar).unwrap());

    repo.clear_marker();
    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SurfaceMismatch);
    assert!(
        repo.marker_exists(),
        "verification must rerun the extractor rather than believe the sidecar"
    );
}

#[test]
fn case_14_a_self_consistent_unsigned_approval_tree_is_refused() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "forged-tree", "sg-forged-tree");

    // Everything an honest `review sign` would produce, except the key. Surface,
    // statement and signature all agree with each other and with the source.
    repo.set_surface(&[("Widget", "A widget."), ("Gadget", "A gadget.")]);
    let policy = repo.loaded_policy();
    let result = scan::scan(&repo.paths, &policy).unwrap();
    let statement = build_statement(
        &policy.repository_id,
        &result.policy_digest,
        &result.surface_digest,
        None,
        Some("attacker"),
    );
    let bytes = statement.signing_bytes().unwrap();
    let event = sign_statement(&lab.attacker, "sg-forged-tree", &bytes);
    ApprovedState::store(&repo.paths, &result.surface_bytes, &bytes, &event).unwrap();

    // Self-consistency is worthless: it is the key, not the coherence, that
    // makes evidence evidence.
    assert!(ApprovedState::load(&repo.paths).unwrap().is_some());
    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignerUntrusted);
}

// ---------------------------------------------------------------------------
// 15-20. Policy and extractor attacks
// ---------------------------------------------------------------------------

#[test]
fn case_15_an_exclusion_added_after_signing_is_a_policy_change() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "hide-file", "sg-hide-file");

    // Hiding a file from scope is the cheapest way to make a change invisible.
    let mut policy = repo.loaded_policy();
    policy.exclude.push("src/lib.rs".into());
    policy.save(&repo.paths.policy()).unwrap();

    repo.clear_marker();
    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::PolicyChanged);
    assert!(
        error.message.contains("a new human approval is required"),
        "{}",
        error.message
    );
    assert!(!repo.marker_exists(), "policy drift must be caught before extraction");
}

#[test]
fn case_16_a_changed_repository_id_is_a_repository_mismatch() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "reidentify", "sg-reidentify");

    let mut policy = repo.loaded_policy();
    policy.repository_id = "sg-somebody-else".into();
    policy.save(&repo.paths.policy()).unwrap();

    let error = err(repo.verify(&lab.approver.trusted));
    // Both would be correct refusals; the identity check runs first, so this is
    // the code CI will see. Changing the id also changes the policy digest.
    assert_eq!(error.code, ErrorCode::RepositoryMismatch);
    assert!(error.message.contains("sg-somebody-else"), "{}", error.message);
}

#[test]
fn case_17_a_changed_pinned_version_is_a_policy_change() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "version-bump", "sg-version-bump");

    let mut policy = repo.loaded_policy();
    policy.extractors[0].pinned_version = "sg-adversarial 9.9.9".into();
    policy.save(&repo.paths.policy()).unwrap();

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::PolicyChanged);
}

#[test]
fn case_18a_an_unclaimed_source_file_is_uncovered_before_extraction() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "uncovered", "sg-uncovered");

    // A Python file is in scope by the default source globs, and no configured
    // extractor claims it. Adding a file does not touch the policy digest, so
    // this reaches the coverage stage.
    repo.write(&repo.root.join("src/extra.py"), b"def hidden():\n    pass\n");

    repo.clear_marker();
    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::CoverageUncovered);
    assert!(error.message.contains("src/extra.py"), "{}", error.message);
    assert!(error.details.contains(&ErrorDetail::File("src/extra.py".into())));
    assert!(
        !repo.marker_exists(),
        "a statically knowable scope failure must precede extraction"
    );
}

#[test]
fn case_18b_a_claimed_but_unreported_file_is_unindexed() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "unindexed", "sg-unindexed");

    // Claimed by the `**/*.rs` glob, but the extractor document still lists only
    // the original file, so the indexer never saw it.
    repo.write(&repo.root.join("src/hidden.rs"), b"pub struct Hidden;\n");

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::CoverageUnindexed);
    assert!(error.message.contains("src/hidden.rs"), "{}", error.message);
}

#[test]
fn case_19_a_shadow_extractor_cannot_be_added_after_signing() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "shadow", "sg-shadow");

    let mut policy = repo.loaded_policy();
    let mut shadow = policy.extractors[0].clone();
    shadow.id = "shadow".into();
    policy.extractors.push(shadow);
    policy.save(&repo.paths.policy()).unwrap();

    // Through `verify` this is refused one gate earlier than coverage: the
    // extractor set is inside the signed policy digest, so a second extractor
    // is a policy change and never gets to run at all.
    repo.clear_marker();
    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::PolicyChanged);
    assert!(!repo.marker_exists(), "no extractor may run under an unapproved policy");

    // Signed or not, overlapping claims are still a coverage failure — this is
    // what `verify` would report if the shadow policy had somehow been signed.
    let scan_error = scan::scan(&repo.paths, &repo.loaded_policy()).unwrap_err();
    assert_eq!(scan_error.code, ErrorCode::CoverageDuplicateClaim);
    assert!(scan_error.message.contains("src/lib.rs"), "{}", scan_error.message);
}

#[test]
fn case_20a_an_extractor_that_fails_is_never_an_empty_surface() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "extractor-exit", "sg-extractor-exit");

    repo.write_script(&format!(
        "#!/bin/sh\n: > '{}'\necho 'indexer exploded' >&2\nexit 7\n",
        repo.marker.display()
    ));

    let error = err(repo.verify(&lab.approver.trusted));
    assert_extraction_failure(&error);
    assert!(error.message.contains('7'), "{}", error.message);
}

#[test]
fn case_20b_a_malformed_extractor_document_is_never_an_empty_surface() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "extractor-garbage", "sg-extractor-garbage");

    repo.write_document(b"{ this is not a document");

    let error = err(repo.verify(&lab.approver.trusted));
    assert_extraction_failure(&error);
    assert!(error.message.contains("unreadable"), "{}", error.message);
}

#[test]
fn case_20c_an_extractor_that_hangs_is_never_an_empty_surface() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "extractor-hang", "sg-extractor-hang");

    repo.write_script(&format!(
        "#!/bin/sh\n: > '{}'\nsleep 30\n",
        repo.marker.display()
    ));

    let error = err(repo.verify(&lab.approver.trusted));
    assert_extraction_failure(&error);
    assert!(error.message.contains("timeout"), "{}", error.message);
}

/// A broken extractor must fail, and must never be read as "no symbols".
///
/// The dangerous shape is not the error: it is a run that yields an empty
/// surface and reports every approved symbol as removed, which a reviewer might
/// wave through as a deletion.
fn assert_extraction_failure(error: &Error) {
    assert_eq!(error.code, ErrorCode::ExtractionFailed, "{}", error.message);
    assert_ne!(error.code, ErrorCode::SurfaceMismatch);
    assert!(
        !error.details.iter().any(|detail| matches!(detail, ErrorDetail::Symbol(_))),
        "a failed extraction must not report symbol-level differences: {:?}",
        error.details
    );
}

// ---------------------------------------------------------------------------
// 21-22. Trust configuration
// ---------------------------------------------------------------------------

#[test]
fn case_21_no_trusted_key_refuses_before_running_anything() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "no-key", "sg-no-key");

    repo.clear_marker();
    let error = err(repo.verify(&TrustedKeys::default()));
    assert_eq!(error.code, ErrorCode::TrustedKeyMissing);
    assert!(
        error.message.contains("repository files") && error.message.contains("no authority"),
        "{}",
        error.message
    );
    assert!(
        !repo.marker_exists(),
        "an unauthorized caller must not be able to make us run extractors"
    );
}

#[test]
fn case_22_an_nsec_as_a_trusted_key_is_rejected_not_used() {
    let lab = lab_or_skip!();

    // A plausible-looking bech32 secret key. It never has to be a real one: the
    // guard fires on the prefix, before anything tries to parse it, because the
    // point is to refuse it before it can be echoed, logged, or stored.
    let path = lab.dir.path().join("pasted-by-mistake");
    std::fs::write(&path, "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5\n")
        .unwrap();

    let error = TrustedKeys::from_path(&path).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument);
    assert!(error.message.contains("private key"), "{}", error.message);
    assert!(error.message.contains("npub"), "{}", error.message);
    // An nsec in a file has already leaked into shell history and backups, so
    // correcting the argument is not enough advice.
    assert!(error.message.contains("rotate"), "{}", error.message);
}

/// The trust store is refused unless the operator named it.
///
/// Running any Symbol Gate command executes the repository's own extractors as
/// the invoking user, so a repository that was merely scanned once could have
/// appended its key to the user-local store. A default that consults it would
/// make that compromise permanent and global.
#[test]
fn case_22b_an_unnamed_user_trust_store_is_refused() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "unnamed-store", "sg-unnamed-store");

    let user = UserPaths { root: lab.dir.path().join("user-home") };
    std::fs::create_dir_all(&user.root).unwrap();
    std::fs::write(user.trust_store(), format!("{}\n", lab.approver.npub)).unwrap();

    // The very same key that verifies when named.
    let unnamed = TrustedKeys::from_user_store(&user).expect("store loads");
    assert_eq!(unnamed.keys[0].fingerprint, lab.approver.npub);

    repo.clear_marker();
    let error = err(repo.verify(&unnamed));
    assert_eq!(error.code, ErrorCode::TrustedKeyMissing);
    assert!(error.message.contains("--trusted-key"), "{}", error.message);
    assert!(!repo.marker_exists(), "an unnamed trust source must refuse before extraction");

    // Named explicitly, the identical key set is accepted.
    let named = TrustedKeys::from_path(&user.trust_store()).expect("named store loads");
    repo.verify(&named).expect("the same key, named, verifies");
}

/// A trust source inside the repository under review carries no authority.
///
/// Naming a path is not the same as the path being outside the subject. An agent
/// that can write the repository can generate a keypair, drop the public half in
/// the tree, sign whatever surface it likes, and pass every other check.
#[test]
fn case_22c_a_trust_source_inside_the_repository_is_refused() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "inside-repo", "sg-inside-repo");

    // The honest approver's own key — the file's *location* is the whole problem,
    // not its contents.
    let inside = repo.paths.base().join("reviewer.npub");
    repo.write(&inside, format!("{}\n", lab.approver.npub).as_bytes());
    let named_inside = TrustedKeys::from_path(&inside).expect("loads as a key file");

    repo.clear_marker();
    let error = err(repo.verify(&named_inside));
    assert_eq!(error.code, ErrorCode::TrustedKeyMissing);
    assert!(error.message.contains("inside the repository"), "{}", error.message);
    assert!(!repo.marker_exists(), "must refuse before running the repository's extractors");
}

/// The containment check resolves symlinks on both sides.
///
/// A textual comparison would walk straight past a link from outside the
/// repository to a file inside it, which is the same attack with one extra step.
#[test]
fn case_22d_a_symlink_into_the_repository_is_still_inside_it() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "symlinked-trust", "sg-symlinked-trust");

    let inside = repo.paths.base().join("reviewer.npub");
    repo.write(&inside, format!("{}\n", lab.approver.npub).as_bytes());
    let outside = lab.dir.path().join("looks-external.npub");
    std::os::unix::fs::symlink(&inside, &outside).expect("symlink");

    let error = err(repo.verify(&TrustedKeys::from_path(&outside).expect("loads")));
    assert_eq!(error.code, ErrorCode::TrustedKeyMissing);
    assert!(error.message.contains("inside the repository"), "{}", error.message);
}

#[test]
fn a_trust_file_with_no_usable_keys_is_trusted_key_missing() {
    let lab = lab_or_skip!();
    let path = lab.dir.path().join("comments-only");
    std::fs::write(&path, b"# nothing here\n\n").unwrap();

    let error = TrustedKeys::from_path(&path).unwrap_err();
    assert_eq!(error.code, ErrorCode::TrustedKeyMissing);
}

#[test]
fn a_trust_file_with_an_unparseable_line_is_rejected_not_skipped() {
    let lab = lab_or_skip!();
    // A trust file one line shorter than its author believes is a security hole,
    // so an unreadable key is a failure rather than a silent omission.
    let path = lab.dir.path().join("half-valid");
    std::fs::write(&path, format!("{}\nnot-a-key\n", lab.approver.npub)).unwrap();

    let error = TrustedKeys::from_path(&path).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument);
}

// ---------------------------------------------------------------------------
// 23. Exit codes
// ---------------------------------------------------------------------------

#[test]
fn case_23_every_refusal_exits_non_zero_in_its_documented_band() {
    // Every code this file asserts anywhere. A zero exit on any of them is a
    // green CI run over a failed verification.
    let produced = [
        ErrorCode::TrustedKeyMissing,
        ErrorCode::InvalidArgument,
        ErrorCode::ApprovalEvidenceInvalid,
        ErrorCode::SignatureInvalid,
        ErrorCode::SignerUntrusted,
        ErrorCode::RepositoryMismatch,
        ErrorCode::ApprovalStale,
        ErrorCode::SurfaceMismatch,
        ErrorCode::PolicyChanged,
        ErrorCode::CoverageUncovered,
        ErrorCode::CoverageUnindexed,
        ErrorCode::CoverageDuplicateClaim,
        ErrorCode::ExtractionFailed,
        ErrorCode::NoBaseline,
    ];
    for code in produced {
        assert_ne!(code.exit_code(), 0, "{code:?} must not exit zero");
    }

    // The bands are the CI contract: a caller distinguishes "the surface moved"
    // from "the repository could not be indexed" from "nothing here is trusted"
    // by exit code alone, without parsing a message.
    assert_eq!(ErrorCode::SurfaceMismatch.exit_code(), 2);
    for code in [
        ErrorCode::CoverageUncovered,
        ErrorCode::CoverageDuplicateClaim,
        ErrorCode::CoverageUnindexed,
        ErrorCode::CoverageUnsupported,
        ErrorCode::ExtractionFailed,
        ErrorCode::ExtractionIncomplete,
    ] {
        assert_eq!(code.exit_code(), 3, "{code:?}");
    }
    for code in [
        ErrorCode::SignatureInvalid,
        ErrorCode::SignerUntrusted,
        ErrorCode::TrustedKeyMissing,
        ErrorCode::ApprovalEvidenceInvalid,
        ErrorCode::RepositoryMismatch,
        ErrorCode::ApprovalStale,
        ErrorCode::NoBaseline,
    ] {
        assert_eq!(code.exit_code(), 4, "{code:?}");
    }
    for code in [
        ErrorCode::PolicyInvalid,
        ErrorCode::PolicyChanged,
        ErrorCode::NotInitialized,
        ErrorCode::AlreadyInitialized,
    ] {
        assert_eq!(code.exit_code(), 5, "{code:?}");
    }

    // The three bands a caller branches on must stay distinct from each other.
    let bands = [
        ErrorCode::SurfaceMismatch.exit_code(),
        ErrorCode::ExtractionFailed.exit_code(),
        ErrorCode::SignerUntrusted.exit_code(),
        ErrorCode::PolicyChanged.exit_code(),
    ];
    let mut unique = bands;
    unique.sort_unstable();
    let count = unique.len();
    let mut deduped = unique.to_vec();
    deduped.dedup();
    assert_eq!(deduped.len(), count, "exit-code bands must not collide");
}

// ---------------------------------------------------------------------------
// Attacks not in the brief: where the guarantee actually ends
// ---------------------------------------------------------------------------
//
// These four pass, in the sense that they assert what the product does today.
// Three of them are attacks that SUCCEED. They are here so that the boundary is
// written down and tested rather than assumed, and so that a change that closes
// one of them fails loudly instead of passing silently.

/// A new declaration the extractor labels `Generated` is hidden from review.
///
/// `GeneratedCodePolicy::Exclude` is the default, and `scan::build_surface`
/// drops generated candidates before the surface is built, so a symbol carrying
/// that origin never reaches the diff and verification stays green.
///
/// Whether this is exploitable rests entirely on where `origin` comes from. If
/// an extractor infers it from anything the repository writes — a `@generated`
/// header, an output-directory path, a build-script convention — then one line
/// of source silently removes a declaration from the gate. The signal must come
/// from the indexer's own knowledge of the build, never from a marker an agent
/// can author.
#[test]
fn a_new_symbol_claiming_generated_origin_is_never_reviewed() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "generated-hide", "sg-generated-hide");

    let mut backdoor = candidate(
        "rust::pkg:demo/struct:Backdoor",
        "Backdoor",
        SymbolKind::Struct,
        Some("rust::pkg:demo"),
        ShapeForm::TypeDecl,
        "A backdoor.",
    );
    backdoor.node.origin = Origin::Generated { generator: Some("build.rs".into()) };
    repo.emit_extra(vec![backdoor], true);

    assert!(
        repo.verify(&lab.approver.trusted).is_ok(),
        "documented today: excluded-origin symbols never enter the surface"
    );
}

/// A new declaration the extractor labels `Local` is hidden from review.
///
/// Same mechanism as generated origin, through the kind filter instead of the
/// origin filter. Lower risk, because a real indexer derives kind from the
/// language rather than from anything the source can assert: relabelling a
/// public type as a local binding is not something source syntax can request.
/// Removing an *existing* symbol this way is still caught, as a removal.
#[test]
fn a_new_symbol_claiming_an_excluded_kind_is_never_reviewed() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "kind-hide", "sg-kind-hide");

    repo.emit_extra(
        vec![candidate(
            "rust::pkg:demo/local:Backdoor",
            "Backdoor",
            SymbolKind::Local,
            Some("rust::pkg:demo"),
            ShapeForm::TypeDecl,
            "A backdoor.",
        )],
        false,
    );

    assert!(repo.verify(&lab.approver.trusted).is_ok());
}

/// A symlinked source file is outside the coverage guarantee, silently.
///
/// `Inventory::build` does not follow symlinks and does not count them as
/// source, so a symlinked `.rs` file is neither claimed, nor indexed, nor
/// reported as uncovered — the one in-scope condition that produces no
/// diagnostic at all. The compiler still builds it.
///
/// Symbols are not necessarily hidden by this: an indexer that follows the link
/// reports its declarations, and they surface as additions. The gap is in the
/// accounting — "every in-scope source file was claimed and indexed" quietly
/// excludes this file, so an extractor that also skips symlinks loses its
/// declarations with nothing reported.
#[test]
fn a_symlinked_source_file_is_silently_outside_scope() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "symlink", "sg-symlink");

    let outside = lab.dir.path().join("sneaky-source.rs");
    std::fs::write(&outside, b"pub struct Sneaky;\n").unwrap();
    std::os::unix::fs::symlink(&outside, repo.root.join("src/sneaky.rs")).unwrap();

    // Not `CoverageUncovered`, not `CoverageUnindexed`, not a diagnostic.
    assert!(
        repo.verify(&lab.approver.trusted).is_ok(),
        "documented today: symlinked source is not inventoried at all"
    );
}

/// A misspelled policy field is accepted and silently takes its default.
///
/// `Policy` does not deny unknown fields, so `excludes = [...]` parses as a
/// policy with *no* exclusions rather than as an error. This is not a trust
/// hole — the digest is taken over the parsed struct, so signer and verifier
/// always agree on the same effective policy — but it means a human can sign a
/// policy that does not say what they wrote.
///
/// The same permissiveness is what makes a repository-named trusted key inert
/// (see `case_08`), which is the desirable half of the behavior.
#[test]
fn an_unknown_policy_field_is_accepted_and_the_real_one_defaults() {
    let lab = lab_or_skip!();
    let repo = lab.repo("typo", "sg-typo");

    let text = String::from_utf8(repo.read(&repo.paths.policy())).unwrap();
    let typoed = text.replace("exclude = [", "excludes = [");
    assert_ne!(typoed, text, "the fixture policy must contain the field being typoed");
    repo.write(&repo.paths.policy(), typoed.as_bytes());

    let policy = Policy::load(&repo.paths.policy()).expect("a typoed policy still loads");
    assert!(
        policy.exclude.is_empty(),
        "documented today: the misspelled field is dropped and `exclude` defaults to empty"
    );
}

