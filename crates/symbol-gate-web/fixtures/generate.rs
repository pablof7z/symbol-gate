//! Generator for `large-surface.json`, the performance fixture (tasks.md 11.7).
//!
//! Standalone and dependency-free on purpose: the committed output is what
//! Vitest and Playwright load, so regenerating it must never need the crate to
//! compile or a package manager to run.
//!
//! ```text
//! rustc -O --edition 2021 crates/symbol-gate-web/fixtures/generate.rs -o /tmp/sg-generate
//! /tmp/sg-generate crates/symbol-gate-web/fixtures/large-surface.json
//! gzip -9 -n -f -k crates/symbol-gate-web/fixtures/large-surface.json
//! ```
//!
//! Every choice is driven by one seeded xorshift, so the output is byte-identical
//! on every machine and every run. Nothing here reads the clock, the environment,
//! or the filesystem.

use std::collections::HashSet;
use std::fmt::Write as _;

/// Stop growing the surface once it has at least this many symbols.
const TARGET_NODES: usize = 40_000;
/// One node in this many becomes a review item, outside removed subtrees.
const ITEM_EVERY: u64 = 15;
const SEED: u64 = 0x5359_4d42_4f4c_4741;

// ---------------------------------------------------------------------------
// Deterministic pseudo-randomness
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.pick(hi - lo + 1)
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.next() % n == 0
    }
    fn choose<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.pick(xs.len())]
    }
}

// ---------------------------------------------------------------------------
// SHA-256, so note paths and digests match what the core would compute
// ---------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
    0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
    0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
    0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
    0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
    0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
    0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

fn sha256_hex(input: &str) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = input.as_bytes().to_vec();
    let bit_len = (message.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d) = (h[0], h[1], h[2], h[3]);
        let (mut e, mut f, mut g, mut hh) = (h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(out, "{word:08x}");
    }
    out
}

// ---------------------------------------------------------------------------
// Symbol keys — `symbol_gate_core::symbol::SymbolKey`
// ---------------------------------------------------------------------------

fn tag(kind: &str) -> &'static str {
    match kind {
        "repository" => "repo",
        "package" => "pkg",
        "module" => "mod",
        "namespace" => "ns",
        "struct" => "struct",
        "class" => "class",
        "enum" => "enum",
        "union" => "union",
        "interface" => "iface",
        "trait" => "trait",
        "type_alias" => "alias",
        "function" => "fn",
        "method" => "method",
        "constructor" => "ctor",
        "field" => "field",
        "property" => "prop",
        "constant" => "const",
        "static" => "static",
        "enum_variant" => "variant",
        "parameter" => "param",
        "type_parameter" => "tparam",
        "lifetime_parameter" => "lparam",
        "macro" => "macro",
        "local" => "local",
        "other" => "other",
        other => panic!("unknown kind {other}"),
    }
}

fn shape_form(kind: &str) -> &'static str {
    match kind {
        "repository" | "package" | "module" | "namespace" => "container",
        "struct" | "class" | "enum" | "union" | "type_alias" => "type_decl",
        "interface" | "trait" => "contract_decl",
        "function" | "method" | "constructor" => "callable",
        "field" | "property" | "constant" | "static" => "data_member",
        "enum_variant" => "variant",
        "parameter" | "type_parameter" | "lifetime_parameter" => "parameter_decl",
        "macro" => "macro_decl",
        _ => "unclassified",
    }
}

fn escape_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '/' => out.push_str("%2F"),
            '#' => out.push_str("%23"),
            ':' => out.push_str("%3A"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    out
}

fn child_key(parent: &str, kind: &str, name: &str) -> String {
    let mut out = String::with_capacity(parent.len() + name.len() + 12);
    out.push_str(parent);
    if !out.ends_with("::") {
        out.push('/');
    }
    out.push_str(tag(kind));
    out.push(':');
    out.push_str(&escape_segment(name));
    out
}

fn note_path(key: &str) -> String {
    format!(".symbol-gate/notes/{}.md", &sha256_hex(key)[..32])
}

// ---------------------------------------------------------------------------
// Vocabulary
// ---------------------------------------------------------------------------

const DOMAINS: [&str; 20] = [
    "relay", "group", "query", "cursor", "policy", "ledger", "index", "signer", "transport",
    "cache", "stream", "digest", "packet", "session", "router", "budget", "retry", "batch",
    "filter", "subscription",
];
const QUALIFIERS: [&str; 10] = [
    "core", "wire", "store", "plan", "view", "codec", "guard", "limit", "meta", "sync",
];
const TYPE_SUFFIX: [&str; 13] = [
    "Id", "Set", "Ref", "Handle", "Config", "Error", "Kind", "Entry", "Page", "Budget",
    "Descriptor", "Request", "State",
];
const VERBS: [&str; 14] = [
    "plan", "route", "encode", "decode", "resolve", "advance", "reconcile", "publish",
    "subscribe", "prune", "flush", "seal", "verify", "expand",
];
const MEMBERS: [&str; 20] = [
    "host", "secure", "limit", "offset", "kind", "author", "created_at", "relays", "budget",
    "cursor", "digest", "attempts", "deadline_ms", "page_size", "origin", "payload", "scope",
    "sequence", "tag", "window",
];
const SCALARS: [&str; 10] = [
    "u32", "u64", "usize", "bool", "String", "&'static str", "i64", "f32", "Vec<u8>", "char",
];
const LABELS: [&str; 5] = ["groups", "publish", "relay", "wire", "internal"];
const VISIBILITIES: [&str; 4] = ["public", "package", "module", "private"];

fn camel(domain: &str, qualifier: &str, suffix: &str) -> String {
    let up = |s: &str| {
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    };
    format!("{}{}{}", up(domain), up(qualifier), suffix)
}

// ---------------------------------------------------------------------------
// Nodes and items
// ---------------------------------------------------------------------------

enum Target {
    Resolved(String),
    External(&'static str),
    Unresolved,
}

struct TypeRef {
    role: &'static str,
    text: String,
    target: Target,
}

struct Item {
    operation: &'static str,
    decision: &'static str,
    missing_summary: bool,
    changes: Vec<(&'static str, Option<String>, Option<String>)>,
    feedback: Option<&'static str>,
    carried: Vec<&'static str>,
}

struct Node {
    key: String,
    parent_key: Option<String>,
    name: String,
    kind: &'static str,
    visibility: &'static str,
    summary: Option<String>,
    declared_type: Option<String>,
    return_type: Option<String>,
    payload: Option<String>,
    arity: Option<u32>,
    modifiers: Vec<&'static str>,
    bounds: Vec<&'static str>,
    refs: Vec<TypeRef>,
    labels: Vec<&'static str>,
    generated: bool,
    presence: &'static str,
    item: Option<Item>,
}

const FEEDBACK: [&str; 5] = [
    "Add examples to illustrate this further.",
    "Explain why this needs to exist instead of using an existing concept.",
    "This distinction looks unnecessary. Can these concepts be combined?",
    "Explain how this differs from the closest existing concept.",
    "Find a name that makes the role obvious without this extra terminology.",
];

struct Gen {
    rng: Rng,
    nodes: Vec<Node>,
    /// Every key emitted so far: canonical identity must be unique.
    keys: HashSet<String>,
    /// Type keys already emitted in the current package, for resolved references.
    package_types: Vec<String>,
}

impl Gen {
    fn new() -> Gen {
        Gen {
            rng: Rng(SEED),
            nodes: Vec::with_capacity(TARGET_NODES + 4096),
            keys: HashSet::with_capacity(TARGET_NODES + 4096),
            package_types: Vec::new(),
        }
    }

    fn unique(&mut self, used: &mut HashSet<String>, candidate: String) -> String {
        if used.insert(candidate.clone()) {
            return candidate;
        }
        let mut n = 2;
        loop {
            let next = format!("{candidate}_{n}");
            if used.insert(next.clone()) {
                return next;
            }
            n += 1;
        }
    }

    /// Decide whether this symbol is review work, and what kind.
    fn item_for(&mut self, kind: &str, removed: bool, has_summary: bool) -> Option<Item> {
        let operation = if removed {
            "removed"
        } else if !self.rng.one_in(ITEM_EVERY) {
            return None;
        } else if self.rng.one_in(4) {
            "changed"
        } else {
            "added"
        };

        let roll = self.rng.pick(10);
        let decision = if roll < 7 {
            "pending"
        } else if roll < 9 {
            "approved"
        } else {
            "feedback_requested"
        };
        let feedback = if decision == "feedback_requested" {
            Some(*self.rng.choose(&FEEDBACK))
        } else {
            None
        };
        let carried = if self.rng.one_in(30) {
            vec![*self.rng.choose(&FEEDBACK)]
        } else {
            Vec::new()
        };

        // A new context-bearing symbol occasionally lands without the one-line
        // summary its kind owes, which blocks approval without hiding the row.
        let missing_summary = operation == "added"
            && matches!(
                kind,
                "package" | "module" | "struct" | "enum" | "union" | "trait" | "type_alias"
            )
            && (!has_summary || self.rng.one_in(40));

        let mut changes = Vec::new();
        if operation == "changed" {
            let mut fields: Vec<&'static str> = Vec::new();
            let pool: [&'static str; 8] = [
                "visibility",
                "summary",
                "shape.declared_type",
                "shape.return_type",
                "shape.payload",
                "shape.arity",
                "shape.modifiers",
                "labels",
            ];
            let count = self.rng.range(1, 4);
            for _ in 0..count {
                let f = *self.rng.choose(&pool);
                if !fields.contains(&f) {
                    fields.push(f);
                }
            }
            fields.sort_unstable();
            for f in fields {
                let (before, after) = match f {
                    "visibility" => (Some("private".to_string()), Some("public".to_string())),
                    "summary" => (
                        Some("Older wording for this symbol.".to_string()),
                        Some("Newer wording for this symbol.".to_string()),
                    ),
                    "shape.declared_type" => {
                        let t = self.rng.choose(&SCALARS).to_string();
                        (Some(t.clone()), Some(format!("Option<{t}>")))
                    }
                    "shape.return_type" => {
                        let t = self.rng.choose(&SCALARS).to_string();
                        (Some("()".to_string()), Some(t))
                    }
                    "shape.payload" => (None, Some(self.rng.choose(&SCALARS).to_string())),
                    "shape.arity" => (Some("2".to_string()), Some("3".to_string())),
                    "shape.modifiers" => (None, Some("async".to_string())),
                    "labels" => (None, Some(self.rng.choose(&LABELS).to_string())),
                    _ => unreachable!(),
                };
                changes.push((f, before, after));
            }
        }

        Some(Item { operation, decision, missing_summary, changes, feedback, carried })
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        parent: &str,
        kind: &'static str,
        name: String,
        summary: Option<String>,
        removed: bool,
    ) -> String {
        // Two siblings may draw the same word pair; canonical identity must
        // still be unique, so the later one takes a suffixed name.
        let mut name = name;
        let mut key = child_key(parent, kind, &name);
        let mut attempt = 2;
        while !self.keys.insert(key.clone()) {
            name = format!("{}_{attempt}", name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('_'));
            key = child_key(parent, kind, &name);
            attempt += 1;
        }
        let item = self.item_for(kind, removed, summary.is_some());
        let summary = match &item {
            Some(i) if i.missing_summary => None,
            _ => summary,
        };
        let visibility = if matches!(kind, "parameter" | "type_parameter" | "lifetime_parameter") {
            "unspecified"
        } else if self.rng.one_in(6) {
            *self.rng.choose(&VISIBILITIES)
        } else {
            "public"
        };
        let mut labels: Vec<&'static str> = Vec::new();
        if self.rng.one_in(25) {
            labels.push(*self.rng.choose(&LABELS));
            if self.rng.one_in(4) {
                let extra = *self.rng.choose(&LABELS);
                if !labels.contains(&extra) {
                    labels.push(extra);
                }
            }
            labels.sort_unstable();
        }
        self.nodes.push(Node {
            key: key.clone(),
            parent_key: Some(parent.to_string()),
            name,
            kind,
            visibility,
            summary,
            declared_type: None,
            return_type: None,
            payload: None,
            arity: None,
            modifiers: Vec::new(),
            bounds: Vec::new(),
            refs: Vec::new(),
            labels,
            generated: self.rng.one_in(200),
            presence: if removed { "removed" } else { "current" },
            item,
        });
        key
    }

    fn last(&mut self) -> &mut Node {
        self.nodes.last_mut().expect("a node was just pushed")
    }

    /// One resolved reference into a type already emitted in this package.
    fn type_ref(&mut self, role: &'static str) -> Option<TypeRef> {
        if self.package_types.is_empty() {
            return None;
        }
        let key = self.package_types[self.rng.pick(self.package_types.len())].clone();
        let text = key.rsplit(':').next().unwrap_or("Unknown").to_string();
        Some(TypeRef { role, text, target: Target::Resolved(key) })
    }

    fn build_params(&mut self, callable: &str, removed: bool, count: usize) {
        let mut used = HashSet::new();
        for i in 0..count {
            let raw = self.rng.choose(&MEMBERS).to_string();
            let name = self.unique(&mut used, raw);
            let declared = if self.rng.one_in(3) {
                self.type_ref("declared_type")
            } else {
                None
            };
            let summary = if self.rng.one_in(3) {
                Some(format!("Parameter {} of this call.", i + 1))
            } else {
                None
            };
            self.push(callable, "parameter", name, summary, removed);
            match declared {
                Some(r) => {
                    let text = r.text.clone();
                    let node = self.last();
                    node.declared_type = Some(text);
                    node.refs.push(r);
                }
                None => {
                    let t = self.rng.choose(&SCALARS).to_string();
                    self.last().declared_type = Some(t);
                }
            }
        }
    }

    fn build_callable(&mut self, parent: &str, kind: &'static str, name: String, removed: bool) {
        let arity = self.rng.range(0, 5);
        let summary = Some(format!(
            "{} the {} it is given.",
            name.split('_').next().unwrap_or("Handles"),
            self.rng.choose(&DOMAINS)
        ));
        let key = self.push(parent, kind, name, summary, removed);
        let ret = if self.rng.one_in(3) { self.type_ref("return_type") } else { None };
        let modifiers: Vec<&'static str> =
            if self.rng.one_in(5) { vec!["async"] } else { Vec::new() };
        {
            let text = ret.as_ref().map(|r| r.text.clone());
            let scalar = self.rng.choose(&SCALARS).to_string();
            let node = self.last();
            node.arity = Some(arity as u32);
            node.modifiers = modifiers;
            node.return_type = Some(text.unwrap_or(scalar));
            if let Some(r) = ret {
                node.refs.push(r);
            }
        }
        if self.rng.one_in(8) {
            let n = format!("T{}", self.rng.pick(9) + 1);
            self.push(&key, "type_parameter", n, None, removed);
            self.last().bounds = vec!["Send"];
        }
        self.build_params(&key, removed, arity);
    }

    fn build_type(&mut self, parent: &str, removed: bool) {
        let kind: &'static str = match self.rng.pick(20) {
            0..=8 => "struct",
            9..=13 => "enum",
            14..=16 => "trait",
            17..=18 => "type_alias",
            _ => "union",
        };
        let name = camel(
            self.rng.choose(&DOMAINS),
            self.rng.choose(&QUALIFIERS),
            self.rng.choose(&TYPE_SUFFIX),
        );
        let summary = Some(format!(
            "The {} this package uses to carry {} state.",
            name, self.rng.choose(&DOMAINS)
        ));
        let key = self.push(parent, kind, name, summary, removed);
        if matches!(kind, "struct" | "enum" | "union" | "trait") {
            self.package_types.push(key.clone());
        }

        match kind {
            "type_alias" => {
                let t = self.rng.choose(&SCALARS).to_string();
                self.last().declared_type = Some(format!("Vec<{t}>"));
            }
            "enum" => {
                let count = self.rng.range(2, 7);
                let mut used = HashSet::new();
                for _ in 0..count {
                    let raw = camel(self.rng.choose(&DOMAINS), "", self.rng.choose(&TYPE_SUFFIX));
                    let name = self.unique(&mut used, raw);
                    let payload = if self.rng.one_in(3) { self.type_ref("payload") } else { None };
                    let summary = Some(format!("The {name} case."));
                    self.push(&key, "enum_variant", name, summary, removed);
                    if let Some(r) = payload {
                        let text = r.text.clone();
                        let node = self.last();
                        node.payload = Some(text);
                        node.refs.push(r);
                    }
                }
            }
            "trait" => {
                if self.rng.one_in(2) {
                    self.push(&key, "type_parameter", "T".to_string(), None, removed);
                    self.last().bounds = vec!["Eq"];
                }
                self.last().bounds = vec!["Send", "Sync"];
                let count = self.rng.range(1, 4);
                let mut used = HashSet::new();
                for _ in 0..count {
                    let raw = self.rng.choose(&VERBS).to_string();
                    let name = self.unique(&mut used, raw);
                    self.build_callable(&key, "method", name, removed);
                }
            }
            _ => {
                let fields = self.rng.range(1, 8);
                let mut used = HashSet::new();
                for _ in 0..fields {
                    let raw = self.rng.choose(&MEMBERS).to_string();
                    let name = self.unique(&mut used, raw);
                    let declared = if self.rng.one_in(4) {
                        self.type_ref("declared_type")
                    } else {
                        None
                    };
                    let summary = if self.rng.one_in(2) {
                        Some(format!("The {name} this record carries."))
                    } else {
                        None
                    };
                    self.push(&key, "field", name, summary, removed);
                    match declared {
                        Some(r) => {
                            let text = r.text.clone();
                            let node = self.last();
                            node.declared_type = Some(text);
                            node.refs.push(r);
                        }
                        None => {
                            let t = self.rng.choose(&SCALARS).to_string();
                            self.last().declared_type = Some(t);
                        }
                    }
                }
                if kind == "struct" {
                    let methods = self.rng.range(0, 5);
                    let mut used = HashSet::new();
                    for _ in 0..methods {
                        let raw = self.rng.choose(&VERBS).to_string();
                        let name = self.unique(&mut used, raw);
                        self.build_callable(&key, "method", name, removed);
                    }
                }
            }
        }
    }

    fn build_module(&mut self, parent: &str, depth: usize, removed: bool, used: &mut HashSet<String>) {
        let raw = format!("{}_{}", self.rng.choose(&DOMAINS), self.rng.choose(&QUALIFIERS));
        let name = self.unique(used, raw);
        let summary = Some(format!("{} handling for this package.", name.replace('_', " ")));
        let key = self.push(parent, "module", name, summary, removed);

        let types = self.rng.range(2, 9);
        for _ in 0..types {
            self.build_type(&key, removed);
        }
        let functions = self.rng.range(0, 3);
        let mut fn_names = HashSet::new();
        for _ in 0..functions {
            let raw = format!("{}_{}", self.rng.choose(&VERBS), self.rng.choose(&DOMAINS));
            let name = self.unique(&mut fn_names, raw);
            self.build_callable(&key, "function", name, removed);
        }
        if self.rng.one_in(6) {
            let raw = format!("{}_bail!", self.rng.choose(&DOMAINS));
            let name = self.unique(&mut fn_names, raw);
            self.push(&key, "macro", name, Some("Expands to an early return.".into()), removed);
        }
        if self.rng.one_in(40) {
            let raw = format!("{}_attr", self.rng.choose(&DOMAINS));
            let name = self.unique(&mut fn_names, raw);
            self.push(&key, "other", name, None, removed);
        }
        // Depth varies: some branches nest much further than their siblings.
        if depth < 7 && self.rng.one_in(3) {
            let mut nested = HashSet::new();
            let count = self.rng.range(1, 2);
            for _ in 0..count {
                self.build_module(&key, depth + 1, removed, &mut nested);
            }
        }
    }

    /// One module of several hundred sibling constants, for virtualization.
    fn build_wide_module(&mut self, parent: &str, used: &mut HashSet<String>) {
        let raw = format!("{}_table", self.rng.choose(&DOMAINS));
        let name = self.unique(used, raw);
        let key = self.push(
            parent,
            "module",
            name,
            Some("A flat table of tuning constants, deliberately very wide.".into()),
            false,
        );
        let count = self.rng.range(220, 420);
        let mut consts = HashSet::new();
        for i in 0..count {
            let raw = format!(
                "{}_{}",
                self.rng.choose(&DOMAINS).to_uppercase(),
                self.rng.choose(&QUALIFIERS).to_uppercase()
            );
            let name = self.unique(&mut consts, raw);
            let summary = if i % 20 == 0 {
                Some(format!("Tuning constant {i}."))
            } else {
                None
            };
            self.push(&key, "constant", name, summary, false);
            self.last().declared_type = Some("u32".into());
        }
    }

    fn build_package(&mut self, repo: &str, index: usize) {
        self.package_types.clear();
        let name = format!(
            "acme-{}-{}",
            DOMAINS[index % DOMAINS.len()],
            QUALIFIERS[index % QUALIFIERS.len()]
        );
        let summary = Some(format!(
            "The {} half of the platform's {} vocabulary.",
            QUALIFIERS[index % QUALIFIERS.len()],
            DOMAINS[index % DOMAINS.len()]
        ));
        let key = self.push(repo, "package", name, summary, false);

        let mut used = HashSet::new();
        let modules = self.rng.range(6, 14);
        for _ in 0..modules {
            self.build_module(&key, 3, false, &mut used);
        }
        self.build_wide_module(&key, &mut used);
        // One whole subtree that left the surface, shown in its former location.
        if index % 2 == 0 {
            let name = self.unique(&mut used, format!("deprecated_{}", DOMAINS[index % DOMAINS.len()]));
            let summary = Some("Withdrawn vocabulary, shown where it used to live.".into());
            let removed_key = self.push(&key, "module", name, summary, true);
            let types = self.rng.range(1, 3);
            for _ in 0..types {
                self.build_type(&removed_key, true);
            }
        }
    }

    fn build(&mut self) {
        let repo = child_key("rust::", "repository", "acme-platform");
        self.keys.insert(repo.clone());
        self.nodes.push(Node {
            key: repo.clone(),
            parent_key: None,
            name: "acme-platform".into(),
            kind: "repository",
            visibility: "public",
            summary: Some("Every Rust package in the Acme platform workspace.".into()),
            declared_type: None,
            return_type: None,
            payload: None,
            arity: None,
            modifiers: Vec::new(),
            bounds: Vec::new(),
            refs: vec![TypeRef {
                role: "implements",
                text: "cargo workspace".into(),
                target: Target::External("crates.io/cargo@1::workspace"),
            }],
            labels: Vec::new(),
            generated: false,
            presence: "current",
            item: None,
        });

        let mut index = 0;
        while self.nodes.len() < TARGET_NODES {
            self.build_package(&repo, index);
            index += 1;
        }

        // A handful of references the extractor could not resolve, so the
        // "stays plain text" path has data at scale too.
        let mut seen_fields = 0usize;
        for node in &mut self.nodes {
            if node.kind != "field" {
                continue;
            }
            seen_fields += 1;
            if seen_fields % 200 == 0 {
                node.refs.push(TypeRef {
                    role: "declared_type",
                    text: "TimestampMillis".into(),
                    target: Target::Unresolved,
                });
            } else if seen_fields % 311 == 0 {
                node.refs.push(TypeRef {
                    role: "declared_type",
                    text: "serde_json::Value".into(),
                    target: Target::External("crates.io/serde_json@1.0::serde_json::Value"),
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn opt_str(out: &mut String, value: &Option<String>) {
    match value {
        Some(v) => json_str(out, v),
        None => out.push_str("null"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--check") {
        std::process::exit(check::main(&args[2..]));
    }
    let path = args
        .into_iter()
        .nth(1)
        .unwrap_or_else(|| "crates/symbol-gate-web/fixtures/large-surface.json".to_string());

    let mut gen = Gen::new();
    gen.build();

    // `has_children` is true iff some other node names this key as its parent.
    let mut parents: HashSet<&str> = HashSet::with_capacity(gen.nodes.len());
    for node in &gen.nodes {
        if let Some(p) = &node.parent_key {
            parents.insert(p.as_str());
        }
    }
    let has_children: Vec<bool> =
        gen.nodes.iter().map(|n| parents.contains(n.key.as_str())).collect();

    // Items, in the core's order: canonical key, then operation.
    let mut item_index: Vec<usize> = (0..gen.nodes.len()).filter(|&i| gen.nodes[i].item.is_some()).collect();
    item_index.sort_by(|&a, &b| gen.nodes[a].key.cmp(&gen.nodes[b].key));

    let digest_of = |i: usize| -> String {
        let node = &gen.nodes[i];
        let op = node.item.as_ref().expect("item").operation;
        sha256_hex(&format!("{op}|{}", node.key))
    };
    let id_of = |i: usize| -> String { format!("item-{}", &digest_of(i)[..16]) };

    let mut pending: Vec<String> = Vec::new();
    let mut feedback_requested: Vec<String> = Vec::new();
    let mut incomplete: Vec<String> = Vec::new();
    for &i in &item_index {
        let item = gen.nodes[i].item.as_ref().unwrap();
        let id = id_of(i);
        match item.decision {
            "pending" => pending.push(id.clone()),
            "feedback_requested" => feedback_requested.push(id.clone()),
            _ => {}
        }
        if item.missing_summary {
            incomplete.push(id);
        }
    }

    let mut out = String::with_capacity(24 * 1024 * 1024);
    out.push_str("{\"schema_version\":1,\"api_version\":1,\"state\":\"ready\",\"session\":{");
    let _ = write!(
        out,
        "\"repository\":{{\"id\":\"sg-{}\",\"display_name\":\"acme-platform\"}},",
        &sha256_hex("repository|large-surface")[..32]
    );
    out.push_str("\"mode\":\"change\",\"revision\":19,");
    let _ = write!(out, "\"surface_digest\":\"{}\",", sha256_hex("surface|large-surface"));
    let _ = write!(out, "\"policy_digest\":\"{}\",", sha256_hex("policy|large-surface"));

    // Readiness
    out.push_str("\"readiness\":{\"ready\":false,\"pending\":[");
    for (n, id) in pending.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        json_str(&mut out, id);
    }
    out.push_str("],\"feedback_requested\":[");
    for (n, id) in feedback_requested.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        json_str(&mut out, id);
    }
    out.push_str("],\"incomplete\":[");
    for (n, id) in incomplete.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        json_str(&mut out, id);
    }
    out.push_str("],\"blocking_reason\":");
    let reason = format!(
        "{} items are still awaiting a decision, {} items have unresolved feedback, and {} symbols are missing a required summary.",
        pending.len(),
        feedback_requested.len(),
        incomplete.len()
    );
    json_str(&mut out, &reason);
    out.push_str("},\"nodes\":[");

    for (i, node) in gen.nodes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"key\":");
        json_str(&mut out, &node.key);
        out.push_str(",\"parent_key\":");
        match &node.parent_key {
            Some(p) => json_str(&mut out, p),
            None => out.push_str("null"),
        }
        out.push_str(",\"name\":");
        json_str(&mut out, &node.name);
        let _ = write!(out, ",\"kind\":\"{}\",\"visibility\":\"{}\"", node.kind, node.visibility);
        out.push_str(",\"summary\":");
        opt_str(&mut out, &node.summary);
        let _ = write!(out, ",\"shape\":{{\"form\":\"{}\"", shape_form(node.kind));
        if let Some(v) = &node.declared_type {
            out.push_str(",\"declared_type\":");
            json_str(&mut out, v);
        }
        if let Some(v) = &node.return_type {
            out.push_str(",\"return_type\":");
            json_str(&mut out, v);
        }
        if let Some(v) = &node.payload {
            out.push_str(",\"payload\":");
            json_str(&mut out, v);
        }
        if let Some(v) = node.arity {
            let _ = write!(out, ",\"arity\":{v}");
        }
        out.push_str(",\"modifiers\":[");
        for (n, m) in node.modifiers.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            json_str(&mut out, m);
        }
        out.push_str("],\"bounds\":[");
        for (n, b) in node.bounds.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            json_str(&mut out, b);
        }
        out.push_str("]},\"type_references\":[");
        for (n, r) in node.refs.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"role\":\"{}\",\"text\":", r.role);
            json_str(&mut out, &r.text);
            out.push_str(",\"target\":");
            match &r.target {
                Target::Resolved(k) => {
                    out.push_str("{\"kind\":\"resolved\",\"symbol_key\":");
                    json_str(&mut out, k);
                    out.push('}');
                }
                Target::External(m) => {
                    out.push_str("{\"kind\":\"external\",\"moniker\":");
                    json_str(&mut out, m);
                    out.push('}');
                }
                Target::Unresolved => out.push_str("{\"kind\":\"unresolved\"}"),
            }
            out.push('}');
        }
        out.push_str("],\"labels\":[");
        for (n, l) in node.labels.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            json_str(&mut out, l);
        }
        let _ = write!(
            out,
            "],\"generated\":{},\"presence\":\"{}\",\"reviewable\":{},\"item_id\":",
            node.generated,
            node.presence,
            node.item.is_some()
        );
        match &node.item {
            Some(_) => json_str(&mut out, &id_of(i)),
            None => out.push_str("null"),
        }
        let _ = write!(out, ",\"has_children\":{}}}", has_children[i]);
    }

    out.push_str("],\"items\":[");
    for (n, &i) in item_index.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        let node = &gen.nodes[i];
        let item = node.item.as_ref().unwrap();
        out.push_str("{\"id\":");
        json_str(&mut out, &id_of(i));
        out.push_str(",\"digest\":");
        json_str(&mut out, &digest_of(i));
        let _ = write!(out, ",\"operation\":\"{}\",\"symbol_key\":", item.operation);
        json_str(&mut out, &node.key);
        let _ = write!(
            out,
            ",\"decision\":\"{}\",\"approvable\":{},\"completeness\":",
            item.decision,
            !item.missing_summary
        );
        if item.missing_summary {
            out.push_str("{\"state\":\"missing_summary\",\"symbol_key\":");
            json_str(&mut out, &node.key);
            out.push('}');
        } else {
            out.push_str("{\"state\":\"complete\"}");
        }
        out.push_str(",\"changes\":[");
        for (m, (field, before, after)) in item.changes.iter().enumerate() {
            if m > 0 {
                out.push(',');
            }
            out.push_str("{\"field\":");
            json_str(&mut out, field);
            out.push_str(",\"before\":");
            opt_str(&mut out, before);
            out.push_str(",\"after\":");
            opt_str(&mut out, after);
            out.push('}');
        }
        out.push_str("],\"feedback\":");
        match item.feedback {
            Some(m) => {
                out.push_str("{\"message\":");
                json_str(&mut out, m);
                out.push('}');
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"carried_feedback\":[");
        for (m, c) in item.carried.iter().enumerate() {
            if m > 0 {
                out.push(',');
            }
            out.push_str("{\"message\":");
            json_str(&mut out, c);
            out.push('}');
        }
        out.push_str("],\"note_path\":");
        json_str(&mut out, &note_path(&node.key));
        out.push('}');
    }
    out.push_str("]}}\n");

    std::fs::write(&path, out.as_bytes()).expect("write fixture");
    eprintln!(
        "{path}: {} nodes, {} items ({} pending, {} feedback, {} incomplete)",
        gen.nodes.len(),
        item_index.len(),
        pending.len(),
        feedback_requested.len(),
        incomplete.len()
    );
}
