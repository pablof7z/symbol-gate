/**
 * Build the bundle the suite runs against.
 *
 * The harness serves `frontend/dist` from its own loopback server rather than
 * running `vite dev`, for a reason that is not just realism: `index.html`
 * carries the production CSP in a `<meta http-equiv>`, and `script-src 'self'`
 * with no `'unsafe-inline'` blocks the inline React-Refresh preamble the dev
 * server injects. The dev server is therefore not a surface this application
 * can be tested on. The production bundle is.
 *
 * Set `E2E_SKIP_BUILD=1` to reuse an existing `dist/` while iterating.
 */

import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";

const FRONTEND = fileURLToPath(new URL("../", import.meta.url));
const INDEX = `${FRONTEND}dist/index.html`;

export default function globalSetup(): void {
  if (process.env["E2E_SKIP_BUILD"] === "1" && existsSync(INDEX)) {
    return;
  }

  try {
    execFileSync("npm", ["run", "build"], { cwd: FRONTEND, stdio: "inherit" });
  } catch {
    throw new Error(
      "`npm run build` failed, so there is no bundle to test. The end-to-end " +
        "suite needs the production bundle: it serves dist/ under the real CSP. " +
        "Fix the build (or set E2E_SKIP_BUILD=1 with a good dist/) and re-run.",
    );
  }

  if (!existsSync(INDEX)) {
    throw new Error("`npm run build` produced no dist/index.html.");
  }
}
