//! The declaration a reviewer reads, and the text their key signs.
//!
//! Approval is derived, never recorded: a symbol is approved when a trusted key
//! has signed **exactly** its current declaration. So this module produces the
//! one string that is both displayed and signed, and everything else in the
//! system compares against what it returns.
//!
//! # Why this is rendered here and nowhere else
//!
//! Nothing in the surface stores a declaration. A [`CanonicalNode`] carries a
//! kind, a name, a visibility and a normalized [`Shape`] — the parts, not the
//! text. The text has to be assembled, and it has to be assembled the same way
//! twice: once in the browser, which shows it to the reviewer and asks their
//! extension to sign it, and once in `verify`, which rebuilds it from source and
//! looks for a signature over it.
//!
//! Two implementations of that assembly would be two chances to disagree, and
//! any disagreement makes every signature fail. So there is one implementation,
//! it lives here, and the browser signs a string this function produced rather
//! than one it built for itself.
//!
//! # What is in a declaration, and what is not
//!
//! What a reader sees written: the name, what kind of thing it is, its declared
//! visibility, and everything inside its own declaration — a callable's
//! parameters, an enum's variants, a struct's fields.
//!
//! **Not documentation.** Not the summary, not the extended docs, not examples.
//! That is deliberate and load-bearing: an agent answering a reviewer's question
//! by writing a doc comment must not invalidate a signature. Prose describes a
//! declaration; it is not part of one.
//!
//! # Members
//!
//! A parameter, a variant and a field are not separately approvable. They *are*
//! the declaration that owns them, so they are rendered inside it and changing
//! one invalidates the owner and nothing else. Approving a function covers its
//! parameters; approving a struct covers its fields. Nothing is signed twice.

use crate::surface::Surface;
use crate::symbol::{CanonicalNode, Shape, SymbolKey, SymbolKind, Visibility};

/// Render the declaration of one symbol, looking its members up in `surface`.
///
/// The form every caller should reach for: it derives the members itself, so a
/// caller cannot pass a set that differs from the one `verify` will rebuild.
pub fn declaration_in(surface: &Surface, node: &CanonicalNode) -> String {
    let members = members_of(surface, node);
    declaration(node, &members)
}

/// The declarations that are part of `node`'s own declaration, in written order.
///
/// A parameter belongs to a callable, a variant to an enum-like, a field to a
/// record-like. Anything else is a declaration in its own right and is never
/// folded into its parent.
pub fn members_of<'a>(surface: &'a Surface, node: &CanonicalNode) -> Vec<&'a CanonicalNode> {
    let mut members: Vec<&CanonicalNode> = surface
        .children_of(&node.key)
        .into_iter()
        .filter(|child| hosts_member(node.kind, child.kind))
        .collect();
    // Declaration order, because a signature's order is part of its meaning: two
    // parameters swapped is a different function. `position_within_parent` is
    // present exactly where order is semantically significant, and the key is
    // the tiebreaker everywhere else so the result is total.
    members.sort_by(|a, b| {
        a.position_within_parent
            .cmp(&b.position_within_parent)
            .then_with(|| a.key.as_str().cmp(b.key.as_str()))
    });
    members
}

/// Whether `member` is part of `owner`'s declaration rather than its own.
pub fn hosts_member(owner: SymbolKind, member: SymbolKind) -> bool {
    use SymbolKind::*;
    match member {
        Parameter | TypeParameter | LifetimeParameter => is_callable(owner),
        EnumVariant => matches!(owner, Enum | Union),
        Field => matches!(owner, Struct | Class | Interface | Union),
        _ => false,
    }
}

/// Whether a kind declares parameters.
fn is_callable(kind: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(kind, Function | Method | Constructor | Macro)
}

/// Render the declaration of one symbol from its own node and its members.
///
/// Rendered per language, because a declaration a reviewer does not recognize is
/// a declaration they cannot check. A TypeScript interface shown as `pub trait`
/// would defeat the purpose of showing them the declaration at all.
pub fn declaration(node: &CanonicalNode, members: &[&CanonicalNode]) -> String {
    match node.language.as_str() {
        "rust" => rust(node, members),
        "typescript" | "javascript" | "tsx" | "jsx" => typescript(node, members),
        // An honest fallback rather than a borrowed syntax. A language this
        // build has no renderer for gets its parts named plainly; that is
        // checkable by a reader who knows the language, where Rust syntax over
        // a Python declaration would be actively misleading.
        _ => neutral(node, members),
    }
}

/// The readable path used as the `symbol` tag on an approval event.
///
/// `rust::pkg:fava-nip02/mod:query/struct:ContactList/field:follows` becomes
/// `fava_nip02::ContactList::follows`. Module and unclassified segments are
/// dropped because they are location rather than identity, and a package's
/// hyphens become underscores because that is how the package is named in code.
///
/// Not reversible, and not required to be: nothing derives a key from a path.
/// It exists so a person reading an event, a directory listing, or a CI failure
/// can tell which declaration is meant.
pub fn symbol_path(key: &SymbolKey) -> String {
    let body = key.as_str().split_once("::").map_or(key.as_str(), |(_, rest)| rest);
    let mut segments: Vec<String> = Vec::new();
    for segment in body.split('/') {
        let Some((tag, name)) = segment.split_once(':') else {
            continue;
        };
        // A module is where a declaration lives, not what it is. Two symbols
        // that differ only by module are still distinguished by the package and
        // the type they hang off.
        if tag == "mod" || tag == "other" {
            continue;
        }
        // The disambiguator distinguishes overloads in the canonical key and is
        // noise in a readable path.
        let name = name.split('#').next().unwrap_or(name);
        segments.push(if tag == "pkg" { name.replace('-', "_") } else { name.to_string() });
    }
    segments.join("::")
}

// ---------------------------------------------------------------------------
// Rust
// ---------------------------------------------------------------------------

fn rust(node: &CanonicalNode, members: &[&CanonicalNode]) -> String {
    use SymbolKind::*;
    let vis = if node.visibility == Visibility::Public { "pub " } else { "" };
    let name = &node.name;
    let shape = &node.shape;

    match node.kind {
        Function | Method | Constructor => {
            let mut head = String::new();
            for modifier in &shape.modifiers {
                head.push_str(modifier);
                head.push(' ');
            }
            let params = members
                .iter()
                .filter(|m| m.kind == Parameter)
                .map(|p| match p.shape.declared_type.as_deref() {
                    Some(ty) => format!("{}: {ty}", p.name),
                    None => p.name.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let generics = rust_generics(members);
            let mut out = format!("{vis}{head}fn {name}{generics}({params})");
            if let Some(ret) = &shape.return_type {
                out.push_str(&format!(" -> {ret}"));
            }
            out
        }
        Enum | Union => {
            let keyword = if node.kind == Enum { "enum" } else { "union" };
            let variants: Vec<&&CanonicalNode> =
                members.iter().filter(|m| m.kind == EnumVariant).collect();
            if variants.is_empty() {
                return format!("{vis}{keyword} {name} {{}}");
            }
            let body = variants
                .iter()
                .map(|v| format!("    {}{},", v.name, v.shape.payload.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}{keyword} {name}{} {{\n{body}\n}}", rust_generics(members))
        }
        Struct | Class => {
            let fields: Vec<&&CanonicalNode> = members.iter().filter(|m| m.kind == Field).collect();
            let generics = rust_generics(members);
            if fields.is_empty() {
                // A unit struct is written without a body, and writing `{}`
                // would claim it has one.
                return format!("{vis}struct {name}{generics};");
            }
            let body = fields
                .iter()
                .map(|f| {
                    let fv = if f.visibility == Visibility::Public { "pub " } else { "" };
                    format!(
                        "    {fv}{}: {},",
                        f.name,
                        f.shape.declared_type.as_deref().unwrap_or("_")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}struct {name}{generics} {{\n{body}\n}}")
        }
        Trait | Interface => {
            let generics = rust_generics(members);
            let bounds = &node.shape.bounds;
            if bounds.is_empty() {
                format!("{vis}trait {name}{generics}")
            } else {
                format!("{vis}trait {name}{generics}: {}", bounds.join(" + "))
            }
        }
        TypeAlias => format!(
            "{vis}type {name}{} = {}",
            rust_generics(members),
            shape.declared_type.as_deref().unwrap_or("_")
        ),
        Constant => format!("{vis}const {name}: {}", shape.declared_type.as_deref().unwrap_or("_")),
        Static => format!("{vis}static {name}: {}", shape.declared_type.as_deref().unwrap_or("_")),
        Field | Property => {
            format!("{vis}{name}: {}", shape.declared_type.as_deref().unwrap_or("_"))
        }
        EnumVariant => format!("{name}{}", shape.payload.as_deref().unwrap_or("")),
        Module => format!("{vis}mod {name}"),
        Package => format!("package {name}"),
        Macro => format!("{vis}macro_rules! {name}"),
        _ => neutral(node, members),
    }
}

/// A Rust generic parameter list, or the empty string when there is none.
fn rust_generics(members: &[&CanonicalNode]) -> String {
    use SymbolKind::*;
    let params: Vec<&str> = members
        .iter()
        .filter(|m| matches!(m.kind, TypeParameter | LifetimeParameter))
        .map(|m| m.name.as_str())
        .collect();
    if params.is_empty() {
        String::new()
    } else {
        format!("<{}>", params.join(", "))
    }
}

// ---------------------------------------------------------------------------
// TypeScript
// ---------------------------------------------------------------------------

fn typescript(node: &CanonicalNode, members: &[&CanonicalNode]) -> String {
    use SymbolKind::*;
    // TypeScript's default is public, so only a narrowing is worth writing.
    let vis = match node.visibility {
        Visibility::Private => "private ",
        Visibility::Protected => "protected ",
        _ => "",
    };
    let name = &node.name;
    let shape = &node.shape;

    match node.kind {
        Function | Method | Constructor => {
            let mut head = String::new();
            for modifier in &shape.modifiers {
                head.push_str(modifier);
                head.push(' ');
            }
            let params = members
                .iter()
                .filter(|m| m.kind == Parameter)
                .map(|p| match p.shape.declared_type.as_deref() {
                    Some(ty) => format!("{}: {ty}", p.name),
                    None => p.name.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let keyword = if node.kind == Function { "function " } else { "" };
            let mut out = format!("{vis}{head}{keyword}{name}{}({params})", ts_generics(members));
            if let Some(ret) = &shape.return_type {
                out.push_str(&format!(": {ret}"));
            }
            out
        }
        Interface | Class | Struct => {
            let keyword = if node.kind == Interface { "interface" } else { "class" };
            let fields: Vec<&&CanonicalNode> = members.iter().filter(|m| m.kind == Field).collect();
            let generics = ts_generics(members);
            if fields.is_empty() {
                return format!("{vis}{keyword} {name}{generics} {{}}");
            }
            let body = fields
                .iter()
                .map(|f| {
                    format!("  {}: {};", f.name, f.shape.declared_type.as_deref().unwrap_or("unknown"))
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}{keyword} {name}{generics} {{\n{body}\n}}")
        }
        Enum => {
            let variants: Vec<&&CanonicalNode> =
                members.iter().filter(|m| m.kind == EnumVariant).collect();
            if variants.is_empty() {
                return format!("{vis}enum {name} {{}}");
            }
            let body = variants
                .iter()
                .map(|v| format!("  {},", v.name))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}enum {name} {{\n{body}\n}}")
        }
        TypeAlias => format!(
            "{vis}type {name}{} = {}",
            ts_generics(members),
            shape.declared_type.as_deref().unwrap_or("unknown")
        ),
        Constant => {
            format!("{vis}const {name}: {}", shape.declared_type.as_deref().unwrap_or("unknown"))
        }
        Field | Property => {
            format!("{vis}{name}: {}", shape.declared_type.as_deref().unwrap_or("unknown"))
        }
        EnumVariant => name.clone(),
        Namespace | Module => format!("{vis}namespace {name}"),
        _ => neutral(node, members),
    }
}

/// A TypeScript type parameter list, or the empty string when there is none.
fn ts_generics(members: &[&CanonicalNode]) -> String {
    let params: Vec<&str> = members
        .iter()
        .filter(|m| m.kind == SymbolKind::TypeParameter)
        .map(|m| m.name.as_str())
        .collect();
    if params.is_empty() {
        String::new()
    } else {
        format!("<{}>", params.join(", "))
    }
}

// ---------------------------------------------------------------------------
// Every other language
// ---------------------------------------------------------------------------

/// Name the parts plainly, in no language's syntax.
///
/// A reviewer reading this can still check it against the source they know;
/// what they cannot do is mistake it for a language it is not.
fn neutral(node: &CanonicalNode, members: &[&CanonicalNode]) -> String {
    let mut out = format!("{} {}", node.kind.wire_name(), node.name);
    if let Some(ty) = &node.shape.declared_type {
        out.push_str(&format!(": {ty}"));
    }
    if !members.is_empty() {
        let body = members
            .iter()
            .map(|m| {
                let mut line = format!("    {} {}", m.kind.wire_name(), m.name);
                if let Some(ty) = &m.shape.declared_type {
                    line.push_str(&format!(": {ty}"));
                }
                if let Some(payload) = &m.shape.payload {
                    line.push_str(payload);
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n");
        out.push_str(&format!(" {{\n{body}\n}}"));
    }
    if let Some(ret) = &node.shape.return_type {
        out.push_str(&format!(" -> {ret}"));
    }
    out
}

/// Unused import guard: [`Shape`] is named in this module's documentation.
#[allow(dead_code)]
type ShapeDocLink = Shape;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::NORMALIZATION_VERSION;
    use crate::symbol::{Origin, ShapeForm};

    fn node(
        language: &str,
        key: &str,
        kind: SymbolKind,
        visibility: Visibility,
        shape: Shape,
    ) -> CanonicalNode {
        let key = SymbolKey::new(key);
        let name = key
            .as_str()
            .rsplit('/')
            .next()
            .and_then(|s| s.split_once(':'))
            .map(|(_, n)| n.to_string())
            .unwrap_or_else(|| "x".into());
        CanonicalNode {
            language: language.into(),
            parent_key: key.parent().filter(|p| !p.as_str().ends_with("::")),
            key,
            name,
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility,
            summary: Some("Prose that must never reach a signature.".into()),
            extended_documentation: Some("More prose.".into()),
            doc_links: Vec::new(),
            shape,
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn shape(form: ShapeForm) -> Shape {
        Shape { form, ..Shape::default() }
    }

    fn at(mut node: CanonicalNode, position: u32) -> CanonicalNode {
        node.position_within_parent = Some(position);
        node
    }

    fn surface(nodes: Vec<CanonicalNode>) -> Surface {
        Surface::new(NORMALIZATION_VERSION, nodes)
    }

    // ---- Rust ------------------------------------------------------------

    #[test]
    fn a_rust_function_carries_its_parameters_and_return_type() {
        let f = node(
            "rust",
            "rust::pkg:fava/fn:into_intent",
            SymbolKind::Function,
            Visibility::Private,
            Shape {
                return_type: Some("Result<WriteIntent, PublishError>".into()),
                ..shape(ShapeForm::Callable)
            },
        );
        let author = at(
            node(
                "rust",
                "rust::pkg:fava/fn:into_intent/param:_author",
                SymbolKind::Parameter,
                Visibility::Unspecified,
                Shape {
                    declared_type: Some("Option<PublicKey>".into()),
                    ..shape(ShapeForm::ParameterDecl)
                },
            ),
            0,
        );
        let routing = at(
            node(
                "rust",
                "rust::pkg:fava/fn:into_intent/param:routing",
                SymbolKind::Parameter,
                Visibility::Unspecified,
                Shape {
                    declared_type: Some("WriteRouting".into()),
                    ..shape(ShapeForm::ParameterDecl)
                },
            ),
            1,
        );
        let s = surface(vec![f.clone(), author, routing]);
        assert_eq!(
            declaration_in(&s, &f),
            "fn into_intent(_author: Option<PublicKey>, routing: WriteRouting) \
             -> Result<WriteIntent, PublishError>"
        );
    }

    /// Order is meaning: two parameters swapped is a different function, so the
    /// rendering must follow declared position and not the canonical key.
    #[test]
    fn parameters_render_in_declared_order_not_alphabetical() {
        let f = node(
            "rust",
            "rust::pkg:a/fn:f",
            SymbolKind::Function,
            Visibility::Public,
            shape(ShapeForm::Callable),
        );
        let zeta = at(
            node(
                "rust",
                "rust::pkg:a/fn:f/param:zeta",
                SymbolKind::Parameter,
                Visibility::Unspecified,
                Shape { declared_type: Some("u8".into()), ..shape(ShapeForm::ParameterDecl) },
            ),
            0,
        );
        let alpha = at(
            node(
                "rust",
                "rust::pkg:a/fn:f/param:alpha",
                SymbolKind::Parameter,
                Visibility::Unspecified,
                Shape { declared_type: Some("u8".into()), ..shape(ShapeForm::ParameterDecl) },
            ),
            1,
        );
        let s = surface(vec![f.clone(), alpha, zeta]);
        assert_eq!(declaration_in(&s, &f), "pub fn f(zeta: u8, alpha: u8)");
    }

    #[test]
    fn a_rust_enum_carries_every_variant_and_its_payload() {
        let e = node(
            "rust",
            "rust::pkg:fava/enum:BuildError",
            SymbolKind::Enum,
            Visibility::Public,
            shape(ShapeForm::TypeDecl),
        );
        let a = at(
            node(
                "rust",
                "rust::pkg:fava/enum:BuildError/variant:MissingDeliveryPolicy",
                SymbolKind::EnumVariant,
                Visibility::Public,
                shape(ShapeForm::Variant),
            ),
            0,
        );
        let b = at(
            node(
                "rust",
                "rust::pkg:fava/enum:BuildError/variant:Publication",
                SymbolKind::EnumVariant,
                Visibility::Public,
                Shape { payload: Some("(String)".into()), ..shape(ShapeForm::Variant) },
            ),
            1,
        );
        let s = surface(vec![e.clone(), a, b]);
        assert_eq!(
            declaration_in(&s, &e),
            "pub enum BuildError {\n    MissingDeliveryPolicy,\n    Publication(String),\n}"
        );
    }

    #[test]
    fn a_rust_struct_carries_its_fields_with_their_own_visibility() {
        let st = node(
            "rust",
            "rust::pkg:fava/struct:FavaBuilder",
            SymbolKind::Struct,
            Visibility::Public,
            shape(ShapeForm::TypeDecl),
        );
        let private = at(
            node(
                "rust",
                "rust::pkg:fava/struct:FavaBuilder/field:delivery",
                SymbolKind::Field,
                Visibility::Private,
                Shape {
                    declared_type: Some("Option<Arc<dyn DeliveryPolicy>>".into()),
                    ..shape(ShapeForm::DataMember)
                },
            ),
            0,
        );
        let public = at(
            node(
                "rust",
                "rust::pkg:fava/struct:FavaBuilder/field:name",
                SymbolKind::Field,
                Visibility::Public,
                Shape { declared_type: Some("String".into()), ..shape(ShapeForm::DataMember) },
            ),
            1,
        );
        let s = surface(vec![st.clone(), private, public]);
        assert_eq!(
            declaration_in(&s, &st),
            "pub struct FavaBuilder {\n    delivery: Option<Arc<dyn DeliveryPolicy>>,\n    \
             pub name: String,\n}"
        );
    }

    /// A unit struct has no body, and writing `{}` would claim it has one.
    #[test]
    fn a_rust_struct_with_no_fields_is_a_unit_struct() {
        let st = node(
            "rust",
            "rust::pkg:a/struct:Marker",
            SymbolKind::Struct,
            Visibility::Public,
            shape(ShapeForm::TypeDecl),
        );
        assert_eq!(declaration_in(&surface(vec![st.clone()]), &st), "pub struct Marker;");
    }

    #[test]
    fn rust_traits_constants_and_aliases_render_as_written() {
        let t = node(
            "rust",
            "rust::pkg:a/trait:Signer",
            SymbolKind::Trait,
            Visibility::Public,
            Shape {
                bounds: vec!["Send".into(), "Sync".into()],
                ..shape(ShapeForm::ContractDecl)
            },
        );
        assert_eq!(declaration_in(&surface(vec![t.clone()]), &t), "pub trait Signer: Send + Sync");

        let c = node(
            "rust",
            "rust::pkg:a/const:LIMIT",
            SymbolKind::Constant,
            Visibility::Public,
            Shape { declared_type: Some("usize".into()), ..shape(ShapeForm::DataMember) },
        );
        assert_eq!(declaration_in(&surface(vec![c.clone()]), &c), "pub const LIMIT: usize");

        let a = node(
            "rust",
            "rust::pkg:a/alias:Bytes",
            SymbolKind::TypeAlias,
            Visibility::Public,
            Shape { declared_type: Some("Vec<u8>".into()), ..shape(ShapeForm::TypeDecl) },
        );
        assert_eq!(declaration_in(&surface(vec![a.clone()]), &a), "pub type Bytes = Vec<u8>");
    }

    // ---- the property the whole design rests on --------------------------

    /// Documentation is not part of a declaration.
    ///
    /// An agent answering a reviewer's question writes a doc comment. If that
    /// changed the signed text, every answer would invalidate the signature it
    /// was meant to help earn, and the review loop could never terminate.
    #[test]
    fn documentation_never_reaches_the_declaration() {
        let mut n = node(
            "rust",
            "rust::pkg:a/fn:f",
            SymbolKind::Function,
            Visibility::Public,
            shape(ShapeForm::Callable),
        );
        let before = declaration_in(&surface(vec![n.clone()]), &n);

        n.summary = Some("A completely different explanation.".into());
        n.extended_documentation = Some("# Examples\n\n```\nf();\n```".into());
        n.doc_links = Vec::new();
        let after = declaration_in(&surface(vec![n.clone()]), &n);

        assert_eq!(before, after, "prose reached the signed declaration");
        assert!(!after.contains("Examples"), "{after}");
    }

    /// Rendering is a pure function of the node and its members, so the browser
    /// and `verify` cannot produce different strings for one symbol.
    #[test]
    fn rendering_is_deterministic() {
        let e = node(
            "rust",
            "rust::pkg:a/enum:E",
            SymbolKind::Enum,
            Visibility::Public,
            shape(ShapeForm::TypeDecl),
        );
        let v = at(
            node(
                "rust",
                "rust::pkg:a/enum:E/variant:V",
                SymbolKind::EnumVariant,
                Visibility::Public,
                shape(ShapeForm::Variant),
            ),
            0,
        );
        let s = surface(vec![e.clone(), v]);
        assert_eq!(declaration_in(&s, &e), declaration_in(&s, &e));
    }

    // ---- TypeScript ------------------------------------------------------

    #[test]
    fn typescript_renders_as_typescript_not_as_rust() {
        let i = node(
            "typescript",
            "typescript::pkg:app/iface:Contact",
            SymbolKind::Interface,
            Visibility::Public,
            shape(ShapeForm::ContractDecl),
        );
        let f = at(
            node(
                "typescript",
                "typescript::pkg:app/iface:Contact/field:follows",
                SymbolKind::Field,
                Visibility::Public,
                Shape { declared_type: Some("string[]".into()), ..shape(ShapeForm::DataMember) },
            ),
            0,
        );
        let s = surface(vec![i.clone(), f]);
        let rendered = declaration_in(&s, &i);
        assert_eq!(rendered, "interface Contact {\n  follows: string[];\n}");
        assert!(!rendered.contains("pub "), "{rendered}");
        assert!(!rendered.contains("trait"), "{rendered}");
    }

    #[test]
    fn a_typescript_function_uses_a_colon_for_its_return_type() {
        let f = node(
            "typescript",
            "typescript::pkg:app/fn:load",
            SymbolKind::Function,
            Visibility::Public,
            Shape {
                return_type: Some("Promise<void>".into()),
                modifiers: vec!["async".into()],
                ..shape(ShapeForm::Callable)
            },
        );
        assert_eq!(
            declaration_in(&surface(vec![f.clone()]), &f),
            "async function load(): Promise<void>"
        );
    }

    // ---- every other language --------------------------------------------

    /// A language with no renderer must not borrow another language's syntax.
    #[test]
    fn an_unknown_language_names_its_parts_rather_than_faking_a_syntax() {
        let f = node(
            "python",
            "python::pkg:app/fn:load",
            SymbolKind::Function,
            Visibility::Public,
            Shape { return_type: Some("None".into()), ..shape(ShapeForm::Callable) },
        );
        let rendered = declaration_in(&surface(vec![f.clone()]), &f);
        assert_eq!(rendered, "function load -> None");
        assert!(!rendered.contains("pub "), "{rendered}");
        assert!(!rendered.contains("fn "), "{rendered}");
    }

    // ---- symbol paths ----------------------------------------------------

    #[test]
    fn a_symbol_path_reads_like_the_code_it_names() {
        for (key, expected) in [
            ("rust::pkg:fava/mod:builder/enum:BuildError", "fava::BuildError"),
            (
                "rust::pkg:fava-nip02/mod:query/struct:ContactList/field:follows",
                "fava_nip02::ContactList::follows",
            ),
            ("rust::pkg:fava/struct:FavaBuilder/method:build", "fava::FavaBuilder::build"),
        ] {
            assert_eq!(symbol_path(&SymbolKey::new(key)), expected, "{key}");
        }
    }

    /// An overload's disambiguator identifies it in the canonical key and is
    /// noise in a path meant to be read.
    #[test]
    fn a_symbol_path_drops_the_overload_disambiguator() {
        assert_eq!(
            symbol_path(&SymbolKey::new("typescript::pkg:app/class:C/method:on%231")),
            "app::C::on%231"
        );
        assert_eq!(
            symbol_path(&SymbolKey::new("typescript::pkg:app/class:C/method:on#1")),
            "app::C::on"
        );
    }
}
