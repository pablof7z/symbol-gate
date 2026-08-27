## MODIFIED Requirements

### Requirement: Mechanically complete review session

The system SHALL derive a review session containing exactly one item for every
current surface diff item **whose symbol is reviewable under signed policy**.

#### Scenario: Session starts

- **WHEN** a review session starts after a successful scan
- **THEN** it SHALL contain every added, removed, and changed **reviewable** symbol
- **AND** no agent or ranking model SHALL choose which items appear

#### Scenario: A non-reviewable symbol changes

- **WHEN** a symbol excluded from review by policy is added, removed, or changed
- **THEN** no item SHALL be created for that symbol
- **AND** its nearest reviewable ancestor SHALL become a changed item
- **AND** that ancestor's item digest SHALL differ from its digest before the change

#### Scenario: A non-reviewable symbol has no reviewable ancestor

- **WHEN** no ancestor of a changed non-reviewable symbol is reviewable
- **THEN** the symbol SHALL become its own review item
- **AND** the change SHALL NOT be silently dropped

#### Scenario: Non-reviewable symbols stay in the surface

- **WHEN** a symbol is excluded from review
- **THEN** it SHALL remain a canonical node with its own key, kind, type, position, and description
- **AND** it SHALL remain covered by the signed surface digest

## ADDED Requirements

### Requirement: Approving a symbol approves its non-reviewable members

The system SHALL bind a reviewable symbol's approval to the content of the
non-reviewable symbols beneath it.

#### Scenario: A parameter is renamed

- **WHEN** a callable's parameter is renamed and no callable-owned field changes
- **THEN** the callable SHALL be the changed item
- **AND** exactly one item SHALL be produced
- **AND** a prior approval of that callable SHALL NOT carry over

#### Scenario: A variant is added

- **WHEN** a variant is added to an enum and no enum-owned field changes
- **THEN** the enum SHALL be the changed item
- **AND** the variant SHALL NOT be a separate item

#### Scenario: A member is unchanged

- **WHEN** nothing beneath a reviewable symbol changes and the symbol's own content is unchanged
- **THEN** no item SHALL be produced for it

### Requirement: Only known non-public symbols are excluded

The system SHALL exclude a symbol from review for visibility only when its
declared visibility is known to be non-public.

#### Scenario: Visibility is reported as private

- **WHEN** a symbol's declared visibility is private
- **THEN** it SHALL NOT be a review item

#### Scenario: Visibility is not reported

- **WHEN** an extractor reports no visibility for a symbol
- **THEN** the symbol SHALL remain reviewable
- **AND** absence of information SHALL NOT reduce what is reviewed

#### Scenario: A private container holds public API

- **WHEN** a private module contains a symbol whose own visibility is public
- **THEN** that symbol SHALL remain a review item
- **AND** exclusion SHALL NOT be inherited from an ancestor's visibility

#### Scenario: A private symbol becomes public

- **WHEN** a symbol's declared visibility changes from private to public
- **THEN** it SHALL appear as an added review item
