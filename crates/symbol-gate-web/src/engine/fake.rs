//! An in-memory [`Engine`] for testing everything above it.
//!
//! Every module above [`super`] is written against the [`Engine`] trait, so this
//! is what they are actually tested against. That makes its fidelity the ceiling
//! on how much those tests are worth, and it is built accordingly: it renders
//! declarations with the real [`symbol_gate_core::declaration`] renderer and
//! derives `signed` by the same byte comparison `verify` uses, so a test that
//! passes here is testing the semantics the core actually has.
//!
//! Nothing here touches the filesystem, a clock, a process, or a random number
//! generator. Two identical builder invocations produce identical snapshots.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use symbol_gate_core::canonical::NORMALIZATION_VERSION;
use symbol_gate_core::declaration::{declaration_in, symbol_path};
use symbol_gate_core::error::{Error, ErrorCode};
use symbol_gate_core::policy::ReviewablePolicy;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, TypeRefRole, TypeRefTarget,
    TypeReference, Visibility,
};
use symbol_gate_core::verify::reviewable;
use symbol_gate_core::Result;

use super::{Engine, EngineSnapshot, EngineSymbol, RepositoryIdentity, SignedEvent};

/// The policy digest every fake session reports.
pub const FAKE_POLICY_DIGEST: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// The Nostr event kind Symbol Gate approvals are signed under.
pub const FAKE_EVENT_KIND: u32 = 29999;

/// The language every fixture symbol belongs to.
const LANGUAGE: &str = "rust";

/// Build a canonical key by extending the language root with `(kind, name)` segments.
pub fn key(segments: &[(SymbolKind, &str)]) -> SymbolKey {
    let mut current = SymbolKey::root(LANGUAGE);
    for (kind, name) in segments {
        current = current.child(*kind, name, None);
    }
    current
}

/// A canonical node with a summary.
pub fn node(key: &SymbolKey, kind: SymbolKind) -> CanonicalNode {
    let name = display_name(key);
    CanonicalNode {
        language: LANGUAGE.to_string(),
        // A package's parent would be the bare language root, which no surface
        // contains, and `Surface::validate` refuses a `parent_key` that resolves
        // to nothing. A package has no parent; say so.
        parent_key: key.parent().filter(|parent| !parent.as_str().ends_with("::")),
        key: key.clone(),
        name: name.clone(),
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        summary: Some(format!("What {name} is for.")),
        shape: Shape { form: shape_form(kind), ..Shape::default() },
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        extended_documentation: None,
        doc_links: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

/// A canonical node with no summary.
pub fn node_without_summary(key: &SymbolKey, kind: SymbolKind) -> CanonicalNode {
    CanonicalNode { summary: None, ..node(key, kind) }
}

/// One resolved type reference from a declaration to another symbol.
pub fn type_reference(role: TypeRefRole, text: &str, target: &SymbolKey) -> TypeReference {
    TypeReference {
        role,
        text: text.to_string(),
        target: TypeRefTarget::Resolved { symbol_key: target.clone() },
    }
}

/// The trailing name of a canonical key.
fn display_name(key: &SymbolKey) -> String {
    let rest = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let segment = rest.rsplit('/').next().unwrap_or("");
    let raw = segment.split_once(':').map_or("", |(_, name)| name);
    raw.split('#').next().unwrap_or(raw).to_string()
}

/// The declaration role a kind implies.
fn shape_form(kind: SymbolKind) -> ShapeForm {
    use SymbolKind::*;
    match kind {
        Repository | Package | Module | Namespace => ShapeForm::Container,
        Struct | Class | Enum | Union | TypeAlias => ShapeForm::TypeDecl,
        Interface | Trait => ShapeForm::ContractDecl,
        Function | Method | Constructor => ShapeForm::Callable,
        Field | Property | Constant | Static => ShapeForm::DataMember,
        EnumVariant => ShapeForm::Variant,
        Parameter | TypeParameter | LifetimeParameter => ShapeForm::ParameterDecl,
        Macro => ShapeForm::MacroDecl,
        Local | Other => ShapeForm::Unclassified,
    }
}

/// Build a surface from nodes.
pub fn surface(nodes: Vec<CanonicalNode>) -> Surface {
    Surface::new(NORMALIZATION_VERSION, nodes)
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

/// All mutable state, behind one lock.
struct FakeState {
    identity: RepositoryIdentity,
    surface: Surface,
    reviewable: ReviewablePolicy,
    /// Declaration text some stored event covers, by symbol path.
    signed: BTreeMap<String, Vec<String>>,
    /// The reviewer's open question, by symbol path.
    questions: BTreeMap<String, String>,
    /// The agent's answer, by symbol path.
    notes: BTreeMap<String, String>,
    /// Whether the policy is covered by a stored event.
    policy_signed: bool,
    /// A blocking condition every operation reports instead of working.
    block: Option<Error>,
    /// A surface to swap in on the next rescan.
    staged: Option<Surface>,
    /// How many events have been stored.
    stored: usize,
}

impl FakeState {
    fn snapshot(&self) -> EngineSnapshot {
        let mut symbols = BTreeMap::new();
        for node in reviewable(&self.surface, &self.reviewable) {
            let symbol = symbol_path(&node.key);
            let declaration = declaration_in(&self.surface, node);
            let signed = self
                .signed
                .get(&symbol)
                .is_some_and(|covered| covered.contains(&declaration));
            symbols.insert(
                node.key.clone(),
                EngineSymbol {
                    question: self.questions.get(&symbol).cloned(),
                    note: self.notes.get(&symbol).cloned(),
                    symbol,
                    declaration,
                    signed,
                },
            );
        }
        EngineSnapshot {
            surface: self.surface.clone(),
            symbols,
            policy_digest: FAKE_POLICY_DIGEST.to_string(),
            policy_signed: self.policy_signed,
            reviewable: self.reviewable.clone(),
        }
    }

    fn check_block(&self) -> Result<()> {
        match &self.block {
            None => Ok(()),
            Some(err) => Err(Error::new(err.code, err.message.clone())
                .with_details(err.details.iter().cloned())),
        }
    }
}

/// An in-memory [`Engine`] built from hand-written surfaces.
pub struct FakeEngine {
    state: Mutex<FakeState>,
}

impl FakeEngine {
    /// Start building a fake engine.
    pub fn builder() -> FakeEngineBuilder {
        FakeEngineBuilder::new()
    }

    /// A repository with a package, a struct with a field, and a function.
    pub fn repository() -> FakeEngine {
        FakeEngine::builder().surface(sample_surface()).build()
    }

    /// A repository where nothing has been signed and nothing can be.
    pub fn empty_repository() -> FakeEngine {
        FakeEngine::builder().surface(surface(Vec::new())).build()
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The exact text a signature must cover for one symbol path.
    pub fn declaration_for(&self, symbol: &str) -> Option<String> {
        self.lock()
            .snapshot()
            .symbols
            .values()
            .find(|entry| entry.symbol == symbol)
            .map(|entry| entry.declaration.clone())
    }

    /// Every symbol path the reviewer could sign.
    pub fn symbols(&self) -> Vec<String> {
        self.lock().snapshot().symbols.values().map(|entry| entry.symbol.clone()).collect()
    }

    /// How many events have been stored.
    pub fn stored(&self) -> usize {
        self.lock().stored
    }

    /// The reviewer's open question about one symbol.
    pub fn question(&self, symbol: &str) -> Option<String> {
        self.lock().questions.get(symbol).cloned()
    }

    /// Make every operation report one blocking condition.
    pub fn block_with(&self, code: ErrorCode, message: impl Into<String>) {
        self.lock().block = Some(Error::new(code, message.into()));
    }

    /// Stop reporting a blocking condition.
    pub fn clear_block(&self) {
        self.lock().block = None;
    }

    /// Replace the surface on the next rescan.
    pub fn stage_rescan(&self, surface: Surface) {
        self.lock().staged = Some(surface);
    }

    /// Record that some stored event covers one declaration.
    pub fn mark_signed(&self, symbol: &str, declaration: &str) {
        self.lock()
            .signed
            .entry(symbol.to_string())
            .or_default()
            .push(declaration.to_string());
    }

    /// Give one symbol an answer, as an agent writing a note file would.
    pub fn set_note(&self, symbol: &str, note: &str) {
        self.lock().notes.insert(symbol.to_string(), note.to_string());
    }
}

impl Engine for FakeEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        Ok(self.lock().identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        let state = self.lock();
        state.check_block()?;
        Ok(state.snapshot())
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        let mut state = self.lock();
        state.check_block()?;
        if let Some(staged) = state.staged.take() {
            state.surface = staged;
        }
        Ok(state.snapshot())
    }

    fn restamp(&self, _surface: &symbol_gate_core::surface::Surface) -> Result<EngineSnapshot> {
        // The fake's surface is its own; signing updates its `signed` map, so a
        // restamp is just another snapshot. Never scans, like the real one.
        let state = self.lock();
        state.check_block()?;
        Ok(state.snapshot())
    }

    fn store_approvals(&self, events: &[SignedEvent]) -> Result<usize> {
        let mut state = self.lock();
        state.check_block()?;
        for event in events {
            // Exactly what the real store does: record the event and check
            // nothing. An event whose content matches no declaration will
            // simply never make anything `signed`.
            let symbol = event
                .tags
                .iter()
                .find(|tag| tag.first().is_some_and(|name| name == "symbol"))
                .and_then(|tag| tag.get(1))
                .cloned()
                .unwrap_or_default();
            state.signed.entry(symbol).or_default().push(event.content.clone());
            state.stored += 1;
        }
        Ok(state.stored)
    }

    fn ask(&self, symbol: &str, question: &str) -> Result<()> {
        let mut state = self.lock();
        state.check_block()?;
        state.questions.insert(symbol.to_string(), question.to_string());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The builder
// ---------------------------------------------------------------------------

/// Builds a [`FakeEngine`] from hand-written surfaces.
#[derive(Debug, Clone)]
pub struct FakeEngineBuilder {
    repository_id: String,
    display_name: String,
    surface: Surface,
    reviewable: ReviewablePolicy,
    policy_signed: bool,
}

impl Default for FakeEngineBuilder {
    fn default() -> Self {
        FakeEngineBuilder::new()
    }
}

impl FakeEngineBuilder {
    /// An empty repository.
    pub fn new() -> FakeEngineBuilder {
        FakeEngineBuilder {
            repository_id: "sg-fake".to_string(),
            display_name: "widgets".to_string(),
            surface: Surface::empty(NORMALIZATION_VERSION),
            reviewable: ReviewablePolicy::default(),
            policy_signed: true,
        }
    }

    /// Set how the repository identifies itself.
    pub fn repository(mut self, id: &str, display_name: &str) -> FakeEngineBuilder {
        self.repository_id = id.to_string();
        self.display_name = display_name.to_string();
        self
    }

    /// Set the surface.
    pub fn surface(mut self, surface: Surface) -> FakeEngineBuilder {
        self.surface = surface;
        self
    }

    /// Set which symbols the policy makes separately approvable.
    pub fn reviewable(mut self, policy: ReviewablePolicy) -> FakeEngineBuilder {
        self.reviewable = policy;
        self
    }

    /// Set whether the policy itself is covered by a stored event.
    pub fn policy_signed(mut self, signed: bool) -> FakeEngineBuilder {
        self.policy_signed = signed;
        self
    }

    /// Build the engine.
    ///
    /// # Panics
    ///
    /// If the surface fails `Surface::validate`. That is a fixture bug, not a
    /// runtime condition, so it fails loudly at construction.
    pub fn build(self) -> FakeEngine {
        self.surface.validate().expect("a fixture surface is always valid");
        FakeEngine {
            state: Mutex::new(FakeState {
                identity: RepositoryIdentity {
                    id: self.repository_id,
                    display_name: self.display_name,
                },
                surface: self.surface,
                reviewable: self.reviewable,
                signed: BTreeMap::new(),
                questions: BTreeMap::new(),
                notes: BTreeMap::new(),
                policy_signed: self.policy_signed,
                block: None,
                staged: None,
                stored: 0,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// The shipped fixture
// ---------------------------------------------------------------------------

/// The package every fixture symbol lives in.
pub fn key_package() -> SymbolKey {
    key(&[(SymbolKind::Package, "core")])
}

/// A struct with a field.
pub fn key_struct() -> SymbolKey {
    key(&[(SymbolKind::Package, "core"), (SymbolKind::Struct, "Session")])
}

/// The struct's field, which is part of the struct's declaration.
pub fn key_field() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Struct, "Session"),
        (SymbolKind::Field, "revision"),
    ])
}

/// A free function with a parameter.
pub fn key_function() -> SymbolKey {
    key(&[(SymbolKind::Package, "core"), (SymbolKind::Function, "refresh")])
}

/// The function's parameter, which is part of its declaration.
pub fn key_parameter() -> SymbolKey {
    key(&[
        (SymbolKind::Package, "core"),
        (SymbolKind::Function, "refresh"),
        (SymbolKind::Parameter, "force"),
    ])
}

/// A package, a struct with a field, and a function with a parameter.
pub fn sample_surface() -> Surface {
    let mut field = node(&key_field(), SymbolKind::Field);
    field.shape.declared_type = Some("u64".into());
    field.position_within_parent = Some(0);

    let mut parameter = node(&key_parameter(), SymbolKind::Parameter);
    parameter.shape.declared_type = Some("bool".into());
    parameter.position_within_parent = Some(0);

    let mut function = node(&key_function(), SymbolKind::Function);
    function.shape.return_type = Some("Result<()>".into());

    surface(vec![
        node(&key_package(), SymbolKind::Package),
        node(&key_struct(), SymbolKind::Struct),
        field,
        function,
        parameter,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_covered_by_its_struct_rather_than_signed_on_its_own() {
        let engine = FakeEngine::repository();
        let symbols = engine.symbols();
        assert!(symbols.contains(&"core::Session".to_string()), "{symbols:?}");
        assert!(
            !symbols.iter().any(|s| s.contains("revision")),
            "a field became its own review work: {symbols:?}"
        );
    }

    #[test]
    fn a_declaration_carries_the_members_that_are_part_of_it() {
        let engine = FakeEngine::repository();
        assert_eq!(
            engine.declaration_for("core::Session").as_deref(),
            Some("pub struct Session {\n    pub revision: u64,\n}")
        );
        assert_eq!(
            engine.declaration_for("core::refresh").as_deref(),
            Some("pub fn refresh(force: bool) -> Result<()>")
        );
    }

    #[test]
    fn storing_an_event_marks_exactly_the_declaration_it_covers() {
        let engine = FakeEngine::repository();
        let declaration = engine.declaration_for("core::Session").expect("a declaration");
        assert!(!signed(&engine, "core::Session"));

        engine
            .store_approvals(&[event("core::Session", &declaration)])
            .expect("stores");
        assert!(signed(&engine, "core::Session"));
        // And nothing else moved.
        assert!(!signed(&engine, "core::refresh"));
    }

    /// An event whose content matches nothing is stored and approves nothing.
    #[test]
    fn an_event_over_text_that_matches_no_declaration_is_inert() {
        let engine = FakeEngine::repository();
        engine
            .store_approvals(&[event("core::Session", "pub struct Something Else;")])
            .expect("stores");
        assert_eq!(engine.stored(), 1);
        assert!(!signed(&engine, "core::Session"));
    }

    #[test]
    fn a_question_is_recorded_against_the_symbol_it_asks_about() {
        let engine = FakeEngine::repository();
        engine.ask("core::Session", "what is a revision?").expect("records");
        assert_eq!(engine.question("core::Session").as_deref(), Some("what is a revision?"));
        let snapshot = engine.snapshot().expect("snapshot");
        let entry = snapshot
            .symbols
            .values()
            .find(|entry| entry.symbol == "core::Session")
            .expect("the symbol");
        assert_eq!(entry.question.as_deref(), Some("what is a revision?"));
    }

    #[test]
    fn a_blocked_engine_refuses_everything_but_its_identity() {
        let engine = FakeEngine::repository();
        engine.block_with(ErrorCode::ExtractionFailed, "the indexer exited 1");
        assert!(engine.identity().is_ok());
        for err in [
            engine.snapshot().unwrap_err(),
            engine.rescan().unwrap_err(),
            engine.store_approvals(&[]).unwrap_err(),
            engine.ask("a::B", "why?").unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::ExtractionFailed);
        }
    }

    fn signed(engine: &FakeEngine, symbol: &str) -> bool {
        engine
            .snapshot()
            .expect("snapshot")
            .symbols
            .values()
            .find(|entry| entry.symbol == symbol)
            .expect("the symbol")
            .signed
    }

    fn event(symbol: &str, content: &str) -> SignedEvent {
        SignedEvent {
            id: "0".repeat(64),
            pubkey: "1".repeat(64),
            kind: FAKE_EVENT_KIND,
            created_at: 1_735_689_600,
            tags: vec![vec!["symbol".into(), symbol.into()]],
            content: content.to_string(),
            sig: "2".repeat(128),
        }
    }
}
