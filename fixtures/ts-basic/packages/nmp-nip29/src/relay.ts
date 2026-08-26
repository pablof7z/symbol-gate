/**
 * Relay addresses.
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

/** Render an endpoint as a websocket URL. */
export function formatEndpoint(endpoint: RelayEndpoint): string {
  return `${endpoint.transport}://${endpoint.host}`;
}
