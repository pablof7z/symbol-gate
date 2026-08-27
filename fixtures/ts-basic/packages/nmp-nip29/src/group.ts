/**
 * NIP-29 group identity.
 */

import { RelayEndpoint } from "./relay.js";

/** A group identifier scoped to the relay that hosts it. */
export interface GroupId {
  /** Relay-local group name. */
  name: string;
  /** Relay that owns this group's state. */
  home: RelayEndpoint;
}
