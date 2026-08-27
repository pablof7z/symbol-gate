/**
 * A stand-in for `symbol-gate serve`, honest enough to test against.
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
 * one `127.0.0.1` origin, with the real CSP header. If the application forgets
 * `X-Symbol-Gate-Api`, every spec fails — which is the point. There is no
 * request-level auth to enforce: the product's whole access-control story is
 * binding to `127.0.0.1`, same as the real server.
 *
 * ## What it deliberately does not do
 *
 * **It decides nothing about signing.** `POST /sign` writes every event it is
 * given and answers `{ stored }`. There is no readiness to be blocked on, no
 * revision to be stale against, no confirmation to withhold, and no signature
 * check — an event whose content matches no declaration is stored and stays
 * inert. That is not a simplification of the real server; it is what the real
 * server does, and a stub that refused anything would let the page ship a
 * refusal path the product does not have.
 */

import { createServer } from "node:http";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { loadFixture, loadSession } from "./fixtures.ts";
import type { FixtureName } from "./fixtures.ts";
import { SessionModel } from "./session-model.ts";
import { API_VERSION, API_VERSION_HEADER, SCHEMA_VERSION } from "./wire.ts";
import type {
  BlockingView,
  EventCategory,
  SessionView,
  SignedEvent,
  WireErrorCode,
} from "./wire.ts";

/** The exact policy `docs/REVIEW-API.md` § Content Security Policy specifies. */
export const CONTENT_SECURITY_POLICY =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; " +
  "font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; " +
  "frame-ancestors 'none'";

/** The production bundle the stub serves. */
const DIST_DIR = fileURLToPath(new URL("../../dist/", import.meta.url));

/** The note every `/sign` response carries. Storing is not verifying. */
export const STORED_NOTE =
  "Stored, not verified. Run symbol-gate verify against a trusted key to decide.";

/** The note every `/ask` response carries. */
export const ASKED_NOTE = "Run symbol-gate ask to read the question and answer at the path.";

/** One request the app made, kept so specs can assert the exact API traffic. */
export interface RecordedRequest {
  method: string;
  path: string;
  /** Parsed JSON body for a `POST`; `undefined` for reads. */
  body?: unknown;
  /** Present when the stub refused the request. */
  refusedWith?: WireErrorCode;
}

/** Options for {@link startStubServer}. */
export interface StubOptions {
  /** Which `frontend/fixtures/` payload to serve. Default `rust-nip29`. */
  fixture?: FixtureName;
  /** An explicit session, for tests that need one shaped by hand. */
  session?: SessionView;
  /** Serve the blocking screen instead of a session. */
  blocked?: BlockingView;
  /** Events already in the repository when the page loads. */
  events?: readonly SignedEvent[];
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
  pushEvent(event: "hello" | "session", data: unknown): void;
  /** Announce a session change the way a real write would. */
  announceSession(category: EventCategory): void;
  /** How many event streams are currently open. */
  openStreams(): number;

  /**
   * Replace the projection, as a scan of changed source would.
   *
   * The stored events are untouched by it, which is what makes "an untouched
   * declaration stays approved across a rescan" a real check — and what makes
   * "a changed one loses its approval, and only its own" the other half.
   */
  rescanTo(session: SessionView): void;

  /** Write an answer the way an external agent process would. */
  externalAnswer(symbol: string, note: string): void;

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

class StubImpl implements StubServer {
  readonly requests: RecordedRequest[] = [];

  session!: SessionModel;

  #server: Server;
  #origin = "";
  #blocked: BlockingView | null;
  #streams = new Set<ServerResponse>();

  constructor(options: StubOptions) {
    this.#blocked = options.blocked ?? blockedFrom(options.fixture);

    const session =
      this.#blocked === null
        ? (options.session ?? loadSession(options.fixture ?? "rust-nip29"))
        : emptySession();
    this.session = new SessionModel(session);
    if (options.events !== undefined) this.session.store(options.events);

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

  announceSession(category: EventCategory): void {
    this.pushEvent("session", { category });
  }

  openStreams(): number {
    return this.#streams.size;
  }

  rescanTo(session: SessionView): void {
    this.session.replace(session);
    this.announceSession("rescan");
  }

  externalAnswer(symbol: string, note: string): void {
    this.session.answer(symbol, note);
    this.announceSession("feedback");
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
      if (route === "/session") {
        this.sendJson(response, 200, this.sessionResponse());
        return;
      }
      this.sendError(response, 404, "not_found", "Unknown route.");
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

  private handleWrite(
    route: string,
    body: unknown,
    response: ServerResponse,
    record: RecordedRequest,
  ): void {
    switch (route) {
      case "/sign":
        this.sign(body, response);
        return;

      case "/ask":
        this.ask(body, response, record);
        return;

      case "/rescan":
        // Reading the source again produces whatever the source now says. The
        // stub has no source, so a rescan is a no-op here and a spec that means
        // "the source changed" calls `rescanTo` instead.
        this.sendJson(response, 200, this.sessionResponse());
        this.announceSession("rescan");
        return;

      default:
        this.sendError(response, 404, "not_found", "Unknown route.");
    }
  }

  // -- endpoint bodies ----------------------------------------------------

  /**
   * Store the events, and say so.
   *
   * Every event is written, whatever it contains. This is the whole endpoint:
   * there is nothing to refuse, because an event that matches no declaration
   * approves nothing, and nothing here consults a key.
   */
  private sign(body: unknown, response: ServerResponse): void {
    const input = body as { events?: SignedEvent[] };
    const stored = this.session.store(input.events ?? []);

    this.sendJson(response, 200, {
      schema_version: SCHEMA_VERSION,
      api_version: API_VERSION,
      stored,
      note: STORED_NOTE,
    });
    this.announceSession("signing");
  }

  private ask(body: unknown, response: ServerResponse, record: RecordedRequest): void {
    const input = body as { symbol?: string; question?: string };
    const symbol = input.symbol ?? "";

    if (!this.session.ask(symbol, input.question ?? "")) {
      record.refusedWith = "not_found";
      this.sendError(response, 404, "not_found", "No symbol with that path.");
      return;
    }

    this.sendJson(response, 200, {
      schema_version: SCHEMA_VERSION,
      api_version: API_VERSION,
      note: ASKED_NOTE,
    });
    this.announceSession("feedback");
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

  // -- transport ----------------------------------------------------------

  private openStream(response: ServerResponse): void {
    response.writeHead(200, {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-store",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });
    response.write(`event: hello\ndata: {}\n\n`);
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

/** The blocking view a `blocked-*` fixture carries, or `null`. */
function blockedFrom(name: FixtureName | undefined): BlockingView | null {
  if (name === undefined || !name.startsWith("blocked-")) return null;
  const response = loadFixture(name);
  return response.state === "blocked" ? response.blocking : null;
}

function emptySession(): SessionView {
  return {
    repository: { id: "sg-blocked", display_name: "blocked" },
    policy: {
      digest: "",
      signed: false,
      review: { excluded_kinds: [], exclude_non_public: false },
    },
    nodes: [],
  };
}
