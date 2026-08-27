/**
 * The reviewer's question about one symbol.
 *
 * This is the entire feedback interface. There is no review state to move, no
 * status to set and nothing to resolve: asking writes a file into the
 * repository, `symbol-gate ask` prints the question and the path to answer at,
 * and the agent's answer comes back as the symbol's note.
 *
 * Asking changes nothing about signing. A question is not a rejection, a
 * declaration with an open question can still be selected and signed, and an
 * answer — which is documentation — can never invalidate a signature, because
 * documentation is not part of the declaration text a signature covers.
 */

import { forwardRef, useImperativeHandle, useRef, useState } from "react";

import { Button } from "@/components/ui/button";
import { toast } from "@/hooks/use-toast";
import type { SessionStore } from "@/state/session";
import { sessionStore, useSessionActions } from "@/state/session";

import { TOAST_DURATION_MS } from "./Toaster";

/** What the shell can do to a mounted composer. */
export interface QuestionComposerHandle {
  /** Put the caret in the question box. Bound to `A`. */
  focus(): void;
}

export interface QuestionComposerProps {
  /** The readable symbol path — the `symbol` tag on this declaration's event. */
  symbol: string;
  symbolName: string;
  /** The reviewer's open question, when one has already been asked. */
  question: string | null;
  /** The session store. Defaults to the application's; injected by tests. */
  store?: SessionStore;
}

/** The one-question form shown at the end of the inspector. */
export const QuestionComposer = forwardRef<QuestionComposerHandle, QuestionComposerProps>(
  function QuestionComposer({ symbol, symbolName, question, store = sessionStore }, ref) {
    const actions = useSessionActions(store);
    const area = useRef<HTMLTextAreaElement>(null);
    const [draft, setDraft] = useState("");
    const [busy, setBusy] = useState(false);

    useImperativeHandle(ref, () => ({
      focus: () => area.current?.focus(),
    }));

    const text = draft.trim();

    async function submit(): Promise<void> {
      if (busy || text.length === 0) return;
      setBusy(true);
      const outcome = await actions.ask(symbol, text);
      setBusy(false);
      if (outcome.kind === "failed") {
        toast({
          variant: "destructive",
          title: "The question was not recorded",
          description: outcome.error.message,
          duration: TOAST_DURATION_MS,
        });
        return;
      }
      setDraft("");
      toast({
        title: "Question recorded",
        description: `Run symbol-gate ask to read it and answer at the path it prints.`,
        duration: TOAST_DURATION_MS,
      });
    }

    return (
      <section aria-label="Question" data-testid="question">
        <h3 className="mb-1.5 text-sg-secondary text-[hsl(var(--sg-secondary))]">Question</h3>

        {question !== null ? (
          <p
            className="mb-2 whitespace-pre-wrap text-sg-summary text-muted-foreground"
            data-testid="open-question"
          >
            {question}
          </p>
        ) : null}

        <textarea
          ref={area}
          rows={3}
          value={draft}
          aria-label={`Ask about ${symbolName}`}
          placeholder="What is unclear about this declaration?"
          className="w-full resize-y rounded-[var(--radius)] border border-border bg-background p-2 text-[0.8125rem] text-foreground"
          onChange={(event) => {
            setDraft(event.target.value);
          }}
        />

        <Button
          type="button"
          size="sm"
          className="mt-2"
          aria-disabled={busy || text.length === 0}
          data-testid="ask"
          onClick={() => void submit()}
        >
          {busy ? "Asking…" : "Ask"}
        </Button>
      </section>
    );
  },
);
