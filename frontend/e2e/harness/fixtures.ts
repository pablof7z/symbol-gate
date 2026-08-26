/**
 * Fixture loading for the end-to-end harness.
 *
 * The payloads come from `frontend/fixtures/*.json`, which W-FIXTURES built and
 * validated against `docs/REVIEW-API.md`. Nothing here invents review data: a
 * fixture the stub cannot serve verbatim is a fixture bug worth reporting, not
 * something to paper over in a test helper.
 *
 * Two mechanical adaptations happen on load, and only these two:
 *
 * 1. `large-surface.json` ships gzipped, because uncompressed it is ~24 MB.
 * 2. The checked-in fixtures still carry `policy_digest: string`, while
 *    `docs/REVIEW-API.md` § `SessionView` and `frontend/src/api/types.ts` both
 *    specify `policy: PolicyState`. The document is law, so the loader
 *    normalises to the documented shape. When the fixtures are regenerated with
 *    `policy`, this branch becomes a no-op and can be deleted.
 */

import { gunzipSync } from "node:zlib";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import type { PolicyState, SessionResponse, SessionView } from "./wire.ts";

/** Every fixture `frontend/fixtures/` publishes, by the name tests use. */
export const FIXTURE_NAMES = [
  "rust-nip29",
  "rust-baseline",
  "typescript-app",
  "ready-to-sign",
  "edge-cases",
  "large-surface",
  "blocked-baseline",
  "blocked-coverage",
  "blocked-extraction",
  "blocked-trusted-key",
] as const;

/** A fixture that `loadFixture` can resolve. */
export type FixtureName = (typeof FIXTURE_NAMES)[number];

/** `frontend/fixtures`, resolved from this file rather than from `cwd`. */
const FIXTURE_DIR = fileURLToPath(new URL("../../fixtures/", import.meta.url));

/**
 * Parsed fixtures, keyed by name.
 *
 * Cached because `large-surface` is 40 343 nodes and re-parsing it per test
 * would dominate the run. Callers never receive this object: {@link loadSession}
 * hands out a structural copy so one test's mutations cannot reach another's.
 */
const cache = new Map<FixtureName, SessionResponse>();

/** Read one fixture as the `SessionResponse` the server would send. */
export function loadFixture(name: FixtureName): SessionResponse {
  const cached = cache.get(name);
  if (cached !== undefined) return cached;

  const parsed = normalise(readFixtureJson(name));
  cache.set(name, parsed);
  return parsed;
}

/**
 * A fresh, independently mutable `SessionView` from a `ready` fixture.
 *
 * Throws on a `blocked` fixture: a caller that wanted the blocking screen wants
 * {@link loadFixture}, and silently handing back an empty session would turn a
 * wiring mistake into a passing test.
 */
export function loadSession(name: FixtureName): SessionView {
  const response = loadFixture(name);
  if (response.state !== "ready") {
    throw new Error(`fixture ${name} is a blocked response, not a session`);
  }
  return structuredClone(response.session);
}

function readFixtureJson(name: FixtureName): unknown {
  // The gzipped fixture is the only one whose on-disk name differs.
  const gzipped = `${FIXTURE_DIR}${name}.json.gz`;
  const plain = `${FIXTURE_DIR}${name}.json`;
  try {
    return JSON.parse(gunzipSync(readFileSync(gzipped)).toString("utf8")) as unknown;
  } catch {
    return JSON.parse(readFileSync(plain, "utf8")) as unknown;
  }
}

/**
 * Bring a fixture up to the shape `docs/REVIEW-API.md` specifies.
 *
 * Deliberately narrow: it fills `policy` from a legacy `policy_digest` and does
 * nothing else. Anything broader would let a genuinely wrong fixture pass.
 */
function normalise(raw: unknown): SessionResponse {
  const response = raw as SessionResponse & { session?: LegacySession };
  if (response.state !== "ready") return response;

  const session = response.session as LegacySession | undefined;
  if (session === undefined) return response;

  if (session.policy === undefined) {
    const policy: PolicyState = {
      digest: session.policy_digest ?? "",
      changed_since_signed: false,
      changed_fields: [],
    };
    session.policy = policy;
  }
  delete session.policy_digest;
  return response;
}

/** The pre-`policy` fixture shape, kept only so the shim above can type. */
interface LegacySession extends SessionView {
  policy_digest?: string;
}
