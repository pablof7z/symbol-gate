/**
 * The hosted signing page.
 *
 * A reviewer opens a link from a pull request comment on a machine with no
 * checkout. The page reads that comment through GitHub's public API, shows each
 * unsigned declaration exactly as the comment carried it, and signs one at a
 * time with the reviewer's NIP-07 extension. It clones nothing, runs no
 * extractor, holds no token, and has no server behind it.
 *
 * # What it is allowed to claim
 *
 * Nothing. The comment is text anyone with write access to the repository can
 * edit, and the page says so in one line rather than in a banner — a warning
 * dialog in front of every review would be dismissed by the second one, and the
 * fact is not an alarm. It is the design: `symbol-gate verify` re-derives every
 * declaration from source and compares byte for byte against a key named
 * outside the repository, so a signature over doctored text matches no
 * declaration, the symbol stays unapproved, and the gate stays red. The page's
 * job is to put the exact bytes in front of the reviewer and let them decide.
 *
 * No string here says approved or verified, for the same reason no string in
 * the local review app does.
 *
 * # Requests are scarce and are never spent behind the reviewer's back
 *
 * The unauthenticated GitHub API allows roughly sixty requests an hour per IP
 * address, shared by everyone behind it. Loading this page costs two requests,
 * or one when the link names the pull request. When the budget runs out the
 * page says so, says when GitHub said it returns, and stops. **There is no
 * automatic retry anywhere**; trying again is a button the reviewer presses.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { Fetcher } from "@/api/github";
import type { NostrProvider } from "@/api/nostr";
import { Button } from "@/components/ui/button";

import { DeclarationSigner } from "./DeclarationSigner";
import type { LoadResult } from "./load";
import { loadServedSurface, loadUnsigned } from "./load";
import type { Locator, LocatorResult } from "./locator";
import { readLocator, sameCommit } from "./locator";

/**
 * The one line about where this text came from.
 *
 * Deliberately one line, in the page's normal voice, above the declarations.
 * It states the fact and states why the fact is survivable, and it does not
 * interrupt anything.
 */
export const UNTRUSTED_NOTE =
  "This is what the Symbol Gate check reported into a pull request comment, which anyone with " +
  "write access can edit. symbol-gate verify re-derives every declaration from the source and " +
  "decides there, so a signature over text that does not match the source covers nothing.";

/** The page's heading. */
export const PAGE_TITLE = "Sign declarations from a pull request";

/** What the page says while it is reading GitHub. */
export const LOADING_MESSAGE = "Reading the pull request comment…";

/** What the retry control says. Pressing it is the only thing that re-requests. */
export const RETRY_LABEL = "Try again";


/** Props for {@link SignPage}. */
export interface SignPageProps {
  /** The query string to read. Defaults to the browser's; injected by tests. */
  search?: string;
  /** The `fetch` used for GitHub. Injected by tests; nothing else passes it. */
  fetcher?: Fetcher;
  /** The NIP-07 provider. Defaults to `window.nostr`; injected by tests. */
  provider?: NostrProvider | undefined;
  /** The document downloads are created against. Injected by tests. */
  documentRef?: Document | undefined;
}

/** The hosted signing page. */
export function SignPage({ search, fetcher, provider, documentRef }: SignPageProps) {
  const query = search ?? (typeof window === "undefined" ? "" : window.location.search);
  const [locator] = useState<LocatorResult>(() => readLocator(query));
  const [result, setResult] = useState<LoadResult | null>(null);
  const [attempt, setAttempt] = useState(0);
  // One prompt at a time: the extension serialises them, and two open at once
  // would put a reviewer in front of a prompt for a declaration they scrolled
  // past.
  const [busy, setBusy] = useState(false);

  // Every load is a request out of sixty. StrictMode double-invokes effects in
  // development, so the attempt this effect has already spent is remembered and
  // never spent twice.
  const spent = useRef(-1);

  // A link names its target up front. The bare home page has none until the
  // served surface loads and says which repository and commit it describes, so
  // that one is state, filled in when the payload arrives.
  const linkTarget = locator.kind === "locator" ? locator.locator : null;
  const [surfaceTarget, setSurfaceTarget] = useState<Locator | null>(null);
  const target = linkTarget ?? surfaceTarget;

  useEffect(() => {
    if (linkTarget === null || spent.current === attempt) return;
    spent.current = attempt;
    let live = true;
    setResult(null);
    void loadUnsigned(linkTarget, fetcher).then((next) => {
      if (live) setResult(next);
    });
    return () => {
      live = false;
    };
  }, [linkTarget, attempt, fetcher]);

  useEffect(() => {
    if (locator.kind !== "default" || spent.current === attempt) return;
    spent.current = attempt;
    let live = true;
    setResult(null);
    setSurfaceTarget(null);
    void loadServedSurface(fetcher).then((served) => {
      if (!live) return;
      setSurfaceTarget(served.locator);
      setResult(served.result);
    });
    return () => {
      live = false;
    };
  }, [locator, attempt, fetcher]);

  const retry = useCallback(() => {
    setAttempt((value) => value + 1);
  }, []);

  return (
    <main className="mx-auto max-w-3xl px-4 py-8 font-sans text-foreground">
      <h1 className="text-sg-name">{PAGE_TITLE}</h1>
      {target === null ? null : <Provenance locator={target} result={result} />}

      {locator.kind === "invalid" ? (
        <Blocked message={locator.message} />
      ) : result === null ? (
        <p className="mt-6 text-sg-secondary" role="status" data-testid="sign-loading">
          {LOADING_MESSAGE}
        </p>
      ) : result.kind === "ready" && target !== null ? (
        <Declarations
          result={result}
          locator={target}
          busy={busy}
          onBusyChange={setBusy}
          provider={provider}
          documentRef={documentRef}
        />
      ) : (
        <Blocked message={failureMessage(result)} onRetry={retry} />
      )}
    </main>
  );
}

/** What the page is looking at, said once, near the top. */
function Provenance({ locator, result }: { locator: Locator; result: LoadResult | null }) {
  const pullRequest =
    result !== null && "pullRequest" in result ? result.pullRequest : locator.pullRequest;
  return (
    <p className="mt-1 font-mono text-sg-secondary" data-testid="sign-provenance">
      {locator.repository.owner}/{locator.repository.repo} · {locator.commit.slice(0, 12)}
      {pullRequest === null ? "" : ` · #${pullRequest}`}
    </p>
  );
}

/** The declarations, the one line about where they came from, and the signing. */
function Declarations({
  result,
  locator,
  busy,
  onBusyChange,
  provider,
  documentRef,
}: {
  result: Extract<LoadResult, { kind: "ready" }>;
  locator: Locator;
  busy: boolean;
  onBusyChange: (busy: boolean) => void;
  provider?: NostrProvider | undefined;
  documentRef?: Document | undefined;
}) {
  const { payload } = result;
  // The comment may name a different commit than the link. It is worth saying
  // and worth nothing else: a signature covers declaration text, never a
  // commit, so this changes what the reviewer should think rather than what the
  // page will do.
  const drifted = payload.commit !== null && !sameCommit(payload.commit, locator.commit);
  // The comment names the pull request it was written for. It cannot be used to
  // find the comment — the comment is where it is read from — so a disagreement
  // is worth saying and nothing more.
  const wrongPullRequest =
    payload.pullRequest !== null && payload.pullRequest !== result.pullRequest;

  return (
    <>
      <p className="mt-4 text-sg-secondary" data-testid="untrusted-note">
        {UNTRUSTED_NOTE}
      </p>

      {drifted ? (
        <p className="mt-2 text-sg-secondary" data-testid="commit-drift">
          The comment describes commit {payload.commit?.slice(0, 12)}, and this link names{" "}
          {locator.commit.slice(0, 12)}.
        </p>
      ) : null}

      {wrongPullRequest ? (
        <p className="mt-2 text-sg-secondary" data-testid="pull-request-drift">
          The comment was written for pull request #{payload.pullRequest}, and this one was read
          from #{result.pullRequest}.
        </p>
      ) : null}

      {payload.declarations.length === 0 ? (
        <p className="mt-6 text-sg-secondary" data-testid="nothing-unsigned">
          The comment lists no unsigned declarations.
        </p>
      ) : (
        <ul className="mt-6" data-testid="unsigned-list">
          {payload.declarations.map((declaration) => (
            <DeclarationSigner
              key={declaration.symbol}
              declaration={declaration}
              busy={busy}
              onBusyChange={onBusyChange}
              provider={provider}
              documentRef={documentRef}
            />
          ))}
        </ul>
      )}
    </>
  );
}

/** A state the page cannot get past, and the only control that tries again. */
function Blocked({ message, onRetry }: { message: string; onRetry?: () => void }) {
  return (
    <div className="mt-6" data-testid="sign-blocked">
      <p role="status" className="text-sg-secondary">
        {message}
      </p>
      {onRetry === undefined ? null : (
        <Button
          type="button"
          size="sm"
          variant="secondary"
          className="mt-3"
          data-testid="sign-retry"
          onClick={onRetry}
        >
          {RETRY_LABEL}
        </Button>
      )}
    </div>
  );
}

/**
 * One sentence per way the load can end badly.
 *
 * Each names what the reviewer can do about it, and the rate-limited one says
 * plainly that nothing is being retried — a page that looked busy while it
 * waited out an hour would be lying about what it is doing.
 */
export function failureMessage(result: LoadResult): string {
  switch (result.kind) {
    case "ready":
      return "";
    case "rate_limited":
      return (
        "GitHub's public API allows about sixty requests an hour per address, and this one is " +
        "used up. Nothing is being retried" +
        (result.resetAt === null
          ? "; try again later."
          : `; it comes back around ${formatTime(result.resetAt)}.`)
      );
    case "not_found":
      return `GitHub has no ${result.what}, or the repository is private and this page reads only public data.`;
    case "unreachable":
      return `${result.message} Nothing was read, and nothing is being retried.`;
    case "unusable":
      return result.message;
    case "no_pull_request":
      return "GitHub names no pull request containing this commit. Add &pr=<number> to the link to say which one.";
    case "no_comment":
      return (
        `Pull request #${result.pullRequest} has no Symbol Gate comment in the comments this ` +
        "page read. A pull request from a fork gets no comment at all, and neither does one " +
        "whose check could not run."
      );
    case "unreadable":
      return result.message;
  }
}

/** A clock time in the reviewer's own locale, with no date and no seconds. */
function formatTime(when: Date): string {
  return when.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}
