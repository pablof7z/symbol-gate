#!/usr/bin/env node
/**
 * Local-only mock of the review API, for previewing frontend changes without
 * building the Rust server. Never shipped, never imported by the bundle, and
 * never a stand-in for `docs/REVIEW-API.md` conformance — it exists purely so
 * `npm run dev` has something to talk to.
 *
 * Serves one fixture from `fixtures/` (real `SessionResponse` documents, the
 * same ones the Rust tests and the frontend tests use) as authoritative
 * in-memory state, accepts every mutation the client can send, and pushes a
 * `session` SSE event after each one so the running UI refetches exactly like
 * it would against the real server. Auth is not checked beyond "a bearer token
 * was present" — this only ever listens on 127.0.0.1.
 *
 * Usage: `FIXTURE=large-surface node dev-mock-server.mjs` (default: large-surface)
 */

import { createServer } from "node:http";
import { readFileSync, existsSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { fileURLToPath } from "node:url";
import path from "node:path";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIXTURE = process.env.FIXTURE ?? "large-surface";
const PORT = Number(process.env.MOCK_PORT ?? 5174);

function loadFixture(name) {
  const dir = path.join(__dirname, "fixtures");
  const jsonPath = path.join(dir, `${name}.json`);
  const gzPath = path.join(dir, `${name}.json.gz`);
  if (existsSync(jsonPath)) return JSON.parse(readFileSync(jsonPath, "utf8"));
  return JSON.parse(gunzipSync(readFileSync(gzPath)).toString("utf8"));
}

const fixture = loadFixture(FIXTURE);
const initial = fixture.session;

const state = {
  repository: initial.repository,
  mode: initial.mode,
  revision: initial.revision,
  surface_digest: initial.surface_digest,
  policy: initial.policy,
  nodes: initial.nodes,
  items: new Map(initial.items.map((item) => [item.id, { ...item }])),
  notes: new Map(),
  presets: [
    { id: "p1", text: "This symbol has no source-owned summary. Add a doc comment and rescan." },
    { id: "p2", text: "The name doesn't match what this actually does — please clarify." },
  ],
};

const nodesByKey = new Map(state.nodes.map((n) => [n.key, n]));

console.log(
  `[mock] fixture "${FIXTURE}": ${state.nodes.length} nodes, ${state.items.size} items, mode=${state.mode}`,
);

// --- SSE -------------------------------------------------------------------

const sseClients = new Set();

function broadcast(event, data) {
  const frame = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
  for (const res of sseClients) res.write(frame);
}

function bumpRevision(category) {
  state.revision += 1;
  broadcast("session", { revision: state.revision, category });
  return state.revision;
}

// --- readiness ---------------------------------------------------------

function computeReadiness() {
  const pending = [];
  const feedback_requested = [];
  const incomplete = [];
  for (const item of state.items.values()) {
    if (item.decision === "pending") pending.push(item.id);
    if (item.decision === "feedback_requested") feedback_requested.push(item.id);
    if (item.completeness.state !== "complete") incomplete.push(item.id);
  }
  const ready = pending.length === 0 && feedback_requested.length === 0;
  const parts = [];
  if (pending.length) parts.push(`${pending.length} item${pending.length === 1 ? "" : "s"} pending`);
  if (feedback_requested.length)
    parts.push(`${feedback_requested.length} awaiting feedback resolution`);
  return {
    ready,
    pending,
    feedback_requested,
    incomplete,
    blocking_reason: ready ? null : parts.join(", "),
  };
}

function sessionResponse() {
  return {
    state: "ready",
    schema_version: 1,
    api_version: 1,
    session: {
      repository: state.repository,
      mode: state.mode,
      revision: state.revision,
      surface_digest: state.surface_digest,
      // The page composes the statement it signs, and these two values are the
      // only parts of it that come from stored approval evidence.
      approval: initial.approval ?? { next_sequence: 1, previous_surface_digest: null },
      policy: state.policy,
      readiness: computeReadiness(),
      nodes: state.nodes,
      items: [...state.items.values()],
    },
  };
}

// --- helpers -------------------------------------------------------------

function sendJson(res, status, body) {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "Content-Type": "application/json",
    "Content-Length": Buffer.byteLength(payload),
  });
  res.end(payload);
}

function errorEnvelope(code, message) {
  return { schema_version: 1, api_version: 1, error: { code, message, details: [] } };
}

function mutationResult(item) {
  return { schema_version: 1, api_version: 1, revision: state.revision, item, session_replaced: false };
}

async function readBody(req) {
  const chunks = [];
  for await (const chunk of req) chunks.push(chunk);
  if (chunks.length === 0) return {};
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

function requireItem(res, id) {
  const item = state.items.get(id);
  if (!item) {
    sendJson(res, 404, errorEnvelope("item_not_found", `No item with id ${id}`));
    return null;
  }
  return item;
}

function ancestorsOf(key) {
  const chain = [];
  let current = nodesByKey.get(key)?.parent_key ?? null;
  const seen = new Set([key]);
  while (current !== null && !seen.has(current)) {
    seen.add(current);
    const node = nodesByKey.get(current);
    if (!node) break;
    chain.push({ key: node.key, name: node.name, kind: node.kind });
    current = node.parent_key;
  }
  return chain;
}

// --- server ----------------------------------------------------------------

const server = createServer(async (req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`);
  const p = url.pathname;

  if (p === "/api/v1/events") {
    res.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
    });
    res.write(`event: hello\ndata: ${JSON.stringify({ revision: state.revision })}\n\n`);
    sseClients.add(res);
    const heartbeat = setInterval(() => res.write(": ping\n\n"), 20000);
    req.on("close", () => {
      clearInterval(heartbeat);
      sseClients.delete(res);
    });
    return;
  }

  if (req.method === "GET" && p === "/api/v1/session") {
    sendJson(res, 200, sessionResponse());
    return;
  }

  if (req.method === "GET" && p === "/api/v1/symbol") {
    const key = url.searchParams.get("key") ?? "";
    const node = nodesByKey.get(key);
    if (!node) {
      sendJson(res, 404, errorEnvelope("item_not_found", `No symbol ${key}`));
      return;
    }
    sendJson(res, 200, {
      key: node.key,
      name: node.name,
      kind: node.kind,
      visibility: node.visibility,
      summary: node.summary,
      shape: node.shape,
      type_references: node.type_references,
      labels: node.labels,
      ancestors: ancestorsOf(node.key),
      source: "current",
      in_projection: true,
      item_id: node.item_id,
      extended_documentation: node.extended_documentation ?? null,
      doc_links: node.doc_links ?? [],
    });
    return;
  }

  if (req.method === "GET" && p === "/api/v1/notes") {
    const key = url.searchParams.get("key") ?? "";
    const note = state.notes.get(key);
    sendJson(
      res,
      200,
      note ?? { symbol_key: key, path: `notes/${encodeURIComponent(key)}.md`, exists: false, revision: null, body: "" },
    );
    return;
  }

  if (req.method === "POST" && p === "/api/v1/notes/save") {
    const body = await readBody(req);
    const revision = `mock-${Date.now().toString(16)}`;
    const note = {
      symbol_key: body.symbol_key,
      path: `notes/${encodeURIComponent(body.symbol_key)}.md`,
      exists: true,
      revision,
      body: body.body,
    };
    state.notes.set(body.symbol_key, note);
    sendJson(res, 200, note);
    return;
  }

  if (req.method === "GET" && p === "/api/v1/presets") {
    sendJson(res, 200, { presets: state.presets });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/presets/save") {
    const body = await readBody(req);
    state.presets = body.presets;
    sendJson(res, 200, { presets: state.presets });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/items/approve") {
    const body = await readBody(req);
    const item = requireItem(res, body.item_id);
    if (!item) return;
    item.decision = "approved";
    const revision = bumpRevision("approval");
    sendJson(res, 200, { ...mutationResult(item), revision });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/items/unapprove") {
    const body = await readBody(req);
    const item = requireItem(res, body.item_id);
    if (!item) return;
    item.decision = "pending";
    const revision = bumpRevision("approval");
    sendJson(res, 200, { ...mutationResult(item), revision });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/items/feedback") {
    const body = await readBody(req);
    const item = requireItem(res, body.item_id);
    if (!item) return;
    item.decision = "feedback_requested";
    item.feedback = { message: body.message };
    const revision = bumpRevision("feedback");
    sendJson(res, 200, { ...mutationResult(item), revision });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/items/feedback/clear") {
    const body = await readBody(req);
    const item = requireItem(res, body.item_id);
    if (!item) return;
    item.decision = "pending";
    item.feedback = null;
    const revision = bumpRevision("feedback");
    sendJson(res, 200, { ...mutationResult(item), revision });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/labels/set") {
    const body = await readBody(req);
    const node = nodesByKey.get(body.symbol_key);
    if (!node) {
      sendJson(res, 404, errorEnvelope("item_not_found", `No symbol ${body.symbol_key}`));
      return;
    }
    node.labels = body.values;
    const revision = bumpRevision("labels");
    const item = node.item_id ? state.items.get(node.item_id) ?? null : null;
    sendJson(res, 200, { ...mutationResult(item), revision });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/rescan") {
    bumpRevision("rescan");
    sendJson(res, 200, { ...mutationResult(null) });
    return;
  }

  if (req.method === "POST" && p === "/api/v1/sign") {
    sendJson(res, 200, {
      state: "blocked",
      readiness: computeReadiness(),
      message: "Mock dev server: signing is not implemented here.",
    });
    return;
  }

  sendJson(res, 404, errorEnvelope("not_found", `No mock handler for ${req.method} ${p}`));
});

server.listen(PORT, "127.0.0.1", () => {
  console.log(`[mock] listening on http://127.0.0.1:${PORT}`);
});
