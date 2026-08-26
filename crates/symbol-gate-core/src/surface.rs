//! The canonical symbol surface: a deterministic tree of real declarations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canonical::{canonicalize_and_digest, digest_of};
use crate::error::Result;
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
    /// Later nodes with a duplicate key replace earlier ones; extractors are
    /// responsible for not producing duplicates, and `scan` reports them.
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
}
