//! The stable façade over an initialized repository.
//!
//! Clients — the CLI, and the review web application — drive Symbol Gate through
//! this type rather than wiring scan, declaration rendering, storage and
//! verification together themselves.
//!
//! # What this type does not do
//!
//! It holds no review state, because there is none. There is no session, no
//! decision, no revision, and nothing to be stale against. A symbol is approved
//! when a trusted key has signed exactly its current declaration; that is
//! computed on demand by [`crate::verify`] and recorded nowhere.
//!
//! Storing an approval validates nothing either. An event whose content matches
//! no declaration approves nothing, so refusing it on the way in would buy
//! nothing and would put a decision somewhere a reader has to trust.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::approval::{self, ApprovalStore, POLICY_TAG};
use crate::declaration::{declaration_in, symbol_path};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::nostr::{Event, UnsignedEvent};
use crate::policy::Policy;
use crate::scan::ScanResult;
use crate::signing::Signer;
use crate::store::{RepoPaths, UserPaths};
use crate::verify::{reviewable, VerificationOutcome};

/// An initialized repository plus the user-local state that supports it.
#[derive(Debug, Clone)]
pub struct Workspace {
    paths: RepoPaths,
    user: UserPaths,
    policy: Policy,
}

/// One symbol and the declaration a signature would have to cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolDeclaration {
    /// The readable symbol path, as it appears on an event's `symbol` tag.
    pub symbol: String,
    /// The declaration text, exactly as rendered and exactly as signed.
    pub declaration: String,
}

/// A repository's standing against the approvals stored in it.
///
/// **This is not a verification result.** Nothing here consults a trusted key,
/// so `signed` counts declarations some stored event covers, whoever signed it.
/// A coding agent that controls the repository can write any event it likes.
/// Only [`Workspace::verify`], against a key supplied from outside repository
/// authority, decides whether an approval is authorized.
///
/// # Why it may carry text a reader cannot check
///
/// `unsigned` and `policy_document` carry the exact bytes a signature covers, so
/// a client that has never seen the repository — a PR comment, a hosted signing
/// page — can show a reviewer what they are about to sign without cloning it or
/// running an extractor. That is safe only because it decides nothing: `verify`
/// re-renders every declaration from source and compares. A signature over text
/// this struct got wrong matches no declaration, and the gate stays red.
///
/// Counts are for the whole surface; text is carried only for what is unsigned.
/// A signing client needs the bytes it is about to sign and nothing else, and a
/// large repository's signed declarations would not fit where this payload goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The repository identity from the policy.
    pub repository_id: String,
    /// Digest of the current canonical policy projection.
    pub policy_digest: String,
    /// Whether any stored event covers the current policy projection.
    pub policy_signed: bool,
    /// The canonical policy projection, when nothing has signed it yet.
    ///
    /// The exact bytes a policy approval's `content` carries, so a client that
    /// sees `policy_signed: false` can sign the policy too. Omitted once it is
    /// signed, when nobody needs the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_document: Option<String>,
    /// How many symbols a human is expected to approve.
    pub symbols: usize,
    /// How many of those some stored event covers.
    pub signed: usize,
    /// The declarations no stored event covers, sorted by symbol path.
    ///
    /// Each carries its declaration text, which is what a signature covers.
    pub unsigned: Vec<SymbolDeclaration>,
    /// Number of in-scope source files classified and indexed.
    pub covered_files: usize,
}

/// What a headless signing run produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignOutcome {
    /// How many symbol approvals were signed and stored.
    pub symbols: usize,
    /// Whether the policy was signed in this run.
    pub policy: bool,
    /// The signing key's `npub`, when the signer reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_fingerprint: Option<String>,
}

impl Workspace {
    /// Open the nearest initialized repository at or above `start`.
    pub fn open(start: &Path) -> Result<Workspace> {
        Workspace::from_paths(RepoPaths::discover(start)?)
    }

    /// Open an initialized repository at an exact root.
    pub fn open_at(root: &Path) -> Result<Workspace> {
        let paths = RepoPaths::new(root);
        let policy_path = paths.policy();
        // Absence is "not initialized", not an unclassified I/O failure: the
        // caller's next step is `symbol-gate init`, and only this code says so.
        if !policy_path.is_file() {
            return Err(Error::new(
                ErrorCode::NotInitialized,
                format!("{} does not exist; run `symbol-gate init`", policy_path.display()),
            )
            .with_detail(ErrorDetail::File(policy_path.display().to_string())));
        }
        Workspace::from_paths(paths)
    }

    /// Load the policy and resolve user-local state for an existing layout.
    fn from_paths(paths: RepoPaths) -> Result<Workspace> {
        let policy = Policy::load(&paths.policy())?;
        let user = UserPaths::resolve()?;
        Ok(Workspace { paths, user, policy })
    }

    /// Use an explicit user-local state root instead of the resolved default.
    pub fn with_user(mut self, user: UserPaths) -> Workspace {
        self.user = user;
        self
    }

    /// The repository root.
    pub fn root(&self) -> &Path {
        &self.paths.root
    }

    /// The repository storage layout.
    pub fn paths(&self) -> &RepoPaths {
        &self.paths
    }

    /// The user-local storage layout.
    pub fn user(&self) -> &UserPaths {
        &self.user
    }

    /// The loaded extraction policy.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Re-read the policy from disk.
    pub fn reload_policy(&mut self) -> Result<()> {
        self.policy = Policy::load(&self.paths.policy())?;
        Ok(())
    }

    /// Build the current surface from source.
    pub fn scan(&self) -> Result<ScanResult> {
        crate::scan::scan(&self.paths, &self.policy)
    }

    /// Every approval stored in this repository.
    pub fn approvals(&self) -> Result<ApprovalStore> {
        ApprovalStore::load(&self.paths)
    }

    /// Every symbol a human is expected to approve, with its declaration.
    ///
    /// The one list. The review application renders it, the reviewer signs from
    /// it, and `verify` rebuilds it — so what is displayed, what is signed and
    /// what is checked cannot come apart.
    pub fn declarations(&self, scan: &ScanResult) -> Vec<SymbolDeclaration> {
        reviewable(&scan.surface, &self.policy.reviewable)
            .into_iter()
            .map(|node| SymbolDeclaration {
                symbol: symbol_path(&node.key),
                declaration: declaration_in(&scan.surface, node),
            })
            .collect()
    }

    /// Summarize what is signed and what is not.
    ///
    /// See [`Status`]: this reports stored evidence, never authorization.
    pub fn status(&self) -> Result<Status> {
        let scan = self.scan()?;
        let store = self.approvals()?;
        let policy_digest = self.policy.digest()?;
        let policy_document = self.policy_document()?;

        let mut signed = 0usize;
        let mut unsigned: Vec<SymbolDeclaration> = Vec::new();
        for entry in self.declarations(&scan) {
            let covered = store
                .for_symbol(&entry.symbol)
                .iter()
                .any(|stored| stored.event.content == entry.declaration);
            if covered {
                signed += 1;
            } else {
                unsigned.push(entry);
            }
        }
        unsigned.sort_by(|a, b| a.symbol.cmp(&b.symbol));

        let policy_signed =
            store.policy().iter().any(|stored| stored.event.content == policy_document);

        Ok(Status {
            repository_id: self.policy.repository_id.clone(),
            policy_signed,
            // Only what still needs signing carries its text.
            policy_document: (!policy_signed).then_some(policy_document),
            policy_digest,
            symbols: signed + unsigned.len(),
            signed,
            unsigned,
            covered_files: scan.coverage.files.len(),
        })
    }

    /// The canonical policy projection, which is what a policy event signs.
    pub fn policy_document(&self) -> Result<String> {
        self.policy.document()
    }

    /// The event a reviewer's key would sign to approve one declaration.
    pub fn unsigned_symbol_event(&self, entry: &SymbolDeclaration) -> UnsignedEvent {
        UnsignedEvent::approval(&entry.symbol, &entry.declaration, created_at_now())
    }

    /// The event a reviewer's key would sign to approve the current policy.
    pub fn unsigned_policy_event(&self) -> Result<UnsignedEvent> {
        let digest = self.policy.digest()?;
        let mut event =
            UnsignedEvent::approval(&digest, &self.policy_document()?, created_at_now());
        event.tags = vec![vec![POLICY_TAG.to_string(), digest]];
        Ok(event)
    }

    /// Write a signed approval into the repository.
    ///
    /// The entire write path. Nothing is checked, because there is nothing worth
    /// checking here: an event whose content matches no declaration approves
    /// nothing, and a check at this point would be one whose result a reader has
    /// to take on faith. [`Workspace::verify`] decides, from the files alone.
    pub fn store_approval(&self, event: &Event) -> Result<String> {
        approval::append(&self.paths, event)
    }

    /// Sign every unapproved declaration with a signer this process can call.
    ///
    /// The headless path, for CI and for an operator with an external signer.
    /// The browser's path is [`Workspace::store_approval`], because there the
    /// signer is a person and nothing can wait on them.
    ///
    /// Signs only what no stored event already covers, so running it twice is
    /// not running it twice.
    pub fn sign(&self, signer: &dyn Signer) -> Result<SignOutcome> {
        let scan = self.scan()?;
        let store = self.approvals()?;
        let policy_document = self.policy_document()?;
        let mut fingerprint: Option<String> = None;

        let mut policy = false;
        if !store.policy().iter().any(|stored| stored.event.content == policy_document) {
            let event = signer.sign(&self.unsigned_policy_event()?)?;
            fingerprint = event.check_self_consistent().ok().map(|key| key.to_npub());
            self.store_approval(&event)?;
            policy = true;
        }

        let mut symbols = 0usize;
        for entry in self.declarations(&scan) {
            let covered = store
                .for_symbol(&entry.symbol)
                .iter()
                .any(|stored| stored.event.content == entry.declaration);
            if covered {
                continue;
            }
            let event = signer.sign(&self.unsigned_symbol_event(&entry))?;
            if fingerprint.is_none() {
                fingerprint = event.check_self_consistent().ok().map(|key| key.to_npub());
            }
            self.store_approval(&event)?;
            symbols += 1;
        }

        Ok(SignOutcome { symbols, policy, signer_fingerprint: fingerprint })
    }

    /// Verify current source against stored approvals and the repository's
    /// committed trusted keys.
    pub fn verify(&self) -> Result<VerificationOutcome> {
        crate::verify::verify(&self.paths)
    }

    /// The directory an agent writes symbol notes into.
    pub fn notes_dir(&self) -> PathBuf {
        self.paths.notes_dir()
    }
}

/// Seconds since the Unix epoch, for an event's `created_at`.
///
/// Envelope metadata only: it is not part of any comparison, so a clock that is
/// wrong makes no signature more or less valid.
fn created_at_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::Event;
    use k256::schnorr::SigningKey;

    /// A signer that holds a key in process. Test-only: the shipping crate has
    /// no in-process signing path, deliberately.
    struct SeedSigner(SigningKey);

    impl Signer for SeedSigner {
        fn sign(&self, unsigned: &UnsignedEvent) -> Result<Event> {
            let pubkey = hex::encode(self.0.verifying_key().to_bytes());
            let id = unsigned.id_for(&pubkey);
            let sig = self
                .0
                .sign_raw(&hex::decode(&id).expect("hex id"), &[0u8; 32])
                .expect("sign");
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

    fn signer() -> SeedSigner {
        let mut bytes = [29u8; 32];
        bytes[0] = 0x01;
        SeedSigner(SigningKey::from_bytes(&bytes.into()).expect("valid scalar"))
    }

    /// A repository with one Rust source file and a policy that indexes it.
    fn fixture() -> Option<(tempfile::TempDir, Workspace)> {
        let dir = tempfile::tempdir().ok()?;
        let root = dir.path().canonicalize().ok()?;
        std::fs::create_dir_all(root.join("src")).ok()?;
        std::fs::write(root.join("src/lib.rs"), b"pub struct Widget;\n").ok()?;

        let home = root.join(".home");
        std::fs::create_dir_all(&home).ok()?;
        crate::onboarding::init(
            &RepoPaths::new(&root),
            &crate::onboarding::InitOptions::default(),
        )
        .ok()?;

        let workspace =
            Workspace::open_at(&root).ok()?.with_user(UserPaths { root: home });
        // The fixture is only useful when the configured extractor actually
        // runs here; skip rather than fail on a machine without it.
        workspace.scan().ok()?;
        Some((dir, workspace))
    }

    macro_rules! fixture_or_skip {
        () => {
            match fixture() {
                Some(pair) => pair,
                None => return,
            }
        };
    }

    #[test]
    fn nothing_is_signed_in_a_fresh_repository() {
        let (_dir, workspace) = fixture_or_skip!();
        let status = workspace.status().expect("status");
        assert!(!status.policy_signed);
        assert_eq!(status.signed, 0);
        assert_eq!(status.unsigned.len(), status.symbols);
        assert!(status.symbols > 0, "the fixture indexed nothing");
    }

    #[test]
    fn signing_covers_every_declaration_and_the_policy() {
        let (_dir, workspace) = fixture_or_skip!();
        let outcome = workspace.sign(&signer()).expect("signs");
        assert!(outcome.policy, "the policy was not signed");
        assert!(outcome.symbols > 0);

        let status = workspace.status().expect("status");
        assert!(status.policy_signed);
        assert!(status.unsigned.is_empty(), "{:?}", status.unsigned);
        assert_eq!(status.signed, status.symbols);
    }

    /// Running twice must not re-sign what is already covered, or the store
    /// would grow without bound on every CI run.
    #[test]
    fn signing_twice_signs_nothing_the_second_time() {
        let (_dir, workspace) = fixture_or_skip!();
        workspace.sign(&signer()).expect("signs");
        let again = workspace.sign(&signer()).expect("signs again");
        assert_eq!(again.symbols, 0);
        assert!(!again.policy);
    }

    /// The property the model rests on: an untouched declaration stays covered
    /// across rescans with no further action.
    #[test]
    fn an_untouched_declaration_stays_covered() {
        let (dir, workspace) = fixture_or_skip!();
        workspace.sign(&signer()).expect("signs");

        // A source edit that adds a declaration without touching the old one.
        std::fs::write(
            dir.path().canonicalize().unwrap().join("src/lib.rs"),
            b"pub struct Widget;\npub struct Gadget;\n",
        )
        .unwrap();

        let status = workspace.status().expect("status");
        assert!(status.signed > 0, "an untouched declaration lost its coverage");
        assert!(
            status.unsigned.iter().any(|e| e.symbol.contains("Gadget")),
            "the new declaration should be unsigned: {:?}",
            status.unsigned
        );
        assert!(
            !status.unsigned.iter().any(|e| e.symbol.contains("Widget")),
            "the untouched declaration should still be covered: {:?}",
            status.unsigned
        );
    }

    #[test]
    fn a_policy_event_carries_the_policy_document_not_its_digest() {
        let (_dir, workspace) = fixture_or_skip!();
        let event = workspace.unsigned_policy_event().expect("builds");
        assert_eq!(event.tags[0][0], POLICY_TAG);
        assert_eq!(event.tags[0][1], workspace.policy().digest().unwrap());
        assert!(event.content.contains("repository_id"), "{}", event.content);
        assert!(event.content.contains('\n'), "a policy a person reads is indented");
    }

    #[test]
    fn a_symbol_event_carries_the_declaration_and_names_the_symbol() {
        let (_dir, workspace) = fixture_or_skip!();
        let scan = workspace.scan().expect("scan");
        let entry = workspace
            .declarations(&scan)
            .into_iter()
            .find(|d| d.symbol.contains("Widget"))
            .expect("the fixture declares Widget");

        let event = workspace.unsigned_symbol_event(&entry);
        assert_eq!(event.tags, vec![vec!["symbol".to_string(), entry.symbol.clone()]]);
        assert_eq!(event.content, entry.declaration);
        assert!(event.content.contains("Widget"), "{}", event.content);
    }
}
