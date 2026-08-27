/**
 * A stand-in for `symbol-gate review`, honest enough to test against.
 *
 * ## Why a real server rather than `page.route()`
 *
 * Two requirements make interception the wrong tool here:
 *
 * - `GET /api/v1/events` is a `text/event-stream` the test has to *push into*
 *   mid-test. `route.fulfill()` delivers one complete buffered body; it cannot
 *   hold a socket open.
 * - The bundle and the API must be **same-origin**, because the client sends
 *   `mode: "same-origin"` and the CSP is `connect-src 'self'`. Serving the
 *   bundle from one origin and faking the API from another would quietly
 *   disable both.
 *
 * So this serves the built bundle from `frontend/dist` *and* `/api/v1/*` from
 * one `127.0.0.1` origin, with the real CSP header and the real revision/digest
 * guards. If the application forgets `X-Symbol-Gate-Api`, every spec fails —
 * which is the point. There is no request-level auth to enforce: the product's
 * whole access-control story is binding to `127.0.0.1`, same as the real
 * server.
 *
 * ## What it deliberately does not do
 *
 * It never invents review data. Sessions come from `frontend/fixtures/`, and
 * every mutation goes through {@link SessionModel}, which cannot touch a second
 * item digest.
 */

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { loadFixture, loadSession } from "./fixtures.ts";
import type { FixtureName } from "./fixtures.ts";
import { SessionModel } from "./session-model.ts";
import type { MutationTarget } from "./session-model.ts";
import { API_VERSION, API_VERSION_HEADER, SCHEMA_VERSION } from "./wire.ts";
import type {
  BlockingView,
  NoteView,
  Preset,
  SessionEventCategory,
  SessionView,
  SignResult,
  SymbolView,
  WireErrorCode,
} from "./wire.ts";

/** The exact policy `docs/REVIEW-API.md` § Content Security Policy specifies. */
export const CONTENT_SECURITY_POLICY =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; " +
  "font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; " +
  "frame-ancestors 'none'";

/** The production bundle the stub serves. */
const DIST_DIR = fileURLToPath(new URL("../../dist/", import.meta.url));

/** One request the app made, kept so specs can assert the exact API traffic. */
export interface RecordedRequest {
  method: string;
  path: string;
  /** Parsed JSON body for a `POST`; `undefined` for reads. */
  body?: unknown;
  /** Present when the stub refused the request. */
  refusedWith?: WireErrorCode;
}

/** How the stub should answer the next `/sign`, once its guards have passed. */
export type SignOutcome = SignResult["state"];

/** Options for {@link startStubServer}. */
export interface StubOptions {
  /** Which `frontend/fixtures/` payload to serve. Default `rust-nip29`. */
  fixture?: FixtureName;
  /** An explicit session, for tests that need one shaped by hand. */
  session?: SessionView;
  /** Serve the blocking screen instead of a session. */
  blocked?: BlockingView;
  /** The reviewer's user-local feedback presets. */
  presets?: Preset[];
  /** Pre-existing symbol notes, keyed by canonical symbol key. */
  notes?: Record<string, string>;
}

/** A running stub, and the controls a spec drives it with. */
export interface StubServer {
  /** `http://127.0.0.1:<port>`. */
  readonly origin: string;
  /** The URL to open, the plain path the CLI opens — no fragment, no query. */
  readonly appUrl: string;
  /** The live session state. */
  readonly session: SessionModel;
  /** Every API request the app has made, in order. */
  readonly requests: RecordedRequest[];

  /** Push one server-sent event to every open stream. */
  pushEvent(event: "hello" | "session" | "note" | "signing", data: unknown): void;
  /** Announce a session change the way a real mutation would. */
  announceSession(category: SessionEventCategory): void;
  /** How many event streams are currently open. */
  openStreams(): number;

  /**
   * The projection the next rescan will produce.
   *
   * `/rescan` and the mandatory pre-sign rescan both consume it. Setting it is
   * how a spec models "source changed underfoot".
   */
  setNextScan(session: SessionView | null): void;
  /** Force the outcome of the next `/sign` once its guards pass. */
  setSignOutcome(outcome: SignOutcome, message?: string): void;

  /** Write a note the way an external agent process would, bumping its digest. */
  externalNoteWrite(symbolKey: string, body: string): string;
  /** The note the stub currently holds for a symbol. */
  noteBody(symbolKey: string): string | null;
  /** The presets the stub currently holds. */
  presets(): Preset[];

  /** Requests whose path ends with the given suffix. */
  requestsTo(suffix: string): RecordedRequest[];

  /** Stop the server and drop every open stream. */
  close(): Promise<void>;
}

/** Start a stub on an ephemeral loopback port. */
export async function startStubServer(options: StubOptions = {}): Promise<StubServer> {
  return new StubImpl(options).listen();
}

// ---------------------------------------------------------------------------
// Implementation
// ---------------------------------------------------------------------------

interface NoteRecord {
  body: string;
  revision: string;
  path: string;
}

class StubImpl implements StubServer {
  readonly requests: RecordedRequest[] = [];

  session!: SessionModel;

  #server: Server;
  #origin = "";
  #blocked: BlockingView | null;
  #presets: Preset[];
  #notes = new Map<string, NoteRecord>();
  #streams = new Set<ServerResponse>();
  #nextScan: SessionView | null = null;
  #signOutcome: { state: SignOutcome; message: string } | null = null;
  #signedSurfaceDigest: string | null = null;
  #sequence = 1;

  constructor(options: StubOptions) {
    this.#blocked = options.blocked ?? blockedFrom(options.fixture);
    this.#presets = options.presets ?? [];

    if (this.#blocked === null) {
      const session = options.session ?? loadSession(options.fixture ?? "rust-nip29");
      this.session = new SessionModel(session);
    } else {
      // A blocked server still needs a model so `session.revision` is readable;
      // it is never served.
      this.session = new SessionModel(emptySession());
    }

    for (const [key, body] of Object.entries(options.notes ?? {})) {
      this.#notes.set(key, {
        body,
        revision: digestOf(body),
        path: this.notePathFor(key),
      });
    }

    this.#server = createServer((request, response) => {
      this.handle(request, response).catch((cause: unknown) => {
        this.sendError(response, 500, "internal", String(cause));
      });
    });
  }

  async listen(): Promise<StubServer> {
    await new Promise<void>((resolve) => {
      this.#server.listen(0, "127.0.0.1", resolve);
    });
    const address = this.#server.address();
    if (address === null || typeof address === "string") {
      throw new Error("stub server did not bind a TCP port");
    }
    this.#origin = `http://127.0.0.1:${String(address.port)}`;
    return this;
  }

  get origin(): string {
    return this.#origin;
  }

  get appUrl(): string {
    return `${this.#origin}/`;
  }

  // -- controls -----------------------------------------------------------

  pushEvent(event: string, data: unknown): void {
    const frame = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
    for (const stream of this.#streams) stream.write(frame);
  }

  announceSession(category: SessionEventCategory): void {
    this.pushEvent("session", { revision: this.session.revision, category });
  }

  openStreams(): number {
    return this.#streams.size;
  }

  setNextScan(session: SessionView | null): void {
    this.#nextScan = session;
  }

  setSignOutcome(outcome: SignOutcome, message = "The signer reported a failure."): void {
    this.#signOutcome = { state: outcome, message };
  }

  externalNoteWrite(symbolKey: string, body: string): string {
    const revision = digestOf(body);
    this.#notes.set(symbolKey, { body, revision, path: this.notePathFor(symbolKey) });
    this.pushEvent("note", { symbol_key: symbolKey, revision });
    return revision;
  }

  noteBody(symbolKey: string): string | null {
    return this.#notes.get(symbolKey)?.body ?? null;
  }

  presets(): Preset[] {
    return [...this.#presets];
  }

  requestsTo(suffix: string): RecordedRequest[] {
    return this.requests.filter((entry) => entry.path.endsWith(suffix));
  }

  async close(): Promise<void> {
    for (const stream of this.#streams) stream.end();
    this.#streams.clear();
    await new Promise<void>((resolve) => {
      this.#server.close(() => {
        resolve();
      });
    });
  }

  // -- routing ------------------------------------------------------------

  private async handle(request: IncomingMessage, response: ServerResponse): Promise<void> {
    const url = new URL(request.url ?? "/", this.#origin);

    if (!url.pathname.startsWith("/api/v1/")) {
      this.serveStatic(url.pathname, response);
      return;
    }

    const route = url.pathname.slice("/api/v1".length);
    const record: RecordedRequest = { method: request.method ?? "GET", path: url.pathname };
    this.requests.push(record);

    if (route === "/events") {
      this.openStream(response);
      return;
    }

    const refusal = this.guard(request);
    if (refusal !== null) {
      record.refusedWith = refusal.code;
      this.sendError(response, refusal.status, refusal.code, refusal.message);
      return;
    }

    if (request.method === "GET") {
      this.handleRead(route, url, response);
      return;
    }

    const body = await readJsonBody(request);
    record.body = body;
    this.handleWrite(route, body, response, record);
  }

  /**
   * The checks that apply to every non-stream API request.
   *
   * The API-version check is the reason the harness is worth running in a
   * browser at all: it fails loudly if the application ever stops sending the
   * header. There is no auth or `Origin` check — the real server no longer
   * performs either; binding to `127.0.0.1` is its whole access-control story.
   */
  private guard(
    request: IncomingMessage,
  ): { status: number; code: WireErrorCode; message: string } | null {
    const version = request.headers[API_VERSION_HEADER];
    if (version !== String(API_VERSION)) {
      return {
        status: 400,
        code: "incompatible_version",
        message: `This server speaks review API version ${String(API_VERSION)}.`,
      };
    }

    return null;
  }

  private handleRead(route: string, url: URL, response: ServerResponse): void {
    switch (route) {
      case "/session":
        this.sendJson(response, 200, this.sessionResponse());
        return;

      case "/symbol": {
        const key = url.searchParams.get("key");
        const view = key === null ? undefined : this.symbolView(key);
        if (view === undefined) {
          this.sendError(response, 404, "not_found", "No symbol with that canonical key.");
          return;
        }
        this.sendJson(response, 200, view);
        return;
      }

      case "/notes": {
        const key = url.searchParams.get("key") ?? "";
        this.sendJson(response, 200, this.noteView(key));
        return;
      }

      case "/presets":
        this.sendJson(response, 200, { presets: this.#presets });
        return;

      default:
        this.sendError(response, 404, "not_found", "Unknown route.");
    }
  }

  private handleWrite(
    route: string,
    body: unknown,
    response: ServerResponse,
    record: RecordedRequest,
  ): void {
    switch (route) {
      case "/items/approve":
        this.mutateItem(response, record, (target) => this.session.approve(target), "approval");
        return;
      case "/items/unapprove":
        this.mutateItem(response, record, (target) => this.session.unapprove(target), "approval");
        return;
      case "/items/feedback": {
        const message = String((body as { message?: unknown }).message ?? "");
        this.mutateItem(
          response,
          record,
          (target) => this.session.requestFeedback(target, message),
          "feedback",
        );
        return;
      }
      case "/items/feedback/clear":
        this.mutateItem(
          response,
          record,
          (target) => this.session.clearFeedback(target),
          "feedback",
        );
        return;

      case "/notes/save":
        this.saveNote(body, response, record);
        return;

      case "/labels/set":
        this.setLabels(body, response, record);
        return;

      case "/presets/save": {
        const presets = (body as { presets?: Preset[] }).presets ?? [];
        this.#presets = presets;
        this.sendJson(response, 200, { presets: this.#presets });
        return;
      }

      case "/rescan":
        this.applyScan("rescan");
        this.sendJson(response, 200, this.mutationResult(null, true));
        this.announceSession("rescan");
        return;

      case "/sign":
        this.sign(body, response, record);
        return;

      default:
        this.sendError(response, 404, "not_found", "Unknown route.");
    }
  }

  // -- endpoint bodies ----------------------------------------------------

  private mutateItem(
    response: ServerResponse,
    record: RecordedRequest,
    run: (target: MutationTarget) => ReturnType<SessionModel["approve"]>,
    category: SessionEventCategory,
  ): void {
    const target = record.body as MutationTarget;
    const outcome = run(target);

    if (!outcome.ok) {
      record.refusedWith = outcome.refusal;
      const status =
        outcome.refusal === "item_not_found" ? 404 : outcome.refusal === "summary_missing" ? 422 : 409;
      this.sendError(response, status, outcome.refusal, outcome.message);
      return;
    }

    this.sendJson(response, 200, this.mutationResult(outcome.item, false));
    this.announceSession(category);
  }

  private saveNote(body: unknown, response: ServerResponse, record: RecordedRequest): void {
    const input = body as { symbol_key: string; base_revision: string | null; body: string };
    const existing = this.#notes.get(input.symbol_key);
    const current = existing?.revision ?? null;

    if (input.base_revision !== current) {
      record.refusedWith = "note_stale";
      this.sendError(
        response,
        409,
        "note_stale",
        "This note changed on disk since you loaded it. Nothing was written.",
      );
      return;
    }

    const revision = digestOf(input.body);
    this.#notes.set(input.symbol_key, {
      body: input.body,
      revision,
      path: this.notePathFor(input.symbol_key),
    });
    this.sendJson(response, 200, this.noteView(input.symbol_key));
    this.pushEvent("note", { symbol_key: input.symbol_key, revision });
  }

  private setLabels(body: unknown, response: ServerResponse, record: RecordedRequest): void {
    const input = body as { session_revision: number; symbol_key: string; values: string[] };

    if (input.session_revision !== this.session.revision) {
      record.refusedWith = "session_stale";
      this.sendError(response, 409, "session_stale", "The session moved while you were editing.");
      return;
    }
    if (!this.session.setLabels(input.symbol_key, input.values)) {
      record.refusedWith = "not_found";
      this.sendError(response, 404, "not_found", "No symbol with that canonical key.");
      return;
    }

    // A label edit regenerates the surface, so the response never claims the
    // old revision is still current.
    this.session.bump();
    this.session.refreshReadiness();
    this.sendJson(response, 200, this.mutationResult(null, true));
    this.announceSession("labels");
  }

  private sign(body: unknown, response: ServerResponse, record: RecordedRequest): void {
    const input = body as {
      session_revision: number;
      event: { content: string };
      accept_baseline: boolean;
      accept_policy_change: boolean;
    };

    // A stale sign is the same 409 a stale approve gets: the client's view is
    // out of date and the page has to re-read.
    if (input.session_revision !== this.session.revision) {
      record.refusedWith = "session_stale";
      this.sendError(
        response,
        409,
        "session_stale",
        "The review session moved before signing could start.",
      );
      return;
    }

    if (this.session.mode === "baseline" && input.accept_baseline !== true) {
      this.sendJson(response, 200, this.signBlocked("Signing a baseline needs the grandfathering confirmation."));
      return;
    }
    if (this.session.view.policy.changed_since_signed && input.accept_policy_change !== true) {
      this.sendJson(response, 200, this.signBlocked("The extraction policy changed since the last signature."));
      return;
    }

    // `/sign` always rescans before invoking the signer.
    const before = new Set(this.session.items.map((item) => item.digest));
    const rescanned = this.applyScan("signing");
    if (rescanned) {
      const after = new Set(this.session.items.map((item) => item.digest));
      if (!sameSet(before, after)) {
        record.refusedWith = "session_stale";
        this.sendError(
          response,
          409,
          "session_stale",
          "The source changed during the final rescan, so nothing was signed.",
        );
        this.announceSession("rescan");
        return;
      }
    }

    if (!this.session.readiness.ready) {
      this.sendJson(response, 200, this.signBlocked(this.session.readiness.blocking_reason ?? "Not ready."));
      return;
    }

    const forced = this.#signOutcome;
    this.#signOutcome = null;

    this.pushEvent("signing", { state: "started", message: "Checking the signed material." });

    if (forced !== null && forced.state === "signature_invalid") {
      this.sendJson(response, 200, {
        state: "signature_invalid",
        message: forced.message,
      } satisfies SignResult);
      this.pushEvent("signing", { state: "failed", message: forced.message });
      return;
    }
    if (forced !== null && forced.state === "signer_untrusted") {
      this.sendJson(response, 200, {
        state: "signer_untrusted",
        message: forced.message,
      } satisfies SignResult);
      this.pushEvent("signing", { state: "failed", message: forced.message });
      return;
    }
    if (forced !== null && forced.state === "mismatch") {
      this.sendJson(response, 200, {
        state: "mismatch",
        message: forced.message,
        symbols: this.session.items.slice(0, 1).map((item) => item.symbol_key),
      } satisfies SignResult);
      this.pushEvent("signing", { state: "failed", message: forced.message });
      return;
    }
    if (forced !== null && forced.state === "blocked") {
      this.sendJson(response, 200, this.signBlocked(forced.message));
      return;
    }

    // What the reviewer signed must be the material this session holds. The
    // stub checks the one thing it can: that the statement names the approved
    // symbols by key rather than standing in for them with a digest.
    for (const item of this.session.items) {
      if (!input.event.content.includes(item.symbol_key)) {
        this.sendJson(response, 200, {
          state: "mismatch",
          message: "The signed statement does not describe this repository's symbols.",
          symbols: [item.symbol_key],
        } satisfies SignResult);
        this.pushEvent("signing", { state: "failed", message: "The signed material differs." });
        return;
      }
    }

    const surfaceDigest = this.session.view.surface_digest;
    this.#signedSurfaceDigest = surfaceDigest;
    const sequence = this.#sequence;
    this.#sequence += 1;

    // The signed surface has nothing left to review: every difference was just
    // adopted. Modelling that is what makes 12.10's "verify the resulting
    // surface" a real check.
    this.session.replace(signedSurfaceOf(this.session.view));

    this.sendJson(response, 200, {
      state: "signed",
      surface_digest: surfaceDigest,
      sequence,
      signer_pubkey: "npub1stub",
      revision: this.session.revision,
    } satisfies SignResult);
    this.pushEvent("signing", { state: "succeeded", message: "The surface was signed." });
    this.announceSession("signing");
  }

  /** The surface digest of the most recent successful signature, if any. */
  get signedSurfaceDigest(): string | null {
    return this.#signedSurfaceDigest;
  }

  private signBlocked(message: string): SignResult {
    return { state: "blocked", readiness: this.session.readiness, message };
  }

  private applyScan(_category: SessionEventCategory): boolean {
    if (this.#nextScan === null) {
      this.session.bump();
      this.session.refreshReadiness();
      return false;
    }
    this.session.replace(this.#nextScan);
    this.#nextScan = null;
    return true;
  }

  // -- serialisation ------------------------------------------------------

  private sessionResponse(): unknown {
    if (this.#blocked !== null) {
      return {
        schema_version: SCHEMA_VERSION,
        api_version: API_VERSION,
        state: "blocked",
        blocking: this.#blocked,
      };
    }
    return {
      schema_version: SCHEMA_VERSION,
      api_version: API_VERSION,
      state: "ready",
      session: this.session.view,
    };
  }

  private mutationResult(item: unknown, sessionReplaced: boolean): unknown {
    return {
      schema_version: SCHEMA_VERSION,
      api_version: API_VERSION,
      revision: this.session.revision,
      item,
      session_replaced: sessionReplaced,
    };
  }

  private noteView(symbolKey: string): NoteView {
    const record = this.#notes.get(symbolKey);
    if (record === undefined) {
      return {
        symbol_key: symbolKey,
        path: this.notePathFor(symbolKey),
        exists: false,
        revision: null,
        body: "",
      };
    }
    return {
      symbol_key: symbolKey,
      path: record.path,
      exists: true,
      revision: record.revision,
      body: record.body,
    };
  }

  /**
   * Build a `SymbolView` for type navigation.
   *
   * Resolved from the projection when the key is in it, which is every case the
   * fixtures produce. A key outside the projection is a 404 here rather than an
   * invented symbol: fabricating one would let a navigation bug pass.
   */
  private symbolView(key: string): SymbolView | undefined {
    const node = this.session.node(key);
    if (node === undefined) return undefined;

    const ancestors: SymbolView["ancestors"] = [];
    let parentKey = node.parent_key;
    while (parentKey !== null) {
      const parent = this.session.node(parentKey);
      if (parent === undefined) break;
      ancestors.push({ key: parent.key, name: parent.name, kind: parent.kind });
      parentKey = parent.parent_key;
    }

    return {
      key: node.key,
      name: node.name,
      kind: node.kind,
      visibility: node.visibility,
      summary: node.summary,
      shape: node.shape,
      type_references: node.type_references,
      labels: node.labels,
      ancestors,
      source: node.presence === "removed" ? "approved" : "current",
      in_projection: true,
      item_id: node.item_id,
      extended_documentation: node.extended_documentation,
      doc_links: node.doc_links,
    };
  }

  private notePathFor(symbolKey: string): string {
    const item = this.#blocked === null ? this.session.itemForSymbol(symbolKey) : undefined;
    if (item !== undefined) return item.note_path;
    return `.symbol-gate/notes/${digestOf(symbolKey).slice(0, 32)}.md`;
  }

  // -- transport ----------------------------------------------------------

  private openStream(response: ServerResponse): void {
    response.writeHead(200, {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-store",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });
    response.write(`event: hello\ndata: ${JSON.stringify({ revision: this.session.revision })}\n\n`);
    this.#streams.add(response);
    response.on("close", () => this.#streams.delete(response));
  }

  private sendJson(response: ServerResponse, status: number, body: unknown): void {
    const payload = JSON.stringify(body);
    response.writeHead(status, {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
      "Content-Length": Buffer.byteLength(payload),
    });
    response.end(payload);
  }

  private sendError(
    response: ServerResponse,
    status: number,
    code: WireErrorCode,
    message: string,
  ): void {
    this.sendJson(response, status, {
      schema_version: SCHEMA_VERSION,
      api_version: API_VERSION,
      error: { code, message, details: [] },
    });
  }

  private serveStatic(pathname: string, response: ServerResponse): void {
    const bundle = loadBundle();
    const asset = bundle.get(pathname) ?? bundle.get("/index.html");

    if (asset === undefined) {
      response.writeHead(500, { "Content-Type": "text/plain; charset=utf-8" });
      response.end(
        "frontend/dist is empty. Run `npm run build` — the e2e harness serves the " +
          "production bundle, not the dev server.",
      );
      return;
    }

    const headers: Record<string, string | number> = {
      "Content-Type": asset.type,
      "X-Content-Type-Options": "nosniff",
      "Referrer-Policy": "no-referrer",
      "Content-Length": asset.body.byteLength,
    };
    // The real server sends the policy as a header on every HTML response, and
    // the header is the authority.
    if (asset.type.startsWith("text/html")) {
      headers["Content-Security-Policy"] = CONTENT_SECURITY_POLICY;
      headers["Cache-Control"] = "no-store";
    }

    response.writeHead(200, headers);
    response.end(asset.body);
  }
}

// ---------------------------------------------------------------------------
// Static bundle
// ---------------------------------------------------------------------------

interface Asset {
  body: Buffer;
  type: string;
}

let bundle: Map<string, Asset> | null = null;

/** Read `dist/` once per worker process. */
function loadBundle(): Map<string, Asset> {
  if (bundle !== null) return bundle;

  const assets = new Map<string, Asset>();
  try {
    for (const file of walk(DIST_DIR)) {
      const route = `/${relative(DIST_DIR, file).split(/[\\/]/).join("/")}`;
      assets.set(route, { body: readFileSync(file), type: mimeOf(file) });
    }
  } catch {
    // Left empty; `serveStatic` explains what to run.
  }
  bundle = assets;
  return assets;
}

function* walk(dir: string): Generator<string> {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) yield* walk(full);
    else yield full;
  }
}

const MIME: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
  ".map": "application/json; charset=utf-8",
};

function mimeOf(file: string): string {
  return MIME[extname(file)] ?? "application/octet-stream";
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function digestOf(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

async function readJsonBody(request: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk as Buffer);
  const text = Buffer.concat(chunks).toString("utf8");
  if (text.length === 0) return {};
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return {};
  }
}

function sameSet(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  if (a.size !== b.size) return false;
  for (const value of a) if (!b.has(value)) return false;
  return true;
}

/** The blocking view a `blocked-*` fixture carries, or `null`. */
function blockedFrom(name: FixtureName | undefined): BlockingView | null {
  if (name === undefined || !name.startsWith("blocked-")) return null;
  const response = loadFixture(name);
  return response.state === "blocked" ? response.blocking : null;
}

function emptySession(): SessionView {
  return {
    repository: { id: "sg-blocked", display_name: "blocked" },
    mode: "change",
    revision: 1,
    surface_digest: "",
    approval: { next_sequence: 1, previous_surface_digest: null },
    policy: { digest: "", changed_since_signed: false, changed_fields: [] },
    readiness: {
      ready: false,
      pending: [],
      feedback_requested: [],
      incomplete: [],
      blocking_reason: "The session is blocked.",
    },
    nodes: [],
    items: [],
  };
}

/**
 * The session that exists immediately after a successful signature.
 *
 * Every node stays — the surface did not shrink — but nothing is reviewable any
 * more and there are no items, because the signature adopted every difference.
 */
function signedSurfaceOf(session: SessionView): SessionView {
  const next = structuredClone(session);
  next.items = [];
  for (const node of next.nodes) {
    node.reviewable = false;
    node.item_id = null;
  }
  next.readiness = {
    ready: false,
    pending: [],
    feedback_requested: [],
    incomplete: [],
    blocking_reason: "There are no symbol changes to sign.",
  };
  next.policy = { ...next.policy, changed_since_signed: false, changed_fields: [] };
  return next;
}
