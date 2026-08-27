//! Review sessions: one explicit decision per diff item, with no inheritance.
//!
//! A session is derived mechanically from the signed surface and the current
//! surface. It is user-local and carries no authority over verification.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::approval::ApprovalKind;
use crate::diff::{DiffItem, DiffOp, SurfaceDiff};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::feedback::Feedback;
use crate::store::UserPaths;
use crate::surface::Surface;
use crate::symbol::{CanonicalNode, SymbolKey};

/// Schema version of the persisted review session.
pub const SESSION_SCHEMA_VERSION: u32 = 1;

/// The reviewer's decision on one exact review-item digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// No decision has been recorded.
    #[default]
    Pending,
    /// The reviewer approved this exact item digest.
    Approved,
    /// The reviewer attached feedback and signing is blocked.
    FeedbackRequested,
}

/// Whether a review item carries everything approval requires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Completeness {
    /// The item can be approved.
    Complete,
    /// A context-bearing symbol is new or changed and has no source-owned summary.
    MissingSummary {
        /// The symbol that owes a summary.
        symbol_key: SymbolKey,
    },
}

impl Completeness {
    /// Whether the item may be approved.
    pub fn is_approvable(&self) -> bool {
        matches!(self, Completeness::Complete)
    }
}

/// One unchanged actual ancestor supplied as review context.
///
/// Context never becomes a review item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AncestorContext {
    /// The ancestor's canonical key.
    pub key: SymbolKey,
    /// The ancestor's declared name.
    pub name: String,
    /// The ancestor's declaration role.
    pub kind: crate::symbol::SymbolKind,
    /// The ancestor's one-line summary, when source supplies one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

impl AncestorContext {
    /// Project an ancestor node into review context.
    pub fn from_node(node: &CanonicalNode) -> Self {
        Self {
            key: node.key.clone(),
            name: node.name.clone(),
            kind: node.kind,
            summary: node.summary.clone(),
        }
    }
}

/// One item of review work with its decision state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewItem {
    /// Stable item id derived from the digest.
    pub id: String,
    /// What happened to the symbol.
    pub operation: DiffOp,
    /// The canonical key under review.
    pub symbol_key: SymbolKey,
    /// The signed node, absent for additions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<CanonicalNode>,
    /// The current node, absent for removals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<CanonicalNode>,
    /// Canonical fields that differ, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_fields: Vec<String>,
    /// Non-reviewable symbols beneath this one that moved.
    ///
    /// A parameter or variant is not separately approvable, so its change is
    /// reported here on the symbol that is. Approving this item approves them:
    /// they are folded into its digest, so a prior approval does not survive a
    /// member moving.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<crate::diff::MemberChange>,
    /// Actual unchanged ancestors, nearest parent first.
    pub ancestors: Vec<AncestorContext>,
    /// The digest an approval binds to.
    pub digest: String,
    /// Whether the item can be approved as it stands.
    pub completeness: Completeness,
    /// The reviewer's decision.
    pub decision: Decision,
    /// Reviewer feedback, when the decision is `FeedbackRequested`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<Feedback>,
    /// Feedback carried forward from a superseded item, for context only.
    ///
    /// Carried context never counts as a decision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carried_feedback: Vec<Feedback>,
    /// Repository-relative path of this symbol's Markdown note.
    pub note_path: String,
    /// Inspection-only source location of the current declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<crate::symbol::SourceLocation>,
}

/// Why a session is or is not ready to sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SigningReadiness {
    /// Whether every current item is approved with no unresolved feedback.
    pub ready: bool,
    /// Items still awaiting a decision.
    pub pending: Vec<String>,
    /// Items with unresolved feedback.
    pub feedback_requested: Vec<String>,
    /// Items that cannot be approved because a required summary is missing.
    pub incomplete: Vec<String>,
}

/// A complete, mechanically derived unit of review work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewSession {
    /// Session schema version.
    pub schema_version: u32,
    /// The repository this session belongs to.
    pub repository_id: String,
    /// Whether signing this session would produce a baseline or a change.
    pub approval_kind: ApprovalKind,
    /// The signed surface digest this session diffs from, absent for a baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_surface_digest: Option<String>,
    /// The current surface digest this session was derived from.
    pub current_surface_digest: String,
    /// The policy digest in force when the session was derived.
    pub policy_digest: String,
    /// Monotonic revision, starting at 1 and incremented on every mutation.
    ///
    /// A client passes the revision it last saw so a concurrent change is
    /// refused rather than silently overwritten. It orders writes within one
    /// session; it carries no authority over approval, which binds to an exact
    /// item digest.
    #[serde(default = "default_revision")]
    pub revision: u64,
    /// Exactly one item per diff item, in canonical order.
    pub items: Vec<ReviewItem>,
}

/// Revision assigned to a freshly derived or legacy session document.
fn default_revision() -> u64 {
    1
}

impl ReviewSession {
    /// Derive a session from the signed and current surfaces.
    ///
    /// Prior decisions are carried over only where the review-item digest is
    /// byte-identical. Feedback on a superseded item is carried as context, never
    /// as a decision.
    // Every argument is a distinct authority: two surfaces, the diff between
    // them, the prior session, and the two digests that pin the result. Bundling
    // them into a struct would hide which of them may influence a decision.
    #[allow(clippy::too_many_arguments)]
    pub fn derive(
        repository_id: &str,
        policy_digest: &str,
        signed: Option<&Surface>,
        current: &Surface,
        diff: &SurfaceDiff,
        previous: Option<&ReviewSession>,
        paths: &crate::store::RepoPaths,
        baseline_grandfathering: bool,
    ) -> Result<ReviewSession> {
        // Index the previous session two ways: by exact item digest, which is the
        // only thing a decision may follow, and by symbol key, which is the most
        // a superseded concern may follow.
        let mut by_digest: BTreeMap<&str, &ReviewItem> = BTreeMap::new();
        let mut by_symbol: BTreeMap<&SymbolKey, Vec<Feedback>> = BTreeMap::new();
        if let Some(previous) = previous {
            for item in &previous.items {
                by_digest.entry(item.digest.as_str()).or_insert(item);
                let history = by_symbol.entry(&item.symbol_key).or_default();
                for feedback in item.feedback.iter().chain(item.carried_feedback.iter()) {
                    if !history.contains(feedback) {
                        history.push(feedback.clone());
                    }
                }
            }
        }

        let mut items = Vec::with_capacity(diff.items.len());
        for diff_item in &diff.items {
            let mut item =
                item_from_diff(diff_item, current, signed, paths, baseline_grandfathering)?;
            match by_digest.get(item.digest.as_str()) {
                // Same digest: the reviewer looked at exactly these bytes.
                Some(prior) => {
                    item.decision = prior.decision;
                    item.feedback = prior.feedback.clone();
                    item.carried_feedback = prior.carried_feedback.clone();
                }
                // Different digest: this is new work. Anything the reviewer said
                // about this symbol before is context for that work, never a
                // decision about it.
                None => {
                    if let Some(history) = by_symbol.get(&item.symbol_key) {
                        item.carried_feedback = history.clone();
                    }
                }
            }
            // An approval cannot outlive the item's approvability: a symbol that
            // lost its summary between scans is no longer an approvable item.
            if item.decision == Decision::Approved && !item.completeness.is_approvable() {
                item.decision = Decision::Pending;
            }
            items.push(item);
        }

        // Two items sharing an id makes every by-id resolution ambiguous, and the
        // reviewer approves by id. Item ids are a truncation of a digest the
        // attacker's declaration names feed, so this is a reachable state, not a
        // theoretical one.
        let mut ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        ids.sort_unstable();
        if let Some(pair) = ids.windows(2).find(|pair| pair[0] == pair[1]) {
            let colliding: Vec<&ReviewItem> =
                items.iter().filter(|item| item.id == pair[0]).collect();
            return Err(Error::new(
                ErrorCode::Malformed,
                format!(
                    "review items for {} share the id {}; two distinct changes cannot be \
                     approved by one identifier",
                    colliding
                        .iter()
                        .map(|item| item.symbol_key.to_string())
                        .collect::<Vec<_>>()
                        .join(" and "),
                    pair[0]
                ),
            )
            .with_detail(ErrorDetail::Item(pair[0].to_string()))
            .with_details(
                colliding.iter().map(|item| ErrorDetail::Symbol(item.symbol_key.to_string())),
            ));
        }

        let previous_surface_digest = match signed {
            Some(surface) => Some(surface.digest()?),
            None => None,
        };

        Ok(ReviewSession {
            schema_version: SESSION_SCHEMA_VERSION,
            repository_id: repository_id.to_string(),
            approval_kind: if signed.is_none() {
                ApprovalKind::Baseline
            } else {
                ApprovalKind::Change
            },
            previous_surface_digest,
            current_surface_digest: current.digest()?,
            policy_digest: policy_digest.to_string(),
            // A re-derived session starts a fresh revision line: its item set
            // came from a new scan, so a client holding an older revision is
            // holding a different session.
            revision: previous.map_or(1, |prior| prior.revision.saturating_add(1)),
            items,
        })
    }

    /// Refuse a mutation whose caller is holding an older revision.
    ///
    /// `None` opts out, for callers that own the session exclusively.
    pub fn ensure_revision(&self, expected: Option<u64>) -> Result<()> {
        match expected {
            Some(expected) if expected != self.revision => Err(Error::new(
                ErrorCode::SessionStale,
                format!(
                    "review session is at revision {} but the caller expected {expected}; re-read it and retry",
                    self.revision
                ),
            )),
            _ => Ok(()),
        }
    }

    /// Look up one item by id.
    ///
    /// `None` when the id resolves to no item *or to more than one*: a lookup
    /// that cannot name exactly one item must not name the first one it finds.
    pub fn item(&self, item_id: &str) -> Option<&ReviewItem> {
        let mut matches = self.items.iter().filter(|item| item.id == item_id);
        let found = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        (found.id == DiffItem::id_for_digest(&found.digest)).then_some(found)
    }

    /// Approve one item by id.
    ///
    /// Touches exactly one item: approval is never inherited by a parent, a
    /// child, or a sibling.
    pub fn approve(&mut self, item_id: &str) -> Result<()> {
        let item = Self::item_mut(&mut self.items, item_id)?;
        if let Completeness::MissingSummary { symbol_key } = &item.completeness {
            return Err(Error::new(
                ErrorCode::SummaryMissing,
                format!(
                    "{symbol_key} has no source-owned summary; add one in source before approving"
                ),
            )
            .with_details([
                ErrorDetail::Symbol(symbol_key.to_string()),
                ErrorDetail::Item(item_id.to_string()),
            ]));
        }
        item.feedback = None;
        item.decision = Decision::Approved;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Attach feedback to one item by id.
    pub fn request_feedback(&mut self, item_id: &str, message: &str) -> Result<()> {
        // Paragraph structure is the reviewer's; only line endings, tabs, and
        // trailing whitespace are normalized away.
        let normalized = crate::canonical::normalize_text(message).trim().to_string();
        if normalized.is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "feedback message is empty; say what needs to change",
            )
            .with_detail(ErrorDetail::Item(item_id.to_string())));
        }
        let item = Self::item_mut(&mut self.items, item_id)?;
        item.feedback =
            Some(Feedback { message: normalized, item_digest: item.digest.clone() });
        item.decision = Decision::FeedbackRequested;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Clear feedback from one item, returning it to pending.
    ///
    /// Never to `Approved`: withdrawing a concern is not a decision to accept.
    pub fn clear_feedback(&mut self, item_id: &str) -> Result<()> {
        let item = Self::item_mut(&mut self.items, item_id)?;
        item.feedback = None;
        item.decision = Decision::Pending;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Return one approved item to pending.
    ///
    /// The only mutation that strictly *reduces* approval, so unlike the others
    /// it needs no guard against manufacturing one. Refusing on an item that is
    /// not currently approved matters: silently succeeding would let a client
    /// believe it undid a decision that was never there.
    pub fn unapprove(&mut self, item_id: &str) -> Result<()> {
        let item = Self::item_mut(&mut self.items, item_id)?;
        if item.decision != Decision::Approved {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!(
                    "item {item_id} is {} and cannot be unapproved",
                    match item.decision {
                        Decision::Pending => "pending",
                        Decision::FeedbackRequested => "awaiting changes",
                        Decision::Approved => unreachable!(),
                    }
                ),
            )
            .with_detail(ErrorDetail::Item(item_id.to_string())));
        }
        item.decision = Decision::Pending;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    /// Whether the session may be signed, and what blocks it.
    pub fn readiness(&self) -> SigningReadiness {
        let mut pending = Vec::new();
        let mut feedback_requested = Vec::new();
        let mut incomplete = Vec::new();
        for item in &self.items {
            match item.decision {
                Decision::Pending => pending.push(item.id.clone()),
                Decision::FeedbackRequested => feedback_requested.push(item.id.clone()),
                Decision::Approved => {}
            }
            if !item.completeness.is_approvable() {
                incomplete.push(item.id.clone());
            }
        }
        pending.sort();
        feedback_requested.sort();
        incomplete.sort();
        SigningReadiness {
            ready: pending.is_empty() && feedback_requested.is_empty() && incomplete.is_empty(),
            pending,
            feedback_requested,
            incomplete,
        }
    }

    /// Every item currently carrying unresolved feedback.
    pub fn unresolved_feedback(&self) -> Vec<&ReviewItem> {
        self.items
            .iter()
            .filter(|item| item.decision == Decision::FeedbackRequested)
            .collect()
    }

    /// Persist the session to user-local state.
    pub fn save(&self, user: &UserPaths) -> Result<()> {
        let bytes = crate::canonical::to_canonical_bytes(self)?;
        crate::store::write_atomic(&user.session(&self.repository_id), &bytes)
    }

    /// Load an existing session from user-local state.
    ///
    /// Returns `None` when the session is absent, unparseable, or written under a
    /// schema version this build does not understand. The session is a
    /// convenience cache over state that `derive` can rebuild from the signed and
    /// current surfaces; discarding a damaged one costs the reviewer a re-review
    /// and can never cost correctness, because nothing here is approval evidence.
    /// Reporting it as an error would instead strand the reviewer with no way
    /// forward. Only I/O failures other than absence propagate.
    pub fn load(user: &UserPaths, repository_id: &str) -> Result<Option<ReviewSession>> {
        let path = user.session(repository_id);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(Error::io(&path, err)),
        };
        let session: ReviewSession = match serde_json::from_slice(&bytes) {
            Ok(session) => session,
            Err(_) => return Ok(None),
        };
        if session.schema_version != SESSION_SCHEMA_VERSION {
            return Ok(None);
        }
        Ok(Some(session))
    }

    /// Diff items this session covers, for comparison against a fresh rescan.
    pub fn item_digests(&self) -> Vec<String> {
        let mut digests: Vec<String> = self.items.iter().map(|i| i.digest.clone()).collect();
        digests.sort();
        digests
    }

    /// Resolve one item for mutation, or report it as unknown or ambiguous.
    ///
    /// The id is a truncation of the item digest, and the reviewer approves by
    /// id, so this is the point where a crafted collision would decide which of
    /// two items an approval lands on. Two guards, both cheap: the id must match
    /// exactly one item, and that item's id must be the one its own full digest
    /// produces. Neither trusts the search to have found the right item.
    fn item_mut<'a>(items: &'a mut [ReviewItem], item_id: &str) -> Result<&'a mut ReviewItem> {
        let matched = items.iter().filter(|item| item.id == item_id).count();
        if matched > 1 {
            return Err(Error::new(
                ErrorCode::Malformed,
                format!(
                    "review item id {item_id} names {matched} items in this session; \
                     an id must identify exactly one item"
                ),
            )
            .with_detail(ErrorDetail::Item(item_id.to_string())));
        }
        let item = items.iter_mut().find(|item| item.id == item_id).ok_or_else(|| {
            Error::new(ErrorCode::ItemNotFound, format!("no review item {item_id} in this session"))
                .with_detail(ErrorDetail::Item(item_id.to_string()))
        })?;
        if item.id != DiffItem::id_for_digest(&item.digest) {
            return Err(Error::new(
                ErrorCode::Malformed,
                format!(
                    "review item {item_id} does not carry the digest its id is derived from; \
                     the session has been rewritten"
                ),
            )
            .with_details([
                ErrorDetail::Item(item_id.to_string()),
                ErrorDetail::Note(format!("digest {}", item.digest)),
            ]));
        }
        Ok(item)
    }
}

/// Build a review item from a diff item, without any decision state.
///
/// `location` is left unset here; `scan` fills it from its inspection-only
/// sidecar, which never reaches a digest.
pub fn item_from_diff(
    diff_item: &DiffItem,
    current: &Surface,
    signed: Option<&Surface>,
    paths: &crate::store::RepoPaths,
    baseline_grandfathering: bool,
) -> Result<ReviewItem> {
    // A removal's ancestors only exist in the signed surface; everything else is
    // described by the surface it now lives in. Only real nodes qualify — the key
    // is a path, not a claim that every prefix of it was declared.
    let ancestors = match diff_item.operation {
        DiffOp::Removed => signed.map(|surface| surface.ancestors_of(&diff_item.symbol_key)),
        DiffOp::Added | DiffOp::Changed => Some(current.ancestors_of(&diff_item.symbol_key)),
    }
    .unwrap_or_default()
    .into_iter()
    .map(AncestorContext::from_node)
    .collect();

    let completeness = match &diff_item.after {
        // A symbol on its way out owes nothing: there is no source left to fix.
        None => Completeness::Complete,
        Some(_) if baseline_grandfathering => Completeness::Complete,
        Some(after) if after.requires_summary() && !after.has_required_summary() => {
            Completeness::MissingSummary { symbol_key: diff_item.symbol_key.clone() }
        }
        Some(_) => Completeness::Complete,
    };

    Ok(ReviewItem {
        id: diff_item.id.clone(),
        operation: diff_item.operation,
        symbol_key: diff_item.symbol_key.clone(),
        before: diff_item.before.clone(),
        after: diff_item.after.clone(),
        changed_fields: diff_item.changed_fields.clone(),
        members: diff_item.members.clone(),
        ancestors,
        digest: diff_item.digest.clone(),
        completeness,
        decision: Decision::Pending,
        feedback: None,
        carried_feedback: Vec::new(),
        note_path: crate::notes::locate(paths, &diff_item.symbol_key)?.path,
        location: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::NORMALIZATION_VERSION;
    use crate::symbol::{Origin, Shape, SymbolKind, Visibility};

    fn repo() -> (tempfile::TempDir, crate::store::RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let paths = crate::store::RepoPaths::new(&root);
        (dir, paths)
    }

    fn node(key: &str, kind: SymbolKind, summary: Option<&str>) -> CanonicalNode {
        let key = SymbolKey::new(key);
        let name = key.as_str().rsplit(':').next().unwrap().to_string();
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent(),
            key,
            name,
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: summary.map(|s| s.to_string()),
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

    /// An `Added` diff item for one node, with its digest and id computed.
    fn added(after: &CanonicalNode) -> DiffItem {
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
        .finalize()
        .unwrap()
    }

    /// A `Changed` diff item between two versions of one node.
    fn changed(before: &CanonicalNode, after: &CanonicalNode) -> DiffItem {
        DiffItem {
            id: String::new(),
            operation: DiffOp::Changed,
            symbol_key: after.key.clone(),
            before: Some(before.clone()),
            after: Some(after.clone()),
            changed_fields: vec!["summary".into()],
            members: Vec::new(),
            digest: String::new(),
        }
        .finalize()
        .unwrap()
    }

    /// A `Removed` diff item for one node.
    fn removed(before: &CanonicalNode) -> DiffItem {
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
        .finalize()
        .unwrap()
    }

    /// A package / struct / field chain: the parent-and-child shape most tests need.
    fn family() -> (CanonicalNode, CanonicalNode, CanonicalNode) {
        (
            node("rust::pkg:a", SymbolKind::Package, Some("The package.")),
            node("rust::pkg:a/struct:B", SymbolKind::Struct, Some("A struct.")),
            node("rust::pkg:a/struct:B/field:c", SymbolKind::Field, None),
        )
    }

    fn derive_baseline(
        paths: &crate::store::RepoPaths,
        current: &Surface,
        diff: &SurfaceDiff,
    ) -> ReviewSession {
        ReviewSession::derive("sg-test", "policy-digest", None, current, diff, None, paths, false)
            .unwrap()
    }

    #[test]
    fn one_item_per_diff_item_in_diff_order() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let diff = SurfaceDiff {
            items: vec![added(&pkg), added(&strukt), added(&field)],
        };
        let session = derive_baseline(&paths, &current, &diff);
        assert_eq!(session.items.len(), 3);
        assert_eq!(
            session.items.iter().map(|i| i.symbol_key.as_str()).collect::<Vec<_>>(),
            vec!["rust::pkg:a", "rust::pkg:a/struct:B", "rust::pkg:a/struct:B/field:c"]
        );
        assert_eq!(session.approval_kind, ApprovalKind::Baseline);
        assert!(session.previous_surface_digest.is_none());
        assert_eq!(session.current_surface_digest, current.digest().unwrap());
        assert!(session.items.iter().all(|i| i.decision == Decision::Pending));
        assert!(session.items.iter().all(|i| i.location.is_none()));
    }

    #[test]
    fn ancestors_are_real_nodes_nearest_first_and_never_items() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&field)] };
        let session = derive_baseline(&paths, &current, &diff);
        assert_eq!(session.items.len(), 1, "context never becomes an item");
        let keys: Vec<&str> =
            session.items[0].ancestors.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a/struct:B", "rust::pkg:a"]);
        assert_eq!(session.items[0].ancestors[0].summary.as_deref(), Some("A struct."));
    }

    #[test]
    fn undeclared_key_prefixes_are_not_ancestors() {
        let (_dir, paths) = repo();
        // `rust::pkg:a` is never declared, so it is not an ancestor of anything.
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&field)] };
        let session = derive_baseline(&paths, &current, &diff);
        let keys: Vec<&str> =
            session.items[0].ancestors.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a/struct:B"]);
    }

    #[test]
    fn removed_items_take_their_ancestors_from_the_signed_surface() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let signed = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let current = surface(vec![pkg.clone()]);
        let diff = SurfaceDiff { items: vec![removed(&field)] };
        let session = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            Some(&signed),
            &current,
            &diff,
            None,
            &paths,
            false,
        )
        .unwrap();
        let keys: Vec<&str> =
            session.items[0].ancestors.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a/struct:B", "rust::pkg:a"]);
        assert_eq!(session.approval_kind, ApprovalKind::Change);
        assert_eq!(session.previous_surface_digest, Some(signed.digest().unwrap()));
    }

    #[test]
    fn a_removed_item_is_always_complete() {
        let (_dir, paths) = repo();
        // A struct that never had a summary, now deleted: nothing left to fix.
        let orphan = node("rust::struct:Gone", SymbolKind::Struct, None);
        let signed = surface(vec![orphan.clone()]);
        let current = surface(vec![]);
        let diff = SurfaceDiff { items: vec![removed(&orphan)] };
        let mut session = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            Some(&signed),
            &current,
            &diff,
            None,
            &paths,
            false,
        )
        .unwrap();
        assert_eq!(session.items[0].completeness, Completeness::Complete);
        let id = session.items[0].id.clone();
        session.approve(&id).unwrap();
        assert!(session.readiness().ready);
    }

    #[test]
    fn note_paths_are_repository_relative() {
        let (_dir, paths) = repo();
        let (_, strukt, _) = family();
        let current = surface(vec![strukt.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt)] };
        let session = derive_baseline(&paths, &current, &diff);
        assert_eq!(
            session.items[0].note_path,
            format!(".symbol-gate/notes/{}.md", strukt.key.note_stem())
        );
        // `item_from_diff` locates; it never creates.
        assert!(!paths.notes_dir().exists());
    }

    #[test]
    fn a_context_bearing_symbol_without_a_summary_is_not_approvable() {
        let (_dir, paths) = repo();
        let bare = node("rust::struct:Bare", SymbolKind::Struct, None);
        let current = surface(vec![bare.clone()]);
        let diff = SurfaceDiff { items: vec![added(&bare)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        assert_eq!(
            session.items[0].completeness,
            Completeness::MissingSummary { symbol_key: bare.key.clone() }
        );
        let id = session.items[0].id.clone();
        let err = session.approve(&id).unwrap_err();
        assert_eq!(err.code, ErrorCode::SummaryMissing);
        assert!(err.message.contains("rust::struct:Bare"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Symbol("rust::struct:Bare".into())));
        assert_eq!(session.items[0].decision, Decision::Pending);

        let readiness = session.readiness();
        assert!(!readiness.ready);
        assert_eq!(readiness.incomplete, vec![id]);
    }

    #[test]
    fn a_non_context_bearing_symbol_owes_no_summary() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&field)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        assert_eq!(session.items[0].completeness, Completeness::Complete);
        let id = session.items[0].id.clone();
        session.approve(&id).unwrap();
        assert_eq!(session.items[0].decision, Decision::Approved);
    }

    #[test]
    fn baseline_grandfathering_makes_a_missing_summary_approvable() {
        let (_dir, paths) = repo();
        let bare = node("rust::struct:Bare", SymbolKind::Struct, None);
        let current = surface(vec![bare.clone()]);
        let diff = SurfaceDiff { items: vec![added(&bare)] };
        let mut session = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            None,
            &current,
            &diff,
            None,
            &paths,
            true,
        )
        .unwrap();
        assert_eq!(session.items[0].completeness, Completeness::Complete);
        let id = session.items[0].id.clone();
        session.approve(&id).unwrap();
        assert!(session.readiness().ready);
    }

    /// The attacker picks declaration names, so they pick the digest preimage.
    /// Two items sharing an id would let the linear lookup decide which one an
    /// approval lands on, so `derive` refuses to build such a session at all.
    #[test]
    fn colliding_item_ids_are_refused_at_derive() {
        let (_dir, paths) = repo();
        let benign = node("rust::fn:parseConfig", SymbolKind::Function, Some("Parses."));
        let hostile = node("rust::fn:parseConfiig", SymbolKind::Function, Some("Parses."));
        let current = surface(vec![benign.clone(), hostile.clone()]);

        // Forge the collision directly rather than search for a real one: two
        // distinct digests whose truncations agree is exactly what a birthday
        // attack on the id length buys.
        let first = added(&benign);
        let mut second = added(&hostile);
        assert_ne!(first.digest, second.digest);
        second.id = first.id.clone();

        let err = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            None,
            &current,
            &SurfaceDiff { items: vec![first, second] },
            None,
            &paths,
            false,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(err.message.contains("share the id"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Symbol("rust::fn:parseConfig".into())));
        assert!(err.details.contains(&ErrorDetail::Symbol("rust::fn:parseConfiig".into())));
    }

    /// Second, independent mitigation: even given a session that already holds a
    /// collision, no mutation resolves it by first match.
    #[test]
    fn a_mutation_refuses_an_ambiguous_item_id() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session =
            derive_baseline(&paths, &current, &SurfaceDiff { items: vec![added(&field)] });
        let mut twin = session.items[0].clone();
        twin.symbol_key = strukt.key.clone();
        session.items.push(twin);

        let id = session.items[0].id.clone();
        for err in [
            session.approve(&id).unwrap_err(),
            session.request_feedback(&id, "explain").unwrap_err(),
            session.clear_feedback(&id).unwrap_err(),
            session.unapprove(&id).unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::Malformed);
            assert!(err.message.contains("names 2 items"), "{}", err.message);
        }
        assert!(session.item(&id).is_none(), "an ambiguous id names nothing");
        assert!(session.items.iter().all(|i| i.decision == Decision::Pending));
    }

    /// The id must be the one the item's own full digest produces, so swapping
    /// an id onto another item's content resolves to nothing.
    #[test]
    fn a_mutation_refuses_an_id_that_does_not_match_its_own_digest() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session = derive_baseline(
            &paths,
            &current,
            &SurfaceDiff { items: vec![added(&strukt), added(&field)] },
        );
        // Point the first item's id at content it does not describe.
        let stolen = session.items[1].id.clone();
        session.items[0].id = stolen.clone();
        session.items[1].id = "item-elsewhere".into();

        let err = session.approve(&stolen).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(err.message.contains("does not carry the digest"), "{}", err.message);
        assert!(session.item(&stolen).is_none());
        assert!(session.items.iter().all(|i| i.decision == Decision::Pending));
    }

    #[test]
    fn an_honest_session_still_resolves_every_item_by_id() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let mut session = derive_baseline(
            &paths,
            &current,
            &SurfaceDiff { items: vec![added(&pkg), added(&strukt), added(&field)] },
        );
        for id in session.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>() {
            assert_eq!(session.item(&id).unwrap().id, id);
            session.approve(&id).unwrap();
        }
        assert!(session.readiness().ready);
    }

    /// Undo is the only mutation that strictly reduces approval, so the risk is
    /// not that it manufactures one but that it removes more than the one asked
    /// for. Same non-inheritance invariant as `approve`, checked in both
    /// directions and across a sibling.
    #[test]
    fn unapprove_returns_exactly_one_item_to_pending() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let sibling = node("rust::pkg:a/struct:Bb", SymbolKind::Struct, Some("A sibling."));
        let current = surface(vec![pkg.clone(), strukt.clone(), sibling.clone(), field.clone()]);
        let mut session = derive_baseline(
            &paths,
            &current,
            &SurfaceDiff {
                items: vec![added(&pkg), added(&strukt), added(&sibling), added(&field)],
            },
        );

        let ids: Vec<String> = session.items.iter().map(|i| i.id.clone()).collect();
        for id in &ids {
            session.approve(id).unwrap();
        }
        assert!(session.readiness().ready);

        // Undo the struct: its package ancestor, its `Bb` sibling, and its own
        // `field:c` descendant must all keep their decisions.
        let target = session.item(&ids[1]).unwrap().symbol_key.clone();
        assert_eq!(target, strukt.key);
        session.unapprove(&ids[1]).unwrap();

        assert_eq!(session.item(&ids[1]).unwrap().decision, Decision::Pending);
        for other in [&ids[0], &ids[2], &ids[3]] {
            assert_eq!(session.item(other).unwrap().decision, Decision::Approved, "{other}");
        }

        let readiness = session.readiness();
        assert!(!readiness.ready);
        assert_eq!(readiness.pending, vec![ids[1].clone()]);
        assert!(readiness.feedback_requested.is_empty());
        assert!(readiness.incomplete.is_empty());
    }

    #[test]
    fn unapprove_bumps_the_revision() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session =
            derive_baseline(&paths, &current, &SurfaceDiff { items: vec![added(&field)] });
        let id = session.items[0].id.clone();
        session.approve(&id).unwrap();

        let before = session.revision;
        session.unapprove(&id).unwrap();
        assert_eq!(session.revision, before + 1);
    }

    /// Silently succeeding here would let a client believe it undid a decision
    /// that was never recorded.
    #[test]
    fn unapprove_on_a_pending_item_is_refused() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session =
            derive_baseline(&paths, &current, &SurfaceDiff { items: vec![added(&field)] });
        let id = session.items[0].id.clone();

        let before = session.revision;
        let err = session.unapprove(&id).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("pending"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::Item(id.clone())));
        assert_eq!(session.items[0].decision, Decision::Pending);
        assert_eq!(session.revision, before, "a refused mutation is not a mutation");
    }

    #[test]
    fn unapprove_on_a_feedback_carrying_item_is_refused_and_keeps_the_feedback() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session =
            derive_baseline(&paths, &current, &SurfaceDiff { items: vec![added(&field)] });
        let id = session.items[0].id.clone();
        session.request_feedback(&id, "name this field for what it holds").unwrap();

        let before = session.revision;
        let err = session.unapprove(&id).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("awaiting changes"), "{}", err.message);
        assert_eq!(session.items[0].decision, Decision::FeedbackRequested);
        assert_eq!(
            session.items[0].feedback.as_ref().map(|f| f.message.as_str()),
            Some("name this field for what it holds"),
            "undo is not a way to drop a concern"
        );
        assert_eq!(session.revision, before);
    }

    #[test]
    fn unapprove_leaves_feedback_state_alone_and_reports_an_unknown_id() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let mut session =
            derive_baseline(&paths, &current, &SurfaceDiff { items: vec![added(&field)] });
        let id = session.items[0].id.clone();

        // Carried context is history, not a decision, so undo must not touch it.
        session.items[0].carried_feedback = vec![crate::feedback::Feedback {
            message: "said about an earlier version".into(),
            item_digest: "older-digest".into(),
        }];
        session.approve(&id).unwrap();
        session.unapprove(&id).unwrap();
        assert_eq!(session.items[0].carried_feedback.len(), 1);
        assert!(session.items[0].feedback.is_none());

        let err = session.unapprove("item-nope").unwrap_err();
        assert_eq!(err.code, ErrorCode::ItemNotFound);
    }

    #[test]
    fn approval_is_not_inherited_in_either_direction() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let diff = SurfaceDiff {
            items: vec![added(&pkg), added(&strukt), added(&field)],
        };
        let mut session = derive_baseline(&paths, &current, &diff);

        // Approving the parent leaves the children pending.
        let parent_id = session.items[1].id.clone();
        session.approve(&parent_id).unwrap();
        assert_eq!(session.items[0].decision, Decision::Pending);
        assert_eq!(session.items[1].decision, Decision::Approved);
        assert_eq!(session.items[2].decision, Decision::Pending);

        // And approving the child leaves the ancestors as they were.
        let mut session = derive_baseline(&paths, &current, &diff);
        let child_id = session.items[2].id.clone();
        session.approve(&child_id).unwrap();
        assert_eq!(session.items[0].decision, Decision::Pending);
        assert_eq!(session.items[1].decision, Decision::Pending);
        assert_eq!(session.items[2].decision, Decision::Approved);
    }

    #[test]
    fn an_unknown_item_id_is_not_found() {
        let (_dir, paths) = repo();
        let (_, strukt, _) = family();
        let current = surface(vec![strukt.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        for err in [
            session.approve("item-nope").unwrap_err(),
            session.request_feedback("item-nope", "hi").unwrap_err(),
            session.clear_feedback("item-nope").unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::ItemNotFound);
        }
        assert!(session.item("item-nope").is_none());
    }

    #[test]
    fn feedback_normalizes_text_but_keeps_paragraphs() {
        let (_dir, paths) = repo();
        let (_, strukt, _) = family();
        let current = surface(vec![strukt.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        let id = session.items[0].id.clone();

        session
            .request_feedback(&id, "\r\n  Rename it.   \r\n\r\nAnd\tdocument why.\r\n\r\n")
            .unwrap();
        let feedback = session.items[0].feedback.clone().unwrap();
        assert_eq!(feedback.message, "Rename it.\n\nAnd document why.");
        assert_eq!(feedback.item_digest, session.items[0].digest);
        assert_eq!(session.items[0].decision, Decision::FeedbackRequested);

        for empty in ["", "   ", "\n\t\r\n  "] {
            assert_eq!(
                session.request_feedback(&id, empty).unwrap_err().code,
                ErrorCode::InvalidArgument
            );
        }
    }

    #[test]
    fn feedback_blocks_readiness_and_clearing_returns_to_pending() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt), added(&field)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        let (a, b) = (session.items[0].id.clone(), session.items[1].id.clone());

        session.approve(&a).unwrap();
        session.request_feedback(&b, "Not this name.").unwrap();
        let readiness = session.readiness();
        assert!(!readiness.ready);
        assert_eq!(readiness.feedback_requested, vec![b.clone()]);
        assert!(readiness.pending.is_empty());
        assert_eq!(session.unresolved_feedback().len(), 1);

        session.clear_feedback(&b).unwrap();
        assert_eq!(session.items[1].decision, Decision::Pending, "clearing is not approving");
        assert!(session.items[1].feedback.is_none());
        assert!(!session.readiness().ready);
        assert_eq!(session.readiness().pending, vec![b.clone()]);

        session.approve(&b).unwrap();
        assert!(session.readiness().ready);
    }

    #[test]
    fn approving_an_item_clears_its_feedback() {
        let (_dir, paths) = repo();
        let (_, strukt, _) = family();
        let current = surface(vec![strukt.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        let id = session.items[0].id.clone();
        session.request_feedback(&id, "Reconsider.").unwrap();
        session.approve(&id).unwrap();
        assert!(session.items[0].feedback.is_none());
        assert!(session.readiness().ready);
    }

    #[test]
    fn an_identical_digest_carries_prior_state() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt), added(&field)] };
        let mut first = derive_baseline(&paths, &current, &diff);
        let (a, b) = (first.items[0].id.clone(), first.items[1].id.clone());
        first.approve(&a).unwrap();
        first.request_feedback(&b, "Explain this field.").unwrap();

        let second = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            None,
            &current,
            &diff,
            Some(&first),
            &paths,
            false,
        )
        .unwrap();
        assert_eq!(second.items[0].decision, Decision::Approved);
        assert_eq!(second.items[1].decision, Decision::FeedbackRequested);
        assert_eq!(second.items[1].feedback.as_ref().unwrap().message, "Explain this field.");
        assert!(second.items[1].carried_feedback.is_empty());
    }

    #[test]
    fn a_changed_symbol_loses_its_approval() {
        let (_dir, paths) = repo();
        let before = node("rust::struct:B", SymbolKind::Struct, Some("A struct."));
        let after = node("rust::struct:B", SymbolKind::Struct, Some("A different struct."));

        let first_surface = surface(vec![before.clone()]);
        let first_diff = SurfaceDiff { items: vec![added(&before)] };
        let mut first = derive_baseline(&paths, &first_surface, &first_diff);
        let id = first.items[0].id.clone();
        first.approve(&id).unwrap();
        assert!(first.readiness().ready);

        let second_surface = surface(vec![after.clone()]);
        let second_diff = SurfaceDiff { items: vec![changed(&before, &after)] };
        let second = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            Some(&first_surface),
            &second_surface,
            &second_diff,
            Some(&first),
            &paths,
            false,
        )
        .unwrap();
        assert_ne!(second.items[0].digest, first.items[0].digest);
        assert_eq!(second.items[0].decision, Decision::Pending, "approval must not survive a change");
        assert!(!second.readiness().ready);
    }

    #[test]
    fn feedback_on_a_superseded_item_becomes_context_not_a_decision() {
        let (_dir, paths) = repo();
        let before = node("rust::struct:B", SymbolKind::Struct, Some("A struct."));
        let after = node("rust::struct:B", SymbolKind::Struct, Some("A revised struct."));

        let first_surface = surface(vec![before.clone()]);
        let mut first =
            derive_baseline(&paths, &first_surface, &SurfaceDiff { items: vec![added(&before)] });
        let id = first.items[0].id.clone();
        first.request_feedback(&id, "Say what it is for.").unwrap();

        let second_surface = surface(vec![after.clone()]);
        let second = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            Some(&first_surface),
            &second_surface,
            &SurfaceDiff { items: vec![changed(&before, &after)] },
            Some(&first),
            &paths,
            false,
        )
        .unwrap();
        let item = &second.items[0];
        assert_eq!(item.decision, Decision::Pending);
        assert!(item.feedback.is_none(), "carried context is not an active request");
        assert_eq!(item.carried_feedback.len(), 1);
        assert_eq!(item.carried_feedback[0].message, "Say what it is for.");
        // The carried record still names the digest it was written against.
        assert_eq!(item.carried_feedback[0].item_digest, first.items[0].digest);
        // Context alone does not block signing.
        assert!(second.readiness().feedback_requested.is_empty());
    }

    #[test]
    fn carried_context_does_not_leak_between_symbols() {
        let (_dir, paths) = repo();
        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt), added(&field)] };
        let mut first = derive_baseline(&paths, &current, &diff);
        let strukt_id = first.items[0].id.clone();
        first.request_feedback(&strukt_id, "About the struct.").unwrap();

        // The field is rewritten; the struct's concern must not attach to it.
        let mut renamed_field = field.clone();
        renamed_field.visibility = Visibility::Private;
        let next_surface = surface(vec![strukt.clone(), renamed_field.clone()]);
        let next = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            Some(&current),
            &next_surface,
            &SurfaceDiff { items: vec![changed(&field, &renamed_field)] },
            Some(&first),
            &paths,
            false,
        )
        .unwrap();
        assert_eq!(next.items.len(), 1);
        assert!(next.items[0].carried_feedback.is_empty());
    }

    #[test]
    fn approval_does_not_survive_an_item_becoming_incomplete() {
        let (_dir, paths) = repo();
        let described = node("rust::struct:B", SymbolKind::Struct, Some("A struct."));
        let bare = node("rust::struct:B", SymbolKind::Struct, None);

        let current = surface(vec![described.clone()]);
        let diff = SurfaceDiff { items: vec![added(&described)] };
        let mut first = derive_baseline(&paths, &current, &diff);
        let id = first.items[0].id.clone();
        first.approve(&id).unwrap();

        // A hand-edited session claiming approval for the now-summaryless item.
        let bare_surface = surface(vec![bare.clone()]);
        let bare_diff = SurfaceDiff { items: vec![added(&bare)] };
        let mut forged = first.clone();
        forged.items[0].digest = bare_diff.items[0].digest.clone();
        forged.items[0].id = bare_diff.items[0].id.clone();
        forged.items[0].decision = Decision::Approved;

        let second = ReviewSession::derive(
            "sg-test",
            "policy-digest",
            None,
            &bare_surface,
            &bare_diff,
            Some(&forged),
            &paths,
            false,
        )
        .unwrap();
        assert!(!second.items[0].completeness.is_approvable());
        assert_eq!(second.items[0].decision, Decision::Pending);
        assert!(!second.readiness().ready);
    }

    #[test]
    fn readiness_is_true_only_when_everything_is_approved() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let diff = SurfaceDiff {
            items: vec![added(&pkg), added(&strukt), added(&field)],
        };
        let mut session = derive_baseline(&paths, &current, &diff);
        let ids: Vec<String> = session.items.iter().map(|i| i.id.clone()).collect();

        for (index, id) in ids.iter().enumerate() {
            assert!(!session.readiness().ready, "ready with {index} of 3 approved");
            session.approve(id).unwrap();
        }
        let readiness = session.readiness();
        assert!(readiness.ready);
        assert!(readiness.pending.is_empty());
        assert!(readiness.feedback_requested.is_empty());
        assert!(readiness.incomplete.is_empty());
    }

    #[test]
    fn readiness_id_lists_are_sorted() {
        let (_dir, paths) = repo();
        let nodes: Vec<CanonicalNode> = (0..6)
            .map(|i| node(&format!("rust::struct:S{i}"), SymbolKind::Struct, None))
            .collect();
        let current = surface(nodes.clone());
        let diff = SurfaceDiff { items: nodes.iter().map(added).collect() };
        let session = derive_baseline(&paths, &current, &diff);
        let readiness = session.readiness();
        let mut sorted = readiness.pending.clone();
        sorted.sort();
        assert_eq!(readiness.pending, sorted);
        assert_eq!(readiness.pending.len(), 6);
        assert_eq!(readiness.incomplete.len(), 6);
        let mut sorted = readiness.incomplete.clone();
        sorted.sort();
        assert_eq!(readiness.incomplete, sorted);
    }

    #[test]
    fn save_and_load_round_trip() {
        let (_dir, paths) = repo();
        let user_dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: user_dir.path().to_path_buf() };

        let (_, strukt, field) = family();
        let current = surface(vec![strukt.clone(), field.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt), added(&field)] };
        let mut session = derive_baseline(&paths, &current, &diff);
        let (a, b) = (session.items[0].id.clone(), session.items[1].id.clone());
        session.approve(&a).unwrap();
        session.request_feedback(&b, "Two\n\nparagraphs.").unwrap();

        session.save(&user).unwrap();
        let loaded = ReviewSession::load(&user, "sg-test").unwrap().unwrap();
        assert_eq!(loaded, session);
        // Persisted bytes are canonical, so an unchanged session rewrites identically.
        let bytes = std::fs::read(user.session("sg-test")).unwrap();
        assert_eq!(bytes, crate::canonical::to_canonical_bytes(&session).unwrap());
    }

    #[test]
    fn a_missing_session_loads_as_none() {
        let user_dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: user_dir.path().to_path_buf() };
        assert!(ReviewSession::load(&user, "sg-test").unwrap().is_none());
    }

    #[test]
    fn a_truncated_or_future_session_loads_as_none() {
        let (_dir, paths) = repo();
        let user_dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: user_dir.path().to_path_buf() };

        let (_, strukt, _) = family();
        let current = surface(vec![strukt.clone()]);
        let diff = SurfaceDiff { items: vec![added(&strukt)] };
        let session = derive_baseline(&paths, &current, &diff);
        session.save(&user).unwrap();

        let whole = std::fs::read(user.session("sg-test")).unwrap();
        crate::store::write_atomic(&user.session("sg-test"), &whole[..whole.len() / 2]).unwrap();
        assert!(ReviewSession::load(&user, "sg-test").unwrap().is_none());

        let mut future = session.clone();
        future.schema_version = SESSION_SCHEMA_VERSION + 1;
        future.save(&user).unwrap();
        assert!(ReviewSession::load(&user, "sg-test").unwrap().is_none());
    }

    #[test]
    fn item_digests_are_sorted() {
        let (_dir, paths) = repo();
        let (pkg, strukt, field) = family();
        let current = surface(vec![pkg.clone(), strukt.clone(), field.clone()]);
        let diff = SurfaceDiff {
            items: vec![added(&pkg), added(&strukt), added(&field)],
        };
        let session = derive_baseline(&paths, &current, &diff);
        let digests = session.item_digests();
        let mut sorted = digests.clone();
        sorted.sort();
        assert_eq!(digests, sorted);
        assert_eq!(digests.len(), 3);
    }
}
