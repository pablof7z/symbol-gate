## 1. Policy

- [ ] 1.1 Add a signed `reviewable` policy axis, independent of `symbol_kinds`
- [ ] 1.2 Default non-reviewable: `parameter`, `enum_variant`, declared-private
- [ ] 1.3 Confirm the field moves the policy digest and forces reapproval

## 2. Item generation

- [ ] 2.1 Suppress items for non-reviewable symbols
- [ ] 2.2 Attribute a non-reviewable change to the nearest reviewable ancestor
- [ ] 2.3 Fold non-reviewable descendants into the ancestor's item digest
- [ ] 2.4 Keep a non-reviewable symbol with no reviewable ancestor as its own item
- [ ] 2.5 Leave the canonical surface byte-identical; no normalization bump

## 3. Tests

- [ ] 3.1 Renaming a parameter yields exactly one item, the callable
- [ ] 3.2 Adding a variant yields exactly one item, the enum
- [ ] 3.3 A prior approval does not survive a member change
- [ ] 3.4 `unspecified` visibility stays reviewable; TypeScript scope is unreduced
- [ ] 3.5 A public symbol inside a private module stays reviewable
- [ ] 3.6 Non-reviewable symbols remain in the surface with type and description
- [ ] 3.7 Measure approval load on the reference workspace before and after
