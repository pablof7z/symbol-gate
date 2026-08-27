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
    build_statement, ApprovalKind, ApprovalStatement, ApprovedSymbol, STATEMENT_FORMAT_VERSION,
};
use symbol_gate_core::diff::DiffOp;
use symbol_gate_core::canonical::{
    digest_of, normalize_one_line, normalize_text, sha256_hex, to_canonical_bytes,
    to_canonical_indented_bytes, to_canonical_string, NORMALIZATION_VERSION,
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
        extended_documentation: None,
        doc_links: Vec::new(),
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
        include_test_code: false,
        reviewable: Default::default(),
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
        approved: vec![ApprovedSymbol {
            key: SymbolKey::new("rust::mod:core::struct:Widget"),
            name: "Widget".into(),
            kind: SymbolKind::Struct,
            operation: DiffOp::Changed,
            shape: Shape { form: ShapeForm::TypeDecl, ..Shape::default() },
            summary: Some("A widget.".into()),
        }],
    }
}

// ---------------------------------------------------------------------------
// Pinned goldens
// ---------------------------------------------------------------------------

const GOLDEN_NESTED_JSON: &str = "{\"a\":{\"A\":3,\"a\":4,\"\u{10000}\":2,\"\u{ff3a}\":1},\
                                  \"b\":[1,2,{\"a\":null,\"z\":true}],\
                                  \"\u{10000}\":\"linear B\",\"\u{ff3a}\":\"fullwidth Z\"}";
const GOLDEN_NESTED_DIGEST: &str =
    "0544d441874513739a27730940956a292f4fbb4af4a77abf95a561f9d4b1ddd2";

const GOLDEN_ESCAPES_JSON: &str = "\"\\\"\\\\\\u0000\\u0001\\u0002\\u0003\\u0004\\u0005\\u0006\\u0007\\b\\t\\n\\u000b\\f\\r\\u000e\\u000f\\u0010\\u0011\\u0012\\u0013\\u0014\\u0015\\u0016\\u0017\\u0018\\u0019\\u001a\\u001b\\u001c\\u001d\\u001e\\u001f\u{7f}\u{10000}\u{1f512}e\u{301}\"";
const GOLDEN_ESCAPES_DIGEST: &str =
    "1f357411e57105cb018c20b9ffe18e4a41ebf3787a3e5c1e47d993618602f654";

/// The canonical bytes of the whole product's schema. See the module header
/// before touching this literal: changing it invalidates every signature that
/// has ever been produced, everywhere.
const GOLDEN_SURFACE_JSON: &str = r##"{"nodes":[{"key":"rust::pkg:nmp-query","kind":"package","language":"rust","name":"nmp-query","origin":{"kind":"source_authored"},"parent_key":"rust::","shape":{"form":"container"},"summary":"Relay-backed query sources.","visibility":"public"},{"key":"rust::pkg:nmp-query/const:MAX_RELAYS","kind":"constant","language":"rust","name":"MAX_RELAYS","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query","shape":{"declared_type":"usize","default_value":"8","form":"data_member"},"visibility":"private"},{"key":"rust::pkg:nmp-query/enum:Mode","kind":"enum","language":"rust","name":"Mode","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query","shape":{"form":"type_decl"},"summary":"How a read is routed.","visibility":"public"},{"key":"rust::pkg:nmp-query/enum:Mode/variant:Relay","kind":"enum_variant","language":"rust","name":"Relay","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/enum:Mode","position_within_parent":1,"shape":{"form":"variant","payload":"(Arc<Relay>, u32)"},"visibility":"public"},{"key":"rust::pkg:nmp-query/mod:wire","kind":"module","language":"rust","name":"wire","origin":{"generator":"prost-build 0.12.6","kind":"generated"},"parent_key":"rust::pkg:nmp-query","shape":{"form":"container"},"visibility":"public"},{"key":"rust::pkg:nmp-query/struct:ReadSource","kind":"struct","labels":["public-api","stable"],"language":"rust","name":"ReadSource","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query","shape":{"bounds":["Clone","Send"],"form":"type_decl"},"summary":"A source that reads through a relay.","visibility":"public"},{"key":"rust::pkg:nmp-query/struct:ReadSource/field:relay","kind":"field","language":"rust","name":"relay","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/struct:ReadSource","resolved_type_references":[{"role":"declared_type","target":{"kind":"external","moniker":"rust-analyzer alloc::sync::Arc"},"text":"Arc"},{"role":"declared_type","target":{"kind":"unresolved"},"text":"Opaque"},{"role":"declared_type","target":{"kind":"resolved","symbol_key":"rust::pkg:nmp-query/struct:Relay"},"text":"Relay"}],"shape":{"declared_type":"Arc<Relay>","form":"data_member"},"visibility":"module"},{"disambiguator":"0","key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0","kind":"method","language":"rust","name":"read","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/struct:ReadSource","shape":{"form":"callable","modifiers":["async","unsafe"],"return_type":"Result<Bytes>"},"visibility":"public"},{"key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0/lparam:'a","kind":"lifetime_parameter","language":"rust","name":"'a","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0","position_within_parent":0,"shape":{"form":"parameter_decl"},"visibility":"unspecified"},{"key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0/param:limit","kind":"parameter","language":"rust","name":"limit","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0","position_within_parent":1,"shape":{"declared_type":"usize","default_value":"16","form":"parameter_decl"},"visibility":"unspecified"},{"key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0/tparam:T","kind":"type_parameter","language":"rust","name":"T","origin":{"kind":"source_authored"},"parent_key":"rust::pkg:nmp-query/struct:ReadSource/method:read#0","position_within_parent":0,"shape":{"bounds":["'static","Send"],"form":"parameter_decl"},"visibility":"unspecified"}],"normalization_version":1,"schema_version":1}"##;
const GOLDEN_SURFACE_DIGEST: &str =
    "38d90808afb0e40dbaf0c5f22daa3764e1fb90ba96452af62214ca4c53c395d8";

/// The canonical policy projection. Same warning as the surface golden: this
/// digest is bound into every approval statement ever signed.
const GOLDEN_POLICY_JSON: &str = r##"{"exclude":["**/target/**"],"extractors":[{"claims":["**/*.rs"],"command":["rust-analyzer","scip","."],"id":"rust","language":"rust","output_path":".symbol-gate/work/rust.scip","pinned_version":"rust-analyzer 1.84.0","preset":"rust-analyzer","protocol":"scip","timeout_secs":900,"unindexed_files":"fail","version_command":["rust-analyzer","--version"]},{"claims":["**/*.ts"],"command":["scip-typescript","index"],"env":[["NODE_ENV","production"]],"id":"ts","language":"ts","output_path":".symbol-gate/work/ts.scip","pinned_version":"0.3.14","preset":"scip-typescript","protocol":"scip","timeout_secs":900,"unindexed_files":"fail","version_command":["scip-typescript","--version"]}],"format_version":1,"generated_code":"include","include_test_code":false,"labels":[{"symbol_key":"rust::pkg:nmp-query","values":["core"]},{"symbol_key":"rust::pkg:nmp-query/struct:ReadSource","values":["public-api","stable"]}],"normalization_version":1,"repository_id":"sg-0123456789abcdef0123456789abcdef","reviewable":{"exclude_non_public":true,"excluded_kinds":["parameter","enum_variant"]},"roots":["crates","src"],"source_globs":["**/*.rs","**/*.ts"],"symbol_kinds":{"included":["field","package","struct"]}}"##;
const GOLDEN_POLICY_DIGEST: &str =
    "b24eef81ea9d6893431edf0f5c152444c56e677bbcf52f752b3ac77954c6eaca";

/// The exact bytes a private key signs. Same warning again.
const GOLDEN_STATEMENT_JSON: &str = r##"{
  "approval_kind": "change",
  "approved": [
    {
      "key": "rust::mod:core::struct:Widget",
      "kind": "struct",
      "name": "Widget",
      "operation": "changed",
      "shape": {
        "form": "type_decl"
      },
      "summary": "A widget."
    }
  ],
  "format_version": 1,
  "policy_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "previous_surface_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
  "repository_id": "sg-0123456789abcdef0123456789abcdef",
  "sequence": 7,
  "signer_hint": "symbol-gate 0.1.0",
  "surface_sha256": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
}"##;
const GOLDEN_STATEMENT_DIGEST: &str =
    "f81805c94ab0b13d4ef8ea28ea0e116305c0c4c8ed3e7d05eb3dd6a94275c8ab";

const GOLDEN_BASELINE_STATEMENT_JSON: &str = r##"{
  "approval_kind": "baseline",
  "approved": [],
  "format_version": 1,
  "policy_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "repository_id": "sg-abc",
  "sequence": 1,
  "surface_sha256": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
}"##;

// ---------------------------------------------------------------------------
// 1. Member ordering
// ---------------------------------------------------------------------------

#[test]
fn member_names_sort_by_utf16_code_unit_not_by_utf8_bytes() {
    let bmp = "\u{ff3a}";
    let astral = "\u{10000}";

    // The premise: the two orders genuinely disagree on this pair, so passing
    // the golden below cannot be accidental agreement between the two rules.
    assert!(bmp.as_bytes() < astral.as_bytes(), "UTF-8 byte order puts U+FF3A first");
    assert!(
        astral.encode_utf16().collect::<Vec<_>>() < bmp.encode_utf16().collect::<Vec<_>>(),
        "UTF-16 code-unit order puts U+10000 first"
    );

    let rendered = to_canonical_string(&nested_value()).unwrap();
    assert_eq!(rendered, GOLDEN_NESTED_JSON);
    assert_eq!(sha256_hex(rendered.as_bytes()), GOLDEN_NESTED_DIGEST);

    // Spelled out, in case the golden is ever read without the reasoning above.
    let astral_at = rendered.find("\"\u{10000}\":\"linear B\"").unwrap();
    let bmp_at = rendered.find("\"\u{ff3a}\":\"fullwidth Z\"").unwrap();
    assert!(astral_at < bmp_at, "RFC 8785 requires UTF-16 order");
    // Uppercase sorts before lowercase, and nesting is ordered independently.
    assert!(rendered.find("\"A\":3").unwrap() < rendered.find("\"a\":4").unwrap());
}

#[test]
fn arrays_keep_their_order() {
    // Object members are sorted; array elements are data and must not be.
    let value = serde_json::json!({ "x": [3, 1, 2] });
    assert_eq!(to_canonical_string(&value).unwrap(), r#"{"x":[3,1,2]}"#);
}

// ---------------------------------------------------------------------------
// 2. String escaping
// ---------------------------------------------------------------------------

#[test]
fn string_escaping_is_exact() {
    let rendered = to_canonical_string(&serde_json::Value::String(escape_torture())).unwrap();
    assert_eq!(rendered, GOLDEN_ESCAPES_JSON);
    assert_eq!(sha256_hex(rendered.as_bytes()), GOLDEN_ESCAPES_DIGEST);

    // The two mandatory escapes and the five short control escapes.
    assert!(rendered.contains("\\\""));
    assert!(rendered.contains("\\\\"));
    for short in ["\\b", "\\f", "\\n", "\\r", "\\t"] {
        assert!(rendered.contains(short), "missing {short}");
    }
    // Every other C0 control takes the lowercase four-digit \u form, and none
    // of them ever survives as a raw byte.
    for code in [0x00u32, 0x0b, 0x0e, 0x1f] {
        assert!(rendered.contains(&format!("\\u{code:04x}")), "missing \\u{code:04x}");
        assert!(
            !rendered.contains(char::from_u32(code).unwrap()),
            "control U+{code:04X} must never appear raw"
        );
    }
    assert!(!rendered.contains("\\u001F"), "hex escapes must be lowercase");
    // DEL is not a C0 control; RFC 8259 does not require escaping it.
    assert!(rendered.contains('\u{7f}'));
    assert!(!rendered.contains("\\u007f"));
    // Astral characters and emoji are emitted literally, never as surrogate pairs.
    assert!(rendered.contains('\u{10000}'));
    assert!(rendered.contains('\u{1f512}'));
    assert!(!rendered.contains("\\ud800"));
}

#[test]
fn canonical_json_does_not_normalize_text() {
    // Unicode normalization belongs to `normalize_text` at the point source text
    // enters the model. If serialization also normalized, bytes that were signed
    // could differ from bytes re-serialized from the same parsed value.
    let decomposed = "e\u{301}";
    let rendered = to_canonical_string(&serde_json::Value::String(decomposed.into())).unwrap();
    assert_eq!(rendered, "\"e\u{301}\"");
    assert_ne!(rendered, "\"\u{e9}\"");
}

// ---------------------------------------------------------------------------
// 3. Float rejection
// ---------------------------------------------------------------------------

#[test]
fn floats_are_rejected_everywhere_they_can_appear() {
    for value in [
        serde_json::json!(1.5),
        serde_json::json!({ "a": 1.5 }),
        serde_json::json!([0, [1.5]]),
        serde_json::json!({ "a": { "b": [{ "c": -0.5 }] } }),
    ] {
        let err = to_canonical_bytes(&value).expect_err("floats must not be canonicalizable");
        assert_eq!(err.code, ErrorCode::Malformed);
    }

    // Integers of both signednesses stay exact, including the i64/u64 edges.
    assert_eq!(to_canonical_string(&serde_json::json!(i64::MIN)).unwrap(), "-9223372036854775808");
    assert_eq!(to_canonical_string(&serde_json::json!(u64::MAX)).unwrap(), "18446744073709551615");
    assert_eq!(to_canonical_string(&serde_json::json!(0)).unwrap(), "0");
}

// ---------------------------------------------------------------------------
// 4. normalize_text
// ---------------------------------------------------------------------------

#[test]
fn normalize_text_strips_a_bom() {
    assert_eq!(normalize_text("\u{feff}abc"), "abc");
    // Only a leading BOM; an interior U+FEFF is content, not a marker.
    assert_eq!(normalize_text("a\u{feff}b"), "a\u{feff}b");
}

#[test]
fn normalize_text_unifies_line_endings() {
    assert_eq!(normalize_text("a\r\nb\rc\nd"), "a\nb\nc\nd");
    assert_eq!(normalize_text("a\r\n\r\nb"), "a\n\nb");
    assert!(!normalize_text("a\r\nb").contains('\r'));
}

#[test]
fn normalize_text_expands_tabs_and_trims_line_ends() {
    assert_eq!(normalize_text("a\tb"), "a b");
    assert_eq!(normalize_text("a\t\tb"), "a  b");
    assert_eq!(normalize_text("a   \nb\t\nc "), "a\nb\nc");
    // Leading whitespace is indentation and survives; only trailing is noise.
    assert_eq!(normalize_text("  a  "), "  a");
}

#[test]
fn normalize_text_composes_to_nfc() {
    assert_eq!(normalize_text("e\u{301}"), "\u{e9}");
    assert_eq!(normalize_text("e\u{301}").chars().count(), 1);
    // Already-composed text is a fixed point, so normalization is idempotent.
    assert_eq!(normalize_text("\u{e9}"), "\u{e9}");
    let once = normalize_text("\u{feff}A\u{301}\r\n\tb  ");
    assert_eq!(normalize_text(&once), once);
}

#[test]
fn normalize_text_golden() {
    let raw = "\u{feff}Title\r\n\r\n  Body\twith\ttabs   \rtail  ";
    assert_eq!(normalize_text(raw), "Title\n\n  Body with tabs\ntail");
    assert_eq!(
        sha256_hex(normalize_text(raw).as_bytes()),
        sha256_hex(b"Title\n\n  Body with tabs\ntail")
    );
}

// ---------------------------------------------------------------------------
// 5. normalize_one_line
// ---------------------------------------------------------------------------

#[test]
fn normalize_one_line_collapses_wrapping_and_trims() {
    assert_eq!(normalize_one_line("a\n   b\t c  "), "a b c");
    assert_eq!(normalize_one_line("  leading and trailing  "), "leading and trailing");
    assert_eq!(normalize_one_line("a\r\n\r\nb"), "a b");
    assert_eq!(normalize_one_line("\u{feff}e\u{301}\tx"), "\u{e9} x");
    assert_eq!(normalize_one_line("   "), "");
    assert_eq!(normalize_one_line(""), "");
    // Rewrapping a summary in source must not change the surface.
    assert_eq!(
        normalize_one_line("One sentence\nsplit across lines."),
        normalize_one_line("One sentence split across lines.")
    );
}

// ---------------------------------------------------------------------------
// 6. The surface golden
// ---------------------------------------------------------------------------

#[test]
fn golden_surface_bytes_and_digest() {
    let (bytes, digest) = golden_surface().canonicalize().unwrap();
    let rendered = String::from_utf8(bytes.clone()).unwrap();
    assert_eq!(rendered, GOLDEN_SURFACE_JSON);
    assert_eq!(digest, GOLDEN_SURFACE_DIGEST);
    assert_eq!(sha256_hex(&bytes), GOLDEN_SURFACE_DIGEST);
    assert_eq!(golden_surface().digest().unwrap(), GOLDEN_SURFACE_DIGEST);
}

#[test]
fn golden_surface_covers_the_fields_it_claims_to() {
    let rendered = GOLDEN_SURFACE_JSON;
    for expected in [
        "\"kind\":\"package\"",
        "\"kind\":\"struct\"",
        "\"kind\":\"field\"",
        "\"kind\":\"method\"",
        "\"kind\":\"parameter\"",
        "\"kind\":\"type_parameter\"",
        "\"kind\":\"lifetime_parameter\"",
        "\"kind\":\"enum_variant\"",
        "\"kind\":\"constant\"",
        "\"kind\":\"module\"",
        "\"disambiguator\":\"0\"",
        "\"position_within_parent\":1",
        "\"labels\":[\"public-api\",\"stable\"]",
        "\"modifiers\":[\"async\",\"unsafe\"]",
        "\"bounds\":[\"Clone\",\"Send\"]",
        "\"payload\":\"(Arc<Relay>, u32)\"",
        "\"default_value\":\"16\"",
        "\"return_type\":\"Result<Bytes>\"",
        "\"declared_type\":\"Arc<Relay>\"",
        "\"kind\":\"resolved\"",
        "\"kind\":\"external\"",
        "\"kind\":\"unresolved\"",
        "\"kind\":\"generated\"",
        "\"generator\":\"prost-build 0.12.6\"",
        "\"visibility\":\"private\"",
        "\"visibility\":\"module\"",
        "\"visibility\":\"unspecified\"",
    ] {
        assert!(rendered.contains(expected), "surface golden lost {expected}");
    }
}

#[test]
fn absent_optional_members_are_omitted_not_nulled() {
    // A missing summary must stay visibly missing rather than becoming `null`
    // or `""`, which would let an empty summary satisfy a summary requirement.
    let rendered = GOLDEN_SURFACE_JSON;
    assert!(!rendered.contains("null"));
    assert!(!rendered.contains("\"summary\":\"\""));
    let generated_node = rendered
        .split("{\"key\":")
        .find(|chunk| chunk.contains("mod:wire"))
        .unwrap();
    assert!(!generated_node.contains("\"summary\""));
}

#[test]
fn a_surface_survives_a_json_round_trip_byte_for_byte() {
    let (bytes, digest) = golden_surface().canonicalize().unwrap();
    let reparsed: Surface = serde_json::from_slice(&bytes).unwrap();
    let (again, again_digest) = reparsed.canonicalize().unwrap();
    assert_eq!(bytes, again);
    assert_eq!(digest, again_digest);
}

// ---------------------------------------------------------------------------
// 7. Policy and approval statement goldens
// ---------------------------------------------------------------------------

#[test]
fn golden_policy_bytes_and_digest() {
    let policy = golden_policy();
    // `digest` normalizes first, so an unsorted policy hashes as its sorted form.
    assert_eq!(to_canonical_string(&policy.clone().normalized()).unwrap(), GOLDEN_POLICY_JSON);
    assert_eq!(policy.digest().unwrap(), GOLDEN_POLICY_DIGEST);
    assert_eq!(sha256_hex(GOLDEN_POLICY_JSON.as_bytes()), GOLDEN_POLICY_DIGEST);
    // Authoring order must not reach the digest.
    let mut shuffled = golden_policy();
    shuffled.roots.reverse();
    shuffled.extractors.reverse();
    shuffled.labels.reverse();
    shuffled.source_globs.reverse();
    assert_eq!(shuffled.digest().unwrap(), GOLDEN_POLICY_DIGEST);
}

#[test]
fn golden_statement_bytes_and_digest() {
    let bytes = golden_statement().signing_bytes().unwrap();
    assert_eq!(String::from_utf8(bytes.clone()).unwrap(), GOLDEN_STATEMENT_JSON);
    assert_eq!(sha256_hex(&bytes), GOLDEN_STATEMENT_DIGEST);
    // The statement is signed indented, so the minified digest is a different
    // value. Asserting they differ pins which of the two the signature covers.
    assert_ne!(digest_of(&golden_statement()).unwrap(), GOLDEN_STATEMENT_DIGEST);
}

#[test]
fn golden_baseline_statement_omits_its_predecessor() {
    let baseline = build_statement(
        "sg-abc",
        FIXTURE_POLICY_DIGEST,
        FIXTURE_SURFACE_DIGEST,
        None,
        None,
        Vec::new(),
    );
    let bytes = baseline.signing_bytes().unwrap();
    assert_eq!(String::from_utf8(bytes).unwrap(), GOLDEN_BASELINE_STATEMENT_JSON);
    assert_eq!(baseline.approval_kind, ApprovalKind::Baseline);
    assert_eq!(baseline.sequence, 1);
    assert!(!GOLDEN_BASELINE_STATEMENT_JSON.contains("previous_surface_sha256"));
    assert!(!GOLDEN_BASELINE_STATEMENT_JSON.contains("signer_hint"));
}

#[test]
fn a_statement_signs_the_bytes_it_serializes_to() {
    // `signing_bytes` and the stored document must be the same bytes, or the
    // signature would cover something other than what is on disk.
    let statement = golden_statement();
    let signed = statement.signing_bytes().unwrap();
    let stored = to_canonical_indented_bytes(&statement).unwrap();
    assert_eq!(signed, stored);
    assert_eq!(ApprovalStatement::parse(&signed).unwrap(), statement);
}

// ---------------------------------------------------------------------------
// 8. Digest invariance
// ---------------------------------------------------------------------------

#[test]
fn digest_is_invariant_under_literal_member_order() {
    let a = serde_json::json!({ "x": 1, "y": [1, 2], "z": { "p": 1, "q": 2 } });
    let b = serde_json::json!({ "z": { "q": 2, "p": 1 }, "y": [1, 2], "x": 1 });
    assert_eq!(to_canonical_bytes(&a).unwrap(), to_canonical_bytes(&b).unwrap());
    assert_eq!(digest_of(&a).unwrap(), digest_of(&b).unwrap());
}

#[test]
fn digest_is_invariant_under_map_insertion_order() {
    // serde_json runs with `preserve_order`, so a Map iterates in insertion
    // order and the canonical writer's sort is what makes this hold.
    let mut forward = serde_json::Map::new();
    forward.insert("a".into(), serde_json::json!(1));
    forward.insert("m".into(), serde_json::json!(2));
    forward.insert("z".into(), serde_json::json!(3));
    let mut backward = serde_json::Map::new();
    backward.insert("z".into(), serde_json::json!(3));
    backward.insert("m".into(), serde_json::json!(2));
    backward.insert("a".into(), serde_json::json!(1));

    assert_ne!(
        forward.keys().collect::<Vec<_>>(),
        backward.keys().collect::<Vec<_>>(),
        "preserve_order is required for this test to mean anything"
    );
    let forward = serde_json::Value::Object(forward);
    let backward = serde_json::Value::Object(backward);
    assert_eq!(to_canonical_string(&forward).unwrap(), r#"{"a":1,"m":2,"z":3}"#);
    assert_eq!(digest_of(&forward).unwrap(), digest_of(&backward).unwrap());
}

#[test]
fn digest_is_invariant_under_reparse_and_reserialize() {
    for value in [nested_value(), serde_json::json!({ "n": [1, { "b": 2, "a": 3 }] })] {
        let bytes = to_canonical_bytes(&value).unwrap();
        let reparsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(to_canonical_bytes(&reparsed).unwrap(), bytes);
        assert_eq!(digest_of(&reparsed).unwrap(), digest_of(&value).unwrap());
    }

    // Non-canonical input (pretty-printed, reordered) collapses to the same bytes.
    let pretty = serde_json::to_vec_pretty(&nested_value()).unwrap();
    let from_pretty: serde_json::Value = serde_json::from_slice(&pretty).unwrap();
    assert_eq!(digest_of(&from_pretty).unwrap(), GOLDEN_NESTED_DIGEST);
}

#[test]
fn surface_digest_is_invariant_under_node_insertion_order() {
    let mut nodes = golden_surface().nodes;
    let forward = Surface::new(NORMALIZATION_VERSION, nodes.clone());
    nodes.reverse();
    let backward = Surface::new(NORMALIZATION_VERSION, nodes);
    assert_eq!(forward.digest().unwrap(), backward.digest().unwrap());
    assert_eq!(backward.digest().unwrap(), GOLDEN_SURFACE_DIGEST);
}

// ---------------------------------------------------------------------------
// 9. Digest sensitivity
// ---------------------------------------------------------------------------

/// Every mutation below must move the surface digest, or a reviewer's approval
/// would silently carry over to content they never saw.
fn assert_digest_moves(mutate: impl FnOnce(&mut Surface)) -> String {
    let mut surface = golden_surface();
    mutate(&mut surface);
    let digest = surface.digest().unwrap();
    assert_ne!(digest, GOLDEN_SURFACE_DIGEST);
    digest
}

fn node_at<'a>(surface: &'a mut Surface, key: &str) -> &'a mut CanonicalNode {
    surface
        .nodes
        .iter_mut()
        .find(|node| node.key.as_str() == key)
        .expect("fixture node")
}

#[test]
fn a_summary_edit_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query").summary = Some("Relay-backed query source.".into());
    });
    // Including adding one where there was none.
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/mod:wire").summary = Some("Wire types.".into());
    });
    // And removing one.
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query").summary = None;
    });
}

#[test]
fn a_label_edit_moves_the_digest() {
    let added = assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource").labels.push("internal".into());
    });
    let removed = assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource").labels = vec!["stable".into()];
    });
    assert_ne!(added, removed);
    // Reordering the same labels does not, because labels are a sorted set.
    let mut reordered = golden_surface();
    node_at(&mut reordered, "rust::pkg:nmp-query/struct:ReadSource").labels =
        vec!["stable".into(), "public-api".into()];
    let renormalized = Surface::new(NORMALIZATION_VERSION, reordered.nodes);
    assert_eq!(renormalized.digest().unwrap(), GOLDEN_SURFACE_DIGEST);
}

#[test]
fn a_visibility_change_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource").visibility = Visibility::Private;
    });
}

#[test]
fn a_parameter_position_change_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/method:read#0/param:limit")
            .position_within_parent = Some(0);
    });
    // Dropping the ordinal entirely is also a change, not a normalization.
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/method:read#0/param:limit")
            .position_within_parent = None;
    });
}

#[test]
fn a_shape_change_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/field:relay").shape.declared_type =
            Some("Arc<Relay2>".into());
    });
    // A callable carries no parameter count: a parent field derived from its
    // children would reopen the callable every time a parameter was added, which
    // is the redundant parent approval the child-independent design prevents.
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/method:read#0").shape.return_type =
            Some("Result<Vec<u8>>".into());
    });
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/method:read#0").shape.modifiers =
            vec!["async".into()];
    });
}

#[test]
fn an_origin_change_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/mod:wire").origin = Origin::SourceAuthored;
    });
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/mod:wire").origin =
            Origin::Generated { generator: Some("prost-build 0.13.0".into()) };
    });
}

#[test]
fn a_schema_version_bump_moves_the_digest() {
    assert_digest_moves(|s| s.schema_version += 1);
}

#[test]
fn a_normalization_version_bump_moves_the_digest() {
    assert_digest_moves(|s| s.normalization_version += 1);
}

#[test]
fn a_type_reference_change_moves_the_digest() {
    assert_digest_moves(|s| {
        node_at(s, "rust::pkg:nmp-query/struct:ReadSource/field:relay")
            .resolved_type_references
            .pop();
    });
    // Resolution class is part of the content: the same text resolving somewhere
    // else is a change a reviewer must see.
    assert_digest_moves(|s| {
        let node = node_at(s, "rust::pkg:nmp-query/struct:ReadSource/field:relay");
        node.resolved_type_references[2].target = TypeRefTarget::Unresolved;
    });
}

#[test]
fn a_policy_change_moves_the_policy_digest() {
    let mut policy = golden_policy();
    policy.generated_code = GeneratedCodePolicy::Require;
    assert_ne!(policy.digest().unwrap(), GOLDEN_POLICY_DIGEST);

    let mut policy = golden_policy();
    policy.extractors[0].pinned_version = "0.3.15".into();
    assert_ne!(policy.digest().unwrap(), GOLDEN_POLICY_DIGEST);

    let mut policy = golden_policy();
    policy.symbol_kinds.included.push(SymbolKind::Method);
    assert_ne!(policy.digest().unwrap(), GOLDEN_POLICY_DIGEST);

    let mut policy = golden_policy();
    policy.normalization_version += 1;
    assert_ne!(policy.digest().unwrap(), GOLDEN_POLICY_DIGEST);
}

#[test]
fn a_statement_change_moves_the_statement_bytes() {
    let mut statement = golden_statement();
    statement.sequence += 1;
    assert_ne!(statement.signing_bytes().unwrap(), GOLDEN_STATEMENT_JSON.as_bytes());

    let mut statement = golden_statement();
    statement.surface_sha256 = FIXTURE_PREVIOUS_DIGEST.into();
    assert_ne!(statement.signing_bytes().unwrap(), GOLDEN_STATEMENT_JSON.as_bytes());

    // The signer hint carries no authority, but it is inside the signed bytes,
    // so it cannot be edited after signing either.
    let mut statement = golden_statement();
    statement.signer_hint = Some("someone else".into());
    assert_ne!(statement.signing_bytes().unwrap(), GOLDEN_STATEMENT_JSON.as_bytes());
}
