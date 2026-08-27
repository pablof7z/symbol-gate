## 1. Policy

- [x] 1.1 Add a signed `reviewable` policy axis, independent of `symbol_kinds`
- [x] 1.2 Default non-reviewable: `parameter`, `enum_variant`, declared-private
- [x] 1.3 Confirm the field moves the policy digest and forces reapproval

## 2. Item generation

- [x] 2.1 Suppress items for non-reviewable symbols
- [x] 2.2 Attribute a non-reviewable change to the nearest reviewable ancestor
- [x] 2.3 Fold non-reviewable descendants into the ancestor's item digest
- [x] 2.4 Keep a non-reviewable symbol with no reviewable ancestor as its own item
- [x] 2.5 Leave the canonical surface byte-identical; no normalization bump

## 3. Tests

- [x] 3.1 Renaming a parameter yields exactly one item, the callable
- [x] 3.2 Adding a variant yields exactly one item, the enum
- [x] 3.3 A prior approval does not survive a member change
- [x] 3.4 `unspecified` visibility stays reviewable; TypeScript scope is unreduced
- [ ] 3.5 A public symbol inside a private module stays reviewable
- [x] 3.6 Non-reviewable symbols remain in the surface with type and description
- [ ] 3.7 Measure approval load on the reference workspace before and after
