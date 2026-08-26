// A stand-in for `symbol-gate serve`, for looking at the app before the Rust
// server compiles.
//
// It speaks enough of docs/REVIEW-API.md to drive the real frontend from the
// real fixtures: the same bearer token in the URL fragment, the same version
// header, the same revision-and-digest checks on every mutation, and the same
// two-phase signing. It is not the product and it is not a test double — the
// contract suite runs against the Rust server. Delete it once that serves.

import { createServer } from "node:http";
import { readFile, readdir } from "node:fs/promises";
import { randomBytes } from "node:crypto";
import { extname, join, normalize } from "node:path";

const ROOT = new URL(".", import.meta.url).pathname;
const DIST = join(ROOT, "dist");
const FIXTURES = join(ROOT, "fixtures");
const TOKEN = randomBytes(32).toString("hex");
const API_VERSION = 1;

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".png": "image/png",
  ".ico": "image/x-icon",
};

const CSP =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; " +
  "font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; " +
  "frame-ancestors 'none'";

const fixtureName = process.env.SG_FIXTURE ?? "rust-nip29";
let session = JSON.parse(
  await readFile(join(FIXTURES, `${fixtureName}.json`), "utf8"),
);

// One issued event at a time, so a signed event this server never asked for is
// refused — the property that stops a browser choosing its own bytes to sign.
let issued = null;

const notes = new Map();
let presets = [
  { id: "examples", text: "Add examples to illustrate this further." },
  { id: "why", text: "Explain why this needs to exist instead of using an existing concept." },
  { id: "combine", text: "This distinction looks unnecessary. Can these concepts be combined?" },
  { id: "differs", text: "Explain how this differs from the closest existing concept." },
  { id: "name", text: "Find a name that makes the role obvious without this extra terminology." },
];

const json = (res, status, body) => {
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Cache-Control": "no-store",
  });
  res.end(JSON.stringify(body));
};

const fail = (res, status, code, message) =>
  json(res, status, {
    schema_version: 1,
    api_version: API_VERSION,
    error: { code, message, details: [] },
  });

const readBody = (req) =>
  new Promise((resolve, reject) => {
    let raw = "";
    req.on("data", (chunk) => {
      raw += chunk;
      if (raw.length > 4 * 1024 * 1024) reject(new Error("too large"));
    });
    req.on("end", () => {
      try {
        resolve(raw ? JSON.parse(raw) : {});
      } catch (err) {
        reject(err);
      }
    });
  });

const readiness = () => {
  const pending = [];
  const feedback = [];
  const incomplete = [];
  for (const item of session.session.items) {
    if (item.decision === "pending") pending.push(item.id);
    if (item.decision === "feedback_requested") feedback.push(item.id);
    if (!item.approvable) incomplete.push(item.id);
  }
  const parts = [];
  if (pending.length) parts.push(`${pending.length} item(s) are still pending`);
  if (feedback.length) parts.push(`${feedback.length} item(s) have unresolved feedback`);
  if (incomplete.length) parts.push(`${incomplete.length} item(s) are missing a required summary`);
  const ready = !parts.length;
  return {
    ready,
    pending,
    feedback_requested: feedback,
    incomplete,
    blocking_reason: ready ? null : parts.join("; "),
  };
};

const refreshed = () => {
  session.session.readiness = readiness();
  return session;
};

/** Refuse a mutation the client based on a session or a digest it no longer holds. */
const exact = (body) => {
  const item = session.session.items.find((i) => i.id === body.item_id);
  if (!item) return { code: "item_not_found", status: 404, message: "no such review item" };
  if (body.session_revision !== session.session.revision || body.item_digest !== item.digest) {
    return { code: "session_stale", status: 409, message: "the session moved on; refresh and try again" };
  }
  return { item };
};

const mutated = (item) => {
  session.session.revision += 1;
  return {
    schema_version: 1,
    api_version: API_VERSION,
    revision: session.session.revision,
    item,
    session_replaced: false,
  };
};

const streams = new Set();
const publish = (name, data) => {
  const frame = `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;
  for (const res of streams) res.write(frame);
};

const serveAsset = async (res, pathname) => {
  const safe = normalize(pathname).replace(/^(\.\.[/\\])+/, "");
  let file = join(DIST, safe);
  if (safe === "/" || !extname(safe)) file = join(DIST, "index.html");
  try {
    const bytes = await readFile(file);
    const type = TYPES[extname(file)] ?? "application/octet-stream";
    const headers = {
      "Content-Type": type,
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
      "Cache-Control": "no-store",
    };
    if (type.startsWith("text/html")) headers["Content-Security-Policy"] = CSP;
    res.writeHead(200, headers);
    res.end(bytes);
  } catch {
    res.writeHead(404).end("not found");
  }
};

const server = createServer(async (req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  const path = url.pathname;

  if (!path.startsWith("/api/")) return serveAsset(res, path);

  // The same guards the Rust server applies, in the same order.
  const isStream = path === "/api/v1/events";
  const presented =
    (req.headers.authorization ?? "").replace(/^Bearer\s+/i, "") ||
    (isStream ? url.searchParams.get("token") : null);
  const declared = req.headers["x-symbol-gate-api"] ?? (isStream ? url.searchParams.get("api") : null);

  if (declared != null && String(declared) !== String(API_VERSION)) {
    return fail(res, 400, "incompatible_version", "this build speaks review API v1");
  }
  if (!isStream && declared == null) {
    return fail(res, 400, "incompatible_version", "this build speaks review API v1");
  }
  if (presented !== TOKEN) {
    return fail(res, 401, "unauthorized", "a valid session token is required");
  }
  if (req.method === "POST") {
    const origin = req.headers.origin;
    if (!origin || origin !== `http://127.0.0.1:${server.address().port}`) {
      return fail(res, 403, "origin_rejected", "same-origin requests only");
    }
  }

  if (isStream) {
    res.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-store",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });
    res.write(`event: hello\ndata: ${JSON.stringify({ revision: session.session.revision })}\n\n`);
    streams.add(res);
    const beat = setInterval(() => res.write(":keepalive\n\n"), 20_000);
    req.on("close", () => {
      clearInterval(beat);
      streams.delete(res);
    });
    return;
  }

  let body = {};
  if (req.method === "POST") {
    try {
      body = await readBody(req);
    } catch {
      return fail(res, 400, "bad_request", "the request body is not valid JSON");
    }
  }

  switch (`${req.method} ${path}`) {
    case "GET /api/v1/session":
      return json(res, 200, refreshed());

    case "GET /api/v1/symbol": {
      const key = url.searchParams.get("key");
      const node = session.session.nodes.find((n) => n.key === key);
      if (!node) return fail(res, 404, "not_found", "no symbol with that canonical key");
      const ancestors = [];
      let cursor = node.parent_key;
      while (cursor) {
        const parent = session.session.nodes.find((n) => n.key === cursor);
        if (!parent) break;
        ancestors.push({ key: parent.key, name: parent.name, kind: parent.kind });
        cursor = parent.parent_key;
      }
      return json(res, 200, {
        ...node,
        ancestors,
        source: node.presence === "removed" ? "approved" : "current",
        in_projection: true,
        item_id: node.item_id,
      });
    }

    case "POST /api/v1/items/approve":
    case "POST /api/v1/items/unapprove":
    case "POST /api/v1/items/feedback":
    case "POST /api/v1/items/feedback/clear": {
      const found = exact(body);
      if (found.code) return fail(res, found.status, found.code, found.message);
      const { item } = found;
      if (path.endsWith("/approve")) {
        if (!item.approvable) {
          return fail(res, 422, "summary_missing", "this symbol needs a source-owned summary first");
        }
        item.decision = "approved";
        item.feedback = null;
      } else if (path.endsWith("/unapprove")) {
        item.decision = "pending";
      } else if (path.endsWith("/clear")) {
        item.decision = "pending";
        item.feedback = null;
      } else {
        const message = String(body.message ?? "").trim();
        if (!message) return fail(res, 400, "invalid_argument", "say what needs to change");
        item.decision = "feedback_requested";
        item.feedback = { message };
      }
      const result = mutated(item);
      refreshed();
      publish("session", {
        revision: session.session.revision,
        category: path.includes("feedback") ? "feedback" : "approval",
      });
      return json(res, 200, result);
    }

    case "GET /api/v1/notes": {
      const key = url.searchParams.get("key");
      const note = notes.get(key);
      return json(res, 200, {
        symbol_key: key,
        path: `.symbol-gate/notes/${(key ?? "").slice(0, 8)}.md`,
        exists: Boolean(note),
        revision: note ? note.revision : null,
        body: note ? note.body : "",
      });
    }

    case "POST /api/v1/notes/save": {
      const existing = notes.get(body.symbol_key);
      if ((existing?.revision ?? null) !== (body.base_revision ?? null)) {
        return fail(res, 409, "note_stale", "this note changed outside the browser");
      }
      const saved = { body: body.body ?? "", revision: randomBytes(16).toString("hex") };
      notes.set(body.symbol_key, saved);
      publish("note", { symbol_key: body.symbol_key, revision: saved.revision });
      return json(res, 200, {
        symbol_key: body.symbol_key,
        path: `.symbol-gate/notes/${String(body.symbol_key).slice(0, 8)}.md`,
        exists: true,
        revision: saved.revision,
        body: saved.body,
      });
    }

    case "GET /api/v1/presets":
      return json(res, 200, { presets });

    case "POST /api/v1/presets/save":
      presets = body.presets ?? [];
      return json(res, 200, { presets });

    case "POST /api/v1/rescan": {
      session.session.revision += 1;
      publish("session", { revision: session.session.revision, category: "rescan" });
      return json(res, 200, {
        schema_version: 1,
        api_version: API_VERSION,
        revision: session.session.revision,
        item: null,
        session_replaced: true,
      });
    }

    case "POST /api/v1/labels/set": {
      const node = session.session.nodes.find((n) => n.key === body.symbol_key);
      if (!node) return fail(res, 400, "invalid_argument", "no symbol with that canonical key");
      node.labels = body.values ?? [];
      session.session.revision += 1;
      // A label edit is part of the signed policy, so both digests move.
      session.session.policy.changed_since_signed = true;
      session.session.policy.changed_fields = ["labels"];
      publish("session", { revision: session.session.revision, category: "labels" });
      return json(res, 200, {
        schema_version: 1,
        api_version: API_VERSION,
        revision: session.session.revision,
        item: null,
        session_replaced: true,
      });
    }

    case "POST /api/v1/sign/prepare": {
      const state = refreshed().session;
      if (!state.readiness.ready) {
        return json(res, 200, {
          state: "blocked",
          readiness: state.readiness,
          message: state.readiness.blocking_reason,
        });
      }
      if (state.mode === "baseline" && !body.accept_baseline) {
        return json(res, 200, {
          state: "blocked",
          readiness: state.readiness,
          message: "adopting the existing surface as a baseline must be explicit",
        });
      }
      if (state.policy.changed_since_signed && !body.accept_policy_change) {
        return json(res, 200, {
          state: "blocked",
          readiness: state.readiness,
          message: `the extraction policy changed: ${state.policy.changed_fields.join(", ")}`,
        });
      }
      issued = {
        kind: 29999,
        created_at: Math.floor(Date.now() / 1000),
        tags: [
          ["d", state.repository.id],
          ["symbol-gate", "v1"],
        ],
        content: JSON.stringify({
          format_version: 1,
          repository_id: state.repository.id,
          approval_kind: state.mode,
          policy_sha256: state.policy.digest,
          surface_sha256: state.surface_digest,
          sequence: 1,
        }),
      };
      publish("signing", { state: "started", message: "waiting for the reviewer to sign" });
      return json(res, 200, {
        state: "ready",
        unsigned_event: issued,
        session_revision: state.revision,
      });
    }

    case "POST /api/v1/sign/complete": {
      const event = body.event ?? {};
      const same =
        issued &&
        issued.kind === event.kind &&
        issued.created_at === event.created_at &&
        issued.content === event.content &&
        JSON.stringify(issued.tags) === JSON.stringify(event.tags);
      if (!same) {
        publish("signing", { state: "failed", message: "not the event this session issued" });
        return json(res, 200, {
          state: "signature_invalid",
          message: "the signed event is not the one this review session issued",
        });
      }
      issued = null;
      session.session.revision += 1;
      session.session.policy.changed_since_signed = false;
      session.session.policy.changed_fields = [];
      publish("signing", { state: "succeeded", message: "the surface was signed" });
      return json(res, 200, {
        state: "signed",
        surface_digest: session.session.surface_digest,
        sequence: 1,
        signer_pubkey: event.pubkey ?? "npub1unknown",
        revision: session.session.revision,
      });
    }

    default:
      return fail(res, 404, "not_found", "no such API route");
  }
});

server.listen(0, "127.0.0.1", async () => {
  const { port } = server.address();
  const available = (await readdir(FIXTURES))
    .filter((f) => f.endsWith(".json"))
    .map((f) => f.replace(/\.json$/, ""));
  console.log(`fixture:   ${fixtureName}  (SG_FIXTURE=<name>, one of: ${available.join(", ")})`);
  console.log(`review at: http://127.0.0.1:${port}/#t=${TOKEN}`);
});
