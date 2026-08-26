//! The deterministic hierarchical projection of a review session.
//!
//! The reviewer never sees the whole codebase and never sees only the diff. What
//! they see is built mechanically from the two surfaces and the session, by the
//! numbered rules in `openspec/changes/build-symbol-gate-webapp/design.md`
//! § Deterministic context projection:
//!
//! 1. every added, removed, and changed review item;
//! 2. every actual ancestor needed to reach each item from its package root;
//! 3. every direct child of a review item;
//! 4. the complete direct child list of a review item's parent;
//! 5. every named parameter of a visible callable;
//! 6. every direct member of a type that is visible because it or a descendant
//!    changed;
//! 7. everything else in the projection marked non-reviewable rather than
//!    omitted or disguised.
//!
//! Two properties matter more than any of the rules. Every review item is
//! present — a dropped row is a symbol that gets signed without being reviewed —
//! and the output is a total function of its input, so the same scan always
//! produces the same tree in the same order.
//!
//! This module is pure: no `Workspace`, no filesystem, no process, no clock.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use symbol_gate_core::symbol::{CanonicalNode, SymbolKey, SymbolKind};
use symbol_gate_core::{Error, ErrorCode, ErrorDetail, Result};

use crate::engine::EngineSnapshot;

/// Which surface a projected row's symbol still lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Presence {
    /// The symbol exists in the current surface.
    Current,
    /// The symbol exists only in the approved surface and is shown in its
    /// former actual location.
    Removed,
}

/// One row of the projected review tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedNode {
    /// The row's canonical symbol key.
    pub key: SymbolKey,
    /// The key of this row's parent **row**, or `None` when this row is a root
    /// of the projection.
    ///
    /// Deliberately not the raw `node.parent_key`: a symbol whose declared
    /// parent is in neither surface, or is outside the projection, is a root
    /// here. The frontend must never have to invent a row to satisfy a dangling
    /// parent. The declared parent remains available as `node.parent_key`.
    pub parent_key: Option<SymbolKey>,
    /// The canonical symbol, cloned from whichever surface supplied it.
    pub node: CanonicalNode,
    /// Whether the symbol still exists.
    pub presence: Presence,
    /// The review item this row *is*, or `None` for unchanged context.
    ///
    /// Context rows are selectable and inspectable but never approvable.
    pub item_id: Option<String>,
    /// Whether another row in this projection names this key as its parent.
    pub has_children: bool,
    /// Zero for a root, parent depth plus one otherwise.
    pub depth: u32,
}

/// The complete deterministic projection, in pre-order tree order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    /// Every visible row, pre-order. Index in this vector is the canonical tree
    /// order the reviewer navigates with `J`/`K`.
    pub nodes: Vec<ProjectedNode>,
}

impl Projection {
    /// Whether a symbol has a row in this projection.
    ///
    /// Answers "reveal it in the tree, or open it read-only" for type navigation.
    pub fn contains_key(&self, key: &SymbolKey) -> bool {
        self.nodes.iter().any(|projected| &projected.key == key)
    }
}

/// Project one engine snapshot into the deterministic review tree.
///
/// Fails closed with [`ErrorCode::Malformed`]. A session item whose symbol is in
/// neither surface, two items for one symbol, and a parent cycle are all
/// errors: none can be rendered honestly, and a partial tree is a tree that
/// hides review work. Not `SessionMissing` — the session exists — and not
/// `SessionStale`, whose remedy is to re-read and retry; re-reading cannot
/// reconcile a session with surfaces it does not describe.
pub fn project(snapshot: &EngineSnapshot) -> Result<Projection> {
    let merged = Merged::build(snapshot)?;

    // One row per item and one item per row: the completeness invariant is
    // stated as an equality, so a session that reviews one symbol twice cannot
    // be rendered at all.
    let mut item_by_symbol: BTreeMap<SymbolKey, String> = BTreeMap::new();
    for item in &snapshot.session.items {
        if !merged.contains(&item.symbol_key) {
            return Err(Error::new(
                ErrorCode::Malformed,
                format!(
                    "review item {} concerns {}, which is in neither the current nor the \
                     approved surface; the session does not describe these surfaces",
                    item.id, item.symbol_key
                ),
            )
            .with_details([
                ErrorDetail::Item(item.id.clone()),
                ErrorDetail::Symbol(item.symbol_key.to_string()),
            ]));
        }
        if let Some(existing) = item_by_symbol.insert(item.symbol_key.clone(), item.id.clone()) {
            return Err(Error::new(
                ErrorCode::Malformed,
                format!(
                    "review items {} and {} both concern {}; one symbol cannot carry two \
                     independent decisions on one row",
                    existing, item.id, item.symbol_key
                ),
            )
            .with_details([
                ErrorDetail::Item(existing),
                ErrorDetail::Item(item.id.clone()),
                ErrorDetail::Symbol(item.symbol_key.to_string()),
            ]));
        }
    }

    let visible = visible_set(&merged, &item_by_symbol);
    Ok(emit(&merged, &visible, &item_by_symbol))
}

/// Rules 1-6, applied to closure.
fn visible_set(
    merged: &Merged,
    item_by_symbol: &BTreeMap<SymbolKey, String>,
) -> BTreeSet<SymbolKey> {
    // (1) and (2). Kept as its own set because rule (6) asks not merely whether
    // a type is visible but *why*: a type shown as a peer of a changed sibling
    // is context, and expanding its whole membership would bury the change.
    let mut changed_chain: BTreeSet<SymbolKey> = BTreeSet::new();
    for key in item_by_symbol.keys() {
        let mut cursor = Some(key.clone());
        while let Some(current) = cursor {
            cursor = merged.existing_parent(&current);
            changed_chain.insert(current);
        }
    }
    let mut visible = changed_chain.clone();

    for key in item_by_symbol.keys() {
        // (3) a container under review is judged by what it contains.
        visible.extend(merged.children(key).cloned());
        // (4) a changed child is not judgeable without the peers it sits among.
        if let Some(parent) = merged.existing_parent(key) {
            visible.extend(merged.children(&parent).cloned());
        }
    }

    // (6) the local vocabulary of a type whose own name or whose descendant is
    // under review.
    for key in &changed_chain {
        if merged.kind(key).is_some_and(is_type_declaration) {
            visible.extend(merged.children(key).cloned());
        }
    }

    // (5) a callable's parameter names are the reviewable content of its
    // signature, so they follow it wherever it became visible.
    let mut pending: Vec<SymbolKey> = visible.iter().cloned().collect();
    while let Some(key) = pending.pop() {
        if !merged.kind(&key).is_some_and(is_callable) {
            continue;
        }
        let parameters: Vec<SymbolKey> = merged
            .children(&key)
            .filter(|child| merged.kind(child).is_some_and(SymbolKind::is_parameter))
            .cloned()
            .collect();
        for parameter in parameters {
            if visible.insert(parameter.clone()) {
                pending.push(parameter);
            }
        }
    }

    // Rules (3) to (6) only ever add children of already-visible nodes, so this
    // closure is normally a no-op. It is kept because the alternative failure is
    // a row whose parent is missing, which the frontend can only render by
    // inventing hierarchy.
    let mut pending: Vec<SymbolKey> = visible.iter().cloned().collect();
    while let Some(key) = pending.pop() {
        if let Some(parent) = merged.existing_parent(&key) {
            if visible.insert(parent.clone()) {
                pending.push(parent);
            }
        }
    }

    visible
}

/// Walk the visible set in pre-order, assigning depth and disclosure.
fn emit(
    merged: &Merged,
    visible: &BTreeSet<SymbolKey>,
    item_by_symbol: &BTreeMap<SymbolKey, String>,
) -> Projection {
    let mut children: BTreeMap<SymbolKey, Vec<SymbolKey>> = BTreeMap::new();
    let mut roots: Vec<SymbolKey> = Vec::new();
    // `visible` is a BTreeSet, so both roots and every child list start in
    // ascending key order before the sibling rule reorders them.
    for key in visible {
        match merged.existing_parent(key) {
            Some(parent) if visible.contains(&parent) => {
                children.entry(parent).or_default().push(key.clone());
            }
            _ => roots.push(key.clone()),
        }
    }
    for siblings in children.values_mut() {
        siblings.sort_by(|a, b| sibling_order(merged, a, b));
    }

    let mut nodes = Vec::with_capacity(visible.len());
    let mut stack: Vec<(SymbolKey, u32)> =
        roots.iter().rev().map(|key| (key.clone(), 0)).collect();
    while let Some((key, depth)) = stack.pop() {
        let (node, presence) = merged.entry(&key);
        let row_children = children.get(&key);
        nodes.push(ProjectedNode {
            parent_key: merged.existing_parent(&key).filter(|p| visible.contains(p)),
            node: node.clone(),
            presence,
            item_id: item_by_symbol.get(&key).cloned(),
            has_children: row_children.is_some_and(|c| !c.is_empty()),
            depth,
            key,
        });
        if let Some(row_children) = row_children {
            for child in row_children.iter().rev() {
                stack.push((child.clone(), depth + 1));
            }
        }
    }

    Projection { nodes }
}

/// The total sibling order: declared position first, canonical key otherwise.
///
/// `position_within_parent` is present exactly where source order carries
/// meaning — parameters, generic parameters, positional variants — so it
/// outranks the key. A positioned sibling sorts before an unpositioned one so
/// that a callable's parameters cannot be interleaved with anything else.
fn sibling_order(merged: &Merged, a: &SymbolKey, b: &SymbolKey) -> Ordering {
    match (merged.position(a), merged.position(b)) {
        (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

/// The kinds whose direct members are the local vocabulary of a change.
///
/// Narrower than [`SymbolKind::is_context_bearing`], which also covers packages
/// and modules: expanding every member of every type in a changed module would
/// render most of a codebase.
fn is_type_declaration(kind: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(kind, Struct | Class | Enum | Union | Interface | Trait | TypeAlias)
}

/// The kinds that own named parameters.
fn is_callable(kind: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(kind, Function | Method | Constructor)
}

/// The current and approved surfaces as one addressable symbol space.
///
/// A removed symbol has to appear in its former actual location, and its
/// ancestors may be removed too, so neither surface alone can supply the tree.
struct Merged {
    nodes: BTreeMap<SymbolKey, (CanonicalNode, Presence)>,
    children: BTreeMap<SymbolKey, BTreeSet<SymbolKey>>,
}

impl Merged {
    fn build(snapshot: &EngineSnapshot) -> Result<Merged> {
        let mut nodes: BTreeMap<SymbolKey, (CanonicalNode, Presence)> = BTreeMap::new();
        // Approved first, then current overwrites: a symbol that still exists is
        // reviewed as it is now, not as it was signed.
        if let Some(approved) = &snapshot.approved {
            for node in &approved.nodes {
                nodes.insert(node.key.clone(), (node.clone(), Presence::Removed));
            }
        }
        for node in &snapshot.current.nodes {
            nodes.insert(node.key.clone(), (node.clone(), Presence::Current));
        }

        // `parent_key` is authoritative and the key string is not: `scan`
        // reattaches a node to its nearest surviving ancestor when a parent is
        // filtered out, so a child's key need not be a prefix of its parent's.
        // Edges to symbols no surface reported are dropped rather than
        // fabricated; those nodes become projection roots.
        let mut children: BTreeMap<SymbolKey, BTreeSet<SymbolKey>> = BTreeMap::new();
        for (key, (node, _)) in &nodes {
            if let Some(parent) = &node.parent_key {
                if nodes.contains_key(parent) {
                    children.entry(parent.clone()).or_default().insert(key.clone());
                }
            }
        }

        let merged = Merged { nodes, children };
        merged.reject_parent_cycles()?;
        Ok(merged)
    }

    /// Refuse a surface whose parent edges form a cycle.
    ///
    /// A cycle would make the pre-order walk non-terminating, and a review tool
    /// that hangs is strictly worse than one that refuses: the reviewer cannot
    /// tell a hang from a slow scan, and nothing tells them work is being hidden.
    fn reject_parent_cycles(&self) -> Result<()> {
        let mut sound: BTreeSet<&SymbolKey> = BTreeSet::new();
        for key in self.nodes.keys() {
            let mut chain: Vec<&SymbolKey> = Vec::new();
            let mut seen: BTreeSet<&SymbolKey> = BTreeSet::new();
            let mut cursor = Some(key);
            while let Some(current) = cursor {
                if sound.contains(current) {
                    break;
                }
                if !seen.insert(current) {
                    return Err(Error::new(
                        ErrorCode::Malformed,
                        format!("symbol surface has a parent cycle through {current}"),
                    )
                    .with_detail(ErrorDetail::Symbol(current.to_string())));
                }
                chain.push(current);
                cursor = self
                    .nodes
                    .get(current)
                    .and_then(|(node, _)| node.parent_key.as_ref())
                    .and_then(|parent| self.nodes.get_key_value(parent).map(|(k, _)| k));
            }
            sound.extend(chain);
        }
        Ok(())
    }

    fn contains(&self, key: &SymbolKey) -> bool {
        self.nodes.contains_key(key)
    }

    fn entry(&self, key: &SymbolKey) -> (&CanonicalNode, Presence) {
        let (node, presence) = self
            .nodes
            .get(key)
            .expect("projection only ever emits keys taken from the merged surfaces");
        (node, *presence)
    }

    /// This symbol's declared parent, when some surface actually reported it.
    fn existing_parent(&self, key: &SymbolKey) -> Option<SymbolKey> {
        let (node, _) = self.nodes.get(key)?;
        let parent = node.parent_key.as_ref()?;
        self.nodes.contains_key(parent).then(|| parent.clone())
    }

    fn children(&self, key: &SymbolKey) -> impl Iterator<Item = &SymbolKey> {
        self.children.get(key).into_iter().flatten()
    }

    fn kind(&self, key: &SymbolKey) -> Option<SymbolKind> {
        self.nodes.get(key).map(|(node, _)| node.kind)
    }

    fn position(&self, key: &SymbolKey) -> Option<u32> {
        self.nodes.get(key).and_then(|(node, _)| node.position_within_parent)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use symbol_gate_core::approval::ApprovalKind;
    use symbol_gate_core::diff::DiffOp;
    use symbol_gate_core::review::{Completeness, Decision, ReviewItem, ReviewSession};
    use symbol_gate_core::surface::Surface;
    use symbol_gate_core::symbol::{Origin, Shape, SymbolKind, Visibility};

    use super::*;

    // --- builders -------------------------------------------------------

    /// One canonical node under `parent`, or a top-level package when absent.
    fn node(parent: Option<&CanonicalNode>, kind: SymbolKind, name: &str) -> CanonicalNode {
        let (key, parent_key) = match parent {
            Some(parent) => (parent.key.child(kind, name, None), Some(parent.key.clone())),
            None => (SymbolKey::root("rust").child(kind, name, None), None),
        };
        CanonicalNode {
            language: "rust".into(),
            key,
            parent_key,
            name: name.into(),
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some(format!("The {name} symbol.")),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    /// Give a node a declared sibling position.
    fn at(mut node: CanonicalNode, position: u32) -> CanonicalNode {
        node.position_within_parent = Some(position);
        node
    }

    /// Reattach a node to a parent that is not its key prefix.
    fn under(mut node: CanonicalNode, parent_key: Option<SymbolKey>) -> CanonicalNode {
        node.parent_key = parent_key;
        node
    }

    fn item(id: &str, operation: DiffOp, key: &SymbolKey) -> ReviewItem {
        ReviewItem {
            id: id.into(),
            operation,
            symbol_key: key.clone(),
            before: None,
            after: None,
            changed_fields: Vec::new(),
            ancestors: Vec::new(),
            digest: format!("digest-{id}"),
            completeness: Completeness::Complete,
            decision: Decision::Pending,
            feedback: None,
            carried_feedback: Vec::new(),
            note_path: format!(".symbol-gate/notes/{id}.md"),
            location: None,
        }
    }

    fn snapshot(
        current: Vec<CanonicalNode>,
        approved: Option<Vec<CanonicalNode>>,
        items: Vec<ReviewItem>,
    ) -> EngineSnapshot {
        let current = Surface::new(1, current);
        let approved = approved.map(|nodes| Surface::new(1, nodes));
        EngineSnapshot {
            // Irrelevant to projection: the tree is built from the two surfaces
            // and the session, and a policy digest is neither.
            policy: crate::engine::PolicyStatus::default(),
            session: ReviewSession {
                schema_version: 1,
                repository_id: "repo".into(),
                approval_kind: ApprovalKind::Change,
                previous_surface_digest: None,
                current_surface_digest: "current".into(),
                policy_digest: "policy".into(),
                revision: 1,
                items,
            },
            current,
            approved,
        }
    }

    fn keys(projection: &Projection) -> Vec<String> {
        projection.nodes.iter().map(|n| n.key.to_string()).collect()
    }

    fn row<'a>(projection: &'a Projection, key: &SymbolKey) -> &'a ProjectedNode {
        projection
            .nodes
            .iter()
            .find(|n| &n.key == key)
            .unwrap_or_else(|| panic!("{key} is not in the projection: {:?}", keys(projection)))
    }

    /// The `nmp-nip29` hierarchy from design.md § Hierarchy, plus a second enum
    /// variant so sibling context is observable.
    struct Worked {
        pkg: CanonicalNode,
        module: CanonicalNode,
        create: CanonicalNode,
        group_id: CanonicalNode,
        relay_param: CanonicalNode,
        owner: CanonicalNode,
        error: CanonicalNode,
        missing_event_id: CanonicalNode,
        missing_relay: CanonicalNode,
        group: CanonicalNode,
        relay_field: CanonicalNode,
        publish: CanonicalNode,
        destination_relays: CanonicalNode,
    }

    impl Worked {
        fn new() -> Worked {
            let pkg = node(None, SymbolKind::Package, "nmp-nip29");
            let module = node(Some(&pkg), SymbolKind::Module, "simple_group");
            let create = node(Some(&module), SymbolKind::Function, "create_simple_group");
            let group_id = at(node(Some(&create), SymbolKind::Parameter, "group_id"), 0);
            let relay_param = at(node(Some(&create), SymbolKind::Parameter, "relay"), 1);
            let owner = at(node(Some(&create), SymbolKind::Parameter, "owner"), 2);
            let error = node(Some(&module), SymbolKind::Enum, "CreateSimpleGroupError");
            let missing_event_id = node(Some(&error), SymbolKind::EnumVariant, "MissingEventId");
            let missing_relay = node(Some(&error), SymbolKind::EnumVariant, "MissingRelay");
            let group = node(Some(&module), SymbolKind::Struct, "SimpleGroup");
            let relay_field = node(Some(&group), SymbolKind::Field, "relay");
            let publish = node(Some(&group), SymbolKind::Method, "publish");
            let destination_relays =
                at(node(Some(&publish), SymbolKind::Parameter, "destination_relays"), 0);
            Worked {
                pkg,
                module,
                create,
                group_id,
                relay_param,
                owner,
                error,
                missing_event_id,
                missing_relay,
                group,
                relay_field,
                publish,
                destination_relays,
            }
        }

        fn nodes(&self) -> Vec<CanonicalNode> {
            vec![
                self.pkg.clone(),
                self.module.clone(),
                self.create.clone(),
                self.group_id.clone(),
                self.relay_param.clone(),
                self.owner.clone(),
                self.error.clone(),
                self.missing_event_id.clone(),
                self.missing_relay.clone(),
                self.group.clone(),
                self.relay_field.clone(),
                self.publish.clone(),
                self.destination_relays.clone(),
            ]
        }
    }

    // --- 1. the design.md worked example --------------------------------

    #[test]
    fn worked_example_changed_variant_projects_its_chain_and_peers() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.missing_event_id.key)],
        );

        let projection = project(&snapshot).unwrap();

        // The function and the struct are elsewhere in the module and no rule
        // reaches them: a changed variant is judged against its own enum, not
        // against the whole module.
        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingEventId",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingRelay",
            ]
        );
        assert_eq!(row(&projection, &w.pkg.key).depth, 0);
        assert_eq!(row(&projection, &w.missing_event_id.key).depth, 3);
        assert!(row(&projection, &w.error.key).has_children);
        assert!(!row(&projection, &w.missing_relay.key).has_children);
    }

    // --- 2. leaf changed: ancestors to the root, plus sibling peers ------

    #[test]
    fn changed_parameter_yields_ancestors_and_every_sibling_parameter() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.relay_param.key)],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:group_id",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:owner",
            ]
        );
    }

    // --- 3. container changed -------------------------------------------

    #[test]
    fn changed_enum_yields_every_direct_variant() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.error.key)],
        );

        let projection = project(&snapshot).unwrap();

        // Rule (3) supplies the variants. Rule (4) additionally supplies the
        // enum's own peers in the module, because the enum is itself a changed
        // child; their membership stays closed.
        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingEventId",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingRelay",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:group_id",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:owner",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup",
            ]
        );
        assert!(!row(&projection, &w.group.key).has_children);
    }

    #[test]
    fn changed_module_yields_direct_children_but_not_their_membership() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.module.key)],
        );

        let projection = project(&snapshot).unwrap();

        // The function's parameters follow it by rule (5); the enum's variants
        // and the struct's members do not, because neither type is visible on
        // account of a change to itself or a descendant.
        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:group_id",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:owner",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup",
            ]
        );
        // The disclosure control must match what the projection actually holds,
        // not what the surface holds.
        assert!(!row(&projection, &w.error.key).has_children);
        assert!(!row(&projection, &w.group.key).has_children);
        assert!(row(&projection, &w.create.key).has_children);
    }

    // --- 4. a visible callable always shows its parameters ---------------

    #[test]
    fn visible_callable_carries_its_parameters_even_when_only_its_owner_changed() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.group.key)],
        );

        let projection = project(&snapshot).unwrap();

        // No parameter changed, yet both visible callables carry their complete
        // parameter list: `publish` because its owner is under review, and
        // `create_simple_group` because rule (4) put it in as a peer.
        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:group_id",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:owner",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish/\
                 param:destination_relays",
            ]
        );
        assert!(row(&projection, &w.destination_relays.key).item_id.is_none());
        assert!(row(&projection, &w.publish.key).item_id.is_none());
    }

    // --- 5. a type visible because a descendant changed ------------------

    #[test]
    fn type_visible_through_a_descendant_shows_its_direct_members() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Changed, &w.destination_relays.key)],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/field:relay",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish",
                "rust::pkg:nmp-nip29/mod:simple_group/struct:SimpleGroup/method:publish/\
                 param:destination_relays",
            ]
        );
    }

    // --- 6. removal shown in its former actual location ------------------

    #[test]
    fn removed_variant_appears_under_its_enum_marked_removed() {
        let w = Worked::new();
        let mut current = w.nodes();
        current.retain(|n| n.key != w.missing_relay.key);

        let snapshot = snapshot(
            current,
            Some(w.nodes()),
            vec![item("item-a", DiffOp::Removed, &w.missing_relay.key)],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/mod:simple_group",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingEventId",
                "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError/\
                 variant:MissingRelay",
            ]
        );
        assert_eq!(row(&projection, &w.missing_relay.key).presence, Presence::Removed);
        // Ancestors that survived are shown as they are now, not as they were signed.
        for key in [&w.pkg.key, &w.module.key, &w.error.key, &w.missing_event_id.key] {
            assert_eq!(row(&projection, key).presence, Presence::Current);
        }
        assert_eq!(
            row(&projection, &w.missing_relay.key).parent_key.as_ref(),
            Some(&w.error.key)
        );
    }

    // --- 7. a whole removed subtree --------------------------------------

    #[test]
    fn removed_subtree_is_projected_whole_and_correctly_nested() {
        let pkg = node(None, SymbolKind::Package, "nmp-nip29");
        let gone = node(Some(&pkg), SymbolKind::Struct, "Gone");
        let x = node(Some(&gone), SymbolKind::Field, "x");
        let y = node(Some(&gone), SymbolKind::Field, "y");

        let snapshot = snapshot(
            vec![pkg.clone()],
            Some(vec![pkg.clone(), gone.clone(), x.clone(), y.clone()]),
            vec![
                item("item-a", DiffOp::Removed, &gone.key),
                item("item-b", DiffOp::Removed, &x.key),
                item("item-c", DiffOp::Removed, &y.key),
            ],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:nmp-nip29",
                "rust::pkg:nmp-nip29/struct:Gone",
                "rust::pkg:nmp-nip29/struct:Gone/field:x",
                "rust::pkg:nmp-nip29/struct:Gone/field:y",
            ]
        );
        assert_eq!(row(&projection, &pkg.key).presence, Presence::Current);
        for key in [&gone.key, &x.key, &y.key] {
            assert_eq!(row(&projection, key).presence, Presence::Removed);
        }
        assert_eq!(row(&projection, &x.key).parent_key.as_ref(), Some(&gone.key));
        assert_eq!(row(&projection, &y.key).depth, 2);
    }

    // --- 8. parent and child are independent rows ------------------------

    #[test]
    fn parent_and_child_review_items_are_two_independent_rows() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![
                item("item-parent", DiffOp::Changed, &w.group.key),
                item("item-child", DiffOp::Changed, &w.publish.key),
            ],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            row(&projection, &w.group.key).item_id.as_deref(),
            Some("item-parent")
        );
        assert_eq!(
            row(&projection, &w.publish.key).item_id.as_deref(),
            Some("item-child")
        );
        assert!(row(&projection, &w.group.key).has_children);
    }

    // --- 9. context is non-reviewable ------------------------------------

    #[test]
    fn only_review_items_carry_an_item_id() {
        let w = Worked::new();
        let snapshot = snapshot(
            w.nodes(),
            Some(w.nodes()),
            vec![
                item("item-a", DiffOp::Changed, &w.missing_event_id.key),
                item("item-b", DiffOp::Changed, &w.relay_param.key),
            ],
        );

        let projection = project(&snapshot).unwrap();

        let projected: BTreeSet<String> =
            projection.nodes.iter().filter_map(|n| n.item_id.clone()).collect();
        assert_eq!(
            projected,
            BTreeSet::from(["item-a".to_string(), "item-b".to_string()])
        );
        for row in &projection.nodes {
            let is_item =
                row.key == w.missing_event_id.key || row.key == w.relay_param.key;
            assert_eq!(row.item_id.is_some(), is_item, "{}", row.key);
        }
    }

    // --- 10. the completeness invariant ----------------------------------

    #[test]
    fn every_session_item_gets_exactly_one_row() {
        let w = Worked::new();
        let mut current = w.nodes();
        current.retain(|n| n.key != w.missing_relay.key);

        let sessions: Vec<Vec<ReviewItem>> = vec![
            vec![item("i0", DiffOp::Changed, &w.pkg.key)],
            vec![
                item("i0", DiffOp::Changed, &w.owner.key),
                item("i1", DiffOp::Changed, &w.relay_field.key),
            ],
            vec![
                item("i0", DiffOp::Removed, &w.missing_relay.key),
                item("i1", DiffOp::Changed, &w.error.key),
                item("i2", DiffOp::Added, &w.destination_relays.key),
            ],
            vec![
                item("i0", DiffOp::Changed, &w.module.key),
                item("i1", DiffOp::Changed, &w.create.key),
                item("i2", DiffOp::Changed, &w.group.key),
                item("i3", DiffOp::Changed, &w.publish.key),
            ],
        ];

        for items in sessions {
            let expected: BTreeSet<String> = items.iter().map(|i| i.id.clone()).collect();
            let snapshot = snapshot(current.clone(), Some(w.nodes()), items);
            let projection = project(&snapshot).unwrap();

            let mut seen: Vec<String> =
                projection.nodes.iter().filter_map(|n| n.item_id.clone()).collect();
            assert_eq!(seen.len(), expected.len());
            seen.sort();
            assert_eq!(seen.into_iter().collect::<BTreeSet<_>>(), expected);
        }
    }

    // --- 11. determinism --------------------------------------------------

    #[test]
    fn projection_is_a_function_of_its_input_alone() {
        let w = Worked::new();
        let items = vec![
            item("item-a", DiffOp::Changed, &w.missing_event_id.key),
            item("item-b", DiffOp::Changed, &w.destination_relays.key),
        ];

        let forward = snapshot(w.nodes(), Some(w.nodes()), items.clone());
        assert_eq!(project(&forward).unwrap(), project(&forward).unwrap());

        let mut shuffled = w.nodes();
        shuffled.reverse();
        let mut approved = w.nodes();
        approved.rotate_left(5);
        let reordered = snapshot(shuffled, Some(approved), items);

        assert_eq!(project(&forward).unwrap(), project(&reordered).unwrap());
    }

    // --- 12. no invented hierarchy ---------------------------------------

    #[test]
    fn every_projected_key_comes_from_a_real_surface() {
        let w = Worked::new();
        let mut current = w.nodes();
        current.retain(|n| n.key != w.missing_relay.key);
        let snapshot = snapshot(
            current,
            Some(w.nodes()),
            vec![
                item("item-a", DiffOp::Removed, &w.missing_relay.key),
                item("item-b", DiffOp::Changed, &w.publish.key),
            ],
        );

        let projection = project(&snapshot).unwrap();
        let approved = snapshot.approved.as_ref().unwrap();

        assert!(!projection.nodes.is_empty());
        for row in &projection.nodes {
            assert!(
                snapshot.current.get(&row.key).is_some() || approved.get(&row.key).is_some(),
                "{} was invented",
                row.key
            );
            assert!(projection.contains_key(&row.key));
        }
    }

    // --- 13. a reattached parent is honoured over the key string ----------

    #[test]
    fn parent_key_wins_over_the_key_string() {
        let pkg = node(None, SymbolKind::Package, "p");
        // `scan` filtered `mod:a` out of the surface and reattached `fn:f` to
        // its nearest surviving ancestor. The key still records where the
        // symbol was declared, so it is no longer a prefix walk to its parent.
        let hidden_module = node(Some(&pkg), SymbolKind::Module, "a");
        let mut reattached = node(Some(&hidden_module), SymbolKind::Function, "f");
        reattached = under(reattached, Some(pkg.key.clone()));

        let nodes = vec![pkg.clone(), reattached.clone()];
        let snapshot = snapshot(
            nodes.clone(),
            Some(nodes),
            vec![item("item-a", DiffOp::Changed, &reattached.key)],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(reattached.key.as_str(), "rust::pkg:p/mod:a/fn:f");
        assert_ne!(reattached.key.parent().as_ref(), Some(&pkg.key));
        assert_eq!(keys(&projection), vec!["rust::pkg:p", "rust::pkg:p/mod:a/fn:f"]);
        assert_eq!(row(&projection, &reattached.key).parent_key.as_ref(), Some(&pkg.key));
        assert_eq!(row(&projection, &reattached.key).depth, 1);
        assert!(row(&projection, &pkg.key).has_children);
    }

    // --- 14. an orphan becomes a root, and nothing is fabricated ----------

    #[test]
    fn a_node_whose_parent_no_surface_reported_becomes_a_root() {
        let ghost = SymbolKey::new("rust::pkg:ghost");
        let pkg = node(None, SymbolKind::Package, "p");
        let stranded = under(
            node(Some(&pkg), SymbolKind::Function, "f"),
            Some(ghost.clone()),
        );

        let snapshot = snapshot(
            vec![stranded.clone()],
            Some(vec![stranded.clone()]),
            vec![item("item-a", DiffOp::Changed, &stranded.key)],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(keys(&projection), vec!["rust::pkg:p/fn:f"]);
        assert!(projection.nodes[0].parent_key.is_none());
        assert_eq!(projection.nodes[0].depth, 0);
        assert!(!projection.contains_key(&ghost));
        // The declared parent is preserved as canonical fact, not as hierarchy.
        assert_eq!(projection.nodes[0].node.parent_key.as_ref(), Some(&ghost));
    }

    // --- 15. a parent cycle fails closed rather than hanging --------------

    #[test]
    fn parent_cycle_fails_closed_without_hanging() {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let a = node(None, SymbolKind::Struct, "A");
            let b = node(None, SymbolKind::Struct, "B");
            let a_cycled = under(a.clone(), Some(b.key.clone()));
            let b_cycled = under(b.clone(), Some(a.key.clone()));
            let snapshot = snapshot(
                vec![a_cycled, b_cycled],
                None,
                vec![item("item-a", DiffOp::Changed, &a.key)],
            );
            let _ = tx.send(project(&snapshot).map(|p| keys(&p)));
        });

        let outcome = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("projection must refuse a parent cycle rather than loop");
        let error = outcome.expect_err("a parent cycle is not projectable");
        assert_eq!(error.code, ErrorCode::Malformed);
        assert!(error.message.contains("parent cycle"), "{}", error.message);
    }

    #[test]
    fn self_parent_fails_closed() {
        let a = node(None, SymbolKind::Struct, "A");
        let looped = under(a.clone(), Some(a.key.clone()));
        let snapshot =
            snapshot(vec![looped], None, vec![item("item-a", DiffOp::Changed, &a.key)]);

        let error = project(&snapshot).expect_err("a self-parent is not projectable");
        assert_eq!(error.code, ErrorCode::Malformed);
    }

    // --- 16. a review item must never be dropped --------------------------

    #[test]
    fn item_whose_symbol_no_surface_reported_is_an_error() {
        let pkg = node(None, SymbolKind::Package, "p");
        let snapshot = snapshot(
            vec![pkg],
            None,
            vec![item("item-a", DiffOp::Changed, &SymbolKey::new("rust::pkg:absent"))],
        );

        let error = project(&snapshot).expect_err("a dropped item is a symbol signed unreviewed");
        assert_eq!(error.code, ErrorCode::Malformed);
        assert!(error.message.contains("rust::pkg:absent"), "{}", error.message);
    }

    #[test]
    fn two_items_for_one_symbol_is_an_error() {
        let pkg = node(None, SymbolKind::Package, "p");
        let snapshot = snapshot(
            vec![pkg.clone()],
            None,
            vec![
                item("item-a", DiffOp::Changed, &pkg.key),
                item("item-b", DiffOp::Added, &pkg.key),
            ],
        );

        let error = project(&snapshot).expect_err("one row cannot carry two decisions");
        assert_eq!(error.code, ErrorCode::Malformed);
    }

    // --- 17. sibling ordering ---------------------------------------------

    #[test]
    fn declared_position_outranks_the_name_and_unpositioned_members_follow() {
        let pkg = node(None, SymbolKind::Package, "p");
        let f = node(Some(&pkg), SymbolKind::Function, "f");
        // Names sort the other way round from the declaration order.
        let zebra = at(node(Some(&f), SymbolKind::Parameter, "zebra"), 0);
        let alpha = at(node(Some(&f), SymbolKind::Parameter, "alpha"), 1);

        let ty = node(Some(&pkg), SymbolKind::Struct, "T");
        let b_field = node(Some(&ty), SymbolKind::Field, "b");
        let a_field = node(Some(&ty), SymbolKind::Field, "a");
        // A generic parameter is positioned; the fields are not, so it leads.
        let generic = at(node(Some(&ty), SymbolKind::TypeParameter, "T"), 0);

        let nodes = vec![
            pkg.clone(),
            f.clone(),
            zebra.clone(),
            alpha.clone(),
            ty.clone(),
            b_field.clone(),
            a_field.clone(),
            generic.clone(),
        ];
        let snapshot = snapshot(
            nodes.clone(),
            Some(nodes),
            vec![
                item("item-a", DiffOp::Changed, &f.key),
                item("item-b", DiffOp::Changed, &ty.key),
            ],
        );

        let projection = project(&snapshot).unwrap();

        assert_eq!(
            keys(&projection),
            vec![
                "rust::pkg:p",
                "rust::pkg:p/fn:f",
                "rust::pkg:p/fn:f/param:zebra",
                "rust::pkg:p/fn:f/param:alpha",
                "rust::pkg:p/struct:T",
                "rust::pkg:p/struct:T/tparam:T",
                "rust::pkg:p/struct:T/field:a",
                "rust::pkg:p/struct:T/field:b",
            ]
        );
    }

    // --- presence resolution ----------------------------------------------

    #[test]
    fn a_symbol_in_both_surfaces_is_displayed_from_the_current_one() {
        let pkg = node(None, SymbolKind::Package, "p");
        let mut signed = pkg.clone();
        signed.summary = Some("The old summary.".into());

        let snapshot = snapshot(
            vec![pkg.clone()],
            Some(vec![signed]),
            vec![item("item-a", DiffOp::Changed, &pkg.key)],
        );

        let projection = project(&snapshot).unwrap();
        let row = row(&projection, &pkg.key);
        assert_eq!(row.presence, Presence::Current);
        assert_eq!(row.node.summary.as_deref(), Some("The p symbol."));
    }
}
