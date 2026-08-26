//! Convert a SCIP index into canonical symbol candidates.
//!
//! SCIP symbol strings already encode real hierarchy through their descriptor
//! chain, including parameters and generic parameters, so Symbol Gate never
//! invents a parent.
//!
//! # What real indexers actually supply
//!
//! The two first-party presets sit at opposite ends of the SCIP feature space,
//! and the adapter is built to span both. Observed against `rust-analyzer`
//! 1.96.0 and `scip-typescript` 0.4.0:
//!
//! | | rust-analyzer | scip-typescript |
//! |---|---|---|
//! | `SymbolInformation.kind` | always set | always `UnspecifiedKind` |
//! | `display_name` | set | always empty |
//! | `signature_documentation` | set, **zero occurrences** | absent |
//! | declaration text | `signature_documentation.text` | fenced block in `documentation[0]` |
//! | parameters | `local N` symbols with `enclosing_symbol` | real `(name)` / `[name]` descriptors |
//! | `external_symbols` | empty | empty |
//! | `relationships` | none | `is_implementation` for `extends`/`implements` |
//!
//! Three consequences are baked into this module and are limitations, not bugs:
//!
//! 1. **Type-reference roles are approximate for indexers that populate
//!    `signature_documentation.occurrences`, and no type references at all are
//!    produced for the two first-party presets.** rust-analyzer emits a
//!    signature but no occurrences inside it, and scip-typescript emits no
//!    signature message at all, so neither yields resolvable occurrences.
//!    [`convert_index`] does implement the occurrence path for indexers that do
//!    populate it (scip-java, scip-go), assigning [`TypeRefRole`] by comparing
//!    the occurrence offset against the return-type, bound, payload, and
//!    parameter spans this module parses out of the signature text; an
//!    occurrence that falls in none of those spans is recorded as
//!    [`TypeRefRole::DeclaredType`] rather than guessed. `relationships` marked
//!    `is_implementation` are additionally recorded as
//!    [`TypeRefRole::Implements`], because for TypeScript that is the *only*
//!    signal that a class changed its base class — the hover text scip-typescript
//!    emits omits the `extends` clause entirely.
//! 2. **Visibility is only recovered where the indexer's declaration text keeps
//!    it.** rust-analyzer preserves `pub` / `pub(crate)`, so Rust visibility is
//!    exact, including the private default. scip-typescript's hover text drops
//!    `export`, `private`, and `protected`, so every TypeScript symbol reports
//!    [`Visibility::Unspecified`] rather than a guess.
//! 3. **Generated origin is never claimed.** SCIP has a `Generated` symbol role
//!    and this module honours it when present, but neither preset ever sets it,
//!    so [`ExtractorOutcome::supports_generated_origin`] is always `false` and a
//!    policy that *requires* generated-origin reporting fails closed upstream.
//!
//! # Parameter identity
//!
//! Because rust-analyzer reports parameters as `local` symbols rather than
//! descriptors, a local carrying a non-empty `enclosing_symbol` is attached to
//! its enclosing declaration's key. That path needs a guard: rust-analyzer also
//! reports *closure* parameters as `Parameter` locals enclosed by the containing
//! function, so a closure binding named like a real parameter would otherwise
//! collide with it. Parameters are therefore admitted only when their name
//! appears in the enclosing declaration's own parsed parameter list, matched in
//! definition-occurrence order; anything left over is a body-local binding and is
//! dropped with a diagnostic.
//!
//! `position_within_parent` is taken from that same parsed parameter list — the
//! declared slot index — not from occurrence order, so it is stable against the
//! indexer reordering its output. Value parameters and generic parameters have
//! separate ordinal spaces, and a receiver (`self` / `this`) occupies slot 0 of
//! the value space when the language declares one.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use protobuf::Message;
use scip::types::symbol_information::Kind as ScipKind;
use scip::types::{Index, SymbolInformation, SymbolRole};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::extractor::{ExtractorOutcome, SymbolCandidate};
use crate::policy::ExtractorConfig;
use crate::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SourceLocation, SymbolKey, SymbolKind, TypeRefRole,
    TypeRefTarget, TypeReference, Visibility,
};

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
    let chars: Vec<char> = symbol.chars().collect();
    let mut at = 0usize;

    let scheme = take_escaped_field(&chars, &mut at)
        .ok_or_else(|| malformed(symbol, "symbol has no scheme"))?;
    if scheme.is_empty() {
        return Err(malformed(symbol, "symbol has an empty scheme"));
    }

    // `local <id>` is the whole grammar for a local: no package, no descriptors.
    if scheme == "local" {
        let id: String = chars[at..].iter().collect();
        if id.is_empty() {
            return Err(malformed(symbol, "local symbol has no identifier"));
        }
        return Ok(ParsedSymbol {
            scheme,
            manager: String::new(),
            package_name: String::new(),
            package_version: String::new(),
            descriptors: Vec::new(),
            is_local: true,
        });
    }

    let manager = take_escaped_field(&chars, &mut at)
        .ok_or_else(|| malformed(symbol, "symbol has no package manager"))?;
    let package_name = take_escaped_field(&chars, &mut at)
        .ok_or_else(|| malformed(symbol, "symbol has no package name"))?;
    let package_version = take_escaped_field(&chars, &mut at)
        .ok_or_else(|| malformed(symbol, "symbol has no package version"))?;
    let descriptors = parse_descriptors(symbol, &chars, at)?;

    Ok(ParsedSymbol {
        scheme,
        manager,
        package_name,
        package_version,
        descriptors,
        is_local: false,
    })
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
    ///
    /// The package version is deliberately excluded: a dependency bump must not
    /// churn every key in the surface.
    pub fn canonical_key(&self, language: &str, kinds: &[SymbolKind]) -> Option<SymbolKey> {
        if self.is_local || kinds.len() != self.descriptors.len() {
            return None;
        }
        let root = SymbolKey::root(language);
        let mut key = root.clone();
        if !self.package_name.is_empty() && self.package_name != "." {
            key = key.child(SymbolKind::Package, &self.package_name, None);
        }
        for (descriptor, kind) in self.descriptors.iter().zip(kinds) {
            key = key.child(*kind, &descriptor.name, descriptor.disambiguator.as_deref());
        }
        if key == root {
            return None;
        }
        Some(key)
    }

    /// Whether this symbol belongs to the same package as another.
    ///
    /// Version is excluded for the same reason it is excluded from keys.
    pub fn same_package_as(&self, other: &ParsedSymbol) -> bool {
        !self.is_local
            && !other.is_local
            && self.scheme == other.scheme
            && self.manager == other.manager
            && self.package_name == other.package_name
    }
}

/// Convert a SCIP index file into canonical candidates.
pub fn convert_index(
    index_bytes: &[u8],
    config: &ExtractorConfig,
    resolved_version: &str,
) -> Result<ExtractorOutcome> {
    let index = Index::parse_from_bytes(index_bytes).map_err(|e| {
        Error::new(
            ErrorCode::ExtractionFailed,
            format!("extractor `{}` wrote a malformed SCIP index: {e}", config.id),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone()))
    })?;

    let language = config.language.as_str();
    let mut diagnostics: Vec<String> = Vec::new();

    // Documents are visited in path order so that every "first wins" tie-break
    // below is a property of the index's content, not of its serialization.
    let mut documents: Vec<&scip::types::Document> = index.documents.iter().collect();
    documents.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let mut processed: BTreeSet<String> = BTreeSet::new();
    let mut definitions: BTreeMap<String, DefinitionSite> = BTreeMap::new();
    let mut infos: BTreeMap<String, &SymbolInformation> = BTreeMap::new();
    // A `local N` id is only unique inside its own document, so locals are keyed
    // by (document, symbol). Sharing the global map would let `local 0` in one
    // file silently shadow `local 0` in another and drop its parameters.
    let mut local_definitions: BTreeMap<LocalId, DefinitionSite> = BTreeMap::new();
    let mut local_infos: BTreeMap<LocalId, &SymbolInformation> = BTreeMap::new();

    for document in &documents {
        let path = normalize_relative_path(&document.relative_path);
        if path.is_empty() {
            return Err(Error::new(
                ErrorCode::ExtractionFailed,
                format!("extractor `{}` reported a document with no relative path", config.id),
            )
            .with_detail(ErrorDetail::Extractor(config.id.clone())));
        }
        processed.insert(path.clone());

        for occurrence in &document.occurrences {
            if occurrence.symbol_roles & (SymbolRole::Definition as i32) == 0 {
                continue;
            }
            let Some(site) = DefinitionSite::new(&path, &occurrence.range, occurrence.symbol_roles)
            else {
                continue;
            };
            if is_local_symbol(&occurrence.symbol) {
                local_definitions
                    .entry(LocalId::new(&path, &occurrence.symbol))
                    .or_insert(site);
                continue;
            }
            // A symbol defined more than once (a re-exported `impl` block, a
            // duplicated document) keeps its lowest site so the location and the
            // parameter ordering below stay stable across runs.
            definitions
                .entry(occurrence.symbol.clone())
                .and_modify(|existing| {
                    if site < *existing {
                        *existing = site.clone();
                    }
                })
                .or_insert(site);
        }

        for info in &document.symbols {
            if is_local_symbol(&info.symbol) {
                local_infos.entry(LocalId::new(&path, &info.symbol)).or_insert(info);
            } else {
                infos.entry(info.symbol.clone()).or_insert(info);
            }
        }
    }

    // External symbols describe dependencies. They inform kind resolution and
    // type-reference targets, but they are never candidates.
    let mut external: BTreeMap<String, &SymbolInformation> = BTreeMap::new();
    for info in &index.external_symbols {
        external.entry(info.symbol.clone()).or_insert(info);
    }

    let resolver = Resolver { infos: &infos, external: &external, defined: &definitions };

    // Pass 1: every non-local definition owned by this repository.
    let mut collector = Collector::new(config, language);
    for (symbol, site) in &definitions {
        let parsed = parse_symbol(symbol)?;
        if parsed.descriptors.is_empty() {
            // A bare package symbol declares nothing reviewable.
            continue;
        }
        let kinds = resolver.kind_chain(&parsed);
        let Some(key) = parsed.canonical_key(language, &kinds) else {
            return Err(Error::new(
                ErrorCode::ExtractionIncomplete,
                format!("SCIP symbol `{symbol}` yields no canonical key"),
            )
            .with_detail(ErrorDetail::Symbol(symbol.clone())));
        };
        let kind = *kinds.last().expect("descriptor chain is non-empty");
        let descriptor = parsed.descriptors.last().expect("descriptor chain is non-empty");
        if kind == SymbolKind::Other {
            diagnostics.push(format!(
                "SCIP symbol `{symbol}` has no resolvable declaration kind; \
                 recorded as `other` and left to the policy kind filter"
            ));
        }
        let info = infos.get(symbol.as_str()).copied();
        let mut node = build_node(
            language,
            key.clone(),
            descriptor.name.clone(),
            kind,
            descriptor.disambiguator.clone(),
            info,
            &parsed,
            &resolver,
            site,
        );
        if let Some(space) = ordinal_space_of_kind(kind) {
            node.position_within_parent =
                descriptor_parameter_position(&parsed, &kinds, &infos, space);
        }
        collector.push(symbol.clone(), node, site)?;
    }

    // Pass 2: parameters an indexer reports as locals rather than descriptors.
    let mut locals_by_owner: BTreeMap<&str, Vec<(&LocalId, &DefinitionSite)>> = BTreeMap::new();
    for (id, site) in &local_definitions {
        let Some(info) = local_infos.get(id).copied() else {
            continue;
        };
        if info.enclosing_symbol.is_empty() {
            continue;
        }
        locals_by_owner.entry(info.enclosing_symbol.as_str()).or_default().push((id, site));
    }

    for (owner, mut locals) in locals_by_owner {
        let Some(owner_key) = collector.key_of(owner) else {
            continue;
        };
        let owner_signature = infos
            .get(owner)
            .copied()
            .map(declaration_text)
            .unwrap_or_default();
        let owner_kind = collector.kind_of(owner).unwrap_or(SymbolKind::Other);
        let slots = ParameterSlots::parse(&owner_signature, owner_kind);

        // Definition order is the tie-break between a real parameter and a body
        // binding that shadows its name: the signature always precedes the body.
        locals.sort_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0)));

        let mut used: BTreeSet<&LocalId> = BTreeSet::new();
        for space in [OrdinalSpace::Value, OrdinalSpace::Generic] {
            for (position, names) in slots.names(space).iter().enumerate() {
                for wanted in names {
                    let found = locals.iter().find(|(id, _)| {
                        !used.contains(*id)
                            && local_infos.get(*id).copied().is_some_and(|info| {
                                ordinal_space_of(info) == Some(space)
                                    && info.display_name == *wanted
                            })
                    });
                    let Some((id, site)) = found.copied() else {
                        continue;
                    };
                    used.insert(id);
                    let info = local_infos.get(id).copied().expect("matched a known local");
                    let kind = resolver.local_kind(info);
                    let name = info.display_name.clone();
                    let key = owner_key.child(kind, &name, None);
                    let parsed = parse_symbol(&id.symbol)?;
                    let mut node = build_node(
                        language,
                        key,
                        name,
                        kind,
                        None,
                        Some(info),
                        &parsed,
                        &resolver,
                        site,
                    );
                    node.position_within_parent = Some(position as u32);
                    collector.push(id.qualified(), node, site)?;
                }
            }
        }

        for (id, _) in &locals {
            if used.contains(id) {
                continue;
            }
            let info = local_infos.get(*id).copied().expect("local was collected from infos");
            if !matches!(resolver.local_kind(info), SymbolKind::Local) {
                diagnostics.push(format!(
                    "`{}` (`{}`) enclosed by `{owner}` matches no declared parameter and is \
                     treated as a body-local binding",
                    id.qualified(),
                    info.display_name
                ));
            }
        }
    }

    let mut candidates = collector.finish()?;
    sort_candidates(&mut candidates);
    diagnostics.sort();
    diagnostics.dedup();

    Ok(ExtractorOutcome {
        extractor_id: config.id.clone(),
        resolved_version: resolved_version.to_string(),
        processed_files: processed,
        candidates,
        // No first-party SCIP indexer sets the `Generated` symbol role, so
        // claiming support would let a `require` policy pass on evidence that
        // does not exist. The role is still honoured where it appears.
        supports_generated_origin: false,
        diagnostics,
    })
}

/// The repository-relative documents a SCIP index reports processing.
pub fn processed_files(index_bytes: &[u8]) -> Result<BTreeSet<String>> {
    let index = Index::parse_from_bytes(index_bytes).map_err(|e| {
        Error::new(ErrorCode::ExtractionFailed, format!("malformed SCIP index: {e}"))
    })?;
    Ok(index
        .documents
        .iter()
        .map(|d| normalize_relative_path(&d.relative_path))
        .filter(|p| !p.is_empty())
        .collect())
}

/// Normalize an extractor-reported signature into a canonical declaration shape.
pub fn shape_from_signature(kind: SymbolKind, signature_text: &str) -> Shape {
    Signature::parse(kind, signature_text).shape(kind)
}

/// Extract the first non-empty prose paragraph from SCIP documentation chunks.
///
/// Code fences carrying the declaration signature are skipped: they are shape,
/// not description.
pub fn summary_from_documentation(chunks: &[String]) -> Option<String> {
    for chunk in chunks {
        if is_code_fence(chunk) {
            continue;
        }
        let paragraph: Vec<&str> = chunk
            .lines()
            .map(str::trim_end)
            .skip_while(|line| line.trim().is_empty())
            .take_while(|line| !line.trim().is_empty())
            .collect();
        if paragraph.is_empty() {
            continue;
        }
        let stripped: Vec<String> = paragraph.iter().map(|line| strip_markdown(line)).collect();
        let summary = crate::canonical::normalize_one_line(&stripped.join(" "));
        if !summary.is_empty() {
            return Some(summary);
        }
    }
    None
}

/// Candidates sorted into deterministic order for surface construction.
pub fn sort_candidates(candidates: &mut [SymbolCandidate]) {
    candidates.sort_by(|a, b| a.node.key.cmp(&b.node.key));
}

/// Map a SCIP `SymbolInformation.kind` onto a Symbol Gate declaration kind.
///
/// Returns `None` where SCIP's category is either unset or too coarse to decide
/// on its own, leaving the caller to fall back to the declaration text and then
/// to the descriptor suffix.
pub fn kind_from_scip_kind(kind: ScipKind) -> Option<SymbolKind> {
    use SymbolKind as S;
    Some(match kind {
        ScipKind::Namespace => S::Namespace,
        ScipKind::Module | ScipKind::PackageObject | ScipKind::File => S::Module,
        ScipKind::Package | ScipKind::Library => S::Package,
        ScipKind::Struct => S::Struct,
        ScipKind::Class | ScipKind::SingletonClass => S::Class,
        ScipKind::Enum => S::Enum,
        ScipKind::EnumMember => S::EnumVariant,
        ScipKind::Union => S::Union,
        ScipKind::Interface | ScipKind::Protocol => S::Interface,
        ScipKind::Trait | ScipKind::TypeClass | ScipKind::Concept | ScipKind::Contract => S::Trait,
        ScipKind::TypeAlias | ScipKind::AssociatedType => S::TypeAlias,
        ScipKind::Function => S::Function,
        ScipKind::Method
        | ScipKind::StaticMethod
        | ScipKind::AbstractMethod
        | ScipKind::TraitMethod
        | ScipKind::ProtocolMethod
        | ScipKind::MethodSpecification
        | ScipKind::PureVirtualMethod
        | ScipKind::TypeClassMethod
        | ScipKind::SingletonMethod
        | ScipKind::MethodAlias
        | ScipKind::Delegate => S::Method,
        ScipKind::Constructor => S::Constructor,
        ScipKind::Field | ScipKind::StaticField | ScipKind::Key => S::Field,
        ScipKind::Property
        | ScipKind::StaticProperty
        | ScipKind::Getter
        | ScipKind::Setter
        | ScipKind::Accessor
        | ScipKind::Subscript => S::Property,
        ScipKind::Constant => S::Constant,
        ScipKind::Variable
        | ScipKind::StaticVariable
        | ScipKind::StaticDataMember
        | ScipKind::Value => S::Static,
        ScipKind::Parameter
        | ScipKind::ParameterLabel
        | ScipKind::SelfParameter
        | ScipKind::ThisParameter
        | ScipKind::MethodReceiver => S::Parameter,
        ScipKind::TypeParameter => S::TypeParameter,
        ScipKind::Macro | ScipKind::Quasiquoter => S::Macro,
        // `Type` is SCIP's catch-all for "some named type" and cannot choose
        // between struct, class, and alias; defer rather than pick one.
        _ => return None,
    })
}

/// The declaration kind a descriptor suffix implies on its own.
///
/// Used only when neither the indexer's kind nor the declaration text decides.
/// `Type` and `Term` deliberately fall through to [`SymbolKind::Other`]: a `#`
/// suffix cannot distinguish a struct from a trait, and inventing one of them
/// would put a wrong kind into a signed surface.
pub fn kind_from_suffix(suffix: DescriptorSuffix, name: &str) -> SymbolKind {
    match suffix {
        DescriptorSuffix::Namespace => SymbolKind::Module,
        DescriptorSuffix::Method => SymbolKind::Method,
        DescriptorSuffix::TypeParameter => type_parameter_kind(name),
        DescriptorSuffix::Parameter => SymbolKind::Parameter,
        DescriptorSuffix::Macro => SymbolKind::Macro,
        DescriptorSuffix::Local => SymbolKind::Local,
        DescriptorSuffix::Type | DescriptorSuffix::Term | DescriptorSuffix::Meta => {
            SymbolKind::Other
        }
    }
}

// ---------------------------------------------------------------------------
// Symbol string parsing
// ---------------------------------------------------------------------------

fn malformed(symbol: &str, reason: &str) -> Error {
    Error::new(
        ErrorCode::ExtractionIncomplete,
        format!("malformed SCIP symbol `{symbol}`: {reason}"),
    )
    .with_detail(ErrorDetail::Symbol(symbol.to_string()))
}

/// Read one space-terminated field, where a doubled space is a literal space.
fn take_escaped_field(chars: &[char], at: &mut usize) -> Option<String> {
    let mut out = String::new();
    while *at < chars.len() {
        if chars[*at] == ' ' {
            if chars.get(*at + 1) == Some(&' ') {
                out.push(' ');
                *at += 2;
                continue;
            }
            *at += 1;
            return Some(out);
        }
        out.push(chars[*at]);
        *at += 1;
    }
    // A field must be terminated by its separator; running out of input means
    // the symbol was truncated.
    None
}

fn parse_descriptors(symbol: &str, chars: &[char], mut at: usize) -> Result<Vec<Descriptor>> {
    let mut out = Vec::new();
    while at < chars.len() {
        let descriptor = match chars[at] {
            '[' => {
                at += 1;
                let name = take_name(symbol, chars, &mut at)?;
                expect(symbol, chars, &mut at, ']')?;
                Descriptor { name, suffix: DescriptorSuffix::TypeParameter, disambiguator: None }
            }
            '(' => {
                at += 1;
                let name = take_name(symbol, chars, &mut at)?;
                expect(symbol, chars, &mut at, ')')?;
                Descriptor { name, suffix: DescriptorSuffix::Parameter, disambiguator: None }
            }
            _ => {
                let name = take_name(symbol, chars, &mut at)?;
                let Some(&terminator) = chars.get(at) else {
                    return Err(malformed(symbol, "descriptor has no suffix"));
                };
                at += 1;
                match terminator {
                    '/' => Descriptor {
                        name,
                        suffix: DescriptorSuffix::Namespace,
                        disambiguator: None,
                    },
                    '#' => {
                        Descriptor { name, suffix: DescriptorSuffix::Type, disambiguator: None }
                    }
                    '.' => {
                        Descriptor { name, suffix: DescriptorSuffix::Term, disambiguator: None }
                    }
                    ':' => {
                        Descriptor { name, suffix: DescriptorSuffix::Meta, disambiguator: None }
                    }
                    '!' => {
                        Descriptor { name, suffix: DescriptorSuffix::Macro, disambiguator: None }
                    }
                    '(' => {
                        let mut disambiguator = String::new();
                        while let Some(&c) = chars.get(at) {
                            if c == ')' {
                                break;
                            }
                            disambiguator.push(c);
                            at += 1;
                        }
                        expect(symbol, chars, &mut at, ')')?;
                        expect(symbol, chars, &mut at, '.')?;
                        Descriptor {
                            name,
                            suffix: DescriptorSuffix::Method,
                            disambiguator: (!disambiguator.is_empty()).then_some(disambiguator),
                        }
                    }
                    other => {
                        return Err(malformed(
                            symbol,
                            &format!("unknown descriptor suffix `{other}`"),
                        ))
                    }
                }
            }
        };
        out.push(descriptor);
    }
    Ok(out)
}

fn expect(symbol: &str, chars: &[char], at: &mut usize, want: char) -> Result<()> {
    if chars.get(*at) == Some(&want) {
        *at += 1;
        Ok(())
    } else {
        Err(malformed(symbol, &format!("expected `{want}`")))
    }
}

/// Read a descriptor name, honouring backtick quoting with ``` `` ``` escapes.
fn take_name(symbol: &str, chars: &[char], at: &mut usize) -> Result<String> {
    if chars.get(*at) == Some(&'`') {
        *at += 1;
        let mut out = String::new();
        loop {
            let Some(&c) = chars.get(*at) else {
                return Err(malformed(symbol, "unterminated backtick-quoted name"));
            };
            if c == '`' {
                if chars.get(*at + 1) == Some(&'`') {
                    out.push('`');
                    *at += 2;
                    continue;
                }
                *at += 1;
                return Ok(out);
            }
            out.push(c);
            *at += 1;
        }
    }
    let start = *at;
    while let Some(&c) = chars.get(*at) {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '$') {
            *at += 1;
        } else {
            break;
        }
    }
    if *at == start {
        return Err(malformed(symbol, "descriptor has an empty name"));
    }
    Ok(chars[start..*at].iter().collect())
}

// ---------------------------------------------------------------------------
// Kind resolution
// ---------------------------------------------------------------------------

fn type_parameter_kind(name: &str) -> SymbolKind {
    // rust-analyzer reports lifetimes as generic parameters; only the leading
    // tick separates `'a` from `T`.
    if name.starts_with('\'') {
        SymbolKind::LifetimeParameter
    } else {
        SymbolKind::TypeParameter
    }
}

/// Resolves the declaration kind of any symbol the index mentions.
struct Resolver<'a> {
    infos: &'a BTreeMap<String, &'a SymbolInformation>,
    external: &'a BTreeMap<String, &'a SymbolInformation>,
    /// Symbols this index reports a definition for.
    defined: &'a BTreeMap<String, DefinitionSite>,
}

impl<'a> Resolver<'a> {
    fn info(&self, symbol: &str) -> Option<&'a SymbolInformation> {
        self.infos.get(symbol).or_else(|| self.external.get(symbol)).copied()
    }

    /// The kind of each descriptor in a chain, outermost first.
    ///
    /// Ancestors are resolved by re-rendering their own symbol string, so a
    /// parent node and its child always agree on the parent's key segment.
    fn kind_chain(&self, parsed: &ParsedSymbol) -> Vec<SymbolKind> {
        let last = parsed.descriptors.len();
        let mut out = Vec::with_capacity(last);
        for end in 1..=last {
            let prefix = render_symbol(parsed, end);
            let descriptor = &parsed.descriptors[end - 1];
            out.push(self.resolve(prefix.as_deref(), descriptor, end == last));
        }
        out
    }

    /// The kind of one descriptor position.
    ///
    /// A prefix that this index reports no definition for never contributes a
    /// node, so its segment is derived from the symbol string alone. Consulting
    /// its `SymbolInformation` instead would make a child's key depend on
    /// whether the indexer happened to describe an enclosing `impl` block, and
    /// that varies between runs over near-identical source.
    fn resolve(&self, symbol: Option<&str>, descriptor: &Descriptor, innermost: bool) -> SymbolKind {
        let info = symbol
            .filter(|s| innermost || self.defined.contains_key(*s))
            .and_then(|s| self.info(s));
        if let Some(info) = info {
            if let Some(kind) = kind_from_scip_kind(info.kind.enum_value_or_default()) {
                return refine(kind, &descriptor.name);
            }
            if let Some(kind) = kind_from_declaration_text(&declaration_text(info), descriptor) {
                return refine(kind, &descriptor.name);
            }
        }
        kind_from_suffix(descriptor.suffix, &descriptor.name)
    }

    /// The kind of a `local` symbol, which has no descriptor of its own.
    fn local_kind(&self, info: &SymbolInformation) -> SymbolKind {
        if let Some(kind) = kind_from_scip_kind(info.kind.enum_value_or_default()) {
            return refine(kind, &info.display_name);
        }
        let descriptor = Descriptor {
            name: info.display_name.clone(),
            suffix: DescriptorSuffix::Local,
            disambiguator: None,
        };
        kind_from_declaration_text(&declaration_text(info), &descriptor)
            .map(|kind| refine(kind, &info.display_name))
            .unwrap_or(SymbolKind::Local)
    }
}

/// Apply name-dependent corrections a category alone cannot make.
fn refine(kind: SymbolKind, name: &str) -> SymbolKind {
    match kind {
        SymbolKind::TypeParameter => type_parameter_kind(name),
        other => other,
    }
}

/// Re-render the first `descriptor_count` descriptors as a SCIP symbol string.
fn render_symbol(parsed: &ParsedSymbol, descriptor_count: usize) -> Option<String> {
    if parsed.is_local {
        return None;
    }
    let mut out = String::new();
    for field in [&parsed.scheme, &parsed.manager, &parsed.package_name, &parsed.package_version] {
        out.push_str(&field.replace(' ', "  "));
        out.push(' ');
    }
    for descriptor in &parsed.descriptors[..descriptor_count] {
        let name = escape_name(&descriptor.name);
        match descriptor.suffix {
            DescriptorSuffix::Namespace => {
                out.push_str(&name);
                out.push('/');
            }
            DescriptorSuffix::Type => {
                out.push_str(&name);
                out.push('#');
            }
            DescriptorSuffix::Term => {
                out.push_str(&name);
                out.push('.');
            }
            DescriptorSuffix::Meta => {
                out.push_str(&name);
                out.push(':');
            }
            DescriptorSuffix::Macro => {
                out.push_str(&name);
                out.push('!');
            }
            DescriptorSuffix::Method => {
                out.push_str(&name);
                out.push('(');
                out.push_str(descriptor.disambiguator.as_deref().unwrap_or(""));
                out.push_str(").");
            }
            DescriptorSuffix::TypeParameter => {
                out.push('[');
                out.push_str(&name);
                out.push(']');
            }
            DescriptorSuffix::Parameter => {
                out.push('(');
                out.push_str(&name);
                out.push(')');
            }
            DescriptorSuffix::Local => return None,
        }
    }
    Some(out)
}

fn escape_name(name: &str) -> String {
    let simple = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '$'));
    if simple {
        name.to_string()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

/// Infer a declaration kind from the indexer's declaration text.
///
/// This is the only kind signal scip-typescript offers, because it reports every
/// symbol as `UnspecifiedKind` and encodes the category in the hover text it
/// puts in `documentation[0]` instead.
fn kind_from_declaration_text(text: &str, descriptor: &Descriptor) -> Option<SymbolKind> {
    use SymbolKind as S;
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // TypeScript hover text leads with a parenthesized category.
    if let Some(rest) = text.strip_prefix('(') {
        if let Some((tag, _)) = rest.split_once(')') {
            let kind = match tag {
                "property" => Some(S::Property),
                "method" => Some(S::Method),
                "parameter" => Some(S::Parameter),
                "enum member" => Some(S::EnumVariant),
                "getter" | "setter" => Some(S::Property),
                "constructor" => Some(S::Constructor),
                "alias" => Some(S::TypeAlias),
                "type parameter" => Some(S::TypeParameter),
                "local var" | "local function" | "local class" => Some(S::Local),
                _ => None,
            };
            if kind.is_some() {
                return kind;
            }
        }
    }

    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.peek().copied() {
        if is_visibility_word(word) || is_modifier_word(word) || word == "declare" {
            words.next();
        } else {
            break;
        }
    }
    // `constructor(id: string): Base` glues the keyword to its parameter list.
    let raw_head = words.next()?;
    let head = raw_head.split(['(', '<', ':', '!']).next().filter(|h| !h.is_empty());
    let head = match head {
        Some(head) if head != raw_head => head,
        _ => raw_head,
    };
    let follows_identifier = words.peek().is_some();
    Some(match head {
        "struct" => S::Struct,
        "class" => S::Class,
        "enum" => S::Enum,
        "union" => S::Union,
        "trait" => S::Trait,
        "interface" => S::Interface,
        "type" => S::TypeAlias,
        "impl" => S::Other,
        "namespace" => S::Namespace,
        "mod" | "module" | "package" => S::Module,
        "crate" => S::Module,
        "macro" | "macro_rules" | "macro_rules!" => S::Macro,
        "get" | "set" => S::Property,
        "constructor" => S::Constructor,
        "let" | "var" => S::Static,
        "const" if follows_identifier => S::Constant,
        "static" => S::Static,
        "fn" | "function" => match descriptor.suffix {
            DescriptorSuffix::Method => S::Function,
            _ => S::Function,
        },
        _ => return None,
    })
}

/// The declaration text an indexer supplied for a symbol.
///
/// `signature_documentation` is preferred; scip-typescript omits it and puts the
/// declaration in a fenced code block at the head of `documentation` instead.
fn declaration_text(info: &SymbolInformation) -> String {
    if let Some(signature) = info.signature_documentation.as_ref() {
        if !signature.text.trim().is_empty() {
            return signature.text.clone();
        }
    }
    info.documentation
        .first()
        .filter(|chunk| is_code_fence(chunk))
        .map(|chunk| fence_body(chunk))
        .unwrap_or_default()
}

fn is_code_fence(chunk: &str) -> bool {
    let trimmed = chunk.trim();
    trimmed.starts_with("```") && trimmed.ends_with("```") && trimmed.len() > 6
}

fn fence_body(chunk: &str) -> String {
    let trimmed = chunk.trim();
    let without_open = trimmed.strip_prefix("```").unwrap_or(trimmed);
    let body = without_open.strip_suffix("```").unwrap_or(without_open);
    // Drop the info string on the opening fence line.
    match body.split_once('\n') {
        Some((_info, rest)) => rest.trim().to_string(),
        None => body.trim().to_string(),
    }
}

fn strip_markdown(line: &str) -> String {
    let mut out = line.trim();
    loop {
        let next = out
            .strip_prefix('>')
            .or_else(|| out.strip_prefix("- "))
            .or_else(|| out.strip_prefix("* "))
            .or_else(|| out.strip_prefix("+ "))
            .or_else(|| out.trim_start_matches('#').strip_prefix(' '))
            .unwrap_or(out);
        let next = next.trim_start();
        if next == out {
            return out.to_string();
        }
        out = next;
    }
}

// ---------------------------------------------------------------------------
// Node construction
// ---------------------------------------------------------------------------

/// A `local N` symbol together with the document that scopes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LocalId {
    path: String,
    symbol: String,
}

impl LocalId {
    fn new(path: &str, symbol: &str) -> Self {
        Self { path: path.to_string(), symbol: symbol.to_string() }
    }

    /// A display form unique across the index, for diagnostics and collisions.
    fn qualified(&self) -> String {
        format!("{} [{}]", self.symbol, self.path)
    }
}

fn is_local_symbol(symbol: &str) -> bool {
    symbol == "local" || symbol.starts_with("local ")
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DefinitionSite {
    path: String,
    line: u32,
    column: u32,
    generated: bool,
}

impl DefinitionSite {
    fn new(path: &str, range: &[i32], roles: i32) -> Option<Self> {
        if range.len() < 3 {
            return None;
        }
        Some(Self {
            path: path.to_string(),
            line: range[0].max(0) as u32,
            column: range[1].max(0) as u32,
            generated: roles & (SymbolRole::Generated as i32) != 0,
        })
    }

    fn location(&self) -> SourceLocation {
        SourceLocation {
            path: self.path.clone(),
            start_line: self.line,
            start_column: self.column,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_node(
    language: &str,
    key: SymbolKey,
    name: String,
    kind: SymbolKind,
    disambiguator: Option<String>,
    info: Option<&SymbolInformation>,
    parsed: &ParsedSymbol,
    resolver: &Resolver<'_>,
    site: &DefinitionSite,
) -> CanonicalNode {
    let text = info.map(declaration_text).unwrap_or_default();
    let signature = Signature::parse(kind, &text);
    let documentation = info.map(|i| i.documentation.as_slice()).unwrap_or(&[]);

    let position = positional_member_index(kind, &name);

    CanonicalNode {
        language: language.to_string(),
        key,
        parent_key: None,
        name,
        kind,
        disambiguator,
        position_within_parent: position,
        visibility: signature.visibility(info.and_then(signature_language)),
        summary: summary_from_documentation(documentation),
        shape: signature.shape(kind),
        resolved_type_references: type_references(info, parsed, resolver, &signature, language),
        labels: Vec::new(),
        origin: if site.generated {
            Origin::Generated { generator: None }
        } else {
            Origin::SourceAuthored
        },
    }
    .normalized()
}

fn signature_language(info: &SymbolInformation) -> Option<&str> {
    info.signature_documentation
        .as_ref()
        .map(|s| s.language.as_str())
        .filter(|l| !l.is_empty())
}

/// The ordinal of a tuple field or positional variant, whose name is its index.
///
/// Every other kind is left without a position so that reordering unordered
/// members — struct fields, methods, enum variants — produces no review work.
fn positional_member_index(kind: SymbolKind, name: &str) -> Option<u32> {
    if matches!(kind, SymbolKind::Field | SymbolKind::Property | SymbolKind::EnumVariant) {
        return name.parse::<u32>().ok();
    }
    None
}

/// The declared slot of a parameter an indexer reports as its own descriptor.
///
/// The enclosing declaration's parsed parameter list is the authority, so the
/// ordinal follows the source declaration rather than the indexer's emission
/// order.
fn descriptor_parameter_position(
    parsed: &ParsedSymbol,
    kinds: &[SymbolKind],
    infos: &BTreeMap<String, &SymbolInformation>,
    space: OrdinalSpace,
) -> Option<u32> {
    let owner_index = parsed.descriptors.len().checked_sub(2)?;
    let owner_symbol = render_symbol(parsed, owner_index + 1)?;
    let owner_info = infos.get(&owner_symbol).copied()?;
    let slots = ParameterSlots::parse(&declaration_text(owner_info), kinds[owner_index]);
    let wanted = &parsed.descriptors[owner_index + 1].name;
    slots
        .names(space)
        .iter()
        .position(|names| names.iter().any(|n| n == wanted))
        .map(|position| position as u32)
}

/// Which ordinal space a parameter occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrdinalSpace {
    /// Value parameters, including a `self` or `this` receiver.
    Value,
    /// Generic type and lifetime parameters.
    Generic,
}

fn ordinal_space_of(info: &SymbolInformation) -> Option<OrdinalSpace> {
    match info.kind.enum_value_or_default() {
        ScipKind::Parameter
        | ScipKind::ParameterLabel
        | ScipKind::SelfParameter
        | ScipKind::ThisParameter
        | ScipKind::MethodReceiver => Some(OrdinalSpace::Value),
        ScipKind::TypeParameter => Some(OrdinalSpace::Generic),
        _ => None,
    }
}

fn ordinal_space_of_kind(kind: SymbolKind) -> Option<OrdinalSpace> {
    match kind {
        SymbolKind::Parameter => Some(OrdinalSpace::Value),
        SymbolKind::TypeParameter | SymbolKind::LifetimeParameter => Some(OrdinalSpace::Generic),
        _ => None,
    }
}

/// Accumulates candidates and rejects any key two distinct symbols would share.
struct Collector<'a> {
    config: &'a ExtractorConfig,
    language: &'a str,
    by_key: BTreeMap<SymbolKey, (String, SymbolCandidate)>,
    key_by_symbol: BTreeMap<String, SymbolKey>,
    kind_by_symbol: BTreeMap<String, SymbolKind>,
}

impl<'a> Collector<'a> {
    fn new(config: &'a ExtractorConfig, language: &'a str) -> Self {
        Self {
            config,
            language,
            by_key: BTreeMap::new(),
            key_by_symbol: BTreeMap::new(),
            kind_by_symbol: BTreeMap::new(),
        }
    }

    fn key_of(&self, symbol: &str) -> Option<SymbolKey> {
        self.key_by_symbol.get(symbol).cloned()
    }

    fn kind_of(&self, symbol: &str) -> Option<SymbolKind> {
        self.kind_by_symbol.get(symbol).copied()
    }

    fn push(&mut self, symbol: String, node: CanonicalNode, site: &DefinitionSite) -> Result<()> {
        let key = node.key.clone();
        let candidate = SymbolCandidate { node, location: Some(site.location()) };
        match self.by_key.get(&key) {
            Some((existing_symbol, _)) if existing_symbol != &symbol => {
                // Two declarations sharing a key would silently merge into one
                // reviewable item, hiding whichever lost the tie.
                return Err(Error::new(
                    ErrorCode::ExtractionIncomplete,
                    format!(
                        "extractor `{}` produced two distinct SCIP symbols for canonical key \
                         `{key}`: `{existing_symbol}` and `{symbol}`",
                        self.config.id
                    ),
                )
                .with_detail(ErrorDetail::Symbol(key.to_string()))
                .with_detail(ErrorDetail::Symbol(existing_symbol.clone()))
                .with_detail(ErrorDetail::Symbol(symbol)));
            }
            // The same symbol reported by two documents is a duplicate, not a
            // collision; the lower definition site already won upstream.
            Some(_) => return Ok(()),
            None => {}
        }
        self.kind_by_symbol.insert(symbol.clone(), candidate.node.kind);
        self.key_by_symbol.insert(symbol.clone(), key.clone());
        self.by_key.insert(key, (symbol, candidate));
        Ok(())
    }

    /// Attach parent keys, but only to parents that exist as real symbols.
    fn finish(self) -> Result<Vec<SymbolCandidate>> {
        let _ = self.language;
        let present: BTreeSet<SymbolKey> = self.by_key.keys().cloned().collect();
        Ok(self
            .by_key
            .into_values()
            .map(|(_, mut candidate)| {
                candidate.node.parent_key = candidate
                    .node
                    .key
                    .parent()
                    .filter(|parent| present.contains(parent));
                candidate
            })
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Type references
// ---------------------------------------------------------------------------

fn type_references(
    info: Option<&SymbolInformation>,
    parsed: &ParsedSymbol,
    resolver: &Resolver<'_>,
    signature: &Signature,
    language: &str,
) -> Vec<TypeReference> {
    let Some(info) = info else {
        return Vec::new();
    };
    let mut out = Vec::new();

    if let Some(doc) = info.signature_documentation.as_ref() {
        let lines: Vec<&str> = doc.text.split('\n').collect();
        for occurrence in &doc.occurrences {
            if occurrence.symbol_roles & (SymbolRole::Definition as i32) != 0 {
                continue;
            }
            let Some(span) = occurrence_span(&lines, &occurrence.range) else {
                continue;
            };
            let text: String = doc.text[span.clone()].to_string();
            if text.trim().is_empty() {
                continue;
            }
            out.push(TypeReference {
                role: signature.role_at(span.start),
                text,
                target: reference_target(&occurrence.symbol, parsed, resolver, language),
            });
        }
    }

    // The only contract signal scip-typescript emits: the hover text it uses as
    // a declaration drops `extends` and `implements` clauses entirely.
    for relationship in &info.relationships {
        if !relationship.is_implementation {
            continue;
        }
        let text = display_text_for(&relationship.symbol);
        out.push(TypeReference {
            role: TypeRefRole::Implements,
            text,
            target: reference_target(&relationship.symbol, parsed, resolver, language),
        });
    }

    out
}

/// Resolve one type occurrence to a key, a foreign moniker, or nothing.
///
/// Only the owning symbol's own package resolves to a key: a symbol from another
/// package has no node in this surface, and a version-bearing moniker is the
/// honest identity for it.
fn reference_target(
    symbol: &str,
    owner: &ParsedSymbol,
    resolver: &Resolver<'_>,
    language: &str,
) -> TypeRefTarget {
    let Ok(parsed) = parse_symbol(symbol) else {
        return TypeRefTarget::Unresolved;
    };
    if parsed.is_local || parsed.descriptors.is_empty() {
        return TypeRefTarget::Unresolved;
    }
    if !parsed.same_package_as(owner) {
        return TypeRefTarget::External { moniker: symbol.to_string() };
    }
    let kinds = resolver.kind_chain(&parsed);
    match parsed.canonical_key(language, &kinds) {
        Some(symbol_key) => TypeRefTarget::Resolved { symbol_key },
        None => TypeRefTarget::Unresolved,
    }
}

fn display_text_for(symbol: &str) -> String {
    parse_symbol(symbol)
        .ok()
        .and_then(|parsed| parsed.descriptors.last().map(|d| d.name.clone()))
        .unwrap_or_else(|| symbol.to_string())
}

/// Byte range of an occurrence inside a multi-line signature text.
fn occurrence_span(lines: &[&str], range: &[i32]) -> Option<Range<usize>> {
    if range.len() < 3 {
        return None;
    }
    let (start_line, start_char, end_line, end_char) = if range.len() >= 4 {
        (range[0], range[1], range[2], range[3])
    } else {
        (range[0], range[1], range[0], range[2])
    };
    let start = byte_offset(lines, start_line, start_char)?;
    let end = byte_offset(lines, end_line, end_char)?;
    (start < end).then_some(start..end)
}

fn byte_offset(lines: &[&str], line: i32, character: i32) -> Option<usize> {
    if line < 0 || character < 0 {
        return None;
    }
    let line = line as usize;
    let character = character as usize;
    if line >= lines.len() {
        return None;
    }
    // Each preceding line contributes its bytes plus the newline that split it.
    let mut offset: usize = lines[..line].iter().map(|l| l.len() + 1).sum();
    let mut remaining = character;
    for c in lines[line].chars() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.checked_sub(c.len_utf16())?;
        offset += c.len_utf8();
    }
    Some(offset)
}

// ---------------------------------------------------------------------------
// Signature parsing
// ---------------------------------------------------------------------------

/// A declaration signature decomposed into the spans Symbol Gate canonicalizes.
///
/// Everything is byte ranges into [`Signature::text`], which is the indexer's
/// declaration text with any implementation body already removed.
#[derive(Debug, Clone, Default)]
struct Signature {
    text: String,
    /// Leading declaration keywords, in source order.
    leading: Vec<String>,
    /// Visibility keyword found among the leading tokens.
    visibility_word: Option<String>,
    /// Interior of the parameter list.
    params: Option<Range<usize>>,
    /// Interior of the generic parameter list.
    generics: Option<Range<usize>>,
    /// Declared return type.
    ret: Option<Range<usize>>,
    /// Declared type, after a top-level `:`.
    colon_type: Option<Range<usize>>,
    /// Declared value, after a top-level `=`.
    eq_value: Option<Range<usize>>,
    /// Enum variant payload, including its brackets.
    payload: Option<Range<usize>>,
    /// `where` clause body.
    where_clause: Option<Range<usize>>,
    /// `extends` / `implements` clause bodies.
    contract_clauses: Vec<Range<usize>>,
}

impl Signature {
    fn parse(kind: SymbolKind, raw: &str) -> Self {
        let text = prepare(kind, raw);
        let mut out = Signature { text, ..Default::default() };
        out.scan(kind);
        out
    }

    fn slice(&self, range: &Option<Range<usize>>) -> Option<String> {
        let text = self.text.get(range.clone()?)?.trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    fn scan(&mut self, kind: SymbolKind) {
        let text = self.text.clone();
        let bytes: Vec<(usize, char)> = text.char_indices().collect();

        // Leading keywords: everything before the first token that is neither a
        // modifier nor a visibility marker.
        let mut words = text.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if is_visibility_word(word) {
                if self.visibility_word.is_none() {
                    self.visibility_word = Some(word.to_string());
                }
                continue;
            }
            // `extern crate x` declares a crate; the `extern` is part of the
            // item keyword, not a modifier on it.
            if word == "extern" && words.peek() == Some(&"crate") {
                break;
            }
            if is_modifier_word(word) {
                self.leading.push(normalize_modifier(word));
                continue;
            }
            break;
        }

        let mut depth = Depth::default();
        let mut params_open: Option<usize> = None;
        let mut generics_open: Option<usize> = None;
        let mut first_colon: Option<usize> = None;
        let mut last_colon: Option<usize> = None;
        let mut eq: Option<usize> = None;
        let mut arrow: Option<usize> = None;
        // Each clause records (keyword start, clause body start): the keyword
        // start bounds whatever precedes it, the body start begins the clause.
        let mut where_at: Option<(usize, usize)> = None;
        let mut clause_starts: Vec<(usize, usize)> = Vec::new();
        let mut payload_open: Option<usize> = None;

        let mut i = 0usize;
        while i < bytes.len() {
            let (offset, c) = bytes[i];
            if c == '"' {
                i = skip_string(&bytes, i);
                continue;
            }
            // `->` and `=>` are operators, never an angle-bracket close.
            if (c == '-' || c == '=') && bytes.get(i + 1).map(|(_, n)| *n) == Some('>') {
                if c == '-' && depth.is_top() && arrow.is_none() {
                    arrow = Some(offset + 2);
                }
                i += 2;
                continue;
            }
            match c {
                // Only the first top-level group of each sort is the
                // declaration's own: a later one belongs to the return type,
                // as in `-> (u32, u32)` or `-> Result<T, E>`.
                '(' => {
                    if depth.is_top() {
                        if matches!(kind, SymbolKind::EnumVariant) {
                            if payload_open.is_none() && self.payload.is_none() {
                                payload_open = Some(offset);
                            }
                        } else if params_open.is_none() && self.params.is_none() {
                            params_open = Some(offset + 1);
                        }
                    }
                    depth.round += 1;
                }
                ')' => {
                    depth.round = depth.round.saturating_sub(1);
                    if depth.is_top() {
                        if let Some(start) = payload_open.take() {
                            self.payload = Some(start..offset + 1);
                        } else if let Some(start) = params_open.take() {
                            self.params = Some(start..offset);
                        }
                    }
                }
                '[' => {
                    depth.square += 1;
                }
                ']' => depth.square = depth.square.saturating_sub(1),
                '{' => {
                    if depth.is_top()
                        && matches!(kind, SymbolKind::EnumVariant)
                        && payload_open.is_none()
                        && self.payload.is_none()
                    {
                        payload_open = Some(offset);
                    }
                    depth.curly += 1;
                }
                '}' => {
                    depth.curly = depth.curly.saturating_sub(1);
                    if depth.is_top() {
                        if let Some(start) = payload_open.take() {
                            self.payload = Some(start..offset + 1);
                        }
                    }
                }
                '<' if opens_generics(&bytes, i) => {
                    let own_generics = generics_open.is_none()
                        && self.generics.is_none()
                        && self.params.is_none()
                        && params_open.is_none()
                        && eq.is_none();
                    if depth.is_top() && own_generics {
                        generics_open = Some(offset + 1);
                    }
                    depth.angle += 1;
                }
                '>' if depth.angle > 0 => {
                    depth.angle -= 1;
                    if depth.is_top() {
                        if let Some(start) = generics_open.take() {
                            self.generics = Some(start..offset);
                        }
                    }
                }
                ':' if depth.is_top() => {
                    // `::` is a path separator, not a type ascription.
                    if bytes.get(i + 1).map(|(_, n)| *n) == Some(':') {
                        i += 2;
                        continue;
                    }
                    if i > 0 && bytes[i - 1].1 == ':' {
                        i += 1;
                        continue;
                    }
                    first_colon.get_or_insert(offset + 1);
                    last_colon = Some(offset + 1);
                }
                '=' if depth.is_top()
                    && eq.is_none()
                    && bytes.get(i + 1).map(|(_, n)| *n) != Some('=') =>
                {
                    eq = Some(offset + 1);
                }
                _ => {}
            }
            i += 1;
        }

        // Keyword clauses are located on word boundaries in the top-level text.
        for (word, offset) in top_level_words(&text) {
            match word {
                "where" => {
                    where_at.get_or_insert((offset, offset + word.len()));
                }
                "extends" | "implements" => {
                    clause_starts.push((offset, offset + word.len()));
                }
                _ => {}
            }
        }

        let end = text.len();
        let clause_start = clause_starts.first().map(|(w, _)| *w).unwrap_or(end);
        let boundary = where_at.map(|(w, _)| w).unwrap_or(end).min(clause_start);

        if let Some(start) = arrow {
            self.ret = Some(start..boundary.max(start));
        } else if matches!(
            kind,
            SymbolKind::Function | SymbolKind::Method | SymbolKind::Constructor
        ) {
            // TypeScript writes the return type after the final top-level colon.
            if let Some(start) = last_colon.filter(|c| {
                self.params.as_ref().is_some_and(|p| *c > p.end) && *c <= boundary
            }) {
                self.ret = Some(start..boundary);
            }
        }

        if let Some(start) = first_colon {
            let stop = eq.map(|e| e.saturating_sub(1)).unwrap_or(boundary).min(boundary);
            if stop > start {
                self.colon_type = Some(start..stop);
            }
        }
        if let Some(start) = eq {
            self.eq_value = Some(start..end);
        }
        if let Some((_, body)) = where_at {
            self.where_clause = Some(body..clause_start.max(body));
        }
        for (index, (_, body)) in clause_starts.iter().enumerate() {
            let stop = clause_starts.get(index + 1).map(|(w, _)| *w).unwrap_or(end);
            self.contract_clauses.push(*body..stop.max(*body));
        }
    }

    fn visibility(&self, language: Option<&str>) -> Visibility {
        if let Some(word) = self.visibility_word.as_deref() {
            return match word {
                "pub" | "public" | "export" => Visibility::Public,
                "pub(crate)" => Visibility::Package,
                "private" => Visibility::Private,
                "protected" => Visibility::Protected,
                // `pub(super)`, `pub(in path)`, and friends.
                _ => Visibility::Module,
            };
        }
        // In Rust the absence of a visibility keyword is itself a declaration:
        // items are private by default. No other language observed here says
        // anything about visibility in its declaration text, so nothing is
        // inferred for them.
        if language == Some("rust") && self.starts_with_rust_item_keyword() {
            return Visibility::Private;
        }
        Visibility::Unspecified
    }

    fn starts_with_rust_item_keyword(&self) -> bool {
        let mut words = self.text.split_whitespace().skip_while(|w| is_modifier_word(w));
        matches!(
            words.next(),
            Some(
                "fn" | "struct"
                    | "enum"
                    | "trait"
                    | "type"
                    | "const"
                    | "static"
                    | "mod"
                    | "union"
                    | "impl"
            )
        )
    }

    /// Which part of the declaration a byte offset falls in.
    fn role_at(&self, offset: usize) -> TypeRefRole {
        if self.ret.as_ref().is_some_and(|r| r.contains(&offset)) {
            return TypeRefRole::ReturnType;
        }
        if self.payload.as_ref().is_some_and(|r| r.contains(&offset)) {
            return TypeRefRole::Payload;
        }
        if self.where_clause.as_ref().is_some_and(|r| r.contains(&offset))
            || self.generics.as_ref().is_some_and(|r| r.contains(&offset))
        {
            return TypeRefRole::Bound;
        }
        if self.contract_clauses.iter().any(|r| r.contains(&offset)) {
            return TypeRefRole::Extends;
        }
        TypeRefRole::DeclaredType
    }

    fn shape(&self, kind: SymbolKind) -> Shape {
        let form = form_of(kind);
        let mut shape = Shape { form, modifiers: self.leading.clone(), ..Shape::default() };

        match form {
            ShapeForm::Callable => {
                shape.return_type = self.slice(&self.ret);
                shape.arity = Some(self.arity());
                shape.bounds = self.bounds(kind);
            }
            ShapeForm::DataMember => {
                shape.declared_type = self.slice(&self.colon_type);
                shape.default_value = self.slice(&self.eq_value);
            }
            ShapeForm::Variant => {
                shape.payload = self.slice(&self.payload);
                shape.default_value = self.slice(&self.eq_value);
            }
            ShapeForm::ParameterDecl => {
                // `const N: usize` declares a value parameter in generic
                // position: the annotation is its type, not a trait bound.
                let is_generic = ordinal_space_of_kind(kind) == Some(OrdinalSpace::Generic)
                    && !self.leading.iter().any(|m| m == "const");
                if is_generic {
                    shape.bounds = self.bounds(kind);
                } else {
                    shape.declared_type = self.slice(&self.colon_type);
                }
                shape.default_value = self.slice(&self.eq_value);
            }
            ShapeForm::TypeDecl | ShapeForm::ContractDecl => {
                if kind == SymbolKind::TypeAlias {
                    shape.declared_type =
                        self.slice(&self.eq_value).or_else(|| self.slice(&self.colon_type));
                }
                shape.bounds = self.bounds(kind);
            }
            ShapeForm::Container | ShapeForm::MacroDecl | ShapeForm::Unclassified => {}
        }

        // Neither a declared type nor a bound may restate the declaration's own
        // name: scip-typescript renders a bare type parameter as `T: T`, which
        // would otherwise become a self-referential bound.
        let own_name = self.declared_name().unwrap_or_default();
        if !own_name.is_empty() {
            if shape.declared_type.as_deref() == Some(own_name.as_str()) {
                shape.declared_type = None;
            }
            shape.bounds.retain(|bound| bound != &own_name);
        }
        shape.normalized()
    }

    /// The identifier this signature declares, when it is unambiguous.
    fn declared_name(&self) -> Option<String> {
        self.text
            .split_whitespace()
            .find(|word| !is_visibility_word(word) && !is_modifier_word(word) && !is_keyword(word))
            .map(|word| {
                word.trim_end_matches([':', ';', ',', '(', '<', '=']).to_string()
            })
    }

    fn arity(&self) -> u32 {
        let Some(text) = self.slice(&self.params) else {
            return 0;
        };
        let entries = split_top_level(&text, ',');
        entries
            .iter()
            .enumerate()
            .filter(|(index, entry)| !(*index == 0 && is_receiver(entry)))
            .count() as u32
    }

    fn bounds(&self, kind: SymbolKind) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(text) = self.slice(&self.where_clause) {
            out.extend(
                split_top_level(&text, ',')
                    .into_iter()
                    .filter(|entry| !entry.trim().is_empty()),
            );
        }
        for clause in &self.contract_clauses {
            if let Some(text) = self.slice(&Some(clause.clone())) {
                out.extend(
                    split_top_level(&text, ',')
                        .into_iter()
                        .filter(|entry| !entry.trim().is_empty()),
                );
            }
        }
        // A type parameter's own `T: Bound + Bound` list belongs to it, so the
        // subject is stripped; a type's supertrait list keeps its entries whole.
        if let Some(text) = self.slice(&self.colon_type) {
            let is_bound_position = matches!(
                kind,
                SymbolKind::TypeParameter
                    | SymbolKind::LifetimeParameter
                    | SymbolKind::Trait
                    | SymbolKind::Interface
                    | SymbolKind::Struct
                    | SymbolKind::Class
                    | SymbolKind::Enum
                    | SymbolKind::Union
            );
            if is_bound_position {
                out.extend(
                    split_top_level(&text, '+')
                        .into_iter()
                        .filter(|entry| !entry.trim().is_empty()),
                );
            }
        }
        out
    }
}

#[derive(Default)]
struct Depth {
    round: usize,
    square: usize,
    curly: usize,
    angle: usize,
}

impl Depth {
    fn is_top(&self) -> bool {
        self.round == 0 && self.square == 0 && self.curly == 0 && self.angle == 0
    }
}

/// Strip an implementation body and any hover-category prefix.
fn prepare(kind: SymbolKind, raw: &str) -> String {
    let text = crate::canonical::normalize_text(raw);
    let text = strip_hover_prefix(&text);
    let form = form_of(kind);
    // A container's, type's, or callable's braces open a body whose contents are
    // separate nodes. Copying them in would make the parent's canonical content
    // depend on its children.
    let truncatable = matches!(
        form,
        ShapeForm::Container | ShapeForm::TypeDecl | ShapeForm::ContractDecl | ShapeForm::Callable
    );
    if !truncatable {
        return text.trim().to_string();
    }
    let mut depth = Depth::default();
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    let mut saw_eq = false;
    while i < bytes.len() {
        let (offset, c) = bytes[i];
        if c == '"' {
            i = skip_string(&bytes, i);
            continue;
        }
        if (c == '-' || c == '=') && bytes.get(i + 1).map(|(_, n)| *n) == Some('>') {
            i += 2;
            continue;
        }
        match c {
            '(' => depth.round += 1,
            ')' => depth.round = depth.round.saturating_sub(1),
            '[' => depth.square += 1,
            ']' => depth.square = depth.square.saturating_sub(1),
            '<' if opens_generics(&bytes, i) => depth.angle += 1,
            '>' if depth.angle > 0 => depth.angle -= 1,
            '=' if depth.is_top() => saw_eq = true,
            // A brace after a top-level `=` is an alias's declared type, not a body.
            '{' if depth.is_top() && !saw_eq => {
                return text[..offset].trim().to_string();
            }
            '{' => depth.curly += 1,
            '}' => depth.curly = depth.curly.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    text.trim().to_string()
}

/// Remove TypeScript's `(property) `-style hover category prefix.
fn strip_hover_prefix(text: &str) -> String {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix('(') else {
        return text.trim().to_string();
    };
    let Some((tag, after)) = rest.split_once(") ") else {
        return text.trim().to_string();
    };
    const TAGS: &[&str] = &[
        "property",
        "method",
        "parameter",
        "enum member",
        "getter",
        "setter",
        "constructor",
        "alias",
        "type parameter",
        "local var",
        "local function",
        "local class",
        "index",
        "call signature",
        "construct signature",
    ];
    if TAGS.contains(&tag) {
        after.trim().to_string()
    } else {
        text.trim().to_string()
    }
}

fn skip_string(bytes: &[(usize, char)], mut i: usize) -> usize {
    i += 1;
    while i < bytes.len() {
        match bytes[i].1 {
            '\\' => i += 2,
            '"' => return i + 1,
            _ => i += 1,
        }
    }
    i
}

/// Whether a `<` at this position opens a generic list rather than comparing.
fn opens_generics(bytes: &[(usize, char)], i: usize) -> bool {
    let Some(prev) = bytes[..i].iter().rev().find(|(_, c)| !c.is_whitespace()) else {
        return false;
    };
    prev.1.is_alphanumeric() || matches!(prev.1, '_' | '>' | ')' | ']' | '!')
}

/// Words appearing at the top nesting level, with their byte offsets.
fn top_level_words(text: &str) -> Vec<(&str, usize)> {
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    let mut depth = Depth::default();
    let mut out = Vec::new();
    let mut word_start: Option<usize> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let (offset, c) = bytes[i];
        let boundary = !(c.is_alphanumeric() || c == '_');
        if boundary {
            if let Some(start) = word_start.take() {
                out.push((&text[start..offset], start));
            }
        } else if word_start.is_none() && depth.is_top() {
            word_start = Some(offset);
        }
        match c {
            '"' => {
                word_start = None;
                i = skip_string(&bytes, i);
                continue;
            }
            '(' => depth.round += 1,
            ')' => depth.round = depth.round.saturating_sub(1),
            '[' => depth.square += 1,
            ']' => depth.square = depth.square.saturating_sub(1),
            '{' => depth.curly += 1,
            '}' => depth.curly = depth.curly.saturating_sub(1),
            '<' if opens_generics(&bytes, i) => depth.angle += 1,
            '>' if depth.angle > 0 => depth.angle -= 1,
            _ => {}
        }
        i += 1;
    }
    if let Some(start) = word_start {
        out.push((&text[start..], start));
    }
    out
}

/// Split on a separator that appears at the top nesting level.
fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    let mut depth = Depth::default();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let (offset, c) = bytes[i];
        if c == '"' {
            i = skip_string(&bytes, i);
            continue;
        }
        if (c == '-' || c == '=') && bytes.get(i + 1).map(|(_, n)| *n) == Some('>') {
            i += 2;
            continue;
        }
        match c {
            '(' => depth.round += 1,
            ')' => depth.round = depth.round.saturating_sub(1),
            '[' => depth.square += 1,
            ']' => depth.square = depth.square.saturating_sub(1),
            '{' => depth.curly += 1,
            '}' => depth.curly = depth.curly.saturating_sub(1),
            '<' if opens_generics(&bytes, i) => depth.angle += 1,
            '>' if depth.angle > 0 => depth.angle -= 1,
            c if c == separator && depth.is_top() => {
                out.push(text[start..offset].trim().to_string());
                start = offset + c.len_utf8();
            }
            _ => {}
        }
        i += 1;
    }
    let tail = text[start..].trim();
    if !tail.is_empty() || !out.is_empty() {
        out.push(tail.to_string());
    }
    out.retain(|entry| !entry.is_empty());
    out
}

fn is_receiver(entry: &str) -> bool {
    let name = entry_name(entry);
    matches!(name.as_str(), "self" | "this")
}

/// The declared name of one parameter-list entry.
fn entry_name(entry: &str) -> String {
    let head = split_top_level(entry, ':').into_iter().next().unwrap_or_default();
    head.trim()
        .trim_start_matches('&')
        .trim()
        .trim_start_matches("mut ")
        .trim()
        .trim_end_matches('?')
        .trim()
        .to_string()
}

fn is_visibility_word(word: &str) -> bool {
    word == "pub"
        || word.starts_with("pub(")
        || matches!(word, "public" | "private" | "protected")
}

fn is_modifier_word(word: &str) -> bool {
    matches!(
        word,
        "async"
            | "const"
            | "unsafe"
            | "extern"
            | "static"
            | "readonly"
            | "abstract"
            | "override"
            | "export"
            | "default"
            | "mut"
    )
}

fn normalize_modifier(word: &str) -> String {
    word.to_string()
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "function"
            | "struct"
            | "class"
            | "enum"
            | "union"
            | "trait"
            | "interface"
            | "type"
            | "impl"
            | "mod"
            | "module"
            | "namespace"
            | "package"
            | "crate"
            | "macro"
            | "macro_rules!"
            | "let"
            | "var"
            | "get"
            | "set"
            | "constructor"
            | "declare"
            | "where"
            | "extends"
            | "implements"
    )
}

fn form_of(kind: SymbolKind) -> ShapeForm {
    use SymbolKind as S;
    match kind {
        S::Repository | S::Package | S::Module | S::Namespace => ShapeForm::Container,
        S::Struct | S::Class | S::Enum | S::Union | S::TypeAlias => ShapeForm::TypeDecl,
        S::Interface | S::Trait => ShapeForm::ContractDecl,
        S::Function | S::Method | S::Constructor => ShapeForm::Callable,
        S::Field | S::Property | S::Constant | S::Static => ShapeForm::DataMember,
        S::EnumVariant => ShapeForm::Variant,
        S::Parameter | S::TypeParameter | S::LifetimeParameter => ShapeForm::ParameterDecl,
        S::Macro => ShapeForm::MacroDecl,
        S::Local | S::Other => ShapeForm::Unclassified,
    }
}

// ---------------------------------------------------------------------------
// Parameter slots
// ---------------------------------------------------------------------------

/// The declared parameter slots of one callable or generic declaration.
///
/// Each slot holds the identifiers bound in that position: usually one, but a
/// destructured parameter such as `(a, b): (u32, u32)` binds several names in a
/// single slot, and each of them takes that slot's ordinal.
struct ParameterSlots {
    value: Vec<Vec<String>>,
    generic: Vec<Vec<String>>,
}

impl ParameterSlots {
    fn parse(signature_text: &str, kind: SymbolKind) -> Self {
        let signature = Signature::parse(kind, signature_text);
        let value = signature
            .slice(&signature.params)
            .map(|text| split_top_level(&text, ',').iter().map(|e| slot_names(e)).collect())
            .unwrap_or_default();
        let generic = signature
            .slice(&signature.generics)
            .map(|text| split_top_level(&text, ',').iter().map(|e| slot_names(e)).collect())
            .unwrap_or_default();
        Self { value, generic }
    }

    fn names(&self, space: OrdinalSpace) -> &[Vec<String>] {
        match space {
            OrdinalSpace::Value => &self.value,
            OrdinalSpace::Generic => &self.generic,
        }
    }
}

/// Identifiers a single parameter slot binds.
fn slot_names(entry: &str) -> Vec<String> {
    let name = entry_name(entry);
    if is_plain_identifier(&name) {
        return vec![name];
    }
    // A pattern such as `(a, b)` or `{ a, b }` binds every identifier in it.
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() || c == '_' || c == '#' || c == '\'' {
            current.push(c);
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out.retain(|n| is_plain_identifier(n));
    out
}

fn is_plain_identifier(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '#' | '\'' | '$'))
}

fn normalize_relative_path(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let mut trimmed = unified.trim();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed.trim_start_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use protobuf::{EnumOrUnknown, MessageField};
    use scip::types::{Document, Occurrence, Relationship, Signature as ScipSignature};

    const SAMPLE_INDEX: &[u8] = include_bytes!("../../tests/data/scip_rust_sample.scip");

    // ---- fixture builders -------------------------------------------------

    fn config(language: &str) -> ExtractorConfig {
        ExtractorConfig {
            id: "test".into(),
            language: language.into(),
            preset: None,
            protocol: crate::policy::ExtractorProtocol::Scip,
            command: vec!["true".into()],
            version_command: Vec::new(),
            pinned_version: "v".into(),
            output_path: None,
            claims: vec!["**/*".into()],
            timeout_secs: 60,
            unindexed_files: Default::default(),
            env: Vec::new(),
        }
    }

    fn info(symbol: &str, kind: ScipKind, name: &str, signature: &str) -> SymbolInformation {
        let mut out = SymbolInformation::new();
        out.symbol = symbol.to_string();
        out.kind = EnumOrUnknown::new(kind);
        out.display_name = name.to_string();
        if !signature.is_empty() {
            let mut doc = ScipSignature::new();
            doc.language = "rust".into();
            doc.text = signature.to_string();
            out.signature_documentation = MessageField::some(doc);
        }
        out
    }

    fn definition(symbol: &str, line: i32, column: i32) -> Occurrence {
        let mut out = Occurrence::new();
        out.symbol = symbol.to_string();
        out.symbol_roles = SymbolRole::Definition as i32;
        out.range = vec![line, column, column + 1];
        out
    }

    fn document(path: &str, symbols: Vec<SymbolInformation>) -> Document {
        let mut out = Document::new();
        out.language = "rust".into();
        out.relative_path = path.to_string();
        for (line, symbol) in symbols.iter().enumerate() {
            out.occurrences.push(definition(&symbol.symbol, line as i32, 0));
        }
        out.symbols = symbols;
        out
    }

    fn index(documents: Vec<Document>) -> Vec<u8> {
        let mut out = Index::new();
        out.documents = documents;
        out.write_to_bytes().expect("index serializes")
    }

    fn convert(bytes: &[u8]) -> Result<ExtractorOutcome> {
        convert_index(bytes, &config("rust"), "v1")
    }

    fn candidate<'a>(outcome: &'a ExtractorOutcome, key: &str) -> &'a SymbolCandidate {
        outcome
            .candidates
            .iter()
            .find(|c| c.node.key.as_str() == key)
            .unwrap_or_else(|| {
                let keys: Vec<&str> =
                    outcome.candidates.iter().map(|c| c.node.key.as_str()).collect();
                panic!("no candidate `{key}` among {keys:?}")
            })
    }

    // ---- symbol parsing ---------------------------------------------------

    #[test]
    fn parses_a_full_symbol() {
        let parsed = parse_symbol("rust-analyzer cargo nmp-query 0.3.1 relay/ReadSource#relay.")
            .expect("parses");
        assert_eq!(parsed.scheme, "rust-analyzer");
        assert_eq!(parsed.manager, "cargo");
        assert_eq!(parsed.package_name, "nmp-query");
        assert_eq!(parsed.package_version, "0.3.1");
        assert!(!parsed.is_local);
        let suffixes: Vec<DescriptorSuffix> =
            parsed.descriptors.iter().map(|d| d.suffix).collect();
        assert_eq!(
            suffixes,
            vec![
                DescriptorSuffix::Namespace,
                DescriptorSuffix::Type,
                DescriptorSuffix::Term
            ]
        );
        let names: Vec<&str> = parsed.descriptors.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["relay", "ReadSource", "relay"]);
    }

    #[test]
    fn parses_every_descriptor_suffix() {
        let parsed =
            parse_symbol("s m p 1 ns/Type#term.meta:mac!method().[Tp](param)").expect("parses");
        let suffixes: Vec<DescriptorSuffix> =
            parsed.descriptors.iter().map(|d| d.suffix).collect();
        assert_eq!(
            suffixes,
            vec![
                DescriptorSuffix::Namespace,
                DescriptorSuffix::Type,
                DescriptorSuffix::Term,
                DescriptorSuffix::Meta,
                DescriptorSuffix::Macro,
                DescriptorSuffix::Method,
                DescriptorSuffix::TypeParameter,
                DescriptorSuffix::Parameter,
            ]
        );
    }

    #[test]
    fn a_doubled_space_is_a_literal_space_inside_a_field() {
        let parsed = parse_symbol("scheme man  ager pkg  name 1.0 Foo#").expect("parses");
        assert_eq!(parsed.manager, "man ager");
        assert_eq!(parsed.package_name, "pkg name");
        assert_eq!(parsed.package_version, "1.0");
        assert_eq!(parsed.descriptors[0].name, "Foo");
    }

    #[test]
    fn backtick_quoted_names_unescape() {
        let parsed = parse_symbol("s m p 1 `a b`#`c``d`#[`Readable<'a>`]").expect("parses");
        let names: Vec<&str> = parsed.descriptors.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["a b", "c`d", "Readable<'a>"]);
    }

    #[test]
    fn method_disambiguators_are_captured() {
        let plain = parse_symbol("s m p 1 read().").expect("parses");
        assert_eq!(plain.descriptors[0].disambiguator, None);
        let overloaded = parse_symbol("s m p 1 read(+1).").expect("parses");
        assert_eq!(overloaded.descriptors[0].disambiguator.as_deref(), Some("+1"));
        assert_eq!(overloaded.descriptors[0].name, "read");
    }

    #[test]
    fn locals_parse_with_no_descriptors() {
        let parsed = parse_symbol("local 42").expect("parses");
        assert!(parsed.is_local);
        assert!(parsed.descriptors.is_empty());
        assert_eq!(parsed.package_name, "");
        assert!(parsed.canonical_key("rust", &[]).is_none());
    }

    #[test]
    fn malformed_symbols_are_extraction_incomplete() {
        for bad in [
            "",
            "rust-analyzer",
            "rust-analyzer cargo",
            "rust-analyzer cargo pkg",
            "local",
            "s m p 1 Foo%",
            "s m p 1 [Foo",
            "s m p 1 (Foo",
            "s m p 1 `unterminated",
            "s m p 1 Foo",
            "s m p 1 read(",
            "s m p 1 read()x",
            "s m p 1 #",
        ] {
            let err = parse_symbol(bad).expect_err("rejects `{bad}`");
            assert_eq!(err.code, ErrorCode::ExtractionIncomplete, "for `{bad}`");
            assert!(err.message.contains(bad), "message must quote `{bad}`: {}", err.message);
        }
    }

    // ---- key construction -------------------------------------------------

    #[test]
    fn keys_carry_the_package_name_but_never_the_version() {
        let at_one = parse_symbol("rust-analyzer cargo nmp 0.3.1 relay/ReadSource#").unwrap();
        let at_two = parse_symbol("rust-analyzer cargo nmp 9.9.9 relay/ReadSource#").unwrap();
        let kinds = [SymbolKind::Module, SymbolKind::Struct];
        let key = at_one.canonical_key("rust", &kinds).expect("builds a key");
        assert_eq!(key.as_str(), "rust::pkg:nmp/mod:relay/struct:ReadSource");
        assert_eq!(key, at_two.canonical_key("rust", &kinds).unwrap());
    }

    #[test]
    fn a_dot_package_contributes_no_segment() {
        let parsed = parse_symbol("scip-typescript npm . 1.0 src/`a.ts`/Foo#").unwrap();
        let key = parsed
            .canonical_key("ts", &[SymbolKind::Module, SymbolKind::Module, SymbolKind::Class])
            .expect("builds a key");
        assert_eq!(key.as_str(), "ts::mod:src/mod:a.ts/class:Foo");
    }

    #[test]
    fn a_kind_chain_of_the_wrong_length_yields_no_key() {
        let parsed = parse_symbol("s m p 1 a/B#").unwrap();
        assert!(parsed.canonical_key("rust", &[SymbolKind::Module]).is_none());
    }

    // ---- descriptor to kind ------------------------------------------------

    #[test]
    fn indexer_kinds_map_onto_declaration_kinds() {
        use ScipKind as K;
        for (scip, expected) in [
            (K::Module, SymbolKind::Module),
            (K::Namespace, SymbolKind::Namespace),
            (K::Package, SymbolKind::Package),
            (K::Struct, SymbolKind::Struct),
            (K::Class, SymbolKind::Class),
            (K::Enum, SymbolKind::Enum),
            (K::EnumMember, SymbolKind::EnumVariant),
            (K::Union, SymbolKind::Union),
            (K::Interface, SymbolKind::Interface),
            (K::Trait, SymbolKind::Trait),
            (K::TypeAlias, SymbolKind::TypeAlias),
            (K::AssociatedType, SymbolKind::TypeAlias),
            (K::Function, SymbolKind::Function),
            (K::Method, SymbolKind::Method),
            (K::StaticMethod, SymbolKind::Method),
            (K::TraitMethod, SymbolKind::Method),
            (K::Constructor, SymbolKind::Constructor),
            (K::Field, SymbolKind::Field),
            (K::Property, SymbolKind::Property),
            (K::Constant, SymbolKind::Constant),
            (K::Variable, SymbolKind::Static),
            (K::StaticVariable, SymbolKind::Static),
            (K::Parameter, SymbolKind::Parameter),
            (K::SelfParameter, SymbolKind::Parameter),
            (K::TypeParameter, SymbolKind::TypeParameter),
            (K::Macro, SymbolKind::Macro),
        ] {
            assert_eq!(kind_from_scip_kind(scip), Some(expected), "for {scip:?}");
        }
        // `Type` is too coarse to choose between struct, class, and alias.
        assert_eq!(kind_from_scip_kind(ScipKind::Type), None);
        assert_eq!(kind_from_scip_kind(ScipKind::UnspecifiedKind), None);
    }

    #[test]
    fn a_ticked_generic_parameter_is_a_lifetime() {
        assert_eq!(
            kind_from_suffix(DescriptorSuffix::TypeParameter, "'a"),
            SymbolKind::LifetimeParameter
        );
        assert_eq!(
            kind_from_suffix(DescriptorSuffix::TypeParameter, "T"),
            SymbolKind::TypeParameter
        );
        assert_eq!(refine(SymbolKind::TypeParameter, "'static"), SymbolKind::LifetimeParameter);
    }

    #[test]
    fn an_unclassifiable_type_suffix_stays_other() {
        // Preferable to inventing `Struct`: the policy kind filter drops `other`
        // rather than signing a wrong declaration class.
        assert_eq!(kind_from_suffix(DescriptorSuffix::Type, "Foo"), SymbolKind::Other);
        assert_eq!(kind_from_suffix(DescriptorSuffix::Term, "foo"), SymbolKind::Other);
        assert_eq!(kind_from_suffix(DescriptorSuffix::Namespace, "foo"), SymbolKind::Module);
    }

    #[test]
    fn declaration_text_decides_when_the_indexer_reports_no_kind() {
        // scip-typescript reports `UnspecifiedKind` for every symbol and puts
        // the category in the hover text instead.
        let ts = |text: &str| {
            let descriptor = Descriptor {
                name: "X".into(),
                suffix: DescriptorSuffix::Type,
                disambiguator: None,
            };
            kind_from_declaration_text(text, &descriptor)
        };
        assert_eq!(ts("interface ReadSource"), Some(SymbolKind::Interface));
        assert_eq!(ts("class Base"), Some(SymbolKind::Class));
        assert_eq!(ts("enum Outcome"), Some(SymbolKind::Enum));
        assert_eq!(ts("type RelayList"), Some(SymbolKind::TypeAlias));
        assert_eq!(ts("(property) relay: string"), Some(SymbolKind::Property));
        assert_eq!(ts("(method) read(): void"), Some(SymbolKind::Method));
        assert_eq!(ts("(enum member) Found = 1"), Some(SymbolKind::EnumVariant));
        assert_eq!(ts("constructor(id: string): Base"), Some(SymbolKind::Constructor));
        assert_eq!(ts("get name: string"), Some(SymbolKind::Property));
        assert_eq!(ts("var DEFAULT_LIMIT: number"), Some(SymbolKind::Static));
        assert_eq!(ts("pub struct Wrapper"), Some(SymbolKind::Struct));
        assert_eq!(ts("something unrecognized"), None);
    }

    // ---- shape ------------------------------------------------------------

    #[test]
    fn a_field_shape_keeps_its_declared_type() {
        let shape = shape_from_signature(SymbolKind::Field, "pub relay: String");
        assert_eq!(shape.form, ShapeForm::DataMember);
        assert_eq!(shape.declared_type.as_deref(), Some("String"));
        assert_eq!(shape.return_type, None);
        assert!(shape.modifiers.is_empty());
    }

    #[test]
    fn a_generic_function_shape_splits_return_type_arity_and_bounds() {
        let shape = shape_from_signature(
            SymbolKind::Function,
            "pub fn collect_from<T>(source: &ReadSource, count: usize) -> Vec<T>\nwhere\n    T: Default + Clone,",
        );
        assert_eq!(shape.form, ShapeForm::Callable);
        assert_eq!(shape.return_type.as_deref(), Some("Vec<T>"));
        assert_eq!(shape.arity, Some(2));
        assert_eq!(shape.bounds, vec!["T: Default + Clone".to_string()]);
        assert_eq!(shape.declared_type, None);
    }

    #[test]
    fn a_receiver_does_not_count_toward_arity_and_modifiers_sort() {
        let shape = shape_from_signature(
            SymbolKind::Method,
            "pub async unsafe fn new(&mut self, relay: String, limit: u32) -> Self",
        );
        assert_eq!(shape.arity, Some(2));
        assert_eq!(shape.return_type.as_deref(), Some("Self"));
        // `&mut self` is a receiver, not a `mut` modifier on the declaration.
        assert_eq!(shape.modifiers, vec!["async".to_string(), "unsafe".to_string()]);
    }

    #[test]
    fn an_enum_variant_shape_keeps_its_payload() {
        let tuple = shape_from_signature(SymbolKind::EnumVariant, "Found(Vec<ReadSource>, u32)");
        assert_eq!(tuple.form, ShapeForm::Variant);
        assert_eq!(tuple.payload.as_deref(), Some("(Vec<ReadSource>, u32)"));

        let record =
            shape_from_signature(SymbolKind::EnumVariant, "Failed { reason: String, code: i32 }");
        assert_eq!(record.payload.as_deref(), Some("{ reason: String, code: i32 }"));

        let unit = shape_from_signature(SymbolKind::EnumVariant, "Empty");
        assert_eq!(unit.payload, None);
    }

    #[test]
    fn a_typescript_method_shape_reads_the_trailing_return_type() {
        let shape = shape_from_signature(
            SymbolKind::Method,
            "(method) read(relay: string, limit?: number | undefined): Promise<string>",
        );
        assert_eq!(shape.form, ShapeForm::Callable);
        assert_eq!(shape.return_type.as_deref(), Some("Promise<string>"));
        assert_eq!(shape.arity, Some(2));
    }

    #[test]
    fn a_type_alias_keeps_its_right_hand_side() {
        let shape =
            shape_from_signature(SymbolKind::TypeAlias, "pub type RelayList = Vec<ReadSource>");
        assert_eq!(shape.declared_type.as_deref(), Some("Vec<ReadSource>"));
        // rust-analyzer emits a bare associated type with no right-hand side.
        let bare = shape_from_signature(SymbolKind::TypeAlias, "pub type Item");
        assert_eq!(bare.declared_type, None);
    }

    #[test]
    fn an_implementation_body_never_reaches_the_shape() {
        let callable = shape_from_signature(
            SymbolKind::Function,
            "pub fn f(x: u32) -> u32 { let y = x + 1; y }",
        );
        assert_eq!(callable.return_type.as_deref(), Some("u32"));
        assert_eq!(callable.arity, Some(1));

        // A type's members are separate nodes; copying them in would make the
        // parent's canonical content depend on its children.
        let type_decl =
            shape_from_signature(SymbolKind::Struct, "pub struct Filter { pub limit: u32 }");
        assert_eq!(type_decl.declared_type, None);
        assert!(type_decl.bounds.is_empty());
    }

    #[test]
    fn typescript_contract_clauses_become_bounds() {
        let shape = shape_from_signature(
            SymbolKind::Class,
            "class Reader extends Base implements ReadSource, Closeable",
        );
        assert_eq!(
            shape.bounds,
            vec!["Base".to_string(), "Closeable".to_string(), "ReadSource".to_string()]
        );
    }

    #[test]
    fn a_return_type_group_is_not_mistaken_for_the_declaration_s_own() {
        // A second top-level `(...)` or `<...>` belongs to the return type.
        let tuple = shape_from_signature(SymbolKind::Function, "pub fn f(a: u32) -> (u32, u32)");
        assert_eq!(tuple.arity, Some(1));
        assert_eq!(tuple.return_type.as_deref(), Some("(u32, u32)"));

        let generic = shape_from_signature(
            SymbolKind::Function,
            "pub fn write<P>(path: P, msg: impl Message) -> Result<(), Box<dyn Error>>\nwhere\n    P: AsRef<Path>,",
        );
        assert_eq!(generic.arity, Some(2));
        assert_eq!(generic.return_type.as_deref(), Some("Result<(), Box<dyn Error>>"));
        assert_eq!(generic.bounds, vec!["P: AsRef<Path>".to_string()]);

        // The generic list the declaration itself introduces is the one that
        // supplies parameter slots.
        let slots = ParameterSlots::parse(
            "pub fn write<P>(path: P, msg: impl Message) -> Result<(), Box<dyn Error>>",
            SymbolKind::Function,
        );
        assert_eq!(slots.names(OrdinalSpace::Generic), &[vec!["P".to_string()]]);
        assert_eq!(
            slots.names(OrdinalSpace::Value),
            &[vec!["path".to_string()], vec!["msg".to_string()]]
        );
    }

    #[test]
    fn shape_extraction_is_deterministic_and_conservative() {
        let text = "pub fn f<T: Clone + Send>(a: u32, b: (u32, u32)) -> Result<T, E> where T: Sized";
        assert_eq!(
            shape_from_signature(SymbolKind::Function, text),
            shape_from_signature(SymbolKind::Function, text)
        );
        // Nothing parseable here, so nothing is stored.
        let garbage = shape_from_signature(SymbolKind::Field, "???");
        assert_eq!(garbage.declared_type, None);
        assert_eq!(garbage.return_type, None);
    }

    // ---- summaries --------------------------------------------------------

    #[test]
    fn a_summary_takes_the_first_prose_paragraph() {
        let summary = summary_from_documentation(&[
            "A read source.\n\nMore detail that is not the summary.".into()
        ]);
        assert_eq!(summary.as_deref(), Some("A read source."));
    }

    #[test]
    fn a_summary_skips_a_signature_code_fence() {
        // scip-typescript puts the declaration in `documentation[0]`.
        let summary = summary_from_documentation(&[
            "```ts\n(property) relay: string\n```".into(),
            "The relay URL.".into(),
        ]);
        assert_eq!(summary.as_deref(), Some("The relay URL."));
    }

    #[test]
    fn a_summary_strips_markdown_markers_and_rewrapping() {
        let summary = summary_from_documentation(&["## A heading\nand its\n  continuation".into()]);
        assert_eq!(summary.as_deref(), Some("A heading and its continuation"));
        assert_eq!(
            summary_from_documentation(&["- a bulleted line".into()]).as_deref(),
            Some("a bulleted line")
        );
    }

    #[test]
    fn an_absent_summary_stays_absent() {
        assert_eq!(summary_from_documentation(&[]), None);
        assert_eq!(summary_from_documentation(&["   \n\n  ".into()]), None);
        assert_eq!(summary_from_documentation(&["```rust\nfn f()\n```".into()]), None);
    }

    // ---- conversion -------------------------------------------------------

    #[test]
    fn only_definitions_owned_by_this_index_become_candidates() {
        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![
            info("s m own 1 Mine#", ScipKind::Struct, "Mine", "pub struct Mine"),
            info("s m dep 1 Theirs#", ScipKind::Struct, "Theirs", "pub struct Theirs"),
        ];
        // Only `Mine` is defined here; `Theirs` is merely referenced.
        document.occurrences = vec![definition("s m own 1 Mine#", 0, 0), {
            let mut reference = Occurrence::new();
            reference.symbol = "s m dep 1 Theirs#".into();
            reference.range = vec![1, 0, 6];
            reference
        }];

        let mut raw = Index::new();
        raw.documents = vec![document];
        raw.external_symbols =
            vec![info("s m dep 1 Other#", ScipKind::Struct, "Other", "pub struct Other")];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        let keys: Vec<&str> = outcome.candidates.iter().map(|c| c.node.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:own/struct:Mine"]);
    }

    #[test]
    fn a_key_collision_between_two_symbols_is_rejected() {
        // Two SCIP symbols with different suffixes can resolve to the same
        // declaration kind and therefore render one key. Merging them would
        // silently hide whichever lost the tie, so the conversion fails instead.
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 A#", ScipKind::Struct, "A", "pub struct A"),
                info("s m pkg 1 A.", ScipKind::Struct, "A", "pub struct A"),
            ],
        )]);
        let err = convert(&bytes).expect_err("rejects the collision");
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("rust::pkg:pkg/struct:A"), "{}", err.message);
        assert!(err.message.contains("s m pkg 1 A#"), "{}", err.message);
        assert!(err.message.contains("s m pkg 1 A."), "{}", err.message);
    }

    #[test]
    fn a_separator_in_a_name_cannot_forge_a_key() {
        // Key escaping is injective, so a declaration named `A#` and one named
        // `A%23` stay distinct rather than colliding.
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 `A#`#", ScipKind::Struct, "A#", "pub struct A"),
                info("s m pkg 1 `A%23`#", ScipKind::Struct, "A%23", "pub struct A"),
                info("s m pkg 1 `a/B`#", ScipKind::Struct, "a/B", "pub struct B"),
            ],
        )]);
        let outcome = convert(&bytes).expect("no collision");
        let keys: Vec<&str> = outcome.candidates.iter().map(|c| c.node.key.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "rust::pkg:pkg/struct:A%23",
                "rust::pkg:pkg/struct:A%2523",
                "rust::pkg:pkg/struct:a%2FB",
            ]
        );
        // A forged separator must not manufacture a parent.
        assert_eq!(candidate(&outcome, "rust::pkg:pkg/struct:a%2FB").node.parent_key, None);
    }

    #[test]
    fn the_same_symbol_in_two_documents_is_deduplicated() {
        let symbol = info("s m pkg 1 Shared#", ScipKind::Struct, "Shared", "pub struct Shared");
        let bytes = index(vec![
            document("src/b.rs", vec![symbol.clone()]),
            document("src/a.rs", vec![symbol]),
        ]);
        let outcome = convert(&bytes).expect("converts");
        assert_eq!(outcome.candidates.len(), 1);
        // The lowest definition site wins, so the location is run-independent.
        assert_eq!(outcome.candidates[0].location.as_ref().unwrap().path, "src/a.rs");
    }

    #[test]
    fn a_malformed_index_fails_extraction() {
        let err = convert(b"not a protobuf index at all").expect_err("rejects garbage");
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
    }

    #[test]
    fn processed_files_are_normalized_and_sorted() {
        let mut a = Document::new();
        a.relative_path = "./src/b.rs".into();
        let mut b = Document::new();
        b.relative_path = "src\\a.rs".into();
        let mut raw = Index::new();
        raw.documents = vec![a, b];
        let bytes = raw.write_to_bytes().unwrap();

        let files = processed_files(&bytes).expect("reads paths");
        assert_eq!(
            files.into_iter().collect::<Vec<_>>(),
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
        );
        assert_eq!(convert(&bytes).unwrap().processed_files.len(), 2);
    }

    #[test]
    fn a_parent_key_is_set_only_when_the_parent_really_exists() {
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 relay/", ScipKind::Module, "relay", "pub mod relay"),
                info("s m pkg 1 relay/Read#", ScipKind::Struct, "Read", "pub struct Read"),
                // No `orphan/` module symbol is defined anywhere.
                info("s m pkg 1 orphan/Lost#", ScipKind::Struct, "Lost", "pub struct Lost"),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/mod:relay/struct:Read")
                .node
                .parent_key
                .as_ref()
                .map(|k| k.as_str()),
            Some("rust::pkg:pkg/mod:relay")
        );
        assert_eq!(candidate(&outcome, "rust::pkg:pkg/mod:orphan/struct:Lost").node.parent_key, None);
    }

    #[test]
    fn descriptor_parameters_take_their_declared_slot() {
        // The scip-typescript shape: parameters are real descriptors.
        let bytes = index(vec![document(
            "src/index.ts",
            vec![
                info(
                    "s m pkg 1 collect().",
                    ScipKind::Function,
                    "collect",
                    "function collect<T>(source: T, count: number): T[]",
                ),
                info("s m pkg 1 collect().(count)", ScipKind::Parameter, "count", "count: number"),
                info("s m pkg 1 collect().(source)", ScipKind::Parameter, "source", "source: T"),
                info("s m pkg 1 collect().[T]", ScipKind::TypeParameter, "T", "T"),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/fn:collect/param:source").node.position_within_parent,
            Some(0)
        );
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/fn:collect/param:count").node.position_within_parent,
            Some(1)
        );
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/fn:collect/tparam:T").node.position_within_parent,
            Some(0)
        );
    }

    #[test]
    fn unordered_members_carry_no_position() {
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 Read#", ScipKind::Struct, "Read", "pub struct Read"),
                info("s m pkg 1 Read#relay.", ScipKind::Field, "relay", "pub relay: String"),
                // A tuple field's name is its ordinal, so that one is positional.
                info("s m pkg 1 Wrap#0.", ScipKind::Field, "0", "pub 0: String"),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/struct:Read/field:relay").node.position_within_parent,
            None
        );
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/struct:Read").node.position_within_parent,
            None
        );
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/other:Wrap/field:0").node.position_within_parent,
            Some(0)
        );
    }

    #[test]
    fn a_closure_binding_cannot_displace_a_real_parameter() {
        // rust-analyzer encloses closure parameters in the containing function,
        // so a shadowing name must lose to the one declared in the signature.
        let mut owner = info(
            "s m pkg 1 alpha().",
            ScipKind::Method,
            "alpha",
            "pub fn alpha(&self, input: u32) -> u32",
        );
        owner.documentation = vec!["Alpha.".into()];
        let mut real = info("local 1", ScipKind::Parameter, "input", "input: u32");
        real.enclosing_symbol = "s m pkg 1 alpha().".into();
        let mut shadow = info("local 3", ScipKind::Parameter, "input", "input: u32");
        shadow.enclosing_symbol = "s m pkg 1 alpha().".into();
        let mut receiver = info("local 0", ScipKind::SelfParameter, "self", "self: &Read");
        receiver.enclosing_symbol = "s m pkg 1 alpha().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, receiver, real, shadow];
        document.occurrences = vec![
            definition("s m pkg 1 alpha().", 0, 11),
            definition("local 0", 0, 18),
            definition("local 1", 0, 24),
            // The shadowing binding appears later, inside the body.
            definition("local 3", 2, 17),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        let param = candidate(&outcome, "rust::pkg:pkg/method:alpha/param:input");
        assert_eq!(param.node.position_within_parent, Some(1));
        assert_eq!(param.location.as_ref().unwrap().start_line, 0);
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/method:alpha/param:self").node.position_within_parent,
            Some(0)
        );
        assert!(outcome.diagnostics.iter().any(|d| d.contains("local 3")), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn locals_are_scoped_to_their_document() {
        // `local 0` means something different in every document.
        let build = |path: &str, owner: &str, param: &str| {
            let mut fun = info(
                owner,
                ScipKind::Function,
                "f",
                &format!("pub fn f({param}: u32) -> u32"),
            );
            fun.documentation = vec!["A function.".into()];
            let mut local = info("local 0", ScipKind::Parameter, param, &format!("{param}: u32"));
            local.enclosing_symbol = owner.to_string();
            let mut doc = Document::new();
            doc.relative_path = path.into();
            doc.symbols = vec![fun, local];
            doc.occurrences = vec![definition(owner, 0, 7), definition("local 0", 0, 9)];
            doc
        };
        let bytes = index(vec![
            build("src/a.rs", "s m pkg 1 a/f().", "alpha"),
            build("src/b.rs", "s m pkg 1 b/f().", "beta"),
        ]);
        let outcome = convert(&bytes).expect("converts");
        candidate(&outcome, "rust::pkg:pkg/mod:a/fn:f/param:alpha");
        candidate(&outcome, "rust::pkg:pkg/mod:b/fn:f/param:beta");
    }

    // ---- type references ---------------------------------------------------

    #[test]
    fn signature_occurrences_become_typed_references() {
        let mut owner = info("s m own 1 f().", ScipKind::Function, "f", "");
        let mut doc = ScipSignature::new();
        doc.language = "rust".into();
        doc.text = "pub fn f(a: Local) -> Foreign".into();
        // `Local` at 12..17 sits in the parameter list; `Foreign` at 22..29 is
        // the return type.
        let mut local = Occurrence::new();
        local.symbol = "s m own 1 Local#".into();
        local.range = vec![0, 12, 17];
        let mut foreign = Occurrence::new();
        foreign.symbol = "s m dep 2 Foreign#".into();
        foreign.range = vec![0, 22, 29];
        let mut unparseable = Occurrence::new();
        unparseable.symbol = "not-a-symbol".into();
        unparseable.range = vec![0, 8, 9];
        doc.occurrences = vec![local, foreign, unparseable];
        owner.signature_documentation = MessageField::some(doc);

        let mut relationship = Relationship::new();
        relationship.symbol = "s m own 1 Contract#".into();
        relationship.is_implementation = true;
        owner.relationships = vec![relationship];

        let mut structure = info("s m own 1 Local#", ScipKind::Struct, "Local", "pub struct Local");
        structure.documentation = vec!["Local.".into()];

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, structure];
        document.occurrences =
            vec![definition("s m own 1 f().", 0, 7), definition("s m own 1 Local#", 3, 11)];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        let refs = &candidate(&outcome, "rust::pkg:own/fn:f").node.resolved_type_references;
        let find = |text: &str| refs.iter().find(|r| r.text == text).expect(text);

        assert_eq!(
            find("Local").target,
            TypeRefTarget::Resolved { symbol_key: SymbolKey::new("rust::pkg:own/struct:Local") }
        );
        assert_eq!(find("Local").role, TypeRefRole::DeclaredType);

        assert_eq!(
            find("Foreign").target,
            TypeRefTarget::External { moniker: "s m dep 2 Foreign#".into() }
        );
        assert_eq!(find("Foreign").role, TypeRefRole::ReturnType);

        // An unparseable occurrence keeps its displayed text and resolves to
        // nothing rather than being dropped.
        assert_eq!(find("(").target, TypeRefTarget::Unresolved);

        assert_eq!(find("Contract").role, TypeRefRole::Implements);
    }

    // ---- origin and determinism -------------------------------------------

    #[test]
    fn generated_origin_is_honoured_but_never_claimed_as_supported() {
        let mut generated = definition("s m pkg 1 Gen#", 0, 0);
        generated.symbol_roles |= SymbolRole::Generated as i32;
        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![
            info("s m pkg 1 Gen#", ScipKind::Struct, "Gen", "pub struct Gen"),
            info("s m pkg 1 Hand#", ScipKind::Struct, "Hand", "pub struct Hand"),
        ];
        document.occurrences = vec![generated, definition("s m pkg 1 Hand#", 1, 0)];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/struct:Gen").node.origin,
            Origin::Generated { generator: None }
        );
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/struct:Hand").node.origin,
            Origin::SourceAuthored
        );
        // No first-party indexer sets the role, so support is never claimed.
        assert!(!outcome.supports_generated_origin);
    }

    #[test]
    fn document_order_never_reaches_the_output() {
        let a = info("s m pkg 1 A#", ScipKind::Struct, "A", "pub struct A");
        let b = info("s m pkg 1 B#", ScipKind::Struct, "B", "pub struct B");
        let forward = index(vec![
            document("src/a.rs", vec![a.clone()]),
            document("src/b.rs", vec![b.clone()]),
        ]);
        let reversed =
            index(vec![document("src/b.rs", vec![b]), document("src/a.rs", vec![a])]);
        let left = convert(&forward).unwrap();
        let right = convert(&reversed).unwrap();
        assert_eq!(
            crate::canonical::to_canonical_bytes(&left).unwrap(),
            crate::canonical::to_canonical_bytes(&right).unwrap()
        );
    }

    #[test]
    fn converting_the_same_index_twice_is_byte_identical() {
        let first = convert(SAMPLE_INDEX).expect("converts");
        let second = convert(SAMPLE_INDEX).expect("converts");
        assert_eq!(
            crate::canonical::to_canonical_bytes(&first).unwrap(),
            crate::canonical::to_canonical_bytes(&second).unwrap()
        );
    }

    // ---- the real indexer --------------------------------------------------

    #[test]
    fn a_real_rust_analyzer_index_yields_the_expected_surface() {
        let outcome = convert(SAMPLE_INDEX).expect("converts a real index");
        assert_eq!(
            outcome.processed_files.iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["src/lib.rs", "src/relay.rs"]
        );
        assert!(!outcome.supports_generated_origin);

        // A module, nested under the crate's own package segment.
        let module = candidate(&outcome, "rust::pkg:sample/mod:relay");
        assert_eq!(module.node.kind, SymbolKind::Module);
        assert_eq!(module.node.summary.as_deref(), Some("Relay reading."));
        assert_eq!(module.node.visibility, Visibility::Public);
        assert_eq!(module.location.as_ref().unwrap().path, "src/relay.rs");

        // A struct.
        let structure = candidate(&outcome, "rust::pkg:sample/mod:relay/struct:ReadSource");
        assert_eq!(structure.node.kind, SymbolKind::Struct);
        assert_eq!(structure.node.summary.as_deref(), Some("A read source."));
        assert_eq!(structure.node.parent_key.as_ref().unwrap().as_str(), "rust::pkg:sample/mod:relay");

        // A field, with its declared type and no position.
        let field = candidate(&outcome, "rust::pkg:sample/mod:relay/struct:ReadSource/field:relay");
        assert_eq!(field.node.kind, SymbolKind::Field);
        assert_eq!(field.node.shape.declared_type.as_deref(), Some("String"));
        assert_eq!(field.node.position_within_parent, None);
        assert_eq!(field.node.summary.as_deref(), Some("The relay URL to read from."));

        // An enum variant carrying a payload.
        let variant = candidate(&outcome, "rust::pkg:sample/mod:relay/enum:Outcome/variant:Found");
        assert_eq!(variant.node.kind, SymbolKind::EnumVariant);
        assert_eq!(variant.node.shape.payload.as_deref(), Some("(ReadSource)"));

        // A method and its named parameter, which rust-analyzer reports as a
        // `local` symbol rather than a descriptor.
        let method = candidate(
            &outcome,
            "rust::pkg:sample/mod:relay/other:impl/tparam:ReadSource/method:read",
        );
        assert_eq!(method.node.kind, SymbolKind::Method);
        assert_eq!(method.node.shape.return_type.as_deref(), Some("Outcome"));
        assert_eq!(method.node.shape.arity, Some(1));

        let parameter = candidate(
            &outcome,
            "rust::pkg:sample/mod:relay/other:impl/tparam:ReadSource/method:read/param:limit",
        );
        assert_eq!(parameter.node.kind, SymbolKind::Parameter);
        assert_eq!(parameter.node.shape.declared_type.as_deref(), Some("u32"));
        assert_eq!(parameter.node.position_within_parent, Some(1));
        assert_eq!(parameter.node.parent_key.as_ref().unwrap(), &method.node.key);

        // rust-analyzer populates no signature occurrences, so no first-party
        // Rust surface carries type references. Asserted so that a future
        // indexer that starts emitting them is noticed here first.
        assert!(outcome
            .candidates
            .iter()
            .all(|c| c.node.resolved_type_references.is_empty()));
    }

    #[test]
    fn every_key_in_a_real_index_is_unique_and_sorted() {
        let outcome = convert(SAMPLE_INDEX).expect("converts");
        let keys: Vec<&SymbolKey> = outcome.candidates.iter().map(|c| &c.node.key).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
        let unique: BTreeSet<&SymbolKey> = keys.iter().copied().collect();
        assert_eq!(unique.len(), keys.len());
    }
}
