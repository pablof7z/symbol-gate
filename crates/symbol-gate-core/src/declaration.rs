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
/// A parameter belongs to a callable, a variant to an enum-like, a field or
/// property to a record-like, a generic parameter to whatever declares it.
/// Anything else is a declaration in its own right and is never folded in.
///
/// **Transitive.** A record variant's fields are members of the variant, and the
/// variant is a member of its enum, so the fields have to reach the enum's text
/// — otherwise they would be neither in a declaration nor separately signable,
/// which is a name nobody ever approves. Renderers group the result by
/// `parent_key`; the depth is at most two in every language modelled here.
pub fn members_of<'a>(surface: &'a Surface, node: &CanonicalNode) -> Vec<&'a CanonicalNode> {
    let mut members: Vec<&CanonicalNode> = Vec::new();
    collect_members(surface, node, &mut members);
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

fn collect_members<'a>(
    surface: &'a Surface,
    node: &CanonicalNode,
    out: &mut Vec<&'a CanonicalNode>,
) {
    for child in surface.children_of(&node.key) {
        if !hosts_member(node.kind, child.kind) {
            continue;
        }
        out.push(child);
        collect_members(surface, child, out);
    }
}

/// The members of `members` whose parent is `owner`.
///
/// `members_of` is transitive, so a renderer that wants "this enum's variants"
/// rather than "everything folded into this enum" filters by parent.
fn direct<'a>(members: &[&'a CanonicalNode], owner: &SymbolKey) -> Vec<&'a CanonicalNode> {
    members
        .iter()
        .filter(|m| m.parent_key.as_ref() == Some(owner))
        .copied()
        .collect()
}

/// Whether `member` is part of `owner`'s declaration rather than its own.
///
/// One rule, and it is the rule the whole design turns on: **anything that
/// appears inside another symbol's rendered declaration folds into it and is
/// never separately signable.** A reviewer who approves
/// `pub fn route(relay: RelayUrl)` has approved `relay`; asking for a second
/// signature over the parameter would be offering one change for approval
/// twice, and would allow the meaningless state where the callable is approved
/// and its own parameter is not.
///
/// The converse matters as much. A member folded in here **must** actually be
/// rendered by the language's renderer, or the reviewer signs a declaration
/// that does not mention something they are being asked to vouch for.
/// `e2e_languages.rs` asserts both directions against real indexer output.
pub fn hosts_member(owner: SymbolKind, member: SymbolKind) -> bool {
    use SymbolKind::*;
    match member {
        // A signature's parameters, and the generics that scope them.
        Parameter => is_callable(owner),
        // Generics belong to whatever declares them: `fn f<T>` and `struct S<T>`
        // both write `T` inside their own declaration.
        TypeParameter | LifetimeParameter => is_callable(owner) || declares_generics(owner),
        EnumVariant => matches!(owner, Enum | Union),
        // `Property` is TypeScript's word for `Field`. Naming only one of them
        // here is what made every TypeScript class render as empty braces.
        //
        // A variant's own fields fold into the variant — and the variant folds
        // into its enum — so a record variant's fields reach the enum's text
        // through two hops rather than being orphaned into symbols of their own.
        Field | Property => matches!(owner, Struct | Class | Interface | Union | EnumVariant),
        _ => false,
    }
}

/// Whether a kind declares parameters.
fn is_callable(kind: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(kind, Function | Method | Constructor | Macro)
}

/// Whether a kind can carry generic parameters of its own.
fn declares_generics(kind: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(kind, Struct | Class | Interface | Union | Enum | Trait | TypeAlias)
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
/// `fava_nip02::query::ContactList::follows`: every segment of the key except
/// the language prefix, with a package's hyphens turned into underscores
/// because that is how the package is named in code.
///
/// # Every segment, because the path is an identity
///
/// An approval event is filed under this path, and `verify` finds an approval
/// by looking events up by it. So two declarations that share a path are the
/// same declaration as far as approval is concerned — and if their rendered text
/// also matches, signing one approves the other.
///
/// This function used to drop `mod:` and `other:` segments, on the reasoning
/// that a module is where a declaration lives rather than what it is. That is
/// true of a *location* and false of an *identity*: `p::a::helper` and
/// `p::b::helper` are two functions, both `pub fn helper()`, and dropping the
/// module made signing either one approve the other. It also made moving a
/// public type between modules completely invisible — same path, same text, so
/// the old signature still matched. Both are proven in
/// `tests/symbol_path_collision.rs`.
///
/// # It is the declaration site, not an import path
///
/// A type declared in a private module and re-exported at the crate root keeps
/// its declaration path: `fava::builder::FavaBuilder`, not `fava::FavaBuilder`.
/// The path names where the declaration is written, which is what a signature is
/// about; an import route is a different fact and one that can change without
/// the declaration changing at all.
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
        // The disambiguator stays: overloads are two declarations and must be
        // two symbols. It is the `#` form the key uses, unescaped below.
        let name = unescape_segment(name);
        segments.push(if tag == "pkg" { name.replace('-', "_") } else { name });
    }
    segments.join("::")
}

/// Undo the key grammar's percent-escaping, for readability.
///
/// `@nmp%2Fquery` reads as `@nmp/query`, which is what a JavaScript developer
/// calls that package. Injective across keys, so it cannot merge two symbols: a
/// name containing a literal `/` is escaped to `%2F` in the key and a name
/// containing a literal `%2F` is escaped to `%252F`, so the two decode apart.
fn unescape_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let hex: String = chars.clone().take(2).collect();
        match hex.as_str() {
            "2F" => out.push('/'),
            "23" => out.push('#'),
            "3A" => out.push(':'),
            "25" => out.push('%'),
            // Not one of the four the grammar produces: leave it alone rather
            // than guessing, so an unexpected sequence stays visible.
            _ => {
                out.push('%');
                continue;
            }
        }
        chars.next();
        chars.next();
    }
    out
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
            let generics = rust_generics(members, &node.key);
            let mut out = format!("{vis}{head}fn {name}{generics}({params})");
            if let Some(ret) = &shape.return_type {
                out.push_str(&format!(" -> {ret}"));
            }
            out
        }
        Enum | Union => {
            let keyword = if node.kind == Enum { "enum" } else { "union" };
            let variants = direct(members, &node.key);
            let variants: Vec<&&CanonicalNode> =
                variants.iter().filter(|m| m.kind == EnumVariant).collect();
            if variants.is_empty() {
                return format!("{vis}{keyword} {name} {{}}");
            }
            let body = variants
                .iter()
                .map(|v| format!("    {},", rust_variant(v, members)))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}{keyword} {name}{} {{\n{body}\n}}", rust_generics(members, &node.key))
        }
        Struct | Class => {
            let fields = rust_fields(&direct(members, &node.key));
            let generics = rust_generics(members, &node.key);
            if fields.is_empty() {
                // A unit struct is written without a body, and writing `{}`
                // would claim it has one.
                return format!("{vis}struct {name}{generics};");
            }
            format!("{vis}struct {name}{generics} {{\n{}\n}}", fields.join("\n"))
        }
        Trait | Interface => {
            let generics = rust_generics(members, &node.key);
            let bounds = &node.shape.bounds;
            if bounds.is_empty() {
                format!("{vis}trait {name}{generics}")
            } else {
                format!("{vis}trait {name}{generics}: {}", bounds.join(" + "))
            }
        }
        TypeAlias => format!(
            "{vis}type {name}{} = {}",
            rust_generics(members, &node.key),
            shape.declared_type.as_deref().unwrap_or("_")
        ),
        Constant => format!("{vis}const {name}: {}", shape.declared_type.as_deref().unwrap_or("_")),
        Static => format!("{vis}static {name}: {}", shape.declared_type.as_deref().unwrap_or("_")),
        Field | Property => {
            format!("{vis}{name}: {}", shape.declared_type.as_deref().unwrap_or("_"))
        }
        EnumVariant => rust_variant(node, members),
        Module => format!("{vis}mod {name}"),
        Package => format!("package {name}"),
        Macro => format!("{vis}macro_rules! {name}"),
        _ => neutral(node, members),
    }
}

/// A Rust generic parameter list, or the empty string when there is none.
///
/// `owner` narrows to the generics this declaration writes itself: a method's
/// own `<T>` and not the `<T>` its enclosing type declared, which is written
/// where that type is.
fn rust_generics(members: &[&CanonicalNode], owner: &SymbolKey) -> String {
    use SymbolKind::*;
    let params: Vec<&str> = direct(members, owner)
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

/// One Rust enum variant: its name, plus whichever body form it has.
///
/// A tuple variant carries its types in `payload`. A record variant carries
/// named fields as members of the variant, which have to appear here or they
/// appear nowhere: they are folded in, so they are not separately signable.
fn rust_variant(variant: &CanonicalNode, members: &[&CanonicalNode]) -> String {
    use SymbolKind::*;
    let fields: Vec<String> = direct(members, &variant.key)
        .iter()
        .filter(|m| matches!(m.kind, Field | Property))
        // No `pub`: a variant's fields are exactly as public as the enum, and
        // writing a keyword Rust does not accept there would make the
        // declaration something a reviewer cannot check against the source.
        .map(|f| format!("{}: {}", f.name, f.shape.declared_type.as_deref().unwrap_or("_")))
        .collect();
    if !fields.is_empty() {
        return format!("{} {{ {} }}", variant.name, fields.join(", "));
    }
    format!("{}{}", variant.name, variant.shape.payload.as_deref().unwrap_or(""))
}

/// Rust record fields, one indented line each.
fn rust_fields(members: &[&CanonicalNode]) -> Vec<String> {
    use SymbolKind::*;
    members
        .iter()
        .filter(|m| matches!(m.kind, Field | Property))
        .map(|f| {
            let fv = if f.visibility == Visibility::Public { "pub " } else { "" };
            format!("    {fv}{}: {},", f.name, f.shape.declared_type.as_deref().unwrap_or("_"))
        })
        .collect()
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
            let mut out =
                format!("{vis}{head}{keyword}{name}{}({params})", ts_generics(members, &node.key));
            if let Some(ret) = &shape.return_type {
                out.push_str(&format!(": {ret}"));
            }
            out
        }
        Interface | Class | Struct => {
            let keyword = if node.kind == Interface { "interface" } else { "class" };
            // `Property` is what scip-typescript reports for a class member;
            // filtering on `Field` alone rendered every class as `{}`.
            let own = direct(members, &node.key);
            let fields: Vec<&&CanonicalNode> =
                own.iter().filter(|m| matches!(m.kind, Field | Property)).collect();
            let generics = ts_generics(members, &node.key);
            if fields.is_empty() {
                return format!("{vis}{keyword} {name}{generics} {{}}");
            }
            let body = fields
                .iter()
                .map(|f| {
                    let fv = match f.visibility {
                        Visibility::Private => "private ",
                        Visibility::Protected => "protected ",
                        _ => "",
                    };
                    format!(
                        "  {fv}{}: {};",
                        f.name,
                        f.shape.declared_type.as_deref().unwrap_or("unknown")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("{vis}{keyword} {name}{generics} {{\n{body}\n}}")
        }
        Enum => {
            let own = direct(members, &node.key);
            let variants: Vec<&&CanonicalNode> =
                own.iter().filter(|m| m.kind == EnumVariant).collect();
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
            ts_generics(members, &node.key),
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
///
/// `owner` narrows to the generics this declaration writes itself.
fn ts_generics(members: &[&CanonicalNode], owner: &SymbolKey) -> String {
    let params: Vec<&str> = direct(members, owner)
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
            ("rust::pkg:fava/mod:builder/enum:BuildError", "fava::builder::BuildError"),
            (
                "rust::pkg:fava-nip02/mod:query/struct:ContactList/field:follows",
                "fava_nip02::query::ContactList::follows",
            ),
            ("rust::pkg:fava/struct:FavaBuilder/method:build", "fava::FavaBuilder::build"),
        ] {
            assert_eq!(symbol_path(&SymbolKey::new(key)), expected, "{key}");
        }
    }

    /// The path names the declaration site, not the import route.
    ///
    /// `BuildError` is declared in a private `mod builder` and `pub use`d at
    /// the crate root, so Rust code writes `fava::BuildError`. The path is
    /// `fava::builder::BuildError`, because that is where the declaration a
    /// signature covers is written — and an import route can change without the
    /// declaration changing at all.
    #[test]
    fn a_symbol_path_names_the_declaration_site_not_the_import() {
        assert_eq!(
            symbol_path(&SymbolKey::new("rust::pkg:fava/mod:builder/enum:BuildError")),
            "fava::builder::BuildError"
        );
    }

    /// Every segment of the key survives, because the path is an identity.
    ///
    /// Dropping module segments made `p::a::helper` and `p::b::helper` one
    /// symbol, so signing either approved both. See
    /// `tests/symbol_path_collision.rs`.
    #[test]
    fn two_declarations_that_differ_only_by_module_get_different_paths() {
        let a = symbol_path(&SymbolKey::new("rust::pkg:p/mod:a/fn:helper"));
        let b = symbol_path(&SymbolKey::new("rust::pkg:p/mod:b/fn:helper"));
        assert_eq!(a, "p::a::helper");
        assert_eq!(b, "p::b::helper");
        assert_ne!(a, b);
    }

    /// An impl for a foreign type keeps the type that distinguishes it.
    ///
    /// Seven impls of one trait for seven foreign types are seven declarations.
    /// The `other:` segment is the only thing telling them apart, and dropping
    /// it collapsed all seven into one symbol.
    #[test]
    fn impls_for_foreign_types_stay_distinct() {
        // The grammar escapes only `/ # : %`, so `&`, `'` and brackets are literal.
        let paths: Vec<String> = ["other:&'a Vec", "other:PublicKey", "other:[PublicKey; N]"]
            .iter()
            .map(|seg| {
                symbol_path(&SymbolKey::new(format!(
                    "rust::pkg:fava-nip02/mod:query/{seg}/method:into_contact_authors"
                )))
            })
            .collect();
        assert_eq!(
            paths,
            vec![
                "fava_nip02::query::&'a Vec::into_contact_authors",
                "fava_nip02::query::PublicKey::into_contact_authors",
                "fava_nip02::query::[PublicKey; N]::into_contact_authors",
            ]
        );
    }

    /// An overload's disambiguator identifies it, so it stays.
    ///
    /// Two overloads are two declarations. Dropping the disambiguator made them
    /// one symbol, which is the same defect as dropping the module.
    #[test]
    fn a_symbol_path_keeps_the_overload_disambiguator() {
        assert_eq!(
            symbol_path(&SymbolKey::new("typescript::pkg:app/class:C/method:on#1")),
            "app::C::on#1"
        );
        assert_ne!(
            symbol_path(&SymbolKey::new("typescript::pkg:app/class:C/method:on#1")),
            symbol_path(&SymbolKey::new("typescript::pkg:app/class:C/method:on#2")),
        );
    }

    /// The key's escaping is undone, so a scoped package reads as one.
    ///
    /// Injective: a name containing a literal `/` escapes to `%2F` and decodes
    /// back to `/`, while a name containing a literal `%2F` escapes to `%252F`
    /// and decodes to `%2F`. The two never meet.
    #[test]
    fn a_symbol_path_reads_an_escaped_name_as_the_name() {
        assert_eq!(
            symbol_path(&SymbolKey::new("typescript::pkg:@nmp%2Fquery/class:ReadRequest")),
            "@nmp/query::ReadRequest"
        );
        assert_ne!(
            symbol_path(&SymbolKey::new("typescript::pkg:a%2Fb")),
            symbol_path(&SymbolKey::new("typescript::pkg:a%252Fb")),
        );
    }
}
