## 1. Parsing

- [ ] 1.1 Add a parameter-section parser producing `name -> description` pairs deterministically
- [ ] 1.2 Support Rust `# Arguments` / `# Parameters` entry forms, with and without backticks
- [ ] 1.3 Support JSDoc `@param name`, `@param {Type} name`, and a leading hyphen before the text
- [ ] 1.4 Support an entry whose text wraps onto continuation lines
- [ ] 1.5 Return the callable's documentation with the parameter section removed

## 2. Attachment

- [ ] 2.1 Distribute entries to parameter nodes by exact declared name
- [ ] 2.2 Ignore an entry naming no declared parameter; never guess a match
- [ ] 2.3 Leave an undocumented parameter without a summary
- [ ] 2.4 Never let a callable's own summary reach a parameter

## 3. Tests

- [ ] 3.1 Fixture coverage for both languages, including a partially documented callable
- [ ] 3.2 Assert a reflowed description leaves the surface byte-identical
- [ ] 3.3 Assert changing one parameter's description yields exactly one review item
- [ ] 3.4 Assert an undocumented parameter is still approvable
- [ ] 3.5 Measure description coverage on a real workspace before and after
