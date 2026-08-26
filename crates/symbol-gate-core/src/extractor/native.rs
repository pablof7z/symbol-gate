//! The versioned native extractor protocol.
//!
//! A native extractor writes one JSON document to stdout. This keeps the core
//! usable with adapters that never produce SCIP.

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::extractor::{
    ExtractionContext, ExtractorOutcome, SymbolCandidate, EXTRACTOR_CONTRACT_VERSION,
};

/// The document a native extractor writes to stdout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeExtractorDocument {
    /// Extractor contract version the producer targets.
    pub contract_version: u32,
    /// The executable identity the producer reports for itself.
    pub tool_version: String,
    /// Repository-relative paths the producer processed.
    pub processed_files: Vec<String>,
    /// Canonical candidates.
    pub candidates: Vec<SymbolCandidate>,
    /// Non-fatal diagnostics.
    #[serde(default)]
    pub diagnostics: Vec<String>,
    /// Whether the producer can report generated-declaration origin.
    #[serde(default)]
    pub supports_generated_origin: bool,
    /// Fatal errors; any entry makes the run fail closed.
    #[serde(default)]
    pub fatal_errors: Vec<String>,
}

/// Parse and validate a native extractor document into an outcome.
pub fn parse(
    ctx: &ExtractionContext<'_>,
    stdout: &[u8],
    resolved_version: &str,
) -> Result<ExtractorOutcome> {
    let id = &ctx.config.id;
    let failed = |message: String| {
        Error::new(ErrorCode::ExtractionFailed, message)
            .with_detail(ErrorDetail::Extractor(id.clone()))
    };

    // A document this build cannot read is an extraction failure, not merely
    // malformed persisted state: nothing usable came back from the process.
    let document: NativeExtractorDocument = serde_json::from_slice(stdout)
        .map_err(|e| failed(format!("extractor `{id}` produced an unreadable document: {e}")))?;

    if document.contract_version != EXTRACTOR_CONTRACT_VERSION {
        return Err(failed(format!(
            "extractor `{id}` targets contract version {} but this build speaks {EXTRACTOR_CONTRACT_VERSION}",
            document.contract_version
        )));
    }

    // A partial surface is never accepted: the extractor itself said it could
    // not see everything.
    if !document.fatal_errors.is_empty() {
        return Err(failed(format!(
            "extractor `{id}` reported {} fatal error(s): {}",
            document.fatal_errors.len(),
            document.fatal_errors.join("; ")
        )));
    }

    for candidate in &document.candidates {
        validate_candidate(ctx, candidate)?;
    }

    Ok(ExtractorOutcome {
        extractor_id: id.clone(),
        resolved_version: resolved_version.to_string(),
        processed_files: document.processed_files.into_iter().collect(),
        candidates: document.candidates,
        diagnostics: document.diagnostics,
        supports_generated_origin: document.supports_generated_origin,
    })
}

/// Reject a candidate whose declared identity contradicts the policy or itself.
///
/// The extractor is an external process the repository can influence, so its
/// claims about language and hierarchy are checked rather than trusted.
fn validate_candidate(ctx: &ExtractionContext<'_>, candidate: &SymbolCandidate) -> Result<()> {
    let id = &ctx.config.id;
    let node = &candidate.node;
    let incomplete = |message: String| {
        Err(Error::new(ErrorCode::ExtractionIncomplete, message)
            .with_detail(ErrorDetail::Extractor(id.clone()))
            .with_detail(ErrorDetail::Symbol(node.key.to_string())))
    };

    let language = &ctx.config.language;
    if &node.language != language {
        return incomplete(format!(
            "extractor `{id}` is configured for language `{language}` but reported a `{}` symbol",
            node.language
        ));
    }
    if !node.key.as_str().starts_with(&format!("{language}::")) {
        return incomplete(format!(
            "extractor `{id}` reported key `{}`, which is not under `{language}::`",
            node.key
        ));
    }
    // Hierarchy is source-owned: a candidate may not name a parent its own key
    // does not derive from, which would attach it under a container it does not
    // belong to.
    if let Some(parent) = &node.parent_key {
        if node.key.parent().as_ref() != Some(parent) {
            return incomplete(format!(
                "extractor `{id}` reported key `{}` with unrelated parent `{parent}`",
                node.key
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::tests::{sample_config, sample_policy};
    use crate::policy::ExtractorConfig;
    use crate::symbol::{
        CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility,
    };
    use std::path::Path;

    fn node(key: &str, language: &str, parent: Option<&str>) -> CanonicalNode {
        CanonicalNode {
            language: language.into(),
            key: SymbolKey::new(key),
            parent_key: parent.map(SymbolKey::new),
            name: "Widget".into(),
            kind: SymbolKind::Struct,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A widget.".into()),
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            shape: Shape { form: ShapeForm::TypeDecl, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn document(candidates: Vec<SymbolCandidate>) -> NativeExtractorDocument {
        NativeExtractorDocument {
            contract_version: EXTRACTOR_CONTRACT_VERSION,
            tool_version: "test 1.0.0".into(),
            processed_files: vec!["src/lib.rs".into(), "src/a.rs".into()],
            candidates,
            diagnostics: vec!["one note".into()],
            supports_generated_origin: true,
            fatal_errors: Vec::new(),
        }
    }

    fn candidate(key: &str, language: &str, parent: Option<&str>) -> SymbolCandidate {
        SymbolCandidate { node: node(key, language, parent), location: None , is_test: false}
    }

    fn parse_document(
        config: &ExtractorConfig,
        document: &NativeExtractorDocument,
    ) -> Result<ExtractorOutcome> {
        let policy = sample_policy(config);
        let ctx = ExtractionContext {
            root: Path::new("/nonexistent-root"),
            work_dir: Path::new("/nonexistent-root/work").to_path_buf(),
            config,
            policy: &policy,
        };
        parse(&ctx, serde_json::to_vec(document).unwrap().as_slice(), "test 1.0.0")
    }

    #[test]
    fn a_well_formed_document_is_accepted() {
        let config = sample_config("rust");
        let doc = document(vec![
            candidate("rust::pkg:demo", "rust", None),
            candidate("rust::pkg:demo/struct:Widget", "rust", Some("rust::pkg:demo")),
        ]);
        let outcome = parse_document(&config, &doc).unwrap();
        assert_eq!(outcome.extractor_id, "rust");
        assert_eq!(outcome.resolved_version, "test 1.0.0");
        assert!(outcome.supports_generated_origin);
        assert_eq!(outcome.diagnostics, vec!["one note".to_string()]);
        assert_eq!(outcome.candidates.len(), 2);
        // Sorted into a BTreeSet regardless of the order the extractor listed them.
        assert_eq!(
            outcome.processed_files.iter().cloned().collect::<Vec<_>>(),
            ["src/a.rs", "src/lib.rs"]
        );
    }

    #[test]
    fn malformed_json_fails_extraction_rather_than_parsing_as_empty() {
        let config = sample_config("rust");
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: Path::new("/nonexistent-root"),
            work_dir: Path::new("/nonexistent-root/work").to_path_buf(),
            config: &config,
            policy: &policy,
        };
        let err = parse(&ctx, b"{ not json", "test 1.0.0").unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("unreadable"), "{}", err.message);
    }

    #[test]
    fn a_wrong_contract_version_is_rejected() {
        let config = sample_config("rust");
        let mut doc = document(Vec::new());
        doc.contract_version = EXTRACTOR_CONTRACT_VERSION + 1;
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains(&(EXTRACTOR_CONTRACT_VERSION + 1).to_string()));
        assert!(err.message.contains(&EXTRACTOR_CONTRACT_VERSION.to_string()));
    }

    #[test]
    fn fatal_errors_fail_closed_even_with_candidates_present() {
        let config = sample_config("rust");
        let mut doc = document(vec![candidate("rust::pkg:demo", "rust", None)]);
        doc.fatal_errors = vec!["src/a.rs did not compile".into()];
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("did not compile"), "{}", err.message);
    }

    #[test]
    fn a_candidate_in_another_language_is_incomplete() {
        let config = sample_config("rust");
        let doc = document(vec![candidate("rust::pkg:demo", "ts", None)]);
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("`ts`"), "{}", err.message);
    }

    #[test]
    fn a_key_outside_the_configured_language_is_incomplete() {
        let config = sample_config("rust");
        let doc = document(vec![candidate("ts::pkg:demo", "rust", None)]);
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("rust::"), "{}", err.message);
    }

    #[test]
    fn a_forged_parent_key_is_incomplete() {
        let config = sample_config("rust");
        // The key's real parent is `rust::pkg:demo`; the candidate claims to hang
        // off an unrelated container.
        let doc = document(vec![candidate(
            "rust::pkg:demo/struct:Widget",
            "rust",
            Some("rust::pkg:other"),
        )]);
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("unrelated parent"), "{}", err.message);
    }

    #[test]
    fn a_root_key_may_not_claim_a_parent() {
        let config = sample_config("rust");
        let doc = document(vec![candidate("rust::", "rust", Some("rust::pkg:demo"))]);
        let err = parse_document(&config, &doc).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
    }

    #[test]
    fn an_omitted_parent_key_is_allowed() {
        let config = sample_config("rust");
        let doc = document(vec![candidate("rust::pkg:demo/struct:Widget", "rust", None)]);
        assert!(parse_document(&config, &doc).is_ok());
    }
}
