---
name: symbol-gate
description: Write and review symbol descriptions in a repository gated by Symbol Gate, and answer a reviewer's questions about a symbol. Use when adding or editing doc comments, when a declaration needs explaining, or when `symbol-gate feedback` reports an open question.
---

# Symbol Gate

Symbol Gate extracts a repository's declared vocabulary — packages, modules, types, traits, functions, methods, fields, variants, parameters, generics — and refuses it until a trusted key has signed each declaration.

**A symbol is approved when a trusted key has signed exactly its current declaration.** That is derived, never recorded. A declaration nobody touched keeps its approval across any number of rescans. A declaration that changed by one character loses its approval, and only its own.

**What is signed is the declaration, not the documentation.** The name, the kind, the visibility, and everything inside the declaration — a function's parameters, an enum's variants, a struct's fields. Not the summary, not the extended docs, not the examples.

That distinction is the thing to hold on to: **writing a doc comment never invalidates a signature.** You can explain a symbol as many times as it takes without reopening anything for review.

## Answering a reviewer's question

The reviewer reads a declaration in the review application, cannot tell what it is for, and asks. You answer by writing a Markdown file.

Run the command. It prints what was asked and where to answer:

```
$ symbol-gate feedback
fava::builder::BuildError — "show me an example of how this works"
  write to .symbol-gate/notes/quiet-brass-lantern.md

fava_nip02::query::ContactList::follows — "what does this return when the list is empty?"
  write to .symbol-gate/notes/steady-maroon-garden.md
```

Write Markdown into the path it gives you. That is the whole mechanism — an ordinary file write, no API and no tool.

- **Take the path from the command.** File names carry no structure and are not derived from the symbol; do not try to compute one.
- **Append when asked again.** The reviewer may not understand the first answer. Add to the same file rather than replacing it: the note accumulates until they understand the symbol well enough to sign it.
- **It prints nothing when nothing was asked**, and exits 0, so it is safe in a loop.

If the answer belongs in the source rather than in a note — a genuinely missing doc comment — write it in the source *as well*. The note is what the reviewer reads next to the symbol; a doc comment is what every other reader gets.

## Writing a description

Descriptions are source-owned. Symbol Gate reads what the language already offers and never invents prose. If a symbol has no description, that stays visible as missing rather than being filled in.

Every symbol kind can carry a description. Where the language gives a symbol its own doc comment, write it there. Where it does not — parameters, type parameters, lifetimes — write it in the declaring symbol's parameter section and Symbol Gate attaches it to the child by name. `references/rust.md` has the exact accepted syntax; read it before writing, because a form outside it is silently not extracted.

A summary is one line: what the symbol is, in the vocabulary of the domain. It is read next to the symbol's name, kind, type, and ancestors, all of which are already on screen. Repeating any of them wastes the only line you get.

Write `Relay that owns this group's state.` Not `The home field, which is a RelayUrl representing the relay that owns this group's state.` The name, the type, and the parent are already shown.

Drop articles and filler where they carry nothing. Drop "This function", "Used to", "A helper that", "Responsible for". Start with the verb or the noun.

State what a thing is or does, not that it exists. `Returns the next action without performing it.` Not `Handles the decision logic.` — the second says nothing a reader could act on.

A missing summary is better than a restated name. `/// The team name.` on `team_name: String` adds nothing. Leave it out, or say what it constrains: `/// Must match a team registered on this game.`

## Writing an example

An example goes in a `# Examples` section. It is code someone will copy.

Every example must be real: it must compile against the actual API, use types and functions that exist with the arities they actually have, and produce the result it claims. An invented example is worse than none — it looks authoritative and it is wrong.

Before writing an example, read the declaration you are documenting and the types it names. Do not write one from the symbol's name. If you cannot verify a call compiles, do not write it.

Show the call in the shortest form that is still valid. No unrelated setup, no error handling the example does not exercise, no `// ...` standing in for code that would not work.

In Rust an example is a doctest and runs under `cargo test --doc`. Broken examples fail the build, which is the check that keeps them honest. Keep them runnable rather than marking them `ignore` to make them pass.

## What changes a signature, and what does not

**Reopens a symbol for review** — anything inside its declaration:

- renaming it, or changing its kind or visibility
- adding, removing, renaming or retyping a parameter, a field, or a variant
- changing a return type, a bound, or a modifier

**Changes nothing** — everything else:

- writing, editing or extending a doc comment
- adding an example
- writing a note file
- editing a function body, a local variable, or test code
- moving a file, or changing a line number

A field, a parameter and a variant have no separate approval: they are part of the declaration that owns them. Changing a field reopens its struct, and reopens nothing else.

## Checking

```
symbol-gate review list     # declarations with no signature yet, and their text
symbol-gate status          # what is signed, per symbol
symbol-gate verify          # the real check; takes no arguments
```

Only `verify` means anything. `status` and `review list` count what some stored event covers; they check no signature and consult no key, and a coding agent that controls the repository can write any event it likes. `verify` reads the public keys committed at `.symbol-gate/trusted_keys` and answers from the files alone — no server, no session, no network.
