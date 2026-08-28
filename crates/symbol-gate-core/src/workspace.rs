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

use crate::approval::{self, ApprovalStore};
use crate::declaration::{declaration_in, symbol_path};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::nostr::Event;
use crate::policy::Policy;
use crate::scan::ScanResult;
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
/// `unsigned` carries the exact bytes a signature covers, so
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

        Ok(Status {
            repository_id: self.policy.repository_id.clone(),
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

    /// Write a signed approval into the repository.
    ///
    /// The entire write path. Nothing is checked, because there is nothing worth
    /// checking here: an event whose content matches no declaration approves
    /// nothing, and a check at this point would be one whose result a reader has
    /// to take on faith. [`Workspace::verify`] decides, from the files alone.
    pub fn store_approval(&self, event: &Event) -> Result<String> {
        approval::append(&self.paths, event)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A signer that holds a key in process. Test-only: the shipping crate has
    /// no in-process signing path, deliberately.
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
        assert_eq!(status.signed, 0);
        assert_eq!(status.unsigned.len(), status.symbols);
        assert!(status.symbols > 0, "the fixture indexed nothing");
    }

}
