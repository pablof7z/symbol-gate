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
//! The harness is a POSIX shell script, so the whole file is Unix-only.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
use symbol_gate_core::signing::{signer_for, SignerConfig, TrustedKey, TrustedKeys};
use symbol_gate_core::store::RepoPaths;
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

/// An ed25519 key pair and the trusted set holding its public half.
struct Keys {
    private: PathBuf,
    public: PathBuf,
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

/// Whether `ssh-keygen` supports the `-Y sign` subcommand this suite needs.
fn ssh_keygen_available() -> bool {
    Command::new("ssh-keygen")
        .arg("-Y")
        .arg("check-novalidate")
        .arg("-n")
        .arg("x")
        .arg("-s")
        .arg("/nonexistent-signature-file")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Build a lab, or `None` when this machine has no usable `ssh-keygen`.
fn lab() -> Option<Lab> {
    if !ssh_keygen_available() {
        eprintln!("skipping adversarial test: ssh-keygen with `-Y sign` is not available");
        return None;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let approver = keygen(dir.path(), "approver")?;
    let attacker = keygen(dir.path(), "attacker")?;
    Some(Lab { dir, approver, attacker })
}

/// Every test opens with this; `return` on `None` skips rather than fails.
macro_rules! lab_or_skip {
    () => {
        match lab() {
            Some(lab) => lab,
            None => return,
        }
    };
}

fn keygen(base: &Path, name: &str) -> Option<Keys> {
    let dir = base.join("keys");
    std::fs::create_dir_all(&dir).expect("key dir");
    let private = dir.join(name);
    let status = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C"])
        .arg(format!("{name}@symbol-gate-test"))
        .arg("-f")
        .arg(&private)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if !status.success() {
        eprintln!("skipping adversarial test: ssh-keygen could not generate a key");
        return None;
    }
    let public = private.with_extension("pub");
    let trusted = TrustedKeys::from_path(&public).expect("public key loads as trusted");
    Some(Keys { private, public, trusted })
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
        let signature = sign_with(&keys.private, &bytes);
        ApprovedState::store(&self.paths, &result.surface_bytes, &bytes, &signature)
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
            shape: Shape { form, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        },
        location: None,
    }
}

/// Produce an armored detached signature under an arbitrary namespace.
///
/// Used both for honest signing and, with a foreign namespace, for the
/// cross-protocol reuse attack.
fn sign_under_namespace(private: &Path, namespace: &str, message: &[u8]) -> Vec<u8> {
    use std::io::Write;

    let mut child = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-q", "-n", namespace, "-f"])
        .arg(private)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ssh-keygen");
    child.stdin.take().expect("stdin").write_all(message).expect("write message");
    let out = child.wait_with_output().expect("ssh-keygen finishes");
    assert!(
        out.status.success(),
        "ssh-keygen -Y sign failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Sign through the product's own signer, which enforces the namespace.
fn sign_with(private: &Path, message: &[u8]) -> Vec<u8> {
    let signer = signer_for(&SignerConfig::Ssh {
        key_path: private.to_path_buf(),
        use_agent: false,
    })
    .expect("signer builds");
    signer.sign(message).expect("signing succeeds")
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

/// Replace one base64 character in the tail of an armored signature.
///
/// The tail is the signature blob itself, past the embedded public key, so the
/// result is a well-formed-looking armor whose cryptography is wrong rather
/// than a signature by a different key.
fn flip_signature_byte(armored: &[u8]) -> Vec<u8> {
    let text = String::from_utf8(armored.to_vec()).expect("armored signature is text");
    let lines: Vec<&str> = text.lines().collect();
    let body: Vec<usize> = (0..lines.len())
        .filter(|i| !lines[*i].starts_with("-----"))
        .collect();
    assert!(!body.is_empty(), "armored signature has a body");

    // Four fifths of the way through: past the public key, inside the signature.
    let target = body[body.len() * 4 / 5];
    let mut chars: Vec<char> = lines[target].chars().collect();
    let position = chars
        .iter()
        .position(|c| c.is_ascii_alphanumeric())
        .expect("a base64 character to flip");
    chars[position] = if chars[position] == 'A' { 'B' } else { 'A' };

    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    out[target] = chars.into_iter().collect();
    let mut joined = out.join("\n");
    joined.push('\n');
    joined.into_bytes()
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
    assert_eq!(outcome.signature.namespace, "symbol-gate-v1");
    assert_eq!(outcome.signature.fingerprint, lab.approver.trusted.keys[0].fingerprint);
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

#[test]
fn case_03b_editing_the_statement_policy_digest_breaks_the_signature() {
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
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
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
}

#[test]
fn case_05b_a_byte_flipped_signature_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sig-flipped", "sg-sig-flipped");

    let path = repo.paths.signature();
    let flipped = flip_signature_byte(&repo.read(&path));
    assert_ne!(flipped, repo.read(&path));
    repo.write(&path, &flipped);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid, "{}", error.message);
}

#[test]
fn case_05c_a_valid_signature_over_other_bytes_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "sig-swapped", "sg-sig-swapped");

    // A real signature, by the trusted key, in the right namespace — over a
    // different message. Only the byte-exact binding rejects this.
    let elsewhere = sign_with(&lab.approver.private, b"an entirely different message");
    repo.write(&repo.paths.signature(), &elsewhere);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains("exact bytes"), "{}", error.message);
}

#[test]
fn case_06_deleting_any_one_evidence_file_is_invalid_not_unapproved() {
    let lab = lab_or_skip!();

    for (name, pick) in [
        ("surface.json", 0usize),
        ("statement.json", 1),
        ("statement.sig", 2),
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
    let attacker_signature = sign_with(&lab.attacker.private, &statement_bytes);
    repo.write(&repo.paths.signature(), &attacker_signature);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignerUntrusted);
    let attacker_fingerprint = &lab.attacker.trusted.keys[0].fingerprint;
    assert!(
        error.message.contains(attacker_fingerprint.as_str()),
        "message must name the untrusted fingerprint {attacker_fingerprint}, got: {}",
        error.message
    );
    assert!(error
        .details
        .contains(&ErrorDetail::Note(attacker_fingerprint.clone())));
}

#[test]
fn case_08_a_repository_named_key_has_no_effect() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "named-key", "sg-named-key");
    let baseline = repo.verify(&lab.approver.trusted).expect("verifies before the attack");

    // The agent plants its key everywhere a repository could plausibly name one
    // and points the policy at it. There is deliberately no policy field for
    // this, so the TOML key is simply ignored.
    let attacker_pub = std::fs::read(&lab.attacker.public).unwrap();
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
        &sign_with(&lab.attacker.private, &statement_bytes),
    );
    assert_eq!(
        err(repo.verify(&lab.approver.trusted)).code,
        ErrorCode::SignerUntrusted
    );
}

#[test]
fn case_09_a_signature_from_another_namespace_is_invalid() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "namespace", "sg-namespace");

    // The trusted key, the exact statement bytes, a valid OpenSSH signature —
    // made for the `file` protocol. Cross-protocol reuse is the attack.
    let statement_bytes = repo.read(&repo.paths.statement());
    let foreign = sign_under_namespace(&lab.approver.private, "file", &statement_bytes);
    repo.write(&repo.paths.signature(), &foreign);

    let error = err(repo.verify(&lab.approver.trusted));
    assert_eq!(error.code, ErrorCode::SignatureInvalid);
    assert!(error.message.contains("namespace"), "{}", error.message);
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
    let signature = sign_with(&lab.attacker.private, &bytes);
    ApprovedState::store(&repo.paths, &result.surface_bytes, &bytes, &signature).unwrap();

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
fn case_22_a_private_key_as_a_trusted_key_is_rejected_not_used() {
    let lab = lab_or_skip!();

    let error = TrustedKeys::from_path(&lab.approver.private).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument);
    assert!(error.message.contains("private key"), "{}", error.message);
    assert!(error.message.contains(".pub"), "{}", error.message);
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
fn a_hand_built_trusted_key_that_is_not_a_key_is_rejected() {
    let lab = lab_or_skip!();
    let repo = Repo::signed(&lab, "bogus-key", "sg-bogus-key");

    // A caller (or a CI script a repository wrote) can hand `verify` a
    // syntactically present but meaningless trusted set. It must not verify.
    let bogus = TrustedKeys {
        keys: vec![TrustedKey {
            openssh: "ssh-ed25519 not-actually-base64 nobody@nowhere".into(),
            fingerprint: "SHA256:invented".into(),
            source: "hand-built".into(),
        }],
    };
    let error = err(repo.verify(&bogus));
    assert_ne!(error.code, ErrorCode::Io);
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
