/**
 * Nested module: the scope a read request applies to.
 */

import { RelayEndpoint } from "@nmp/nip29";

/** Which relays and authors a read request covers. */
export type Scope =
  | { kind: "everything" }
  | { kind: "relays"; relays: readonly RelayEndpoint[] }
  | { kind: "author"; pubkey: string; relay: RelayEndpoint };

/** How results are ordered. */
export enum Ordering {
  /** Newest events first. */
  Newest = "newest",
  /** Oldest events first. */
  Oldest = "oldest",
  /** Server-chosen order. */
  Arbitrary = "arbitrary",
}

/** How urgently a query should be served. */
export enum Priority {
  /** Serve when convenient. */
  Background = "background",
}
