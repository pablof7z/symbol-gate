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
    const ceiling = budget < this.limit ? budget : this.limit;
    this.lastPlan = destinationRelays.slice(0, ceiling);
    return this.lastPlan;
  }

  /** Route this request, honouring the caller's relay set and page size. */
  route(
    destinationRelays: RelaySet,
    pageSize: number,
    includeOrigin: boolean,
  ): RelayEndpoint[] {
    const routed = Array.from(destinationRelays);
    if (includeOrigin) {
      routed.push(this.origin);
    }
    const kept = effectiveLimit(pageSize);
    return routed.slice(0, kept);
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
  const ceiling = effectiveLimit(relays.length);
  const selected: RelayEndpoint[] = [];
  const prefersTls = (entry: RelayEndpoint): boolean =>
    entry.transport === "wss";
  for (const endpoint of relays) {
    if (selected.length >= ceiling) {
      break;
    }
    if (prefersTls(endpoint)) {
      selected.push(endpoint);
    }
  }
  return selected;
}

/** Clamp a requested fanout to the package limit. */
export function effectiveLimit(requested: number): number {
  return Math.min(requested, MAX_FANOUT);
}
