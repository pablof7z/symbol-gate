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
             pass --trusted-key <path> or populate the user trust store. \
             A key named by repository files carries no authority, because the \
             repository under review controls those files.",
        ));
    }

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
    let signature = crate::signing::verify_detached(
        &state.statement_bytes,
        &state.signature,
        trusted,
    )?;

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
/// Uses `explicit` when the caller passed one, otherwise the user-local trust
/// store. Either source is outside the repository's control.
///
/// # Trust boundary
///
/// Repository files are never consulted. There is deliberately no policy field,
/// environment variable, or convention by which `.symbol-gate/` can name the key
/// that will be used to check it: a repository that could choose its own auditor
/// is not audited.
pub fn load_trusted_keys(explicit: Option<&Path>, user: &UserPaths) -> Result<TrustedKeys> {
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
        None => {
            let store = user.trust_store();
            if !store.exists() {
                return Err(Error::new(
                    ErrorCode::TrustedKeyMissing,
                    format!(
                        "no trusted key was supplied and the user trust store {} does not exist; \
                         pass --trusted-key <path> or populate the trust store",
                        store.display()
                    ),
                )
                .with_detail(ErrorDetail::File(store.display().to_string())));
            }
            TrustedKeys::from_user_store(user)?
        }
    };

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "the configured trust source contains no usable public keys; \
             pass --trusted-key <path> or populate the user trust store",
        ));
    }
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
    use crate::policy::{
        default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
        GeneratedCodePolicy, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
    };
    use crate::signing::TrustedKey;
    use crate::symbol::SymbolKey;

    fn item(operation: DiffOp, key: &str, fields: &[&str]) -> DiffItem {
        DiffItem {
            id: String::new(),
            operation,
            symbol_key: SymbolKey::new(key),
            before: None,
            after: None,
            changed_fields: fields.iter().map(|f| (*f).to_string()).collect(),
            digest: String::new(),
        }
    }

    fn policy(root_dir: &str) -> Policy {
        Policy {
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

    fn one_trusted_key() -> TrustedKeys {
        TrustedKeys {
            keys: vec![TrustedKey {
                openssh: "ssh-ed25519 AAAA test@example".into(),
                fingerprint: "SHA256:test".into(),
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

    #[test]
    fn load_trusted_keys_with_neither_source_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("symbol-gate") };
        let err = load_trusted_keys(None, &user).unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
        assert!(err.message.contains("--trusted-key"));
    }

    #[test]
    fn load_trusted_keys_with_a_missing_explicit_path_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("symbol-gate") };
        let missing = dir.path().join("absent.pub");
        let err = load_trusted_keys(Some(&missing), &user).unwrap_err();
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
