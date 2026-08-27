//! Two declarations are never one symbol.
//!
//! An approval event is filed under a symbol path, and `verify` finds an
//! approval by looking one up. So two declarations that share a path are the
//! same declaration as far as approval is concerned — and if their rendered text
//! also matches, **signing one approves the other**. "Approval is per symbol" is
//! the whole claim this program makes; two symbols sharing an identity makes it
//! false.
//!
//! This file exists because that was true for a while. `symbol_path` dropped
//! `mod:` and `other:` segments and the overload disambiguator, on the reasoning
//! that a module is where a declaration lives rather than what it is. The
//! consequences, all observed rather than reasoned about:
//!
//! - `p::a::helper` and `p::b::helper` were one symbol. Two same-named private
//!   helpers in different modules is ordinary code.
//! - `symbol-gate status` on `fixtures/rust-basic` printed `nmp_query` five
//!   times: the package and its four modules were one entry.
//! - Adding a module to a package made the *package* lose its approval.
//! - **Moving a public type to a different module was invisible.** Same path,
//!   same declaration text, so the old signature still matched.
//!
//! The tests below are kept permanently rather than deleted with the fix. A
//! collision is not a thing to check once; it is the property the identity has
//! to keep having, and the cheapest place to notice a renderer that starts
//! throwing information away again.

use symbol_gate_core::declaration::{declaration, symbol_path};
use symbol_gate_core::symbol::{CanonicalNode, Origin, Shape, SymbolKey, SymbolKind, Visibility};

/// A public node under `parent`, with no documentation and an empty shape.
fn node(key: &str, name: &str, kind: SymbolKind, parent: &str) -> CanonicalNode {
    CanonicalNode {
        key: SymbolKey::new(key),
        parent_key: Some(SymbolKey::new(parent)),
        name: name.to_string(),
        kind,
        visibility: Visibility::Public,
        summary: None,
        extended_documentation: None,
        doc_links: Vec::new(),
        shape: Shape::default(),
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        language: "rust".to_string(),
        disambiguator: None,
        origin: Origin::SourceAuthored,
        position_within_parent: Some(0),
    }
}

/// What an approval is filed under, and what it must match.
///
/// This pair is the identity: `verify` finds events by the path and accepts one
/// whose content equals the declaration. Two symbols agreeing on both are
/// indistinguishable to it.
fn filed_as(node: &CanonicalNode) -> (String, String) {
    (symbol_path(&node.key), declaration(node, &[]))
}

#[test]
fn two_modules_of_the_same_name_are_two_symbols() {
    let a = node("rust::pkg:p/mod:a/mod:util", "util", SymbolKind::Module, "rust::pkg:p/mod:a");
    let b = node("rust::pkg:p/mod:b/mod:util", "util", SymbolKind::Module, "rust::pkg:p/mod:b");

    assert_ne!(filed_as(&a), filed_as(&b), "signing one would approve the other");
    assert_eq!(filed_as(&a), ("p::a::util".to_string(), "pub mod util".to_string()));
    assert_eq!(filed_as(&b), ("p::b::util".to_string(), "pub mod util".to_string()));
}

#[test]
fn two_functions_of_the_same_name_in_different_modules_are_two_symbols() {
    let a = node("rust::pkg:p/mod:a/fn:helper", "helper", SymbolKind::Function, "rust::pkg:p/mod:a");
    let b = node("rust::pkg:p/mod:b/fn:helper", "helper", SymbolKind::Function, "rust::pkg:p/mod:b");

    assert_ne!(filed_as(&a), filed_as(&b), "signing one would approve the other");
    assert_eq!(filed_as(&a).0, "p::a::helper");
    assert_eq!(filed_as(&b).0, "p::b::helper");
}

/// A package and its own root module are two declarations.
///
/// This is the collision `symbol-gate status` was printing five times.
#[test]
fn a_package_and_its_modules_are_separate_symbols() {
    let package = CanonicalNode {
        parent_key: None,
        ..node("rust::pkg:p", "p", SymbolKind::Package, "rust::")
    };
    let root = node("rust::pkg:p/mod:crate", "crate", SymbolKind::Module, "rust::pkg:p");
    let query = node("rust::pkg:p/mod:query", "query", SymbolKind::Module, "rust::pkg:p");

    let paths = [&package, &root, &query].map(|n| symbol_path(&n.key));
    assert_eq!(paths, ["p", "p::crate", "p::query"]);

    let mut unique = paths.to_vec();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "a package and its modules collapsed together");
}

/// Moving a declaration to another module makes it a different symbol.
///
/// The sharpest form of the old defect: the key changed, the path did not, and
/// the declaration text does not name the module — so the signature over the old
/// location matched the new one exactly and a public type could be moved with
/// its approval silently following it.
#[test]
fn moving_a_declaration_between_modules_changes_its_symbol() {
    let before =
        node("rust::pkg:p/mod:a/struct:QueryId", "QueryId", SymbolKind::Struct, "rust::pkg:p/mod:a");
    let after =
        node("rust::pkg:p/mod:b/struct:QueryId", "QueryId", SymbolKind::Struct, "rust::pkg:p/mod:b");

    // The declaration text is identical — a declaration does not name its
    // module — so the path is the only thing that can tell them apart.
    assert_eq!(declaration(&before, &[]), declaration(&after, &[]));
    assert_ne!(symbol_path(&before.key), symbol_path(&after.key));
}

/// Two overloads are two declarations.
#[test]
fn two_overloads_are_two_symbols() {
    let a = node("typescript::pkg:app/class:C/method:on#1", "on", SymbolKind::Method, "x");
    let b = node("typescript::pkg:app/class:C/method:on#2", "on", SymbolKind::Method, "x");
    assert_ne!(symbol_path(&a.key), symbol_path(&b.key));
}

/// Seven impls of one trait for seven foreign types are seven symbols.
///
/// The `other:` segment carries the only thing distinguishing them, and the
/// renderer had already been caught losing it once.
#[test]
fn impls_for_foreign_types_are_distinct_symbols() {
    // The grammar escapes only `/ # : %`, so these read literally in a key.
    let types = ["&'a Vec", "PublicKey", "[PublicKey; N]", "Vec<PublicKey>", "Option<PublicKey>"];
    let paths: Vec<String> = types
        .iter()
        .map(|ty| {
            symbol_path(&SymbolKey::new(format!(
                "rust::pkg:fava-nip02/mod:query/other:{ty}/method:into_contact_authors"
            )))
        })
        .collect();

    let mut unique = paths.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), types.len(), "impls collapsed into one symbol: {paths:?}");
    assert!(paths[0].contains("&'a Vec"), "{}", paths[0]);
}
