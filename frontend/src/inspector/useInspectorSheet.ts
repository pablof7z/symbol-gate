/**
 * When the narrow-viewport inspector Sheet is open.
 *
 * The Sheet is a *view* of the cursor and must never become a second place that
 * decides where the cursor is, so its open state is derived from the cursor's
 * symbol rather than stored alongside it. The only state kept here is the one
 * symbol the reviewer has waved away:
 *
 * - a cursor that has not been dismissed shows the Sheet, so **every** route to
 *   it opens the panel — a tapped row, `J`/`K`, a chosen search result, a
 *   followed type reference — without any of them knowing this hook exists;
 * - dismissing records the key and nothing else, so it cannot move the cursor:
 *   there is no cursor here to move;
 * - a cursor move while the Sheet is open takes it to the new symbol rather
 *   than closing it, because the dismissed key is not the new one. That is what
 *   makes `J` walk a phone through the surface.
 *
 * No media query is consulted. `SplitLayout` already resolves one and renders no
 * Sheet at all above the breakpoint, so `open` is simply ignored there; a second
 * query here could disagree with the first, and two answers to "is this viewport
 * narrow" is one too many.
 */

import { useCallback, useMemo, useState } from "react";

/** The Sheet's view state, ready to spread onto `SplitLayout`. */
export interface InspectorSheet {
  /** Whether the Sheet should be open. The wide layout ignores it. */
  readonly open: boolean;
  /** Pass to `SplitLayout`'s `onSheetOpenChange`. */
  readonly onOpenChange: (open: boolean) => void;
  /**
   * Ask for the inspector again.
   *
   * Call it from every deliberate act of going to a symbol. Selecting the
   * symbol that is *already* selected is a no-op in the selection store, so
   * tapping the dismissed row again — the obvious way to ask for the inspector
   * back on a phone — is invisible from the selected key alone.
   */
  readonly show: () => void;
}

/**
 * Derive the Sheet's open state from the symbol the inspector is describing.
 *
 * `symbolKey` is the inspector's subject: the selected row, or the symbol
 * reached by following a type reference. `null` means there is nothing to show.
 */
export function useInspectorSheet(symbolKey: string | null): InspectorSheet {
  const [dismissedKey, setDismissedKey] = useState<string | null>(null);

  const onOpenChange = useCallback(
    (next: boolean) => {
      // Setting the same value React already holds re-renders nothing, which is
      // why the wide layout — where this never fires — costs nothing either.
      setDismissedKey(next ? null : symbolKey);
    },
    [symbolKey],
  );

  const show = useCallback(() => {
    setDismissedKey(null);
  }, []);

  return useMemo(
    () => ({
      open: symbolKey !== null && symbolKey !== dismissedKey,
      onOpenChange,
      show,
    }),
    [symbolKey, dismissedKey, onOpenChange, show],
  );
}
