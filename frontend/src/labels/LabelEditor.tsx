/**
 * Adding and removing the labels on one real symbol.
 *
 * A label edit is not a note and not a preference. Labels live in the policy, so
 * changing one moves **two** digests at once — the policy digest and the surface
 * digest — and the repository stops verifying until the change is signed. One
 * signature covers both, but a reviewer who is told only that "the surface
 * changed" is being told half of what they are about to sign. The message this
 * component shows after a successful edit names both, deliberately.
 *
 * Three further consequences the core imposes and this component obeys:
 *
 * - the edit regenerates the whole projection, so the response carries
 *   `session_replaced: true` and the previous `session_revision` is dead. The
 *   only correct reaction is to refetch `GET /session` in full; nothing here
 *   patches a row from `MutationResult.item`, which is `null` in this case
 *   anyway.
 * - an unknown symbol key is refused rather than silently ignored, because a
 *   label bound to a key that is not in the surface would apply to nothing,
 *   forever and quietly. That refusal is rendered as a concrete error.
 * - an empty value set clears the binding entirely rather than storing an empty
 *   list, so two policies that say the same thing hash the same.
 */

import { useState } from "react";

import { getSession as getSessionRequest, setLabels as setLabelsRequest } from "@/api/client";
import { toApiError } from "@/api/errors";
import type { ApiError } from "@/api/errors";
import type { LabelMutation, MutationResult, SessionResponse } from "@/api/types";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

/**
 * What a label edit needs from the review API.
 *
 * `getSession` is here rather than left to the caller because refetching the
 * whole session is not an optional follow-up: the revision the editor was
 * holding is dead the moment `setLabels` returns.
 */
export interface LabelEditorApi {
  /** `POST /labels/set` */
  setLabels(input: LabelMutation): Promise<MutationResult>;
  /** `GET /session` — the full refetch every label edit forces. */
  getSession(): Promise<SessionResponse>;
}

/** The real endpoints. Not exported: nothing outside this file needs them. */
const defaultLabelEditorApi: LabelEditorApi = {
  setLabels: (input) => setLabelsRequest(input),
  getSession: () => getSessionRequest(),
};

/**
 * What a reviewer is told after a label edit succeeds.
 *
 * Exported so the wording is testable and so nothing else has to reinvent a
 * shorter, wronger version of it.
 */
export const LABEL_EDIT_SIGNING_NOTICE =
  "Labels saved. A label is part of the policy as well as the surface, so the policy digest and " +
  "the surface digest both changed and both now need signing — one signature covers both. Until " +
  "you sign, verification reports the policy as changed.";

/**
 * Turn a refused label edit into something a reviewer can act on.
 *
 * The two refusals that matter here are both quiet failures if rendered as a
 * status code. `set_labels` refuses a key that is not in the current surface —
 * a typo that silently did nothing would be far worse than a refusal — and it
 * refuses a dead session revision. Both are named, and the symbol key is
 * repeated so the reviewer can see *which* key was rejected.
 */
function describeLabelFailure(error: ApiError, symbolKey: string): string {
  switch (error.code) {
    case "invalid_argument":
    case "not_found":
      return (
        error.message ||
        `${symbolKey} is not a symbol in the current surface, so a label on it would never apply ` +
          "to anything."
      );
    case "session_stale":
    case "session_missing":
      return "The review session moved on before this label edit, so nothing was written. Reload the session and try again.";
    default:
      return error.message || "The label edit was refused and nothing was written.";
  }
}

/** Props for {@link LabelEditor}. */
export interface LabelEditorProps {
  /** The exact symbol whose labels are replaced. */
  symbolKey: string;
  /** The symbol's short name, for the control's accessible name. */
  symbolName?: string;
  /** The labels currently attached to that symbol. */
  labels: readonly string[];
  /** The session revision the reviewer believes is current. */
  sessionRevision: number;
  /**
   * Whether this session can edit labels at all.
   *
   * When false the editor renders **nothing** — not a disabled control. A
   * disabled button is an invitation to keep trying something that is not on
   * offer. Label *display* is unaffected either way.
   */
  supported?: boolean;
  /** Endpoint surface. Defaults to the real client. */
  api?: LabelEditorApi;
  /** The replacement session, after the mandatory full refetch. */
  onSessionRefetched?: (session: SessionResponse) => void;
  /** The signing notice, for a host that shows it somewhere central. */
  onNotice?: (message: string) => void;
}

/** A compact Popover for adding and removing one symbol's labels. */
export function LabelEditor(props: LabelEditorProps): React.JSX.Element | null {
  const api = props.api ?? defaultLabelEditorApi;
  const supported = props.supported ?? true;

  const [open, setOpen] = useState(false);
  // `null` means "whatever the session says". The draft set only exists while
  // the reviewer is editing it, so an authoritative change underneath — a
  // rescan, another edit — is picked up without any prop-to-state syncing.
  const [draftValues, setDraftValues] = useState<string[] | null>(null);
  const [entry, setEntry] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const values = draftValues ?? [...props.labels];

  if (!supported) return null;

  const addEntry = () => {
    const candidate = entry.trim();
    if (candidate === "") return;
    setEntry("");
    setDraftValues(values.includes(candidate) ? values : [...values, candidate]);
  };

  const submit = async (next: string[]) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      // `values: []` is not "no change": the core reads it as "remove this
      // symbol's binding entirely", which is the only way to clear labels.
      await api.setLabels({
        session_revision: props.sessionRevision,
        symbol_key: props.symbolKey,
        values: next,
      });
      // Unconditional and complete. The result's `item` is never applied as a
      // patch: after a label edit the whole projection is different, and the
      // revision this component was holding no longer exists.
      const session = await api.getSession();
      props.onSessionRefetched?.(session);
      props.onNotice?.(LABEL_EDIT_SIGNING_NOTICE);
      setNotice(LABEL_EDIT_SIGNING_NOTICE);
      // Hand the display back to the refetched session: what this component
      // asked for and what the core actually stored are not the same thing —
      // labels are normalized, deduplicated and sorted on the way in.
      setDraftValues(null);
      setOpen(false);
    } catch (thrown) {
      setError(describeLabelFailure(toApiError(thrown), props.symbolKey));
    } finally {
      setBusy(false);
    }
  };

  const label =
    props.symbolName === undefined ? "Edit labels" : `Edit labels on ${props.symbolName}`;

  return (
    <div className="inline-flex flex-col items-start gap-1">
      <Popover
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          // Opening starts from what the session actually holds, not from an
          // abandoned edit made against an older projection.
          if (next) {
            setDraftValues(null);
            setEntry("");
            setError(null);
          }
        }}
      >
        <PopoverTrigger asChild>
          <Button type="button" size="sm" variant="ghost" aria-label={label}>
            Labels
          </Button>
        </PopoverTrigger>
        {/* Radix gives the content `role="dialog"`, which needs its own name. */}
        <PopoverContent align="start" aria-label={label} className="w-64 space-y-2">
          {values.length === 0 ? (
            <p className="text-sg-summary text-sg-muted">No labels.</p>
          ) : (
            values.map((value) => (
              <div key={value} className="flex items-center justify-between gap-2">
                <span className="text-sg-secondary font-sans">{value}</span>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  aria-label={`Remove label ${value}`}
                  onClick={() => setDraftValues(values.filter((it) => it !== value))}
                >
                  Remove
                </Button>
              </div>
            ))
          )}

          <div className="flex items-center gap-2">
            <input
              type="text"
              aria-label="Add a label"
              value={entry}
              disabled={busy}
              onChange={(event) => setEntry(event.target.value)}
              onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault();
                addEntry();
              }}
              className="h-8 w-full border border-input bg-transparent px-2 text-sg-summary focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            />
            <Button type="button" size="sm" variant="outline" disabled={busy} onClick={addEntry}>
              Add
            </Button>
          </div>

          {error === null ? null : (
            <p role="alert" className="text-sg-summary text-destructive">
              {error}
            </p>
          )}

          <div className="flex items-center gap-2">
            <Button
              type="button"
              size="sm"
              disabled={busy}
              onClick={() => {
                void submit(values);
              }}
            >
              Save labels
            </Button>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              disabled={busy || values.length === 0}
              onClick={() => {
                setDraftValues([]);
                void submit([]);
              }}
            >
              Clear all
            </Button>
          </div>

          {/* Not explanation but consequence: a label edit moves the policy
              digest as well as the surface, which is invisible everywhere else
              and changes what a signature covers. */}
          <p className="text-sg-secondary text-sg-muted">
            Changes policy and surface. One signature covers both.
          </p>
        </PopoverContent>
      </Popover>

      {notice === null ? null : (
        <p role="status" className="max-w-sm text-sg-summary text-sg-muted">
          {notice}
        </p>
      )}
    </div>
  );
}
