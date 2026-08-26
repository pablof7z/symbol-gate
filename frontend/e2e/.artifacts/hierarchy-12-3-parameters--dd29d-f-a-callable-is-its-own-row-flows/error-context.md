# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: specs/hierarchy.spec.ts >> 12.3 parameters as first-class rows >> every named parameter of a callable is its own row
- Location: e2e/specs/hierarchy.spec.ts:89:3

# Error details

```
Test timeout of 60000ms exceeded.
```

```
Error: locator.scrollIntoViewIfNeeded: Test timeout of 60000ms exceeded.
Call log:
  - waiting for locator('[role="treeitem"][data-key="rust::pkg:nmp-nip29/mod:simple_group/fn:create_simple_group"]')

```

# Page snapshot

```yaml
- generic [ref=e3]:
  - banner [ref=e4]:
    - heading "nostr-mesh-protocol" [level=1] [ref=e5]
    - button "Search symbols" [ref=e6] [cursor=pointer]
    - generic [ref=e8]:
      - button "Sign" [disabled] [ref=e9]
      - status
  - generic [ref=e10]:
    - tree "Symbol review surface" [ref=e14]:
      - treeitem "nmp-nip29, package, Relay addressing and NIP-29 group vocabulary." [expanded] [level=1] [ref=e15]:
        - generic [ref=e16] [cursor=pointer]: ▾
        - generic [ref=e17]: nmp-nip29
        - generic [ref=e18]: package
        - generic [ref=e19]: Relay addressing and NIP-29 group vocabulary.
      - 'treeitem "PROTOCOL_VERSION: u32, constant, The wire protocol version this crate speaks." [level=2] [ref=e20]':
        - generic [ref=e21]: PROTOCOL_VERSION
        - generic [ref=e22]: ": u32"
        - generic [ref=e23]: constant
        - generic [ref=e24]: The wire protocol version this crate speaks.
      - 'treeitem "DEFAULT_RELAY_HOST: &''static str, static, The default relay used when a request names none." [level=2] [ref=e25]':
        - generic [ref=e26]: DEFAULT_RELAY_HOST
        - generic [ref=e27]: ": &'static str"
        - generic [ref=e28]: static
        - generic [ref=e29]: The default relay used when a request names none.
      - treeitem "added, cursor, module, Borrowed positions inside a page of results." [expanded] [level=2] [ref=e30]:
        - generic [ref=e31] [cursor=pointer]: ▾
        - generic [ref=e32]: +
        - generic [ref=e33]: cursor
        - generic [ref=e34]: module
        - generic [ref=e35]: Borrowed positions inside a page of results.
      - treeitem "changed, Cursor, struct, A borrowed position inside a page of results." [expanded] [level=3] [ref=e36]:
        - generic [ref=e37] [cursor=pointer]: ▾
        - generic [ref=e38]: ∼
        - generic [ref=e39]: Cursor
        - generic [ref=e40]: struct
        - generic [ref=e41]: A borrowed position inside a page of results.
      - treeitem "'a, lifetime parameter" [level=4] [ref=e42]:
        - generic [ref=e43]: "'a"
        - generic [ref=e44]: lifetime parameter
      - 'treeitem "T: Sized, type parameter" [level=4] [ref=e45]':
        - generic [ref=e46]: T
        - generic [ref=e47]: ": Sized"
        - generic [ref=e48]: type parameter
      - 'treeitem "remaining: &''a [T], field, Items still to be yielded." [level=4] [ref=e49]':
        - generic [ref=e50]: remaining
        - generic [ref=e51]: ": &'a [T]"
        - generic [ref=e52]: field
        - generic [ref=e53]: Items still to be yielded.
      - 'treeitem "offset: usize, field, Zero-based index of the next item." [level=4] [ref=e54]':
        - generic [ref=e55]: offset
        - generic [ref=e56]: ": usize"
        - generic [ref=e57]: field
        - generic [ref=e58]: Zero-based index of the next item.
      - treeitem "group, module, NIP-29 group identity." [expanded] [level=2] [ref=e59]:
        - generic [ref=e60] [cursor=pointer]: ▾
        - generic [ref=e61]: group
        - generic [ref=e62]: module
        - generic [ref=e63]: NIP-29 group identity.
      - treeitem "GroupId, struct, A group identifier scoped to the relay that hosts it." [level=3] [ref=e64]:
        - generic [ref=e65] [cursor=pointer]: ▸
        - generic [ref=e66]: GroupId
        - generic [ref=e67]: struct
        - generic [ref=e68]: A group identifier scoped to the relay that hosts it.
      - treeitem "changed, Membership, enum, labels groups, How a public key relates to a group." [expanded] [level=3] [ref=e69]:
        - generic [ref=e70] [cursor=pointer]: ▾
        - generic [ref=e71]: ∼
        - generic [ref=e72]: Membership
        - generic [ref=e73]: enum
        - generic [ref=e74]: groups
        - generic [ref=e75]: How a public key relates to a group.
      - treeitem "changed, Invited(PublicKey, EventId), Invited by the owner, with the invite event that says so." [level=4] [ref=e76]:
        - generic [ref=e77]: ∼
        - generic [ref=e78]: Invited
        - generic [ref=e79]:
          - text: (
          - button "Go to type PublicKey" [ref=e80] [cursor=pointer]: PublicKey
          - text: ","
          - button "Go to type EventId" [ref=e81] [cursor=pointer]: EventId
          - text: )
        - generic [ref=e82]: Invited by the owner, with the invite event that says so.
      - treeitem "JoinedPublicKey, An accepted member." [level=4] [ref=e83]:
        - generic [ref=e84]: Joined
        - button "Go to type PublicKey" [ref=e86] [cursor=pointer]: PublicKey
        - generic [ref=e87]: An accepted member.
      - treeitem "Banned, enum variant, Refused entry until the ban is lifted." [level=4] [ref=e88]:
        - generic [ref=e89]: Banned
        - generic [ref=e90]: enum variant
        - generic [ref=e91]: Refused entry until the ban is lifted.
      - treeitem "added, identity, module, Public key identity and event identifiers., approved" [expanded] [level=2] [ref=e92]:
        - generic [ref=e93] [cursor=pointer]: ▾
        - generic [ref=e94]: +
        - generic [ref=e95]: identity
        - generic [ref=e96]: module
        - generic [ref=e97]: Public key identity and event identifiers.
        - generic [ref=e98]: ✓
      - 'treeitem "added, EventId: [u8; 32], type alias, The 32-byte identifier of a signed event., approved" [level=3] [ref=e100]':
        - generic [ref=e101]: +
        - generic [ref=e102]: EventId
        - generic [ref=e103]: ": [u8; 32]"
        - generic [ref=e104]: type alias
        - generic [ref=e105]: The 32-byte identifier of a signed event.
        - generic [ref=e106]: ✓
      - treeitem "added, KeyFingerprint, struct, summary missing" [level=3] [ref=e108]:
        - generic [ref=e109]: +
        - generic [ref=e110]: KeyFingerprint
        - generic [ref=e111]: struct
        - generic [ref=e112]: summary missing
      - treeitem "added, PublicKey, struct, A 32-byte Nostr public key." [expanded] [level=3] [ref=e113]:
        - generic [ref=e114] [cursor=pointer]: ▾
        - generic [ref=e115]: +
        - generic [ref=e116]: PublicKey
        - generic [ref=e117]: struct
        - generic [ref=e118]: A 32-byte Nostr public key.
      - 'treeitem "added, bytes: [u8; 32], field, Raw key material, always exactly 32 bytes." [level=4] [ref=e119]':
        - generic [ref=e120]: +
        - generic [ref=e121]: bytes
        - generic [ref=e122]: ": [u8; 32]"
        - generic [ref=e123]: field
        - generic [ref=e124]: Raw key material, always exactly 32 bytes.
      - treeitem "removed, legacy, module, Pre-NIP-29 group shapes retained for migration." [expanded] [level=2] [ref=e125]:
        - generic [ref=e126] [cursor=pointer]: ▾
        - generic [ref=e127]: −
        - generic [ref=e128]: legacy
        - generic [ref=e129]: module
        - generic [ref=e130]: Pre-NIP-29 group shapes retained for migration.
      - treeitem "removed, LegacyGroup, struct, A group as it was modelled before NIP-29., approved" [expanded] [level=3] [ref=e131]:
        - generic [ref=e132] [cursor=pointer]: ▾
        - generic [ref=e133]: −
        - generic [ref=e134]: LegacyGroup
        - generic [ref=e135]: struct
        - generic [ref=e136]: A group as it was modelled before NIP-29.
        - generic [ref=e137]: ✓
      - 'treeitem "removed, id: String, field, Unscoped group name." [level=4] [ref=e139]':
        - generic [ref=e140]: −
        - generic [ref=e141]: id
        - generic [ref=e142]: ": String"
        - generic [ref=e143]: field
        - generic [ref=e144]: Unscoped group name.
      - 'treeitem "removed, relay: String, field, Relay host, before relay addresses were a type." [level=4] [ref=e145]':
        - generic [ref=e146]: −
        - generic [ref=e147]: relay
        - generic [ref=e148]: ": String"
        - generic [ref=e149]: field
        - generic [ref=e150]: Relay host, before relay addresses were a type.
      - treeitem "removed, migrate_legacy -> GroupId, Rewrite a legacy group as a NIP-29 group identity." [expanded] [level=3] [ref=e151]:
        - generic [ref=e152] [cursor=pointer]: ▾
        - generic [ref=e153]: −
        - generic [ref=e154]: migrate_legacy
        - generic [ref=e155]: "-> GroupId"
        - generic [ref=e156]: Rewrite a legacy group as a NIP-29 group identity.
      - 'treeitem "removed, source: LegacyGroup, parameter" [level=4] [ref=e157]':
        - generic [ref=e158]: −
        - generic [ref=e159]: source
        - generic [ref=e160]: ": LegacyGroup"
        - generic [ref=e161]: parameter
      - treeitem "publish, module, Publishing requests and receipts." [expanded] [level=2] [ref=e162]:
        - generic [ref=e163] [cursor=pointer]: ▾
        - generic [ref=e164]: publish
        - generic [ref=e165]: module
        - generic [ref=e166]: Publishing requests and receipts.
      - treeitem "added, PublishReceipt, struct, Proof that a relay accepted a published event." [expanded] [level=3] [ref=e167]:
        - generic [ref=e168] [cursor=pointer]: ▾
        - generic [ref=e169]: +
        - generic [ref=e170]: PublishReceipt
        - generic [ref=e171]: struct
        - generic [ref=e172]: Proof that a relay accepted a published event.
      - 'treeitem "added, event_id: EventId, field, Identifier the relay assigned to the accepted event." [level=4] [ref=e173]':
        - generic [ref=e174]: +
        - generic [ref=e175]: event_id
        - generic [ref=e176]:
          - text: ":"
          - button "Go to type EventId" [ref=e177] [cursor=pointer]: EventId
        - generic [ref=e178]: field
        - generic [ref=e179]: Identifier the relay assigned to the accepted event.
      - treeitem "PublishRequest, struct, labels publish, A request to publish an event to a relay set." [expanded] [level=3] [ref=e180]:
        - generic [ref=e181] [cursor=pointer]: ▾
        - generic [ref=e182]: PublishRequest
        - generic [ref=e183]: struct
        - generic [ref=e184]: publish
        - generic [ref=e185]: A request to publish an event to a relay set.
      - 'treeitem "created_at: TimestampMillis, field, When the request was built." [level=4] [ref=e186]':
        - generic [ref=e187]: created_at
        - generic [ref=e188]: ": TimestampMillis"
        - generic [ref=e189]: field
        - generic [ref=e190]: When the request was built.
      - 'treeitem "relays: Vec<RelayUrl>, field, Relays the event is offered to." [level=4] [ref=e191]':
        - generic [ref=e192]: relays
        - generic [ref=e193]:
          - text: ": Vec<"
          - button "Go to type RelayUrl" [ref=e194] [cursor=pointer]: RelayUrl
          - text: ">"
        - generic [ref=e195]: field
        - generic [ref=e196]: Relays the event is offered to.
      - 'treeitem "relay_count: usize, property, Number of relays this request fans out to." [level=4] [ref=e197]':
        - generic [ref=e198]: relay_count
        - generic [ref=e199]: ": usize"
        - generic [ref=e200]: property
        - generic [ref=e201]: Number of relays this request fans out to.
      - treeitem "changed, send -> PublishReceipt, Offer this request to the relay set and await one receipt., feedback requested" [expanded] [level=4] [ref=e202]:
        - generic [ref=e203] [cursor=pointer]: ▾
        - generic [ref=e204]: ∼
        - generic [ref=e205]: send
        - generic [ref=e206]:
          - text: "->"
          - button "Go to type PublishReceipt" [ref=e207] [cursor=pointer]: PublishReceipt
        - generic [ref=e208]: Offer this request to the relay set and await one receipt.
        - generic [ref=e209]: ✎
      - 'treeitem "changed, relay: Option<RelayUrl>, parameter, Relay to prefer, or every configured relay when absent." [level=5] [ref=e211]':
        - generic [ref=e212]: ∼
        - generic [ref=e213]: relay
        - generic [ref=e214]:
          - text: ": Option<"
          - button "Go to type RelayUrl" [ref=e215] [cursor=pointer]: RelayUrl
          - text: ">"
        - generic [ref=e216]: parameter
        - generic [ref=e217]: Relay to prefer, or every configured relay when absent.
      - 'treeitem "added, include_origin: bool, parameter, Whether the originating relay is added to the set." [level=5] [ref=e218]':
        - generic [ref=e219]: +
        - generic [ref=e220]: include_origin
        - generic [ref=e221]: ": bool"
        - generic [ref=e222]: parameter
        - generic [ref=e223]: Whether the originating relay is added to the set.
    - separator "Resize the selected-symbol panel" [ref=e224]
    - region "Selected symbol" [ref=e226]:
      - paragraph [ref=e227]: Select a symbol.
  - region "Notifications (F8)":
    - list
```

# Test source

```ts
  1   | /**
  2   |  * The tree is the product — `tasks.md` 12.1, 12.2, 12.3.
  3   |  *
  4   |  * These three acceptance items are the ones a reviewer notices first: is the
  5   |  * actual hierarchy there, do context-bearing symbols carry their own summaries,
  6   |  * and are parameters real rows rather than a detail buried in a signature.
  7   |  */
  8   | 
  9   | import { expect, test } from "../harness/test.ts";
  10  | import { RUST } from "../harness/keys.ts";
  11  | import { loadSession } from "../harness/fixtures.ts";
  12  | 
  13  | test.describe("12.1 the complete actual context of a changed chain", () => {
  14  |   test("crate → module → enum → variant is all visible at once", async ({ app }) => {
  15  |     // Every ancestor of the changed variant, from the crate root down.
  16  |     const chain = [RUST.crate, RUST.groupModule, RUST.membership, RUST.membershipInvited];
  17  | 
  18  |     for (const key of chain) {
  19  |       const row = app.tree.row(key);
  20  |       await row.scrollIntoViewIfNeeded();
  21  |       await expect(row, `${key} must be a row in the tree`).toBeVisible();
  22  |     }
  23  | 
  24  |     // Depth is the actual source depth: crate 1, module 2, enum 3, variant 4.
  25  |     for (const [at, key] of chain.entries()) {
  26  |       await expect(app.tree.row(key)).toHaveAttribute("aria-level", String(at + 1));
  27  |     }
  28  |   });
  29  | 
  30  |   test("the changed variant's unchanged siblings are present as context", async ({ app }) => {
  31  |     // Rule 6 of the projection: a visible enum brings its direct variants.
  32  |     await expect(app.tree.row(RUST.membershipJoined)).toBeVisible();
  33  |     // Context is selectable but never approvable.
  34  |     await app.tree.select(RUST.membershipJoined);
  35  |     await expect(app.inspector.approve).toHaveCount(0);
  36  |   });
  37  | 
  38  |   test("a removed branch appears in its former actual location", async ({ app }) => {
  39  |     const removed = app.tree.row(RUST.legacyGroup);
  40  |     await removed.scrollIntoViewIfNeeded();
  41  |     await expect(removed).toBeVisible();
  42  |     // Under the module it belonged to, not in a "Removed" section.
  43  |     await expect(app.tree.row(RUST.legacyModule)).toBeVisible();
  44  |     expect(await app.tree.accessibleName(RUST.legacyGroup)).toContain("removed");
  45  |   });
  46  | 
  47  |   test("every key the specs name is present in the fixture", async () => {
  48  |     // Guards the whole suite: a regenerated fixture that drops a symbol should
  49  |     // fail here once, loudly, rather than in fifteen places obscurely.
  50  |     const session = loadSession("rust-nip29");
  51  |     const present = new Set(session.nodes.map((node) => node.key));
  52  |     const missing = Object.values(RUST).filter((key) => !present.has(key));
  53  |     expect(missing).toEqual([]);
  54  |   });
  55  | });
  56  | 
  57  | test.describe("12.2 one-line summaries directly in the tree", () => {
  58  |   const containers = [
  59  |     { key: RUST.crate, summary: "Relay addressing and NIP-29 group vocabulary." },
  60  |     { key: RUST.cursorModule, summary: "Borrowed positions inside a page of results." },
  61  |     { key: RUST.cursor, summary: "A borrowed position inside a page of results." },
  62  |     { key: RUST.membership, summary: "How a public key relates to a group." },
  63  |     { key: RUST.relayUrl, summary: "A validated relay websocket address, always carried by value." },
  64  |     { key: RUST.groupStore, summary: "The contract a group store must satisfy." },
  65  |   ];
  66  | 
  67  |   for (const { key, summary } of containers) {
  68  |     test(`${key.split("/").pop() ?? key} shows its summary on its own row`, async ({ app }) => {
  69  |       const row = app.tree.row(key);
  70  |       await row.scrollIntoViewIfNeeded();
  71  |       // In the row's rendered text, not only in a tooltip or the inspector.
  72  |       await expect(row).toContainText(summary);
  73  |       // And exposed to assistive technology on the same row.
  74  |       expect(await app.tree.accessibleName(key)).toContain(summary);
  75  |     });
  76  |   }
  77  | 
  78  |   test("a required summary that is missing is stated plainly, not hidden", async ({ app }) => {
  79  |     const row = app.tree.row(RUST.keyFingerprint);
  80  |     await row.scrollIntoViewIfNeeded();
  81  |     // The symbol is still shown. It is never hidden for lacking a summary.
  82  |     await expect(row).toBeVisible();
  83  |     await expect(row).toContainText("summary missing");
  84  |     expect(await app.tree.accessibleName(RUST.keyFingerprint)).toContain("summary missing");
  85  |   });
  86  | });
  87  | 
  88  | test.describe("12.3 parameters as first-class rows", () => {
  89  |   test("every named parameter of a callable is its own row", async ({ app }) => {
  90  |     const params = [RUST.createGroupIdParam, RUST.createRelayParam, RUST.createOwnerParam];
  91  | 
> 92  |     await app.tree.row(RUST.createSimpleGroup).scrollIntoViewIfNeeded();
      |                                                ^ Error: locator.scrollIntoViewIfNeeded: Test timeout of 60000ms exceeded.
  93  |     for (const key of params) {
  94  |       const row = app.tree.row(key);
  95  |       await row.scrollIntoViewIfNeeded();
  96  |       await expect(row, `${key} must be its own tree row`).toBeVisible();
  97  |       // A child of the callable, one level deeper.
  98  |       await expect(row).toHaveAttribute("aria-level", "4");
  99  |     }
  100 |   });
  101 | 
  102 |   test("a parameter row carries its declared type inline", async ({ app }) => {
  103 |     const row = app.tree.row(RUST.createRelayParam);
  104 |     await row.scrollIntoViewIfNeeded();
  105 |     await expect(row).toContainText("relay");
  106 |     await expect(row).toContainText("RelayUrl");
  107 |   });
  108 | 
  109 |   test("a method's parameters sit under the method, not under its type", async ({ app }) => {
  110 |     await app.tree.row(RUST.send).scrollIntoViewIfNeeded();
  111 |     const method = await app.tree.row(RUST.send).getAttribute("aria-level");
  112 |     const param = await app.tree.row(RUST.sendRelayParam).getAttribute("aria-level");
  113 |     expect(Number(param)).toBe(Number(method) + 1);
  114 |   });
  115 | });
  116 | 
```