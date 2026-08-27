//! The signed extraction policy: what is in scope, who extracts it, and how it
//! is normalized.
//!
//! The policy is authored as TOML at `.symbol-gate/policy.toml` and hashed in a
//! separate canonical JSON projection, so TOML formatting never changes the
//! signed digest.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canonical::{digest_of, NORMALIZATION_VERSION};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::symbol::{SymbolKey, SymbolKind, Visibility};

/// Format version of the policy document.
pub const POLICY_FORMAT_VERSION: u32 = 1;

/// How the policy treats repository-owned generated declarations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedCodePolicy {
    /// Generated declarations are not reviewable.
    #[default]
    Exclude,
    /// Generated declarations are reviewable when the extractor reports them.
    Include,
    /// Generated declarations are reviewable and the extractor must report them.
    ///
    /// An extractor that cannot report generated origin fails with
    /// [`ErrorCode::CoverageUnsupported`] rather than claiming completeness.
    Require,
}

/// How the policy treats an in-scope file its extractor never reported indexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UnindexedFilePolicy {
    /// Fail closed: a claimed file that the indexer never reported is a coverage failure.
    #[default]
    Fail,
    /// Accept claimed files the indexer omitted, provided they declare no symbols.
    ///
    /// Chosen only when an indexer is known to omit symbol-free documents.
    AllowUnreported,
}

/// How an extractor delivers its results to Symbol Gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractorProtocol {
    /// The command writes a SCIP protobuf index.
    #[default]
    Scip,
    /// The command writes a Symbol Gate candidate document on stdout.
    Native,
}

/// One configured language extractor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractorConfig {
    /// Stable identifier, unique within the policy.
    pub id: String,
    /// Language identifier this extractor produces symbols for.
    pub language: String,
    /// First-party preset this configuration was derived from, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Delivery protocol.
    #[serde(default)]
    pub protocol: ExtractorProtocol,
    /// Argv of the indexing command, run with the repository root as its working directory.
    pub command: Vec<String>,
    /// Argv of a command whose stdout identifies the pinned executable version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version_command: Vec<String>,
    /// The exact executable identity this policy was approved against.
    ///
    /// A version drift is a policy change and requires reapproval.
    pub pinned_version: String,
    /// Repository-relative path the command writes its index to, for `scip` protocol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    /// Globs, relative to the repository root, of the source files this extractor claims.
    pub claims: Vec<String>,
    /// Seconds before the extractor process is killed and scanning fails closed.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    /// Treatment of claimed files the indexer never reported.
    #[serde(default)]
    pub unindexed_files: UnindexedFilePolicy,
    /// Environment variables set for the extractor process, sorted by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, String)>,
}

fn default_timeout_secs() -> u64 {
    900
}

/// One signed label attached to an exact canonical symbol key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LabelBinding {
    /// The exact symbol the labels attach to.
    pub symbol_key: SymbolKey,
    /// Sorted, deduplicated label values.
    pub values: Vec<String>,
}

/// Which declaration classes are reviewable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolKindPolicy {
    /// Reviewable kinds, sorted by wire name.
    pub included: Vec<SymbolKind>,
}

impl Default for SymbolKindPolicy {
    fn default() -> Self {
        let mut included: Vec<SymbolKind> = SymbolKind::all()
            .iter()
            .copied()
            .filter(|k| !matches!(k, SymbolKind::Local | SymbolKind::Other))
            .collect();
        included.sort_by_key(|k| k.wire_name());
        Self { included }
    }
}

impl SymbolKindPolicy {
    /// Whether a kind is reviewable under this policy.
    pub fn includes(&self, kind: SymbolKind) -> bool {
        self.included.contains(&kind)
    }
}

/// Which symbols a human is asked to approve, one at a time.
///
/// Separate from [`SymbolKindPolicy`], which decides what enters the surface at
/// all. A symbol can be fully extracted and navigable while not being something
/// anyone signs on its own: a parameter is what makes its callable judgeable,
/// not a separate approval, and 1,397 parameter rows on a real workspace are
/// read less carefully rather than more.
///
/// # This is not the only thing that excludes a symbol
///
/// A parameter, a variant, a field or a generic parameter is *also* excluded by
/// being a **member** — part of the declaration text its owner is signed on. See
/// [`crate::declaration::hosts_member`]. That is a structural fact about the
/// language rather than a policy choice, it is not configurable, and it is what
/// makes the exclusion safe: the parameter is not dropped from review, it is
/// inside the declaration the reviewer reads and signs.
///
/// This policy is the configurable half, and it is signed, so widening it is
/// itself something a human approves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewablePolicy {
    /// Kinds that are extracted and signed but never their own review item.
    pub excluded_kinds: Vec<SymbolKind>,
    /// Whether a symbol whose declared visibility is known non-public is excluded.
    ///
    /// Only *known*: a symbol whose visibility an extractor does not report stays
    /// reviewable. scip-typescript reports none for anything, so treating absence
    /// as private would silently stop reviewing an entire language.
    pub exclude_non_public: bool,
}

impl Default for ReviewablePolicy {
    fn default() -> Self {
        Self {
            excluded_kinds: vec![SymbolKind::Parameter, SymbolKind::EnumVariant],
            exclude_non_public: true,
        }
    }
}

impl Policy {
    /// The document a key signs to approve this policy.
    ///
    /// The canonical projection, indented — the policy as a person would read
    /// it, for the same reason a reviewer is shown a declaration rather than a
    /// hash of one. Normalized first, so authoring order cannot change the text.
    ///
    /// One implementation, used by signing and by verification alike. Two would
    /// be two chances to disagree, and any disagreement makes every policy
    /// signature fail.
    pub fn document(&self) -> Result<String> {
        crate::canonical::to_canonical_indented_string(&self.clone().normalized())
    }
}

impl ReviewablePolicy {
    /// Whether a symbol is something a human approves on its own.
    ///
    /// Visibility is judged on the symbol's own declaration and never inherited:
    /// a private module can re-export public API, so an ancestor walk would hide
    /// real API behind a private container.
    pub fn includes(&self, node: &crate::symbol::CanonicalNode) -> bool {
        if self.excluded_kinds.contains(&node.kind) {
            return false;
        }
        if self.exclude_non_public && node.visibility == Visibility::Private {
            return false;
        }
        true
    }
}

/// The complete signed extraction policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Policy document format version.
    #[serde(default = "default_format_version")]
    pub format_version: u32,
    /// Stable repository identity, created once at `init` and never derived from a path.
    pub repository_id: String,
    /// Normalization contract version the surface is built under.
    #[serde(default = "default_normalization_version")]
    pub normalization_version: u32,
    /// Repository-relative source roots, sorted.
    pub roots: Vec<String>,
    /// Globs excluded from scope entirely, sorted.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Globs identifying which files under a root count as source, sorted.
    ///
    /// A file matching a source glob but claimed by no extractor is a coverage
    /// failure; a file matching none is not source and is ignored.
    #[serde(default = "default_source_globs")]
    pub source_globs: Vec<String>,
    /// Configured extractors, sorted by id.
    pub extractors: Vec<ExtractorConfig>,
    /// Reviewable declaration classes.
    #[serde(default)]
    pub symbol_kinds: SymbolKindPolicy,
    /// Treatment of repository-owned generated declarations.
    #[serde(default)]
    pub generated_code: GeneratedCodePolicy,
    /// Which symbols are separately approvable.
    #[serde(default)]
    pub reviewable: ReviewablePolicy,
    /// Whether test code is reviewable vocabulary.
    ///
    /// Off by default. A test name is not part of a codebase's declared
    /// architecture: `retries_only_definite_pre_handoff_failure_until_exact_ceiling`
    /// describes an assertion, not a concept the design accepts, and reviewing
    /// it buries the declarations that do matter. Turning this on is an explicit
    /// policy decision and, being signed, is itself reviewable.
    #[serde(default)]
    pub include_test_code: bool,
    /// Signed labels, sorted by symbol key.
    #[serde(default)]
    pub labels: Vec<LabelBinding>,
}

fn default_format_version() -> u32 {
    POLICY_FORMAT_VERSION
}

fn default_normalization_version() -> u32 {
    NORMALIZATION_VERSION
}

/// Default source-file globs.
///
/// Broad on purpose: a language with no configured extractor must surface as an
/// uncovered-file failure, not vanish from scope.
pub fn default_source_globs() -> Vec<String> {
    [
        "**/*.c", "**/*.cc", "**/*.cpp", "**/*.cs", "**/*.go", "**/*.h", "**/*.hpp",
        "**/*.java", "**/*.js", "**/*.jsx", "**/*.kt", "**/*.mjs", "**/*.php", "**/*.py",
        "**/*.rb", "**/*.rs", "**/*.scala", "**/*.swift", "**/*.ts", "**/*.tsx",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Default exclusion globs for build output and vendored dependencies.
pub fn default_exclude_globs() -> Vec<String> {
    [
        "**/.git/**",
        "**/.symbol-gate/**",
        "**/dist/**",
        "**/node_modules/**",
        "**/target/**",
        "**/vendor/**",
        // Build-tool conventions for code that is compiled but never exported.
        // Cargo builds `tests/`, `benches/`, and `examples/` as their own
        // targets, and nothing in them is importable, so their names are not
        // vocabulary the crate declares.
        //
        // Written into the policy rather than decided inside an extractor,
        // because the policy is signed: a repository that wants its examples
        // reviewed edits one line, and any change to what is in scope moves the
        // policy digest and needs a signature. An exclusion decided in a binary
        // would silently change what gets reviewed on an upgrade, with nothing
        // in the evidence to show it.
        "**/benches/**",
        "**/examples/**",
        "**/tests/**",
        "**/__mocks__/**",
        "**/__tests__/**",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Whether a string is a plain lowercase identifier safe in keys and paths.
///
/// Deliberately narrow: extractor ids and language names end up in canonical
/// symbol keys, filesystem paths, and error messages, and every one of those
/// gives a separator or a case-folding difference a way to mean something.
fn is_plain_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl Policy {
    /// Read and validate a policy from a TOML file.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let policy: Policy = toml::from_str(&text).map_err(|e| {
            Error::new(ErrorCode::PolicyInvalid, format!("{}: {e}", path.display()))
        })?;
        policy.validate()?;
        Ok(policy.normalized())
    }

    /// Write this policy as TOML, creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(&self.clone().normalized()).map_err(|e| {
            Error::new(ErrorCode::PolicyInvalid, format!("cannot serialize policy: {e}"))
        })?;
        crate::store::write_atomic(path, text.as_bytes())
    }

    /// Sort every multi-valued field into canonical order.
    pub fn normalized(mut self) -> Self {
        self.roots.sort();
        self.roots.dedup();
        self.exclude.sort();
        self.exclude.dedup();
        self.source_globs.sort();
        self.source_globs.dedup();
        self.extractors.sort_by(|a, b| a.id.cmp(&b.id));
        for extractor in &mut self.extractors {
            extractor.claims.sort();
            extractor.claims.dedup();
            extractor.env.sort();
        }
        self.symbol_kinds.included.sort_by_key(|k| k.wire_name());
        self.symbol_kinds.included.dedup();
        self.labels.sort();
        for label in &mut self.labels {
            label.values.sort();
            label.values.dedup();
        }
        self.labels.dedup_by(|a, b| a.symbol_key == b.symbol_key);
        self
    }

    /// Reject structurally invalid policies before they reach extraction.
    pub fn validate(&self) -> Result<()> {
        if self.format_version != POLICY_FORMAT_VERSION {
            return Err(Error::new(
                ErrorCode::PolicyInvalid,
                format!(
                    "unsupported policy format_version {} (expected {POLICY_FORMAT_VERSION})",
                    self.format_version
                ),
            ));
        }
        if self.normalization_version != NORMALIZATION_VERSION {
            return Err(Error::new(
                ErrorCode::PolicyInvalid,
                format!(
                    "policy normalization_version {} is not supported by this build ({NORMALIZATION_VERSION})",
                    self.normalization_version
                ),
            ));
        }
        if self.repository_id.trim().is_empty() {
            return Err(Error::new(ErrorCode::PolicyInvalid, "repository_id is empty"));
        }
        if self.roots.is_empty() {
            return Err(Error::new(ErrorCode::PolicyInvalid, "policy declares no source roots"));
        }
        if self.extractors.is_empty() {
            return Err(Error::new(ErrorCode::PolicyInvalid, "policy declares no extractors"));
        }
        let mut ids: Vec<&str> = self.extractors.iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        let count = ids.len();
        ids.dedup();
        if ids.len() != count {
            return Err(Error::new(ErrorCode::PolicyInvalid, "duplicate extractor id"));
        }
        for extractor in &self.extractors {
            // `id` names a work-directory component and keys ownership checks;
            // `language` is spliced unescaped into every symbol key this
            // extractor produces, so `a::b` would make `SymbolKey::parent` walk
            // out of its own namespace and reparent nodes under another
            // extractor's symbols. Both must be plain identifiers.
            if !is_plain_identifier(&extractor.id) {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!(
                        "extractor id `{}` must be a non-empty [a-z0-9_-] identifier",
                        extractor.id
                    ),
                ));
            }
            if !is_plain_identifier(&extractor.language) {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!(
                        "extractor `{}` declares language `{}`; a language must be a \
                         non-empty [a-z0-9_-] identifier",
                        extractor.id, extractor.language
                    ),
                )
                .with_detail(ErrorDetail::Extractor(extractor.id.clone())));
            }
            // Zero would mean "never kill this process". Repository contents must
            // not be able to ask for an extractor that runs forever.
            if extractor.timeout_secs == 0 {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!(
                        "extractor `{}` sets timeout_secs = 0; a timeout is what makes \
                         extraction fail closed and cannot be disabled",
                        extractor.id
                    ),
                )
                .with_detail(ErrorDetail::Extractor(extractor.id.clone())));
            }
            if extractor.command.is_empty() {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!("extractor `{}` has an empty command", extractor.id),
                ));
            }
            if extractor.pinned_version.trim().is_empty() {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!("extractor `{}` has no pinned_version", extractor.id),
                ));
            }
            if extractor.claims.is_empty() {
                return Err(Error::new(
                    ErrorCode::PolicyInvalid,
                    format!("extractor `{}` claims no files", extractor.id),
                ));
            }
        }
        Ok(())
    }

    /// Labels attached to one exact symbol key, in canonical order.
    pub fn labels_for(&self, key: &SymbolKey) -> Vec<String> {
        self.labels
            .iter()
            .find(|binding| &binding.symbol_key == key)
            .map(|binding| binding.values.clone())
            .unwrap_or_default()
    }

    /// Lowercase hex SHA-256 of the canonical policy projection.
    ///
    /// Covers included paths, exclusions, source globs, symbol kinds, extractor
    /// identities and versions, generated-code treatment, labels, and the
    /// normalization version, so any of them changing forces reapproval.
    pub fn digest(&self) -> Result<String> {
        digest_of(&self.clone().normalized())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbol::{
        CanonicalNode, Origin, Shape, SymbolKey, Visibility,
    };

    fn sample() -> Policy {
        Policy {
            include_test_code: false,
            reviewable: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-test".into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: vec!["src".into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![ExtractorConfig {
                id: "rust".into(),
                language: "rust".into(),
                preset: Some("rust-analyzer-scip".into()),
                protocol: ExtractorProtocol::Scip,
                command: vec!["rust-analyzer".into(), "scip".into(), ".".into()],
                version_command: vec!["rust-analyzer".into(), "--version".into()],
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

    #[test]
    fn digest_ignores_authoring_order() {
        let mut a = sample();
        a.roots = vec!["b".into(), "a".into()];
        let mut b = sample();
        b.roots = vec!["a".into(), "b".into()];
        assert_eq!(a.digest().unwrap(), b.digest().unwrap());
    }

    #[test]
    fn digest_tracks_extractor_version() {
        let a = sample();
        let mut b = sample();
        b.extractors[0].pinned_version = "rust-analyzer 2.0.0".into();
        assert_ne!(a.digest().unwrap(), b.digest().unwrap());
    }

    #[test]
    fn local_bindings_are_excluded_by_default() {
        assert!(!SymbolKindPolicy::default().includes(SymbolKind::Local));
        assert!(SymbolKindPolicy::default().includes(SymbolKind::Parameter));
    }

    #[test]
    fn a_zero_extractor_timeout_is_rejected() {
        // Regression for S2: `timeout_secs = 0` meant "never kill this process",
        // so repository contents could ask for an extractor that hangs forever.
        let mut policy = sample();
        policy.extractors[0].timeout_secs = 0;
        let err = policy.validate().unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
        assert!(err.message.contains("timeout_secs = 0"), "{}", err.message);
        assert!(err.message.contains("fail closed"), "{}", err.message);
    }

    #[test]
    fn a_language_carrying_key_syntax_is_rejected() {
        // Regression for S4. `SymbolKey::root` splices the language in unescaped,
        // so `rust::pkg:core` produces keys whose `parent()` chain climbs out of
        // its own namespace and lands on another extractor's real symbols.
        let forged = "rust::pkg:core";
        let key = SymbolKey::root(forged).child(SymbolKind::Package, "demo", None);

        // `SymbolKey` splits on the *first* `::`, so a language carrying one is
        // not the namespace it claims: this key reports its language as `rust`
        // and its ancestor chain terminates at `rust::` — the root of whatever
        // other extractor is configured for plain `rust`. The node is attributed
        // to, and reparents under, a namespace it does not belong to.
        assert_eq!(key.language(), "rust");
        assert_eq!(key.ancestors().last().unwrap().as_str(), "rust::");
        assert_ne!(key.language(), forged);

        let mut policy = sample();
        policy.extractors[0].language = forged.into();
        let err = policy.validate().unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
        assert!(err.message.contains(forged), "{}", err.message);
    }

    #[test]
    fn the_downstream_key_check_does_not_cover_a_forged_language() {
        // `CanonicalNode::check_key_agreement` (called from `scan::build_surface`)
        // independently rejects a forged-language node — but only the shallowest
        // one, where the whole `pkg:core::pkg:demo` remainder is compared against
        // the rendered segment. One level down the final segment renders normally
        // and the check passes, so rejecting the language in `Policy::validate` is
        // what actually closes the class. Both checks are kept: this one is a
        // guard against the other moving.
        let forged = "rust::pkg:core";
        let root = SymbolKey::root(forged);
        let package = root.child(SymbolKind::Package, "demo", None);
        let inner = package.child(SymbolKind::Struct, "W", None);

        assert!(node_at(&package, "demo", SymbolKind::Package).check_key_agreement().is_err());
        assert!(
            node_at(&inner, "W", SymbolKind::Struct).check_key_agreement().is_ok(),
            "the downstream check now covers depth 2; say so in the comment above \
             before relying on it"
        );
    }

    /// A minimal node carrying one key, for the key-agreement checks above.
    fn node_at(key: &SymbolKey, name: &str, kind: SymbolKind) -> CanonicalNode {
        CanonicalNode {
            language: "rust".into(),
            key: key.clone(),
            parent_key: key.parent(),
            name: name.into(),
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: None,
            extended_documentation: None,
            doc_links: Vec::new(),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    #[test]
    fn identifiers_must_be_plain_lowercase() {
        for bad in ["", "Rust", "rust lang", "a/b", "a::b", "a.b", "rust\u{200b}"] {
            let mut policy = sample();
            policy.extractors[0].language = bad.into();
            assert_eq!(
                policy.validate().unwrap_err().code,
                ErrorCode::PolicyInvalid,
                "accepted language {bad:?}"
            );

            let mut policy = sample();
            policy.extractors[0].id = bad.into();
            assert_eq!(
                policy.validate().unwrap_err().code,
                ErrorCode::PolicyInvalid,
                "accepted extractor id {bad:?}"
            );
        }
        for good in ["rust", "typescript", "c-sharp", "py_3", "go2"] {
            let mut policy = sample();
            policy.extractors[0].language = good.into();
            policy.extractors[0].id = good.into();
            policy.validate().unwrap_or_else(|e| panic!("rejected {good:?}: {e}"));
        }
    }

    #[test]
    fn toml_round_trip_preserves_digest() {
        let policy = sample().normalized();
        let text = toml::to_string_pretty(&policy).unwrap();
        let parsed: Policy = toml::from_str(&text).unwrap();
        assert_eq!(policy.digest().unwrap(), parsed.normalized().digest().unwrap());
    }
}
