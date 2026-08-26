//! Convert a SCIP index into canonical symbol candidates.
//!
//! SCIP symbol strings already encode real hierarchy through their descriptor
//! chain, including parameters and generic parameters, so Symbol Gate never
//! invents a parent.

use std::collections::BTreeSet;

use crate::error::Result;
use crate::extractor::{ExtractorOutcome, SymbolCandidate};
use crate::policy::ExtractorConfig;
use crate::symbol::{SymbolKey, SymbolKind};

/// One parsed SCIP descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    /// The descriptor name with SCIP escaping removed.
    pub name: String,
    /// The descriptor suffix that determines the declaration class.
    pub suffix: DescriptorSuffix,
    /// The method disambiguator, present only for method descriptors.
    pub disambiguator: Option<String>,
}

/// SCIP descriptor suffixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptorSuffix {
    /// `foo/` — a namespace, module, or package path element.
    Namespace,
    /// `Foo#` — a type.
    Type,
    /// `foo.` — a term.
    Term,
    /// `foo().` — a method, with optional disambiguator.
    Method,
    /// `[foo]` — a generic type parameter.
    TypeParameter,
    /// `(foo)` — a callable parameter.
    Parameter,
    /// `foo:` — a meta descriptor.
    Meta,
    /// `foo!` — a macro.
    Macro,
    /// A local binding.
    Local,
}

/// Parse a SCIP symbol string into its package identity and descriptor chain.
pub fn parse_symbol(symbol: &str) -> Result<ParsedSymbol> {
    let _ = symbol;
    todo!("implemented by the scip-adapter worker")
}

/// A SCIP symbol string decomposed into its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSymbol {
    /// Indexing scheme, for example `rust-analyzer` or `scip-typescript`.
    pub scheme: String,
    /// Package manager identity.
    pub manager: String,
    /// Package name.
    pub package_name: String,
    /// Package version.
    pub package_version: String,
    /// Descriptor chain from outermost to innermost.
    pub descriptors: Vec<Descriptor>,
    /// Whether the symbol is a local binding rather than a global declaration.
    pub is_local: bool,
}

impl ParsedSymbol {
    /// Build the canonical key for this symbol under a language identifier.
    pub fn canonical_key(&self, language: &str, kinds: &[SymbolKind]) -> Option<SymbolKey> {
        let _ = (language, kinds);
        todo!("implemented by the scip-adapter worker")
    }
}

/// Convert a SCIP index file into canonical candidates.
pub fn convert_index(
    index_bytes: &[u8],
    config: &ExtractorConfig,
    resolved_version: &str,
) -> Result<ExtractorOutcome> {
    let _ = (index_bytes, config, resolved_version);
    todo!("implemented by the scip-adapter worker")
}

/// The repository-relative documents a SCIP index reports processing.
pub fn processed_files(index_bytes: &[u8]) -> Result<BTreeSet<String>> {
    let _ = index_bytes;
    todo!("implemented by the scip-adapter worker")
}

/// Normalize an extractor-reported signature into a canonical declaration shape.
pub fn shape_from_signature(
    kind: SymbolKind,
    signature_text: &str,
) -> crate::symbol::Shape {
    let _ = (kind, signature_text);
    todo!("implemented by the scip-adapter worker")
}

/// Extract the first non-empty prose paragraph from SCIP documentation chunks.
///
/// Code fences carrying the declaration signature are skipped: they are shape,
/// not description.
pub fn summary_from_documentation(chunks: &[String]) -> Option<String> {
    let _ = chunks;
    todo!("implemented by the scip-adapter worker")
}

/// Candidates sorted into deterministic order for surface construction.
pub fn sort_candidates(candidates: &mut [SymbolCandidate]) {
    candidates.sort_by(|a, b| a.node.key.cmp(&b.node.key));
}
