## Purpose

Defines how a browser reaches the local `symbol-gate review` server and its static bundle over HTTP: what address it binds, what any client on that address may do, and what — after this change — it deliberately does not check.

## ADDED Requirements

### Requirement: Loopback-only binding
The review server SHALL bind exclusively to `127.0.0.1` (or an explicit `--port` on that same address) and SHALL NOT bind any non-loopback interface.

#### Scenario: Server refuses a non-loopback bind
- **WHEN** the process starts
- **THEN** the listening socket's address is `127.0.0.1`, never `0.0.0.0` or any other interface

### Requirement: No request-level authentication
The review server SHALL NOT require any credential, token, or header on any request to `/api/v1/*` or the static bundle. Any client that can reach the bound address and port MAY issue any request the API defines.

#### Scenario: Request without any credential succeeds
- **WHEN** a client sends a request to any `/api/v1/*` endpoint with no `Authorization` header and no token of any kind
- **THEN** the server processes the request exactly as it would with one, and does not respond `401`

### Requirement: No Origin check on mutating requests
The review server SHALL NOT inspect or reject a request based on its `Origin` header.

#### Scenario: Mutating request with a foreign or missing Origin succeeds
- **WHEN** a client sends a `POST` to a mutating endpoint (e.g. `/api/v1/items/approve`) with a missing `Origin` header or an `Origin` naming a different host
- **THEN** the server processes the request normally and does not respond `403`

### Requirement: Plain launch URL
`symbol-gate review` SHALL open (or print) a URL containing no secret and no per-process credential of any kind.

#### Scenario: Launch URL carries no token
- **WHEN** `symbol-gate review` starts and opens the browser
- **THEN** the URL is `http://127.0.0.1:PORT/` with no fragment, query parameter, or path segment carrying a token

## REMOVED Requirements

### Requirement: Bearer-token authentication
**Reason**: Judged unnecessary complexity for a strictly-loopback, single-user tool; binding to `127.0.0.1` is considered the only access control this product provides. Protection against another local process or browser tab issuing requests to the loopback port is explicitly out of scope for this product going forward.
**Migration**: None within this product. Anyone who needs to gate access beyond their own machine's loopback interface (e.g. exposing the session to a teammate or over a network) must front the server with their own reverse proxy and authentication (e.g. Caddy with HTTP auth) — the review server itself will not help.

### Requirement: Origin header validation on mutations
**Reason**: Existed solely in support of the bearer-token scheme's threat model; removed for the same reason.
**Migration**: None within this product; see above.
