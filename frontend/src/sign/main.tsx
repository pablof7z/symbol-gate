/**
 * The hosted signing page's entry point.
 *
 * A second entry, not a route in the review app. Three reasons, and the first
 * one is decisive:
 *
 * - **The Content Security Policy is different, and must stay different.** The
 *   review app is served by the local Rust process under `connect-src 'self'`,
 *   which is a real constraint on a page that reads the local working tree.
 *   This page has to reach `https://api.github.com`. Adding that origin to the
 *   review app's policy to share one bundle would widen where the local app may
 *   send data, for a page the local app never serves.
 * - **The review app assumes a local server on every path** — the versioned
 *   API, the session store, the event stream, the write endpoints. None of it
 *   exists here, and a route inside it would be a branch through code whose
 *   whole shape is "talk to the server".
 * - **The review bundle is embedded in the `symbol-gate` binary.** A page that
 *   is deployed to a static host instead has no business inflating the binary
 *   that never serves it, and `dist/` must stay byte-reproducible for the Rust
 *   build that hashes it.
 *
 * So `vite.sign.config.ts` builds this one into `dist-sign/`, `dist/` is
 * untouched, and neither page can import the other's assumptions by accident.
 *
 * `StrictMode` is on, and the page is written for it: the GitHub read is
 * guarded so a double-invoked effect cannot spend two of the sixty requests an
 * hour that the reviewer's whole address is allowed.
 */

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { SignPage } from "./SignPage";

const container = document.getElementById("root");
if (container === null) {
  throw new Error("Symbol Gate: no #root element to mount into.");
}

createRoot(container).render(
  <StrictMode>
    <SignPage />
  </StrictMode>,
);
