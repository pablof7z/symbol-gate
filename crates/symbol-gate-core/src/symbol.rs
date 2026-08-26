//! The canonical symbol model: keys, kinds, declaration shape, and nodes.
//!
//! A canonical node carries only information owned by that one symbol. Children
//! are separate nodes, so adding a variant or a parameter never rewrites the
//! parent's canonical content.

use serde::{Deserialize, Serialize};

use crate::canonical::{normalize_one_line, sha256_hex};

/// Canonical identity of one reviewable declaration.
///
/// The rendered form is `<language>::<segment>/<segment>/...` where each segment
/// is `<kind-tag>:<name>` with an optional `#<disambiguator>` suffix. It is
/// derived from language, actual parent identity, kind, name, and an
/// adapter-supplied disambiguator; never from a file path or source range.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SymbolKey(String);

impl SymbolKey {
    /// Wrap an already-rendered canonical key.
    pub fn new(rendered: impl Into<String>) -> Self {
        Self(rendered.into())
    }

    /// Build a root key for a language.
    pub fn root(language: &str) -> Self {
        Self(format!("{language}::"))
    }

    /// Extend this key with one child segment.
    pub fn child(&self, kind: SymbolKind, name: &str, disambiguator: Option<&str>) -> Self {
        let mut out = self.0.clone();
        if !out.ends_with("::") {
            out.push('/');
        }
        out.push_str(kind.tag());
        out.push(':');
        out.push_str(&escape_segment(name));
        if let Some(d) = disambiguator {
            if !d.is_empty() {
                out.push('#');
                out.push_str(&escape_segment(d));
            }
        }
        Self(out)
    }

    /// The parent key, or `None` for a language root.
    pub fn parent(&self) -> Option<SymbolKey> {
        let (prefix, rest) = self.0.split_once("::")?;
        if rest.is_empty() {
            return None;
        }
        match rest.rsplit_once('/') {
            Some((head, _)) => Some(SymbolKey(format!("{prefix}::{head}"))),
            None => Some(SymbolKey::root(prefix)),
        }
    }

    /// The chain of ancestor keys, nearest parent first.
    pub fn ancestors(&self) -> Vec<SymbolKey> {
        let mut out = Vec::new();
        let mut current = self.clone();
        while let Some(parent) = current.parent() {
            out.push(parent.clone());
            current = parent;
        }
        out
    }

    /// The language prefix of this key.
    pub fn language(&self) -> &str {
        self.0.split_once("::").map(|(l, _)| l).unwrap_or("")
    }

    /// Rendered canonical key text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Portable filename stem for this key's symbol-owned note.
    ///
    /// Case- and Unicode-stable across operating systems; never derived from the
    /// symbol's own characters.
    pub fn note_stem(&self) -> String {
        sha256_hex(self.0.as_bytes())[..32].to_string()
    }
}

impl std::fmt::Display for SymbolKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn escape_segment(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '/' => "%2F".to_string(),
            '#' => "%23".to_string(),
            ':' => "%3A".to_string(),
            '%' => "%25".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// The declaration role of a symbol, normalized across languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    /// A workspace or repository root container.
    Repository,
    /// A package, crate, or distributable unit.
    Package,
    /// A module.
    Module,
    /// A namespace.
    Namespace,
    /// A struct or record type.
    Struct,
    /// A class.
    Class,
    /// An enumeration.
    Enum,
    /// A union type.
    Union,
    /// An interface.
    Interface,
    /// A trait or protocol.
    Trait,
    /// A named type alias.
    TypeAlias,
    /// A free function.
    Function,
    /// A method or associated function.
    Method,
    /// A constructor.
    Constructor,
    /// A field of a type.
    Field,
    /// A property or accessor.
    Property,
    /// A named constant.
    Constant,
    /// A static or module-level binding.
    Static,
    /// An enum variant or case.
    EnumVariant,
    /// A named callable parameter.
    Parameter,
    /// A named generic type parameter.
    TypeParameter,
    /// A named lifetime parameter.
    LifetimeParameter,
    /// A macro.
    Macro,
    /// A local variable or closure-local binding (excluded by default policy).
    Local,
    /// A declaration class the adapter recognized but Symbol Gate does not model.
    Other,
}

impl SymbolKind {
    /// Short stable tag used inside canonical symbol keys.
    pub fn tag(self) -> &'static str {
        use SymbolKind::*;
        match self {
            Repository => "repo",
            Package => "pkg",
            Module => "mod",
            Namespace => "ns",
            Struct => "struct",
            Class => "class",
            Enum => "enum",
            Union => "union",
            Interface => "iface",
            Trait => "trait",
            TypeAlias => "alias",
            Function => "fn",
            Method => "method",
            Constructor => "ctor",
            Field => "field",
            Property => "prop",
            Constant => "const",
            Static => "static",
            EnumVariant => "variant",
            Parameter => "param",
            TypeParameter => "tparam",
            LifetimeParameter => "lparam",
            Macro => "macro",
            Local => "local",
            Other => "other",
        }
    }

    /// Whether this kind provides context for children and therefore owes a
    /// one-line summary when new or changed.
    pub fn is_context_bearing(self) -> bool {
        use SymbolKind::*;
        matches!(
            self,
            Repository
                | Package
                | Module
                | Namespace
                | Struct
                | Class
                | Enum
                | Union
                | Interface
                | Trait
                | TypeAlias
        )
    }

    /// Whether this kind is a declaration parameter rather than a member.
    pub fn is_parameter(self) -> bool {
        matches!(
            self,
            SymbolKind::Parameter | SymbolKind::TypeParameter | SymbolKind::LifetimeParameter
        )
    }

    /// Every kind Symbol Gate can model, in stable order.
    pub fn all() -> &'static [SymbolKind] {
        use SymbolKind::*;
        &[
            Repository, Package, Module, Namespace, Struct, Class, Enum, Union, Interface,
            Trait, TypeAlias, Function, Method, Constructor, Field, Property, Constant,
            Static, EnumVariant, Parameter, TypeParameter, LifetimeParameter, Macro, Local,
            Other,
        ]
    }

    /// Parse a kind from its serialized snake_case name.
    pub fn from_wire(s: &str) -> Option<SymbolKind> {
        SymbolKind::all()
            .iter()
            .copied()
            .find(|k| k.wire_name() == s)
    }

    /// Serialized snake_case name of this kind.
    pub fn wire_name(self) -> &'static str {
        use SymbolKind::*;
        match self {
            Repository => "repository",
            Package => "package",
            Module => "module",
            Namespace => "namespace",
            Struct => "struct",
            Class => "class",
            Enum => "enum",
            Union => "union",
            Interface => "interface",
            Trait => "trait",
            TypeAlias => "type_alias",
            Function => "function",
            Method => "method",
            Constructor => "constructor",
            Field => "field",
            Property => "property",
            Constant => "constant",
            Static => "static",
            EnumVariant => "enum_variant",
            Parameter => "parameter",
            TypeParameter => "type_parameter",
            LifetimeParameter => "lifetime_parameter",
            Macro => "macro",
            Local => "local",
            Other => "other",
        }
    }
}

/// Declared visibility, normalized across languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Visible outside the package.
    Public,
    /// Visible within the package or crate.
    Package,
    /// Visible within the declaring module subtree.
    Module,
    /// Visible to subtypes.
    Protected,
    /// Visible only within the declaring scope.
    Private,
    /// The extractor did not report visibility.
    Unspecified,
}

/// Whether a declaration was authored in source or generated within the repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    /// Written directly in repository source.
    SourceAuthored,
    /// Produced by a repository-owned generator that the extractor reported.
    Generated {
        /// Extractor-reported generator identity, when available.
        generator: Option<String>,
    },
}

/// The normalized declaration role of a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeForm {
    /// A container: repository, package, module, or namespace.
    Container,
    /// A named type declaration.
    TypeDecl,
    /// A named contract: trait, interface, or protocol.
    ContractDecl,
    /// A callable declaration.
    Callable,
    /// A data member: field, property, constant, or static.
    DataMember,
    /// An enum variant or case.
    Variant,
    /// A declaration parameter.
    ParameterDecl,
    /// A macro declaration.
    MacroDecl,
    /// A role the adapter could not classify.
    Unclassified,
}

/// A language-neutral description of what a declaration declares.
///
/// Never a copied implementation body. Every field is normalized to one line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// The normalized declaration role.
    #[serde(default = "default_shape_form")]
    pub form: ShapeForm,
    /// Normalized declared type text, for fields, parameters, constants, aliases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_type: Option<String>,
    /// Normalized return type text for callables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_type: Option<String>,
    /// Normalized enum variant payload text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// Normalized default value text, when the language declares one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    // A callable deliberately carries no parameter count. Any parent field
    // derived from its children would make adding one parameter produce two
    // review items — the parameter, and the callable — which is the redundant
    // parent approval the child-independent design exists to prevent. The
    // parameter nodes themselves are the record, and they carry their own
    // positions.
    /// Sorted, deduplicated declaration modifiers such as `async` or `readonly`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<String>,
    /// Sorted, deduplicated declared bounds, supertraits, or extends clauses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<String>,
}

fn default_shape_form() -> ShapeForm {
    ShapeForm::Unclassified
}

impl Default for ShapeForm {
    fn default() -> Self {
        ShapeForm::Unclassified
    }
}

impl Shape {
    /// Normalize every text field and sort the multi-valued ones.
    pub fn normalized(mut self) -> Self {
        fn norm(v: &mut Option<String>) {
            if let Some(s) = v.take() {
                let n = normalize_one_line(&s);
                *v = if n.is_empty() { None } else { Some(n) };
            }
        }
        norm(&mut self.declared_type);
        norm(&mut self.return_type);
        norm(&mut self.payload);
        norm(&mut self.default_value);
        self.modifiers = dedup_sorted(self.modifiers);
        self.bounds = dedup_sorted(self.bounds);
        self
    }
}

fn dedup_sorted(values: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = values
        .into_iter()
        .map(|v| normalize_one_line(&v))
        .filter(|v| !v.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Where in a declaration a type occurrence appeared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeRefRole {
    /// The declared type of a field, parameter, constant, or alias.
    DeclaredType,
    /// A callable's return type.
    ReturnType,
    /// An enum variant payload type.
    Payload,
    /// A generic bound or supertrait.
    Bound,
    /// An implemented contract.
    Implements,
    /// A base type or extends clause.
    Extends,
}

/// Where a type occurrence resolves to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypeRefTarget {
    /// Resolves to another node in this surface.
    Resolved {
        /// The target node's canonical key.
        symbol_key: SymbolKey,
    },
    /// Resolves to a symbol outside the repository, identified by moniker.
    External {
        /// Extractor-reported cross-repository identity.
        moniker: String,
    },
    /// The extractor could not resolve the occurrence.
    Unresolved,
}

/// One resolvable reference from a declaration's shape to another symbol.
///
/// Type references never create hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TypeReference {
    /// Where in the declaration the occurrence appeared.
    pub role: TypeRefRole,
    /// Deterministic displayed text of the occurrence, retained even when unresolved.
    pub text: String,
    /// What the occurrence resolves to.
    pub target: TypeRefTarget,
}

/// One fenced code block from a symbol's `# Examples` documentation section.
///
/// Preserved verbatim (aside from a single trailing-newline trim) so it stays
/// valid input to `rustdoc`/`cargo test --doc`; Symbol Gate consumes examples,
/// it never rewrites them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocExample {
    /// The fence info string exactly as written, e.g. `rust`, `no_run`, `ignore`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub info_string: String,
    /// Fenced block contents, preserved verbatim for doctest use.
    pub code: String,
}

/// Where an intra-doc link resolves to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DocLinkTarget {
    /// Resolves uniquely to another node in this surface.
    Resolved {
        /// The target node's canonical key.
        symbol_key: SymbolKey,
    },
    /// No symbol in this surface matched, or more than one did.
    Unresolved,
}

/// One intra-doc link written in a symbol's own documentation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DocLink {
    /// The link text as written, e.g. `RelayUrl` from `` [`RelayUrl`] ``.
    pub text: String,
    /// What the link resolves to.
    pub target: DocLinkTarget,
}

/// One canonical reviewable symbol.
///
/// Field order here is documentation only; canonical JSON sorts members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalNode {
    /// Language identifier this symbol belongs to.
    pub language: String,
    /// Canonical identity.
    pub key: SymbolKey,
    /// Actual parent identity, absent only for a language root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_key: Option<SymbolKey>,
    /// Declared name as written in source.
    pub name: String,
    /// Declaration role.
    pub kind: SymbolKind,
    /// Adapter-supplied overload disambiguator, when the language permits overloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disambiguator: Option<String>,
    /// Zero-based ordinal among siblings whose order is semantically significant.
    ///
    /// Present for parameters, generic parameters, and positional variants; absent
    /// where sibling order carries no meaning, so that reordering unordered members
    /// does not manufacture review work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_within_parent: Option<u32>,
    /// Normalized declared visibility.
    pub visibility: Visibility,
    /// Normalized one-line source-owned summary, absent when source supplies none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Normalized extended Markdown documentation beyond the summary, excluding
    /// any `# Examples` section, absent when source supplies none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_documentation: Option<String>,
    /// Fenced code examples from a `# Examples` doc section, in source order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<DocExample>,
    /// Intra-doc links written in this symbol's own documentation, sorted and
    /// deduplicated by text and target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc_links: Vec<DocLink>,
    /// Normalized declaration shape.
    pub shape: Shape,
    /// Sorted resolved and unresolved type occurrences from this declaration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_type_references: Vec<TypeReference>,
    /// Sorted signed labels attached to this exact symbol.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// Whether the declaration was authored or generated.
    pub origin: Origin,
}

impl CanonicalNode {
    /// Whether this symbol owes a one-line summary when new or changed.
    pub fn requires_summary(&self) -> bool {
        self.kind.is_context_bearing()
    }

    /// Whether the required summary is present.
    pub fn has_required_summary(&self) -> bool {
        !self.requires_summary()
            || self.summary.as_ref().is_some_and(|s| !s.trim().is_empty())
    }

    /// Check that this node's key actually names this node.
    ///
    /// The key's final segment is built from kind, name, and disambiguator, but
    /// nothing forces an adapter to build it from the *normalized* name. When it
    /// does not, the node's `name` and its own key disagree: a name of
    /// `caf\u{65}\u{301}` keyed before normalization gives key segment
    /// `struct:cafe\u{301}` and displayed name `caf\u{e9}`, and `"a  b"` gives
    /// key `struct:a  b` and name `a b`. Nothing downstream notices, until an
    /// adapter that normalizes first re-keys every such symbol and the reviewer
    /// is handed a remove-plus-add for a declaration that never changed.
    ///
    /// `scan::build_surface` calls this so the disagreement is a named error
    /// rather than silent churn. A language root, whose key has no name segment,
    /// is exempt.
    pub fn check_key_agreement(&self) -> crate::error::Result<()> {
        let Some((_, rest)) = self.key.as_str().split_once("::") else {
            return Err(crate::error::Error::new(
                crate::error::ErrorCode::ExtractionIncomplete,
                format!(
                    "canonical key `{}` has no `<language>::` prefix; it cannot name a symbol",
                    self.key
                ),
            )
            .with_detail(crate::error::ErrorDetail::Symbol(self.key.to_string())));
        };
        if rest.is_empty() {
            return Ok(());
        }
        let actual = rest.rsplit_once('/').map_or(rest, |(_, last)| last);

        let mut expected = String::new();
        expected.push_str(self.kind.tag());
        expected.push(':');
        expected.push_str(&escape_segment(&normalize_one_line(&self.name)));
        if let Some(d) = self.disambiguator.as_deref().filter(|d| !d.is_empty()) {
            expected.push('#');
            expected.push_str(&escape_segment(d));
        }

        if actual == expected {
            return Ok(());
        }
        Err(crate::error::Error::new(
            crate::error::ErrorCode::ExtractionIncomplete,
            format!(
                "canonical key `{}` ends in `{actual}` but its own kind, name, and disambiguator                  render as `{expected}`; the extractor keyed this symbol by something other than                  the name it reports",
                self.key
            ),
        )
        .with_detail(crate::error::ErrorDetail::Symbol(self.key.to_string())))
    }

    /// Sort every multi-valued canonical field into deterministic order.
    ///
    /// This *establishes* the normalized form rather than asserting it, because
    /// an unnormalized name must never reach a digest. It does not fix the key,
    /// which was already built: adapters should normalize a name before passing
    /// it to [`SymbolKey::child`], and [`CanonicalNode::check_key_agreement`]
    /// reports the ones that do not.
    pub fn normalized(mut self) -> Self {
        self.name = normalize_one_line(&self.name);
        self.summary = self
            .summary
            .map(|s| normalize_one_line(&s))
            .filter(|s| !s.is_empty());
        self.extended_documentation = self
            .extended_documentation
            .map(|s| crate::canonical::normalize_doc_block(&s))
            .filter(|s| !s.is_empty());
        for example in &mut self.examples {
            example.info_string = normalize_one_line(&example.info_string);
            if let Some(trimmed) = example.code.strip_suffix('\n') {
                example.code = trimmed.to_string();
            }
        }
        for link in &mut self.doc_links {
            link.text = normalize_one_line(&link.text);
        }
        self.doc_links.sort();
        self.doc_links.dedup();
        self.shape = self.shape.normalized();
        for reference in &mut self.resolved_type_references {
            reference.text = normalize_one_line(&reference.text);
        }
        self.resolved_type_references.sort();
        self.resolved_type_references.dedup();
        self.labels = dedup_sorted(std::mem::take(&mut self.labels));
        self
    }
}

/// Inspection-only source location, never part of canonical identity or digests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Zero-based start line.
    pub start_line: u32,
    /// Zero-based start column.
    pub start_column: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_nest_and_walk_back_up() {
        let root = SymbolKey::root("rust");
        let pkg = root.child(SymbolKind::Package, "nmp-query", None);
        let ty = pkg.child(SymbolKind::Struct, "ReadSource", None);
        let field = ty.child(SymbolKind::Field, "relay", None);
        assert_eq!(field.as_str(), "rust::pkg:nmp-query/struct:ReadSource/field:relay");
        assert_eq!(field.parent().unwrap(), ty);
        assert_eq!(field.ancestors(), vec![ty, pkg, root]);
    }

    #[test]
    fn overloads_disambiguate() {
        let root = SymbolKey::root("ts");
        let a = root.child(SymbolKind::Method, "read", Some("0"));
        let b = root.child(SymbolKind::Method, "read", Some("1"));
        assert_ne!(a, b);
    }

    #[test]
    fn separators_in_names_cannot_forge_hierarchy() {
        let root = SymbolKey::root("rust");
        let forged = root.child(SymbolKind::Field, "a/struct:B", None);
        assert_eq!(forged.parent().unwrap(), root);
    }

    #[test]
    fn note_stems_are_portable() {
        let key = SymbolKey::new("rust::pkg:a/struct:B");
        let stem = key.note_stem();
        assert_eq!(stem.len(), 32);
        assert!(stem.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn context_bearing_kinds_owe_summaries() {
        assert!(SymbolKind::Struct.is_context_bearing());
        assert!(!SymbolKind::Field.is_context_bearing());
        assert!(!SymbolKind::Parameter.is_context_bearing());
    }

    fn struct_node() -> CanonicalNode {
        let key = SymbolKey::root("rust").child(SymbolKind::Struct, "A", None);
        CanonicalNode {
            language: "rust".into(),
            parent_key: None,
            key,
            name: "A".into(),
            kind: SymbolKind::Struct,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: None,
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    #[test]
    fn extended_docs_and_examples_do_not_satisfy_the_required_summary() {
        let mut node = struct_node();
        node.extended_documentation = Some("Detail, but no summary.".into());
        node.examples = vec![DocExample { info_string: "rust".into(), code: "f();".into() }];
        assert!(node.requires_summary());
        assert!(!node.has_required_summary());
    }

    #[test]
    fn a_summary_alone_satisfies_completeness_with_no_other_doc_fields() {
        let mut node = struct_node();
        node.summary = Some("A thing.".into());
        assert!(node.has_required_summary());
        assert!(node.extended_documentation.is_none());
        assert!(node.examples.is_empty());
        assert!(node.doc_links.is_empty());
    }

    #[test]
    fn extended_documentation_normalizes_whitespace_and_collapses_to_none_when_blank() {
        let mut node = struct_node();
        node.extended_documentation = Some("   \n\n  ".into());
        let node = node.normalized();
        assert!(node.extended_documentation.is_none());
    }

    #[test]
    fn an_example_keeps_its_code_and_trims_one_trailing_newline() {
        let mut node = struct_node();
        node.examples =
            vec![DocExample { info_string: " rust ".into(), code: "f();\n".into() }];
        let node = node.normalized();
        assert_eq!(node.examples[0].info_string, "rust");
        assert_eq!(node.examples[0].code, "f();");
    }

    #[test]
    fn an_undocumented_node_serializes_no_new_doc_keys() {
        let node = struct_node().normalized();
        let value = serde_json::to_value(&node).unwrap();
        let object = value.as_object().unwrap();
        assert!(!object.contains_key("extended_documentation"), "{object:?}");
        assert!(!object.contains_key("examples"), "{object:?}");
        assert!(!object.contains_key("doc_links"), "{object:?}");
    }

    #[test]
    fn duplicate_doc_links_collapse_on_normalization() {
        let mut node = struct_node();
        node.doc_links = vec![
            DocLink { text: "Foo".into(), target: DocLinkTarget::Unresolved },
            DocLink { text: "Foo".into(), target: DocLinkTarget::Unresolved },
        ];
        let node = node.normalized();
        assert_eq!(node.doc_links.len(), 1);
    }
}
