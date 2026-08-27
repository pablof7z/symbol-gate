## ADDED Requirements

### Requirement: Parameter descriptions from the declaring callable

The system SHALL attach a parameter's source-owned description to that
parameter's canonical node, reading it from the parameter-documentation section
of the callable that declares it.

#### Scenario: Rust callable documents its arguments

- **WHEN** a callable's doc comment contains an `# Arguments` or `# Parameters`
  section with an entry naming a declared parameter
- **THEN** that entry's text SHALL become the parameter's summary
- **AND** the callable's own summary SHALL be unchanged

#### Scenario: JSDoc callable documents its parameters

- **WHEN** a callable's doc comment contains `@param` tags naming declared parameters
- **THEN** each tag's text SHALL become the matching parameter's summary
- **AND** a declared type inside the tag SHALL NOT become part of the summary

#### Scenario: Entry names a parameter that does not exist

- **WHEN** a parameter entry names something the callable does not declare
- **THEN** the entry SHALL be ignored
- **AND** no parameter SHALL receive it

#### Scenario: Parameter has no entry

- **WHEN** a callable documents only some of its parameters
- **THEN** the undocumented parameters SHALL remain without a summary
- **AND** the missing description SHALL stay visible as missing

#### Scenario: A description is signed once

- **WHEN** a callable's parameter section is distributed to its parameters
- **THEN** that section SHALL NOT also remain in the callable's extended documentation
- **AND** editing one parameter's description SHALL produce exactly one review item

### Requirement: Parameter descriptions are reviewable content

The system SHALL treat a distributed parameter description as canonical content
of that parameter.

#### Scenario: Description changes

- **WHEN** the text describing a parameter changes in source
- **THEN** that parameter SHALL become a changed review item
- **AND** its callable SHALL remain unchanged when no callable-owned field moved

#### Scenario: Description is reflowed

- **WHEN** a parameter's description is rewrapped without changing its words
- **THEN** the canonical surface SHALL be unchanged

### Requirement: Parameters remain approvable without a description

The system SHALL NOT require a parameter to carry a description.

#### Scenario: Undocumented parameter is approved

- **WHEN** a new parameter has no description
- **THEN** it SHALL remain approvable using its name, type, position, and actual ancestors
