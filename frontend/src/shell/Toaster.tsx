/**
 * The shell's one transient-result surface.
 *
 * Success, conflict and error results appear here and then leave. This is
 * deliberately **not** a log, a feed, or an activity panel: a persistent list of
 * what happened is dashboard chrome, and the design forbids it. The tree shows
 * which items remain undecided and the `Sign` button's enabled state is the
 * global readiness signal; nothing else is a status surface.
 *
 * The underlying store (`@/hooks/use-toast`, F-SCAFFOLD) keeps one toast at a
 * time, so a burst of results never stacks into a feed.
 *
 * The rest of the shell raises results by calling `toast()` from that store
 * directly. This module exists only to mount the viewport exactly once, at the
 * composition root, and to name it for assistive technology.
 */

import { Toaster as ToastViewport } from "@/components/ui/toaster";

/**
 * How long a transient result stays on screen.
 *
 * Long enough to read a one-line signer outcome, short enough that it is gone
 * before it reads as state. Passed explicitly on every toast the shell raises
 * rather than relying on a primitive's default.
 */
export const TOAST_DURATION_MS = 6000;

/**
 * Mount the transient result viewport.
 *
 * Mounted once, next to the shell, so that a blocked or tokenless page — which
 * has no results to report — does not carry one.
 */
export function Toaster() {
  return <ToastViewport />;
}
