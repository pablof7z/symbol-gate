//! Scanning: inventory, extraction, policy filtering, and canonical surface
//! construction.
//!
//! `scan` is the only path that builds a current surface. Verification calls it
//! afresh and never reads a cached result.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::canonical::to_canonical_bytes;
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::extractor::{ExtractionContext, ExtractorOutcome, SymbolCandidate};
use crate::inventory::{CoverageIssue, CoverageReport, Inventory};
use crate::policy::{GeneratedCodePolicy, Policy};
use crate::store::RepoPaths;
use crate::surface::Surface;
use crate::symbol::{Origin, SourceLocation, SymbolKey, SymbolKind, TypeRefTarget};

/// Schema version of the cached scan sidecar.
pub const SCAN_SCHEMA_VERSION: u32 = 1;

/// File name of the inspection-only sidecar inside the work directory.
const SIDECAR_FILE: &str = "scan.json";

/// The result of building a current surface from source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanResult {
    /// The freshly built canonical surface.
    pub surface: Surface,
    /// Canonical bytes and digest of that surface.
    pub surface_bytes: Vec<u8>,
    /// Lowercase hex digest of the surface.
    pub surface_digest: String,
    /// Digest of the canonical policy projection used for this scan.
    pub policy_digest: String,
    /// Which extractor claimed and processed each in-scope file.
    pub coverage: CoverageReport,
    /// Inspection-only source locations, keyed by canonical symbol key.
    pub locations: BTreeMap<SymbolKey, SourceLocation>,
    /// Non-fatal diagnostics reported by extractors.
    pub diagnostics: Vec<String>,
    /// The observed executable identity of each extractor, keyed by extractor id.
    pub resolved_versions: BTreeMap<String, String>,
}

/// Inspection-only sidecar written to the work directory after a scan.
///
/// Never authority: `verify` ignores it and reruns extractors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanSidecar {
    /// Sidecar schema version.
    pub schema_version: u32,
    /// The surface digest this sidecar describes.
    pub surface_digest: String,
    /// Inspection-only source locations.
    pub locations: BTreeMap<SymbolKey, SourceLocation>,
}

/// Run a complete scan: inventory, extraction, filtering, and canonicalization.
///
/// Fails closed on any extractor error, uncovered file, duplicate claim, or
/// policy-unsupported coverage class.
pub fn scan(paths: &RepoPaths, policy: &Policy) -> Result<ScanResult> {
    policy.validate()?;

    let inventory = Inventory::build(&paths.root, policy)?;
    // Scope failures are knowable before any indexer starts. Running several
    // minutes of extraction only to reject the result is wasted work, and a
    // half-finished index is exactly the sort of partial evidence this tool
    // refuses to reason about.
    let mut blocking: Vec<CoverageIssue> = inventory
        .static_issues()
        .into_iter()
        .filter(|issue| {
            matches!(
                issue,
                CoverageIssue::Uncovered { .. } | CoverageIssue::DuplicateClaim { .. }
            )
        })
        .collect();
    blocking.sort();
    // A report with no rows: the issue list alone carries the failure, and
    // reusing `ensure_complete` keeps one wording for every coverage error.
    CoverageReport { files: Vec::new(), issues: blocking }.ensure_complete()?;

    let mut outcomes: Vec<ExtractorOutcome> = Vec::with_capacity(policy.extractors.len());
    for config in &policy.extractors {
        // The work directory is derived from the extractor id, so an id with
        // path syntax in it would write outside the scratch area.
        reject_unsafe_extractor_id(&config.id)?;
        let ctx = ExtractionContext {
            root: &paths.root,
            work_dir: paths.work_dir().join(&config.id),
            config,
            policy,
        };
        outcomes.push(crate::extractor::run(&ctx)?);
    }

    let coverage = coverage_for(&inventory, &outcomes, policy);
    coverage.ensure_complete()?;

    let (surface, locations) = build_surface(policy, &outcomes)?;
    let (surface_bytes, surface_digest) = surface.canonicalize()?;

    let mut diagnostics: Vec<String> = outcomes
        .iter()
        .flat_map(|outcome| outcome.diagnostics.iter().cloned())
        .collect();
    diagnostics.sort();
    diagnostics.dedup();

    let resolved_versions = outcomes
        .iter()
        .map(|outcome| (outcome.extractor_id.clone(), outcome.resolved_version.clone()))
        .collect();

    let mut result = ScanResult {
        surface,
        surface_bytes,
        surface_digest,
        policy_digest: policy.digest()?,
        coverage,
        locations,
        diagnostics,
        resolved_versions,
    };

    // The sidecar is inspection metadata. Losing it costs a nicer `status`
    // output, so it must never turn a correct scan into a failed one.
    if let Err(err) = write_sidecar(paths, &result) {
        result.diagnostics.push(format!("scan sidecar not written: {err}"));
        result.diagnostics.sort();
        result.diagnostics.dedup();
    }

    Ok(result)
}

/// Reject an extractor id that cannot be a single path component.
fn reject_unsafe_extractor_id(id: &str) -> Result<()> {
    let unsafe_id = id.is_empty()
        || id == "."
        || id == ".."
        || id.contains('/')
        || id.contains('\\')
        || id.contains('\0');
    if unsafe_id {
        return Err(Error::new(
            ErrorCode::PolicyInvalid,
            format!("extractor id `{id}` is not usable as a work-directory name"),
        )
        .with_detail(ErrorDetail::Extractor(id.to_string())));
    }
    Ok(())
}

/// Build a canonical surface from raw extractor outcomes and the policy.
///
/// Applies the reviewable-kind filter, generated-code treatment, and signed
/// labels, then downgrades type references whose target did not survive
/// filtering so that no reference points outside the surface.
///
/// Filtering is the one stage that may alter reported hierarchy: when a node's
/// parent is dropped, the child is reattached to its nearest *surviving*
/// ancestor, or to nothing. That skips a filtered-out parent; it never invents
/// one, so the "no invented hierarchy" invariant still holds.
pub fn build_surface(
    policy: &Policy,
    outcomes: &[ExtractorOutcome],
) -> Result<(Surface, BTreeMap<SymbolKey, SourceLocation>)> {
    // Extractor ids are unique within a policy, so sorting by id gives one
    // traversal order whatever order the caller collected outcomes in.
    let mut ordered: Vec<&ExtractorOutcome> = outcomes.iter().collect();
    ordered.sort_by(|a, b| a.extractor_id.cmp(&b.extractor_id));

    // Ownership is checked over every candidate, before any filter runs: two
    // extractors claiming one symbol is a scope error whether or not the symbol
    // would have been reviewable. Every *occurrence* is counted, not just the
    // set of producing extractors: `survivors` and `Surface::new` are both maps
    // keyed by symbol, so a key produced twice — even twice by one extractor —
    // silently overwrites, and the losing declaration then vanishes from the
    // surface with no diff item, no review work, and no error. The gate would
    // sign a surface that does not describe the repository.
    let mut producers: BTreeMap<&SymbolKey, Vec<&str>> = BTreeMap::new();
    for outcome in &ordered {
        for candidate in &outcome.candidates {
            producers.entry(&candidate.node.key).or_default().push(outcome.extractor_id.as_str());
        }
    }
    // The cross-extractor case is the more specific diagnosis, so it is reported
    // first even though the count check below would also catch it.
    if let Some((key, ids)) = producers.iter().find(|(_, ids)| {
        ids.iter().collect::<BTreeSet<_>>().len() > 1
    }) {
        let listed: Vec<&str> = ids.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        return Err(Error::new(
            ErrorCode::ExtractionIncomplete,
            format!(
                "canonical key `{key}` was produced by more than one extractor: {}; \
                 one symbol must have exactly one owning extractor",
                listed.join(", ")
            ),
        )
        .with_detail(ErrorDetail::Symbol(key.to_string()))
        .with_details(listed.into_iter().map(|id| ErrorDetail::Extractor(id.to_string()))));
    }
    if let Some((key, ids)) = producers.iter().find(|(_, ids)| ids.len() > 1) {
        let id = ids[0];
        return Err(Error::new(
            ErrorCode::ExtractionIncomplete,
            format!(
                "extractor `{id}` produced canonical key `{key}` {} times; each declaration \
                 must have its own key, and a repeated one would silently replace the \
                 declaration it collides with",
                ids.len()
            ),
        )
        .with_detail(ErrorDetail::Symbol(key.to_string()))
        .with_detail(ErrorDetail::Extractor(id.to_string())));
    }

    // The signed policy decides scope, and it has to be enforced where symbols
    // are, not only where files are. An indexer reports every declaration in a
    // crate regardless of which files were inventoried, so a declaration in an
    // excluded directory still arrives as a candidate — and one that is never
    // file-attributed carries no module segment, so nothing upstream drops it.
    let in_scope = ScopeFilter::new(policy)?;

    let mut survivors: BTreeMap<SymbolKey, SymbolCandidate> = BTreeMap::new();
    for outcome in &ordered {
        for candidate in &outcome.candidates {
            if !policy.symbol_kinds.includes(candidate.node.kind) {
                continue;
            }
            if policy.generated_code == GeneratedCodePolicy::Exclude
                && matches!(candidate.node.origin, Origin::Generated { .. })
            {
                continue;
            }
            if !policy.include_test_code && candidate.is_test {
                continue;
            }
            if let Some(location) = &candidate.location {
                if !in_scope.allows(&location.path) {
                    continue;
                }
            }
            survivors.insert(candidate.node.key.clone(), candidate.clone());
        }
    }

    if !policy.include_test_code {
        drop_test_descendants(&mut survivors, &ordered);
    }
    drop_uninhabited_packages(&mut survivors);

    let present: BTreeSet<SymbolKey> = survivors.keys().cloned().collect();

    let mut nodes = Vec::with_capacity(survivors.len());
    let mut locations = BTreeMap::new();
    for (key, candidate) in survivors {
        let SymbolCandidate { mut node, location, is_test: _ } = candidate;

        // A node whose key does not render from its own kind and name would be
        // re-keyed by any adapter that normalizes first, turning one unchanged
        // declaration into a remove plus an add.
        node.check_key_agreement()?;

        // A parent the extractor could not name is not the same as no parent.
        // A trait impl for a type this repository does not declare has nothing
        // to point at — the `other:` segment names a foreign type — but the key
        // still records the module and package the impl was written in. Falling
        // back to the key's own ancestry keeps that method under its module
        // instead of stranding it beside the package roots.
        node.parent_key = match node.parent_key.take() {
            Some(parent) => nearest_surviving(&parent, &present),
            None => node.key.parent().and_then(|parent| nearest_surviving(&parent, &present)),
        };

        node.labels = policy.labels_for(&node.key);

        for reference in &mut node.resolved_type_references {
            if let TypeRefTarget::Resolved { symbol_key } = &reference.target {
                if !present.contains(symbol_key) {
                    // The relationship stays visible as an unresolved one. Dropping
                    // it would hide a real declaration edge behind a filter.
                    reference.target =
                        TypeRefTarget::External { moniker: symbol_key.as_str().to_string() };
                }
            }
        }

        if let Some(location) = location {
            locations.insert(key, location);
        }
        nodes.push(node);
    }

    Ok((Surface::new(policy.normalization_version, nodes), locations))
}

/// The nearest ancestor of `parent` that survived filtering, `parent` included.
///
/// The caller decides where the chain starts. Passing the extractor-reported
/// parent lets a parent identity that is not a textual prefix of the child still
/// resolve against real reported hierarchy; passing the child key's own parent
/// recovers ancestry when the extractor reported none.
pub(crate) fn nearest_surviving(
    parent: &SymbolKey,
    present: &BTreeSet<SymbolKey>,
) -> Option<SymbolKey> {
    std::iter::once(parent.clone())
        .chain(parent.ancestors())
        .find(|candidate| present.contains(candidate))
}

/// The signed policy's file scope, applied to a symbol's own source path.
///
/// One source of truth: the same `exclude` and `source_globs` the inventory
/// uses. A repository that opts its `examples/` back in gets those symbols
/// reviewed at both layers rather than only one.
struct ScopeFilter {
    exclude: globset::GlobSet,
}

impl ScopeFilter {
    fn new(policy: &Policy) -> Result<Self> {
        Ok(Self { exclude: crate::inventory::compile_globs(&policy.exclude)? })
    }

    /// Whether a repository-relative source path is in scope.
    ///
    /// Exclusions only. The policy's `roots` are deliberately not enforced here:
    /// a crate added outside every declared root would lose its file-attributed
    /// symbols while keeping its synthesized package node, which is a worse
    /// surface than either including or refusing it wholesale. An unrooted crate
    /// is an inventory question — it should be reported, not silently halved —
    /// and that decision is not this function's to make.
    fn allows(&self, path: &str) -> bool {
        !self.exclude.is_match(path)
    }
}

/// Drop everything declared inside a test container.
///
/// A `#[cfg(test)] mod tests;` is marked at its own declaration, but the module
/// body usually lives in another file whose contents carry no marker of their
/// own. Excluding the module without its descendants would leave a crate's test
/// functions in the surface as parentless roots — more confusing than leaving
/// them in. Ancestry is walked through `parent_key` rather than by key-string
/// prefix, because a filtered-out intermediate parent is reattached elsewhere.
fn drop_test_descendants(
    survivors: &mut BTreeMap<SymbolKey, SymbolCandidate>,
    outcomes: &[&ExtractorOutcome],
) {
    let mut test_keys: BTreeSet<SymbolKey> = BTreeSet::new();
    let mut parents: BTreeMap<SymbolKey, SymbolKey> = BTreeMap::new();
    for outcome in outcomes {
        for candidate in &outcome.candidates {
            if candidate.is_test {
                test_keys.insert(candidate.node.key.clone());
            }
            if let Some(parent) = &candidate.node.parent_key {
                parents.insert(candidate.node.key.clone(), parent.clone());
            }
        }
    }
    if test_keys.is_empty() {
        return;
    }
    survivors.retain(|key, _| {
        let mut current = key.clone();
        // Bounded by the ancestor chain, which shortens on every step.
        for _ in 0..64 {
            if test_keys.contains(&current) {
                return false;
            }
            match parents.get(&current) {
                Some(parent) => current = parent.clone(),
                None => break,
            }
        }
        true
    });
}

/// Drop a package node that no surviving declaration is inside.
///
/// A package node is derived, not observed: no indexer emits one, and the
/// adapter synthesizes it because the repository declares something in that
/// package. That derivation runs before any policy filter, so it answers a
/// question it cannot yet answer — a package whose every member the policy then
/// excludes keeps a node, and with it a review item, for vocabulary the policy
/// has just said is not reviewed. Re-deriving here applies the adapter's own
/// rule at the stage where the answer is finally known, so it holds for every
/// reason a member can be filtered — an `exclude` glob, a narrowed kind list,
/// generated code, test code — and is keyed to no particular package name.
///
/// A package that genuinely declares nothing needs no case of its own: the
/// adapter only synthesizes a node for a package that owns a definition, so an
/// empty package has no node here to drop, and this changes nothing for it.
///
/// Membership is read from the key rather than `parent_key`, because a package
/// is the root of its own key space: every non-local symbol it owns renders as
/// a descendant of it, whether or not the extractor reported the chain between.
/// Packages are excluded from the inhabitant set so that a package inhabited
/// only by other empty packages is itself empty.
fn drop_uninhabited_packages(survivors: &mut BTreeMap<SymbolKey, SymbolCandidate>) {
    let inhabited: BTreeSet<SymbolKey> = survivors
        .iter()
        .filter(|(_, candidate)| candidate.node.kind != SymbolKind::Package)
        .flat_map(|(key, _)| key.ancestors())
        .collect();
    survivors.retain(|key, candidate| {
        candidate.node.kind != SymbolKind::Package || inhabited.contains(key)
    });
}

/// Verify that extractor-reported coverage accounts for every in-scope file.
pub fn coverage_for(
    inventory: &Inventory,
    outcomes: &[ExtractorOutcome],
    policy: &Policy,
) -> CoverageReport {
    let processed: BTreeMap<String, BTreeSet<String>> = outcomes
        .iter()
        .map(|outcome| (outcome.extractor_id.clone(), outcome.processed_files.clone()))
        .collect();
    CoverageReport::build(inventory, &processed, policy)
}

/// Write the inspection-only sidecar for a completed scan.
pub fn write_sidecar(paths: &RepoPaths, result: &ScanResult) -> Result<()> {
    let sidecar = ScanSidecar {
        schema_version: SCAN_SCHEMA_VERSION,
        surface_digest: result.surface_digest.clone(),
        locations: result.locations.clone(),
    };
    crate::store::write_atomic(
        &paths.work_dir().join(SIDECAR_FILE),
        &to_canonical_bytes(&sidecar)?,
    )
}

/// Read the inspection-only sidecar, returning `None` when absent or stale.
///
/// The sidecar lives under repository control, so every way it could be wrong —
/// missing, malformed, a schema this build does not know, or describing some
/// other surface — reads as "no sidecar" rather than as data. `verify` ignores
/// this file entirely and reruns the extractors instead.
pub fn read_sidecar(paths: &RepoPaths, surface_digest: &str) -> Result<Option<ScanSidecar>> {
    let path = paths.work_dir().join(SIDECAR_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(Error::io(&path, err)),
    };
    let Ok(sidecar) = serde_json::from_slice::<ScanSidecar>(&bytes) else {
        return Ok(None);
    };
    if sidecar.schema_version != SCAN_SCHEMA_VERSION || sidecar.surface_digest != surface_digest {
        return Ok(None);
    }
    Ok(Some(sidecar))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::canonical::NORMALIZATION_VERSION;
    use crate::policy::{
        default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
        LabelBinding, SymbolKindPolicy, UnindexedFilePolicy, POLICY_FORMAT_VERSION,
    };
    use crate::symbol::{
        CanonicalNode, Shape, SymbolKind, TypeRefRole, TypeReference, Visibility,
    };

    fn policy() -> Policy {
        Policy {
            unsigned_allowance: Default::default(),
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
                preset: None,
                protocol: ExtractorProtocol::Native,
                command: vec!["true".into()],
                version_command: Vec::new(),
                pinned_version: "1.0.0".into(),
                output_path: None,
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

    fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
        let key = SymbolKey::new(key);
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent(),
            name: key.as_str().rsplit(':').next().unwrap_or("x").to_string(),
            key,
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A thing.".into()),
            extended_documentation: None,
            doc_links: Vec::new(),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn candidate(key: &str, kind: SymbolKind) -> SymbolCandidate {
        SymbolCandidate { node: node(key, kind), location: None , is_test: false}
    }

    fn located(key: &str, kind: SymbolKind, path: &str, line: u32) -> SymbolCandidate {
        SymbolCandidate {
            is_test: false,
            node: node(key, kind),
            location: Some(SourceLocation {
                path: path.into(),
                start_line: line,
                start_column: 0,
            }),
        }
    }

    fn outcome(id: &str, candidates: Vec<SymbolCandidate>) -> ExtractorOutcome {
        ExtractorOutcome {
            extractor_id: id.into(),
            resolved_version: "1.0.0".into(),
            processed_files: BTreeSet::new(),
            candidates,
            diagnostics: Vec::new(),
            supports_generated_origin: true,
        }
    }

    fn keys(surface: &Surface) -> Vec<String> {
        surface.nodes.iter().map(|n| n.key.to_string()).collect()
    }

    #[test]
    fn local_bindings_are_filtered_and_parameters_are_kept() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::fn:run", SymbolKind::Function),
                candidate("rust::fn:run/param:input", SymbolKind::Parameter),
                candidate("rust::fn:run/local:scratch", SymbolKind::Local),
            ],
        )];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        assert_eq!(
            keys(&surface),
            vec!["rust::fn:run".to_string(), "rust::fn:run/param:input".to_string()]
        );
    }

    #[test]
    fn a_package_whose_every_member_is_excluded_leaves_with_them() {
        // The package node carries no location of its own, so the scope filter
        // cannot reach it directly; it goes because nothing is left inside it.
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:kept", SymbolKind::Package),
                located("rust::pkg:kept/struct:A", SymbolKind::Struct, "crates/kept/src/a.rs", 1),
                candidate("rust::pkg:gone-testkit", SymbolKind::Package),
                located(
                    "rust::pkg:gone-testkit/struct:B",
                    SymbolKind::Struct,
                    "crates/gone-testkit/src/b.rs",
                    1,
                ),
            ],
        )];

        let mut narrowed = policy();
        narrowed.exclude.push("**/*-testkit/**".into());
        let (surface, _) = build_surface(&narrowed, &outcomes).unwrap();
        assert_eq!(
            keys(&surface),
            vec!["rust::pkg:kept".to_string(), "rust::pkg:kept/struct:A".to_string()]
        );
    }

    #[test]
    fn a_package_survives_on_one_surviving_member() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:mixed", SymbolKind::Package),
                located(
                    "rust::pkg:mixed/struct:Public",
                    SymbolKind::Struct,
                    "crates/mixed/src/lib.rs",
                    1,
                ),
                located(
                    "rust::pkg:mixed/struct:Hidden",
                    SymbolKind::Struct,
                    "crates/mixed/hidden/h.rs",
                    1,
                ),
            ],
        )];

        let mut narrowed = policy();
        narrowed.exclude.push("**/hidden/**".into());
        let (surface, _) = build_surface(&narrowed, &outcomes).unwrap();
        assert_eq!(
            keys(&surface),
            vec!["rust::pkg:mixed".to_string(), "rust::pkg:mixed/struct:Public".to_string()]
        );
    }

    #[test]
    fn a_package_with_no_members_at_all_is_not_a_case_of_its_own() {
        // The adapter synthesizes a package node only for a package that owns a
        // definition, so a genuinely empty package never reaches this stage. If
        // one ever did — a hand-written outcome, a future extractor — it is
        // uninhabited by the same rule and drops for the same reason: an empty
        // package declares no vocabulary, so there is nothing in it to review.
        let outcomes =
            vec![outcome("rust", vec![candidate("rust::pkg:hollow", SymbolKind::Package)])];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        assert!(keys(&surface).is_empty(), "{:?}", keys(&surface));
    }

    #[test]
    fn a_package_emptied_by_the_kind_filter_leaves_too() {
        // Not keyed to `exclude`: any filter that removes the last member takes
        // the package with it.
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:fns", SymbolKind::Package),
                located("rust::pkg:fns/fn:run", SymbolKind::Function, "crates/fns/src/lib.rs", 1),
            ],
        )];

        let mut structs_only = policy();
        structs_only.symbol_kinds = SymbolKindPolicy { included: vec![SymbolKind::Struct] };
        let (surface, _) = build_surface(&structs_only, &outcomes).unwrap();
        assert!(keys(&surface).is_empty(), "{:?}", keys(&surface));
    }

    #[test]
    fn generated_nodes_follow_the_generated_code_policy() {
        let mut generated = candidate("rust::struct:Wire", SymbolKind::Struct);
        generated.node.origin = Origin::Generated { generator: Some("prost".into()) };
        let outcomes = vec![outcome(
            "rust",
            vec![candidate("rust::struct:Hand", SymbolKind::Struct), generated],
        )];

        let mut excluding = policy();
        excluding.generated_code = GeneratedCodePolicy::Exclude;
        let (surface, _) = build_surface(&excluding, &outcomes).unwrap();
        assert_eq!(keys(&surface), vec!["rust::struct:Hand".to_string()]);

        for kept in [GeneratedCodePolicy::Include, GeneratedCodePolicy::Require] {
            let mut including = policy();
            including.generated_code = kept;
            let (surface, _) = build_surface(&including, &outcomes).unwrap();
            assert_eq!(
                keys(&surface),
                vec!["rust::struct:Hand".to_string(), "rust::struct:Wire".to_string()],
                "{kept:?}"
            );
        }
    }

    #[test]
    fn a_filtered_parent_reparents_its_child_to_the_nearest_survivor() {
        // `mod:inner` is dropped by the kind filter; `struct:Deep` must attach to
        // the surviving `pkg:a` rather than dangle at a key nobody reports.
        let mut restricted = policy();
        restricted.symbol_kinds = SymbolKindPolicy {
            included: vec![SymbolKind::Package, SymbolKind::Struct],
        };
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:a", SymbolKind::Package),
                candidate("rust::pkg:a/mod:inner", SymbolKind::Module),
                candidate("rust::pkg:a/mod:inner/struct:Deep", SymbolKind::Struct),
            ],
        )];
        let (surface, _) = build_surface(&restricted, &outcomes).unwrap();
        let deep = surface.get(&SymbolKey::new("rust::pkg:a/mod:inner/struct:Deep")).unwrap();
        assert_eq!(deep.parent_key, Some(SymbolKey::new("rust::pkg:a")));
    }

    #[test]
    fn a_child_with_no_surviving_ancestor_has_no_parent() {
        let mut restricted = policy();
        restricted.symbol_kinds = SymbolKindPolicy { included: vec![SymbolKind::Struct] };
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:a", SymbolKind::Package),
                candidate("rust::pkg:a/mod:inner", SymbolKind::Module),
                candidate("rust::pkg:a/mod:inner/struct:Deep", SymbolKind::Struct),
            ],
        )];
        let (surface, _) = build_surface(&restricted, &outcomes).unwrap();
        assert_eq!(keys(&surface), vec!["rust::pkg:a/mod:inner/struct:Deep".to_string()]);
        assert_eq!(surface.nodes[0].parent_key, None);
    }

    #[test]
    fn a_node_that_reports_no_parent_is_reattached_from_its_own_key() {
        // The extractor could not name a parent, but the key records one.
        let mut orphan = candidate("rust::pkg:a/mod:inner/struct:Deep", SymbolKind::Struct);
        orphan.node.parent_key = None;
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:a", SymbolKind::Package),
                candidate("rust::pkg:a/mod:inner", SymbolKind::Module),
                orphan,
            ],
        )];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        let deep = surface.get(&SymbolKey::new("rust::pkg:a/mod:inner/struct:Deep")).unwrap();
        assert_eq!(deep.parent_key, Some(SymbolKey::new("rust::pkg:a/mod:inner")));
    }

    #[test]
    fn a_trait_impl_on_a_foreign_type_lands_under_its_module() {
        // `impl IntoContactAuthors for &'a Vec<PublicKey>`: the `other:` segment
        // names a type this repository does not declare, so no node carries that
        // key and the extractor reports no parent. The module above it is real.
        let mut method = candidate(
            "rust::pkg:fava/mod:query/other:&'a Vec/method:into_contact_authors#IntoContactAuthors",
            SymbolKind::Method,
        );
        method.node.name = "into_contact_authors".into();
        method.node.disambiguator = Some("IntoContactAuthors".into());
        method.node.parent_key = None;
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::pkg:fava", SymbolKind::Package),
                candidate("rust::pkg:fava/mod:query", SymbolKind::Module),
                method,
            ],
        )];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        let method = surface
            .get(&SymbolKey::new(
                "rust::pkg:fava/mod:query/other:&'a Vec/method:into_contact_authors#IntoContactAuthors",
            ))
            .unwrap();
        assert_eq!(method.parent_key, Some(SymbolKey::new("rust::pkg:fava/mod:query")));
    }

    #[test]
    fn a_package_root_stays_a_root() {
        // `rust::` is the language root, not a declaration; nothing reports it,
        // so reattaching from the key must leave a package where it is.
        let mut package = candidate("rust::pkg:a", SymbolKind::Package);
        package.node.parent_key = None;
        // A member, because a package nothing survives inside does not enter
        // the surface at all and there would be no node left to ask about.
        let member = candidate("rust::pkg:a/struct:A", SymbolKind::Struct);
        let outcomes = vec![outcome("rust", vec![package, member])];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        assert_eq!(surface.get(&SymbolKey::new("rust::pkg:a")).unwrap().parent_key, None);
    }

    #[test]
    fn a_node_that_reports_no_parent_and_has_no_surviving_ancestor_stays_a_root() {
        let mut orphan = candidate("rust::pkg:gone/mod:missing/struct:Deep", SymbolKind::Struct);
        orphan.node.parent_key = None;
        let (surface, _) = build_surface(&policy(), &[outcome("rust", vec![orphan])]).unwrap();
        assert_eq!(surface.nodes[0].parent_key, None);
    }

    #[test]
    fn a_surviving_parent_is_left_alone() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::struct:A", SymbolKind::Struct),
                candidate("rust::struct:A/field:b", SymbolKind::Field),
            ],
        )];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        let field = surface.get(&SymbolKey::new("rust::struct:A/field:b")).unwrap();
        assert_eq!(field.parent_key, Some(SymbolKey::new("rust::struct:A")));
    }

    #[test]
    fn labels_land_on_the_exact_key_only() {
        let mut labelled = policy();
        labelled.labels = vec![LabelBinding {
            symbol_key: SymbolKey::new("rust::struct:A"),
            values: vec!["public-api".into(), "audited".into()],
        }];
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::struct:A", SymbolKind::Struct),
                candidate("rust::struct:A/field:b", SymbolKind::Field),
                candidate("rust::struct:AB", SymbolKind::Struct),
            ],
        )];
        let (surface, _) = build_surface(&labelled, &outcomes).unwrap();
        assert_eq!(
            surface.get(&SymbolKey::new("rust::struct:A")).unwrap().labels,
            vec!["audited".to_string(), "public-api".to_string()]
        );
        // Neither a child nor a key with the label's key as a prefix inherits it.
        assert!(surface.get(&SymbolKey::new("rust::struct:A/field:b")).unwrap().labels.is_empty());
        assert!(surface.get(&SymbolKey::new("rust::struct:AB")).unwrap().labels.is_empty());
    }

    #[test]
    fn extractor_supplied_labels_are_replaced_by_signed_ones() {
        let mut forged = candidate("rust::struct:A", SymbolKind::Struct);
        forged.node.labels = vec!["approved-by-me".into()];
        let (surface, _) = build_surface(&policy(), &[outcome("rust", vec![forged])]).unwrap();
        assert!(surface.nodes[0].labels.is_empty());
    }

    #[test]
    fn a_reference_to_a_filtered_target_is_downgraded_not_dropped() {
        let mut restricted = policy();
        restricted.symbol_kinds =
            SymbolKindPolicy { included: vec![SymbolKind::Struct, SymbolKind::Field] };
        let mut holder = candidate("rust::struct:A/field:b", SymbolKind::Field);
        holder.node.resolved_type_references = vec![
            TypeReference {
                role: TypeRefRole::DeclaredType,
                text: "Hidden<T>".into(),
                target: TypeRefTarget::Resolved {
                    symbol_key: SymbolKey::new("rust::mod:m/struct:Hidden"),
                },
            },
            TypeReference {
                role: TypeRefRole::Bound,
                text: "A".into(),
                target: TypeRefTarget::Resolved { symbol_key: SymbolKey::new("rust::struct:A") },
            },
        ];
        let outcomes = vec![outcome(
            "rust",
            vec![candidate("rust::struct:A", SymbolKind::Struct), holder],
        )];

        let (surface, _) = build_surface(&restricted, &outcomes).unwrap();
        let field = surface.get(&SymbolKey::new("rust::struct:A/field:b")).unwrap();
        assert_eq!(field.resolved_type_references.len(), 2);
        let hidden = field
            .resolved_type_references
            .iter()
            .find(|r| r.text == "Hidden<T>")
            .expect("the reference survives filtering");
        assert_eq!(
            hidden.target,
            TypeRefTarget::External { moniker: "rust::mod:m/struct:Hidden".into() }
        );
        let resolved = field
            .resolved_type_references
            .iter()
            .find(|r| r.text == "A")
            .expect("an in-surface target stays resolved");
        assert_eq!(
            resolved.target,
            TypeRefTarget::Resolved { symbol_key: SymbolKey::new("rust::struct:A") }
        );
    }

    #[test]
    fn one_key_from_two_extractors_is_extraction_incomplete() {
        let outcomes = vec![
            outcome("ts", vec![candidate("rust::struct:A", SymbolKind::Struct)]),
            outcome("rust", vec![candidate("rust::struct:A", SymbolKind::Struct)]),
        ];
        let err = build_surface(&policy(), &outcomes).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("rust::struct:A"), "{}", err.message);
        assert!(err.message.contains("rust"), "{}", err.message);
        assert!(err.message.contains("ts"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Extractor("rust".into())));
        assert!(err.details.contains(&ErrorDetail::Extractor("ts".into())));
    }

    /// One extractor emitting a key twice used to pass the ownership check (one
    /// id, one-element set) and then overwrite in `survivors`, deleting a real
    /// declaration with no diff item and no error.
    #[test]
    fn a_key_repeated_within_one_extractor_is_extraction_incomplete() {
        let mut second = candidate("rust::struct:A", SymbolKind::Struct);
        second.node.summary = Some("A different declaration that happens to collide.".into());
        let outcomes = vec![outcome(
            "rust",
            vec![candidate("rust::struct:A", SymbolKind::Struct), second],
        )];
        let err = build_surface(&policy(), &outcomes).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("rust::struct:A"), "{}", err.message);
        assert!(err.message.contains("2 times"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Symbol("rust::struct:A".into())));
        assert!(err.details.contains(&ErrorDetail::Extractor("rust".into())));
    }

    /// The duplicate is counted before the kind filter, so a repeat that would
    /// have been filtered out is still a broken extractor.
    #[test]
    fn a_repeated_key_is_reported_even_for_a_filtered_kind() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::fn:run/local:x", SymbolKind::Local),
                candidate("rust::fn:run/local:x", SymbolKind::Local),
            ],
        )];
        let err = build_surface(&policy(), &outcomes).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
    }

    /// Two extractors keep the more specific diagnosis.
    #[test]
    fn a_cross_extractor_duplicate_still_names_both_extractors() {
        let outcomes = vec![
            outcome(
                "rust",
                vec![
                    candidate("rust::struct:A", SymbolKind::Struct),
                    candidate("rust::struct:A", SymbolKind::Struct),
                ],
            ),
            outcome("ts", vec![candidate("rust::struct:A", SymbolKind::Struct)]),
        ];
        let err = build_surface(&policy(), &outcomes).unwrap_err();
        assert!(err.message.contains("more than one extractor"), "{}", err.message);
    }

    #[test]
    fn distinct_keys_from_one_extractor_are_untouched() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::struct:A", SymbolKind::Struct),
                candidate("rust::struct:B", SymbolKind::Struct),
            ],
        )];
        let (surface, _) = build_surface(&policy(), &outcomes).unwrap();
        assert_eq!(surface.len(), 2);
    }

    /// A node keyed from an unnormalized name disagrees with its own key, and a
    /// later adapter that normalizes first would re-key it into remove+add.
    #[test]
    fn a_key_that_disagrees_with_its_own_name_is_extraction_incomplete() {
        let mut decomposed = candidate("rust::struct:cafe\u{301}", SymbolKind::Struct);
        decomposed.node.name = "cafe\u{301}".into();
        let err = build_surface(&policy(), &[outcome("rust", vec![decomposed])]).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
        assert!(err.message.contains("cafe\u{301}"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Symbol("rust::struct:cafe\u{301}".into())));

        // Keyed from the normalized name, the same declaration is accepted.
        let mut composed = candidate("rust::struct:caf\u{e9}", SymbolKind::Struct);
        composed.node.name = "cafe\u{301}".into();
        let (surface, _) = build_surface(&policy(), &[outcome("rust", vec![composed])]).unwrap();
        assert_eq!(surface.nodes[0].name, "caf\u{e9}");
    }

    #[test]
    fn a_key_built_from_unnormalized_whitespace_is_extraction_incomplete() {
        let mut spaced = candidate("rust::struct:a  b", SymbolKind::Struct);
        spaced.node.name = "a  b".into();
        let err = build_surface(&policy(), &[outcome("rust", vec![spaced])]).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);
    }

    /// An invisible character in a name is escaped for the reviewer, so a key
    /// built from the raw name no longer agrees with it.
    #[test]
    fn a_key_built_from_an_unescaped_invisible_name_is_extraction_incomplete() {
        let mut deceptive = candidate("rust::struct:admin\u{200b}Check", SymbolKind::Struct);
        deceptive.node.name = "admin\u{200b}Check".into();
        let err = build_surface(&policy(), &[outcome("rust", vec![deceptive])]).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionIncomplete);

        let mut escaped =
            candidate("rust::struct:admin\\u{200B}Check", SymbolKind::Struct);
        escaped.node.name = "admin\u{200b}Check".into();
        let (surface, _) = build_surface(&policy(), &[outcome("rust", vec![escaped])]).unwrap();
        // The reviewer sees the escape, and it is distinct from a plain name.
        assert_eq!(surface.nodes[0].name, "admin\\u{200B}Check");
    }

    #[test]
    fn identical_outcomes_produce_identical_bytes() {
        let outcomes = vec![outcome(
            "rust",
            vec![
                candidate("rust::struct:A", SymbolKind::Struct),
                candidate("rust::struct:A/field:b", SymbolKind::Field),
            ],
        )];
        let (first, _) = build_surface(&policy(), &outcomes).unwrap();
        let (second, _) = build_surface(&policy(), &outcomes).unwrap();
        assert_eq!(first.canonicalize().unwrap().0, second.canonicalize().unwrap().0);
    }

    #[test]
    fn outcome_and_candidate_order_do_not_change_the_digest() {
        let rust = vec![
            candidate("rust::struct:A", SymbolKind::Struct),
            candidate("rust::struct:A/field:b", SymbolKind::Field),
        ];
        let ts = vec![candidate("ts::iface:Reader", SymbolKind::Interface)];

        let forward =
            vec![outcome("rust", rust.clone()), outcome("ts", ts.clone())];
        let reversed = vec![
            outcome("ts", ts),
            outcome("rust", rust.into_iter().rev().collect()),
        ];

        let (a, _) = build_surface(&policy(), &forward).unwrap();
        let (b, _) = build_surface(&policy(), &reversed).unwrap();
        assert_eq!(a.canonicalize().unwrap(), b.canonicalize().unwrap());
        assert_eq!(a.len(), 3);
    }

    #[test]
    fn locations_are_collected_but_never_reach_the_surface_bytes() {
        let with_a = vec![outcome(
            "rust",
            vec![located("rust::struct:A", SymbolKind::Struct, "src/a.rs", 3)],
        )];
        let with_b = vec![outcome(
            "rust",
            vec![located("rust::struct:A", SymbolKind::Struct, "src/moved.rs", 91)],
        )];

        let (first, first_locations) = build_surface(&policy(), &with_a).unwrap();
        let (second, second_locations) = build_surface(&policy(), &with_b).unwrap();

        assert_eq!(
            first_locations[&SymbolKey::new("rust::struct:A")],
            SourceLocation { path: "src/a.rs".into(), start_line: 3, start_column: 0 }
        );
        assert_ne!(first_locations, second_locations);
        assert_eq!(first.canonicalize().unwrap(), second.canonicalize().unwrap());

        let bytes = String::from_utf8(first.canonicalize().unwrap().0).unwrap();
        assert!(!bytes.contains("src/a.rs"), "{bytes}");
        assert!(!bytes.contains("start_line"), "{bytes}");
    }

    #[test]
    fn a_filtered_node_contributes_no_location() {
        let outcomes = vec![outcome(
            "rust",
            vec![located("rust::fn:run/local:x", SymbolKind::Local, "src/a.rs", 1)],
        )];
        let (_, locations) = build_surface(&policy(), &outcomes).unwrap();
        assert!(locations.is_empty());
    }

    fn result_with(digest: &str, locations: BTreeMap<SymbolKey, SourceLocation>) -> ScanResult {
        ScanResult {
            surface: Surface::empty(NORMALIZATION_VERSION),
            surface_bytes: Vec::new(),
            surface_digest: digest.into(),
            policy_digest: "p".into(),
            coverage: CoverageReport { files: Vec::new(), issues: Vec::new() },
            locations,
            diagnostics: Vec::new(),
            resolved_versions: BTreeMap::new(),
        }
    }

    #[test]
    fn sidecar_round_trips_for_a_matching_digest() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let mut locations = BTreeMap::new();
        locations.insert(
            SymbolKey::new("rust::struct:A"),
            SourceLocation { path: "src/a.rs".into(), start_line: 3, start_column: 4 },
        );

        let result = result_with("abc123", locations.clone());
        write_sidecar(&paths, &result).unwrap();

        let read = read_sidecar(&paths, "abc123").unwrap().expect("sidecar is present");
        assert_eq!(read.schema_version, SCAN_SCHEMA_VERSION);
        assert_eq!(read.locations, locations);
    }

    #[test]
    fn a_sidecar_for_another_surface_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        write_sidecar(&paths, &result_with("abc123", BTreeMap::new())).unwrap();
        assert!(read_sidecar(&paths, "different").unwrap().is_none());
    }

    #[test]
    fn an_absent_malformed_or_future_sidecar_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        assert!(read_sidecar(&paths, "abc123").unwrap().is_none());

        let path = paths.work_dir().join(SIDECAR_FILE);
        crate::store::write_atomic(&path, b"{ not json").unwrap();
        assert!(read_sidecar(&paths, "abc123").unwrap().is_none());

        crate::store::write_atomic(
            &path,
            br#"{"schema_version":99,"surface_digest":"abc123","locations":{}}"#,
        )
        .unwrap();
        assert!(read_sidecar(&paths, "abc123").unwrap().is_none());
    }

    #[test]
    fn sidecar_bytes_are_canonical_and_stable() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let mut locations = BTreeMap::new();
        for (key, path) in [("rust::struct:Z", "src/z.rs"), ("rust::struct:A", "src/a.rs")] {
            locations.insert(
                SymbolKey::new(key),
                SourceLocation { path: path.into(), start_line: 0, start_column: 0 },
            );
        }
        write_sidecar(&paths, &result_with("abc", locations)).unwrap();
        let text =
            String::from_utf8(std::fs::read(paths.work_dir().join(SIDECAR_FILE)).unwrap())
                .unwrap();
        // Canonical JSON sorts members, so insertion order never reaches disk.
        assert!(
            text.find("rust::struct:A").unwrap() < text.find("rust::struct:Z").unwrap(),
            "{text}"
        );
    }

    #[test]
    fn coverage_for_uses_what_each_extractor_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "fn a() {}").unwrap();
        std::fs::write(dir.path().join("src/b.rs"), "fn b() {}").unwrap();
        let policy = policy();
        let inventory = Inventory::build(dir.path(), &policy).unwrap();

        let mut reported = outcome("rust", Vec::new());
        reported.processed_files = ["src/a.rs".to_string()].into_iter().collect();
        let report = coverage_for(&inventory, &[reported.clone()], &policy);
        assert_eq!(
            report.issues,
            vec![CoverageIssue::Unindexed {
                path: "src/b.rs".into(),
                extractor_id: "rust".into()
            }]
        );

        let mut complete = reported;
        complete.processed_files.insert("src/b.rs".to_string());
        assert!(coverage_for(&inventory, &[complete], &policy).issues.is_empty());
    }

    #[test]
    fn unsafe_extractor_ids_are_refused_before_any_process_runs() {
        for id in ["", ".", "..", "../escape", "a/b", "a\\b"] {
            let err = reject_unsafe_extractor_id(id).unwrap_err();
            assert_eq!(err.code, ErrorCode::PolicyInvalid, "{id}");
        }
        reject_unsafe_extractor_id("rust-analyzer.scip").unwrap();
    }

    #[test]
    fn scan_fails_on_an_uncovered_file_before_running_extractors() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "fn a() {}").unwrap();
        std::fs::write(dir.path().join("src/tool.py"), "def a(): pass").unwrap();

        let mut policy = policy();
        // A command that would fail loudly if extraction were ever reached.
        policy.extractors[0].command = vec!["/nonexistent/symbol-gate-test".into()];

        let err = scan(&RepoPaths::new(dir.path()), &policy).unwrap_err();
        assert_eq!(err.code, ErrorCode::CoverageUncovered);
        assert!(err.message.contains("src/tool.py"), "{}", err.message);
    }

    #[test]
    fn scan_rejects_an_invalid_policy_before_touching_the_filesystem() {
        let mut broken = policy();
        broken.roots.clear();
        let err = scan(&RepoPaths::new("/nonexistent/repo"), &broken).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
    }
}
