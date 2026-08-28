/**
 * One declaration from the pull request comment, and the one control that signs
 * it.
 *
 * The model is `src/shell/SignButton.tsx`'s, unchanged, because the reviewer's
 * situation is unchanged: one declaration read, one extension prompt showing
 * exactly that text, one signature. It decides nothing, accumulates nothing,
 * adds no confirmation dialog in front of the extension's own prompt, and never
 * says a symbol is approved. What differs is only where the signature goes —
 * there is no server here, so it becomes a file the reviewer commits.
 *
 * The declaration is rendered in a `<pre>`. That is not presentational: the
 * text is the event's `content` byte for byte, so every space and newline in it
 * has to survive to the screen the reviewer is deciding from.
 */

import { useEffect, useRef, useState } from "react";

import type { NostrProvider, SignedEvent } from "@/api/nostr";
import { NO_EXTENSION_MESSAGE, approvalEvent, signApprovals } from "@/api/nostr";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

import { EVENTS_DIRECTORY, downloadEventFile, eventFileContents, eventFileName } from "./eventFile";
import type { UnsignedDeclaration } from "./payload";

/** The button's label. */
export const SIGN_LABEL = "Sign this declaration";

/** The label while the reviewer's extension holds the prompt. */
export const SIGNING_LABEL = "Signing…";

/** What the page says while the extension has the event. */
export const SIGNING_STATUS = "Waiting for your signing extension.";

/** What a signature is announced as. Never "approved", never "verified". */
export const SIGNED_TITLE = "Signed. Not yet in the repository.";

/** A title per failure, because they ask different things of the reviewer. */
export const FAILURE_TITLE = {
  no_extension: "No signing extension",
  declined: "Not signed",
} as const;

/** What signing one declaration is currently doing. */
type SignState =
  | { kind: "idle" }
  | { kind: "signing" }
  | { kind: "signed"; event: SignedEvent }
  | { kind: "failed"; reason: keyof typeof FAILURE_TITLE; message: string };

/** Props for {@link DeclarationSigner}. */
export interface DeclarationSignerProps {
  /** The symbol path and the exact declaration text, as the comment carried them. */
  declaration: UnsignedDeclaration;
  /** Whether some other declaration's prompt is open. The extension takes one. */
  busy: boolean;
  /** Told when this declaration's round starts and ends, so the page can gate. */
  onBusyChange: (busy: boolean) => void;
  /** The NIP-07 provider. Defaults to `window.nostr`; injected by tests. */
  provider?: NostrProvider | undefined;
  /** The document downloads are created against. Injected by tests. */
  documentRef?: Document | undefined;
}

/** One declaration, its text, and the control that signs it. */
export function DeclarationSigner({
  declaration,
  busy,
  onBusyChange,
  provider,
  documentRef,
}: DeclarationSignerProps) {
  const [state, setState] = useState<SignState>({ kind: "idle" });
  // A hardware key can hold the prompt for minutes. Resolving into a component
  // that has gone must not write state.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  async function submit(): Promise<void> {
    if (busy || state.kind === "signing" || state.kind === "signed") return;
    setState({ kind: "signing" });
    onBusyChange(true);

    // The event is built here, from the text on screen, and handed over
    // unmodified. Its id is the SHA-256 of the NIP-01 serialization of exactly
    // these fields, so re-serializing any of them signs something else.
    const event = approvalEvent(declaration.symbol, declaration.declaration);
    const outcome = await signApprovals(
      [event],
      provider ?? (typeof window === "undefined" ? undefined : window.nostr),
    );

    if (!mounted.current) return;
    onBusyChange(false);

    switch (outcome.kind) {
      case "signed": {
        const signed = outcome.events[0];
        if (signed === undefined) {
          setState({
            kind: "failed",
            reason: "declined",
            message: "The extension returned no signature.",
          });
          return;
        }
        setState({ kind: "signed", event: signed });
        return;
      }
      case "unavailable":
        setState({ kind: "failed", reason: "no_extension", message: NO_EXTENSION_MESSAGE });
        return;
      case "refused":
      case "partial":
        setState({ kind: "failed", reason: "declined", message: outcome.message });
        return;
    }
  }

  const signing = state.kind === "signing";
  const blocked = busy && !signing;

  return (
    <li className="border-t border-border py-4" data-testid="unsigned-declaration">
      <h2 className="break-all font-mono text-sg-name" data-testid="unsigned-symbol">
        {declaration.symbol}
      </h2>

      <pre
        className="mt-2 overflow-x-auto whitespace-pre rounded-[var(--radius)] bg-muted p-2 font-mono text-[0.75rem] leading-[1.125rem] text-[hsl(var(--sg-name))]"
        data-testid="declaration-text"
      >
        {declaration.declaration}
      </pre>

      {state.kind === "signed" ? (
        <SignedFile event={state.event} documentRef={documentRef} />
      ) : (
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button
            type="button"
            size="sm"
            // `aria-disabled` rather than `disabled`: a disabled button is not
            // focusable, which would put the reason it is unavailable out of a
            // keyboard user's reach. The handler is inert instead.
            aria-disabled={signing || blocked}
            aria-busy={signing}
            data-sign-state={signing ? "signing" : blocked ? "blocked" : "ready"}
            data-testid="declaration-sign"
            className={cn((signing || blocked) && "cursor-default opacity-50 hover:bg-primary")}
            onClick={() => void submit()}
          >
            {signing ? SIGNING_LABEL : SIGN_LABEL}
          </Button>
          <span role="status" aria-live="polite" className="text-sg-secondary">
            {signing ? SIGNING_STATUS : ""}
          </span>
        </div>
      )}

      {state.kind === "failed" ? (
        <p
          className="mt-2 text-sg-secondary text-[hsl(var(--destructive))]"
          data-testid="sign-failure"
        >
          <strong className="font-normal">{FAILURE_TITLE[state.reason]}.</strong> {state.message}
        </p>
      ) : null}
    </li>
  );
}

/**
 * What the reviewer does with a signature once they have one.
 *
 * The page has no server, so the signature has to be carried into the
 * repository by the person holding it. The file is exactly what
 * `.symbol-gate/approved/events/` holds, and the instruction says where — a
 * signature sitting in a downloads folder approves nothing.
 *
 * The JSON is shown as well as offered as a file, because a reviewer working
 * from a machine that will not let them move a download still has a way to get
 * the bytes across.
 */
function SignedFile({
  event,
  documentRef,
}: {
  event: SignedEvent;
  documentRef?: Document | undefined;
}) {
  const name = eventFileName(event);
  const [copied, setCopied] = useState(false);

  async function copy(): Promise<void> {
    try {
      await navigator.clipboard.writeText(eventFileContents(event));
      setCopied(true);
    } catch {
      // A browser that refuses clipboard access is not a failure worth a
      // message: the JSON is on screen and selectable.
      setCopied(false);
    }
  }

  return (
    <div className="mt-2" data-testid="signed-file">
      <p className="text-sg-secondary text-[hsl(var(--sg-signed))]">{SIGNED_TITLE}</p>
      <p className="mt-1 text-sg-secondary">
        Commit it as <code className="font-mono">{EVENTS_DIRECTORY}</code>
        <code className="font-mono">{name}</code>. The store is append-only, so nothing else in it
        changes.
      </p>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <Button
          type="button"
          size="sm"
          data-testid="download-event"
          onClick={() => downloadEventFile(event, documentRef ?? document)}
        >
          Download {name}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="secondary"
          data-testid="copy-event"
          onClick={() => void copy()}
        >
          {copied ? "Copied" : "Copy the JSON"}
        </Button>
      </div>
      <pre
        className="mt-2 max-h-48 overflow-auto whitespace-pre rounded-[var(--radius)] bg-muted p-2 font-mono text-[0.75rem] leading-[1.125rem] text-[hsl(var(--sg-type))]"
        data-testid="signed-event-json"
      >
        {eventFileContents(event)}
      </pre>
    </div>
  );
}
