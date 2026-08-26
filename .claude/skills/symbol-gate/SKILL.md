---
name: symbol-gate
description: Write and review symbol descriptions in a repository gated by Symbol Gate. Use when adding or editing doc comments, when a scan reports a missing summary, when a review item is blocked as incomplete, or when writing examples that Symbol Gate will extract and sign.
---

# Symbol Gate

Symbol Gate extracts a repository's declared vocabulary — packages, modules, types, traits, functions, methods, fields, variants, parameters, generics — and refuses it until an authorized key signs that exact set. Descriptions are part of the signed surface. Editing one reopens that symbol for review.

Descriptions are source-owned. Symbol Gate reads what the language already offers and never invents prose. If a symbol has no description, that stays visible as missing rather than being filled in.

Every symbol kind can carry a description. Where the language gives a symbol its own doc comment, write it there. Where it does not — parameters, type parameters, lifetimes — write it in the declaring symbol's parameter section and Symbol Gate attaches it to the child by name. `references/rust.md` has the exact accepted syntax; read it before writing, because a form outside it is silently not extracted.

## Writing a description

A summary is one line: what the symbol is, in the vocabulary of the domain. It is read next to the symbol's name, kind, type, and ancestors, all of which are already on screen. Repeating any of them wastes the only line you get.

Write `Relay that owns this group's state.` Not `The home field, which is a RelayUrl representing the relay that owns this group's state.` The name, the type, and the parent are already shown.

Drop articles and filler where they carry nothing. Drop "This function", "Used to", "A helper that", "Responsible for". Start with the verb or the noun.

State what a thing is or does, not that it exists. `Returns the next action without performing it.` Not `Handles the decision logic.` — the second says nothing a reader could act on.

A missing summary is better than a restated name. `/// The team name.` on `team_name: String` adds nothing and still gets signed and reviewed. Leave it out, or say what it constrains: `/// Must match a team registered on this game.`

Context-bearing symbols — packages, modules, types, traits — cannot be approved without a summary. That is deliberate: a new type with no description is a new concept nobody explained. Members and parameters are approvable without one, because their parent supplies context.

Extended documentation goes beyond the summary and is signed too. Use it where a caller needs a constraint, an invariant, or a failure mode. Do not use it to restate the summary at greater length.

## Writing an example

An example is extracted from a `# Examples` section and signed verbatim. It is code someone will copy.

Every example must be real: it must compile against the actual API, use types and functions that exist with the arities they actually have, and produce the result it claims. An invented example is worse than none — it is signed, it looks authoritative, and it is wrong.

Before writing an example, read the declaration you are documenting and the types it names. Do not write one from the symbol's name. If you cannot verify a call compiles, do not write it.

Show the call in the shortest form that is still valid. No unrelated setup, no error handling that the example does not exercise, no `// ...` standing in for code that would not work.

In Rust an example is a doctest and runs under `cargo test --doc`. Broken examples fail the build, which is the check that keeps them honest. Keep them runnable rather than marking them `ignore` to make them pass.

## Reviewing

A review item is one symbol. Approving it approves that symbol and nothing else — never its children, its parent, or a similarly named symbol.

Judge the name and the description against the concept, not the implementation. Symbol Gate does not tell you whether a name is good; it tells you the vocabulary changed and makes you look.

Feedback attaches to an exact item and blocks signing until resolved. Say what should change, not that something is wrong.

## What is not reviewed

Implementation bodies, local variables, closure bindings, test code, file paths, line numbers, and Git commits. Editing a function body produces no review work. Renaming its parameter does.
