/**
 * The `+` beside the feedback composer: saved, searchable, user-local presets.
 *
 * Two properties matter more than anything else about this control.
 *
 * **Selecting a preset inserts text. It never submits.** A preset is a starting
 * point for the reviewer's own sentence, not a canned decision. The popover
 * closes, the composer receives the text, and the reviewer edits and submits it
 * themselves.
 *
 * **Presets are user-local and inert.** They live in
 * `UserPaths::client_dir("web")/feedback_presets.json` through the API and
 * touch nothing else. Saving one alters no repository policy, no review state,
 * and nothing on the signed surface — it does not even read the session
 * revision, because it has no business knowing it.
 *
 * The default preset list is the server's: `GET /presets` returns the shipped
 * defaults when the reviewer has never saved any. This file hard-codes no
 * preset text, so there is exactly one authoritative copy of that list.
 */

import { useCallback, useEffect, useState } from "react";

import type { ApiError } from "@/api/errors";
import { toApiError } from "@/api/errors";
import type { Preset } from "@/api/types";
import { reviewApi } from "@/api/client";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

import { canSubmitFeedback, normalizeFeedbackMessage } from "./decisionModel";

/** Reading and replacing the reviewer's preset list, as a port. */
export interface PresetsApi {
  getPresets(): Promise<Preset[]>;
  savePresets(presets: Preset[]): Promise<Preset[]>;
}

/** Props for {@link PresetPopover}. */
export interface PresetPopoverProps {
  /** The composer's current text, offered for saving as a new preset. */
  draft: string;
  /** Called with the chosen preset's text. The composer inserts it for editing. */
  onInsert: (text: string) => void;
  /** Swapped in tests. Defaults to the real client. */
  api?: PresetsApi | undefined;
  /** Reported when the preset store cannot be read or written. */
  onError?: ((error: ApiError) => void) | undefined;
  /** Disables the trigger while the composer is busy. */
  disabled?: boolean | undefined;
}

/**
 * A stable id derived from the preset's own text (FNV-1a, 32-bit, hex).
 *
 * Content-derived rather than random so that saving the same sentence twice
 * produces the same id and is recognisable as a duplicate, and so that the file
 * this ends up in is byte-stable for identical input.
 */
export function presetId(text: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return `p${hash.toString(16).padStart(8, "0")}`;
}

/** The `+` action and its popover of saved feedback presets. */
export function PresetPopover({
  draft,
  onInsert,
  api = reviewApi,
  onError,
  disabled = false,
}: PresetPopoverProps): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [presets, setPresets] = useState<Preset[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  const report = useCallback(
    (cause: unknown) => {
      const error = toApiError(cause);
      setFailure(error.message);
      onError?.(error);
    },
    [onError],
  );

  // Loaded on first open rather than on mount: a reviewer who never opens the
  // popover should not cost a request, and presets are never needed to render
  // the composer itself.
  useEffect(() => {
    if (!open || presets !== null) return;
    let cancelled = false;
    setBusy(true);
    api
      .getPresets()
      .then((loaded) => {
        if (!cancelled) setPresets(loaded);
      })
      .catch((cause: unknown) => {
        if (!cancelled) report(cause);
      })
      .finally(() => {
        if (!cancelled) setBusy(false);
      });
    return () => {
      cancelled = true;
    };
  }, [api, open, presets, report]);

  const insert = useCallback(
    (text: string) => {
      // Insert only. Nothing here calls a review mutation, and this component
      // is not given one to call.
      onInsert(text);
      setOpen(false);
    },
    [onInsert],
  );

  const trimmed = normalizeFeedbackMessage(draft);
  const alreadySaved = presets !== null && presets.some((preset) => preset.text === trimmed);
  const canSave = canSubmitFeedback(draft) && !alreadySaved && !busy;

  const save = useCallback(() => {
    const existing = presets ?? [];
    if (!canSubmitFeedback(draft)) return;
    const text = normalizeFeedbackMessage(draft);
    if (existing.some((preset) => preset.text === text)) return;

    setBusy(true);
    setFailure(null);
    api
      .savePresets([...existing, { id: presetId(text), text }])
      .then((saved) => {
        setPresets(saved);
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  }, [api, draft, presets, report]);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="icon"
          disabled={disabled}
          aria-label="Feedback presets"
          title="Insert a saved feedback preset"
        >
          <span aria-hidden="true">+</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-80 p-0" aria-label="Feedback presets">
        <Command>
          <CommandInput placeholder="Search feedback presets" />
          <CommandList>
            <CommandEmpty>{busy ? "Loading presets…" : "No saved preset matches."}</CommandEmpty>
            {presets === null || presets.length === 0 ? null : (
              <CommandGroup heading="Saved presets">
                {presets.map((preset) => (
                  <CommandItem
                    key={preset.id}
                    value={preset.text}
                    onSelect={() => {
                      insert(preset.text);
                    }}
                  >
                    <span className="whitespace-normal">{preset.text}</span>
                  </CommandItem>
                ))}
              </CommandGroup>
            )}
          </CommandList>
        </Command>
        <div className="border-t p-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="w-full justify-start"
            onClick={save}
            disabled={!canSave}
            title={
              alreadySaved
                ? "This text is already saved as a preset"
                : "Save the composer's current text for reuse. Presets are yours alone and change no review state."
            }
          >
            {alreadySaved ? "Already saved as a preset" : "Save current text as a preset"}
          </Button>
          {failure === null ? null : (
            <p role="status" className="px-2 pt-1 text-xs text-destructive">
              {failure}
            </p>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
