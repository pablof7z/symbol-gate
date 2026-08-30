/**
 * The browser entry point.
 *
 * Mounts `<App/>` into the `#root` element in `index.html` and does nothing
 * else. In particular it does **not** import `globals.css`: `index.html` links
 * that stylesheet directly, and importing it here as well would ship the whole
 * theme twice in the bundle the Rust binary embeds.
 *
 * `StrictMode` is on. The session store and the event stream are built to
 * survive its double-invoked effects — a subscription that leaked under
 * StrictMode would leak in production too, against a server the reviewer has
 * already closed.
 */

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { Root } from "./Root";

const container = document.getElementById("root");
if (container === null) {
  // The bundle is served only from `index.html`, which always carries `#root`.
  // A missing container means the page is not the one this build belongs to,
  // and rendering into a synthesised element would hide that rather than say it.
  throw new Error("Symbol Gate: no #root element to mount into.");
}

createRoot(container).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
