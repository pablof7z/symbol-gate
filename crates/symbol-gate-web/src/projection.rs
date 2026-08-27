//! The deterministic tree the review application renders.
//!
//! One pass over the surface, producing rows in pre-order. The frontend never
//! invents a row and never inserts a node this module did not send, so the
//! shape of the tree is decided here and nowhere else.
//!
//! # Members have no row
//!
//! A parameter, a variant and a field are part of the declaration that owns
//! them — they are inside its signed text — so they are rendered on its row and
//! never get one of their own. Giving a field a row would invite a reviewer to
//! approve it separately, and approving its struct already covered it.
//!
//! # A row that cannot be signed is still worth showing
//!
//! A symbol the policy excludes keeps its row. It is context: selectable,
//! readable, and never signed. `reviewable` is what tells the two apart, and it
//! comes from the engine rather than being re-derived here — the engine already
//! answered the same question when it built the declarations.

use symbol_gate_core::declaration::hosts_member;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{CanonicalNode, SymbolKey};

use crate::engine::EngineSnapshot;
use crate::wire::{MemberView, TreeNode};

/// Build every row, in deterministic pre-order.
pub fn project(snapshot: &EngineSnapshot) -> Vec<TreeNode> {
    let surface = &snapshot.surface;
    let mut rows: Vec<TreeNode> = Vec::new();
    for root in roots(surface) {
        push_subtree(surface, snapshot, root, &mut rows);
    }
    rows
}

/// Every node with no parent in the surface, in canonical order.
///
/// A node whose declared parent is absent is a root: the key is a path, not a
/// claim that every prefix of it was declared.
fn roots<'a>(surface: &'a Surface) -> Vec<&'a CanonicalNode> {
    surface
        .nodes
        .iter()
        .filter(|node| {
            node.parent_key.as_ref().is_none_or(|parent| surface.get(parent).is_none())
        })
        .collect()
}

/// Append one node's row, then its children's, depth first.
fn push_subtree(
    surface: &Surface,
    snapshot: &EngineSnapshot,
    node: &CanonicalNode,
    rows: &mut Vec<TreeNode>,
) {
    let children = surface.children_of(&node.key);
    let (members, descendants): (Vec<&CanonicalNode>, Vec<&CanonicalNode>) =
        children.into_iter().partition(|child| hosts_member(node.kind, child.kind));

    // Declaration order for members, because a signature's order is part of its
    // meaning: two parameters swapped is a different function.
    let mut members = members;
    members.sort_by(|a, b| {
        a.position_within_parent
            .cmp(&b.position_within_parent)
            .then_with(|| a.key.as_str().cmp(b.key.as_str()))
    });

    rows.push(
        TreeNode::from_node(
            node,
            !descendants.is_empty(),
            members.iter().map(|member| MemberView::from_node(member)).collect(),
        )
        .with_review_state(snapshot.symbols.get(&node.key)),
    );

    for child in descendants {
        push_subtree(surface, snapshot, child, rows);
    }
}

/// Resolve one symbol by canonical key, for type navigation.
///
/// Returns `None` for a key the surface does not declare, which is a real
/// answer rather than an error: a type occurrence can resolve to a symbol that
/// is genuinely not in this repository's vocabulary, and inventing a row for it
/// would be worse than saying so.
pub fn resolve(snapshot: &EngineSnapshot, key: &SymbolKey) -> Option<crate::wire::SymbolView> {
    let surface = &snapshot.surface;
    let node = surface.get(key)?;
    let state = snapshot.symbols.get(key);

    // A member is rendered inside its owner's declaration, so it has no row.
    let in_tree = node
        .parent_key
        .as_ref()
        .and_then(|parent| surface.get(parent))
        .is_none_or(|owner| !hosts_member(owner.kind, node.kind));

    Some(crate::wire::SymbolView {
        key: node.key.to_string(),
        name: node.name.clone(),
        kind: node.kind,
        visibility: node.visibility,
        summary: node.summary.clone(),
        shape: crate::wire::Shape::from_core(&node.shape),
        type_references: node
            .resolved_type_references
            .iter()
            .map(crate::wire::TypeReference::from_core)
            .collect(),
        labels: node.labels.clone(),
        ancestors: surface
            .ancestors_of(&node.key)
            .into_iter()
            .map(crate::wire::AncestorView::from_node)
            .collect(),
        in_tree,
        symbol: state.map(|state| state.symbol.clone()),
        declaration: state.map(|state| state.declaration.clone()),
        signed: state.is_some_and(|state| state.signed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use symbol_gate_core::policy::ReviewablePolicy;
    use symbol_gate_core::symbol::{Origin, Shape, ShapeForm, SymbolKind, Visibility};

    use crate::engine::EngineSymbol;

    fn node(key: &str, kind: SymbolKind) -> CanonicalNode {
        let key = SymbolKey::new(key);
        let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
        let segment = rest.rsplit('/').next().unwrap_or("");
        let name = segment.split_once(':').map_or("", |(_, name)| name).to_string();
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent().filter(|p| !p.as_str().ends_with("::")),
            key,
            name,
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: None,
            extended_documentation: None,
            doc_links: Vec::new(),
            shape: Shape { form: ShapeForm::Unclassified, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn snapshot(nodes: Vec<CanonicalNode>, reviewable: &[&str]) -> EngineSnapshot {
        let surface = Surface::new(1, nodes);
        let symbols: BTreeMap<SymbolKey, EngineSymbol> = reviewable
            .iter()
            .map(|key| {
                (
                    SymbolKey::new(*key),
                    EngineSymbol {
                        symbol: (*key).to_string(),
                        declaration: format!("declaration of {key}"),
                        signed: false,
                        question: None,
                        note: None,
                    },
                )
            })
            .collect();
        EngineSnapshot {
            surface,
            symbols,
            policy_digest: "digest".into(),
            policy_signed: false,
            reviewable: ReviewablePolicy::default(),
        }
    }

    #[test]
    fn rows_arrive_in_pre_order_with_parents_before_children() {
        let rows = project(&snapshot(
            vec![
                node("rust::pkg:a", SymbolKind::Package),
                node("rust::pkg:a/struct:B", SymbolKind::Struct),
                node("rust::pkg:a/struct:Z", SymbolKind::Struct),
            ],
            &[],
        ));
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a", "rust::pkg:a/struct:B", "rust::pkg:a/struct:Z"]);
    }

    /// A field is part of its struct's declaration, so it is shown on the
    /// struct's row and never gets one of its own.
    #[test]
    fn a_field_is_a_member_rather_than_a_row() {
        let rows = project(&snapshot(
            vec![
                node("rust::pkg:a/struct:B", SymbolKind::Struct),
                node("rust::pkg:a/struct:B/field:x", SymbolKind::Field),
            ],
            &[],
        ));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].members.len(), 1);
        assert_eq!(rows[0].members[0].name, "x");
        // A folded member is not a child, so the row offers no disclosure.
        assert!(!rows[0].has_children);
    }

    #[test]
    fn a_parameter_folds_onto_its_callable_and_a_variant_onto_its_enum() {
        let rows = project(&snapshot(
            vec![
                node("rust::pkg:a/fn:f", SymbolKind::Function),
                node("rust::pkg:a/fn:f/param:p", SymbolKind::Parameter),
                node("rust::pkg:a/enum:E", SymbolKind::Enum),
                node("rust::pkg:a/enum:E/variant:V", SymbolKind::EnumVariant),
            ],
            &[],
        ));
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert_eq!(row.members.len(), 1, "{}", row.key);
        }
    }

    /// A method is a declaration in its own right, so it keeps its row under
    /// the type that declares it.
    #[test]
    fn a_method_stays_a_child_row() {
        let rows = project(&snapshot(
            vec![
                node("rust::pkg:a/struct:B", SymbolKind::Struct),
                node("rust::pkg:a/struct:B/method:go", SymbolKind::Method),
            ],
            &[],
        ));
        assert_eq!(rows.len(), 2);
        assert!(rows[0].has_children);
        assert_eq!(rows[1].parent_key.as_deref(), Some("rust::pkg:a/struct:B"));
    }

    #[test]
    fn a_reviewable_row_carries_the_exact_text_to_sign() {
        let rows = project(&snapshot(
            vec![node("rust::pkg:a/struct:B", SymbolKind::Struct)],
            &["rust::pkg:a/struct:B"],
        ));
        assert!(rows[0].reviewable);
        assert_eq!(rows[0].declaration.as_deref(), Some("declaration of rust::pkg:a/struct:B"));
        assert!(rows[0].symbol.is_some());
    }

    /// A row nobody can sign says so, and carries no declaration to sign.
    #[test]
    fn a_context_row_offers_nothing_to_sign() {
        let rows =
            project(&snapshot(vec![node("rust::pkg:a", SymbolKind::Package)], &[]));
        assert!(!rows[0].reviewable);
        assert_eq!(rows[0].declaration, None);
        assert_eq!(rows[0].symbol, None);
        assert!(!rows[0].signed);
    }

    #[test]
    fn a_node_whose_parent_is_absent_is_a_root() {
        let rows = project(&snapshot(vec![node("rust::pkg:a/struct:B", SymbolKind::Struct)], &[]));
        assert_eq!(rows.len(), 1);
        // The row still reports its declared parent; the frontend is told the
        // parent is absent by its not appearing in `nodes`.
        assert_eq!(rows[0].parent_key.as_deref(), Some("rust::pkg:a"));
    }
}
