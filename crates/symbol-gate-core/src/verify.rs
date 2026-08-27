//! Independent verification of current source against signed approval evidence.
//!
//! Verification always reruns extractors and rebuilds the surface. It never
//! trusts a cached current surface, and never accepts a trust key named by
//! repository contents.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::approval::ApprovedState;
use crate::diff::{DiffOp, SurfaceDiff};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::policy::Policy;
use crate::signing::{SignatureCheck, TrustedKeys};
use crate::store::{RepoPaths, UserPaths};

/// Schema version of the verification result document.
pub const VERIFY_SCHEMA_VERSION: u32 = 1;

/// Most `ErrorDetail::Symbol` entries attached to one `SurfaceMismatch`.
///
/// A wholesale surface replacement would otherwise produce an error document
/// larger than the surface it describes; the elided count is still reported.
const MAX_MISMATCH_DETAILS: usize = 50;

/// Caller-supplied constraints beyond a plain signature check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyOptions {
    /// Refuse approvals whose sequence is below this value.
    ///
    /// Without it, reverting a repository to an older validly signed surface
    /// verifies, because that surface really was approved.
    pub min_sequence: Option<u64>,
    /// Require the approved surface digest to equal this exact value.
    pub expect_surface: Option<String>,
}

/// A successful verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationOutcome {
    /// Result schema version.
    pub schema_version: u32,
    /// The repository identity that was verified.
    pub repository_id: String,
    /// The exact surface digest that both the signature and fresh source agree on.
    pub surface_digest: String,
    /// The policy digest that both the signature and current policy agree on.
    pub policy_digest: String,
    /// The approval sequence that was accepted.
    pub sequence: u64,
    /// Which trusted key signed, and where that key came from.
    pub signature: SignatureCheck,
    /// Number of in-scope source files that were classified and indexed.
    pub covered_files: usize,
    /// Honest statement of what the signature does and does not prove.
    pub proof_note: String,
}

/// The standard honest description of what a valid signature establishes.
pub const PROOF_NOTE: &str = "The authorized private key signed this exact canonical surface and policy. \
This proves key possession, not that any particular person or account reviewed the change.";

/// Verify current source against stored approval evidence and a trusted key.
///
/// Order of operations is fixed: load the external key, check the signature,
/// check stored hashes, inventory coverage, rerun extractors, rebuild the
/// surface, then compare byte-for-byte.
///
/// # Trust boundary
///
/// `trusted` is supplied by the caller and is the only authority in play. This
/// function never reads a key, a key path, or a key fingerprint out of
/// `.symbol-gate/policy.toml` or any other repository file: the repository is
/// exactly what is under review, so anything it names about trust is worthless.
///
/// Two further conditions on `trusted` are enforced here rather than left to the
/// loader, so that no caller can reach this function having skipped them:
///
/// * the trust source must have been **named by the operator**, never picked up
///   by default from the user-local store — see
///   [`crate::signing::TrustedKeys::from_user_store`]; and
/// * the trust source must resolve **outside the repository under review** — see
///   [`crate::signing::TrustedKeys::ensure_outside_repository`].
///
/// Both are checked before the policy is read and long before any extractor
/// runs, so a repository can never spend our time, or run its own code, on
/// evidence we would have had no authority to believe.
///
/// # What this does not defend against
///
/// Symbol Gate does not sandbox extractors. Running [`crate::scan::scan`] — which
/// `verify` does, and which `scan`, `status`, `review start`, and `review sign`
/// also do — executes the repository's configured extractor commands as the
/// invoking user, with that user's full access to their own files. A hostile
/// repository can therefore rewrite user-local state: the trust store, the signer
/// configuration, and the review session. The checks above keep that from
/// deciding *this* verification, and the signature is checked before any
/// extractor starts, so nothing a repository runs can change the verdict of the
/// run it is part of. Nothing here protects the user's other state from a
/// repository they chose to scan.
///
/// # Freshness
///
/// The surface compared against the signature is always rebuilt by
/// [`crate::scan::scan`], which reruns every configured extractor. The
/// inspection-only scan sidecar under `.symbol-gate/work/`, and any surface
/// document the repository provides, are ignored as authority — they are
/// repository-controlled and could be made to agree with anything.
pub fn verify(
    paths: &RepoPaths,
    trusted: &TrustedKeys,
    options: &VerifyOptions,
) -> Result<VerificationOutcome> {
    // 1. No external key means there is nothing to verify against. Checked first
    //    so that a repository can never spend our time on work whose result we
    //    would have no authority to believe.
    if trusted.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "no trusted key was supplied from outside repository authority; \
             pass --trusted-key <path>. \
             A key named by repository files carries no authority, because the \
             repository under review controls those files.",
        ));
    }

    // 1a. The operator must have named the trust source. Falling back to the
    //     user-local store would let a repository that was merely *scanned* once
    //     append its own key there and be believed forever after.
    trusted.ensure_named()?;

    // 1b. And that source must not live inside the repository under review.
    //     Naming a path is not the same as the path being outside our subject:
    //     `--trusted-key .symbol-gate/reviewer.pub`, or a SYMBOL_GATE_HOME
    //     relocated into the checkout, are both the repository choosing its own
    //     auditor. Checked before the policy is read, so it costs nothing.
    trusted.ensure_outside_repository(&paths.root)?;

    // 2. Policy. Absence is "not initialized", not an unclassified I/O failure.
    let policy_path = paths.policy();
    let policy = match Policy::load(&policy_path) {
        Ok(policy) => policy,
        Err(err) if err.code == ErrorCode::Io && !policy_path.exists() => {
            return Err(Error::new(
                ErrorCode::NotInitialized,
                format!(
                    "{} does not exist; run `symbol-gate init`",
                    policy_path.display()
                ),
            )
            .with_detail(ErrorDetail::File(policy_path.display().to_string())));
        }
        Err(err) => return Err(err),
    };

    // 3. Stored evidence. `load` checks that the stored bytes hash to what the
    //    statement claims, so a torn write surfaces as invalid evidence rather
    //    than as a mismatch later.
    let state = load_evidence(paths)?;

    // 4. Signature before anything expensive: an unsigned or untrusted statement
    //    must not be able to make us run extractors on its behalf.
    let event = crate::nostr::Event::parse(&state.signature)?;
    let signature = crate::signing::verify_event(&event, trusted)?;

    // The event's `content` must be the exact statement bytes the rest of this
    // function reasons about. Without this, a signer could sign one statement
    // while a different one sat in `statement.json`.
    if event.content.as_bytes() != state.statement_bytes.as_slice() {
        return Err(Error::new(
            ErrorCode::ApprovalEvidenceInvalid,
            "the signed event's content is not the stored approval statement",
        ));
    }

    // Cross-repository replay, checked against the event's own `d` tag as well
    // as the statement below: both are covered by the signature, and agreeing
    // twice costs nothing.
    if event.tag("d") != Some(policy.repository_id.as_str()) {
        return Err(Error::new(
            ErrorCode::RepositoryMismatch,
            format!(
                "the approval event was signed for repository {:?}, not {:?}",
                event.tag("d").unwrap_or("<none>"),
                policy.repository_id
            ),
        ));
    }

    // 5. Cross-repository replay: evidence signed by the trusted key for a
    //    *different* repository is valid cryptography and still not evidence
    //    about this one.
    if state.statement.repository_id != policy.repository_id {
        return Err(Error::new(
            ErrorCode::RepositoryMismatch,
            format!(
                "approval evidence is for repository `{}` but this repository is `{}`",
                state.statement.repository_id, policy.repository_id
            ),
        ));
    }

    // 6. Caller-required freshness and pinning.
    if let Some(minimum) = options.min_sequence {
        if state.statement.sequence < minimum {
            return Err(Error::new(
                ErrorCode::ApprovalStale,
                format!(
                    "approval sequence {} is below the required minimum {minimum}",
                    state.statement.sequence
                ),
            ));
        }
    }
    if let Some(expected) = &options.expect_surface {
        if expected != &state.statement.surface_sha256 {
            return Err(Error::new(
                ErrorCode::SurfaceMismatch,
                format!(
                    "approved surface digest {} does not equal the required digest {expected}",
                    state.statement.surface_sha256
                ),
            ));
        }
    }

    // 7. Policy drift. The digest covers what may be extracted and how, so a
    //    changed policy invalidates the approval even when the surface it
    //    produces looks identical.
    let policy_digest = policy.digest()?;
    if policy_digest != state.statement.policy_sha256 {
        return Err(Error::new(
            ErrorCode::PolicyChanged,
            format!(
                "current policy digest {policy_digest} does not match the signed digest {}; \
                 a new human approval is required. The policy digest covers source roots, \
                 exclusions, source globs, reviewable symbol kinds, extractor ids, commands, \
                 pinned versions and claims, generated-code treatment, signed labels, and the \
                 normalization version.",
                state.statement.policy_sha256
            ),
        ));
    }

    // 8. Fresh extraction. Coverage and extraction failures propagate unchanged:
    //    a repository that cannot be fully indexed has not been verified.
    let scan_result = crate::scan::scan(paths, &policy)?;

    // 9. The comparison the whole product exists for.
    if scan_result.surface_digest != state.statement.surface_sha256 {
        // Deliberately the flat diff: verification reports every symbol that
        // differs from what was signed. Review narrowing decides who approves a
        // change, never whether a mismatch is reported.
        let diff = SurfaceDiff::compute(&state.surface, &scan_result.surface)?;
        return Err(surface_mismatch_error(
            &mismatch_report(&diff),
            &state.statement.surface_sha256,
            &scan_result.surface_digest,
        ));
    }
    if scan_result.surface_bytes != state.surface_bytes {
        // Equal digests over unequal canonical bytes cannot happen through any
        // ordinary path: `ApprovedState::load` already checked the stored bytes
        // against the stored digest. Refuse rather than pick a side.
        return Err(Error::new(
            ErrorCode::ApprovalEvidenceInvalid,
            format!(
                "stored surface bytes differ from the freshly built surface while both hash to {}; \
                 the stored approval evidence cannot be trusted",
                scan_result.surface_digest
            ),
        ));
    }

    Ok(VerificationOutcome {
        schema_version: VERIFY_SCHEMA_VERSION,
        repository_id: policy.repository_id,
        surface_digest: scan_result.surface_digest,
        policy_digest,
        sequence: state.statement.sequence,
        signature,
        covered_files: scan_result.coverage.files.len(),
        // Deliberately not a name, an email, or an account: the outcome reports
        // the key fingerprint above and claims nothing about who held it.
        proof_note: PROOF_NOTE.to_string(),
    })
}

/// Load stored approval evidence, mapping "nothing stored" to `NoBaseline`.
///
/// The all-absent case is answered without consulting the loader so that an
/// unapproved repository reports the actionable error rather than an I/O one. A
/// *partially* present set is still handed to [`ApprovedState::load`], which
/// classifies it as invalid evidence — a torn or tampered set must never read as
/// "not approved yet".
fn load_evidence(paths: &RepoPaths) -> Result<ApprovedState> {
    let components = [paths.approved_surface(), paths.statement(), paths.signature()];
    if components.iter().all(|path| !path.exists()) {
        return Err(no_baseline());
    }
    ApprovedState::load(paths)?.ok_or_else(no_baseline)
}

/// The single phrasing of "this repository has never been approved".
fn no_baseline() -> Error {
    Error::new(
        ErrorCode::NoBaseline,
        "no signed baseline exists; run `symbol-gate review sign`",
    )
}

/// Build the `SurfaceMismatch` failure, naming the symbols behind it.
///
/// CI reads the details, so the added, removed, and changed keys travel with the
/// error rather than only the two digests that failed to match.
fn surface_mismatch_error(report: &MismatchReport, signed: &str, current: &str) -> Error {
    let keys: Vec<&str> = report
        .added
        .iter()
        .chain(report.removed.iter())
        .map(String::as_str)
        .chain(report.changed.iter().map(|c| c.symbol_key.as_str()))
        .collect();

    let mut error = Error::new(
        ErrorCode::SurfaceMismatch,
        format!(
            "current source does not match the signed surface: {} added, {} removed, {} changed \
             (signed {signed}, current {current})",
            report.added.len(),
            report.removed.len(),
            report.changed.len()
        ),
    )
    .with_details(
        keys.iter()
            .take(MAX_MISMATCH_DETAILS)
            .map(|key| ErrorDetail::Symbol((*key).to_string())),
    );
    if keys.len() > MAX_MISMATCH_DETAILS {
        error = error.with_detail(ErrorDetail::Note(format!(
            "{} further differing symbols not listed",
            keys.len() - MAX_MISMATCH_DETAILS
        )));
    }
    error
}

/// Render the symbol-level difference behind a `SurfaceMismatch` failure.
///
/// Surfaced so CI output names the added, removed, and changed symbols rather
/// than only reporting that digests differ.
pub fn mismatch_report(diff: &SurfaceDiff) -> MismatchReport {
    let mut added: BTreeSet<String> = BTreeSet::new();
    let mut removed: BTreeSet<String> = BTreeSet::new();
    // Merged rather than appended: a repeated key must yield one entry carrying
    // every field reported for it, not two entries a reader has to reconcile.
    let mut changed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for item in &diff.items {
        let key = item.symbol_key.as_str().to_string();
        match item.operation {
            DiffOp::Added => {
                added.insert(key);
            }
            DiffOp::Removed => {
                removed.insert(key);
            }
            DiffOp::Changed => {
                changed
                    .entry(key)
                    .or_default()
                    .extend(item.changed_fields.iter().cloned());
            }
        }
    }

    MismatchReport {
        added: added.into_iter().collect(),
        removed: removed.into_iter().collect(),
        changed: changed
            .into_iter()
            .map(|(symbol_key, fields)| ChangedSymbol {
                symbol_key,
                fields: fields.into_iter().collect(),
            })
            .collect(),
    }
}

/// Load the trusted keys verification will accept approvals from.
///
/// `explicit` is the path the operator named on this invocation. When there is
/// none, `use_user_store` decides: `true` reads the user-local trust store
/// because the operator asked for it by other means, and `false` — the default a
/// caller should prefer — refuses rather than picking a trust root on the
/// operator's behalf.
///
/// Every source is checked against `paths` before it is returned, so a key file
/// inside the repository under review is refused here as well as in
/// [`verify`].
///
/// # Trust boundary
///
/// Repository *files* are never consulted: there is deliberately no policy field
/// or convention by which `.symbol-gate/` can name the key that will be used to
/// check it. That alone is not enough, because a repository does not have to
/// name the key — it can name, or relocate, the *directory the key is read
/// from*. `SYMBOL_GATE_HOME` is an ordinary environment variable, and whoever
/// writes the CI configuration sets it; a checkout can carry its own
/// `trusted_keys` and point Symbol Gate at it without ever mentioning a key.
/// So the containment check is on the resolved path, not on where the path came
/// from. A repository that could choose its own auditor is not audited.
pub fn load_trusted_keys(
    paths: &RepoPaths,
    explicit: Option<&Path>,
    user: &UserPaths,
    use_user_store: bool,
) -> Result<TrustedKeys> {
    let keys = match explicit {
        Some(path) => {
            if !path.exists() {
                return Err(Error::new(
                    ErrorCode::TrustedKeyMissing,
                    format!("trusted key file {} does not exist", path.display()),
                )
                .with_detail(ErrorDetail::File(path.display().to_string())));
            }
            TrustedKeys::from_path(path)?
        }
        None if use_user_store => {
            let store = user.trust_store();
            if !store.exists() {
                return Err(Error::new(
                    ErrorCode::TrustedKeyMissing,
                    format!(
                        "the user trust store {} was requested but does not exist; \
                         add a key with `symbol-gate trust add` or pass --trusted-key <path>",
                        store.display()
                    ),
                )
                .with_detail(ErrorDetail::File(store.display().to_string())));
            }
            // Named, because the operator asked for this store rather than
            // Symbol Gate reaching for it unprompted.
            TrustedKeys::from_named_user_store(user)?
        }
        None => {
            return Err(Error::new(
                ErrorCode::TrustedKeyMissing,
                format!(
                    "no trusted key was named. The user-local trust store at {} is not consulted \
                     by default: running any Symbol Gate command on a repository executes that \
                     repository's configured extractors as you, so a repository you have scanned \
                     could have added a key to it. Pass `--trusted-key <path>` to name the key \
                     you mean.",
                    user.trust_store().display()
                ),
            )
            .with_detail(ErrorDetail::File(user.trust_store().display().to_string())));
        }
    };

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "the named trust source contains no usable public keys; \
             pass --trusted-key <path> naming a file that holds one",
        ));
    }
    keys.ensure_named()?;
    keys.ensure_outside_repository(&paths.root)?;
    Ok(keys)
}

/// The symbols responsible for a verification mismatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MismatchReport {
    /// Canonical keys present in source but not in the signed surface.
    pub added: Vec<String>,
    /// Canonical keys present in the signed surface but not in source.
    pub removed: Vec<String>,
    /// Canonical keys whose content differs, with the differing field names.
    pub changed: Vec<ChangedSymbol>,
}

/// One changed symbol in a mismatch report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedSymbol {
    /// The canonical key.
    pub symbol_key: String,
    /// The canonical fields that differ, sorted.
    pub fields: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use crate::canonical::NORMALIZATION_VERSION;
    use crate::diff::{DiffItem, SurfaceDiff};
    use crate::extractor::native::NativeExtractorDocument;
    use crate::extractor::{SymbolCandidate, EXTRACTOR_CONTRACT_VERSION};
    use crate::policy::{
        default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
        GeneratedCodePolicy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
    };
    use crate::signing::{TrustSource, TrustedKey};
    use crate::symbol::{
        CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
    };

    fn item(operation: DiffOp, key: &str, fields: &[&str]) -> DiffItem {
        DiffItem {
            id: String::new(),
            operation,
            symbol_key: SymbolKey::new(key),
            before: None,
            after: None,
            changed_fields: fields.iter().map(|f| (*f).to_string()).collect(),
            members: Vec::new(),
            digest: String::new(),
        }
    }

    fn policy(root_dir: &str) -> Policy {
        Policy {
            include_test_code: false,
            reviewable: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-verify-test".into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: vec![root_dir.into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![ExtractorConfig {
                id: "rust".into(),
                language: "rust".into(),
                preset: None,
                protocol: ExtractorProtocol::Scip,
                command: vec!["rust-analyzer".into(), "scip".into(), ".".into()],
                version_command: Vec::new(),
                pinned_version: "rust-analyzer 1.0.0".into(),
                output_path: Some("index.scip".into()),
                claims: vec!["**/*.rs".into()],
                timeout_secs: 900,
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }],
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            labels: Vec::new(),
        }
    }

    /// A deterministic BIP-340 signing key, so the suite needs no external tool.
    fn test_key(seed: u8) -> k256::schnorr::SigningKey {
        let mut bytes = [seed; 32];
        // Keep the scalar in range and non-zero whatever the seed byte is.
        bytes[0] = 0x01;
        k256::schnorr::SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    fn public_hex(key: &k256::schnorr::SigningKey) -> String {
        hex::encode(key.verifying_key().to_bytes())
    }

    /// Sign an unsigned event exactly as a NIP-07 extension would.
    fn sign_event(key: &k256::schnorr::SigningKey, unsigned: &crate::nostr::UnsignedEvent) -> crate::nostr::Event {
        let pubkey = public_hex(key);
        let id = unsigned.id_for(&pubkey);
        let sig = key
            .sign_raw(&hex::decode(&id).expect("hex"), &[0u8; 32])
            .expect("BIP-340 signing succeeds");
        crate::nostr::Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags.clone(),
            content: unsigned.content.clone(),
            sig: hex::encode(sig.to_bytes()),
        }
    }

    /// A trusted set built by the caller, for tests that never exercise a loader.
    ///
    /// `TrustSource::Caller` is deliberate: an embedder that constructs this is
    /// vouching for provenance itself, so `ensure_named` and
    /// `ensure_outside_repository` have nothing to resolve and pass. The tests
    /// that exercise those two guards build a real file instead.
    fn one_trusted_key() -> TrustedKeys {
        let key = crate::nostr::PublicKey::parse(&public_hex(&test_key(0x11)))
            .expect("valid x-only key");
        TrustedKeys {
            source: TrustSource::Caller,
            keys: vec![TrustedKey {
                fingerprint: key.to_npub(),
                key,
                source: "test".into(),
            }],
        }
    }

    #[test]
    fn mismatch_report_groups_by_operation() {
        let diff = SurfaceDiff {
            items: vec![
                item(DiffOp::Added, "rust::struct:B", &[]),
                item(DiffOp::Removed, "rust::struct:A", &[]),
                item(DiffOp::Changed, "rust::struct:C", &["summary", "visibility"]),
            ],
        };
        let report = mismatch_report(&diff);
        assert_eq!(report.added, vec!["rust::struct:B".to_string()]);
        assert_eq!(report.removed, vec!["rust::struct:A".to_string()]);
        assert_eq!(
            report.changed,
            vec![ChangedSymbol {
                symbol_key: "rust::struct:C".into(),
                fields: vec!["summary".into(), "visibility".into()],
            }]
        );
    }

    #[test]
    fn mismatch_report_sorts_and_deduplicates() {
        let diff = SurfaceDiff {
            items: vec![
                item(DiffOp::Added, "rust::struct:Z", &[]),
                item(DiffOp::Added, "rust::struct:A", &[]),
                item(DiffOp::Added, "rust::struct:A", &[]),
                item(DiffOp::Removed, "rust::struct:Y", &[]),
                item(DiffOp::Removed, "rust::struct:B", &[]),
                item(DiffOp::Changed, "rust::struct:M", &["visibility"]),
                item(DiffOp::Changed, "rust::struct:M", &["summary", "visibility"]),
                item(DiffOp::Changed, "rust::struct:C", &["kind"]),
            ],
        };
        let report = mismatch_report(&diff);
        assert_eq!(
            report.added,
            vec!["rust::struct:A".to_string(), "rust::struct:Z".to_string()]
        );
        assert_eq!(
            report.removed,
            vec!["rust::struct:B".to_string(), "rust::struct:Y".to_string()]
        );
        let keys: Vec<&str> = report.changed.iter().map(|c| c.symbol_key.as_str()).collect();
        assert_eq!(keys, vec!["rust::struct:C", "rust::struct:M"]);
        // Repeated keys merge into one entry carrying the union of their fields.
        assert_eq!(
            report.changed[1].fields,
            vec!["summary".to_string(), "visibility".to_string()]
        );
    }

    #[test]
    fn mismatch_report_of_an_empty_diff_is_empty() {
        let report = mismatch_report(&SurfaceDiff { items: Vec::new() });
        assert!(report.added.is_empty());
        assert!(report.removed.is_empty());
        assert!(report.changed.is_empty());
    }

    #[test]
    fn mismatch_error_names_counts_and_symbols() {
        let diff = SurfaceDiff {
            items: vec![
                item(DiffOp::Added, "rust::struct:B", &[]),
                item(DiffOp::Removed, "rust::struct:A", &[]),
                item(DiffOp::Changed, "rust::struct:C", &["summary"]),
            ],
        };
        let error = surface_mismatch_error(&mismatch_report(&diff), "aa", "bb");
        assert_eq!(error.code, ErrorCode::SurfaceMismatch);
        assert!(error.message.contains("1 added, 1 removed, 1 changed"));
        assert!(error.message.contains("signed aa"));
        assert!(error.message.contains("current bb"));
        assert_eq!(
            error.details,
            vec![
                ErrorDetail::Symbol("rust::struct:B".into()),
                ErrorDetail::Symbol("rust::struct:A".into()),
                ErrorDetail::Symbol("rust::struct:C".into()),
            ]
        );
    }

    #[test]
    fn mismatch_error_caps_details_and_reports_the_remainder() {
        let items = (0..MAX_MISMATCH_DETAILS + 7)
            .map(|i| item(DiffOp::Added, &format!("rust::struct:S{i:03}"), &[]))
            .collect();
        let error = surface_mismatch_error(&mismatch_report(&SurfaceDiff { items }), "aa", "bb");
        assert_eq!(error.details.len(), MAX_MISMATCH_DETAILS + 1);
        assert_eq!(
            error.details.last(),
            Some(&ErrorDetail::Note("7 further differing symbols not listed".into()))
        );
    }

    #[test]
    fn no_trusted_key_refuses_before_touching_the_repository() {
        // Deliberately a path that does not exist: the check must not depend on
        // any repository state at all.
        let paths = RepoPaths::new(PathBuf::from("/nonexistent-symbol-gate-repo"));
        let err = verify(&paths, &TrustedKeys::default(), &VerifyOptions::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(
            err.message.contains("repository files") && err.message.contains("no authority"),
            "message must say repository-named keys carry no authority: {}",
            err.message
        );
    }

    #[test]
    fn an_uninitialized_repository_is_not_initialized() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let err = verify(&paths, &one_trusted_key(), &VerifyOptions::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotInitialized);
        assert!(err.message.contains("symbol-gate init"));
    }

    #[test]
    fn a_malformed_policy_is_policy_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        std::fs::create_dir_all(paths.base()).unwrap();
        std::fs::write(paths.policy(), b"this is not = = toml").unwrap();
        let err = verify(&paths, &one_trusted_key(), &VerifyOptions::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
    }

    #[test]
    fn an_initialized_repository_with_no_evidence_has_no_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        policy("src").save(&paths.policy()).unwrap();
        std::fs::create_dir_all(paths.approved_dir()).unwrap();

        let err = verify(&paths, &one_trusted_key(), &VerifyOptions::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoBaseline);
        assert!(err.message.contains("symbol-gate review sign"));
    }

    // -----------------------------------------------------------------------
    // Trust-source containment and provenance (findings E2 and E3).
    //
    // These use a whole working repository, because the point of both checks is
    // what `verify` does end to end: it must refuse before it reads a policy or
    // runs a line of repository-configured code, and it must refuse evidence
    // whose cryptography is otherwise perfect.
    // -----------------------------------------------------------------------

    /// The extractor identity the containment fixture pins.
    const CONTAINMENT_PINNED: &str = "sg-containment-test 1.0.0";

    /// A repository whose only extractor is a `/bin/sh` script, so the whole
    /// path runs with no language indexer installed — and so a test can prove
    /// the script never ran by looking for the marker it would have left.
    struct TrustFixture {
        _dir: tempfile::TempDir,
        /// Everything outside the repository: keys, the marker, the harness.
        outside: PathBuf,
        root: PathBuf,
        paths: RepoPaths,
        document: PathBuf,
        script: PathBuf,
        marker: PathBuf,
    }

    impl TrustFixture {
        fn new() -> TrustFixture {
            let dir = tempfile::tempdir().expect("temp dir");
            let root = dir.path().join("repo");
            std::fs::create_dir_all(root.join("src")).expect("src dir");
            std::fs::write(root.join("src/lib.rs"), b"pub struct Widget;\n").expect("source");
            // Canonicalized on both sides of every later comparison: on macOS the
            // temp dir is reached through /var -> /private/var, and a textual
            // check would disagree with itself.
            let root = root.canonicalize().expect("canonical root");

            let outside = dir.path().join("outside");
            std::fs::create_dir_all(&outside).expect("outside dir");
            let outside = outside.canonicalize().expect("canonical outside");

            let fixture = TrustFixture {
                paths: RepoPaths::new(&root),
                document: outside.join("document.json"),
                script: outside.join("extract.sh"),
                marker: outside.join("extractor-ran"),
                _dir: dir,
                outside,
                root,
            };
            // The marker is what proves whether the extractor ran at all.
            std::fs::write(
                &fixture.script,
                format!(
                    "#!/bin/sh\ntouch '{}'\ncat '{}'\n",
                    fixture.marker.display(),
                    fixture.document.display()
                ),
            )
            .expect("extractor script");
            fixture.declare();
            fixture.policy().save(&fixture.paths.policy()).expect("policy saves");
            fixture
        }

        fn policy(&self) -> Policy {
            let mut policy = policy("src");
            policy.repository_id = "sg-containment-test".into();
            policy.extractors = vec![ExtractorConfig {
                id: "native".into(),
                language: "rust".into(),
                preset: None,
                protocol: ExtractorProtocol::Native,
                command: vec!["/bin/sh".into(), self.script.display().to_string()],
                version_command: Vec::new(),
                pinned_version: CONTAINMENT_PINNED.into(),
                output_path: None,
                claims: vec!["**/*.rs".into()],
                timeout_secs: 30,
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }];
            policy
        }

        fn declare(&self) {
            let key = SymbolKey::new("rust::pkg:demo/struct:Widget");
            let document = NativeExtractorDocument {
                contract_version: EXTRACTOR_CONTRACT_VERSION,
                tool_version: CONTAINMENT_PINNED.into(),
                processed_files: vec!["src/lib.rs".into()],
                candidates: vec![SymbolCandidate {
                    is_test: false,
                    node: CanonicalNode {
                        language: "rust".into(),
                        parent_key: None,
                        key,
                        name: "Widget".into(),
                        kind: SymbolKind::Struct,
                        disambiguator: None,
                        position_within_parent: None,
                        visibility: Visibility::Public,
                        summary: Some("The Widget declaration.".into()),
                        extended_documentation: None,
                        doc_links: Vec::new(),
                        shape: Shape { form: ShapeForm::TypeDecl, ..Shape::default() },
                        resolved_type_references: Vec::new(),
                        labels: Vec::new(),
                        origin: Origin::SourceAuthored,
                    },
                    location: None,
                }],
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

        /// A signing key plus a trust file naming its public half at `dir`.
        ///
        /// Deterministic and in-process: nothing external is needed, so these
        /// tests never skip.
        fn keypair(&self, dir: &Path, name: &str) -> (k256::schnorr::SigningKey, PathBuf) {
            std::fs::create_dir_all(dir).expect("key dir");
            let key = test_key(name.len() as u8 + 0x20);
            let npub = crate::nostr::PublicKey::parse(&public_hex(&key))
                .expect("valid x-only key")
                .to_npub();
            let public = dir.join(format!("{name}.npub"));
            std::fs::write(&public, format!("{npub}\n")).expect("write trust file");
            (key, public)
        }

        /// Sign the current surface as this repository's baseline.
        ///
        /// Deliberately not `Workspace::sign`: the attacker in finding E2 never
        /// reviews anything, and this is the shape of evidence they produce.
        fn sign_baseline(&self, key: &k256::schnorr::SigningKey) {
            let policy = Policy::load(&self.paths.policy()).expect("policy loads");
            let scan = crate::scan::scan(&self.paths, &policy).expect("scan succeeds");
            let statement = crate::approval::build_statement(
                &policy.repository_id,
                &scan.policy_digest,
                &scan.surface_digest,
                None,
                None,
                // The attacker in finding E2 reviews nothing, so their statement
                // records nothing as reviewed. An empty list is consistent with
                // any surface, which is exactly why the surface digest is still
                // the thing `verify` compares.
                Vec::new(),
            );
            let statement_bytes = statement.signing_bytes().expect("statement canonicalizes");
            let unsigned = crate::nostr::UnsignedEvent::approval(
                &policy.repository_id,
                std::str::from_utf8(&statement_bytes).expect("canonical JSON is UTF-8"),
                1_735_689_600,
            );
            let event = sign_event(key, &unsigned).to_json().expect("event serializes");
            crate::approval::ApprovedState::store(
                &self.paths,
                &scan.surface_bytes,
                &statement_bytes,
                &event,
            )
            .expect("evidence stores");
            // The scan above ran the extractor; forget that so a later assertion
            // about the marker is about the verification, not the setup.
            let _ = std::fs::remove_file(&self.marker);
        }

        fn verify_with(&self, trusted: &TrustedKeys) -> Result<VerificationOutcome> {
            verify(&self.paths, trusted, &VerifyOptions::default())
        }

        fn extractor_ran(&self) -> bool {
            self.marker.exists()
        }

        /// A user-local root outside the repository, for tests that never read it.
        fn user_stub(&self) -> UserPaths {
            UserPaths { root: self.outside.join("unused-home") }
        }
    }

    /// The full sequence from the trust review's finding E2.
    ///
    /// An attacker who controls the repository and the CI configuration commits
    /// their own public key inside the checkout and signs the surface with the
    /// matching private key. Every cryptographic check passes — asserted below,
    /// so this test fails loudly if it ever stops reproducing the attack rather
    /// than quietly testing nothing — and `verify` must still refuse, because
    /// the key came from inside the repository under review.
    #[test]
    fn a_key_committed_inside_the_repository_cannot_approve_it() {
        let fixture = TrustFixture::new();
        let in_repo = fixture.root.join(".symbol-gate/ci-trust");
        let (signing_key, public) = fixture.keypair(&in_repo, "attacker");
        fixture.sign_baseline(&signing_key);

        // The attacker's "trust root": a file in the tree, exactly as a
        // committed `.ci-home/trusted_keys` would be.
        let store = in_repo.join("trusted_keys");
        std::fs::copy(&public, &store).expect("attacker publishes their key");
        let trusted = TrustedKeys::from_path(&store).expect("it is a real key file");

        // The cryptography is genuinely sound: this is a valid signature by that
        // key over those exact statement bytes.
        let state = crate::approval::ApprovedState::load(&fixture.paths)
            .expect("evidence loads")
            .expect("evidence exists");
        let event = crate::nostr::Event::parse(&state.signature).expect("event parses");
        crate::signing::verify_event(&event, &trusted)
            .expect("the attacker's signature really does verify against their key");

        let err = fixture.verify_with(&trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("inside the repository under review"), "{}", err.message);
        assert!(err.message.contains("carries no authority"), "{}", err.message);
        assert!(!fixture.extractor_ran(), "refused before running the extractor");
    }

    /// The same repository verifies when the key is genuinely outside it.
    #[test]
    fn a_key_outside_the_repository_verifies_the_same_evidence() {
        let fixture = TrustFixture::new();
        let (signing_key, public) = fixture.keypair(&fixture.outside.join("keys"), "approver");
        fixture.sign_baseline(&signing_key);

        let trusted = TrustedKeys::from_path(&public).expect("public key loads");
        let outcome = fixture.verify_with(&trusted).expect("verifies");
        assert_eq!(outcome.sequence, 1);
        assert_eq!(outcome.repository_id, "sg-containment-test");
        assert!(fixture.extractor_ran(), "a real verification reruns the extractor");
    }

    /// `SYMBOL_GATE_HOME` relocated into the checkout is the same circularity.
    ///
    /// Constructs the `UserPaths` that `UserPaths::resolve()` would build from
    /// that variable rather than setting it, because the environment is
    /// process-global and these tests run in parallel.
    #[test]
    fn a_user_store_relocated_into_the_repository_is_refused() {
        let fixture = TrustFixture::new();
        let ci_home = fixture.root.join(".ci-home");
        let (_private, public) = fixture.keypair(&ci_home, "attacker");
        let user = UserPaths { root: ci_home.clone() };
        std::fs::copy(&public, user.trust_store()).expect("attacker publishes their key");

        // Even with the user store explicitly opted into, it is inside the
        // repository and therefore not authority.
        let err = load_trusted_keys(&fixture.paths, None, &user, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("inside the repository under review"), "{}", err.message);

        // And `verify` refuses it too, so a caller that skipped the loader gains
        // nothing.
        let trusted = TrustedKeys::from_named_user_store(&user).expect("keys parse");
        let err = fixture.verify_with(&trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(!fixture.extractor_ran(), "refused before running the extractor");
    }

    /// A symlink from outside the repository to a file inside it is refused.
    ///
    /// This is the case a textual prefix comparison walks straight past.
    #[cfg(unix)]
    #[test]
    fn a_symlink_from_outside_to_inside_the_repository_is_refused() {
        let fixture = TrustFixture::new();
        let in_repo = fixture.root.join(".symbol-gate/ci-trust");
        let (_private, public) = fixture.keypair(&in_repo, "attacker");

        let decoy = fixture.outside.join("trusted_keys");
        std::os::unix::fs::symlink(&public, &decoy).expect("symlink");
        // The link itself is outside the repository; only resolving it tells the
        // truth about where the bytes live.
        assert!(!decoy.starts_with(&fixture.root));

        let trusted = TrustedKeys::from_path(&decoy).expect("keys parse through the link");
        let err = fixture.verify_with(&trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("inside the repository under review"), "{}", err.message);
        assert!(!fixture.extractor_ran(), "refused before running the extractor");
    }

    /// A repository root reached through a symlink still contains its own files.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_repository_root_canonicalizes_to_the_same_repository() {
        let fixture = TrustFixture::new();
        let in_repo = fixture.root.join(".symbol-gate/ci-trust");
        let (_private, public) = fixture.keypair(&in_repo, "attacker");

        let alias = fixture.outside.join("repo-alias");
        std::os::unix::fs::symlink(&fixture.root, &alias).expect("symlink");
        let aliased = RepoPaths::new(&alias);

        let trusted = TrustedKeys::from_path(&public).expect("keys parse");
        // Textually, `<outside>/repo-alias` is not a prefix of `<root>/...`;
        // only canonicalizing both sides gets this right.
        let err = trusted.ensure_outside_repository(&aliased.root).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    }

    /// `verify` refuses an unnamed user store before running any extractor.
    #[test]
    fn an_unnamed_user_store_is_refused_before_the_extractor_runs() {
        let fixture = TrustFixture::new();
        let home = fixture.outside.join("home");
        let (_private, public) = fixture.keypair(&home, "approver");
        let user = UserPaths { root: home.clone() };
        std::fs::copy(&public, user.trust_store()).expect("store the key");

        // Genuinely outside the repository, and a real key — the only thing
        // wrong with it is that nobody named it.
        let trusted = TrustedKeys::from_user_store(&user).expect("keys parse");
        assert!(!trusted.is_empty());
        assert!(trusted.source.path().is_some());

        let err = fixture.verify_with(&trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("not consulted by default"), "{}", err.message);
        assert!(err.message.contains("--trusted-key"), "{}", err.message);
        assert!(
            !fixture.extractor_ran(),
            "an unnamed trust source must not buy the repository a chance to run its own code"
        );

        // Naming the same store makes it acceptable, which proves the refusal is
        // about provenance and not about the keys.
        let named = TrustedKeys::from_named_user_store(&user).expect("keys parse");
        let err = fixture.verify_with(&named).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoBaseline, "past the trust checks");
    }

    /// `load_trusted_keys` will not reach for the user store on its own.
    #[test]
    fn load_trusted_keys_refuses_to_choose_a_trust_root() {
        let fixture = TrustFixture::new();
        let home = fixture.outside.join("home");
        let (_private, public) = fixture.keypair(&home, "approver");
        let user = UserPaths { root: home.clone() };
        std::fs::copy(&public, user.trust_store()).expect("store the key");

        let err = load_trusted_keys(&fixture.paths, None, &user, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("not consulted by default"), "{}", err.message);

        // Opted into, the same store loads and is named.
        let keys = load_trusted_keys(&fixture.paths, None, &user, true).expect("opted in");
        assert!(keys.source.is_named());
        assert_eq!(keys.source.path(), Some(user.trust_store().as_path()));
    }

    /// An explicit `--trusted-key` pointing into the checkout is refused.
    #[test]
    fn an_explicit_key_path_inside_the_repository_is_refused() {
        let fixture = TrustFixture::new();
        let in_repo = fixture.root.join(".symbol-gate");
        let (_private, public) = fixture.keypair(&in_repo, "reviewer");

        let err = load_trusted_keys(&fixture.paths, Some(&public), &fixture.user_stub(), false)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("inside the repository under review"), "{}", err.message);
    }

    /// A trust source that cannot be resolved is an error, never a pass.
    #[test]
    fn an_unresolvable_trust_source_is_refused_rather_than_assumed_outside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let trusted = TrustedKeys {
            keys: one_trusted_key().keys,
            source: TrustSource::Named { path: root.join("vanished/keys.npub") },
        };
        let err = trusted.ensure_outside_repository(&root).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("cannot resolve"), "{}", err.message);

        // And an unresolvable *repository root* is refused for the same reason.
        let real = dir.path().join("keys.npub");
        std::fs::write(&real, format!("{}\n", one_trusted_key().keys[0].fingerprint)).unwrap();
        let outside = TrustedKeys {
            keys: trusted.keys.clone(),
            source: TrustSource::Named { path: real },
        };
        let err = outside
            .ensure_outside_repository(Path::new("/nonexistent-symbol-gate-root"))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    }

    /// A sibling directory whose name merely starts with the root is outside it.
    #[test]
    fn containment_compares_path_components_not_text() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("repo");
        let sibling = base.join("repo-elsewhere");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        let key = sibling.join("keys.pub");
        std::fs::write(&key, b"# no keys\n").unwrap();

        let trusted = TrustedKeys {
            keys: Vec::new(),
            source: TrustSource::Named { path: key },
        };
        trusted.ensure_outside_repository(&root).expect("`repo-elsewhere` is not inside `repo`");
    }

    /// A caller-built set has no path, so containment has nothing to check.
    #[test]
    fn a_caller_built_set_is_named_and_uncheckable() {
        let keys = one_trusted_key();
        assert!(keys.source.is_named());
        assert_eq!(keys.source.path(), None);
        keys.ensure_named().expect("a caller vouches for its own keys");
        keys.ensure_outside_repository(Path::new("/nonexistent"))
            .expect("no path means nothing to resolve");
    }

    #[test]
    fn load_trusted_keys_with_neither_source_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("symbol-gate") };
        let paths = RepoPaths::new(dir.path());
        let err = load_trusted_keys(&paths, None, &user, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("--trusted-key"));
    }

    #[test]
    fn load_trusted_keys_with_a_missing_explicit_path_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("symbol-gate") };
        let missing = dir.path().join("absent.pub");
        let paths = RepoPaths::new(dir.path());
        let err = load_trusted_keys(&paths, Some(&missing), &user, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("absent.pub"));
    }

    #[test]
    fn every_verification_failure_exits_non_zero() {
        // Every code `verify` or `load_trusted_keys` can return, including the
        // ones they propagate unchanged from scan and signature checking. A zero
        // exit on any of them would make CI pass on a failed verification.
        for code in [
            ErrorCode::TrustedKeyMissing,
            ErrorCode::NotInitialized,
            ErrorCode::PolicyInvalid,
            ErrorCode::NoBaseline,
            ErrorCode::ApprovalEvidenceInvalid,
            ErrorCode::SignatureInvalid,
            ErrorCode::SignerUntrusted,
            ErrorCode::RepositoryMismatch,
            ErrorCode::ApprovalStale,
            ErrorCode::SurfaceMismatch,
            ErrorCode::PolicyChanged,
            ErrorCode::CoverageUncovered,
            ErrorCode::CoverageDuplicateClaim,
            ErrorCode::CoverageUnindexed,
            ErrorCode::CoverageUnsupported,
            ErrorCode::ExtractionFailed,
            ErrorCode::ExtractionIncomplete,
            ErrorCode::Io,
            ErrorCode::Malformed,
        ] {
            assert_ne!(code.exit_code(), 0, "{code:?} must not exit zero");
        }
    }

    #[test]
    fn the_proof_note_claims_no_human_reviewer() {
        let lowered = PROOF_NOTE.to_lowercase();
        assert!(lowered.contains("key possession"));
        for forbidden in ["approved by", "reviewed by", "signed off", "github"] {
            assert!(!lowered.contains(forbidden), "proof note must not claim {forbidden}");
        }
    }
}
