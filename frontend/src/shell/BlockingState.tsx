/**
 * The single blocking screen.
 *
 * Before a complete valid session exists the webapp shows exactly one blocking
 * state — never a partial review tree, never an approval control, never `Sign`.
 * A partial extraction rendered as reviewable work would invite a reviewer to
 * approve a vocabulary the core could not fully see, which is the one failure
 * this product cannot recover from, so the blocked path renders nothing that
 * could be mistaken for review work.
 *
 * Everything here comes from the server: `SessionResponse.blocking` carries a
 * core `ErrorCode` wire string, one sanitized sentence, and a runnable recovery
 * command when one exists. This module invents no prose about the cause and
 * offers no retry — the recovery for every one of these conditions happens
 * outside the browser.
 */

import type { ReactNode } from "react";

import type { BlockingView } from "@/api/types";

/** Props for {@link BlockingState}. */
export interface BlockingStateProps {
  /** The concrete condition the core reported, verbatim from `GET /session`. */
  blocking: BlockingView;
}

/**
 * The blocking screen for a core-reported condition.
 *
 * Renders the concrete cause, the core's sanitized message, and the recovery
 * command when the core supplied one.
 */
export function BlockingState({ blocking }: BlockingStateProps) {
  return (
    <BlockingShell heading="Review cannot start">
      <p
        data-testid="blocking-code"
        className="font-mono uppercase tracking-wide text-sg-secondary"
      >
        {blocking.code}
      </p>
      <p className="text-sm text-foreground">{blocking.message}</p>
      {blocking.remedy === null ? null : (
        <p className="text-sm text-muted-foreground">
          Recovery: <code className="font-mono text-sg-type">{blocking.remedy}</code>
        </p>
      )}
    </BlockingShell>
  );
}

/**
 * The blocking screen for a page opened without a session token.
 *
 * Unrecoverable by design. The token exists only in the URL fragment the CLI
 * printed, it is never persisted, and there is nothing to prompt for: asking
 * for it would train a reviewer to paste a process credential into a form. So
 * this state issues no request, offers no retry, and shows no input.
 */
export function MissingTokenState() {
  return (
    <BlockingShell heading="This page has no review session">
      <p className="text-sm text-foreground">
        The session token lives only in the URL that{" "}
        <code className="font-mono">symbol-gate review</code> printed, and it is never saved
        anywhere. Reopen that URL to continue.
      </p>
      <p className="text-sm text-muted-foreground">
        If the review process has exited, its token no longer authorizes anything; start it again.
      </p>
    </BlockingShell>
  );
}

/**
 * The shared frame.
 *
 * `role="alert"` rather than a live region wrapped around a subtree: the whole
 * screen *is* the message, and it is present at first paint rather than
 * announced later.
 */
function BlockingShell({ heading, children }: { heading: string; children: ReactNode }) {
  return (
    <main
      role="alert"
      aria-labelledby="sg-blocking-heading"
      className="mx-auto flex min-h-dvh max-w-2xl flex-col justify-center gap-3 px-sg-gutter py-12"
    >
      <h1 id="sg-blocking-heading" className="text-base font-semibold text-foreground">
        {heading}
      </h1>
      {children}
    </main>
  );
}
