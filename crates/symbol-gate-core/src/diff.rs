//! The exact difference between the signed surface and the current surface.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::surface::Surface;
use crate::symbol::{CanonicalNode, Shape, SymbolKey};

/// What happened to one canonical key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffOp {
    /// A current key absent from the signed surface.
    Added,
    /// A signed key absent from the current surface.
    Removed,
    /// The same key with different canonical content.
    Changed,
}

/// One unit of review work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffItem {
    /// Stable identifier derived from the item digest.
    pub id: String,
    /// What happened to the key.
    pub operation: DiffOp,
    /// The canonical key this item concerns.
    pub symbol_key: SymbolKey,
    /// The signed node, absent for additions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<CanonicalNode>,
    /// The current node, absent for removals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<CanonicalNode>,
    /// Names of the canonical fields that differ, sorted; empty unless `Changed`.
    ///
    /// `members` appears here when the symbol reopened only because something
    /// beneath it moved, so a client can say why a callable whose own fields are
    /// unchanged is being reviewed again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_fields: Vec<String>,
    /// Non-reviewable symbols beneath this one that moved, in canonical order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<MemberChange>,
    /// Digest over this item's exact operation, key, and before/after content.
    ///
    /// An approval decision applies only to this digest.
    pub digest: String,
}

/// Hex characters of the item digest that appear in the item id.
///
/// 128 bits. The attacker controls declaration names, therefore the content of
/// `after`, therefore the digest preimage; the reviewer approves *by id* and
/// `ReviewSession` resolves that id by search. A 64-bit id put a birthday
/// collision between two symbols of the attacker's own choosing at ~2^32 hashes,
/// which is minutes of laptop time — craft a benign symbol and a backdoored
/// sibling whose items collide, and the lookup decides which one the approval
/// lands on. Widening is one of two independent mitigations; the other is that
/// `ReviewSession` refuses a session with colliding ids at all.
const ID_HEX_LEN: usize = 32;

impl DiffItem {
    /// The item id a given item digest produces.
    ///
    /// Exposed so that a caller resolving an item by id can check that the id it
    /// matched really belongs to the digest the item carries, rather than
    /// trusting the search.
    pub fn id_for_digest(digest: &str) -> String {
        format!("item-{}", &digest[..ID_HEX_LEN.min(digest.len())])
    }

    /// Compute the item digest and derive the item id from it.
    pub fn finalize(mut self) -> Result<Self> {
        // Members are part of what this approval covers: approving a callable
        // approves the signature it now has, so a parameter moving must drop a
        // prior approval of its callable.
        let digest = crate::canonical::digest_of(&serde_json::json!({
            "operation": self.operation,
            "symbol_key": self.symbol_key,
            "before": self.before,
            "after": self.after,
            "members": self.members,
        }))?;
        self.id = Self::id_for_digest(&digest);
        self.digest = digest;
        Ok(self)
    }
}

/// Whether a symbol is separately approvable.
///
/// A trait so `diff` need not depend on `policy`, and so a caller with a
/// different rule — a test, a client with its own view — can supply one.
pub trait Reviewable {
    /// Whether this symbol gets its own review item.
    fn includes(&self, node: &CanonicalNode) -> bool;
}

/// Every symbol is separately approvable.
///
/// The behaviour before review narrowing, kept so `compute` stays meaningful
/// for callers that have no policy in hand.
pub struct EverythingReviewable;

impl Reviewable for EverythingReviewable {
    fn includes(&self, _node: &CanonicalNode) -> bool {
        true
    }
}

impl Reviewable for crate::policy::ReviewablePolicy {
    fn includes(&self, node: &CanonicalNode) -> bool {
        crate::policy::ReviewablePolicy::includes(self, node)
    }
}

/// The nearest ancestor of a symbol that is separately approvable.
///
/// Walks `parent_key` rather than the key's own text: a filtered-out parent is
/// reattached elsewhere during surface construction, so key arithmetic would
/// climb a chain that does not exist.
fn nearest_reviewable(
    key: &SymbolKey,
    signed: &Surface,
    current: &Surface,
    reviewable: &dyn Reviewable,
) -> Option<SymbolKey> {
    let mut at = key.clone();
    // Bounded: an ancestor chain shortens on every step, and a malformed
    // surface must not be able to spin this.
    for _ in 0..64 {
        let node = current.get(&at).or_else(|| signed.get(&at))?;
        let parent = node.parent_key.clone()?;
        let owner = current.get(&parent).or_else(|| signed.get(&parent))?;
        if reviewable.includes(owner) {
            return Some(parent);
        }
        at = parent;
    }
    None
}

/// A placeholder used only to move a `DiffItem` out for re-finalization.
fn placeholder() -> DiffItem {
    DiffItem {
        id: String::new(),
        operation: DiffOp::Changed,
        symbol_key: SymbolKey::new(""),
        before: None,
        after: None,
        changed_fields: Vec::new(),
        members: Vec::new(),
        digest: String::new(),
    }
}

/// One non-reviewable symbol that moved, reported on its reviewable ancestor.
///
/// A reviewer told only that a callable changed would re-read the whole
/// signature hunting for the one argument that moved. This names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberChange {
    /// What happened to the member.
    pub operation: DiffOp,
    /// The member's own canonical key, unchanged.
    pub symbol_key: SymbolKey,
    /// The member's declared name.
    pub name: String,
    /// The signed member, absent for an addition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<CanonicalNode>,
    /// The current member, absent for a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<CanonicalNode>,
    /// Canonical fields that differ, sorted; empty unless `Changed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_fields: Vec<String>,
}

/// Every difference between two surfaces, in canonical key order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceDiff {
    /// One item per differing canonical key, sorted by key then operation.
    pub items: Vec<DiffItem>,
}

impl SurfaceDiff {
    /// Derive review work from the exact difference between two surfaces.
    ///
    /// Child changes never mark an unchanged parent changed: each node's
    /// canonical content is independent of its children.
    pub fn compute(signed: &Surface, current: &Surface) -> Result<SurfaceDiff> {
        Self::compute_reviewable(signed, current, &EverythingReviewable)
    }

    /// Derive review work, folding non-reviewable symbols into their ancestors.
    ///
    /// A symbol the policy does not make separately approvable produces no item.
    /// Its change is attributed to the nearest ancestor that *is* approvable,
    /// which becomes a changed item carrying it as a member — so the change is
    /// still reviewed, still signed, and read where it means something.
    ///
    /// A non-reviewable symbol with no reviewable ancestor keeps its own item.
    /// Silently dropping it would be a change nobody ever sees, and the case is
    /// real: a workspace can hold methods whose implemented type is foreign and
    /// therefore absent, leaving genuinely public API with nowhere to attach.
    pub fn compute_reviewable(
        signed: &Surface,
        current: &Surface,
        reviewable: &dyn Reviewable,
    ) -> Result<SurfaceDiff> {
        let raw = Self::compute_flat(signed, current)?;
        let mut owned: BTreeMap<SymbolKey, Vec<MemberChange>> = BTreeMap::new();
        let mut items: Vec<DiffItem> = Vec::new();

        for item in raw.items {
            let node = item.after.as_ref().or(item.before.as_ref());
            let is_reviewable = node.is_none_or(|node| reviewable.includes(node));
            if is_reviewable {
                items.push(item);
                continue;
            }
            match nearest_reviewable(&item.symbol_key, signed, current, reviewable) {
                Some(owner) => owned.entry(owner).or_default().push(MemberChange {
                    operation: item.operation,
                    name: node.map(|n| n.name.clone()).unwrap_or_default(),
                    symbol_key: item.symbol_key,
                    before: item.before,
                    after: item.after,
                    changed_fields: item.changed_fields,
                }),
                // Nothing to attach to. Keeping the item is the only way the
                // change stays visible at all.
                None => items.push(item),
            }
        }

        // An owner with members but no item of its own reopened solely because
        // something beneath it moved.
        for (owner, mut members) in owned {
            members.sort_by(|a, b| a.symbol_key.cmp(&b.symbol_key));
            match items.iter_mut().find(|item| item.symbol_key == owner) {
                Some(item) => {
                    item.members = members;
                    if !item.changed_fields.is_empty() {
                        item.changed_fields.push("members".into());
                        item.changed_fields.sort();
                    }
                    *item = std::mem::replace(item, placeholder()).finalize()?;
                }
                None => {
                    let node = current.get(&owner).or_else(|| signed.get(&owner));
                    items.push(
                        DiffItem {
                            id: String::new(),
                            operation: DiffOp::Changed,
                            symbol_key: owner.clone(),
                            before: signed.get(&owner).cloned(),
                            after: node.cloned(),
                            changed_fields: vec!["members".into()],
                            members,
                            digest: String::new(),
                        }
                        .finalize()?,
                    );
                }
            }
        }

        items.sort_by(|a, b| (&a.symbol_key, a.operation).cmp(&(&b.symbol_key, b.operation)));
        Ok(SurfaceDiff { items })
    }

    fn compute_flat(signed: &Surface, current: &Surface) -> Result<SurfaceDiff> {
        let mut items = Vec::with_capacity(current.len());

        for after in &current.nodes {
            match signed.get(&after.key) {
                None => items.push(
                    DiffItem {
                        id: String::new(),
                        operation: DiffOp::Added,
                        symbol_key: after.key.clone(),
                        before: None,
                        after: Some(after.clone()),
                        changed_fields: Vec::new(),
                        members: Vec::new(),
                        digest: String::new(),
                    }
                    .finalize()?,
                ),
                // Both surfaces are built normalized, so structural equality is
                // already canonical equality; re-normalizing here could only
                // diverge from what was signed.
                Some(before) if before != after => items.push(
                    DiffItem {
                        id: String::new(),
                        operation: DiffOp::Changed,
                        symbol_key: after.key.clone(),
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                        changed_fields: changed_fields(before, after),
                        members: Vec::new(),
                        digest: String::new(),
                    }
                    .finalize()?,
                ),
                Some(_) => {}
            }
        }

        for before in &signed.nodes {
            if current.get(&before.key).is_none() {
                items.push(
                    DiffItem {
                        id: String::new(),
                        operation: DiffOp::Removed,
                        symbol_key: before.key.clone(),
                        before: Some(before.clone()),
                        after: None,
                        changed_fields: Vec::new(),
                        members: Vec::new(),
                        digest: String::new(),
                    }
                    .finalize()?,
                );
            }
        }

        items.sort_by(|a, b| {
            a.symbol_key
                .cmp(&b.symbol_key)
                .then_with(|| a.operation.cmp(&b.operation))
        });
        Ok(SurfaceDiff { items })
    }

    /// Whether the two surfaces are identical.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Count of items per operation, as (added, removed, changed).
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for item in &self.items {
            match item.operation {
                DiffOp::Added => counts.0 += 1,
                DiffOp::Removed => counts.1 += 1,
                DiffOp::Changed => counts.2 += 1,
            }
        }
        counts
    }
}

/// Names of the canonical fields that differ between two nodes, sorted.
///
/// Fields are compared as typed values rather than as serialized JSON: the
/// canonical node skips empty optionals when serializing, so a JSON walk would
/// report presence changes instead of value changes.
pub fn changed_fields(before: &CanonicalNode, after: &CanonicalNode) -> Vec<String> {
    // `key` is deliberately absent: items are matched by key, so it cannot differ.
    let mut names: Vec<String> = Vec::new();
    if before.language != after.language {
        names.push("language".into());
    }
    if before.parent_key != after.parent_key {
        names.push("parent_key".into());
    }
    if before.name != after.name {
        names.push("name".into());
    }
    if before.kind != after.kind {
        names.push("kind".into());
    }
    if before.disambiguator != after.disambiguator {
        names.push("disambiguator".into());
    }
    if before.position_within_parent != after.position_within_parent {
        names.push("position_within_parent".into());
    }
    if before.visibility != after.visibility {
        names.push("visibility".into());
    }
    if before.summary != after.summary {
        names.push("summary".into());
    }
    if before.extended_documentation != after.extended_documentation {
        names.push("extended_documentation".into());
    }
    if before.examples != after.examples {
        names.push("examples".into());
    }
    if before.doc_links != after.doc_links {
        names.push("doc_links".into());
    }
    if before.shape != after.shape {
        names.push("shape".into());
        names.extend(changed_shape_fields(&before.shape, &after.shape));
    }
    if before.resolved_type_references != after.resolved_type_references {
        names.push("resolved_type_references".into());
    }
    if before.labels != after.labels {
        names.push("labels".into());
    }
    if before.origin != after.origin {
        names.push("origin".into());
    }
    names.sort();
    names.dedup();
    names
}

/// Dotted sub-names of the shape fields that differ, so a reviewer sees what moved.
fn changed_shape_fields(before: &Shape, after: &Shape) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if before.form != after.form {
        names.push("shape.form".into());
    }
    if before.declared_type != after.declared_type {
        names.push("shape.declared_type".into());
    }
    if before.return_type != after.return_type {
        names.push("shape.return_type".into());
    }
    if before.payload != after.payload {
        names.push("shape.payload".into());
    }
    if before.default_value != after.default_value {
        names.push("shape.default_value".into());
    }
    if before.modifiers != after.modifiers {
        names.push("shape.modifiers".into());
    }
    if before.bounds != after.bounds {
        names.push("shape.bounds".into());
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::NORMALIZATION_VERSION;
    use crate::symbol::{Origin, ShapeForm, SymbolKind, Visibility};

    fn node(key: &str, name: &str, kind: SymbolKind) -> CanonicalNode {
        let key = SymbolKey::new(key);
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent(),
            key,
            name: name.into(),
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A thing.".into()),
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn surface(nodes: Vec<CanonicalNode>) -> Surface {
        Surface::new(NORMALIZATION_VERSION, nodes)
    }

    /// An enum with one variant, the shape a container-plus-child test needs.
    fn enum_with_variants(variants: &[&str]) -> Vec<CanonicalNode> {
        let mut nodes = vec![node("rust::enum:E", "E", SymbolKind::Enum)];
        for (index, variant) in variants.iter().enumerate() {
            let mut child = node(
                &format!("rust::enum:E/variant:{variant}"),
                variant,
                SymbolKind::EnumVariant,
            );
            child.position_within_parent = Some(index as u32);
            child.shape.form = ShapeForm::Variant;
            nodes.push(child);
        }
        nodes
    }

    #[test]
    fn an_addition_is_one_item_with_no_before() {
        let signed = surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]);
        let current = surface(vec![
            node("rust::struct:A", "A", SymbolKind::Struct),
            node("rust::struct:B", "B", SymbolKind::Struct),
        ]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 1);
        let item = &diff.items[0];
        assert_eq!(item.operation, DiffOp::Added);
        assert_eq!(item.symbol_key.as_str(), "rust::struct:B");
        assert!(item.before.is_none());
        assert_eq!(item.after.as_ref().unwrap().name, "B");
        assert!(item.changed_fields.is_empty());
        assert_eq!(diff.counts(), (1, 0, 0));
    }

    #[test]
    fn a_removal_is_one_item_with_no_after() {
        let signed = surface(vec![
            node("rust::struct:A", "A", SymbolKind::Struct),
            node("rust::struct:B", "B", SymbolKind::Struct),
        ]);
        let current = surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 1);
        let item = &diff.items[0];
        assert_eq!(item.operation, DiffOp::Removed);
        assert_eq!(item.symbol_key.as_str(), "rust::struct:B");
        assert_eq!(item.before.as_ref().unwrap().name, "B");
        assert!(item.after.is_none());
        assert!(item.changed_fields.is_empty());
        assert_eq!(diff.counts(), (0, 1, 0));
    }

    #[test]
    fn a_content_change_is_one_item_carrying_both_sides() {
        let signed = surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]);
        let mut changed = node("rust::struct:A", "A", SymbolKind::Struct);
        changed.summary = Some("A different thing.".into());
        let current = surface(vec![changed]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 1);
        let item = &diff.items[0];
        assert_eq!(item.operation, DiffOp::Changed);
        assert_eq!(item.symbol_key.as_str(), "rust::struct:A");
        assert_eq!(item.before.as_ref().unwrap().summary.as_deref(), Some("A thing."));
        assert_eq!(
            item.after.as_ref().unwrap().summary.as_deref(),
            Some("A different thing.")
        );
        assert_eq!(item.changed_fields, vec!["summary".to_string()]);
        assert_eq!(diff.counts(), (0, 0, 1));
    }

    #[test]
    fn identical_surfaces_produce_no_work() {
        let signed = surface(enum_with_variants(&["A", "B"]));
        let current = surface(enum_with_variants(&["A", "B"]));
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert!(diff.is_empty());
        assert_eq!(diff.counts(), (0, 0, 0));
    }

    #[test]
    fn item_digests_are_stable_and_content_bound() {
        let signed = surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]);
        let mut changed = node("rust::struct:A", "A", SymbolKind::Struct);
        changed.summary = Some("A different thing.".into());
        let current = surface(vec![changed.clone()]);

        let first = SurfaceDiff::compute(&signed, &current).unwrap();
        let second = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(first.items[0].digest, second.items[0].digest);

        // A different `after` must move the digest, or approval would carry over.
        let mut other = changed;
        other.summary = Some("A third thing.".into());
        let third = SurfaceDiff::compute(&signed, &surface(vec![other])).unwrap();
        assert_ne!(first.items[0].digest, third.items[0].digest);

        // So must a different `before`, for the same reason.
        let mut older = node("rust::struct:A", "A", SymbolKind::Struct);
        older.visibility = Visibility::Private;
        let fourth = SurfaceDiff::compute(&surface(vec![older]), &current).unwrap();
        assert_ne!(first.items[0].digest, fourth.items[0].digest);
    }

    #[test]
    fn operation_is_part_of_the_item_digest() {
        let after = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut before = after.clone();
        before.summary = Some("An older thing.".into());

        let added = SurfaceDiff::compute(&surface(vec![]), &surface(vec![after.clone()])).unwrap();
        let changed = SurfaceDiff::compute(&surface(vec![before]), &surface(vec![after])).unwrap();

        assert_eq!(added.items[0].operation, DiffOp::Added);
        assert_eq!(changed.items[0].operation, DiffOp::Changed);
        assert_ne!(added.items[0].digest, changed.items[0].digest);
        assert_ne!(added.items[0].id, changed.items[0].id);
    }

    #[test]
    fn an_item_id_is_bound_to_its_full_digest() {
        let diff = SurfaceDiff::compute(
            &surface(vec![]),
            &surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]),
        )
        .unwrap();
        let item = &diff.items[0];
        assert_eq!(DiffItem::id_for_digest(&item.digest), item.id);
        // 128 bits, not 64: a birthday collision over attacker-chosen names is
        // ~2^64 hashes rather than ~2^32.
        assert_eq!(item.id.len(), "item-".len() + 32);
    }

    #[test]
    fn item_ids_are_short_hex_and_unique() {
        let signed = surface(vec![node("rust::struct:A", "A", SymbolKind::Struct)]);
        let current = surface(vec![
            node("rust::struct:B", "B", SymbolKind::Struct),
            node("rust::struct:C", "C", SymbolKind::Struct),
        ]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 3);

        let mut ids: Vec<&str> = Vec::new();
        for item in &diff.items {
            let hex = item.id.strip_prefix("item-").expect("item id prefix");
            assert_eq!(hex.len(), 32);
            assert!(hex.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(item.digest.starts_with(hex));
            ids.push(&item.id);
        }
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn adding_a_variant_leaves_the_enum_alone() {
        let signed = surface(enum_with_variants(&["A"]));
        let current = surface(enum_with_variants(&["A", "B"]));
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 1);
        assert_eq!(diff.items[0].operation, DiffOp::Added);
        assert_eq!(diff.items[0].symbol_key.as_str(), "rust::enum:E/variant:B");
        assert!(!diff
            .items
            .iter()
            .any(|item| item.symbol_key.as_str() == "rust::enum:E"));
    }

    #[test]
    fn adding_a_parameter_leaves_the_method_alone() {
        // asserts the diff never derives a parent change from a new child, not
        // that a real arity change would go unreported.
        let method = node("rust::struct:S/method:go", "go", SymbolKind::Method);
        let param = |name: &str, index: u32| {
            let mut p = node(
                &format!("rust::struct:S/method:go/param:{name}"),
                name,
                SymbolKind::Parameter,
            );
            p.position_within_parent = Some(index);
            p.shape.form = ShapeForm::ParameterDecl;
            p
        };
        let signed = surface(vec![method.clone(), param("a", 0)]);
        let current = surface(vec![method, param("a", 0), param("b", 1)]);

        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.items.len(), 1);
        assert_eq!(diff.items[0].operation, DiffOp::Added);
        assert_eq!(
            diff.items[0].symbol_key.as_str(),
            "rust::struct:S/method:go/param:b"
        );
    }

    #[test]
    fn a_move_is_a_removal_plus_an_addition_not_a_change() {
        let signed = surface(vec![node("rust::mod:a/struct:T", "T", SymbolKind::Struct)]);
        let current = surface(vec![node("rust::mod:b/struct:T", "T", SymbolKind::Struct)]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.counts(), (1, 1, 0));
        let ops: Vec<(&str, DiffOp)> = diff
            .items
            .iter()
            .map(|item| (item.symbol_key.as_str(), item.operation))
            .collect();
        assert_eq!(
            ops,
            vec![
                ("rust::mod:a/struct:T", DiffOp::Removed),
                ("rust::mod:b/struct:T", DiffOp::Added),
            ]
        );
    }

    #[test]
    fn a_rename_is_a_removal_plus_an_addition_not_a_change() {
        let signed = surface(vec![node("rust::struct:Old", "Old", SymbolKind::Struct)]);
        let current = surface(vec![node("rust::struct:New", "New", SymbolKind::Struct)]);
        let diff = SurfaceDiff::compute(&signed, &current).unwrap();
        assert_eq!(diff.counts(), (1, 1, 0));
        assert!(diff.items.iter().all(|item| item.operation != DiffOp::Changed));
    }

    #[test]
    fn changed_fields_names_a_summary_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.summary = Some("Something else.".into());
        assert_eq!(changed_fields(&before, &after), vec!["summary".to_string()]);
    }

    #[test]
    fn changed_fields_names_an_extended_documentation_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.extended_documentation = Some("More detail.".into());
        assert_eq!(changed_fields(&before, &after), vec!["extended_documentation".to_string()]);
    }

    #[test]
    fn changed_fields_names_an_examples_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.examples = vec![crate::symbol::DocExample {
            info_string: "rust".into(),
            code: "let x = 1;".into(),
        }];
        assert_eq!(changed_fields(&before, &after), vec!["examples".to_string()]);
    }

    #[test]
    fn changed_fields_names_a_doc_links_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.doc_links = vec![crate::symbol::DocLink {
            text: "Other".into(),
            target: crate::symbol::DocLinkTarget::Unresolved,
        }];
        assert_eq!(changed_fields(&before, &after), vec!["doc_links".to_string()]);
    }

    #[test]
    fn changed_fields_names_a_visibility_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.visibility = Visibility::Private;
        assert_eq!(changed_fields(&before, &after), vec!["visibility".to_string()]);
    }

    #[test]
    fn changed_fields_names_a_label_change() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.labels = vec!["public-api".into()];
        assert_eq!(changed_fields(&before, &after), vec!["labels".to_string()]);
    }

    #[test]
    fn changed_fields_names_a_parameter_position_change() {
        let mut before = node("rust::fn:f/param:x", "x", SymbolKind::Parameter);
        before.position_within_parent = Some(0);
        let mut after = before.clone();
        after.position_within_parent = Some(1);
        assert_eq!(
            changed_fields(&before, &after),
            vec!["position_within_parent".to_string()]
        );
    }

    #[test]
    fn changed_fields_names_shape_and_the_sub_field_that_moved() {
        let mut before = node("rust::struct:S/field:x", "x", SymbolKind::Field);
        before.shape.declared_type = Some("u32".into());
        let mut after = before.clone();
        after.shape.declared_type = Some("u64".into());
        assert_eq!(
            changed_fields(&before, &after),
            vec!["shape".to_string(), "shape.declared_type".to_string()]
        );
    }

    #[test]
    fn changed_fields_names_every_shape_sub_field_that_moved() {
        let before = node("rust::fn:f", "f", SymbolKind::Function);
        let mut after = before.clone();
        after.shape = Shape {
            form: ShapeForm::Callable,
            declared_type: Some("D".into()),
            return_type: Some("R".into()),
            payload: Some("P".into()),
            default_value: Some("V".into()),
            modifiers: vec!["async".into()],
            bounds: vec!["Send".into()],
        };
        assert_eq!(
            changed_fields(&before, &after),
            vec![
                "shape".to_string(),
                "shape.bounds".to_string(),
                "shape.declared_type".to_string(),
                "shape.default_value".to_string(),
                "shape.form".to_string(),
                "shape.modifiers".to_string(),
                "shape.payload".to_string(),
                "shape.return_type".to_string(),
            ]
        );
    }

    #[test]
    fn changed_fields_names_a_kind_change() {
        // Reachable through `changed_fields` alone: a real kind change moves the
        // key, so the diff would report it as a removal plus an addition.
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        let mut after = before.clone();
        after.kind = SymbolKind::Class;
        assert_eq!(changed_fields(&before, &after), vec!["kind".to_string()]);
    }

    #[test]
    fn changed_fields_is_empty_for_identical_nodes() {
        let before = node("rust::struct:A", "A", SymbolKind::Struct);
        assert!(changed_fields(&before, &before.clone()).is_empty());
    }

    #[test]
    fn insertion_order_does_not_change_the_diff() {
        let signed_nodes = vec![
            node("rust::struct:A", "A", SymbolKind::Struct),
            node("rust::struct:B", "B", SymbolKind::Struct),
            node("rust::struct:C", "C", SymbolKind::Struct),
        ];
        let mut current_nodes = vec![
            node("rust::struct:A", "A", SymbolKind::Struct),
            node("rust::struct:C", "C", SymbolKind::Struct),
            node("rust::struct:D", "D", SymbolKind::Struct),
        ];
        current_nodes[1].summary = Some("Changed.".into());

        let forward = SurfaceDiff::compute(
            &surface(signed_nodes.clone()),
            &surface(current_nodes.clone()),
        )
        .unwrap();

        let mut reversed_signed = signed_nodes;
        reversed_signed.reverse();
        let mut reversed_current = current_nodes;
        reversed_current.reverse();
        let backward =
            SurfaceDiff::compute(&surface(reversed_signed), &surface(reversed_current)).unwrap();

        assert_eq!(forward, backward);
        assert_eq!(forward.counts(), (1, 1, 1));
    }
}
