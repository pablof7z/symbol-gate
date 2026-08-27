# TypeScript fixture mutations

Overlay-based mutations of `../ts-basic`. Each is independently applicable to a
copy of the pristine fixture, and independently reversible.

```sh
./apply.sh --list
./apply.sh <mutation> <target-dir>
./apply.sh --revert <mutation> <target-dir>
```

`<target-dir>` must be a **copy** of `fixtures/ts-basic`, not the fixture
itself. Applying records the original contents under
`<target-dir>/.mutation-backup/<mutation>/`; reverting restores them, deletes any
file the overlay created, prunes the directories it created, and removes the
backup.

Each mutation directory holds an `overlay/` tree mirroring the fixture (files are
copied over, whole) and optionally a `remove.txt` of fixture-relative paths to
delete. No `git apply`: the fixtures are not their own repositories and patch
context is brittle across editors.

| Mutation | One line |
|---|---|
| `add-symbols` | adds a package, module, class, interface, enum, enum member, method, field and parameter |
| `body-only` | rewrites implementation bodies and renames local bindings and an arrow-closure parameter |
| `format-only` | reflows and reorders source without changing a declaration |
| `rename-parameter` | renames one parameter of one method |
| `retype-parameter` | changes one parameter's declared type |
| `change-summary` | rewrites a container's first documentation paragraph |
| `move-declaration` | moves a declaration to a different actual parent module |

Every mutation was applied, type-checked with `npx tsc --noEmit`, and re-indexed
with `scip-typescript index` while these READMEs were written; the "expected
surface effect" sections are derived from the resulting SCIP output, not assumed. See
`../EXPECTED.md` for the consolidated oracle and `../INDEXER-NOTES.md` for what
the indexer does and does not report.
