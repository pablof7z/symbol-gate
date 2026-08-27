//! Conformance fixtures: what each first-party preset actually reports.
//!
//! Symbol Gate cannot prove that a SCIP indexer emitted every declaration in a
//! file. Nothing in a SCIP index says "these are all of them", so a declaration
//! class an indexer silently omits leaves a hole in the reviewed vocabulary that
//! no internal consistency check would ever find. This suite is the mitigation:
//! fixture repositories with a hand-known census of declarations, indexed by the
//! real preset command, asserted symbol by symbol.
//!
//! Every assertion names the exact symbol it expects, because a failure here
//! means the reviewed surface lost a declaration class and the first question is
//! always "which one".
//!
//! # If one of these tests fails
//!
//! Either the indexer regressed, the adapter regressed, or the fixture changed.
//! Fix the extractor, or record the loss in the extractor coverage limits — never
//! weaken an assertion to make it pass. A weakened assertion here is
//! indistinguishable from the silent omission the suite exists to catch.
//!
//! # Known limits this suite deliberately does not assert
//!
//! These are observed, documented behaviours of the current presets, not
//! failures. They are listed here so that the gap between "asserted" and
//! "claimed" stays visible; each test prints an OBSERVED block naming them.
//!
//! - **No `SymbolKind::Package` node exists for either preset.** A bare package
//!   symbol declares nothing reviewable and is skipped by the adapter, so package
//!   identity lives only in the `pkg:` segment of every key. Asserted here as key
//!   identity rather than as a node.
//! - **rust-analyzer yields no type references at all**, so no Rust node carries
//!   a `Resolved` target. rust-analyzer emits a signature with zero occurrences
//!   and no relationships; see the adapter's module header.
//! - **A reference to a sibling crate is `External`, never `Resolved`**, even
//!   when the target is a node in this same surface.
//! - **scip-typescript reports no visibility**, so a `private` member is
//!   indistinguishable from a public one in the TypeScript surface.
//! - **scip-typescript attaches no summary to a module**, even when the file
//!   opens with a TSDoc block.
//! - **scip-typescript gives a generic parameter no ordinal**, where
//!   rust-analyzer does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use symbol_gate_core::onboarding::{self, InitOptions};
use symbol_gate_core::policy::Policy;
use symbol_gate_core::scan::{self, ScanResult};
use symbol_gate_core::store::RepoPaths;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{CanonicalNode, SymbolKey, SymbolKind, TypeRefTarget};

// ---------------------------------------------------------------------------
// Fixture staging
// ---------------------------------------------------------------------------

/// The fixture repository directory, or `None` when fixtures are not present.
fn fixtures_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("fixtures");
    dir.canonicalize().ok().filter(|dir| dir.is_dir())
}

/// Copy a fixture into a scratch directory.
///
/// Scanning scaffolds a policy and writes an index under `.symbol-gate/`, so it
/// runs on a copy: a conformance test must never leave state in the fixture it
/// asserts against, and must never be affected by state a previous run left.
fn stage(name: &str) -> Option<(tempfile::TempDir, RepoPaths)> {
    let source = fixtures_dir()?.join(name);
    if !source.is_dir() {
        eprintln!("SKIP: fixture `{name}` is not present at {}", source.display());
        return None;
    }
    let temp = tempfile::tempdir().expect("scratch directory");
    let root = temp.path().join(name);
    copy_tree(&source, &root).expect("copy fixture into scratch");
    let root = root.canonicalize().expect("canonical staged root");
    Some((temp, RepoPaths::new(root)))
}

/// Recursively copy a directory tree, following no symlinks.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Stage a fixture and scaffold a policy configuring exactly one preset.
///
/// Returns `None` — with a printed reason — when the fixture is absent or the
/// preset's indexer is not installed, so an incomplete toolchain skips rather
/// than fabricating a pass. A scan that runs but fails is a hard failure: that
/// is a real regression, not a missing tool.
fn prepare(name: &str, preset: &str) -> Option<(tempfile::TempDir, RepoPaths, Policy)> {
    let (temp, paths) = stage(name)?;
    let options =
        InitOptions { roots: Vec::new(), presets: vec![preset.to_string()], force: true };
    let outcome = match onboarding::init(&paths, &options) {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("SKIP: {name}/{preset}: init failed: {}", err.message);
            return None;
        }
    };
    // A preset whose indexer is missing is reported as needing confirmation and
    // left out of the policy, which would otherwise scan to an empty surface.
    if !outcome.needs_confirmation.is_empty() {
        for request in &outcome.needs_confirmation {
            eprintln!(
                "SKIP: {name}/{preset}: indexer for `{}` unavailable: {}",
                request.subject, request.reason
            );
        }
        return None;
    }
    let policy = onboarding::load_policy(&paths).expect("scaffolded policy loads");
    Some((temp, paths, policy))
}

/// Run one scan, failing loudly on any extraction or coverage error.
fn run_scan(label: &str, paths: &RepoPaths, policy: &Policy) -> ScanResult {
    match scan::scan(paths, policy) {
        Ok(result) => result,
        Err(err) => panic!("{label}: scan failed ({:?}): {}", err.code, err.message),
    }
}

// ---------------------------------------------------------------------------
// Assertion helpers
// ---------------------------------------------------------------------------

/// Require one exact symbol, of one exact kind, to be in the surface.
///
/// The panic names the symbol and the declaration class it stands for, so a
/// failure says which part of the vocabulary went missing.
#[track_caller]
fn require<'a>(
    surface: &'a Surface,
    key: &str,
    kind: SymbolKind,
    stands_for: &str,
) -> &'a CanonicalNode {
    let node = surface.get(&SymbolKey::new(key)).unwrap_or_else(|| {
        panic!(
            "missing {stands_for}: no node `{key}`.\n\
             The preset did not report this declaration. Nearest keys reported:\n{}",
            nearest(surface, key)
        )
    });
    assert_eq!(
        node.kind, kind,
        "{stands_for}: `{key}` was reported as {:?}, expected {kind:?}",
        node.kind
    );
    node
}

/// The keys sharing the longest prefix with a missing key, to make a gap legible.
fn nearest(surface: &Surface, key: &str) -> String {
    let parent = key.rsplit_once('/').map(|(head, _)| head).unwrap_or(key);
    let mut lines: Vec<String> = surface
        .nodes
        .iter()
        .filter(|node| node.key.as_str().starts_with(parent))
        .map(|node| format!("  {:?}\t{}", node.kind, node.key))
        .collect();
    if lines.is_empty() {
        lines = surface.nodes.iter().take(20).map(|n| format!("  {:?}\t{}", n.kind, n.key)).collect();
    }
    lines.join("\n")
}

/// Require a node to be absent, naming what its presence would mean.
#[track_caller]
fn require_absent(surface: &Surface, key: &str, why: &str) {
    assert!(
        surface.get(&SymbolKey::new(key)).is_none(),
        "`{key}` is in the surface but must not be: {why}"
    );
}

/// Every node whose parent is the given key.
fn children<'a>(surface: &'a Surface, key: &str) -> Vec<&'a CanonicalNode> {
    surface.children_of(&SymbolKey::new(key))
}

/// The `<tag>:<name>` segments of a canonical key, in order.
fn segments(key: &SymbolKey) -> Vec<&str> {
    match key.as_str().split_once("::") {
        Some((_, rest)) if !rest.is_empty() => rest.split('/').collect(),
        _ => Vec::new(),
    }
}

/// Kind counts across a surface, for the observation block.
fn census(surface: &Surface) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for node in &surface.nodes {
        *counts.entry(node.kind.wire_name()).or_default() += 1;
    }
    counts
}

// ---------------------------------------------------------------------------
// Structural invariants, asserted for every preset
// ---------------------------------------------------------------------------

/// Assertions that must hold for any preset's surface, whatever the language.
fn assert_structural_invariants(label: &str, surface: &Surface) {
    let keys: BTreeSet<&SymbolKey> = surface.nodes.iter().map(|node| &node.key).collect();

    // No dangling hierarchy: a parent is a real node or nothing at all. Filtering
    // may reattach a node to a surviving ancestor or to nothing; it may never
    // leave it pointing at a key that does not exist.
    for node in &surface.nodes {
        if let Some(parent) = &node.parent_key {
            assert!(
                keys.contains(parent),
                "{label}: `{}` names parent `{parent}`, which is not a node in the surface",
                node.key
            );
        }
    }

    // A parent key is also a key prefix: hierarchy follows identity, so a parent
    // can never be some unrelated node the extractor decided to attach to.
    for node in &surface.nodes {
        if let Some(parent) = &node.parent_key {
            assert!(
                node.key.as_str().starts_with(parent.as_str()),
                "{label}: `{}` claims parent `{parent}`, which is not a prefix of its key",
                node.key
            );
        }
    }

    // No invented category: every key segment's tag is a real declaration class.
    // A label, a visibility, or a doc category turned into a path element would
    // show up here as a tag no `SymbolKind` claims.
    let tags: BTreeSet<&str> = SymbolKind::all().iter().map(|kind| kind.tag()).collect();
    for node in &surface.nodes {
        for segment in segments(&node.key) {
            let (tag, _) = segment
                .split_once(':')
                .unwrap_or_else(|| panic!("{label}: key segment `{segment}` has no kind tag"));
            assert!(
                tags.contains(tag),
                "{label}: `{}` contains segment `{segment}`, whose tag `{tag}` is not a \
                 declaration class; a category became a parent",
                node.key
            );
        }
    }

    // Locals are excluded by the default policy and must never survive as a node
    // or as a path element of one.
    for node in &surface.nodes {
        assert_ne!(node.kind, SymbolKind::Local, "{label}: local `{}` is reviewable", node.key);
        assert_ne!(node.kind, SymbolKind::Other, "{label}: unclassified `{}` is reviewable", node.key);
        for segment in segments(&node.key) {
            assert!(
                !segment.starts_with("local:"),
                "{label}: `{}` is keyed under a local binding",
                node.key
            );
        }
    }

    // Every reported parameter carries the two things parameter review needs: a
    // position among its siblings and, where the language declares one, a type.
    for node in &surface.nodes {
        if node.kind == SymbolKind::Parameter {
            assert!(
                node.position_within_parent.is_some(),
                "{label}: parameter `{}` has no position_within_parent; parameter review \
                 cannot tell a reorder from a rename without it",
                node.key
            );
        }
    }

    // A resolved reference must point at something that is actually here.
    for node in &surface.nodes {
        for reference in &node.resolved_type_references {
            if let TypeRefTarget::Resolved { symbol_key } = &reference.target {
                assert!(
                    keys.contains(symbol_key),
                    "{label}: `{}` resolves a {:?} reference to `{symbol_key}`, which is not \
                     in the surface",
                    node.key,
                    reference.role
                );
            }
        }
    }
}

/// Assert that package identity survives into every key.
///
/// Neither preset emits a `SymbolKind::Package` *node* — the adapter skips a bare
/// package symbol as declaring nothing reviewable — so this is the form in which
/// crate and package identity is actually checkable.
fn assert_package_identity(label: &str, surface: &Surface, expected: &[&str]) {
    let found: BTreeSet<&str> = surface
        .nodes
        .iter()
        .filter_map(|node| segments(&node.key).first().copied())
        .filter(|segment| segment.starts_with("pkg:"))
        .collect();
    for package in expected {
        assert!(
            found.contains(package),
            "{label}: no node is keyed under package segment `{package}`; found {found:?}"
        );
    }
    for node in &surface.nodes {
        let first = segments(&node.key).first().copied().unwrap_or("");
        assert!(
            first.starts_with("pkg:"),
            "{label}: `{}` is not keyed under any package; package identity was lost",
            node.key
        );
    }
}

/// Print the observed census and the limits this preset is running under.
fn report(label: &str, surface: &Surface, limits: &[&str]) {
    eprintln!("===== OBSERVED: {label} =====");
    eprintln!("nodes: {}", surface.len());
    for (kind, count) in census(surface) {
        eprintln!("  {kind}\t{count}");
    }
    let resolved = surface
        .nodes
        .iter()
        .flat_map(|node| &node.resolved_type_references)
        .filter(|r| matches!(r.target, TypeRefTarget::Resolved { .. }))
        .count();
    let external = surface
        .nodes
        .iter()
        .flat_map(|node| &node.resolved_type_references)
        .filter(|r| matches!(r.target, TypeRefTarget::External { .. }))
        .count();
    eprintln!("type references: {resolved} resolved, {external} external");
    eprintln!("--- known limits in effect ---");
    for limit in limits {
        eprintln!("  - {limit}");
    }
}

// ---------------------------------------------------------------------------
// Rust: rust-analyzer scip
// ---------------------------------------------------------------------------

/// Limits observed for `rust-analyzer scip` 1.96.0 against `fixtures/rust-basic`.
const RUST_LIMITS: &[&str] = &[
    "no SymbolKind::Package node: crate identity exists only as the `pkg:` key segment",
    "zero type references of any kind: rust-analyzer emits a signature with no \
     occurrences and no relationships, so no Rust node has a Resolved target",
    "a reference to a sibling crate would be External, never Resolved, even though \
     the target is a node in this same surface",
    "an inherent or trait impl is keyed through `other:impl/tparam:<Type>` segments \
     that the default policy filters out, so a method is not a child of its type",
    "a tuple struct's positional field is not reported (QueryId's `.0` is absent)",
];

#[test]
fn no_receiver_survives_anywhere_in_the_fixture() {
    // Whole-surface, not per-case. Five per-case receiver tests all passed
    // while nine `&'a self` receivers were still shipping on a real workspace:
    // an explicit lifetime made the name miss an exact comparison. A receiver
    // can never carry a description and is never a reviewable name, so one
    // surviving anywhere is a defect.
    let Some((_temp, paths, policy)) = prepare("rust-basic", "rust-analyzer-scip") else {
        return;
    };
    let scanned = run_scan("rust-basic", &paths, &policy);
    let surface = &scanned.surface;
    let receivers: Vec<&str> = surface
        .nodes
        .iter()
        .filter(|node| node.kind.is_parameter() && matches!(node.name.as_str(), "self" | "this"))
        .map(|node| node.key.as_str())
        .collect();
    assert!(receivers.is_empty(), "receivers reached the surface: {receivers:?}");

    // Not vacuous: real parameters are still extracted, and they start at 0
    // because the receiver never occupied a slot.
    let params: Vec<&CanonicalNode> =
        surface.nodes.iter().filter(|node| node.kind.is_parameter()).collect();
    assert!(!params.is_empty(), "no parameters at all — the filter above proves nothing");
    assert!(
        params.iter().any(|node| node.position_within_parent == Some(0)),
        "no parameter holds position 0, so the receiver is still being counted"
    );
}

#[test]
fn rust_preset_reports_every_declaration_class() {
    let Some((_temp, paths, policy)) = prepare("rust-basic", "rust-analyzer-scip") else {
        return;
    };
    let first = run_scan("rust-basic", &paths, &policy);
    let surface = &first.surface;

    assert_structural_invariants("rust-basic", surface);
    assert_package_identity("rust-basic", surface, &["pkg:nmp-query", "pkg:nmp-nip29"]);

    // --- containers ---------------------------------------------------------
    require(surface, "rust::pkg:nmp-query/mod:query", SymbolKind::Module, "a module");
    let nested = require(
        surface,
        "rust::pkg:nmp-query/mod:query/mod:filters",
        SymbolKind::Module,
        "a nested module",
    );
    assert_eq!(
        nested.parent_key.as_ref().map(SymbolKey::as_str),
        Some("rust::pkg:nmp-query/mod:query"),
        "a nested module must be a child of its parent module, not of the crate"
    );

    // --- type declarations --------------------------------------------------
    require(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest",
        SymbolKind::Struct,
        "a struct",
    );
    require(
        surface,
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope",
        SymbolKind::Enum,
        "an enum",
    );
    require(
        surface,
        "rust::pkg:nmp-query/mod:query/trait:Planner",
        SymbolKind::Trait,
        "a trait",
    );
    let alias =
        require(surface, "rust::pkg:nmp-query/alias:RelaySet", SymbolKind::TypeAlias, "a type alias");
    assert_eq!(
        alias.shape.declared_type.as_deref(),
        Some("Vec<RelayUrl>"),
        "a type alias must carry the type it names"
    );

    // --- members ------------------------------------------------------------
    let field = require(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/field:group",
        SymbolKind::Field,
        "a field",
    );
    assert_eq!(
        field.shape.declared_type.as_deref(),
        Some("GroupId"),
        "a field must carry its declared type"
    );
    let constant = require(
        surface,
        "rust::pkg:nmp-query/const:MAX_FANOUT",
        SymbolKind::Constant,
        "a constant",
    );
    assert_eq!(constant.shape.declared_type.as_deref(), Some("usize"));
    require(
        surface,
        "rust::pkg:nmp-query/static:CLIENT_NAME",
        SymbolKind::Static,
        "a static binding",
    );
    let variant = require(
        surface,
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author",
        SymbolKind::EnumVariant,
        "an enum variant",
    );
    assert_eq!(
        variant.parent_key.as_ref().map(SymbolKey::as_str),
        Some("rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope"),
        "a variant belongs to its enum"
    );
    // A variant's own named fields are separate nodes, so adding one reviews the
    // field and leaves the variant untouched.
    require(
        surface,
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Author/field:pubkey",
        SymbolKind::Field,
        "a field of an enum variant",
    );
    let payload = require(
        surface,
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope/variant:Relays",
        SymbolKind::EnumVariant,
        "a payload-carrying enum variant",
    );
    assert_eq!(
        payload.shape.payload.as_deref(),
        Some("(Vec<RelayUrl>)"),
        "a tuple variant must carry its payload text"
    );

    // --- callables ----------------------------------------------------------
    require(
        surface,
        "rust::pkg:nmp-query/mod:query/trait:Planner/method:plan",
        SymbolKind::Method,
        "a method",
    );
    let function =
        require(surface, "rust::pkg:nmp-query/fn:plan_fanout", SymbolKind::Function, "a free function");
    assert_eq!(function.shape.return_type.as_deref(), Some("RelaySet"));

    // --- parameters: the declaration class parameter review rests on ---------
    let budget = require(
        surface,
        "rust::pkg:nmp-query/mod:query/trait:Planner/method:plan/param:budget",
        SymbolKind::Parameter,
        "a named callable parameter",
    );
    // `plan(&self, destination_relays, budget)`: the receiver is excluded
    // from the value space entirely, so `budget` is the second real
    // parameter, at ordinal 1, not 2.
    assert_eq!(
        budget.position_within_parent,
        Some(1),
        "a parameter must carry its ordinal, or a reorder is invisible to review"
    );
    assert_eq!(
        budget.shape.declared_type.as_deref(),
        Some("u32"),
        "a parameter must carry its declared type, or a retype is invisible to review"
    );
    assert_eq!(
        budget.parent_key.as_ref().map(SymbolKey::as_str),
        Some("rust::pkg:nmp-query/mod:query/trait:Planner/method:plan"),
        "a parameter belongs to its callable"
    );
    // Every parameter of one method, in order, with its type: the census that
    // proves parameters are reported as a complete list rather than a sample.
    let mut route: Vec<(u32, &str, &str)> = children(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route",
    )
    .into_iter()
    .filter(|node| node.kind == SymbolKind::Parameter)
    .map(|node| {
        (
            node.position_within_parent.expect("parameter ordinal"),
            node.name.as_str(),
            node.shape.declared_type.as_deref().unwrap_or(""),
        )
    })
    .collect();
    route.sort();
    assert_eq!(
        route,
        vec![
            (0, "destination_relays", "Vec<RelayUrl>"),
            (1, "page_size", "u32"),
            (2, "include_origin", "bool"),
        ],
        "ReadRequest::route must report its three real parameters, in order, with \
         types; its `&self` receiver carries no vocabulary of its own and is not \
         a reviewable symbol"
    );
    require_absent(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest/method:route/param:self",
        "a method's receiver is not a declared parameter",
    );

    // --- generic parameters -------------------------------------------------
    let type_param = require(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:Cursor/tparam:T",
        SymbolKind::TypeParameter,
        "a generic type parameter",
    );
    assert_eq!(type_param.position_within_parent, Some(1));
    let lifetime = require(
        surface,
        "rust::pkg:nmp-query/mod:query/struct:Cursor/lparam:'a",
        SymbolKind::LifetimeParameter,
        "a lifetime parameter",
    );
    assert_eq!(lifetime.position_within_parent, Some(0));

    // --- body-local bindings never become review items ----------------------
    // `plan_fanout` declares `limit`, `chosen`, and the closure `is_secure`.
    let fanout_params: Vec<&str> = children(surface, "rust::pkg:nmp-query/fn:plan_fanout")
        .into_iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(
        fanout_params,
        vec!["relays"],
        "plan_fanout declares one parameter; its locals and closure must not appear"
    );
    for local in ["chosen", "is_secure"] {
        assert!(
            !surface.nodes.iter().any(|node| node.name == local),
            "body-local binding `{local}` became a reviewable symbol"
        );
    }
    require_absent(
        surface,
        "rust::pkg:nmp-query/fn:plan_fanout/param:limit",
        "`limit` is a local binding in the body, not a parameter",
    );

    // --- summaries are source-owned -----------------------------------------
    for documented in [
        "rust::pkg:nmp-query/mod:query",
        "rust::pkg:nmp-query/mod:query/mod:filters",
        "rust::pkg:nmp-query/mod:query/struct:ReadRequest",
        "rust::pkg:nmp-query/mod:query/trait:Planner",
        "rust::pkg:nmp-query/mod:query/mod:filters/enum:Scope",
        "rust::pkg:nmp-query/alias:RelaySet",
    ] {
        let node = surface.get(&SymbolKey::new(documented)).expect(documented);
        assert!(
            node.has_required_summary(),
            "`{documented}` has a doc comment in the fixture but reported no summary"
        );
    }
    let undocumented = require(
        surface,
        "rust::pkg:nmp-query/mod:missing_summary/struct:UndocumentedBudget",
        SymbolKind::Struct,
        "the deliberately undocumented struct",
    );
    assert_eq!(
        undocumented.summary, None,
        "the fixture's one undocumented context-bearing symbol must report no summary; \
         a summary here means one was invented"
    );
    assert!(
        !undocumented.has_required_summary(),
        "a context-bearing symbol with no summary must stay visible as incomplete"
    );

    // --- no receiver anywhere ------------------------------------------------
    // A blanket sweep, not a named symbol: the point is that a future gap in
    // receiver recognition (a signature shape the position rule does not
    // strip, a rustc syntax `entry_name` does not yet handle) fails this
    // assertion immediately instead of leaving a handful of `self`/`this`
    // parameters sitting unnoticed in the reviewed surface, the way `&'a
    // self` did before `entry_name` learned to strip a receiver's lifetime.
    assert!(
        !surface.nodes.iter().any(|node| {
            node.kind == SymbolKind::Parameter && matches!(node.name.as_str(), "self" | "this")
        }),
        "a method receiver survived as a reviewable parameter symbol"
    );

    // --- determinism --------------------------------------------------------
    let second = run_scan("rust-basic (rescan)", &paths, &policy);
    assert_eq!(
        first.surface_bytes, second.surface_bytes,
        "two scans of the same source produced different canonical surface bytes"
    );
    assert_eq!(first.surface_digest, second.surface_digest);

    report("rust-basic / rust-analyzer-scip", surface, RUST_LIMITS);
}

// ---------------------------------------------------------------------------
// TypeScript: scip-typescript
// ---------------------------------------------------------------------------

/// Limits observed for `scip-typescript` against `fixtures/ts-basic`.
const TYPESCRIPT_LIMITS: &[&str] = &[
    "no SymbolKind::Package node: package identity exists only as the `pkg:` key segment",
    "no visibility is reported: a `private` member is indistinguishable from a public one",
    "a module carries no summary even when its file opens with a TSDoc block",
    "a synthesized constructor inherits its class's summary",
    "a reference to a sibling package is External, never Resolved, even though the \
     target is a node in this same surface",
];

#[test]
fn typescript_preset_reports_every_declaration_class() {
    let Some((_temp, paths, policy)) = prepare("ts-basic", "scip-typescript") else {
        return;
    };
    let first = run_scan("ts-basic", &paths, &policy);
    let surface = &first.surface;

    assert_structural_invariants("ts-basic", surface);
    assert_package_identity("ts-basic", surface, &["pkg:@nmp%2Fquery", "pkg:@nmp%2Fnip29"]);

    const QUERY: &str = "typescript::pkg:@nmp%2Fquery/mod:src/mod:query.ts";
    const RELAY: &str = "typescript::pkg:@nmp%2Fnip29/mod:src/mod:relay.ts";
    const FILTERS: &str = "typescript::pkg:@nmp%2Fquery/mod:src/mod:query/mod:filters.ts";

    // --- containers ---------------------------------------------------------
    require(surface, QUERY, SymbolKind::Module, "a module");
    let nested = require(surface, FILTERS, SymbolKind::Module, "a nested module");
    assert!(
        nested.key.as_str().contains("/mod:query/mod:filters.ts"),
        "a nested module must be keyed under its parent directory"
    );

    // --- type declarations --------------------------------------------------
    require(surface, &format!("{QUERY}/class:ReadRequest"), SymbolKind::Class, "a class");
    require(surface, &format!("{RELAY}/enum:Transport"), SymbolKind::Enum, "an enum");
    require(surface, &format!("{QUERY}/iface:Planner"), SymbolKind::Interface, "an interface");
    require(surface, &format!("{QUERY}/alias:RelaySet"), SymbolKind::TypeAlias, "a type alias");

    // --- members ------------------------------------------------------------
    let property = require(
        surface,
        &format!("{QUERY}/class:ReadRequest/prop:group"),
        SymbolKind::Property,
        "a property",
    );
    assert_eq!(
        property.shape.declared_type.as_deref(),
        Some("GroupId"),
        "a property must carry its declared type"
    );
    // A TypeScript `export const` is a constant. It used to be reported as a
    // static binding, which lost the distinction the language actually makes.
    let constant =
        require(surface, &format!("{QUERY}/const:MAX_FANOUT"), SymbolKind::Constant, "a constant");
    assert_eq!(constant.shape.declared_type.as_deref(), Some("number"));
    let variant = require(
        surface,
        &format!("{RELAY}/enum:Transport/variant:Wss"),
        SymbolKind::EnumVariant,
        "an enum variant",
    );
    assert_eq!(
        variant.parent_key.as_ref().map(SymbolKey::as_str),
        Some(format!("{RELAY}/enum:Transport").as_str()),
        "a variant belongs to its enum"
    );

    // --- callables ----------------------------------------------------------
    require(
        surface,
        &format!("{QUERY}/class:ReadRequest/method:route"),
        SymbolKind::Method,
        "a method",
    );
    let function =
        require(surface, &format!("{QUERY}/fn:planFanout"), SymbolKind::Function, "a free function");
    assert_eq!(function.shape.return_type.as_deref(), Some("RelayEndpoint[]"));
    require(
        surface,
        &format!("{QUERY}/class:ReadRequest/ctor:<constructor>"),
        SymbolKind::Constructor,
        "a constructor",
    );

    // --- parameters: the declaration class parameter review rests on ---------
    let page_size = require(
        surface,
        &format!("{QUERY}/class:ReadRequest/method:route/param:pageSize"),
        SymbolKind::Parameter,
        "a named callable parameter",
    );
    assert_eq!(
        page_size.position_within_parent,
        Some(1),
        "a parameter must carry its ordinal, or a reorder is invisible to review"
    );
    assert_eq!(
        page_size.shape.declared_type.as_deref(),
        Some("number"),
        "a parameter must carry its declared type, or a retype is invisible to review"
    );
    let mut route: Vec<(u32, &str, &str)> =
        children(surface, &format!("{QUERY}/class:ReadRequest/method:route"))
            .into_iter()
            .filter(|node| node.kind == SymbolKind::Parameter)
            .map(|node| {
                (
                    node.position_within_parent.expect("parameter ordinal"),
                    node.name.as_str(),
                    node.shape.declared_type.as_deref().unwrap_or(""),
                )
            })
            .collect();
    route.sort();
    assert_eq!(
        route,
        vec![
            (0, "destinationRelays", "RelaySet"),
            (1, "pageSize", "number"),
            (2, "includeOrigin", "boolean"),
        ],
        "ReadRequest.route must report all three parameters, in order, with types"
    );
    // Constructor parameters are parameters too.
    let ctor_param = require(
        surface,
        &format!("{QUERY}/class:ReadRequest/ctor:<constructor>/param:origin"),
        SymbolKind::Parameter,
        "a constructor parameter",
    );
    assert_eq!(ctor_param.position_within_parent, Some(1));
    assert_eq!(ctor_param.shape.declared_type.as_deref(), Some("RelayEndpoint"));

    // --- generic parameters -------------------------------------------------
    // Reported with its ordinal. This used to be a documented limit; the
    // adapter now supplies the position, so reordering a TypeScript type
    // parameter list produces review work as it does in Rust.
    let type_param = require(
        surface,
        &format!("{QUERY}/class:Cursor/tparam:T"),
        SymbolKind::TypeParameter,
        "a generic type parameter",
    );
    assert_eq!(type_param.position_within_parent, Some(0));

    // --- resolved references ------------------------------------------------
    let implementer = require(
        surface,
        &format!("{QUERY}/class:ReadRequest"),
        SymbolKind::Class,
        "the class implementing Planner",
    );
    let resolved: Vec<&SymbolKey> = implementer
        .resolved_type_references
        .iter()
        .filter_map(|reference| match &reference.target {
            TypeRefTarget::Resolved { symbol_key } => Some(symbol_key),
            _ => None,
        })
        .collect();
    assert!(
        resolved.iter().any(|key| key.as_str() == format!("{QUERY}/iface:Planner")),
        "ReadRequest implements Planner, but no resolved reference records it: {resolved:?}"
    );

    // --- body-local bindings never become review items ----------------------
    let fanout_params: Vec<&str> = children(surface, &format!("{QUERY}/fn:planFanout"))
        .into_iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(
        fanout_params,
        vec!["relays"],
        "planFanout declares one parameter; its locals and arrow closure must not appear"
    );
    for local in ["chosen", "isSecure"] {
        assert!(
            !surface.nodes.iter().any(|node| node.name == local),
            "body-local binding `{local}` became a reviewable symbol"
        );
    }

    // --- summaries are source-owned -----------------------------------------
    for documented in [
        format!("{QUERY}/class:ReadRequest"),
        format!("{QUERY}/iface:Planner"),
        format!("{QUERY}/alias:RelaySet"),
        format!("{RELAY}/enum:Transport"),
        format!("{FILTERS}/enum:Ordering"),
    ] {
        let node = surface.get(&SymbolKey::new(documented.clone())).expect(&documented);
        assert!(
            node.has_required_summary(),
            "`{documented}` has a TSDoc block in the fixture but reported no summary"
        );
    }
    let undocumented = require(
        surface,
        "typescript::pkg:@nmp%2Fquery/mod:src/mod:missing-summary.ts/class:UndocumentedBudget",
        SymbolKind::Class,
        "the deliberately undocumented class",
    );
    assert_eq!(
        undocumented.summary, None,
        "the fixture's one undocumented context-bearing symbol must report no summary; \
         a summary here means one was invented"
    );

    // --- determinism --------------------------------------------------------
    let second = run_scan("ts-basic (rescan)", &paths, &policy);
    assert_eq!(
        first.surface_bytes, second.surface_bytes,
        "two scans of the same source produced different canonical surface bytes"
    );
    assert_eq!(first.surface_digest, second.surface_digest);

    report("ts-basic / scip-typescript", surface, TYPESCRIPT_LIMITS);
}

/// The skip guard itself: an absent fixture must report and return, never panic.
///
/// This suite is only useful if it is honest about not having run, so the path
/// that decides "not run" is itself covered.
#[test]
fn an_absent_fixture_skips_instead_of_failing() {
    assert!(
        stage("no-such-fixture").is_none(),
        "a missing fixture must skip; it must never be scanned as an empty repository"
    );
    // And the fixtures this suite depends on are present in a normal checkout,
    // so a skip in CI means the checkout is incomplete, not that there is
    // nothing to test.
    if let Some(dir) = fixtures_dir() {
        for name in ["rust-basic", "ts-basic"] {
            if !dir.join(name).is_dir() {
                eprintln!("NOTE: fixture `{name}` is absent; its conformance test will skip");
            }
        }
    } else {
        eprintln!("NOTE: fixtures/ is absent; every conformance test will skip");
    }
}
