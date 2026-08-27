//! A known defect, held in place by a test until it is fixed.
//!
//! `symbol_path` drops every `mod:` segment on purpose — "a module is where a
//! declaration lives, not what it is". The consequence is that two declarations
//! with the same name in different modules of one package get the **same symbol
//! path**, and an approval event is filed under that path. When their
//! declaration text also matches, `verify` cannot tell them apart: it looks up
//! the events tagged with the path, compares content byte for byte, finds a
//! match, and approves. **Signing one symbol approves the other.**
//!
//! Two same-named private helpers in different modules is ordinary code. So is
//! two same-named submodules. This is not a contrived case.
//!
//! `fixtures/rust-basic` already shows the path half of it: `symbol-gate status`
//! lists `nmp_query` five times, because the package and four modules all render
//! to it. Only the differing declaration text stops it approving anything wrong
//! there.
//!
//! # Why this test asserts the bug
//!
//! So that fixing it breaks this file loudly rather than passing silently. When
//! the symbol path becomes unique, both tests below fail and **this whole file
//! should be deleted** — the conformance suite in `e2e_languages.rs` is where
//! the fixed behaviour belongs.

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

/// What an approval is filed under, and what it must match: the pair that has to
/// be unique per symbol for "approval is per symbol" to hold.
fn filed_as(node: &CanonicalNode) -> (String, String) {
    (symbol_path(&node.key), declaration(node, &[]))
}

#[test]
fn two_modules_of_the_same_name_are_indistinguishable() {
    let a = node("rust::pkg:p/mod:a/mod:util", "util", SymbolKind::Module, "rust::pkg:p/mod:a");
    let b = node("rust::pkg:p/mod:b/mod:util", "util", SymbolKind::Module, "rust::pkg:p/mod:b");

    assert_ne!(a.key, b.key, "these are two different declarations");
    assert_eq!(
        filed_as(&a),
        filed_as(&b),
        "DEFECT FIXED: symbol paths are unique now. Delete this file."
    );
    assert_eq!(filed_as(&a), ("p".to_string(), "pub mod util".to_string()));
}

#[test]
fn two_functions_of_the_same_name_in_different_modules_are_indistinguishable() {
    let a = node("rust::pkg:p/mod:a/fn:helper", "helper", SymbolKind::Function, "rust::pkg:p/mod:a");
    let b = node("rust::pkg:p/mod:b/fn:helper", "helper", SymbolKind::Function, "rust::pkg:p/mod:b");

    assert_ne!(a.key, b.key, "these are two different declarations");
    assert_eq!(
        filed_as(&a),
        filed_as(&b),
        "DEFECT FIXED: symbol paths are unique now. Delete this file."
    );
    assert_eq!(filed_as(&a), ("p::helper".to_string(), "pub fn helper()".to_string()));
}
