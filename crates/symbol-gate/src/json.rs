//! The `--json` envelopes.
//!
//! Under `--json` stdout carries exactly one JSON value and nothing else, so
//! every command routes its machine-readable result through the two types here
//! rather than printing JSON of its own.

use serde::Serialize;
use symbol_gate_core::{Error, ErrorCode, ErrorDetail};

/// Version of the CLI envelope contract.
///
/// Bumped only when the envelope's own shape changes, never when a command's
/// `result` payload gains a field.
pub const ENVELOPE_SCHEMA_VERSION: u32 = 1;

/// One command's rendered output, in both forms.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// The machine-readable result, placed inside the success envelope.
    pub result: serde_json::Value,
    /// The human rendering, printed only when `--json` is absent.
    pub human: String,
}

impl Outcome {
    /// Build an outcome from a serializable result and its human rendering.
    pub fn new<T: Serialize>(result: &T, human: impl Into<String>) -> symbol_gate_core::Result<Self> {
        Ok(Self { result: serde_json::to_value(result)?, human: human.into() })
    }

    /// Build an outcome whose human rendering is a list of lines.
    pub fn lines<T: Serialize>(result: &T, lines: Vec<String>) -> symbol_gate_core::Result<Self> {
        Self::new(result, lines.join("\n"))
    }
}

/// The success envelope: exactly `schema_version`, `command`, and `result`.
#[derive(Debug, Clone, Serialize)]
pub struct SuccessEnvelope {
    /// Envelope contract version.
    pub schema_version: u32,
    /// The command that produced the result, as it is typed.
    pub command: String,
    /// The command's documented result value.
    pub result: serde_json::Value,
}

impl SuccessEnvelope {
    /// Wrap one command's result.
    pub fn new(command: &str, result: serde_json::Value) -> Self {
        Self {
            schema_version: ENVELOPE_SCHEMA_VERSION,
            command: command.to_string(),
            result,
        }
    }
}

/// The structured error inside a failure envelope.
#[derive(Debug, Clone, Serialize)]
pub struct ErrorBody {
    /// Stable snake_case classification, serialized from [`ErrorCode`].
    pub code: ErrorCode,
    /// Human-readable, non-localized message.
    pub message: String,
    /// Structured identifiers the caller can act on.
    pub details: Vec<ErrorDetail>,
}

/// The failure envelope: exactly `schema_version`, `command`, and `error`.
#[derive(Debug, Clone, Serialize)]
pub struct FailureEnvelope {
    /// Envelope contract version.
    pub schema_version: u32,
    /// The command that failed, as it is typed.
    pub command: String,
    /// What went wrong.
    pub error: ErrorBody,
}

impl FailureEnvelope {
    /// Wrap one command's failure.
    pub fn new(command: &str, error: &Error) -> Self {
        Self {
            schema_version: ENVELOPE_SCHEMA_VERSION,
            command: command.to_string(),
            error: ErrorBody {
                code: error.code,
                message: error.message.clone(),
                details: error.details.clone(),
            },
        }
    }

    /// The process exit code this failure must produce.
    pub fn exit_code(&self) -> i32 {
        self.error.code.exit_code()
    }
}

/// Render one structured detail as a single human-readable line.
pub fn render_detail(detail: &ErrorDetail) -> String {
    match detail {
        ErrorDetail::File(path) => format!("file: {path}"),
        ErrorDetail::Symbol(key) => format!("symbol: {key}"),
        ErrorDetail::Item(id) => format!("item: {id}"),
        ErrorDetail::Extractor(id) => format!("extractor: {id}"),
        ErrorDetail::Note(note) => note.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_success_envelope_has_exactly_three_keys() {
        let envelope = SuccessEnvelope::new("status", serde_json::json!({"approved": true}));
        let value = serde_json::to_value(&envelope).unwrap();
        let object = value.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["command", "result", "schema_version"]);
        assert_eq!(object["schema_version"], 1);
        assert_eq!(object["command"], "status");
    }

    #[test]
    fn the_failure_envelope_has_exactly_three_keys_and_a_typed_error() {
        let error = Error::new(ErrorCode::SurfaceMismatch, "surfaces differ");
        let envelope = FailureEnvelope::new("verify", &error);
        let value = serde_json::to_value(&envelope).unwrap();
        let object = value.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["command", "error", "schema_version"]);

        let mut error_keys: Vec<&str> =
            object["error"].as_object().unwrap().keys().map(String::as_str).collect();
        error_keys.sort_unstable();
        assert_eq!(error_keys, vec!["code", "details", "message"]);
        assert_eq!(object["error"]["code"], "surface_mismatch");
        assert_eq!(object["error"]["details"], serde_json::json!([]));
    }

    #[test]
    fn error_codes_serialize_to_their_wire_strings_with_their_exit_codes() {
        for (code, wire, exit) in [
            (ErrorCode::SurfaceMismatch, "surface_mismatch", 2),
            (ErrorCode::NotReadyToSign, "not_ready_to_sign", 2),
            (ErrorCode::SummaryMissing, "summary_missing", 2),
            (ErrorCode::CoverageUncovered, "coverage_uncovered", 3),
            (ErrorCode::ExtractionFailed, "extraction_failed", 3),
            (ErrorCode::SignerUntrusted, "signer_untrusted", 4),
            (ErrorCode::TrustedKeyMissing, "trusted_key_missing", 4),
            (ErrorCode::NoBaseline, "no_baseline", 4),
            (ErrorCode::NotInitialized, "not_initialized", 5),
            (ErrorCode::AlreadyInitialized, "already_initialized", 5),
            (ErrorCode::PolicyInvalid, "policy_invalid", 5),
            (ErrorCode::InvalidArgument, "invalid_argument", 1),
            (ErrorCode::Io, "io", 1),
        ] {
            let envelope = FailureEnvelope::new("verify", &Error::new(code, "x"));
            let value = serde_json::to_value(&envelope).unwrap();
            assert_eq!(value["error"]["code"], wire, "{code:?}");
            assert_eq!(envelope.exit_code(), exit, "{code:?}");
            assert_eq!(code.as_str(), wire);
        }
    }

    #[test]
    fn details_survive_into_the_envelope() {
        let error = Error::new(ErrorCode::SurfaceMismatch, "surfaces differ").with_details([
            ErrorDetail::Symbol("rust::struct:A".into()),
            ErrorDetail::File("src/lib.rs".into()),
        ]);
        let envelope = FailureEnvelope::new("verify", &error);
        let value = serde_json::to_value(&envelope).unwrap();
        assert_eq!(
            value["error"]["details"],
            serde_json::json!([{"symbol": "rust::struct:A"}, {"file": "src/lib.rs"}])
        );
        assert_eq!(render_detail(&error.details[0]), "symbol: rust::struct:A");
    }
}
