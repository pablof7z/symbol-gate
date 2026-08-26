//! Golden tests for every canonicalization rule Symbol Gate hashes under.
//!
//! These are goldens, not round-trips: the exact canonical bytes and the exact
//! SHA-256 digest are pinned as literals here. A round-trip test passes even
//! when serialization changes, because both sides move together. A golden fails,
//! which is the point.
//!
//! # If one of these tests fails
//!
//! You have changed what Symbol Gate hashes. Every signature ever produced is
//! over canonical bytes, so a changed byte invalidates every signed surface,
//! policy, and approval statement in existence — in every repository, not just
//! this one. That is a `NORMALIZATION_VERSION` bump and a re-approval for every
//! user, never a test update. Update a literal here only after deciding that.

use symbol_gate_core::approval::{
    build_statement, ApprovalKind, ApprovalStatement, STATEMENT_FORMAT_VERSION,
};
use symbol_gate_core::canonical::{
    digest_of, normalize_one_line, normalize_text, sha256_hex, to_canonical_bytes,
    to_canonical_string, NORMALIZATION_VERSION,
};
use symbol_gate_core::error::ErrorCode;
use symbol_gate_core::policy::{
    ExtractorConfig, ExtractorProtocol, GeneratedCodePolicy, LabelBinding, Policy,
    SymbolKindPolicy, POLICY_FORMAT_VERSION,
};
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::{
    CanonicalNode, Origin, Shape, ShapeForm, SymbolKey, SymbolKind, TypeRefRole, TypeRefTarget,
    TypeReference, Visibility,
};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A nested value whose member names sort differently under UTF-8 byte order and
/// UTF-16 code-unit order.
///
/// U+FF3A encodes as `EF BC BA` in UTF-8 but as the single code unit `FF3A` in
/// UTF-16; U+10000 encodes as `F0 90 80 80` in UTF-8 but as the surrogate pair
/// `D800 DC00` in UTF-16. Byte order puts U+FF3A first, UTF-16 order puts
/// U+10000 first. RFC 8785 mandates UTF-16 order, so this value is the fixture
/// that distinguishes conformance from accidental agreement.
fn nested_value() -> serde_json::Value {
    serde_json::json!({
        "\u{ff3a}": "fullwidth Z",
        "\u{10000}": "linear B",
        "b": [1, 2, { "z": true, "a": null }],
        "a": { "\u{ff3a}": 1, "\u{10000}": 2, "A": 3, "a": 4 },
    })
}

/// Every escape class in one string: the two mandatory escapes, all C0 controls,
/// DEL, an astral character, a lone emoji, and a decomposed combining sequence.
fn escape_torture() -> String {
    let mut s = String::new();
    s.push('"');
    s.push('\\');
    for code in 0u32..0x20 {
        s.push(char::from_u32(code).unwrap());
    }
    s.push('\u{7f}');
    s.push('\u{10000}');
    s.push('\u{1f512}');
    s.push('e');
    s.push('\u{301}');
    s
}

fn key(rendered: &str) -> SymbolKey {
    SymbolKey::new(rendered)
}

fn base_node(k: SymbolKey, name: &str, kind: SymbolKind) -> CanonicalNode {
    CanonicalNode {
        language: "rust".into(),
        parent_key: k.parent(),
        key: k,
        name: name.into(),
        kind,
        disambiguator: None,
        position_within_parent: None,
        visibility: Visibility::Public,
        summary: None,
        shape: Shape::default(),
        resolved_type_references: Vec::new(),
        labels: Vec::new(),
        origin: Origin::SourceAuthored,
    }
}

/// A surface exercising every canonical node field that can be populated by hand.
fn golden_surface() -> Surface {
    let root = SymbolKey::root("rust");
    let pkg = root.child(SymbolKind::Package, "nmp-query", None);
    let strukt = pkg.child(SymbolKind::Struct, "ReadSource", None);
    let field = strukt.child(SymbolKind::Field, "relay", None);
    let method = strukt.child(SymbolKind::Method, "read", Some("0"));
    let param = method.child(SymbolKind::Parameter, "limit", None);
    let tparam = method.child(SymbolKind::TypeParameter, "T", None);
    let lparam = method.child(SymbolKind::LifetimeParameter, "'a", None);
    let enom = pkg.child(SymbolKind::Enum, "Mode", None);
    let variant = enom.child(SymbolKind::EnumVariant, "Relay", None);
    let generated = pkg.child(SymbolKind::Module, "wire", None);
    let konst = pkg.child(SymbolKind::Constant, "MAX_RELAYS", None);

    // A package with a source-owned summary.
    let mut n_pkg = base_node(pkg.clone(), "nmp-query", SymbolKind::Package);
    n_pkg.summary = Some("Relay-backed query sources.".into());
    n_pkg.shape.form = ShapeForm::Container;

    // A labelled struct.
    let mut n_struct = base_node(strukt.clone(), "ReadSource", SymbolKind::Struct);
    n_struct.summary = Some("A source that reads through a relay.".into());
    n_struct.shape.form = ShapeForm::TypeDecl;
    n_struct.shape.bounds = vec!["Send".into(), "Clone".into()];
    n_struct.labels = vec!["stable".into(), "public-api".into()];

    // A field with a declared type and one reference of each resolution class.
    let mut n_field = base_node(field, "relay", SymbolKind::Field);
    n_field.visibility = Visibility::Module;
    n_field.shape.form = ShapeForm::DataMember;
    n_field.shape.declared_type = Some("Arc<Relay>".into());
    n_field.resolved_type_references = vec![
        TypeReference {
            role: TypeRefRole::DeclaredType,
            text: "Relay".into(),
            target: TypeRefTarget::Resolved {
                symbol_key: pkg.child(SymbolKind::Struct, "Relay", None),
            },
        },
        TypeReference {
            role: TypeRefRole::DeclaredType,
            text: "Arc".into(),
            target: TypeRefTarget::External { moniker: "rust-analyzer alloc::sync::Arc".into() },
        },
        TypeReference {
            role: TypeRefRole::DeclaredType,
            text: "Opaque".into(),
            target: TypeRefTarget::Unresolved,
        },
    ];

    // An overloaded, modifier-carrying callable.
    let mut n_method = base_node(method, "read", SymbolKind::Method);
    n_method.disambiguator = Some("0".into());
    n_method.shape.form = ShapeForm::Callable;
    n_method.shape.return_type = Some("Result<Bytes>".into());
    n_method.shape.arity = Some(2);
    n_method.shape.modifiers = vec!["async".into(), "unsafe".into()];

    // A value parameter carrying an ordinal and a default.
    let mut n_param = base_node(param, "limit", SymbolKind::Parameter);
    n_param.visibility = Visibility::Unspecified;
    n_param.position_within_parent = Some(1);
    n_param.shape.form = ShapeForm::ParameterDecl;
    n_param.shape.declared_type = Some("usize".into());
    n_param.shape.default_value = Some("16".into());

    // A generic parameter with bounds.
    let mut n_tparam = base_node(tparam, "T", SymbolKind::TypeParameter);
    n_tparam.visibility = Visibility::Unspecified;
    n_tparam.position_within_parent = Some(0);
    n_tparam.shape.form = ShapeForm::ParameterDecl;
    n_tparam.shape.bounds = vec!["Send".into(), "'static".into()];

    // A lifetime parameter, whose name is not an identifier.
    let mut n_lparam = base_node(lparam, "'a", SymbolKind::LifetimeParameter);
    n_lparam.visibility = Visibility::Unspecified;
    n_lparam.position_within_parent = Some(0);
    n_lparam.shape.form = ShapeForm::ParameterDecl;

    let mut n_enum = base_node(enom, "Mode", SymbolKind::Enum);
    n_enum.summary = Some("How a read is routed.".into());
    n_enum.shape.form = ShapeForm::TypeDecl;

    // A positional variant with a payload.
    let mut n_variant = base_node(variant, "Relay", SymbolKind::EnumVariant);
    n_variant.position_within_parent = Some(1);
    n_variant.shape.form = ShapeForm::Variant;
    n_variant.shape.payload = Some("(Arc<Relay>, u32)".into());

    // A generated module with no source-owned summary: the omission stays
    // visible as an absent member rather than an empty string.
    let mut n_generated = base_node(generated, "wire", SymbolKind::Module);
    n_generated.shape.form = ShapeForm::Container;
    n_generated.origin = Origin::Generated { generator: Some("prost-build 0.12.6".into()) };

    // A private constant.
    let mut n_const = base_node(konst, "MAX_RELAYS", SymbolKind::Constant);
    n_const.visibility = Visibility::Private;
    n_const.shape.form = ShapeForm::DataMember;
    n_const.shape.declared_type = Some("usize".into());
    n_const.shape.default_value = Some("8".into());

    Surface::new(
        NORMALIZATION_VERSION,
        vec![
            n_const, n_generated, n_variant, n_enum, n_lparam, n_tparam, n_param, n_method,
            n_field, n_struct, n_pkg,
        ],
    )
}

fn golden_policy() -> Policy {
    Policy {
        format_version: POLICY_FORMAT_VERSION,
        repository_id: "sg-0123456789abcdef0123456789abcdef".into(),
        normalization_version: NORMALIZATION_VERSION,
        roots: vec!["src".into(), "crates".into()],
        exclude: vec!["**/target/**".into()],
        source_globs: vec!["**/*.rs".into(), "**/*.ts".into()],
        extractors: vec![
            ExtractorConfig {
                id: "ts".into(),
                language: "ts".into(),
                preset: Some("scip-typescript".into()),
                protocol: ExtractorProtocol::Scip,
                command: vec!["scip-typescript".into(), "index".into()],
                version_command: vec!["scip-typescript".into(), "--version".into()],
                pinned_version: "0.3.14".into(),
                output_path: Some(".symbol-gate/work/ts.scip".into()),
                claims: vec!["**/*.ts".into()],
                timeout_secs: 900,
                unindexed_files: Default::default(),
                env: vec![("NODE_ENV".into(), "production".into())],
            },
            ExtractorConfig {
                id: "rust".into(),
                language: "rust".into(),
                preset: Some("rust-analyzer".into()),
                protocol: ExtractorProtocol::Scip,
                command: vec!["rust-analyzer".into(), "scip".into(), ".".into()],
                version_command: vec!["rust-analyzer".into(), "--version".into()],
                pinned_version: "rust-analyzer 1.84.0".into(),
                output_path: Some(".symbol-gate/work/rust.scip".into()),
                claims: vec!["**/*.rs".into()],
                timeout_secs: 900,
                unindexed_files: Default::default(),
                env: Vec::new(),
            },
        ],
        symbol_kinds: SymbolKindPolicy {
            included: vec![SymbolKind::Struct, SymbolKind::Package, SymbolKind::Field],
        },
        generated_code: GeneratedCodePolicy::Include,
        labels: vec![
            LabelBinding {
                symbol_key: key("rust::pkg:nmp-query/struct:ReadSource"),
                values: vec!["stable".into(), "public-api".into()],
            },
            LabelBinding {
                symbol_key: key("rust::pkg:nmp-query"),
                values: vec!["core".into()],
            },
        ],
    }
}

const FIXTURE_POLICY_DIGEST: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FIXTURE_SURFACE_DIGEST: &str =
    "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const FIXTURE_PREVIOUS_DIGEST: &str =
    "1111111111111111111111111111111111111111111111111111111111111111";

fn golden_statement() -> ApprovalStatement {
    ApprovalStatement {
        format_version: STATEMENT_FORMAT_VERSION,
        repository_id: "sg-0123456789abcdef0123456789abcdef".into(),
        approval_kind: ApprovalKind::Change,
        policy_sha256: FIXTURE_POLICY_DIGEST.into(),
        surface_sha256: FIXTURE_SURFACE_DIGEST.into(),
        previous_surface_sha256: Some(FIXTURE_PREVIOUS_DIGEST.into()),
        sequence: 7,
        signer_hint: Some("symbol-gate 0.1.0".into()),
    }
}

