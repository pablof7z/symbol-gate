//! The canonical symbol surface: a deterministic tree of real declarations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canonical::{canonicalize_and_digest, digest_of};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::symbol::{CanonicalNode, SymbolKey};

/// Schema version of the canonical surface document.
pub const SURFACE_SCHEMA_VERSION: u32 = 1;

/// The complete set of reviewable declarations under one signed policy.
///
/// Nodes are stored sorted by canonical key so that identical source and policy
/// always serialize to identical bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Surface {
    /// Canonical surface schema version.
    pub schema_version: u32,
    /// Normalization contract version this surface was built under.
    pub normalization_version: u32,
    /// Every reviewable node, sorted by canonical key.
    pub nodes: Vec<CanonicalNode>,
}

impl Surface {
    /// Build a surface from unordered nodes, normalizing and sorting them.
    ///
    /// This constructor is **not** a duplicate check: a later node with a key a
    /// previous node already used silently replaces it. Rejecting duplicates is
    /// [`crate::scan::build_surface`]'s job, and it counts every candidate key
    /// across every extractor before any node reaches here — a symbol that
    /// vanished between extraction and the surface would produce no diff item,
    /// no review work, and no error. Callers constructing a surface by any other
    /// route owe themselves the same check.
    pub fn new(normalization_version: u32, nodes: Vec<CanonicalNode>) -> Self {
        let mut map: BTreeMap<SymbolKey, CanonicalNode> = BTreeMap::new();
        for node in nodes {
            let node = node.normalized();
            map.insert(node.key.clone(), node);
        }
        Self {
            schema_version: SURFACE_SCHEMA_VERSION,
            normalization_version,
            nodes: map.into_values().collect(),
        }
    }

    /// An empty surface under the given normalization version.
    pub fn empty(normalization_version: u32) -> Self {
        Self {
            schema_version: SURFACE_SCHEMA_VERSION,
            normalization_version,
            nodes: Vec::new(),
        }
    }

    /// Check the invariants [`Surface::get`] and the diff depend on.
    ///
    /// `new` establishes them, but a deserialized surface comes from a file the
    /// repository controls, and `serde` restores whatever array it is given.
    /// Reordering `nodes` makes every binary search miss, so every current
    /// symbol reports as added; duplicate entries produce two review items with
    /// one id. Neither is caught anywhere else, so every deserialization site
    /// must call this.
    ///
    /// Deliberately not a repair: re-sorting here would turn a tampered file
    /// into a valid one, which is the opposite of what evidence is for.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SURFACE_SCHEMA_VERSION {
            return Err(Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                format!(
                    "surface document declares schema version {} but this build reads version {SURFACE_SCHEMA_VERSION}",
                    self.schema_version
                ),
            ));
        }
        for pair in self.nodes.windows(2) {
            let (left, right) = (&pair[0].key, &pair[1].key);
            if left == right {
                return Err(Error::new(
                    ErrorCode::ApprovalEvidenceInvalid,
                    format!("surface document lists canonical key `{left}` more than once"),
                )
                .with_detail(ErrorDetail::Symbol(left.to_string())));
            }
            if left > right {
                return Err(Error::new(
                    ErrorCode::ApprovalEvidenceInvalid,
                    format!(
                        "surface document is not in canonical key order: `{left}` precedes `{right}`"
                    ),
                )
                .with_details([
                    ErrorDetail::Symbol(left.to_string()),
                    ErrorDetail::Symbol(right.to_string()),
                ]));
            }
        }
        Ok(())
    }

    /// Look up one node by canonical key.
    pub fn get(&self, key: &SymbolKey) -> Option<&CanonicalNode> {
        self.nodes
            .binary_search_by(|node| node.key.cmp(key))
            .ok()
            .map(|idx| &self.nodes[idx])
    }

    /// Index nodes by canonical key.
    pub fn index(&self) -> BTreeMap<&SymbolKey, &CanonicalNode> {
        self.nodes.iter().map(|node| (&node.key, node)).collect()
    }

    /// The actual ancestor chain of a key that exists in this surface, nearest first.
    pub fn ancestors_of(&self, key: &SymbolKey) -> Vec<&CanonicalNode> {
        key.ancestors()
            .into_iter()
            .filter_map(|ancestor| self.get(&ancestor))
            .collect()
    }

    /// Direct children of a key, in canonical order.
    pub fn children_of(&self, key: &SymbolKey) -> Vec<&CanonicalNode> {
        self.nodes
            .iter()
            .filter(|node| node.parent_key.as_ref() == Some(key))
            .collect()
    }

    /// Canonical bytes and lowercase hex SHA-256 digest of this surface.
    pub fn canonicalize(&self) -> Result<(Vec<u8>, String)> {
        canonicalize_and_digest(self)
    }

    /// Lowercase hex SHA-256 digest of this surface's canonical bytes.
    pub fn digest(&self) -> Result<String> {
        digest_of(self)
    }

    /// Number of nodes in the surface.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the surface contains no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbol::{Origin, Shape, SymbolKind, Visibility};

    fn node(key: &str, name: &str) -> CanonicalNode {
        let key = SymbolKey::new(key);
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent(),
            key,
            name: name.into(),
            kind: SymbolKind::Struct,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A thing.".into()),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    #[test]
    fn insertion_order_does_not_change_digest() {
        let a = Surface::new(1, vec![node("rust::struct:A", "A"), node("rust::struct:B", "B")]);
        let b = Surface::new(1, vec![node("rust::struct:B", "B"), node("rust::struct:A", "A")]);
        assert_eq!(a.digest().unwrap(), b.digest().unwrap());
    }

    #[test]
    fn lookup_finds_sorted_nodes() {
        let surface = Surface::new(1, vec![node("rust::struct:B", "B"), node("rust::struct:A", "A")]);
        assert_eq!(surface.get(&SymbolKey::new("rust::struct:A")).unwrap().name, "A");
        assert!(surface.get(&SymbolKey::new("rust::struct:C")).is_none());
    }

    #[test]
    fn a_constructed_surface_validates() {
        let surface = Surface::new(1, vec![node("rust::struct:B", "B"), node("rust::struct:A", "A")]);
        surface.validate().unwrap();
        Surface::empty(1).validate().unwrap();
    }

    #[test]
    fn a_reordered_surface_is_rejected_rather_than_re_sorted() {
        // Reordering makes every `get` miss, so every current symbol would
        // report as added and the reviewer would be handed manufactured work.
        let mut surface =
            Surface::new(1, vec![node("rust::struct:A", "A"), node("rust::struct:B", "B")]);
        surface.nodes.swap(0, 1);
        let err = surface.validate().unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("rust::struct:B"), "{}", err.message);
        // Not repaired: the tampered order is still there afterwards.
        assert_eq!(surface.nodes[0].key.as_str(), "rust::struct:B");
    }

    #[test]
    fn a_duplicated_node_is_rejected() {
        let mut surface = Surface::new(1, vec![node("rust::struct:A", "A")]);
        surface.nodes.push(surface.nodes[0].clone());
        let err = surface.validate().unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("more than once"), "{}", err.message);
    }

    #[test]
    fn a_foreign_schema_version_is_rejected() {
        let mut surface = Surface::new(1, vec![node("rust::struct:A", "A")]);
        surface.schema_version = SURFACE_SCHEMA_VERSION + 1;
        let err = surface.validate().unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
    }

    #[test]
    fn a_tampered_surface_round_trips_through_serde_and_is_then_caught() {
        let surface = Surface::new(
            1,
            vec![
                node("rust::struct:A", "A"),
                node("rust::struct:B", "B"),
                node("rust::struct:C", "C"),
            ],
        );
        let mut value = serde_json::to_value(&surface).unwrap();
        value["nodes"].as_array_mut().unwrap().reverse();
        let restored: Surface = serde_json::from_value(value).unwrap();
        // serde restores exactly what it is given, so the miss is real...
        assert!(restored.get(&SymbolKey::new("rust::struct:A")).is_none());
        // ...and `validate` is the only thing that notices.
        assert_eq!(restored.validate().unwrap_err().code, ErrorCode::ApprovalEvidenceInvalid);
    }
}
