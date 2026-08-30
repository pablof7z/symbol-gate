/**
 * The index page: choose what to review.
 *
 * A `symbol-gate serve` fronting a repository with open pull requests shows this
 * before any tree. It offers two kinds of target, from `docs/REVIEW-API.md`
 * § Review targets:
 *
 * - **`main`** — review the baseline surface; signatures there land straight on
 *   `main`. This is the link a reviewer follows to sign the repository's own
 *   declarations.
 * - **a pull request** — review only that branch's surface; signatures land on
 *   the pull request's branch, so they merge with the symbols they cover.
 *
 * The page is a set of links and nothing more. Each target is an ordinary
 * `href`, so choosing one is a full navigation into the review shell at that
 * target — there is no client-side router to keep in sync, and a chosen target
 * is a real URL a reviewer can bookmark or share.
 *
 * Login gates it exactly as it gates the review shell: `GET /pulls` needs the
 * same session token, so a 401 here shows the same {@link LoginScreen}, and
 * signing in refetches.
 */

import { useCallback, useEffect, useState } from "react";

import { getPulls } from "@/api/client";
import { isApiError } from "@/api/errors";
import { REVIEW_MAIN_PATH, reviewPullPath } from "@/api/target";
import type { PullView } from "@/api/types";
import { useApplyTheme, useTheme } from "@/state/theme";

import { LoginScreen } from "./LoginScreen";
import { ThemeToggle } from "./ThemeToggle";

/** What the index is currently showing. */
type IndexState =
  | { kind: "loading" }
  | { kind: "unauthorized" }
  | { kind: "ready"; pulls: PullView[] }
  | { kind: "error"; message: string };

/** Whether a failure is the server asking for a login. */
function isUnauthorized(error: unknown): boolean {
  return isApiError(error) && (error.status === 401 || error.code === "unauthorized");
}

export function IndexScreen() {
  // Mounted here too, above the index just as it is above the review shell, so an
  // explicit theme override applies before a single target is chosen.
  useApplyTheme();
  const [theme, setTheme] = useTheme();
  const [state, setState] = useState<IndexState>({ kind: "loading" });

  // Fetches and resolves to a terminal state. Deliberately does *not* set
  // `loading` — the initial state already is, and setting it again from inside
  // the mount effect would be a synchronous cascade. A user-initiated reload
  // sets `loading` itself, in the event handler, before calling this.
  const fetchPulls = useCallback((signal?: AbortSignal) => {
    getPulls(signal === undefined ? {} : { signal }).then(
      (response) => {
        setState({ kind: "ready", pulls: response.pulls });
      },
      (error: unknown) => {
        if (signal?.aborted === true) return;
        if (isUnauthorized(error)) {
          setState({ kind: "unauthorized" });
          return;
        }
        setState({
          kind: "error",
          message: "Could not load the open pull requests. The review server may have stopped.",
        });
      },
    );
  }, []);

  // A retry or a fresh login: show loading, then fetch again.
  const reload = useCallback(() => {
    setState({ kind: "loading" });
    fetchPulls();
  }, [fetchPulls]);

  useEffect(() => {
    const controller = new AbortController();
    fetchPulls(controller.signal);
    return () => {
      controller.abort();
    };
  }, [fetchPulls]);

  if (state.kind === "unauthorized") {
    return <LoginScreen onSignedIn={reload} />;
  }

  return (
    <main className="mx-auto flex min-h-dvh max-w-2xl flex-col gap-8 px-sg-gutter py-12">
      <header className="flex items-baseline justify-between gap-4">
        <div className="flex flex-col gap-1">
          <h1 className="text-base font-semibold text-foreground">Symbol Gate</h1>
          <p className="text-sm text-muted-foreground">Choose what to review.</p>
        </div>
        <ThemeToggle theme={theme} onChange={setTheme} />
      </header>

      <TargetLink
        href={REVIEW_MAIN_PATH}
        title="Review main"
        detail="Sign the baseline surface. Signatures land on main."
        testid="review-main"
      />

      <section className="flex flex-col gap-3">
        <h2 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          Open pull requests
        </h2>
        <PullList state={state} onRetry={reload} />
      </section>
    </main>
  );
}

/** The states `PullList` renders — every one but `unauthorized`, which the
 * screen resolves to a login before this ever mounts. */
type ListState = Exclude<IndexState, { kind: "unauthorized" }>;

/** The pull-request list, or the state standing in for it. */
function PullList({ state, onRetry }: { state: ListState; onRetry: () => void }) {
  if (state.kind === "loading") {
    return <p className="text-sm text-muted-foreground">Loading…</p>;
  }
  if (state.kind === "error") {
    return (
      <div className="flex flex-col items-start gap-2">
        <p className="text-sm text-muted-foreground" role="status">
          {state.message}
        </p>
        <button
          type="button"
          className="text-sm text-foreground underline underline-offset-4"
          onClick={onRetry}
        >
          Try again
        </button>
      </div>
    );
  }
  if (state.pulls.length === 0) {
    return (
      <p className="text-sm text-muted-foreground" data-testid="no-pulls">
        No open pull requests. Only main is available to review.
      </p>
    );
  }
  return (
    <ul className="flex flex-col gap-3">
      {state.pulls.map((pull) => (
        <li key={pull.number}>
          <TargetLink
            href={reviewPullPath(pull.number)}
            title={pull.title}
            detail={`#${pull.number} · ${pull.author}`}
            testid={`review-pr-${pull.number}`}
          />
        </li>
      ))}
    </ul>
  );
}

/** One target as a full-navigation link into the review shell. */
function TargetLink({
  href,
  title,
  detail,
  testid,
}: {
  href: string;
  title: string;
  detail: string;
  testid: string;
}) {
  return (
    <a
      href={href}
      data-testid={testid}
      className="flex flex-col gap-1 rounded-md border border-border bg-background px-4 py-3 no-underline transition-colors hover:border-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <span className="text-sm font-medium text-foreground">{title}</span>
      <span className="text-xs text-muted-foreground">{detail}</span>
    </a>
  );
}
