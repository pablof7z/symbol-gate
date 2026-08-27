/*
 * Holds the one declaration in this fixture that deliberately has no TSDoc
 * comment, so baseline grandfathering of a missing summary can be exercised.
 *
 * This header is a plain block comment, not a TSDoc block: TypeScript attaches
 * a leading TSDoc block to the declaration that follows it, which would give
 * `UndocumentedBudget` a summary it is not supposed to have.
 */

export class UndocumentedBudget {
  /** Maximum events a single query may return. */
  maxEvents: number;

  constructor(maxEvents: number) {
    this.maxEvents = maxEvents;
  }
}
