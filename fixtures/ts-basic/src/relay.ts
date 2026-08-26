/**
 * Relay addressing vocabulary shared by every query module.
 *
 * Kept in its own module so that cross-module type navigation has something
 * to resolve.
 */

/** Transport a relay connection may use. */
export enum Transport {
  /** Plain websocket. */
  Ws = "ws",
  /** TLS websocket. */
  Wss = "wss",
}

/** A validated relay websocket endpoint. */
export interface RelayEndpoint {
  /** Host portion of the relay address, without a scheme. */
  host: string;
  /** Transport the connection must use. */
  transport: Transport;
}

/** A relay set carried through planning. */
export type RelaySet = ReadonlyArray<RelayEndpoint>;

/** A group identifier scoped to the relay that hosts it. */
export interface GroupId {
  /** Relay-local group name. */
  name: string;
  /** Relay that owns this group's state. */
  home: RelayEndpoint;
}

/** Render an endpoint as a websocket URL. */
export function formatEndpoint(endpoint: RelayEndpoint): string {
  return `${endpoint.transport}://${endpoint.host}`;
}
