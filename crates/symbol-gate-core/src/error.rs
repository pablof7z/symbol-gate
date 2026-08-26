//! Structured, fail-closed error taxonomy shared by the library and CLI.

use std::fmt;
use std::path::PathBuf;

/// Stable machine-readable error codes emitted in `--json` failure envelopes.
///
/// Codes are part of the public contract: never renumber or reword an existing
/// variant's wire string; add new variants instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Repository is not initialized (`.symbol-gate/policy.toml` missing).
    NotInitialized,
    /// Repository is already initialized and destructive replacement was refused.
    AlreadyInitialized,
    /// Policy file is malformed, unsupported, or internally inconsistent.
    PolicyInvalid,
    /// Current policy no longer matches the signed policy digest.
    PolicyChanged,
    /// An in-scope source file is claimed by no configured extractor.
    CoverageUncovered,
    /// An in-scope source file is claimed by more than one configured extractor.
    CoverageDuplicateClaim,
    /// A claimed source file was not reported as processed by its extractor.
    CoverageUnindexed,
    /// Policy requires a coverage class the configured extractor cannot supply.
    CoverageUnsupported,
    /// Extractor process failed, timed out, or emitted malformed output.
    ExtractionFailed,
    /// Required canonical metadata (e.g. resolved kind) was absent.
    ExtractionIncomplete,
    /// No signed baseline exists yet.
    NoBaseline,
    /// The review session does not exist.
    SessionMissing,
    /// The caller's expected session revision is behind the persisted one.
    ///
    /// A concurrent client changed the session; re-read it and retry.
    SessionStale,
    /// A symbol note changed since the caller last read it.
    NoteStale,
    /// The review session is not ready to sign.
    NotReadyToSign,
    /// The requested review item does not exist in the current session.
    ItemNotFound,
    /// A context-bearing symbol lacks a required one-line summary.
    SummaryMissing,
    /// The external signer failed or returned an unusable result.
    SignerFailed,
    /// A signature is malformed, or does not verify against the statement bytes.
    SignatureInvalid,
    /// The signature verifies but the signing key is outside the trusted set.
    SignerUntrusted,
    /// No trusted key was supplied from outside repository authority.
    TrustedKeyMissing,
    /// Stored approval evidence is malformed, incomplete, or self-inconsistent.
    ApprovalEvidenceInvalid,
    /// Approval evidence belongs to a different repository identity.
    RepositoryMismatch,
    /// Signed approval exists but is older than the caller-required sequence.
    ApprovalStale,
    /// The freshly built surface differs from the signed surface.
    SurfaceMismatch,
    /// Filesystem or process I/O failure.
    Io,
    /// Malformed persisted JSON/TOML that is not otherwise classified.
    Malformed,
    /// Caller passed an unusable argument combination.
    InvalidArgument,
}

impl ErrorCode {
    /// Stable snake_case wire string for this code.
    ///
    /// Written out rather than derived from `serde_json`, so that a new variant
    /// is a compile error here instead of a plausible-looking wire value, and so
    /// that a long-lived host rendering many error envelopes allocates nothing.
    /// `wire_strings_match_serde` pins every arm to the serde form.
    pub fn as_str(self) -> &'static str {
        use ErrorCode::*;
        match self {
            NotInitialized => "not_initialized",
            AlreadyInitialized => "already_initialized",
            PolicyInvalid => "policy_invalid",
            PolicyChanged => "policy_changed",
            CoverageUncovered => "coverage_uncovered",
            CoverageDuplicateClaim => "coverage_duplicate_claim",
            CoverageUnindexed => "coverage_unindexed",
            CoverageUnsupported => "coverage_unsupported",
            ExtractionFailed => "extraction_failed",
            ExtractionIncomplete => "extraction_incomplete",
            NoBaseline => "no_baseline",
            SessionMissing => "session_missing",
            SessionStale => "session_stale",
            NoteStale => "note_stale",
            NotReadyToSign => "not_ready_to_sign",
            ItemNotFound => "item_not_found",
            SummaryMissing => "summary_missing",
            SignerFailed => "signer_failed",
            SignatureInvalid => "signature_invalid",
            SignerUntrusted => "signer_untrusted",
            TrustedKeyMissing => "trusted_key_missing",
            ApprovalEvidenceInvalid => "approval_evidence_invalid",
            RepositoryMismatch => "repository_mismatch",
            ApprovalStale => "approval_stale",
            SurfaceMismatch => "surface_mismatch",
            Io => "io",
            Malformed => "malformed",
            InvalidArgument => "invalid_argument",
        }
    }

    /// Every code, in declaration order.
    ///
    /// Hand-written; `all_variants_are_listed` fails if it falls behind the enum.
    pub fn all() -> &'static [ErrorCode] {
        use ErrorCode::*;
        &[
            NotInitialized,
            AlreadyInitialized,
            PolicyInvalid,
            PolicyChanged,
            CoverageUncovered,
            CoverageDuplicateClaim,
            CoverageUnindexed,
            CoverageUnsupported,
            ExtractionFailed,
            ExtractionIncomplete,
            NoBaseline,
            SessionMissing,
            SessionStale,
            NoteStale,
            NotReadyToSign,
            ItemNotFound,
            SummaryMissing,
            SignerFailed,
            SignatureInvalid,
            SignerUntrusted,
            TrustedKeyMissing,
            ApprovalEvidenceInvalid,
            RepositoryMismatch,
            ApprovalStale,
            SurfaceMismatch,
            Io,
            Malformed,
            InvalidArgument,
        ]
    }

    /// Process exit code associated with this error class.
    ///
    /// The mapping is part of the CI contract; see `docs/cli.md`.
    pub fn exit_code(self) -> i32 {
        use ErrorCode::*;
        match self {
            SurfaceMismatch | NotReadyToSign | SummaryMissing | SessionStale | NoteStale => 2,
            CoverageUncovered
            | CoverageDuplicateClaim
            | CoverageUnindexed
            | CoverageUnsupported
            | ExtractionFailed
            | ExtractionIncomplete => 3,
            SignatureInvalid
            | SignerUntrusted
            | TrustedKeyMissing
            | ApprovalEvidenceInvalid
            | RepositoryMismatch
            | ApprovalStale
            | NoBaseline => 4,
            PolicyInvalid | PolicyChanged | NotInitialized | AlreadyInitialized => 5,
            _ => 1,
        }
    }
}

/// One structured detail attached to an error (a file, a symbol, an item).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorDetail {
    /// A repository-relative source path implicated in the failure.
    File(String),
    /// A canonical symbol key implicated in the failure.
    Symbol(String),
    /// A review item id implicated in the failure.
    Item(String),
    /// A configured extractor id implicated in the failure.
    Extractor(String),
    /// Free-form supplementary context.
    Note(String),
}

/// The library's single error type.
#[derive(Debug)]
pub struct Error {
    /// Stable classification of the failure.
    pub code: ErrorCode,
    /// Human-readable, non-localized message.
    pub message: String,
    /// Structured identifiers the caller can act on.
    pub details: Vec<ErrorDetail>,
    source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
}

impl Error {
    /// Build an error with a code and message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), details: Vec::new(), source: None }
    }

    /// Attach one structured detail.
    pub fn with_detail(mut self, detail: ErrorDetail) -> Self {
        self.details.push(detail);
        self
    }

    /// Attach several structured details.
    pub fn with_details(mut self, details: impl IntoIterator<Item = ErrorDetail>) -> Self {
        self.details.extend(details);
        self
    }

    /// Attach an underlying cause.
    pub fn with_source(
        mut self,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// Convenience constructor for I/O failures against a known path.
    pub fn io(path: impl Into<PathBuf>, err: std::io::Error) -> Self {
        let path = path.into();
        Self::new(ErrorCode::Io, format!("{}: {err}", path.display()))
            .with_detail(ErrorDetail::File(path.display().to_string()))
            .with_source(err_clone(&err))
    }
}

fn err_clone(err: &std::io::Error) -> std::io::Error {
    std::io::Error::new(err.kind(), err.to_string())
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|b| b.as_ref() as &(dyn std::error::Error + 'static))
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::new(ErrorCode::Io, err.to_string()).with_source(err)
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::new(ErrorCode::Malformed, format!("invalid JSON: {err}")).with_source(err)
    }
}

/// Library result alias.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    /// Number of `ErrorCode` variants, pinned so that `all()` cannot fall behind.
    const VARIANT_COUNT: usize = 28;

    /// Position of a code in the enum's declaration order.
    ///
    /// Deliberately exhaustive: a new variant stops compiling here, which is the
    /// forcing function for updating `as_str`, `all()`, and `VARIANT_COUNT`.
    fn ordinal(code: ErrorCode) -> usize {
        use ErrorCode::*;
        match code {
            NotInitialized => 0,
            AlreadyInitialized => 1,
            PolicyInvalid => 2,
            PolicyChanged => 3,
            CoverageUncovered => 4,
            CoverageDuplicateClaim => 5,
            CoverageUnindexed => 6,
            CoverageUnsupported => 7,
            ExtractionFailed => 8,
            ExtractionIncomplete => 9,
            NoBaseline => 10,
            SessionMissing => 11,
            SessionStale => 12,
            NoteStale => 13,
            NotReadyToSign => 14,
            ItemNotFound => 15,
            SummaryMissing => 16,
            SignerFailed => 17,
            SignatureInvalid => 18,
            SignerUntrusted => 19,
            TrustedKeyMissing => 20,
            ApprovalEvidenceInvalid => 21,
            RepositoryMismatch => 22,
            ApprovalStale => 23,
            SurfaceMismatch => 24,
            Io => 25,
            Malformed => 26,
            InvalidArgument => 27,
        }
    }

    #[test]
    fn all_variants_are_listed_in_declaration_order() {
        let ordinals: Vec<usize> = ErrorCode::all().iter().copied().map(ordinal).collect();
        assert_eq!(ordinals, (0..ordinals.len()).collect::<Vec<_>>());
        assert_eq!(ErrorCode::all().len(), VARIANT_COUNT);
    }

    /// The wire strings are a public contract, so `as_str` must stay
    /// byte-identical to what `rename_all = "snake_case"` produces.
    #[test]
    fn wire_strings_match_serde_for_every_variant() {
        for code in ErrorCode::all() {
            let serialized = serde_json::to_value(code).expect("an error code serializes");
            let serde_json::Value::String(expected) = serialized else {
                panic!("{code:?} did not serialize to a JSON string");
            };
            assert_eq!(code.as_str(), expected, "{code:?}");
        }
    }

    /// `as_str` is also the only thing that reads a code back off the wire, so a
    /// round trip must land on the same variant.
    #[test]
    fn wire_strings_are_distinct_and_round_trip() {
        let mut seen: Vec<&str> = ErrorCode::all().iter().map(|c| c.as_str()).collect();
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), count);

        for code in ErrorCode::all() {
            let parsed: ErrorCode =
                serde_json::from_value(serde_json::Value::String(code.as_str().into()))
                    .expect("the wire string parses back");
            assert_eq!(parsed, *code);
        }
    }

    #[test]
    fn as_str_returns_the_same_pointer_every_call() {
        // The old implementation leaked a fresh allocation per call; a static
        // string must not.
        let a = ErrorCode::SurfaceMismatch.as_str();
        let b = ErrorCode::SurfaceMismatch.as_str();
        assert!(std::ptr::eq(a, b));
    }
}
