/**
 * Read requests, cursors, and the planner contract.
 */

import { GroupId, RelayEndpoint } from "@nmp/nip29";

/** A relay set carried through planning. */
export type RelaySet = ReadonlyArray<RelayEndpoint>;

/** Largest number of relays a single plan may fan out to. */
export const MAX_FANOUT: number = 8;

/** The contract a query planner must satisfy. */
export interface Planner {
  /** Highest fanout this planner will ever request. */
  readonly plannerMaxFanout: number;

  /** Produce a plan for this request against the given relays. */
  plan(destinationRelays: RelaySet, budget: number): RelaySet;
}

/** A resumption token handed back with a partial page. */
export class PageToken {}

/** Marker contract for planners that may retry a failed relay. */
export interface Retry {}

/** A request to read events from one group across a relay set. */
export class ReadRequest implements Planner {
  /** Highest fanout this planner will ever request. */
  readonly plannerMaxFanout: number = MAX_FANOUT;

  /**
   * Group whose events are being read.
   *
   * Typed by an interface declared in the `@nmp/nip29` package, which is what
   * makes this a cross-package type reference.
   */
  public group: GroupId;

  /** Relay the request originated from. */
  public origin: RelayEndpoint;

  /** Largest number of events to accept. */
  public limit: number;

  /** How many times a failed relay may be retried. */
  public retryBudget: number = 0;

  /** Cached routing decision; never part of the public vocabulary. */
  private lastPlan: RelaySet = [];

  /** Build a request for one group. */
  constructor(group: GroupId, origin: RelayEndpoint, limit: number) {
    this.group = group;
    this.origin = origin;
    this.limit = limit;
  }

  /** Produce a plan for this request against the given relays. */
  plan(destinationRelays: RelaySet, budget: number): RelaySet {
    const cap = Math.min(budget, this.limit);
    this.lastPlan = destinationRelays.slice(0, cap);
    return this.lastPlan;
  }

  /** Report how many retries this request still allows. */
  budgetOf(): number {
    return this.retryBudget;
  }

  /** Route this request, honouring the caller's relay set and page size. */
  route(
    destinationRelays: RelaySet,
    pageSize: number,
    includeOrigin: boolean,
    maxEvents: number,
  ): RelayEndpoint[] {
    const out = [...destinationRelays];
    if (includeOrigin) {
      out.push(this.origin);
    }
    const keep = effectiveLimit(Math.min(pageSize, maxEvents));
    return out.slice(0, keep);
  }
}

/**
 * A borrowed position inside a page of results.
 *
 * Declares a type parameter so that generic declaration parameters can be
 * checked in the extracted surface.
 */
export class Cursor<T> {
  /** Items still to be yielded. */
  public readonly remaining: readonly T[];

  /** Zero-based index of the next item. */
  public offset: number = 0;

  /** Wrap the items this cursor walks. */
  constructor(remaining: readonly T[]) {
    this.remaining = remaining;
  }

  /** Take the next item, or `undefined` when exhausted. */
  next(): T | undefined {
    return this.remaining[this.offset++];
  }
}

/**
 * Expand a relay set to the fanout limit.
 *
 * The body declares local variables and an arrow closure. Neither may become
 * a review item.
 */
export function planFanout(relays: RelaySet): RelayEndpoint[] {
  const limit = effectiveLimit(relays.length);
  const chosen: RelayEndpoint[] = [];
  const isSecure = (candidate: RelayEndpoint): boolean =>
    candidate.transport === "wss";
  for (const relay of relays) {
    if (chosen.length >= limit) {
      break;
    }
    if (isSecure(relay)) {
      chosen.push(relay);
    }
  }
  return chosen;
}

/** Clamp a requested fanout to the package limit. */
export function effectiveLimit(requested: number): number {
  return requested < MAX_FANOUT ? requested : MAX_FANOUT;
}
