## Why

Parameters are the largest class of reviewable symbol and the only one that
cannot be described. Measured on a real 40-crate Rust workspace:

| kind | described |
| --- | --- |
| enum variants | 319 / 333 |
| fields | 420 / 868 |
| **parameters** | **0 / 1917** |

Parameters are 38% of that surface (1917 of 4984 nodes). Every one of them is an
item a reviewer can be asked to approve, and none of them can carry a sentence
saying what it is.

This is structural, not an omission in that codebase. No mainstream language
puts parameter documentation on the parameter. Rust writes it in the callable's
`# Arguments` section, TypeScript and JavaScript in `@param` tags on the
callable's JSDoc. Both are source-owned, both are conventional, and neither is
read today: extraction attaches documentation only to the symbol it was written
on, so a parameter's description stays on its parent and is never seen.

`add-rustdoc-support` does not close this. It states the opposite rule —
parameters "get documentation from their own doc comments ... never inherited
from a parent" — so after it lands, extended docs, examples, and links all work
and all 1917 parameters remain blank. This change amends that one rule.

## What Changes

- Read the parameter-documentation section of a **callable's own** doc comment
  and attach each entry to the matching parameter's `CanonicalNode`.
  - Rust: a `# Arguments` or `# Parameters` section, entries written as
    ``* `name` - text``, ``- `name`: text``, or the same without backticks.
  - TypeScript/JavaScript: `@param name text` and `@param {Type} name text`
    JSDoc tags, including a leading hyphen before the text.
- Match strictly by declared parameter name. An entry naming a parameter that
  does not exist is ignored rather than guessed at, and a parameter with no
  entry keeps no summary, so a missing description stays visibly missing.
- The distributed text becomes the parameter's `summary`, normalized by the
  existing one-line rules, so it participates in the digest exactly as every
  other summary does and editing it reopens that parameter for review.
- The callable keeps its own summary. The parameter section is removed from the
  callable's extended documentation so one sentence is not signed twice, on two
  symbols, where editing it would produce two review items.

### Amends `add-rustdoc-support`

That change's attachment rule becomes: parameters, fields, and enum variants
take documentation from their own doc comment where the language has one, and a
parameter additionally takes it from its callable's parameter section. This is
not inheritance — a parameter never receives its parent's *summary*, only the
entry naming that parameter.

## Impact

- Every parameter with a documented callable gains a summary, so the first scan
  after this lands produces a review item per affected parameter.
- Surface digests change wherever a callable documents its parameters.
- No new required-summary rule: parameters stay approvable without one, because
  their name, type, position, and ancestors already give a reviewer context.
