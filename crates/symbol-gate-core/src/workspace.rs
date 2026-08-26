//! The stable façade over an initialized repository.
//!
//! Clients — the CLI, and the separately specified review web application —
//! drive Symbol Gate through this type rather than wiring scan, diff, session,
//! signing, and verification together themselves. Every mutator persists the
//! session and returns the new one, so a client can broadcast the result
//! directly.
//!
//! Nothing here weakens the trust model: the session is user-local and carries
//! no authority, and verification still requires an externally supplied key.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::approval::{ApprovalKind, ApprovalStatement, ApprovedState};
use crate::diff::SurfaceDiff;
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::feedback::{FeedbackExport, FeedbackRecord, FEEDBACK_SCHEMA_VERSION};
use crate::notes::NoteLocation;
use crate::policy::{LabelBinding, Policy};
use crate::review::{Decision, ReviewSession, SigningReadiness};
use crate::scan::ScanResult;
use crate::signing::{Signer, TrustedKeys};
use crate::store::{RepoPaths, UserPaths};
use crate::surface::Surface;
use crate::symbol::SymbolKey;
use crate::verify::{VerificationOutcome, VerifyOptions};

/// An initialized repository plus the user-local state that reviews it.
#[derive(Debug, Clone)]
pub struct Workspace {
    paths: RepoPaths,
    user: UserPaths,
    policy: Policy,
}

/// What signing a session should be allowed to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignOptions {
    /// Permit signing the first surface for this repository.
    ///
    /// Adopting an existing repository is never implicit: without this, a
    /// repository with no previous approved surface refuses to sign.
    pub allow_baseline: bool,
    /// Informational signer identity recorded in the statement. Carries no authority.
    pub signer_hint: Option<String>,
}

/// The result of a successful signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignOutcome {
    /// The statement that was signed.
    pub statement: ApprovalStatement,
    /// The surface digest the signature binds to.
    pub surface_digest: String,
    /// The approval sequence that was written.
    pub sequence: u64,
    /// The signing key's fingerprint, when the signer reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_fingerprint: Option<String>,
}

/// A repository's current standing against its signed approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The repository identity from the policy.
    pub repository_id: String,
    /// Whether the freshly built surface matches valid stored approval evidence.
    ///
    /// This reflects stored evidence only. It is not a verification result: a
    /// trusted key is still required for that.
    pub approved: bool,
    /// The stored approval statement, when a baseline exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalStatement>,
    /// Digest of the freshly built current surface.
    pub surface_digest: String,
    /// Digest of the current canonical policy projection.
    pub policy_digest: String,
    /// Whether signing now would produce a baseline or a change.
    pub approval_kind: ApprovalKind,
    /// Count of symbols present in source but not in the signed surface.
    pub added: usize,
    /// Count of symbols present in the signed surface but not in source.
    pub removed: usize,
    /// Count of symbols whose canonical content differs.
    pub changed: usize,
    /// Number of in-scope source files classified and indexed.
    pub covered_files: usize,
    /// Revision of the persisted review session, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_revision: Option<u64>,
    /// Whether the persisted session may be signed, and what blocks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<SigningReadiness>,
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

    /// Stored approval evidence, or `None` when no baseline exists.
    pub fn approved(&self) -> Result<Option<ApprovedState>> {
        ApprovedState::load(&self.paths)
    }

    /// The approved surface, or an empty surface when no baseline exists.
    pub fn approved_surface(&self) -> Result<Option<Surface>> {
        Ok(self.approved()?.map(|state| state.surface))
    }

    /// Build the current surface from source.
    pub fn scan(&self) -> Result<ScanResult> {
        crate::scan::scan(&self.paths, &self.policy)
    }

    /// Summarize the repository's standing against its stored approval.
    ///
    /// `approved` reflects **stored evidence only**. It is not a verification
    /// result: nothing here consults a trusted key, and a coding agent that
    /// controls the repository can arrange for stored surface, statement, and
    /// signature to agree with each other. Only [`Workspace::verify`], against a
    /// key supplied from outside repository authority, decides whether that
    /// evidence is authorized.
    pub fn status(&self) -> Result<Status> {
        let scan = self.scan()?;
        let approved = self.approved()?;
        let session = self.session()?;

        let empty = Surface::empty(self.policy.normalization_version);
        let signed = approved.as_ref().map_or(&empty, |state| &state.surface);
        let (added, removed, changed) = SurfaceDiff::compute(signed, &scan.surface)?.counts();

        // Both halves of the binding must hold: a surface that still matches
        // while the policy that produced it has moved was approved under rules
        // that are no longer in force.
        let matches_evidence = approved.as_ref().is_some_and(|state| {
            state.statement.surface_sha256 == scan.surface_digest
                && state.statement.policy_sha256 == scan.policy_digest
        });

        Ok(Status {
            repository_id: self.policy.repository_id.clone(),
            approved: matches_evidence,
            approval: approved.as_ref().map(|state| state.statement.clone()),
            surface_digest: scan.surface_digest,
            policy_digest: scan.policy_digest,
            approval_kind: if approved.is_some() {
                ApprovalKind::Change
            } else {
                ApprovalKind::Baseline
            },
            added,
            removed,
            changed,
            covered_files: scan.coverage.files.len(),
            session_revision: session.as_ref().map(|session| session.revision),
            readiness: session.as_ref().map(ReviewSession::readiness),
        })
    }

    /// Rescan, re-derive the review session, and persist it.
    pub fn refresh_session(&self) -> Result<ReviewSession> {
        Ok(self.refresh()?.1)
    }

    /// Rescan and re-derive, keeping the scan the session was derived from.
    ///
    /// `sign` needs the exact surface bytes of the scan that produced the
    /// session it is about to sign. Scanning a second time to obtain them would
    /// leave a window in which the second scan disagrees with the reviewed one,
    /// and the signature would then cover a surface nobody looked at.
    fn refresh(&self) -> Result<(ScanResult, ReviewSession)> {
        let scan = self.scan()?;
        let approved = self.approved()?;
        let empty = Surface::empty(self.policy.normalization_version);
        let signed = approved.as_ref().map(|state| &state.surface);
        let diff = SurfaceDiff::compute(signed.unwrap_or(&empty), &scan.surface)?;
        let previous = self.session()?;

        let mut session = ReviewSession::derive(
            &self.policy.repository_id,
            &scan.policy_digest,
            signed,
            &scan.surface,
            &diff,
            previous.as_ref(),
            &self.paths,
            // Only the very first approval may grandfather a pre-existing
            // missing summary. Once a baseline exists, every new or changed
            // context-bearing symbol owes one.
            approved.is_none(),
        )?;

        // Inspection metadata from the same scan, so a client can show the
        // reviewer where a symbol is declared. It never reaches a digest: the
        // item digest was already fixed by `SurfaceDiff::compute`.
        for item in &mut session.items {
            item.location = scan.locations.get(&item.symbol_key).cloned();
        }

        session.save(&self.user)?;
        Ok((scan, session))
    }

    /// Load the persisted session without scanning.
    pub fn session(&self) -> Result<Option<ReviewSession>> {
        ReviewSession::load(&self.user, &self.policy.repository_id)
    }

    /// Approve exactly one review item.
    ///
    /// Approval never propagates to ancestors, descendants, siblings, or
    /// similarly named symbols.
    pub fn approve(&self, item_id: &str, expect_revision: Option<u64>) -> Result<ReviewSession> {
        self.mutate(expect_revision, |session| session.approve(item_id))
    }

    /// Withdraw the approval of exactly one review item, returning it to pending.
    ///
    /// The one mutation that strictly *reduces* approval, so it needs no guard
    /// beyond the revision check: nothing becomes signable that was not signable
    /// before. Undoing an approval is never an approval of anything else.
    pub fn unapprove(&self, item_id: &str, expect_revision: Option<u64>) -> Result<ReviewSession> {
        self.mutate(expect_revision, |session| session.unapprove(item_id))
    }

    /// Attach reviewer feedback to exactly one review item.
    pub fn request_feedback(
        &self,
        item_id: &str,
        message: &str,
        expect_revision: Option<u64>,
    ) -> Result<ReviewSession> {
        self.mutate(expect_revision, |session| session.request_feedback(item_id, message))
    }

    /// Clear feedback from one review item, returning it to pending.
    pub fn clear_feedback(
        &self,
        item_id: &str,
        expect_revision: Option<u64>,
    ) -> Result<ReviewSession> {
        self.mutate(expect_revision, |session| session.clear_feedback(item_id))
    }

    /// Apply one decision to the persisted session and store the result.
    ///
    /// Deliberately does not rescan. A mutation is cheap and frequent, so a
    /// rescan here would make an interactive client unusable — and worse, it
    /// would move the item set under the reviewer's cursor between the moment
    /// they read an item and the moment they decide on it. Staleness is caught
    /// exactly once, in `sign`, which rescans and refuses a session whose item
    /// set no longer matches the source.
    fn mutate<F>(&self, expect_revision: Option<u64>, apply: F) -> Result<ReviewSession>
    where
        F: FnOnce(&mut ReviewSession) -> Result<()>,
    {
        let mut session = self.require_session()?;
        session.ensure_revision(expect_revision)?;
        // The session is saved only after `apply` succeeds, so a refused
        // decision leaves the persisted revision exactly where it was.
        apply(&mut session)?;
        session.save(&self.user)?;
        Ok(session)
    }

    /// The persisted session, or the error that tells the caller to start one.
    fn require_session(&self) -> Result<ReviewSession> {
        self.session()?.ok_or_else(|| {
            Error::new(
                ErrorCode::SessionMissing,
                format!(
                    "no review session for repository {}; run `symbol-gate review start`",
                    self.policy.repository_id
                ),
            )
        })
    }

    /// Every unresolved feedback record for the current session.
    ///
    /// The record carries the item id, the symbol, its real ancestors, the
    /// reviewer's text, the exact item digest the feedback binds to, and the
    /// note path — enough for a coding agent to act without parsing any
    /// human-oriented terminal output.
    pub fn feedback_records(&self) -> Result<Vec<FeedbackRecord>> {
        Self::records_of(&self.require_session()?)
    }

    /// Project a session's unresolved feedback into exported records.
    fn records_of(session: &ReviewSession) -> Result<Vec<FeedbackRecord>> {
        let mut records = Vec::new();
        for item in &session.items {
            if item.decision != Decision::FeedbackRequested {
                continue;
            }
            // Unreachable through this API: `request_feedback` sets the text and
            // the decision together. A hand-edited session could still separate
            // them, and silently omitting the record would hide a blocking
            // concern from the agent that is supposed to resolve it.
            let feedback = item.feedback.as_ref().ok_or_else(|| {
                Error::new(
                    ErrorCode::Malformed,
                    format!(
                        "review item {} requests feedback but carries no message; \
                         clear it and record the concern again",
                        item.id
                    ),
                )
                .with_detail(ErrorDetail::Item(item.id.clone()))
            })?;
            records.push(FeedbackRecord {
                item_id: item.id.clone(),
                symbol_key: item.symbol_key.clone(),
                ancestors: item.ancestors.iter().map(|a| a.key.clone()).collect(),
                message: feedback.message.clone(),
                item_digest: item.digest.clone(),
                note_path: item.note_path.clone(),
                // Feedback only survives re-derivation on a byte-identical item,
                // so this holds for every record the API can produce; it is
                // computed rather than asserted so a hand-edited session reports
                // itself honestly.
                current: feedback.item_digest == item.digest,
            });
        }
        records.sort_by(|a, b| a.symbol_key.cmp(&b.symbol_key));
        Ok(records)
    }

    /// Write the collaborative feedback export into the repository.
    pub fn export_feedback(&self) -> Result<FeedbackExport> {
        let session = self.require_session()?;
        let export = FeedbackExport {
            schema_version: FEEDBACK_SCHEMA_VERSION,
            repository_id: session.repository_id.clone(),
            surface_digest: session.current_surface_digest.clone(),
            records: Self::records_of(&session)?,
        };
        export.write(&self.paths)?;
        Ok(export)
    }

    /// Locate a symbol's Markdown note.
    pub fn note(&self, key: &SymbolKey) -> Result<NoteLocation> {
        crate::notes::locate(&self.paths, key)
    }

    /// Write a symbol note, optionally refusing when it changed since it was read.
    pub fn write_note(
        &self,
        key: &SymbolKey,
        body: &str,
        expect_digest: Option<&str>,
    ) -> Result<NoteLocation> {
        crate::notes::write_body_if_unchanged(&self.paths, key, body, expect_digest)
    }

    /// Replace the signed labels attached to exactly one symbol.
    ///
    /// Labels live in [`Policy::labels`] and are therefore covered by the policy
    /// digest, which is why this operation belongs to core: no client may write
    /// `policy.toml` itself.
    ///
    /// # Consequences a client must handle
    ///
    /// - **Verification breaks until the change is signed.** The policy digest
    ///   moves, so [`Workspace::verify`] answers
    ///   [`ErrorCode::PolicyChanged`]. One signature covers both the new policy
    ///   digest and the new surface digest.
    /// - **The labelled symbol reopens for review.** That is required behavior,
    ///   not a side effect: a label is part of that symbol's canonical content,
    ///   so changing it changes what was approved. Every other symbol keeps its
    ///   decision, because every other item digest is unchanged.
    /// - **The previous session revision is dead.** A client still holding it
    ///   gets [`ErrorCode::SessionStale`] on its next write and must re-read.
    ///
    /// The caller's own cached policy is also stale afterwards; a caller that
    /// keeps this `Workspace` should call [`Workspace::reload_policy`].
    ///
    /// # No invented hierarchy
    ///
    /// A label never becomes a parent, a grouping node, or a node of any kind.
    /// It is one sorted field of one existing node, applied by `scan` through
    /// [`Policy::labels_for`], which matches an exact canonical key and nothing
    /// else.
    pub fn set_labels(&self, key: &SymbolKey, values: &[String]) -> Result<ReviewSession> {
        // The policy on disk is the authority, not the cached field: this method
        // rewrites `policy.toml`, so a caller that already set a label through
        // this handle holds a stale copy, and editing that copy would silently
        // drop the earlier binding.
        let policy = Policy::load(&self.paths.policy())?;

        // A label on a key that is not in the surface would apply to nothing,
        // forever and silently. A typo that quietly does nothing is worse than
        // a refusal; deliberately forward-declaring a label means editing the
        // policy by hand.
        let scan = crate::scan::scan(&self.paths, &policy)?;
        if scan.surface.get(key).is_none() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!(
                    "{key} is not a symbol in the current surface, so a label on it would never \
                     apply to anything"
                ),
            )
            .with_detail(ErrorDetail::Symbol(key.to_string())));
        }

        let mut values: Vec<String> = values
            .iter()
            .map(|value| crate::canonical::normalize_one_line(value))
            .filter(|value| !value.is_empty())
            .collect();
        values.sort();
        values.dedup();

        let mut policy = policy;
        policy.labels.retain(|binding| &binding.symbol_key != key);
        // An empty list removes the binding rather than storing one, so two
        // policies that say the same thing hash the same.
        if !values.is_empty() {
            policy.labels.push(LabelBinding { symbol_key: key.clone(), values });
        }
        policy.normalized().save(&self.paths.policy())?;

        // The cached policy on `&self` is now stale, and the rescan below must
        // run under the policy that is actually on disk — that is the one the
        // digest, and therefore the signature, will cover.
        let refreshed = Workspace {
            paths: self.paths.clone(),
            user: self.user.clone(),
            policy: Policy::load(&self.paths.policy())?,
        };
        refreshed.refresh_session()
    }

    /// Rescan, recheck readiness, sign the exact statement, and store evidence.
    ///
    /// Refuses to sign a stale session: the freshly derived item set must match
    /// what was reviewed, every item must be approved, and no item may carry
    /// unresolved feedback or a missing required summary.
    ///
    /// # What the signature covers
    ///
    /// The surface bytes handed to `ApprovedState::store` are the ones
    /// [`crate::scan::scan`] canonicalized in this call, and the statement bytes
    /// handed to the signer are the ones stored beside them. Nothing is
    /// re-serialized between hashing, signing, and storing, and no second scan
    /// intervenes. So the bytes the reviewer's decisions were derived from, the
    /// bytes the key signed, the bytes on disk, and the bytes `verify` rebuilds
    /// and compares are one and the same — a signature can never come to cover
    /// something other than what was displayed.
    pub fn sign(&self, signer: &dyn Signer, options: &SignOptions) -> Result<SignOutcome> {
        // 1. What was reviewed, captured before the refresh overwrites it.
        let reviewed = self.session()?;

        // 2. A fresh scan and a re-derived session. Never sign what was last
        //    persisted: between the last mutation and now, the source may have
        //    changed under the reviewer.
        let (scan, session) = self.refresh()?;

        // 3. The reviewed item set must be the current one. Decisions carry over
        //    only on byte-identical items, so a difference here means the
        //    reviewer decided about symbols that no longer describe the source.
        if let Some(reviewed) = &reviewed {
            let before: BTreeSet<String> = reviewed.item_digests().into_iter().collect();
            let after: BTreeSet<String> = session.item_digests().into_iter().collect();
            if before != after {
                let appeared = after.difference(&before).count();
                let disappeared = before.difference(&after).count();
                return Err(Error::new(
                    ErrorCode::NotReadyToSign,
                    format!(
                        "the source changed since it was reviewed: {appeared} review item(s) \
                         appeared and {disappeared} disappeared. The session has been refreshed; \
                         review it again before signing."
                    ),
                ));
            }
        }

        // 4. Every current item decided, with nothing outstanding.
        let readiness = session.readiness();
        if !readiness.ready {
            return Err(not_ready_error(&readiness));
        }

        // 5. Baseline is always explicit, and there is only ever one.
        let approved = self.approved()?;
        match (&approved, options.allow_baseline) {
            (None, false) => {
                return Err(Error::new(
                    ErrorCode::NoBaseline,
                    "this repository has no signed surface yet; adopting an existing repository \
                     is never implicit, so the first approval requires an explicit baseline",
                ))
            }
            (Some(state), true) => {
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "a baseline was requested but this repository already has one \
                         (approval #{}); a baseline is the first approval and there can only be \
                         one. Sign this as a change instead.",
                        state.statement.sequence
                    ),
                ))
            }
            _ => {}
        }

        // 6. The statement binds this exact policy and this exact surface.
        let hint = options.signer_hint.clone().or_else(|| signer.hint());
        let statement = crate::approval::build_statement(
            &self.policy.repository_id,
            &scan.policy_digest,
            &scan.surface_digest,
            approved.as_ref().map(|state| &state.statement),
            hint.as_deref(),
        );

        // 7. Sign the canonical bytes, and store those same bytes.
        let statement_bytes = statement.signing_bytes()?;
        let signature = signer.sign(&statement_bytes)?;
        ApprovedState::store(&self.paths, &scan.surface_bytes, &statement_bytes, &signature)?;

        Ok(SignOutcome {
            surface_digest: statement.surface_sha256.clone(),
            sequence: statement.sequence,
            signer_fingerprint: signer.hint().filter(|hint| is_fingerprint(hint)),
            statement,
        })
    }

    /// Verify current source against stored evidence and an externally trusted key.
    pub fn verify(
        &self,
        trusted: &TrustedKeys,
        options: &VerifyOptions,
    ) -> Result<VerificationOutcome> {
        crate::verify::verify(&self.paths, trusted, options)
    }

    /// The path of the collaborative feedback export.
    pub fn feedback_export_path(&self) -> PathBuf {
        self.paths.feedback_export()
    }
}

/// Whether a signer hint is a key fingerprint rather than a free-form identity.
///
/// An external signer's hint is its command name, which would be a lie in a
/// field the CLI and the web application render as a key identity.
fn is_fingerprint(hint: &str) -> bool {
    hint.starts_with("SHA256:") || hint.starts_with("MD5:")
}

/// Name every item that blocks signing, grouped by why it blocks.
fn not_ready_error(readiness: &SigningReadiness) -> Error {
    let mut clauses: Vec<String> = Vec::new();
    for (label, ids) in [
        ("awaiting a decision", &readiness.pending),
        ("carrying unresolved feedback", &readiness.feedback_requested),
        ("missing a required summary", &readiness.incomplete),
    ] {
        if !ids.is_empty() {
            clauses.push(format!("{} {label}: {}", ids.len(), ids.join(", ")));
        }
    }

    let details = readiness
        .pending
        .iter()
        .chain(readiness.feedback_requested.iter())
        .chain(readiness.incomplete.iter())
        .map(|id| ErrorDetail::Item(id.clone()));

    Error::new(
        ErrorCode::NotReadyToSign,
        format!("the review session is not ready to sign — {}", clauses.join("; ")),
    )
    .with_details(details)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::process::{Command, Stdio};

    use crate::canonical::NORMALIZATION_VERSION;
    use crate::extractor::native::NativeExtractorDocument;
    use crate::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
    use crate::policy::{
        default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
        GeneratedCodePolicy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
    };
    use crate::signing::{signer_for, SignerConfig};
    use crate::symbol::{CanonicalNode, Origin, Shape, ShapeForm, SymbolKind, Visibility};

    /// The extractor identity the fixture policy pins.
    const PINNED: &str = "sg-workspace-test 1.0.0";

    /// A repository whose only extractor is a `/bin/sh` script printing a
    /// native-protocol document, so the whole lifecycle runs with no language
    /// indexer installed.
    ///
    /// Rewriting that document is how a test changes what the repository
    /// declares; rewriting `src/lib.rs` changes source bytes without changing
    /// the declared surface.
    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        user: UserPaths,
        document: PathBuf,
        keys: PathBuf,
    }

    impl Fixture {
        fn new() -> Fixture {
            let dir = tempfile::tempdir().expect("temp dir");
            let root = dir.path().join("repo");
            // A nested directory with no source in it, for the discovery test.
            std::fs::create_dir_all(root.join("src/deep")).expect("src dir");
            std::fs::write(root.join("src/lib.rs"), b"pub struct Widget;\n").expect("source");
            // Canonicalized so macOS `/var` -> `/private/var` cannot make
            // `RepoPaths::discover` disagree with the path a test wrote.
            let root = root.canonicalize().expect("canonical root");

            let harness = dir.path().join("harness");
            std::fs::create_dir_all(&harness).expect("harness dir");
            let document = harness.join("document.json");
            let script = harness.join("extract.sh");
            std::fs::write(&script, format!("#!/bin/sh\ncat '{}'\n", document.display()))
                .expect("extractor script");

            let user = UserPaths { root: dir.path().join("home") };
            let keys = dir.path().join("keys");

            let fixture = Fixture { _dir: dir, root, user, document, keys };
            fixture.declare(&["Widget"]);
            fixture
                .policy(&script)
                .save(&RepoPaths::new(&fixture.root).policy())
                .expect("policy saves");
            fixture
        }

        fn policy(&self, script: &Path) -> Policy {
            Policy {
                format_version: POLICY_FORMAT_VERSION,
                repository_id: "sg-workspace-test".into(),
                normalization_version: NORMALIZATION_VERSION,
                roots: vec!["src".into()],
                exclude: default_exclude_globs(),
                source_globs: default_source_globs(),
                extractors: vec![ExtractorConfig {
                    id: "native".into(),
                    language: "rust".into(),
                    preset: None,
                    protocol: ExtractorProtocol::Native,
                    command: vec!["/bin/sh".into(), script.display().to_string()],
                    // Empty, so `resolve_version` returns the pinned value and
                    // no test depends on an installed executable's version.
                    version_command: Vec::new(),
                    pinned_version: PINNED.into(),
                    output_path: None,
                    claims: vec!["**/*.rs".into()],
                    timeout_secs: 30,
                    unindexed_files: UnindexedFilePolicy::Fail,
                    env: Vec::new(),
                }],
                symbol_kinds: SymbolKindPolicy::default(),
                generated_code: GeneratedCodePolicy::Exclude,
                labels: Vec::new(),
            }
        }

        /// Replace the declared surface with a package plus the named structs.
        fn declare(&self, names: &[&str]) {
            let mut candidates = vec![candidate(
                "rust::pkg:demo",
                "demo",
                SymbolKind::Package,
                None,
                ShapeForm::Container,
            )];
            for name in names {
                candidates.push(candidate(
                    &format!("rust::pkg:demo/struct:{name}"),
                    name,
                    SymbolKind::Struct,
                    Some("rust::pkg:demo"),
                    ShapeForm::TypeDecl,
                ));
            }
            let document = NativeExtractorDocument {
                contract_version: EXTRACTOR_CONTRACT_VERSION,
                tool_version: PINNED.into(),
                processed_files: vec!["src/lib.rs".into()],
                candidates,
                diagnostics: Vec::new(),
                supports_generated_origin: false,
                fatal_errors: Vec::new(),
            };
            std::fs::write(
                &self.document,
                serde_json::to_vec(&document).expect("document serializes"),
            )
            .expect("write document");
        }

        fn workspace(&self) -> Workspace {
            Workspace::open_at(&self.root)
                .expect("repository opens")
                .with_user(self.user.clone())
        }

        /// A signer over a fresh ed25519 key, plus the trusted set holding its
        /// public half. `None` when this machine has no usable `ssh-keygen`.
        fn signer(&self) -> Option<(Box<dyn Signer>, TrustedKeys)> {
            std::fs::create_dir_all(&self.keys).expect("key dir");
            let private = self.keys.join("id");
            if private.exists() {
                std::fs::remove_file(&private).expect("stale key");
            }
            let status = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "workspace@test", "-f"])
                .arg(&private)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match status {
                Ok(status) if status.success() => {}
                _ => {
                    eprintln!("skipping workspace signing test: ssh-keygen is not available");
                    return None;
                }
            }
            let public = private.with_extension("pub");
            let trusted = TrustedKeys::from_path(&public).expect("public key is trusted");
            let signer = signer_for(&SignerConfig::Ssh {
                key_path: private,
                use_agent: false,
            })
            .expect("signer builds");
            Some((signer, trusted))
        }
    }

    /// Every test that signs opens with this; `return` skips rather than fails.
    macro_rules! signer_or_skip {
        ($fixture:expr) => {
            match $fixture.signer() {
                Some(pair) => pair,
                None => return,
            }
        };
    }

    fn candidate(
        key: &str,
        name: &str,
        kind: SymbolKind,
        parent: Option<&str>,
        form: ShapeForm,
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
                summary: Some(format!("The {name} declaration.")),
                shape: Shape { form, ..Shape::default() },
                resolved_type_references: Vec::new(),
                labels: Vec::new(),
                origin: Origin::SourceAuthored,
            },
            location: Some(crate::symbol::SourceLocation {
                path: "src/lib.rs".into(),
                start_line: 0,
                start_column: 0,
            }),
        }
    }

    /// Approve every item in the persisted session, returning the last one.
    fn approve_all(workspace: &Workspace) -> ReviewSession {
        let session = workspace.session().expect("session loads").expect("session exists");
        let mut latest = session.clone();
        for item in &session.items {
            latest = workspace.approve(&item.id, None).expect("approves");
        }
        latest
    }

    /// A repository with a signed baseline over its current surface.
    fn signed_baseline(fixture: &Fixture) -> Option<(Workspace, TrustedKeys, SignOutcome)> {
        let (signer, trusted) = fixture.signer()?;
        let workspace = fixture.workspace();
        workspace.refresh_session().expect("session derives");
        approve_all(&workspace);
        let outcome = workspace
            .sign(signer.as_ref(), &SignOptions { allow_baseline: true, signer_hint: None })
            .expect("baseline signs");
        Some((workspace, trusted, outcome))
    }

    #[test]
    fn open_walks_up_from_a_nested_subdirectory() {
        let fixture = Fixture::new();
        let workspace = Workspace::open(&fixture.root.join("src/deep")).expect("discovers");
        assert_eq!(workspace.root(), fixture.root);
        assert_eq!(workspace.policy().repository_id, "sg-workspace-test");
    }

    #[test]
    fn an_uninitialized_directory_is_not_initialized() {
        let dir = tempfile::tempdir().expect("temp dir");
        let err = Workspace::open_at(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotInitialized);
        assert!(err.message.contains("symbol-gate init"), "{}", err.message);

        let err = Workspace::open(dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotInitialized);
    }

    #[test]
    fn status_on_a_fresh_repository_is_an_unapproved_baseline() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let status = workspace.status().expect("status");

        assert!(!status.approved);
        assert!(status.approval.is_none());
        assert_eq!(status.approval_kind, ApprovalKind::Baseline);
        // The whole surface is new work: one package plus one struct.
        assert_eq!((status.added, status.removed, status.changed), (2, 0, 0));
        assert_eq!(status.covered_files, 1);
        assert_eq!(status.session_revision, None);
        assert!(status.readiness.is_none());
        assert_eq!(status.repository_id, "sg-workspace-test");
    }

    #[test]
    fn refresh_then_approve_changes_the_reported_readiness() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();

        let session = workspace.refresh_session().expect("derives");
        assert_eq!(session.items.len(), 2);
        assert_eq!(session.revision, 1);
        // Inspection metadata from the same scan reaches the client.
        assert!(session.items.iter().all(|item| item.location.is_some()));

        let status = workspace.status().expect("status");
        let readiness = status.readiness.expect("session exists");
        assert!(!readiness.ready);
        assert_eq!(readiness.pending.len(), 2);
        assert_eq!(status.session_revision, Some(1));

        let latest = approve_all(&workspace);
        assert_eq!(latest.revision, 3);

        let status = workspace.status().expect("status");
        assert!(status.readiness.expect("session exists").ready);
        assert_eq!(status.session_revision, Some(3));
        // Approval is review state, never approval evidence.
        assert!(!status.approved);
    }

    #[test]
    fn approve_with_a_stale_revision_is_refused_and_changes_nothing() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        let item = session.items[0].id.clone();

        let err = workspace.approve(&item, Some(session.revision + 7)).unwrap_err();
        assert_eq!(err.code, ErrorCode::SessionStale);

        let persisted = workspace.session().expect("loads").expect("exists");
        assert_eq!(persisted.revision, session.revision);
        assert!(persisted.items.iter().all(|i| i.decision == Decision::Pending));
    }

    #[test]
    fn mutating_without_a_session_is_session_missing() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();

        for err in [
            workspace.approve("item-anything", None).unwrap_err(),
            workspace.unapprove("item-anything", None).unwrap_err(),
            workspace.request_feedback("item-anything", "say more", None).unwrap_err(),
            workspace.clear_feedback("item-anything", None).unwrap_err(),
            workspace.feedback_records().unwrap_err(),
            workspace.export_feedback().unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::SessionMissing);
            assert!(err.message.contains("review start"), "{}", err.message);
        }
    }

    #[test]
    fn mutating_does_not_rescan() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        let reviewed: Vec<String> = session.item_digests();

        // The source moves under the reviewer between reading an item and
        // deciding on it. The decision must still land on the item they saw.
        fixture.declare(&["Widget", "Gadget"]);
        let after = workspace.approve(&session.items[0].id, None).expect("approves");

        assert_eq!(after.item_digests(), reviewed);
        let persisted = workspace.session().expect("loads").expect("exists");
        assert_eq!(persisted.item_digests(), reviewed);
        assert_eq!(persisted.items.len(), 2);
    }

    #[test]
    fn signing_a_fresh_repository_without_an_explicit_baseline_is_refused() {
        let fixture = Fixture::new();
        let (signer, _trusted) = signer_or_skip!(fixture);
        let workspace = fixture.workspace();
        workspace.refresh_session().expect("derives");
        approve_all(&workspace);

        let err = workspace.sign(signer.as_ref(), &SignOptions::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoBaseline);
        assert!(err.message.contains("baseline"), "{}", err.message);
        assert!(!workspace.paths().statement().exists());
    }

    #[test]
    fn a_second_baseline_is_refused() {
        let fixture = Fixture::new();
        let Some((workspace, _trusted, _outcome)) = signed_baseline(&fixture) else {
            return;
        };
        let (signer, _) = signer_or_skip!(fixture);

        fixture.declare(&["Widget", "Gadget"]);
        workspace.refresh_session().expect("derives");
        approve_all(&workspace);

        let err = workspace
            .sign(signer.as_ref(), &SignOptions { allow_baseline: true, signer_hint: None })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("only be one"), "{}", err.message);
    }

    #[test]
    fn signing_with_a_pending_item_names_it() {
        let fixture = Fixture::new();
        let (signer, _trusted) = signer_or_skip!(fixture);
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        // Decide on all but one.
        workspace.approve(&session.items[0].id, None).expect("approves");
        let undecided = session.items[1].id.clone();

        let err = workspace
            .sign(signer.as_ref(), &SignOptions { allow_baseline: true, signer_hint: None })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotReadyToSign);
        assert!(err.message.contains(&undecided), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Item(undecided)));
        assert!(!workspace.paths().statement().exists());
    }

    #[test]
    fn signing_with_unresolved_feedback_is_refused() {
        let fixture = Fixture::new();
        let (signer, _trusted) = signer_or_skip!(fixture);
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        approve_all(&workspace);
        let flagged = session.items[1].id.clone();
        workspace.request_feedback(&flagged, "Name this after what it does.", None).expect("flags");

        let err = workspace
            .sign(signer.as_ref(), &SignOptions { allow_baseline: true, signer_hint: None })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotReadyToSign);
        assert!(err.message.contains("unresolved feedback"), "{}", err.message);
        assert!(err.message.contains(&flagged), "{}", err.message);

        // Clearing it returns the item to pending, never to approved.
        let cleared = workspace.clear_feedback(&flagged, None).expect("clears");
        assert_eq!(cleared.item(&flagged).expect("item").decision, Decision::Pending);
    }

    #[test]
    fn a_signed_baseline_verifies_against_the_trusted_key() {
        let fixture = Fixture::new();
        let Some((workspace, trusted, outcome)) = signed_baseline(&fixture) else {
            return;
        };

        assert_eq!(outcome.sequence, 1);
        assert_eq!(outcome.statement.approval_kind, ApprovalKind::Baseline);
        assert!(outcome.statement.previous_surface_sha256.is_none());
        assert_eq!(
            outcome.signer_fingerprint.as_deref().map(|f| f.starts_with("SHA256:")),
            Some(true)
        );

        let verified = workspace.verify(&trusted, &VerifyOptions::default()).expect("verifies");
        assert_eq!(verified.surface_digest, outcome.surface_digest);
        assert_eq!(verified.sequence, 1);

        let status = workspace.status().expect("status");
        assert!(status.approved);
        assert_eq!(status.approval_kind, ApprovalKind::Change);
        assert_eq!((status.added, status.removed, status.changed), (0, 0, 0));
    }

    #[test]
    fn a_body_only_change_keeps_the_signature_valid() {
        let fixture = Fixture::new();
        let Some((workspace, trusted, outcome)) = signed_baseline(&fixture) else {
            return;
        };

        // Source bytes change; the declared surface does not.
        std::fs::write(
            fixture.root.join("src/lib.rs"),
            b"pub struct Widget;\n\nimpl Widget {\n    fn helper(&self) -> u8 { 7 }\n}\n",
        )
        .expect("rewrite source");

        let verified = workspace.verify(&trusted, &VerifyOptions::default()).expect("verifies");
        assert_eq!(verified.surface_digest, outcome.surface_digest);
    }

    #[test]
    fn a_source_change_after_review_refuses_to_sign() {
        let fixture = Fixture::new();
        let (signer, _trusted) = signer_or_skip!(fixture);
        let workspace = fixture.workspace();
        workspace.refresh_session().expect("derives");
        approve_all(&workspace);

        // A new declaration appears after the reviewer finished.
        fixture.declare(&["Widget", "Gadget"]);

        let err = workspace
            .sign(signer.as_ref(), &SignOptions { allow_baseline: true, signer_hint: None })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotReadyToSign);
        assert!(err.message.contains("source changed"), "{}", err.message);
        assert!(err.message.contains("1 review item(s) appeared"), "{}", err.message);
        assert!(!workspace.paths().statement().exists());

        // The refreshed session is what the reviewer now sees.
        let persisted = workspace.session().expect("loads").expect("exists");
        assert_eq!(persisted.items.len(), 3);
    }

    #[test]
    fn feedback_records_carry_everything_an_agent_needs() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        let target = session
            .items
            .iter()
            .find(|item| item.symbol_key.as_str().ends_with("struct:Widget"))
            .expect("the struct item")
            .clone();
        workspace
            .request_feedback(&target.id, "Widget is too vague; say what it wraps.", None)
            .expect("records feedback");

        let records = workspace.feedback_records().expect("records");
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.item_id, target.id);
        assert_eq!(record.symbol_key, target.symbol_key);
        assert_eq!(record.ancestors, vec![SymbolKey::new("rust::pkg:demo")]);
        assert_eq!(record.message, "Widget is too vague; say what it wraps.");
        assert_eq!(record.item_digest, target.digest);
        assert_eq!(record.note_path, target.note_path);
        assert!(record.current);

        let export = workspace.export_feedback().expect("export writes");
        assert_eq!(export.records, records);
        assert_eq!(export.repository_id, "sg-workspace-test");
        assert_eq!(export.surface_digest, session.current_surface_digest);
        assert!(workspace.feedback_export_path().is_file());

        let reread = FeedbackExport::read(workspace.paths()).expect("reads").expect("exists");
        assert_eq!(reread, export);

        // Clearing the concern empties the next export.
        workspace.clear_feedback(&target.id, None).expect("clears");
        assert!(workspace.feedback_records().expect("records").is_empty());
    }

    #[test]
    fn unapprove_round_trips_and_leaves_other_decisions_intact() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let session = workspace.refresh_session().expect("derives");
        let (first, second) = (session.items[0].id.clone(), session.items[1].id.clone());
        let approved = approve_all(&workspace);
        assert!(approved.readiness().ready);

        let after = workspace.unapprove(&first, Some(approved.revision)).expect("unapproves");
        assert_eq!(after.item(&first).expect("item").decision, Decision::Pending);
        assert_eq!(after.item(&second).expect("item").decision, Decision::Approved);
        assert_eq!(after.revision, approved.revision + 1);
        assert!(!after.readiness().ready);
        assert_eq!(after.readiness().pending, vec![first.clone()]);

        // Persisted, and re-approving returns the session to signable.
        let persisted = workspace.session().expect("loads").expect("exists");
        assert_eq!(persisted.item(&first).expect("item").decision, Decision::Pending);
        assert!(workspace.approve(&first, Some(after.revision)).expect("re-approves").readiness().ready);
    }

    #[test]
    fn unapprove_with_a_stale_revision_is_refused() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        workspace.refresh_session().expect("derives");
        let approved = approve_all(&workspace);

        let err = workspace.unapprove(&approved.items[0].id, Some(approved.revision - 1)).unwrap_err();
        assert_eq!(err.code, ErrorCode::SessionStale);
        let persisted = workspace.session().expect("loads").expect("exists");
        assert_eq!(persisted.revision, approved.revision);
        assert!(persisted.items.iter().all(|i| i.decision == Decision::Approved));
    }

    #[test]
    fn a_label_on_a_symbol_outside_the_surface_is_refused() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let absent = SymbolKey::new("rust::pkg:demo/struct:Imaginary");

        let err = workspace.set_labels(&absent, &["public-api".into()]).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("struct:Imaginary"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Symbol(absent.to_string())));
        // The policy on disk is untouched.
        assert!(workspace.policy().labels.is_empty());
        assert!(Policy::load(&workspace.paths().policy()).expect("loads").labels.is_empty());
    }

    #[test]
    fn labelling_reopens_exactly_the_labelled_symbol() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let widget = SymbolKey::new("rust::pkg:demo/struct:Widget");
        let package = SymbolKey::new("rust::pkg:demo");

        workspace.refresh_session().expect("derives");
        let approved = approve_all(&workspace);
        let package_item = approved
            .items
            .iter()
            .find(|item| item.symbol_key == package)
            .expect("package item")
            .clone();

        let relabelled = workspace
            .set_labels(&widget, &["security-sensitive".into()])
            .expect("labels are set");

        assert_eq!(relabelled.items.len(), 2);
        let widget_item =
            relabelled.items.iter().find(|i| i.symbol_key == widget).expect("widget item");
        // Its canonical content moved, so the reviewer's earlier decision about
        // the old content does not carry.
        assert_eq!(widget_item.decision, Decision::Pending);
        assert_eq!(widget_item.after.as_ref().expect("current node").labels, ["security-sensitive"]);

        // Nothing else moved: the package's item digest is byte-identical and
        // keeps its decision.
        let unchanged =
            relabelled.items.iter().find(|i| i.symbol_key == package).expect("package item");
        assert_eq!(unchanged.digest, package_item.digest);
        assert_eq!(unchanged.decision, Decision::Approved);
        assert!(unchanged.after.as_ref().expect("current node").labels.is_empty());

        // Clearing the label reopens it again, and leaves no empty binding.
        let approved = approve_all(&workspace);
        assert!(approved.readiness().ready);
        let cleared = workspace.set_labels(&widget, &[]).expect("labels are cleared");
        let widget_item =
            cleared.items.iter().find(|i| i.symbol_key == widget).expect("widget item");
        assert_eq!(widget_item.decision, Decision::Pending);
        assert!(widget_item.after.as_ref().expect("current node").labels.is_empty());
        assert_eq!(
            cleared.items.iter().find(|i| i.symbol_key == package).expect("package").decision,
            Decision::Approved
        );
        assert!(Policy::load(&workspace.paths().policy()).expect("loads").labels.is_empty());
    }

    #[test]
    fn labelling_a_second_symbol_keeps_the_first_binding() {
        // The handle's cached policy is stale the moment the first call returns,
        // so a second call must rebase on what is actually on disk.
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let widget = SymbolKey::new("rust::pkg:demo/struct:Widget");
        let package = SymbolKey::new("rust::pkg:demo");

        workspace.set_labels(&widget, &["security-sensitive".into()]).expect("first label");
        workspace.set_labels(&package, &["public-api".into()]).expect("second label");

        let policy = Policy::load(&workspace.paths().policy()).expect("loads");
        assert_eq!(policy.labels_for(&widget), ["security-sensitive"]);
        assert_eq!(policy.labels_for(&package), ["public-api"]);
    }

    #[test]
    fn a_label_never_becomes_a_node() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let widget = SymbolKey::new("rust::pkg:demo/struct:Widget");
        let before = workspace.scan().expect("scans").surface;

        workspace
            .set_labels(&widget, &["security-sensitive".into(), "public-api".into()])
            .expect("labels are set");

        let mut workspace = workspace;
        workspace.reload_policy().expect("policy reloads");
        let after = workspace.scan().expect("scans").surface;

        // No node appeared, and no key anywhere mentions a label value: a label
        // is a field of one existing node, never a parent or a grouping.
        assert_eq!(after.len(), before.len());
        for node in &after.nodes {
            for value in ["security-sensitive", "public-api"] {
                assert!(
                    !node.key.as_str().contains(value),
                    "label value {value} leaked into key {}",
                    node.key
                );
                assert!(
                    node.parent_key.as_ref().is_none_or(|p| !p.as_str().contains(value)),
                    "label value {value} leaked into a parent of {}",
                    node.key
                );
            }
        }
        assert_eq!(
            after.get(&widget).expect("widget").labels,
            ["public-api", "security-sensitive"]
        );
    }

    #[test]
    fn a_label_edit_moves_the_policy_digest_and_ordering_does_not() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let widget = SymbolKey::new("rust::pkg:demo/struct:Widget");
        let digest = |workspace: &Workspace| {
            Policy::load(&workspace.paths().policy()).expect("loads").digest().expect("digest")
        };

        let unlabelled = digest(&workspace);
        workspace
            .set_labels(&widget, &["security-sensitive".into(), "public-api".into()])
            .expect("labels are set");
        let labelled = digest(&workspace);
        assert_ne!(labelled, unlabelled, "a label edit must force reapproval");

        // The same label set in a different order, with noise the normalizer
        // removes, is the same policy and must hash the same.
        workspace
            .set_labels(&widget, &["  public-api  ".into(), "security-sensitive".into(), "public-api".into(), "  ".into()])
            .expect("labels are set");
        assert_eq!(digest(&workspace), labelled);

        // And clearing returns exactly to where it started.
        workspace.set_labels(&widget, &[]).expect("labels are cleared");
        assert_eq!(digest(&workspace), unlabelled);
    }

    #[test]
    fn note_writes_honor_the_expected_digest() {
        let fixture = Fixture::new();
        let workspace = fixture.workspace();
        let key = SymbolKey::new("rust::pkg:demo/struct:Widget");

        assert!(!workspace.note(&key).expect("locates").exists);

        // `None` writes unconditionally, including the first time.
        let first = workspace.write_note(&key, "First pass.\n", None).expect("writes");
        assert!(first.exists);
        let digest = first.content_digest.clone().expect("digest");

        let stale = "0".repeat(64);
        let err = workspace.write_note(&key, "Clobbered.\n", Some(&stale)).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert!(crate::notes::read(workspace.paths(), &key)
            .expect("reads")
            .expect("exists")
            .body
            .contains("First pass."));

        let second = workspace
            .write_note(&key, "Second pass.\n", Some(&digest))
            .expect("conditional write succeeds");
        assert_ne!(second.content_digest, first.content_digest);
    }
}
