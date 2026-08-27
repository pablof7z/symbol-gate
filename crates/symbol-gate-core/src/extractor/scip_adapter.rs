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
//! separate ordinal spaces. A receiver (`self` / `this`) is the first entry of
//! the value space when the language declares one, but it carries no
//! vocabulary of its own — it names the instance the callable is invoked on,
//! not something a caller supplies — so it is excluded from that space
//! entirely rather than occupying slot 0: it becomes neither a reviewable
//! symbol nor a signed one, and the language's real parameters number
//! contiguously from 0.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use protobuf::Message;
use scip::types::symbol_information::Kind as ScipKind;
use scip::types::{Index, SymbolInformation, SymbolRole};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::extractor::rustdoc;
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

    /// Resolve rust-analyzer's `impl#` indirection into the type being implemented.
    ///
    /// rust-analyzer does not key a method under the type that owns it. It keys
    /// it under the *impl block*, encoded as a `impl#` type descriptor followed
    /// by one type-parameter descriptor naming the implemented type, and for a
    /// trait impl a second one naming the trait:
    ///
    /// ```text
    /// query/impl#[ReadRequest]new().            an inherent method
    /// query/impl#[ReadRequest][Planner]plan().  the same type's trait method
    /// ```
    ///
    /// Collapsing that pair into the type descriptor it already names is
    /// recovery, not invention: the parent it produces
    /// (`query/ReadRequest#`) is a symbol the same index defines, so a method
    /// becomes a child of its actual type.
    ///
    /// The trait of a trait impl becomes the member's disambiguator, because a
    /// type may declare an inherent `plan` and implement a trait's `plan`, and
    /// those are two declarations that must not share one key.
    ///
    /// Returns `None` when the symbol names an impl block itself rather than a
    /// declaration inside one. An impl block declares nothing reviewable, and
    /// collapsing it would render the key of the type it implements.
    ///
    /// When the implemented type is not declared in this repository
    /// (`impl MyTrait for String`), the collapsed parent names a type that has
    /// no node in the surface. That is handled by the ordinary parent rule: the
    /// method keeps its key and reports no `parent_key`.
    pub fn with_impl_collapsed(&self, types: &TypePaths) -> Option<ParsedSymbol> {
        let Some(at) = self.descriptors.iter().position(is_impl_marker) else {
            return Some(self.clone());
        };
        let implemented = self.descriptors.get(at + 1).filter(|d| {
            d.suffix == DescriptorSuffix::TypeParameter
        })?;

        // An impl names the type with its arguments applied — `Category<T>` —
        // while the declaration is `Category`. Keeping the arguments would name
        // a type that is not declared anywhere, so the member would orphan.
        // A type whose name is not a plain identifier after this (`&[PublicKey]`,
        // a foreign type) is left as written: it genuinely has no node here, and
        // the ordinary parent rule reports no parent rather than inventing one.
        let bare = implemented.name.split('<').next().unwrap_or(&implemented.name).trim();
        let mut collapsed = Descriptor {
            name: bare.to_string(),
            suffix: DescriptorSuffix::Type,
            disambiguator: None,
        };
        // A second type parameter in the same position is the implemented trait.
        let mut rest = at + 2;
        let mut implemented_trait = None;
        if let Some(next) = self.descriptors.get(rest) {
            if next.suffix == DescriptorSuffix::TypeParameter {
                implemented_trait = Some(next.name.clone());
                rest += 1;
            }
        }
        collapsed.disambiguator = None;

        // The impl block's own path is not the type's. `impl Publication` may
        // sit in `delivery.rs` while `Publication` is declared at the crate
        // root, and substituting the type's name into the impl's path then
        // names a node that does not exist — leaving the method a root of the
        // tree, judged without the type that gives it meaning.
        let mut descriptors: Vec<Descriptor> = match types.path_of(
            &self.package_name,
            &collapsed.name,
            &self.descriptors[..at],
        ) {
            Some(prefix) => prefix,
            None => self.descriptors[..at].to_vec(),
        };
        descriptors.push(collapsed);

        let mut tail = self.descriptors[rest..].to_vec();
        if tail.is_empty() {
            // The symbol was the impl block itself.
            return None;
        }
        if let Some(name) = implemented_trait {
            let member = &mut tail[0];
            member.disambiguator = Some(match member.disambiguator.take() {
                Some(existing) => format!("{name}/{existing}"),
                None => name,
            });
        }
        descriptors.extend(tail);

        Some(ParsedSymbol { descriptors, ..self.clone() })
    }
}

/// Where each type is actually declared, by package and name.
///
/// Built from the index's own type definitions so an impl block can be
/// collapsed onto the type's real path rather than its own.
#[derive(Debug, Default)]
pub struct TypePaths {
    /// (package, type name) -> the descriptors preceding that type, when unique.
    by_name: BTreeMap<(String, String), Option<Vec<Descriptor>>>,
}

impl TypePaths {
    /// Record every type definition the index reports.
    fn record(&mut self, parsed: &ParsedSymbol) {
        let Some((last, prefix)) = parsed.descriptors.split_last() else {
            return;
        };
        if last.suffix != DescriptorSuffix::Type || is_impl_marker(last) {
            return;
        }
        let key = (parsed.package_name.clone(), last.name.clone());
        match self.by_name.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(Some(prefix.to_vec()));
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                // Two types share a name in one package. Which one an impl means
                // is not decidable from the name, and guessing would attach a
                // method to the wrong type, so neither is used.
                if slot.get().as_deref() != Some(prefix) {
                    slot.insert(None);
                }
            }
        }
    }

    /// The descriptors preceding a type, or `None` when it is unknown or ambiguous.
    fn path_of(
        &self,
        package: &str,
        name: &str,
        fallback: &[Descriptor],
    ) -> Option<Vec<Descriptor>> {
        // A generic impl carries its arguments in the name (`Category<T>`);
        // the declaration does not.
        let bare = name.split('<').next().unwrap_or(name).trim();
        let found = self
            .by_name
            .get(&(package.to_string(), bare.to_string()))?
            .clone()?;
        (found.as_slice() != fallback).then_some(found)
    }
}

/// Whether a descriptor is rust-analyzer's `impl#` block marker.
fn is_impl_marker(descriptor: &Descriptor) -> bool {
    descriptor.suffix == DescriptorSuffix::Type && descriptor.name == "impl"
}

/// Convert a SCIP index file into canonical candidates.
///
/// Equivalent to [`convert_index_at`] with no source root, which leaves the
/// index's own `metadata.project_root` as the only way to reach the source tree.
/// Prefer [`convert_index_at`] wherever the trusted repository root is known.
pub fn convert_index(
    index_bytes: &[u8],
    config: &ExtractorConfig,
    resolved_version: &str,
) -> Result<ExtractorOutcome> {
    convert_index_at(index_bytes, config, resolved_version, None)
}

/// Convert a SCIP index, reading declaration modifiers and manifests from `root`.
///
/// `root` is the repository the index was built from. It is used only to re-read
/// what an indexer expressed in source but dropped from SCIP — see
/// [`SourceAccess`] — and never reaches a canonical node. Passing `None` falls
/// back to the index's `metadata.project_root`, and a hand-constructed index
/// with neither converts without touching the filesystem at all.
pub fn convert_index_at(
    index_bytes: &[u8],
    config: &ExtractorConfig,
    resolved_version: &str,
    root: Option<&Path>,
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
    let source = SourceAccess::new(root, &index.metadata.project_root);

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
    // Every definition occurrence, kept per document so that type references can
    // be attributed to the innermost declaration that spans them.
    let mut spans: BTreeMap<String, Vec<DefinitionSpan>> = BTreeMap::new();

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
            if let (Some(name), Some(body)) = (
                Span::from_range(&occurrence.range),
                Span::from_range(occurrence.enclosing_range.as_slice())
                    .or_else(|| Span::from_range(&occurrence.range)),
            ) {
                spans.entry(path.clone()).or_default().push(DefinitionSpan {
                    owner: Owner::of(&occurrence.symbol, &path),
                    name,
                    body,
                    search: body,
                });
            }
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
    for definitions in spans.values_mut() {
        widen_nameless_spans(definitions);
    }

    // Every type's real declaration path, so an impl block collapses onto the
    // type rather than onto wherever the impl happens to be written.
    let mut type_paths = TypePaths::default();
    for symbol in infos.keys() {
        if let Ok(parsed) = parse_symbol(symbol) {
            if !parsed.is_local {
                type_paths.record(&parsed);
            }
        }
    }

    let resolver = Resolver {
        type_paths: &type_paths,
        infos: &infos,
        external: &external,
        defined: &definitions,
        source: &source,
    };

    // Pass 1: every non-local definition owned by this repository.
    let mut collector = Collector::new(config, language, &source);
    let mut packages: BTreeSet<String> = BTreeSet::new();
    for (symbol, site) in &definitions {
        let raw = parse_symbol(symbol)?;
        if raw.descriptors.is_empty() {
            // A bare package symbol declares nothing reviewable.
            continue;
        }
        let Some(parsed) = raw.with_impl_collapsed(&type_paths) else {
            // The symbol named an impl block, not a declaration inside one.
            continue;
        };
        let kinds = resolver.kind_chain(&parsed, site);
        let Some(key) = parsed.canonical_key(language, &kinds) else {
            return Err(Error::new(
                ErrorCode::ExtractionIncomplete,
                format!("SCIP symbol `{symbol}` yields no canonical key"),
            )
            .with_detail(ErrorDetail::Symbol(symbol.clone())));
        };
        let kind = *kinds.last().expect("descriptor chain is non-empty");
        let descriptor = parsed.descriptors.last().expect("descriptor chain is non-empty");
        if ordinal_space_of_kind(kind) == Some(OrdinalSpace::Value)
            && descriptor_is_receiver(&parsed, &kinds, &infos)
        {
            // Only an indexer that reports the receiver as a real descriptor
            // reaches this — scip-typescript's `this`; rust-analyzer's `self`
            // arrives as a local and is filtered by the same rule in pass 2.
            // A receiver carries no vocabulary of its own — it names the
            // instance the callable is invoked on, not something the caller
            // supplies — so it is neither reviewable nor signed.
            continue;
        }
        if kind == SymbolKind::Other {
            diagnostics.push(format!(
                "SCIP symbol `{symbol}` has no resolvable declaration kind; \
                 recorded as `other` and left to the policy kind filter"
            ));
        }
        if !parsed.package_name.is_empty() && parsed.package_name != "." {
            packages.insert(parsed.package_name.clone());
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
                descriptor_parameter_position(&parsed, &kinds, &infos, space)
                    .or_else(|| sibling_ordinal(&raw, &definitions, space));
        }
        // Capture the parameter section while the raw documentation is still
        // available; the node's summary keeps only the first paragraph.
        //
        // Deliberately not restricted to kinds that look callable: rust-analyzer
        // reports a `const fn` as a constant, and a language may call a callable
        // anything. Only parameters ever receive an entry, so a declaration with
        // no parameter children simply distributes nothing.
        if let Some(info) = info {
            let split = crate::docparams::split(&info.documentation.join("\n"));
            if !split.parameters.is_empty() {
                collector.parameter_docs.insert(key.clone(), split.parameters);
            }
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
                        key.clone(),
                        name,
                        kind,
                        None,
                        Some(info),
                        &parsed,
                        &resolver,
                        site,
                    );
                    node.position_within_parent = Some(position as u32);
                    collector.push_local(id.clone(), node, site)?;
                }
            }
        }

        // An unmatched local is normally a body binding — a `let`, or a closure
        // parameter that rust-analyzer encloses in the containing function — and
        // saying so for each one would make this list depend on implementation
        // bodies. It is only worth reporting when the owner's parameter list
        // could not be read at all, because that is the one case where a real
        // declared parameter may have been lost.
        if slots.names(OrdinalSpace::Value).is_empty() && owner_signature.trim().is_empty() {
            let lost = locals
                .iter()
                .filter(|(id, _)| !used.contains(id))
                .filter(|(id, _)| {
                    local_infos
                        .get(*id)
                        .copied()
                        .and_then(ordinal_space_of)
                        .is_some()
                })
                .count();
            if lost > 0 {
                diagnostics.push(format!(
                    "`{owner}` reports {lost} parameter symbol(s) but no readable parameter \
                     list, so none of them could be given a declared position"
                ));
            }
        }
    }

    // Pass 3: one synthesized node per package this repository declares.
    //
    // A package is a reviewable declaration in its own right — it is the first
    // entry in the spec's reviewable-scope list, and a label binds to a node,
    // not to a key fragment — but no indexer emits a `SymbolInformation` for it.
    let manifests = source.package_summaries(&processed);
    for name in &packages {
        let key = SymbolKey::root(language).child(SymbolKind::Package, name, None);
        let node = CanonicalNode {
            language: language.to_string(),
            key,
            parent_key: None,
            name: name.clone(),
            kind: SymbolKind::Package,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Unspecified,
            summary: manifests.get(name).filter(|d| !d.trim().is_empty()).cloned(),
            extended_documentation: None,
            doc_links: Vec::new(),
            shape: Shape { form: ShapeForm::Container, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
        .normalized();
        collector.push_package(node)?;
    }

    // Pass 4: type references, attributed from the index's own occurrences.
    attach_type_references(&documents, &spans, &resolver, &mut collector, language);
    distribute_parameter_documentation(&mut collector);

    let mut candidates = collector.finish()?;
    sort_candidates(&mut candidates);
    resolve_doc_links(&mut candidates);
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

/// Resolve every candidate's intra-doc links against the other candidates in
/// this same scan.
///
/// Best-effort by name only, matching [`rustdoc::link_lookup_key`]'s last
/// path segment: a link resolves only when exactly one candidate has that
/// name, so an ambiguous or missing match stays [`DocLinkTarget::Unresolved`]
/// rather than guessing. rust-analyzer's SCIP output does not encode
/// intra-doc links as occurrences, so this cannot be done any earlier — it
/// needs the complete candidate set built by every earlier pass.
fn resolve_doc_links(candidates: &mut [SymbolCandidate]) {
    let mut by_name: BTreeMap<&str, Vec<&SymbolKey>> = BTreeMap::new();
    for candidate in candidates.iter() {
        by_name.entry(candidate.node.name.as_str()).or_default().push(&candidate.node.key);
    }
    let index: BTreeMap<String, Vec<SymbolKey>> = by_name
        .into_iter()
        .map(|(name, keys)| (name.to_string(), keys.into_iter().cloned().collect()))
        .collect();

    for candidate in candidates.iter_mut() {
        for link in &mut candidate.node.doc_links {
            let key = rustdoc::link_lookup_key(&link.text);
            if let Some([only]) = index.get(key).map(Vec::as_slice) {
                link.target = crate::symbol::DocLinkTarget::Resolved { symbol_key: only.clone() };
            }
        }
    }
}

/// A constructor's summary, unless the indexer handed it its class's prose.
///
/// scip-typescript attaches the enclosing class's documentation to a
/// constructor — including when the source wrote a different doc comment on the
/// constructor itself. Carrying it would make a summary the source never wrote
/// for this declaration look present, which is exactly what the review gate must
/// not do: a missing summary has to stay visible as missing.
fn own_constructor_summary(
    summary: Option<String>,
    parsed: &ParsedSymbol,
    resolver: &Resolver<'_>,
) -> Option<String> {
    let summary = summary?;
    let owner_index = parsed.descriptors.len().checked_sub(1)?;
    let owner_symbol = render_symbol(parsed, owner_index)?;
    let owner = resolver.info(&owner_symbol)?;
    let inherited = summary_from_documentation(&owner.documentation);
    (inherited.as_deref() != Some(summary.as_str())).then_some(summary)
}

/// The ordinal of a declaration parameter among its same-kind siblings.
///
/// A fallback for an indexer that reports a type parameter as its own symbol but
/// omits the generic list from the owner's declaration text: scip-typescript
/// renders `class Cursor<T>` as `class Cursor`, leaving nothing to match `[T]`
/// against. Declaration order is then the order the sibling descriptors are
/// defined in, which is source order.
fn sibling_ordinal(
    raw: &ParsedSymbol,
    definitions: &BTreeMap<String, DefinitionSite>,
    space: OrdinalSpace,
) -> Option<u32> {
    let owner_index = raw.descriptors.len().checked_sub(1)?;
    let owner = render_symbol(raw, owner_index)?;
    let self_symbol = render_symbol(raw, raw.descriptors.len())?;

    let mut siblings: Vec<(&DefinitionSite, &String)> = definitions
        .iter()
        .filter(|(symbol, _)| {
            symbol.starts_with(&owner)
                && parse_symbol(symbol).ok().is_some_and(|other| {
                    other.descriptors.len() == raw.descriptors.len()
                        && other
                            .descriptors
                            .last()
                            .is_some_and(|d| descriptor_space(d) == Some(space))
                })
        })
        .map(|(symbol, site)| (site, symbol))
        .collect();
    siblings.sort();
    siblings
        .iter()
        .position(|(_, symbol)| *symbol == &self_symbol)
        .map(|position| position as u32)
}

fn descriptor_space(descriptor: &Descriptor) -> Option<OrdinalSpace> {
    match descriptor.suffix {
        DescriptorSuffix::TypeParameter => Some(OrdinalSpace::Generic),
        DescriptorSuffix::Parameter => Some(OrdinalSpace::Value),
        _ => None,
    }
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

/// Join non-fence SCIP documentation chunks into one raw Markdown source, in
/// chunk order, for Rust's richer doc parsing.
///
/// Deliberately not normalized here: the joined text still contains any
/// `# Examples` fenced code verbatim, and normalization would rewrite it
/// before [`rustdoc::parse`] ever sees it.
fn join_documentation_chunks(chunks: &[String]) -> Option<String> {
    let joined: Vec<&str> =
        chunks.iter().filter(|chunk| !is_code_fence(chunk)).map(String::as_str).collect();
    if joined.is_empty() {
        return None;
    }
    let text = joined.join("\n\n");
    (!text.trim().is_empty()).then_some(text)
}

/// The raw Markdown doc source for a Rust symbol's richer doc extraction:
/// whatever the indexer attached, falling back to the same source re-reads
/// [`summary_from_documentation`]'s one-line summary already falls back to.
///
/// Kept as one function so extended documentation and intra-doc links are
/// always derived from exactly the text the one-line summary above them was
/// derived from, never a different re-read of the same symbol.
fn rust_doc_source(
    kind: SymbolKind,
    documentation: &[String],
    site: &DefinitionSite,
    resolver: &Resolver<'_>,
) -> Option<String> {
    if let Some(source) = join_documentation_chunks(documentation) {
        return Some(source);
    }
    if matches!(kind, SymbolKind::Module | SymbolKind::Namespace) && site.line == 0 {
        if let Some(source) = resolver.source.file_doc_block(&site.path) {
            return Some(source);
        }
    }
    if !kind.is_parameter() {
        if let Some(source) = resolver.source.doc_comment_above_block(site) {
            return Some(source);
        }
    }
    None
}

/// Whether an attribute line gates or marks a declaration as test code.
fn attribute_marks_test(line: &str) -> bool {
    let inner = line
        .trim_start_matches("#![")
        .trim_start_matches("#[")
        .trim_end_matches(']')
        .trim();
    // `#[cfg(test)]`, and `test` appearing as a whole predicate inside a
    // composite such as `#[cfg(all(test, feature = "x"))]`.
    if let Some(rest) = inner.strip_prefix("cfg(") {
        return rest
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == "test");
    }
    // `#[test]`, `#[tokio::test]`, `#[rstest]`, and similar harness attributes.
    let name = inner.split('(').next().unwrap_or(inner).trim();
    name == "test" || name.rsplit("::").next() == Some("test") || name.ends_with("_test")
}

/// Whether a repository-relative path holds test code an attribute cannot mark.
///
/// Deliberately narrow. Whole directories — `tests/`, `benches/`, `examples/`,
/// `__tests__/` — are excluded by the signed policy instead, because scope is a
/// reviewable decision: a policy exclusion moves the policy digest and needs a
/// signature, while the same rule buried in a binary would silently change what
/// a repository reviews on upgrade, with nothing in the evidence to show it. It
/// also lets a crate whose `examples/` is its teaching surface opt back in.
///
/// What stays here is what a glob cannot express: a file whose test-ness is
/// declared in another file. A Rust `#[cfg(test)] mod tests;` puts the attribute
/// in the parent while the body lives in a sibling `tests.rs`, so nothing at
/// that path says it is test code.
fn path_is_test(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    let Some(file) = segments.last() else {
        return false;
    };
    if [".test.ts", ".test.tsx", ".test.js", ".spec.ts", ".spec.tsx", ".spec.js"]
        .iter()
        .any(|suffix| file.ends_with(suffix))
    {
        return true;
    }
    // A Rust `#[cfg(test)] mod tests;` whose body is a sibling file: the
    // attribute sits on the declaration in the parent, but the indexer reports
    // the module at the top of `tests.rs`, where nothing marks it.
    let stem = file.rsplit_once('.').map_or(*file, |(stem, _)| stem);
    matches!(stem, "tests" | "test")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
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
// Source access
// ---------------------------------------------------------------------------

/// Read-only access to the source tree the index was built from.
///
/// Three things the spec requires are expressed in source but dropped by
/// `scip-typescript` before it reaches SCIP: a member's `private` / `public`
/// modifier, the difference between `const` and `let` at module scope, and a
/// file's leading TSDoc block. `SymbolInformation.documentation` renders each of
/// those as TypeScript *hover* text (`(property) lastPlan: RelaySet`), which is
/// the resolved type and nothing else. `Document.text` would carry the source,
/// but neither first-party indexer populates it — measured at 0 bytes across all
/// 14 fixture documents for both.
///
/// So the declaration line is re-read from the file the index names. Only the
/// text *preceding* a declaration's own name is consulted, never a body, and
/// only a manifest's `description` is read from a manifest. No path ever reaches
/// a canonical node; a path is inspection metadata at most.
///
/// The root is supplied by the caller ([`convert_index_at`]) and otherwise falls
/// back to the index's own `metadata.project_root`. With neither — a
/// hand-constructed index in a test — every method here reports nothing and
/// conversion stays hermetic.
#[derive(Debug, Default)]
struct SourceAccess {
    root: Option<PathBuf>,
    files: std::cell::RefCell<BTreeMap<String, Option<Vec<String>>>>,
}

impl SourceAccess {
    fn new(explicit: Option<&Path>, project_root: &str) -> Self {
        let root = explicit
            .map(Path::to_path_buf)
            .or_else(|| project_root_path(project_root))
            .filter(|root| root.is_dir());
        Self { root, files: std::cell::RefCell::new(BTreeMap::new()) }
    }

    /// Resolve a document-relative path inside the root, rejecting escapes.
    fn resolve(&self, relative: &str) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        let candidate = Path::new(relative);
        // A `..` or a rooted component would read outside the indexed tree.
        if candidate.components().any(|c| !matches!(c, Component::Normal(_))) {
            return None;
        }
        Some(root.join(candidate))
    }

    /// The lines of one indexed document, read at most once.
    fn lines(&self, relative: &str) -> Option<Vec<String>> {
        if let Some(cached) = self.files.borrow().get(relative) {
            return cached.clone();
        }
        let loaded = self
            .resolve(relative)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| {
                crate::canonical::normalize_text(&text)
                    .split('\n')
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            });
        self.files.borrow_mut().insert(relative.to_string(), loaded.clone());
        loaded
    }

    /// The text on a declaration's own line, before the declared name starts.
    ///
    /// This is where a language writes its modifiers: `private`, `readonly`,
    /// `export const`, `pub(crate)`. Never includes anything after the name, so
    /// no body and no initializer can reach it.
    fn declaration_prefix(&self, site: &DefinitionSite) -> Option<String> {
        let lines = self.lines(&site.path)?;
        let line = lines.get(site.line as usize)?;
        let cut = line
            .char_indices()
            .nth(site.column as usize)
            .map(|(at, _)| at)
            .unwrap_or(line.len());
        Some(line[..cut].to_string())
    }

    /// Whether a declaration is test code, read from the source itself.
    ///
    /// Detects the real language construct rather than guessing from a name: a
    /// module named `tests` that ships in the binary is production vocabulary,
    /// and a test module named something else is still a test. Recognized:
    /// `#[cfg(test)]` and `#[cfg(all(test, …))]` gating a declaration, and
    /// `#[test]` / `#[tokio::test]` / any `…::test` attribute on a function.
    /// Attributes stack, so the scan walks up over other attributes and doc
    /// comments and stops at the first line that is neither.
    fn is_test_declaration(&self, site: &DefinitionSite) -> bool {
        let Some(lines) = self.lines(&site.path) else {
            return false;
        };
        let mut index = site.line as usize;
        while let Some(previous) = index.checked_sub(1) {
            let line = match lines.get(previous) {
                Some(line) => line.trim(),
                None => return false,
            };
            if line.starts_with("#[") || line.starts_with("#![") {
                if attribute_marks_test(line) {
                    return true;
                }
                index = previous;
                continue;
            }
            // Doc comments and blank lines sit between attributes and the
            // declaration; anything else ends the attribute block.
            if line.is_empty() || line.starts_with("///") || line.starts_with("//!") {
                index = previous;
                continue;
            }
            return false;
        }
        false
    }

    /// The first prose paragraph of a file's leading documentation comment.
    ///
    /// Recognizes the two forms a module-level doc takes in the languages the
    /// presets cover: a `/** … */` block at the head of the file (TSDoc/JSDoc)
    /// and a run of `//!` inner-doc lines (Rust). Anything else — a licence
    /// header in `//` comments, code — yields nothing rather than a guess.
    fn file_summary(&self, relative: &str) -> Option<String> {
        let lines = self.file_doc_lines(relative)?;
        let first_paragraph: Vec<&str> =
            lines.iter().map(String::as_str).take_while(|l| !l.is_empty()).collect();
        let summary = crate::canonical::normalize_one_line(&first_paragraph.join(" "));
        (!summary.is_empty()).then_some(summary)
    }

    /// The raw lines of a file's leading documentation comment, in source
    /// order, with interior blank lines preserved as paragraph separators and
    /// leading/trailing blank entries trimmed away.
    ///
    /// Shared by [`Self::file_summary`] (which keeps only the first paragraph
    /// and collapses it to one line) and [`Self::file_doc_block`] (which
    /// joins every line as a Markdown block for Rust's richer doc extraction),
    /// so both read the exact same comment.
    fn file_doc_lines(&self, relative: &str) -> Option<Vec<String>> {
        let lines = self.lines(relative)?;
        let mut prose: Vec<String> = Vec::new();
        let mut iter = lines.iter().skip_while(|line| line.trim().is_empty());

        let first = iter.next()?;
        let first = first.trim();
        if let Some(rest) = first.strip_prefix("/**") {
            if first.starts_with("/***") {
                return None;
            }
            let mut body = vec![rest.to_string()];
            if !rest.contains("*/") {
                for line in iter {
                    body.push(line.to_string());
                    if line.contains("*/") {
                        break;
                    }
                }
            }
            for line in body {
                let line = line.split("*/").next().unwrap_or("").trim();
                let line = line.strip_prefix('*').unwrap_or(line).trim();
                prose.push(line.to_string());
            }
        } else if let Some(rest) = first.strip_prefix("//!") {
            prose.push(rest.trim().to_string());
            for line in iter {
                match line.trim().strip_prefix("//!") {
                    Some(rest) => prose.push(rest.trim().to_string()),
                    None => break,
                }
            }
        } else {
            return None;
        }

        while prose.first().is_some_and(|l| l.is_empty()) {
            prose.remove(0);
        }
        while prose.last().is_some_and(|l| l.is_empty()) {
            prose.pop();
        }
        (!prose.is_empty()).then_some(prose)
    }

    /// A file's leading documentation comment as a Markdown block, preserving
    /// paragraph breaks, for Rust's richer doc extraction (extended
    /// documentation, intra-doc links).
    fn file_doc_block(&self, relative: &str) -> Option<String> {
        let lines = self.file_doc_lines(relative)?;
        let text = lines.join("\n");
        (!text.trim().is_empty()).then_some(text)
    }

    /// The documentation comment written directly above a declaration.
    ///
    /// Recovers a summary the source wrote but the indexer did not forward —
    /// scip-typescript replaces a constructor's own doc comment with its
    /// class's, and attaches nothing at all to a module. Only true doc-comment
    /// markers count (`///`, `//!`, `/** … */`); a plain `//` remark and a
    /// licence header are not documentation and are never promoted to a summary.
    fn doc_comment_above(&self, site: &DefinitionSite) -> Option<String> {
        let lines = self.doc_comment_above_lines(site)?;
        let first_paragraph: Vec<&str> =
            lines.iter().map(String::as_str).take_while(|l| !l.is_empty()).collect();
        let summary = crate::canonical::normalize_one_line(&first_paragraph.join(" "));
        (!summary.is_empty()).then_some(summary)
    }

    /// The raw lines of the doc comment written directly above a declaration,
    /// in source order, with interior blank lines preserved as paragraph
    /// separators and leading/trailing blank entries trimmed away.
    ///
    /// Shared by [`Self::doc_comment_above`] (which keeps only the first
    /// paragraph and collapses it to one line) and
    /// [`Self::doc_comment_above_block`] (which joins every line as a
    /// Markdown block for Rust's richer doc extraction), so both read the
    /// exact same comment.
    fn doc_comment_above_lines(&self, site: &DefinitionSite) -> Option<Vec<String>> {
        let lines = self.lines(&site.path)?;
        let mut at = site.line as usize;
        let mut collected: Vec<String>;

        // A block comment closing on the line above opens the search.
        let mut index = at.checked_sub(1)?;
        let previous = lines.get(index)?.trim();
        if previous.ends_with("*/") {
            let mut block: Vec<String> = Vec::new();
            loop {
                let line = lines.get(index)?.trim().to_string();
                let opens = line.starts_with("/**");
                block.push(line);
                if opens {
                    break;
                }
                index = index.checked_sub(1)?;
            }
            block.reverse();
            if !block.first().is_some_and(|line| line.starts_with("/**")) {
                return None;
            }
            collected = Vec::new();
            for line in block {
                let line = line.trim_start_matches("/**").trim();
                let line = line.split("*/").next().unwrap_or("").trim();
                let line = line.strip_prefix('*').unwrap_or(line).trim();
                collected.push(line.to_string());
            }
        } else {
            // Otherwise a run of line doc comments immediately above.
            let mut run: Vec<String> = Vec::new();
            while at > 0 {
                let line = lines.get(at - 1)?.trim();
                let body = line
                    .strip_prefix("///")
                    .or_else(|| line.strip_prefix("//!"))
                    .map(str::trim);
                match body {
                    Some(body) => {
                        run.push(body.to_string());
                        at -= 1;
                    }
                    None => break,
                }
            }
            run.reverse();
            collected = run;
        }

        while collected.first().is_some_and(|l| l.is_empty()) {
            collected.remove(0);
        }
        while collected.last().is_some_and(|l| l.is_empty()) {
            collected.pop();
        }
        (!collected.is_empty()).then_some(collected)
    }

    /// The doc comment written directly above a declaration, as a Markdown
    /// block preserving paragraph breaks, for Rust's richer doc extraction.
    fn doc_comment_above_block(&self, site: &DefinitionSite) -> Option<String> {
        let collected = self.doc_comment_above_lines(site)?;
        let text = collected.join("\n");
        (!text.trim().is_empty()).then_some(text)
    }

    /// Package name to manifest description, for every package the index defines.
    ///
    /// Walks up from each indexed document to the root looking for the manifest
    /// that owns it. Only `name` and `description` are read.
    fn package_summaries(&self, documents: &BTreeSet<String>) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Some(root) = self.root.as_ref() else {
            return out;
        };
        let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
        for document in documents {
            let Some(path) = self.resolve(document) else {
                continue;
            };
            let mut dir = path.parent().map(Path::to_path_buf);
            while let Some(current) = dir {
                if !current.starts_with(root) || !visited.insert(current.clone()) {
                    break;
                }
                if let Some((name, description)) = read_manifest(&current) {
                    out.entry(name).or_insert(description);
                    break;
                }
                if current == *root {
                    break;
                }
                dir = current.parent().map(Path::to_path_buf);
            }
        }
        out
    }
}

/// Decode a `file://` project root into a filesystem path.
fn project_root_path(raw: &str) -> Option<PathBuf> {
    let rest = raw.strip_prefix("file://")?;
    // `file:///path` — an empty authority, then an absolute path.
    let rest = rest.strip_prefix('/').map(|r| format!("/{r}")).unwrap_or_else(|| rest.to_string());
    Some(PathBuf::from(percent_decode(&rest)))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The declared name and description of the package a directory manifests.
fn read_manifest(dir: &Path) -> Option<(String, String)> {
    if let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) {
        if let Ok(value) = toml::from_str::<toml::Value>(&text) {
            let package = value.get("package")?;
            let name = package.get("name")?.as_str()?.to_string();
            let description = package
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or_default()
                .to_string();
            return Some((name, description));
        }
    }
    if let Ok(text) = std::fs::read_to_string(dir.join("package.json")) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            let name = value.get("name")?.as_str()?.to_string();
            let description = value
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or_default()
                .to_string();
            return Some((name, description));
        }
    }
    None
}

/// Visibility a declaration's own line states, where the language states it.
///
/// Applied only when the indexer's declaration text said nothing. The defaults
/// are language rules, not guesses: a TypeScript class member with no modifier
/// is public, and a module-scope declaration is reachable only through `export`.
fn visibility_from_prefix(prefix: &str, inside_type: bool, language: &str) -> Visibility {
    let tokens: Vec<&str> = prefix.split_whitespace().collect();
    for token in &tokens {
        match *token {
            "private" | "#private" => return Visibility::Private,
            "protected" => return Visibility::Protected,
            "public" | "export" => return Visibility::Public,
            _ => {}
        }
    }
    if inside_type {
        // The default a member takes when it states nothing is a language rule
        // and the two languages disagree. A TypeScript class member with no
        // modifier is public; a Rust field or associated item without `pub` is
        // private, and calling it public tells a reviewer something false about
        // the API in the one place a tool exists to be truthful about it.
        match language {
            "rust" => Visibility::Private,
            _ => Visibility::Public,
        }
    } else if tokens.is_empty() {
        Visibility::Unspecified
    } else {
        Visibility::Module
    }
}

/// The binding keyword a declaration's own line uses, when it uses one.
fn binding_keyword(prefix: &str) -> Option<&'static str> {
    let mut found = None;
    for token in prefix.split_whitespace() {
        found = match token {
            "const" => Some("const"),
            "let" => Some("let"),
            "var" => Some("var"),
            "static" => Some("static"),
            "readonly" => found,
            _ => found,
        };
    }
    found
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
    /// Where each type is declared, for collapsing an impl onto it.
    type_paths: &'a TypePaths,
    infos: &'a BTreeMap<String, &'a SymbolInformation>,
    external: &'a BTreeMap<String, &'a SymbolInformation>,
    /// Symbols this index reports a definition for.
    defined: &'a BTreeMap<String, DefinitionSite>,
    /// The source tree, where a declaration's own line can still be read.
    source: &'a SourceAccess,
}

impl<'a> Resolver<'a> {
    fn info(&self, symbol: &str) -> Option<&'a SymbolInformation> {
        self.infos.get(symbol).or_else(|| self.external.get(symbol)).copied()
    }

    /// The kind of each descriptor in a chain, outermost first.
    ///
    /// Ancestors are resolved by re-rendering their own symbol string, so a
    /// parent node and its child always agree on the parent's key segment.
    fn kind_chain(&self, parsed: &ParsedSymbol, site: &DefinitionSite) -> Vec<SymbolKind> {
        self.chain(parsed, Some(site))
    }

    /// The kind chain of a symbol this index does not report a definition for.
    fn kind_chain_unlocated(&self, parsed: &ParsedSymbol) -> Vec<SymbolKind> {
        self.chain(parsed, None)
    }

    fn chain(&self, parsed: &ParsedSymbol, site: Option<&DefinitionSite>) -> Vec<SymbolKind> {
        let last = parsed.descriptors.len();
        let mut out = Vec::with_capacity(last);
        for end in 1..=last {
            let prefix = render_symbol(parsed, end);
            let descriptor = &parsed.descriptors[end - 1];
            let innermost = end == last;
            out.push(self.resolve(
                prefix.as_deref(),
                descriptor,
                innermost,
                if innermost { site } else { None },
            ));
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
    fn resolve(
        &self,
        symbol: Option<&str>,
        descriptor: &Descriptor,
        innermost: bool,
        site: Option<&DefinitionSite>,
    ) -> SymbolKind {
        let info = symbol
            .filter(|s| innermost || self.defined.contains_key(*s))
            .and_then(|s| self.info(s));
        let mut kind = None;
        if let Some(info) = info {
            kind = kind_from_scip_kind(info.kind.enum_value_or_default())
                .or_else(|| kind_from_declaration_text(&declaration_text(info), descriptor));
        }
        // scip-typescript renders `export const X` as `var X`, losing the
        // distinction the language draws. The declaration's own line still has
        // it, so a binding keyword there settles a data member's kind.
        if let Some(site) = site {
            if matches!(kind, None | Some(SymbolKind::Static) | Some(SymbolKind::Constant)) {
                if let Some(prefix) = self.source.declaration_prefix(site) {
                    kind = match binding_keyword(&prefix) {
                        Some("const") => Some(SymbolKind::Constant),
                        Some("let") | Some("var") => Some(SymbolKind::Static),
                        Some("static") => Some(SymbolKind::Static),
                        _ => kind,
                    };
                }
            }
        }
        match kind {
            Some(kind) => refine(kind, &descriptor.name),
            None => kind_from_suffix(descriptor.suffix, &descriptor.name),
        }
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

    // The indexer's own declaration text is authoritative where it keeps the
    // modifier; only when it says nothing is the declaration's line re-read.
    let mut visibility = signature.visibility(info.and_then(signature_language));
    if visibility == Visibility::Unspecified && declares_visibility(kind) {
        if let Some(prefix) = resolver.source.declaration_prefix(site) {
            let inside_type = parsed
                .descriptors
                .len()
                .checked_sub(2)
                .and_then(|at| parsed.descriptors.get(at))
                .is_some_and(|d| d.suffix == DescriptorSuffix::Type);
            visibility = visibility_from_prefix(&prefix, inside_type, language);
        }
    }
    // A trait implementation's member takes the trait's visibility, and the
    // language gives it no syntax of its own; reading the bare `fn` as private
    // would report a restriction the declaration does not make.
    if disambiguator.is_some() && visibility == Visibility::Private {
        visibility = Visibility::Unspecified;
    }

    let mut summary = summary_from_documentation(documentation);
    if kind == SymbolKind::Constructor {
        summary = own_constructor_summary(summary, parsed, resolver);
    }
    // A module's documentation is its file's leading doc comment, which
    // scip-typescript does not attach. Modules are context-bearing, so a missing
    // one would make every new module unapprovable on prose the source has.
    if summary.is_none()
        && matches!(kind, SymbolKind::Module | SymbolKind::Namespace)
        && site.line == 0
    {
        summary = resolver.source.file_summary(&site.path);
    }
    // Any other declaration the indexer left undocumented may still have been
    // documented in source. Reading it back keeps summaries source-owned; a
    // declaration the source really did leave bare still reports none, so a
    // missing summary stays visible as missing.
    if summary.is_none() && !kind.is_parameter() {
        summary = resolver.source.doc_comment_above(site);
    }

    // Extended documentation and intra-doc links are a Rust-only enrichment of
    // the same doc text: other SCIP-backed presets keep today's one-line
    // summary and nothing more.
    let (extended_documentation, doc_links) = if language == "rust" {
        match rust_doc_source(kind, documentation, site, resolver) {
            Some(source) => {
                let parsed_doc = rustdoc::parse(&source);
                (parsed_doc.extended_documentation, parsed_doc.doc_links)
            }
            None => (None, Vec::new()),
        }
    } else {
        (None, Vec::new())
    };

    // Relationship- and occurrence-derived references need the complete node
    // set to resolve their targets, so they are attached in a later pass.
    let references = info
        .map(|info| signature_references(info, resolver, &signature, language))
        .unwrap_or_default();

    CanonicalNode {
        language: language.to_string(),
        key,
        parent_key: None,
        name,
        kind,
        disambiguator,
        position_within_parent: position,
        visibility,
        summary,
        extended_documentation,
        doc_links,
        shape: signature.shape(kind),
        resolved_type_references: references,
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
/// Whether a declaration of this kind can state a visibility of its own.
///
/// A parameter, a generic parameter, and an enum variant take the visibility of
/// what declares them; scanning their line would only pick up their owner's
/// modifiers and report a restriction the declaration never makes.
fn declares_visibility(kind: SymbolKind) -> bool {
    !matches!(
        kind,
        SymbolKind::Parameter
            | SymbolKind::TypeParameter
            | SymbolKind::LifetimeParameter
            | SymbolKind::EnumVariant
            | SymbolKind::Local
            | SymbolKind::Other
    )
}

fn positional_member_index(kind: SymbolKind, name: &str) -> Option<u32> {
    if matches!(kind, SymbolKind::Field | SymbolKind::Property | SymbolKind::EnumVariant) {
        return name.parse::<u32>().ok();
    }
    None
}

/// The parsed parameter slots of a descriptor's own enclosing declaration.
///
/// `None` when the descriptor has no owner (it is top-level) or the owner's
/// declaration text could not be found — the same conditions that leave
/// [`descriptor_parameter_position`] and [`descriptor_is_receiver`] unable to
/// say anything about the descriptor's position.
fn owner_parameter_slots(
    parsed: &ParsedSymbol,
    kinds: &[SymbolKind],
    infos: &BTreeMap<String, &SymbolInformation>,
) -> Option<ParameterSlots> {
    let owner_index = parsed.descriptors.len().checked_sub(2)?;
    let owner_symbol = render_symbol(parsed, owner_index + 1)?;
    let owner_info = infos.get(&owner_symbol).copied()?;
    Some(ParameterSlots::parse(&declaration_text(owner_info), kinds[owner_index]))
}

/// The declared slot of a parameter an indexer reports as its own descriptor.
///
/// The enclosing declaration's parsed parameter list is the authority, so the
/// ordinal follows the source declaration rather than the indexer's emission
/// order. A receiver never has a position here: [`ParameterSlots`] excludes
/// it from the value space entirely, so looking it up by name finds nothing.
fn descriptor_parameter_position(
    parsed: &ParsedSymbol,
    kinds: &[SymbolKind],
    infos: &BTreeMap<String, &SymbolInformation>,
    space: OrdinalSpace,
) -> Option<u32> {
    let owner_index = parsed.descriptors.len().checked_sub(2)?;
    let slots = owner_parameter_slots(parsed, kinds, infos)?;
    let wanted = &parsed.descriptors[owner_index + 1].name;
    slots
        .names(space)
        .iter()
        .position(|names| names.iter().any(|n| n == wanted))
        .map(|position| position as u32)
}

/// Whether a descriptor names its own callable's receiver (`self` / `this`)
/// rather than a declared parameter.
///
/// Only an indexer that reports the receiver as a real descriptor — as
/// scip-typescript does for `this` — ever reaches this check; rust-analyzer
/// reports `self` as a `local`, which pass 2 filters separately by the same
/// [`ParameterSlots`] rule.
fn descriptor_is_receiver(
    parsed: &ParsedSymbol,
    kinds: &[SymbolKind],
    infos: &BTreeMap<String, &SymbolInformation>,
) -> bool {
    let Some(owner_index) = parsed.descriptors.len().checked_sub(2) else {
        return false;
    };
    let Some(slots) = owner_parameter_slots(parsed, kinds, infos) else {
        return false;
    };
    slots.receiver_name() == Some(parsed.descriptors[owner_index + 1].name.as_str())
}

/// Which ordinal space a parameter occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrdinalSpace {
    /// Value parameters. A leading `self` / `this` receiver is not a member
    /// of this space — see [`ParameterSlots`].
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
    /// Source access, for deciding whether a declaration is test code.
    source: &'a SourceAccess,
    /// Parameter descriptions a callable's doc comment carried, by callable key.
    ///
    /// Captured while the raw documentation is still in hand: by the time a node
    /// exists, its summary is only the first paragraph and the parameter section
    /// has already been discarded.
    parameter_docs: BTreeMap<SymbolKey, BTreeMap<String, String>>,
    by_key: BTreeMap<SymbolKey, (String, SymbolCandidate)>,
    key_by_owner: BTreeMap<Owner, SymbolKey>,
    kind_by_symbol: BTreeMap<String, SymbolKind>,
}

impl<'a> Collector<'a> {
    fn new(config: &'a ExtractorConfig, language: &'a str, source: &'a SourceAccess) -> Self {
        Self {
            config,
            language,
            source,
            parameter_docs: BTreeMap::new(),
            by_key: BTreeMap::new(),
            key_by_owner: BTreeMap::new(),
            kind_by_symbol: BTreeMap::new(),
        }
    }

    fn key_of(&self, symbol: &str) -> Option<SymbolKey> {
        self.key_of_owner(&Owner::Global(symbol.to_string()))
    }

    fn key_of_owner(&self, owner: &Owner) -> Option<SymbolKey> {
        self.key_by_owner.get(owner).cloned()
    }

    fn kind_of(&self, symbol: &str) -> Option<SymbolKind> {
        self.kind_by_symbol.get(symbol).copied()
    }

    /// The normalized shape of an already-collected declaration.
    fn shape_of(&self, owner: &Owner) -> Option<&Shape> {
        let key = self.key_by_owner.get(owner)?;
        self.by_key.get(key).map(|(_, candidate)| &candidate.node.shape)
    }

    fn name_of_owner(&self, owner: &Owner) -> Option<String> {
        let key = self.key_by_owner.get(owner)?;
        self.by_key.get(key).map(|(_, candidate)| candidate.node.name.clone())
    }

    /// Attach one type reference to an already-collected declaration.
    fn add_reference(&mut self, owner: &Owner, reference: TypeReference) {
        let Some(key) = self.key_by_owner.get(owner).cloned() else {
            return;
        };
        if let Some((_, candidate)) = self.by_key.get_mut(&key) {
            candidate.node.resolved_type_references.push(reference);
        }
    }

    fn push(&mut self, symbol: String, node: CanonicalNode, site: &DefinitionSite) -> Result<()> {
        let owner = Owner::Global(symbol.clone());
        self.kind_by_symbol.insert(symbol, node.kind);
        self.insert(owner, node, Some(site))
    }

    fn push_local(&mut self, id: LocalId, node: CanonicalNode, site: &DefinitionSite) -> Result<()> {
        self.insert(Owner::Local(id), node, Some(site))
    }

    /// Add a synthesized package node, which no occurrence defines.
    fn push_package(&mut self, node: CanonicalNode) -> Result<()> {
        let owner = Owner::Global(format!("package {}", node.name));
        self.insert(owner, node, None)
    }

    fn insert(
        &mut self,
        owner: Owner,
        node: CanonicalNode,
        site: Option<&DefinitionSite>,
    ) -> Result<()> {
        let key = node.key.clone();
        let label = owner.label();
        // Test code is decided here, from the source and the path, so the
        // policy filter downstream never has to guess from a name.
        let is_test = site.is_some_and(|site| {
            path_is_test(&site.path) || self.source.is_test_declaration(site)
        });
        let candidate =
            SymbolCandidate { node, location: site.map(DefinitionSite::location), is_test };
        match self.by_key.get(&key) {
            Some((existing, _)) if existing != &label => {
                // Two declarations sharing a key would silently merge into one
                // reviewable item, hiding whichever lost the tie.
                return Err(Error::new(
                    ErrorCode::ExtractionIncomplete,
                    format!(
                        "extractor `{}` produced two distinct SCIP symbols for canonical key \
                         `{key}`: `{existing}` and `{label}`",
                        self.config.id
                    ),
                )
                .with_detail(ErrorDetail::Symbol(key.to_string()))
                .with_detail(ErrorDetail::Symbol(existing.clone()))
                .with_detail(ErrorDetail::Symbol(label)));
            }
            // The same symbol reported by two documents is a duplicate, not a
            // collision; the lower definition site already won upstream.
            Some(_) => return Ok(()),
            None => {}
        }
        self.key_by_owner.insert(owner, key.clone());
        self.by_key.insert(key, (label, candidate));
        Ok(())
    }

    /// Attach parent keys, but only to parents that exist as real symbols.
    ///
    /// The immediate parent is not always one of them. A trait implemented for a
    /// foreign type — `impl IntoContactAuthors for &'a Vec<PublicKey>` — collapses
    /// to a parent segment naming a type no node in this repository declares, and
    /// the module and package above it are declared here. Reporting no parent at
    /// all would throw away hierarchy the key already records, so the nearest
    /// ancestor that does exist wins.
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
                    .and_then(|parent| crate::scan::nearest_surviving(&parent, &present));
                // References accumulated across passes are sorted and
                // deduplicated exactly once, here.
                candidate.node = candidate.node.normalized();
                candidate
            })
            .collect())
    }
}

impl Owner {
    /// A display form unique across the index, for diagnostics and collisions.
    fn label(&self) -> String {
        match self {
            Owner::Global(symbol) => symbol.clone(),
            Owner::Local(id) => id.qualified(),
        }
    }
}

// ---------------------------------------------------------------------------
// Type references
// ---------------------------------------------------------------------------

/// A zero-based source position, ordered the way a reader scans a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    line: u32,
    column: u32,
}

/// A source range, used only to attribute occurrences; never canonical content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    start: Position,
    end: Position,
}

impl Span {
    /// Decode SCIP's packed range, which omits the end line when it equals the start.
    fn from_range(range: &[i32]) -> Option<Span> {
        let (start_line, start_char, end_line, end_char) = match range.len() {
            3 => (range[0], range[1], range[0], range[2]),
            n if n >= 4 => (range[0], range[1], range[2], range[3]),
            _ => return None,
        };
        if start_line < 0 || start_char < 0 || end_line < 0 || end_char < 0 {
            return None;
        }
        Some(Span {
            start: Position { line: start_line as u32, column: start_char as u32 },
            end: Position { line: end_line as u32, column: end_char as u32 },
        })
    }

    fn contains(&self, at: Position) -> bool {
        at >= self.start && at < self.end
    }

    /// A comparable extent, so the innermost of two nested spans can be chosen.
    fn extent(&self) -> (u32, u32) {
        (self.end.line.saturating_sub(self.start.line), self.end.column)
    }
}

/// Which declaration a definition occurrence belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Global(String),
    Local(LocalId),
}

/// One declaration's footprint in a document.
#[derive(Debug, Clone)]
struct DefinitionSpan {
    owner: Owner,
    /// The declared name's own range.
    name: Span,
    /// The declaration's full extent, or the name again when the indexer omits it.
    body: Span,
    /// The region searched for this declaration's type occurrences.
    ///
    /// Usually [`Self::body`]. A declaration the indexer gives no extent — every
    /// rust-analyzer parameter, every scip-typescript class member — would
    /// otherwise span only its own name, and the type written right after that
    /// name would fall outside it. Such a declaration searches its enclosing
    /// declaration's extent instead, and the shape filter keeps it from claiming
    /// anything the declaration does not itself name.
    search: Span,
}

/// Give every declaration that has no extent of its own its parent's.
fn widen_nameless_spans(definitions: &mut [DefinitionSpan]) {
    let extents: Vec<(Span, Span)> =
        definitions.iter().map(|d| (d.name, d.body)).collect();
    for (index, definition) in definitions.iter_mut().enumerate() {
        if definition.body != definition.name {
            continue;
        }
        let mut best: Option<Span> = None;
        for (other, (name, body)) in extents.iter().enumerate() {
            if other == index || body == name || !body.contains(definition.name.start) {
                continue;
            }
            if best.is_none_or_smaller(body) {
                best = Some(*body);
            }
        }
        if let Some(enclosing) = best {
            definition.search = enclosing;
        }
    }
}

/// Whether a candidate enclosing span is tighter than the one already chosen.
trait TighterThan {
    fn is_none_or_smaller(&self, candidate: &Span) -> bool;
}

impl TighterThan for Option<Span> {
    fn is_none_or_smaller(&self, candidate: &Span) -> bool {
        match self {
            None => true,
            Some(current) => candidate.extent() < current.extent(),
        }
    }
}

/// Attribute every resolvable occurrence in the index to the declaration it types.
///
/// # Why the index's occurrences and not `signature_documentation`
///
/// The SCIP field built for this — `Signature.occurrences` — is empty in both
/// first-party presets: rust-analyzer emits a signature with zero occurrences,
/// and scip-typescript emits no `Signature` message at all. Taking type
/// references only from there yields none for Rust, which leaves the spec's
/// "a parameter type refers to a known symbol" and the whole navigable-surface
/// requirement unmet for the language V1 exists to prove.
///
/// Every `Document` does carry fully resolved `occurrences`, and a definition
/// occurrence carries an `enclosing_range` giving that declaration's extent.
/// Those are the same resolutions the indexer would have put in a signature.
///
/// # Why an occurrence inside a declaration is not automatically its reference
///
/// A declaration's extent includes its body, and the body's occurrences are not
/// part of what it declares — `Math.min` and `this.limit` inside a method are
/// implementation, and folding them in would make a method's canonical content
/// change whenever its body changed. So the filter is the declaration's own
/// normalized [`Shape`]: an occurrence counts only when the declaration's
/// declared type, return type, payload, or bounds names it. A body reference
/// either restates a type the shape already names — and deduplicates away — or
/// is dropped.
///
/// # Attribution
///
/// Among the declarations whose extent spans an occurrence and whose shape names
/// it, the winner is the one declared *nearest before* it. That resolves the two
/// cases that matter: a field's type belongs to the field rather than to the
/// struct that contains it, and in `f(a: Foo, b: Foo)` each `Foo` belongs to the
/// parameter it follows.
///
/// # Limits
///
/// The role comes from which part of the shape named the occurrence, so it is
/// exact for a declared type, a return type, and a variant payload. A bound
/// reports [`TypeRefRole::Bound`]; `extends` and `implements` are not
/// distinguished from a bound when they arrive through the signature text,
/// because the shape merges them — a relationship the indexer marks
/// `is_implementation` does report [`TypeRefRole::Implements`].
///
/// The reference text is the target declaration's own name rather than the
/// source spelling of the occurrence, because neither preset populates
/// `Document.text` and the source token is therefore not available at this
/// point.
/// Attach each parameter description to the parameter it names.
///
/// A callable's doc comment is the only place either language lets an author
/// describe a parameter, so without this pass every parameter in a repository
/// is undescribed while the text describing it sits on the parent.
///
/// Not inheritance: a parameter never receives its callable's summary, only the
/// entry naming that parameter. An entry naming something the callable does not
/// declare is dropped rather than matched approximately, because describing the
/// wrong symbol is worse than describing none.
fn distribute_parameter_documentation(collector: &mut Collector<'_>) {
    if collector.parameter_docs.is_empty() {
        return;
    }
    let assignments: Vec<(SymbolKey, String)> = collector
        .by_key
        .iter()
        .filter_map(|(key, (_, candidate))| {
            if !candidate.node.kind.is_parameter() {
                return None;
            }
            // `parent_key` is not populated until the surface is built, so the
            // declaring callable is identified from the key's own ancestry.
            let parent = candidate
                .node
                .parent_key
                .clone()
                .or_else(|| key.parent())?;
            let text = collector.parameter_docs.get(&parent)?.get(&candidate.node.name)?;
            Some((key.clone(), text.clone()))
        })
        .collect();

    for (key, text) in assignments {
        if let Some((_, parameter)) = collector.by_key.get_mut(&key) {
            parameter.node.summary = Some(text);
        }
    }
}

fn attach_type_references(
    documents: &[&scip::types::Document],
    spans: &BTreeMap<String, Vec<DefinitionSpan>>,
    resolver: &Resolver<'_>,
    collector: &mut Collector<'_>,
    language: &str,
) {
    // Contract relationships first: they name a target directly, so an
    // occurrence that would restate one is skipped rather than duplicated under
    // a vaguer role.
    let mut stated: BTreeSet<(Owner, SymbolKey)> = BTreeSet::new();
    for (symbol, info) in resolver.infos {
        let owner = Owner::Global(symbol.clone());
        if collector.key_of_owner(&owner).is_none() {
            continue;
        }
        for reference in relationship_references(info, resolver, collector, language) {
            if let TypeRefTarget::Resolved { symbol_key } = &reference.target {
                stated.insert((owner.clone(), symbol_key.clone()));
            }
            collector.add_reference(&owner, reference);
        }
    }

    for document in documents {
        let path = normalize_relative_path(&document.relative_path);
        let Some(definitions) = spans.get(&path) else {
            continue;
        };
        for occurrence in &document.occurrences {
            if occurrence.symbol_roles & (SymbolRole::Definition as i32) != 0 {
                continue;
            }
            let Some(at) = Span::from_range(&occurrence.range).map(|s| s.start) else {
                continue;
            };
            let referenced = Owner::of(&occurrence.symbol, &path);
            let Some(name) = referenced_name(&occurrence.symbol, &path, collector) else {
                continue;
            };

            // The nearest preceding declaration whose own shape names this type.
            let mut best: Option<(&DefinitionSpan, TypeRefRole)> = None;
            for definition in definitions {
                if definition.owner == referenced || !definition.search.contains(at) {
                    continue;
                }
                if definition.name.start > at {
                    continue;
                }
                let Some(shape) = collector.shape_of(&definition.owner) else {
                    continue;
                };
                let Some(role) = shape_role_for(shape, &name) else {
                    continue;
                };
                // Nearest preceding declaration wins; a tie goes to the tighter
                // search region, so a member beats the type that contains it.
                let better = match &best {
                    None => true,
                    Some((current, _)) => (definition.name.start, current.search.extent())
                        > (current.name.start, definition.search.extent()),
                };
                if better {
                    best = Some((definition, role));
                }
            }

            let Some((definition, role)) = best else {
                continue;
            };
            let target = collector
                .key_of_owner(&referenced)
                .map(|symbol_key| TypeRefTarget::Resolved { symbol_key })
                .unwrap_or_else(|| reference_target(&occurrence.symbol, resolver, language));
            if let TypeRefTarget::Resolved { symbol_key } = &target {
                if stated.contains(&(definition.owner.clone(), symbol_key.clone())) {
                    continue;
                }
            }
            collector.add_reference(
                &definition.owner,
                TypeReference { role, text: name, target },
            );
        }
    }
}

impl Owner {
    fn of(symbol: &str, path: &str) -> Owner {
        if is_local_symbol(symbol) {
            Owner::Local(LocalId::new(path, symbol))
        } else {
            Owner::Global(symbol.to_string())
        }
    }
}

/// The declared name of the symbol an occurrence refers to.
fn referenced_name(symbol: &str, path: &str, collector: &Collector<'_>) -> Option<String> {
    if is_local_symbol(symbol) {
        // A local has no descriptor of its own; its name is the one the adapter
        // recorded when it admitted the local as a declaration parameter. A
        // local it did not admit is a body binding and types nothing.
        return collector.name_of_owner(&Owner::Local(LocalId::new(path, symbol)));
    }
    let parsed = parse_symbol(symbol).ok()?;
    let name = parsed.descriptors.last()?.name.clone();
    (!name.is_empty()).then_some(name)
}

/// Which part of a declaration named this type, if any.
///
/// Checked in declaration order so that a name appearing in two parts reports
/// the more specific one.
fn shape_role_for(shape: &Shape, name: &str) -> Option<TypeRefRole> {
    if shape.declared_type.as_deref().is_some_and(|t| mentions_identifier(t, name)) {
        return Some(TypeRefRole::DeclaredType);
    }
    if shape.return_type.as_deref().is_some_and(|t| mentions_identifier(t, name)) {
        return Some(TypeRefRole::ReturnType);
    }
    if shape.payload.as_deref().is_some_and(|t| mentions_identifier(t, name)) {
        return Some(TypeRefRole::Payload);
    }
    if shape.bounds.iter().any(|b| mentions_identifier(b, name)) {
        return Some(TypeRefRole::Bound);
    }
    None
}

/// Whether `text` contains `name` as a whole identifier rather than a substring.
///
/// `Vec<RelayUrl>` names `Vec` and `RelayUrl`; it does not name `Rel`.
fn mentions_identifier(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let is_part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut from = 0usize;
    while let Some(found) = text[from..].find(name) {
        let at = from + found;
        let before_ok = text[..at].chars().next_back().map_or(true, |c| !is_part(c));
        let after_ok =
            text[at + name.len()..].chars().next().map_or(true, |c| !is_part(c));
        if before_ok && after_ok {
            return true;
        }
        from = at + name.len().max(1);
        if from >= text.len() {
            break;
        }
    }
    false
}

/// Contract relationships the indexer states directly.
///
/// scip-typescript drops the `extends` and `implements` clauses from the hover
/// text it uses as a declaration, so a relationship marked `is_implementation`
/// is the only evidence that a class changed what it implements.
fn relationship_references(
    info: &SymbolInformation,
    resolver: &Resolver<'_>,
    collector: &Collector<'_>,
    language: &str,
) -> Vec<TypeReference> {
    let mut out = Vec::new();
    for relationship in &info.relationships {
        if !relationship.is_implementation {
            continue;
        }
        let owner = Owner::Global(relationship.symbol.clone());
        let target = collector
            .key_of_owner(&owner)
            .map(|symbol_key| TypeRefTarget::Resolved { symbol_key })
            .unwrap_or_else(|| reference_target(&relationship.symbol, resolver, language));
        out.push(TypeReference {
            role: TypeRefRole::Implements,
            text: display_text_for(&relationship.symbol),
            target,
        });
    }
    out
}

/// References an indexer put inside the declaration's own signature message.
///
/// Unused by both first-party presets, which populate no signature occurrences;
/// kept because it is the field SCIP defines for this and indexers such as
/// scip-java do populate it.
fn signature_references(
    info: &SymbolInformation,
    resolver: &Resolver<'_>,
    signature: &Signature,
    language: &str,
) -> Vec<TypeReference> {
    let Some(doc) = info.signature_documentation.as_ref() else {
        return Vec::new();
    };
    let lines: Vec<&str> = doc.text.split('\n').collect();
    let mut out = Vec::new();
    for occurrence in &doc.occurrences {
        if occurrence.symbol_roles & (SymbolRole::Definition as i32) != 0 {
            continue;
        }
        let Some(span) = occurrence_span(&lines, &occurrence.range) else {
            continue;
        };
        let text = doc.text[span.clone()].to_string();
        if text.trim().is_empty() {
            continue;
        }
        out.push(TypeReference {
            role: signature.role_at(span.start),
            text,
            target: reference_target(&occurrence.symbol, resolver, language),
        });
    }
    out
}

/// Resolve one type occurrence to a key, a foreign moniker, or nothing.
///
/// Resolution is deliberately optimistic: any symbol that parses into a
/// canonical key becomes [`TypeRefTarget::Resolved`], including one naming a
/// different package. A sibling package in the same repository *is* a node in
/// the same surface, and the spec requires navigation to reach it. A key that
/// turns out not to be in the final surface — a dependency outside the
/// repository — is downgraded to [`TypeRefTarget::External`] by
/// `scan::build_surface`, which is the only place that knows the full node set.
fn reference_target(
    symbol: &str,
    resolver: &Resolver<'_>,
    language: &str,
) -> TypeRefTarget {
    let Ok(raw) = parse_symbol(symbol) else {
        return TypeRefTarget::Unresolved;
    };
    if raw.is_local || raw.descriptors.is_empty() {
        return TypeRefTarget::Unresolved;
    }
    let Some(parsed) = raw.with_impl_collapsed(&resolver.type_paths) else {
        return TypeRefTarget::Unresolved;
    };
    let kinds = resolver.kind_chain_unlocated(&parsed);
    match parsed.canonical_key(language, &kinds) {
        Some(symbol_key) => TypeRefTarget::Resolved { symbol_key },
        None => TypeRefTarget::External { moniker: symbol.to_string() },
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

/// Whether a raw parameter-list entry declares a method receiver.
///
/// Name-based only; the caller is responsible for checking that the entry is
/// the *first* one in its parameter list; a parameter merely named `self` or
/// `this` in any other position is an ordinary declared parameter.
fn is_receiver(entry: &str) -> bool {
    let name = entry_name(entry);
    matches!(name.as_str(), "self" | "this")
}

/// The declared name of one parameter-list entry.
///
/// A leading `&` is reference syntax, never part of the name, so it is
/// stripped; a lifetime immediately after it — `&'a self`, `&'a mut self`,
/// `&'_ config` — is the same reference syntax and is stripped with it. That
/// stripping is conditional on the `&` actually being present: a generic
/// lifetime parameter's own declared name, `'a`, also begins with `'` but has
/// no `&` in front of it, and must survive as its own name rather than being
/// mistaken for one riding along on a reference it is not part of.
fn entry_name(entry: &str) -> String {
    let head = split_top_level(entry, ':').into_iter().next().unwrap_or_default();
    let trimmed = head.trim();
    let without_ref = match trimmed.strip_prefix('&') {
        Some(rest) => strip_leading_lifetime(rest.trim_start()),
        None => trimmed,
    };
    without_ref
        .trim()
        .trim_start_matches("mut ")
        .trim()
        .trim_end_matches('?')
        .trim()
        .to_string()
}

/// Strip one leading lifetime token (`'a`, `'_`, `'static`, …), if present.
///
/// Only ever called on text that immediately follows a `&` [`entry_name`] has
/// already stripped, so this never scans into the middle of an entry: a type
/// such as `Cow<'a, str>` keeps its lifetime untouched, because that lifetime
/// sits after the parameter's own `:` and is never part of what `entry_name`
/// looks at in the first place.
fn strip_leading_lifetime(text: &str) -> &str {
    let Some(rest) = text.strip_prefix('\'') else {
        return text;
    };
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len());
    if end == 0 {
        // A bare `'` with nothing recognizable after it is not a lifetime.
        return text;
    }
    &rest[end..]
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
///
/// A leading receiver (`self` / `this`) is recognized here and excluded from
/// `value` rather than kept as slot 0: it names the instance the callable is
/// invoked on, not vocabulary the declaration introduces, so it is neither a
/// reviewable symbol nor a signed one. Excluding it also gives the language's
/// real parameters contiguous positions starting at 0, matching what a caller
/// actually passes.
struct ParameterSlots {
    value: Vec<Vec<String>>,
    generic: Vec<Vec<String>>,
    /// The receiver's declared name, when the value parameter list opened
    /// with one. Already excluded from `value`.
    receiver_name: Option<String>,
}

impl ParameterSlots {
    fn parse(signature_text: &str, kind: SymbolKind) -> Self {
        let signature = Signature::parse(kind, signature_text);
        let mut receiver_name = None;
        let value = signature
            .slice(&signature.params)
            .map(|text| {
                let mut entries = split_top_level(&text, ',');
                if entries.first().is_some_and(|e| is_receiver(e)) {
                    receiver_name = Some(entry_name(&entries.remove(0)));
                }
                entries.iter().map(|e| slot_names(e)).collect()
            })
            .unwrap_or_default();
        let generic = signature
            .slice(&signature.generics)
            .map(|text| split_top_level(&text, ',').iter().map(|e| slot_names(e)).collect())
            .unwrap_or_default();
        Self { value, generic, receiver_name }
    }

    fn names(&self, space: OrdinalSpace) -> &[Vec<String>] {
        match space {
            OrdinalSpace::Value => &self.value,
            OrdinalSpace::Generic => &self.generic,
        }
    }

    /// The receiver's declared name (`self` or `this`), if the value
    /// parameter list opened with one.
    fn receiver_name(&self) -> Option<&str> {
        self.receiver_name.as_deref()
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
    fn a_generic_function_shape_splits_return_type_and_bounds() {
        let shape = shape_from_signature(
            SymbolKind::Function,
            "pub fn collect_from<T>(source: &ReadSource, count: usize) -> Vec<T>\nwhere\n    T: Default + Clone,",
        );
        assert_eq!(shape.form, ShapeForm::Callable);
        assert_eq!(shape.return_type.as_deref(), Some("Vec<T>"));
        assert_eq!(shape.bounds, vec!["T: Default + Clone".to_string()]);
        assert_eq!(shape.declared_type, None);
    }

    #[test]
    fn a_receiver_does_not_count_toward_arity_and_modifiers_sort() {
        let shape = shape_from_signature(
            SymbolKind::Method,
            "pub async unsafe fn new(&mut self, relay: String, limit: u32) -> Self",
        );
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
        assert_eq!(tuple.return_type.as_deref(), Some("(u32, u32)"));

        let generic = shape_from_signature(
            SymbolKind::Function,
            "pub fn write<P>(path: P, msg: impl Message) -> Result<(), Box<dyn Error>>\nwhere\n    P: AsRef<Path>,",
        );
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
        // The package node is synthesized for the one package that owns a
        // definition here; the dependency's package gets none.
        assert_eq!(keys, vec!["rust::pkg:own", "rust::pkg:own/struct:Mine"]);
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
                "rust::pkg:pkg",
                "rust::pkg:pkg/struct:A%23",
                "rust::pkg:pkg/struct:A%2523",
                "rust::pkg:pkg/struct:a%2FB",
            ]
        );
        // A forged separator must not manufacture an intermediate parent: the
        // struct hangs off the package, not off an invented `a` module.
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/struct:a%2FB")
                .node
                .parent_key
                .as_ref()
                .map(|k| k.as_str()),
            Some("rust::pkg:pkg")
        );
    }

    #[test]
    fn the_same_symbol_in_two_documents_is_deduplicated() {
        let symbol = info("s m pkg 1 Shared#", ScipKind::Struct, "Shared", "pub struct Shared");
        let bytes = index(vec![
            document("src/b.rs", vec![symbol.clone()]),
            document("src/a.rs", vec![symbol]),
        ]);
        let outcome = convert(&bytes).expect("converts");
        let shared = candidate(&outcome, "rust::pkg:pkg/struct:Shared");
        // The lowest definition site wins, so the location is run-independent.
        assert_eq!(shared.location.as_ref().unwrap().path, "src/a.rs");
        assert_eq!(
            outcome.candidates.iter().filter(|c| c.node.kind == SymbolKind::Struct).count(),
            1
        );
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
        // No `orphan/` node exists to point at, so the chain keeps walking: the
        // package is the nearest ancestor that does exist, and inventing the
        // module would be worse than either.
        assert_eq!(
            candidate(&outcome, "rust::pkg:pkg/mod:orphan/struct:Lost")
                .node
                .parent_key
                .as_ref()
                .map(|k| k.as_str()),
            Some("rust::pkg:pkg")
        );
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

        // The receiver is excluded entirely: it carries no vocabulary of its
        // own, and its absence leaves the real parameter at position 0 —
        // contiguous, as if the receiver had never occupied a slot.
        let param = candidate(&outcome, "rust::pkg:pkg/method:alpha/param:input");
        assert_eq!(param.node.position_within_parent, Some(0));
        assert_eq!(param.location.as_ref().unwrap().start_line, 0);
        assert!(!outcome
            .candidates
            .iter()
            .any(|c| c.node.key.as_str() == "rust::pkg:pkg/method:alpha/param:self"));
        // The shadowing binding produces no node at all.
        assert!(!outcome
            .candidates
            .iter()
            .any(|c| c.node.position_within_parent == Some(1)));
        // And no diagnostic names either dropped local: the owner's parameter
        // list was readable, so a leftover local is an ordinary body binding
        // and the receiver is recognized rather than lost. Naming either would
        // make this list change whenever an implementation body changed.
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn a_method_receiver_is_excluded_but_its_real_parameters_are_kept() {
        // `pub fn write(&self, data: &[u8], flush: bool) -> usize`
        let mut owner = info(
            "s m own 1 write().",
            ScipKind::Method,
            "write",
            "pub fn write(&self, data: &[u8], flush: bool) -> usize",
        );
        owner.documentation = vec!["Write.".into()];
        let mut receiver = info("local 0", ScipKind::SelfParameter, "self", "self: &Self");
        receiver.enclosing_symbol = "s m own 1 write().".into();
        let mut data = info("local 1", ScipKind::Parameter, "data", "data: &[u8]");
        data.enclosing_symbol = "s m own 1 write().".into();
        let mut flush = info("local 2", ScipKind::Parameter, "flush", "flush: bool");
        flush.enclosing_symbol = "s m own 1 write().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, receiver, data, flush];
        document.occurrences = vec![
            definition("s m own 1 write().", 0, 7),
            definition("local 0", 0, 13),
            definition("local 1", 0, 19),
            definition("local 2", 0, 30),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        // Exactly the two real parameters, contiguous from 0 — the receiver
        // contributes no candidate at all, reviewable or otherwise.
        let mut params: Vec<(&str, Option<u32>)> = outcome
            .candidates
            .iter()
            .filter(|c| c.node.kind == SymbolKind::Parameter)
            .map(|c| (c.node.name.as_str(), c.node.position_within_parent))
            .collect();
        params.sort();
        assert_eq!(params, vec![("data", Some(0)), ("flush", Some(1))]);
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn mut_self_and_by_value_self_receivers_are_both_skipped() {
        // `&mut self` and by-value `self` are both still `self` once the
        // receiver's borrow/mutability marker is stripped by `entry_name`.
        let mut push = info(
            "s m own 1 push().",
            ScipKind::Method,
            "push",
            "pub fn push(&mut self, item: u32)",
        );
        push.documentation = vec!["Push.".into()];
        let mut push_receiver = info("local 0", ScipKind::SelfParameter, "self", "self: &mut Self");
        push_receiver.enclosing_symbol = "s m own 1 push().".into();
        let mut push_item = info("local 1", ScipKind::Parameter, "item", "item: u32");
        push_item.enclosing_symbol = "s m own 1 push().".into();

        let mut into_inner = info(
            "s m own 1 into_inner().",
            ScipKind::Method,
            "into_inner",
            "pub fn into_inner(self) -> u32",
        );
        into_inner.documentation = vec!["Consume.".into()];
        let mut into_inner_receiver = info("local 2", ScipKind::SelfParameter, "self", "self: Self");
        into_inner_receiver.enclosing_symbol = "s m own 1 into_inner().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![push, push_receiver, push_item, into_inner, into_inner_receiver];
        document.occurrences = vec![
            definition("s m own 1 push().", 0, 7),
            definition("local 0", 0, 13),
            definition("local 1", 0, 23),
            definition("s m own 1 into_inner().", 1, 7),
            definition("local 2", 1, 18),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        assert!(!outcome.candidates.iter().any(|c| c.node.name == "self"));
        let item = candidate(&outcome, "rust::pkg:own/method:push/param:item");
        assert_eq!(item.node.position_within_parent, Some(0));
        // `into_inner` has no real parameter left once its by-value receiver
        // is excluded, so it contributes no `param:*` child at all.
        assert!(!outcome
            .candidates
            .iter()
            .any(|c| c.node.key.as_str().starts_with("rust::pkg:own/method:into_inner/param")));
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn an_associated_function_without_a_receiver_is_unaffected() {
        // `pub fn new(id: u32) -> Self` — an associated function, no receiver
        // at all; its own parameter must not be mistaken for one merely
        // because it is first.
        let mut owner =
            info("s m own 1 new().", ScipKind::Function, "new", "pub fn new(id: u32) -> Self");
        owner.documentation = vec!["New.".into()];
        let mut id = info("local 0", ScipKind::Parameter, "id", "id: u32");
        id.enclosing_symbol = "s m own 1 new().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, id];
        document.occurrences =
            vec![definition("s m own 1 new().", 0, 7), definition("local 0", 0, 11)];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        let id_candidate = candidate(&outcome, "rust::pkg:own/fn:new/param:id");
        assert_eq!(id_candidate.node.position_within_parent, Some(0));
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn a_second_position_parameter_literally_named_self_is_kept() {
        // A receiver is only ever the *first* entry of a parameter list; a
        // parameter merely named `self` anywhere else is ordinary declared
        // vocabulary and must survive. (Not valid Rust — `self` is reserved
        // outside the receiver position — but the position rule must not
        // depend on that; it is exercised directly here.)
        let mut owner = info(
            "s m own 1 weird().",
            ScipKind::Function,
            "weird",
            "pub fn weird(id: u32, self: u32)",
        );
        owner.documentation = vec!["Weird.".into()];
        let mut id = info("local 0", ScipKind::Parameter, "id", "id: u32");
        id.enclosing_symbol = "s m own 1 weird().".into();
        let mut named_self = info("local 1", ScipKind::Parameter, "self", "self: u32");
        named_self.enclosing_symbol = "s m own 1 weird().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, id, named_self];
        document.occurrences = vec![
            definition("s m own 1 weird().", 0, 7),
            definition("local 0", 0, 13),
            definition("local 1", 0, 23),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        let second = candidate(&outcome, "rust::pkg:own/fn:weird/param:self");
        assert_eq!(second.node.position_within_parent, Some(1));
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn a_lifetime_annotated_receiver_is_excluded_but_its_real_parameters_are_kept() {
        // `pub fn get<'a>(&'a self, url: &'a str, retries: u32) -> FetchFuture<'a>`
        // — the shape found in the wild: an explicit lifetime on the receiver,
        // which `entry_name` must strip before comparing against `self`.
        let mut owner = info(
            "s m own 1 get().",
            ScipKind::Method,
            "get",
            "pub fn get<'a>(&'a self, url: &'a str, retries: u32) -> FetchFuture<'a>",
        );
        owner.documentation = vec!["Get.".into()];
        let mut receiver = info("local 0", ScipKind::SelfParameter, "self", "self: &'a Self");
        receiver.enclosing_symbol = "s m own 1 get().".into();
        let mut url = info("local 1", ScipKind::Parameter, "url", "url: &'a str");
        url.enclosing_symbol = "s m own 1 get().".into();
        let mut retries = info("local 2", ScipKind::Parameter, "retries", "retries: u32");
        retries.enclosing_symbol = "s m own 1 get().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![owner, receiver, url, retries];
        document.occurrences = vec![
            definition("s m own 1 get().", 0, 7),
            definition("local 0", 0, 20),
            definition("local 1", 0, 26),
            definition("local 2", 0, 41),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        assert!(!outcome.candidates.iter().any(|c| c.node.name == "self"));
        let mut params: Vec<(&str, Option<u32>)> = outcome
            .candidates
            .iter()
            .filter(|c| c.node.kind == SymbolKind::Parameter)
            .map(|c| (c.node.name.as_str(), c.node.position_within_parent))
            .collect();
        params.sort();
        assert_eq!(params, vec![("retries", Some(1)), ("url", Some(0))]);
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
    }

    #[test]
    fn lifetime_annotated_mut_and_elided_self_receivers_are_both_skipped() {
        // `&'a mut self` and `&'_ self` are both still `self` once the
        // reference's lifetime and mutability markers are stripped.
        let mut push = info(
            "s m own 1 push().",
            ScipKind::Method,
            "push",
            "pub fn push<'a>(&'a mut self, item: u32)",
        );
        push.documentation = vec!["Push.".into()];
        let mut push_receiver =
            info("local 0", ScipKind::SelfParameter, "self", "self: &'a mut Self");
        push_receiver.enclosing_symbol = "s m own 1 push().".into();
        let mut push_item = info("local 1", ScipKind::Parameter, "item", "item: u32");
        push_item.enclosing_symbol = "s m own 1 push().".into();

        let mut peek =
            info("s m own 1 peek().", ScipKind::Method, "peek", "pub fn peek(&'_ self) -> u32");
        peek.documentation = vec!["Peek.".into()];
        let mut peek_receiver = info("local 2", ScipKind::SelfParameter, "self", "self: &Self");
        peek_receiver.enclosing_symbol = "s m own 1 peek().".into();

        let mut document = Document::new();
        document.relative_path = "src/lib.rs".into();
        document.symbols = vec![push, push_receiver, push_item, peek, peek_receiver];
        document.occurrences = vec![
            definition("s m own 1 push().", 0, 7),
            definition("local 0", 0, 17),
            definition("local 1", 0, 27),
            definition("s m own 1 peek().", 1, 7),
            definition("local 2", 1, 12),
        ];
        let mut raw = Index::new();
        raw.documents = vec![document];
        let outcome = convert(&raw.write_to_bytes().unwrap()).expect("converts");

        assert!(!outcome.candidates.iter().any(|c| c.node.name == "self"));
        let item = candidate(&outcome, "rust::pkg:own/method:push/param:item");
        assert_eq!(item.node.position_within_parent, Some(0));
        // `peek` has no real parameter left once its lifetime-elided receiver
        // is excluded, so it contributes no `param:*` child at all.
        assert!(!outcome
            .candidates
            .iter()
            .any(|c| c.node.key.as_str().starts_with("rust::pkg:own/method:peek/param")));
        assert!(outcome.diagnostics.is_empty(), "{:?}", outcome.diagnostics);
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

        // A symbol in another package still resolves to a key: a sibling package
        // in the same repository is a node in the same surface, and
        // `scan::build_surface` is the only place that can tell a sibling from a
        // dependency, so it owns the downgrade to `External`.
        assert_eq!(
            find("Foreign").target,
            TypeRefTarget::Resolved { symbol_key: SymbolKey::new("rust::pkg:dep/other:Foreign") }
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
        // The method is a child of the type that owns it, not of the impl block
        // rust-analyzer keys it through.
        let method =
            candidate(&outcome, "rust::pkg:sample/mod:relay/struct:ReadSource/method:read");
        assert_eq!(method.node.kind, SymbolKind::Method);
        assert_eq!(
            method.node.parent_key.as_ref().unwrap().as_str(),
            "rust::pkg:sample/mod:relay/struct:ReadSource"
        );
        assert_eq!(method.node.shape.return_type.as_deref(), Some("Outcome"));

        let parameter = candidate(
            &outcome,
            "rust::pkg:sample/mod:relay/struct:ReadSource/method:read/param:limit",
        );
        assert_eq!(parameter.node.kind, SymbolKind::Parameter);
        assert_eq!(parameter.node.shape.declared_type.as_deref(), Some("u32"));
        // Position 0, not 1: `read`'s `&self` receiver is excluded from the
        // value space entirely, so the one real parameter is contiguous from 0.
        assert_eq!(parameter.node.position_within_parent, Some(0));
        assert_eq!(parameter.node.parent_key.as_ref().unwrap(), &method.node.key);
        assert!(!outcome.candidates.iter().any(|c| {
            c.node.key.as_str()
                == "rust::pkg:sample/mod:relay/struct:ReadSource/method:read/param:self"
        }));

        // The package the crate declares is a node in its own right, and every
        // top-level module hangs off it.
        let package = candidate(&outcome, "rust::pkg:sample");
        assert_eq!(package.node.kind, SymbolKind::Package);
        assert_eq!(package.node.name, "sample");
        assert_eq!(package.node.origin, Origin::SourceAuthored);
        assert_eq!(module.node.parent_key.as_ref().unwrap(), &package.node.key);

        // Type references come from the index's own occurrences, so the enum
        // variant's payload resolves to the struct it carries.
        let payload = variant
            .node
            .resolved_type_references
            .iter()
            .find(|r| r.text == "ReadSource")
            .expect("the variant payload resolves");
        assert_eq!(payload.role, TypeRefRole::Payload);
        assert_eq!(
            payload.target,
            TypeRefTarget::Resolved {
                symbol_key: SymbolKey::new("rust::pkg:sample/mod:relay/struct:ReadSource")
            }
        );

        // The method's return type resolves to the enum it returns.
        assert!(method.node.resolved_type_references.iter().any(|r| {
            r.role == TypeRefRole::ReturnType
                && r.target
                    == TypeRefTarget::Resolved {
                        symbol_key: SymbolKey::new(
                            "rust::pkg:sample/mod:relay/enum:Outcome",
                        ),
                    }
        }));
    }

    // ---- impl collapsing ---------------------------------------------------

    #[test]
    fn an_impl_block_resolves_to_the_type_it_implements() {
        let inherent = parse_symbol("s m p 1 q/impl#[Read]new().").unwrap();
        let collapsed = inherent.with_impl_collapsed(&TypePaths::default()).expect("a member collapses");
        let rendered: Vec<(&str, DescriptorSuffix)> = collapsed
            .descriptors
            .iter()
            .map(|d| (d.name.as_str(), d.suffix))
            .collect();
        assert_eq!(
            rendered,
            vec![
                ("q", DescriptorSuffix::Namespace),
                ("Read", DescriptorSuffix::Type),
                ("new", DescriptorSuffix::Method),
            ]
        );
        assert_eq!(collapsed.descriptors[2].disambiguator, None);
    }

    #[test]
    fn a_trait_impl_keeps_the_type_as_parent_and_the_trait_as_disambiguator() {
        let parsed = parse_symbol("s m p 1 q/impl#[Read][Planner]plan().").unwrap();
        let collapsed = parsed.with_impl_collapsed(&TypePaths::default()).expect("a member collapses");
        assert_eq!(collapsed.descriptors.len(), 3);
        assert_eq!(collapsed.descriptors[1].name, "Read");
        assert_eq!(collapsed.descriptors[2].name, "plan");
        // A type may declare an inherent `plan` and implement a trait's `plan`;
        // the trait keeps the two keys apart.
        assert_eq!(collapsed.descriptors[2].disambiguator.as_deref(), Some("Planner"));

        let inherent = parse_symbol("s m p 1 q/impl#[Read]plan().")
            .unwrap()
            .with_impl_collapsed(&TypePaths::default())
            .unwrap();
        let kinds = [SymbolKind::Module, SymbolKind::Struct, SymbolKind::Method];
        assert_ne!(
            collapsed.canonical_key("rust", &kinds),
            inherent.canonical_key("rust", &kinds)
        );
    }

    #[test]
    fn an_impl_block_itself_is_not_a_declaration() {
        // Collapsing it would render the key of the type it implements.
        assert!(parse_symbol("s m p 1 q/impl#[Read]").unwrap().with_impl_collapsed(&TypePaths::default()).is_none());
        assert!(parse_symbol("s m p 1 q/impl#[Read][Planner]")
            .unwrap()
            .with_impl_collapsed(&TypePaths::default())
            .is_none());
        // A symbol with no impl marker passes through unchanged.
        let plain = parse_symbol("s m p 1 q/Read#").unwrap();
        assert_eq!(plain.with_impl_collapsed(&TypePaths::default()).as_ref(), Some(&plain));
    }

    #[test]
    fn a_method_becomes_a_child_of_its_type() {
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 q/", ScipKind::Module, "q", "pub mod q"),
                info("s m pkg 1 q/Read#", ScipKind::Struct, "Read", "pub struct Read"),
                info(
                    "s m pkg 1 q/impl#[Read]new().",
                    ScipKind::StaticMethod,
                    "new",
                    "pub fn new() -> Self",
                ),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        let method = candidate(&outcome, "rust::pkg:pkg/mod:q/struct:Read/method:new");
        assert_eq!(
            method.node.parent_key.as_ref().unwrap().as_str(),
            "rust::pkg:pkg/mod:q/struct:Read"
        );
    }

    #[test]
    fn a_trait_impl_on_a_foreign_type_lands_under_its_module() {
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m pkg 1 query/", ScipKind::Module, "query", "pub mod query"),
                // `impl IntoContactAuthors for &'a Vec<PublicKey>` — the
                // implemented type belongs to another crate, so no node names it.
                info(
                    "s m pkg 1 query/impl#[`&'a Vec`][IntoContactAuthors]into_contact_authors().",
                    ScipKind::Method,
                    "into_contact_authors",
                    "fn into_contact_authors(self) -> Vec<PublicKey>",
                ),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        let method = candidate(
            &outcome,
            "rust::pkg:pkg/mod:query/other:&'a Vec/method:into_contact_authors#IntoContactAuthors",
        );
        assert_eq!(
            method.node.parent_key.as_ref().map(|k| k.as_str()),
            Some("rust::pkg:pkg/mod:query")
        );
    }

    // ---- package nodes -----------------------------------------------------

    #[test]
    fn every_repository_owned_package_becomes_a_node() {
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![
                info("s m alpha 1 A#", ScipKind::Struct, "A", "pub struct A"),
                info("s m beta 2 B#", ScipKind::Struct, "B", "pub struct B"),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        for (key, name) in [("rust::pkg:alpha", "alpha"), ("rust::pkg:beta", "beta")] {
            let package = candidate(&outcome, key);
            assert_eq!(package.node.kind, SymbolKind::Package);
            assert_eq!(package.node.name, name);
            assert_eq!(package.node.origin, Origin::SourceAuthored);
            assert_eq!(package.node.parent_key, None);
            // A version bump must not churn the surface, so no version appears.
            assert!(!package.node.key.as_str().contains('1'));
        }
        assert_eq!(
            candidate(&outcome, "rust::pkg:alpha/struct:A")
                .node
                .parent_key
                .as_ref()
                .map(|k| k.as_str()),
            Some("rust::pkg:alpha")
        );
    }

    #[test]
    fn a_package_node_carries_its_manifest_description() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), "pub struct A;\n").unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"alpha\"\ndescription = \"Alpha does one thing.\"\n",
        )
        .unwrap();

        let bytes = index(vec![document(
            "src/lib.rs",
            vec![info("s m alpha 1 A#", ScipKind::Struct, "A", "pub struct A")],
        )]);
        let outcome =
            convert_index_at(&bytes, &config("rust"), "v1", Some(dir.path())).expect("converts");
        assert_eq!(
            candidate(&outcome, "rust::pkg:alpha").node.summary.as_deref(),
            Some("Alpha does one thing.")
        );

        // With no root, nothing is read and the summary stays honestly absent.
        assert_eq!(convert(&bytes).unwrap().candidates[0].node.summary, None);
    }

    #[test]
    fn a_package_json_description_is_read_too() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/index.ts"), "export class A {}\n").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"name":"@nmp/query","description":"Query planning."}"#,
        )
        .unwrap();

        let bytes = index(vec![document(
            "src/index.ts",
            vec![info("s m @nmp/query 1 A#", ScipKind::Class, "A", "class A")],
        )]);
        let outcome =
            convert_index_at(&bytes, &config("ts"), "v1", Some(dir.path())).expect("converts");
        assert_eq!(
            candidate(&outcome, "ts::pkg:@nmp%2Fquery").node.summary.as_deref(),
            Some("Query planning.")
        );
    }

    // ---- type references from document occurrences -------------------------

    /// Build an index whose occurrences mirror a real declaration's layout.
    fn document_with(path: &str, symbols: Vec<SymbolInformation>, occurrences: Vec<Occurrence>) -> Document {
        let mut out = Document::new();
        out.language = "rust".into();
        out.relative_path = path.to_string();
        out.symbols = symbols;
        out.occurrences = occurrences;
        out
    }

    fn definition_spanning(symbol: &str, name: [i32; 3], body: [i32; 4]) -> Occurrence {
        let mut out = Occurrence::new();
        out.symbol = symbol.to_string();
        out.symbol_roles = SymbolRole::Definition as i32;
        out.range = name.to_vec();
        out.enclosing_range = body.to_vec();
        out
    }

    fn reference_at(symbol: &str, range: [i32; 3]) -> Occurrence {
        let mut out = Occurrence::new();
        out.symbol = symbol.to_string();
        out.range = range.to_vec();
        out
    }

    #[test]
    fn a_field_type_resolves_to_the_type_it_names() {
        // `pub struct Read { pub group: GroupId }` laid out as rust-analyzer
        // reports it: the struct spans the field, and the field spans its type.
        let bytes = index(vec![document_with(
            "src/lib.rs",
            vec![
                info("s m own 1 Read#", ScipKind::Struct, "Read", "pub struct Read"),
                info("s m own 1 Read#group.", ScipKind::Field, "group", "pub group: GroupId"),
                info("s m dep 1 GroupId#", ScipKind::Struct, "GroupId", "pub struct GroupId"),
            ],
            vec![
                definition_spanning("s m own 1 Read#", [0, 11, 15], [0, 0, 3, 1]),
                definition_spanning("s m own 1 Read#group.", [1, 8, 13], [1, 4, 1, 24]),
                reference_at("s m dep 1 GroupId#", [1, 15, 22]),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");

        // The field owns its type, not the struct that contains it: a parent's
        // canonical content must never depend on a child's declaration.
        let field = candidate(&outcome, "rust::pkg:own/struct:Read/field:group");
        assert_eq!(
            field.node.resolved_type_references,
            vec![TypeReference {
                role: TypeRefRole::DeclaredType,
                text: "GroupId".into(),
                target: TypeRefTarget::Resolved {
                    symbol_key: SymbolKey::new("rust::pkg:dep/struct:GroupId")
                },
            }]
        );
        assert!(candidate(&outcome, "rust::pkg:own/struct:Read")
            .node
            .resolved_type_references
            .is_empty());
    }

    #[test]
    fn a_parameter_owns_the_type_written_after_its_name() {
        // `pub fn plan(relays: Vec<Relay>) -> Outcome`
        let bytes = index(vec![document_with(
            "src/lib.rs",
            vec![
                info(
                    "s m own 1 plan().",
                    ScipKind::Function,
                    "plan",
                    "pub fn plan(relays: Vec<Relay>) -> Outcome",
                ),
                info("s m own 1 plan().(relays)", ScipKind::Parameter, "relays", "relays: Vec<Relay>"),
                info("s m own 1 Relay#", ScipKind::Struct, "Relay", "pub struct Relay"),
                info("s m own 1 Outcome#", ScipKind::Enum, "Outcome", "pub enum Outcome"),
            ],
            vec![
                definition_spanning("s m own 1 plan().", [0, 7, 11], [0, 0, 0, 41]),
                // A parameter's own extent is just its name, so it searches the
                // callable that declares it.
                definition_spanning("s m own 1 plan().(relays)", [0, 12, 18], [0, 12, 0, 18]),
                reference_at("s m own 1 Relay#", [0, 24, 29]),
                reference_at("s m own 1 Outcome#", [0, 34, 41]),
                definition_spanning("s m own 1 Relay#", [3, 11, 16], [3, 0, 3, 17]),
                definition_spanning("s m own 1 Outcome#", [5, 9, 16], [5, 0, 5, 17]),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");

        let parameter = candidate(&outcome, "rust::pkg:own/fn:plan/param:relays");
        assert_eq!(
            parameter.node.resolved_type_references,
            vec![TypeReference {
                role: TypeRefRole::DeclaredType,
                text: "Relay".into(),
                target: TypeRefTarget::Resolved {
                    symbol_key: SymbolKey::new("rust::pkg:own/struct:Relay")
                },
            }]
        );
        // The return type belongs to the callable, not to the last parameter.
        assert_eq!(
            candidate(&outcome, "rust::pkg:own/fn:plan").node.resolved_type_references,
            vec![TypeReference {
                role: TypeRefRole::ReturnType,
                text: "Outcome".into(),
                target: TypeRefTarget::Resolved {
                    symbol_key: SymbolKey::new("rust::pkg:own/enum:Outcome")
                },
            }]
        );
    }

    #[test]
    fn a_typescript_this_receiver_is_skipped() {
        // scip-typescript reports an explicit `this` parameter as its own
        // descriptor rather than as a local — the same first-entry rule
        // applies to it as to rust-analyzer's `self` local.
        // `someMethod(this: ReadRequest, count: number): void`
        let bytes = index(vec![document_with(
            "src/index.ts",
            vec![
                info(
                    "s m own 1 someMethod().",
                    ScipKind::Method,
                    "someMethod",
                    "someMethod(this: ReadRequest, count: number): void",
                ),
                info(
                    "s m own 1 someMethod().(this)",
                    ScipKind::ThisParameter,
                    "this",
                    "this: ReadRequest",
                ),
                info(
                    "s m own 1 someMethod().(count)",
                    ScipKind::Parameter,
                    "count",
                    "count: number",
                ),
            ],
            vec![
                definition_spanning("s m own 1 someMethod().", [0, 0, 10], [0, 0, 0, 52]),
                definition_spanning("s m own 1 someMethod().(this)", [0, 11, 15], [0, 11, 0, 15]),
                definition_spanning("s m own 1 someMethod().(count)", [0, 31, 36], [0, 31, 0, 36]),
            ],
        )]);
        let outcome = convert_index(&bytes, &config("ts"), "v1").expect("converts");

        assert!(!outcome.candidates.iter().any(|c| c.node.name == "this"));
        let count = candidate(&outcome, "ts::pkg:own/method:someMethod/param:count");
        assert_eq!(count.node.position_within_parent, Some(0));
    }

    #[test]
    fn a_lifetime_in_a_parameter_s_declared_type_does_not_affect_its_name() {
        // `pub fn read<'a>(path: &'a str, cow: Cow<'a, str>) -> usize` —
        // neither parameter's own name is anywhere near the `'a` inside its
        // type, but this guards against a future lifetime-stripping change
        // reaching past the `&` `entry_name` scopes it to: stripping into the
        // type would silently rename or drop an ordinary parameter.
        let bytes = index(vec![document_with(
            "src/lib.rs",
            vec![
                info(
                    "s m own 1 read().",
                    ScipKind::Function,
                    "read",
                    "pub fn read<'a>(path: &'a str, cow: Cow<'a, str>) -> usize",
                ),
                info("s m own 1 read().(path)", ScipKind::Parameter, "path", "path: &'a str"),
                info("s m own 1 read().(cow)", ScipKind::Parameter, "cow", "cow: Cow<'a, str>"),
            ],
            vec![
                definition_spanning("s m own 1 read().", [0, 7, 11], [0, 0, 0, 60]),
                definition_spanning("s m own 1 read().(path)", [0, 17, 21], [0, 17, 0, 21]),
                definition_spanning("s m own 1 read().(cow)", [0, 32, 35], [0, 32, 0, 35]),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");

        let path = candidate(&outcome, "rust::pkg:own/fn:read/param:path");
        assert_eq!(path.node.position_within_parent, Some(0));
        assert_eq!(path.node.shape.declared_type.as_deref(), Some("&'a str"));

        let cow = candidate(&outcome, "rust::pkg:own/fn:read/param:cow");
        assert_eq!(cow.node.position_within_parent, Some(1));
        assert_eq!(cow.node.shape.declared_type.as_deref(), Some("Cow<'a, str>"));
    }

    #[test]
    fn an_implementation_body_contributes_no_type_reference() {
        // The body mentions a type the declaration does not, and calls a
        // function. Neither may become part of what the function declares, or a
        // body-only edit would reopen review.
        let bytes = index(vec![document_with(
            "src/lib.rs",
            vec![
                info("s m own 1 plan().", ScipKind::Function, "plan", "pub fn plan() -> Outcome"),
                info("s m own 1 Outcome#", ScipKind::Enum, "Outcome", "pub enum Outcome"),
                info("s m own 1 Helper#", ScipKind::Struct, "Helper", "pub struct Helper"),
                info("s m own 1 assist().", ScipKind::Function, "assist", "pub fn assist()"),
            ],
            vec![
                definition_spanning("s m own 1 plan().", [0, 7, 11], [0, 0, 4, 1]),
                reference_at("s m own 1 Outcome#", [0, 18, 25]),
                // Body occurrences, inside the function's extent.
                reference_at("s m own 1 Helper#", [1, 13, 19]),
                reference_at("s m own 1 assist().", [2, 4, 10]),
                definition_spanning("s m own 1 Outcome#", [6, 9, 16], [6, 0, 6, 17]),
                definition_spanning("s m own 1 Helper#", [8, 11, 17], [8, 0, 8, 18]),
                definition_spanning("s m own 1 assist().", [10, 7, 13], [10, 0, 10, 16]),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        let references = &candidate(&outcome, "rust::pkg:own/fn:plan").node.resolved_type_references;
        assert_eq!(references.len(), 1, "{references:?}");
        assert_eq!(references[0].text, "Outcome");
    }

    #[test]
    fn each_of_two_parameters_of_one_type_owns_its_own_occurrence() {
        // `pub fn pair(a: Relay, b: Relay)` — the nearest preceding declaration
        // wins, so neither parameter claims the other's occurrence.
        let bytes = index(vec![document_with(
            "src/lib.rs",
            vec![
                info("s m own 1 pair().", ScipKind::Function, "pair", "pub fn pair(a: Relay, b: Relay)"),
                info("s m own 1 pair().(a)", ScipKind::Parameter, "a", "a: Relay"),
                info("s m own 1 pair().(b)", ScipKind::Parameter, "b", "b: Relay"),
                info("s m own 1 Relay#", ScipKind::Struct, "Relay", "pub struct Relay"),
            ],
            vec![
                definition_spanning("s m own 1 pair().", [0, 7, 11], [0, 0, 0, 31]),
                definition_spanning("s m own 1 pair().(a)", [0, 12, 13], [0, 12, 0, 13]),
                reference_at("s m own 1 Relay#", [0, 15, 20]),
                definition_spanning("s m own 1 pair().(b)", [0, 22, 23], [0, 22, 0, 23]),
                reference_at("s m own 1 Relay#", [0, 25, 30]),
                definition_spanning("s m own 1 Relay#", [3, 11, 16], [3, 0, 3, 17]),
            ],
        )]);
        let outcome = convert(&bytes).expect("converts");
        for name in ["a", "b"] {
            let parameter =
                candidate(&outcome, &format!("rust::pkg:own/fn:pair/param:{name}"));
            assert_eq!(parameter.node.resolved_type_references.len(), 1, "for `{name}`");
            assert_eq!(parameter.node.resolved_type_references[0].text, "Relay");
        }
    }

    #[test]
    fn a_contract_relationship_reports_implements() {
        let mut class = info("s m own 1 Reader#", ScipKind::Class, "Reader", "class Reader");
        let mut relationship = Relationship::new();
        relationship.symbol = "s m own 1 Source#".into();
        relationship.is_implementation = true;
        class.relationships = vec![relationship];

        let bytes = index(vec![document(
            "src/index.ts",
            vec![
                class,
                info("s m own 1 Source#", ScipKind::Interface, "Source", "interface Source"),
            ],
        )]);
        let outcome = convert_index(&bytes, &config("ts"), "v1").expect("converts");
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/class:Reader").node.resolved_type_references,
            vec![TypeReference {
                role: TypeRefRole::Implements,
                text: "Source".into(),
                target: TypeRefTarget::Resolved {
                    symbol_key: SymbolKey::new("ts::pkg:own/iface:Source")
                },
            }]
        );
    }

    // ---- what only the source still states ---------------------------------

    #[test]
    fn typescript_visibility_comes_from_the_declaration_line() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/index.ts"),
            "export class Reader {\n  private cache: string = \"\";\n  public name: string = \"\";\n  readonly size: number = 0;\n}\nconst HIDDEN: number = 1;\n",
        )
        .unwrap();

        // scip-typescript renders every one of these as `(property) x: T`,
        // dropping the modifier the source wrote.
        let hover = |symbol: &str, text: &str| {
            let mut out = info(symbol, ScipKind::UnspecifiedKind, "", "");
            out.documentation = vec![format!("```ts\n{text}\n```")];
            out
        };
        let bytes = index(vec![document_with(
            "src/index.ts",
            vec![
                hover("s m own 1 Reader#", "class Reader"),
                hover("s m own 1 Reader#cache.", "(property) cache: string"),
                hover("s m own 1 Reader#name.", "(property) name: string"),
                hover("s m own 1 Reader#size.", "(property) size: number"),
                hover("s m own 1 HIDDEN.", "var HIDDEN: number"),
            ],
            vec![
                definition("s m own 1 Reader#", 0, 13),
                definition("s m own 1 Reader#cache.", 1, 10),
                definition("s m own 1 Reader#name.", 2, 9),
                definition("s m own 1 Reader#size.", 3, 11),
                definition("s m own 1 HIDDEN.", 5, 6),
            ],
        )]);
        let outcome =
            convert_index_at(&bytes, &config("ts"), "v1", Some(dir.path())).expect("converts");
        let visibility = |key: &str| candidate(&outcome, key).node.visibility;
        assert_eq!(visibility("ts::pkg:own/class:Reader/prop:cache"), Visibility::Private);
        assert_eq!(visibility("ts::pkg:own/class:Reader/prop:name"), Visibility::Public);
        // No modifier inside a class body is public in TypeScript; that is the
        // language's rule, not a guess.
        assert_eq!(visibility("ts::pkg:own/class:Reader/prop:size"), Visibility::Public);
        // At module scope, reachable only through `export`.
        assert_eq!(visibility("ts::pkg:own/const:HIDDEN"), Visibility::Module);
    }

    #[test]
    fn a_typescript_const_is_not_reported_as_a_static() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/index.ts"),
            "export const LIMIT: number = 8;\nexport let counter: number = 0;\n",
        )
        .unwrap();

        // scip-typescript reports both as `var`, losing the distinction.
        let hover = |symbol: &str, text: &str| {
            let mut out = info(symbol, ScipKind::UnspecifiedKind, "", "");
            out.documentation = vec![format!("```ts\n{text}\n```")];
            out
        };
        let bytes = index(vec![document_with(
            "src/index.ts",
            vec![
                hover("s m own 1 LIMIT.", "var LIMIT: number"),
                hover("s m own 1 counter.", "var counter: number"),
            ],
            vec![
                // Column 13 is where `LIMIT` starts on `export const LIMIT…`.
                definition("s m own 1 LIMIT.", 0, 13),
                definition("s m own 1 counter.", 1, 11),
            ],
        )]);
        let outcome =
            convert_index_at(&bytes, &config("ts"), "v1", Some(dir.path())).expect("converts");
        assert_eq!(candidate(&outcome, "ts::pkg:own/const:LIMIT").node.kind, SymbolKind::Constant);
        assert_eq!(candidate(&outcome, "ts::pkg:own/static:counter").node.kind, SymbolKind::Static);
    }

    #[test]
    fn a_module_summary_comes_from_the_file_s_leading_doc_comment() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/index.ts"),
            "/**\n * Read requests and cursors.\n *\n * Not the summary.\n */\n\nexport class A {}\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/bare.ts"), "// just a remark\nexport class B {}\n")
            .unwrap();

        let module = |symbol: &str| {
            info(symbol, ScipKind::UnspecifiedKind, "", "```ts\nmodule \"x\"\n```")
        };
        let bytes = index(vec![
            document("src/index.ts", vec![module("s m own 1 src/`index.ts`/")]),
            document("src/bare.ts", vec![module("s m own 1 src/`bare.ts`/")]),
        ]);
        let outcome =
            convert_index_at(&bytes, &config("ts"), "v1", Some(dir.path())).expect("converts");
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/mod:src/mod:index.ts").node.summary.as_deref(),
            Some("Read requests and cursors.")
        );
        // A plain `//` remark is not documentation and never becomes a summary.
        assert_eq!(candidate(&outcome, "ts::pkg:own/mod:src/mod:bare.ts").node.summary, None);
    }

    #[test]
    fn a_constructor_never_borrows_its_class_s_summary() {
        let dir = tempfile::tempdir().expect("scratch");
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/index.ts"),
            "export class Reader {\n  /** Build one. */\n  constructor() {}\n}\nexport class Bare {\n\n  constructor() {}\n}\n",
        )
        .unwrap();

        let class_doc = |symbol: &str, prose: &str| {
            let mut out = info(symbol, ScipKind::UnspecifiedKind, "", "");
            out.documentation =
                vec!["```ts\nclass X\n```".to_string(), prose.to_string()];
            out
        };
        let ctor = |symbol: &str, prose: &str| {
            let mut out = info(symbol, ScipKind::UnspecifiedKind, "", "");
            out.documentation = vec![
                "```ts\nconstructor(): X\n```".to_string(),
                prose.to_string(),
            ];
            out
        };
        let mut doc = Document::new();
        doc.relative_path = "src/index.ts".into();
        doc.symbols = vec![
            class_doc("s m own 1 Reader#", "A reader."),
            ctor("s m own 1 Reader#`<constructor>`().", "A reader."),
            class_doc("s m own 1 Bare#", "A bare class."),
            ctor("s m own 1 Bare#`<constructor>`().", "A bare class."),
        ];
        doc.occurrences = vec![
            definition("s m own 1 Reader#", 0, 13),
            definition("s m own 1 Reader#`<constructor>`().", 2, 2),
            definition("s m own 1 Bare#", 4, 13),
            definition("s m own 1 Bare#`<constructor>`().", 6, 2),
        ];
        let mut raw = Index::new();
        raw.documents = vec![doc];
        let outcome =
            convert_index_at(&raw.write_to_bytes().unwrap(), &config("ts"), "v1", Some(dir.path()))
                .expect("converts");

        // The class's prose is dropped, and the constructor's own doc comment —
        // which scip-typescript discarded — is read back from source.
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/class:Reader/ctor:<constructor>")
                .node
                .summary
                .as_deref(),
            Some("Build one.")
        );
        // A constructor the source left undocumented stays visibly undocumented
        // rather than borrowing its class's description.
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/class:Bare/ctor:<constructor>").node.summary,
            None
        );
    }

    #[test]
    fn a_generic_parameter_gets_an_ordinal_even_with_no_declared_generic_list() {
        // scip-typescript renders `class Cursor<T, U>` as `class Cursor`,
        // leaving nothing to match the `[T]` descriptor against.
        let bytes = index(vec![document(
            "src/index.ts",
            vec![
                info("s m own 1 Cursor#", ScipKind::Class, "Cursor", "class Cursor"),
                info("s m own 1 Cursor#[T]", ScipKind::TypeParameter, "T", "T: T"),
                info("s m own 1 Cursor#[U]", ScipKind::TypeParameter, "U", "U: U"),
            ],
        )]);
        let outcome = convert_index(&bytes, &config("ts"), "v1").expect("converts");
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/class:Cursor/tparam:T").node.position_within_parent,
            Some(0)
        );
        assert_eq!(
            candidate(&outcome, "ts::pkg:own/class:Cursor/tparam:U").node.position_within_parent,
            Some(1)
        );
    }

    #[test]
    fn a_hand_built_index_never_touches_the_filesystem() {
        // Every source-derived refinement is inert without a root, so a
        // synthetic index converts identically wherever it runs.
        let bytes = index(vec![document(
            "src/lib.rs",
            vec![info("s m pkg 1 A#", ScipKind::Struct, "A", "pub struct A")],
        )]);
        assert_eq!(
            crate::canonical::to_canonical_bytes(&convert(&bytes).unwrap()).unwrap(),
            crate::canonical::to_canonical_bytes(
                &convert_index_at(&bytes, &config("rust"), "v1", None).unwrap()
            )
            .unwrap()
        );
    }

    #[test]
    fn a_source_path_never_escapes_the_root() {
        let dir = tempfile::tempdir().expect("scratch");
        let access = SourceAccess::new(Some(dir.path()), "");
        assert!(access.resolve("../outside.rs").is_none());
        assert!(access.resolve("/etc/hosts").is_none());
        assert!(access.resolve("a/../../b.rs").is_none());
        assert!(access.resolve("src/lib.rs").is_some());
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
