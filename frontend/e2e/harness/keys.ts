/**
 * Canonical symbol keys the specs name.
 *
 * Naming them once keeps a spec readable — `RUST.membershipInvited` says what a
 * 70-character key does not — and means a fixture regeneration breaks one file
 * rather than fifteen. Every key below is present in the fixture named above it;
 * `e2e/specs/hierarchy.spec.ts` asserts that, so a fixture that drops one fails
 * loudly instead of silently skipping a test.
 */

/** `frontend/fixtures/rust-nip29.json` — the change-mode Rust surface. */
export const RUST = {
  /** The crate root. Unchanged context. */
  crate: "rust::pkg:nmp-nip29",

  /** crate → module → enum → variant, the 12.1 chain. */
  groupModule: "rust::pkg:nmp-nip29/mod:group",
  membership: "rust::pkg:nmp-nip29/mod:group/enum:Membership",
  membershipInvited: "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Invited",
  membershipJoined: "rust::pkg:nmp-nip29/mod:group/enum:Membership/variant:Joined",

  /** A free function with three parameters, two of them navigable types. */
  simpleGroupModule: "rust::pkg:nmp-nip29/mod:simple_group",
  createSimpleGroup: "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group",
  createGroupIdParam: "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:group_id",
  createRelayParam: "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:relay",
  createOwnerParam: "rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group/param:owner",

  /** A method with parameters, carrying unresolved feedback in the fixture. */
  publishRequest: "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest",
  send: "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send",
  sendRelayParam: "rust::pkg:nmp-nip29/mod:publish/struct:PublishRequest/method:send/param:relay",

  /** The `RelayUrl` type-navigation target, and a field that references it. */
  relayModule: "rust::pkg:nmp-nip29/mod:relay",
  relayUrl: "rust::pkg:nmp-nip29/mod:relay/struct:RelayUrl",
  groupIdHome: "rust::pkg:nmp-nip29/mod:group/struct:GroupId/field:home",

  /** The one item whose required summary is missing, so it cannot be approved. */
  keyFingerprint: "rust::pkg:nmp-nip29/mod:identity/struct:KeyFingerprint",

  /** A removed branch, shown in its former actual location. */
  legacyModule: "rust::pkg:nmp-nip29/mod:legacy",
  legacyGroup: "rust::pkg:nmp-nip29/mod:legacy/struct:LegacyGroup",

  /** The changed enum carrying feedback in the fixture. */
  createSimpleGroupError: "rust::pkg:nmp-nip29/mod:simple_group/enum:CreateSimpleGroupError",

  /** Containers whose one-line summaries must appear in the tree. */
  cursorModule: "rust::pkg:nmp-nip29/mod:cursor",
  cursor: "rust::pkg:nmp-nip29/mod:cursor/struct:Cursor",
  groupStore: "rust::pkg:nmp-nip29/mod:store/trait:GroupStore",
} as const;

/** `frontend/fixtures/typescript-app.json` — the same model, another language. */
export const TS = {
  package: "ts::pkg:@nmp%2Fclient",
  nip29: "ts::pkg:@nmp%2Fclient/ns:nip29",
  groupStore: "ts::pkg:@nmp%2Fclient/ns:nip29/iface:GroupStore",
  load: "ts::pkg:@nmp%2Fclient/ns:nip29/iface:GroupStore/method:load",
  loadGroupIdParam: "ts::pkg:@nmp%2Fclient/ns:nip29/iface:GroupStore/method:load/param:groupId",
  simpleGroup: "ts::pkg:@nmp%2Fclient/ns:nip29/class:SimpleGroup",
  legacyGroup: "ts::pkg:@nmp%2Fclient/ns:legacy/class:LegacyGroup",
} as const;
