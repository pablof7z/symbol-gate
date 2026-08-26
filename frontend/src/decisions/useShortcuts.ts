/**
 * The review keyboard: `A`, `F`, `J`, `K`, `/`, `N`, `Escape`.
 *
 * The entire hook exists to serve one hard requirement and one hard guard:
 *
 * - the normal review flow must be completable without a mouse;
 * - a reviewer typing the word "approve" into the feedback composer must not
 *   approve anything.
 *
 * The second is not a nicety. These shortcuts are unmodified single letters, so
 * every letter a reviewer types anywhere in the application is a potential
 * decision. {@link shouldIgnoreShortcut} is therefore written to fail closed:
 * anything it cannot positively identify as "not an editing context" is left
 * alone.
 */

import { useEffect, useRef } from "react";

/** The actions the review keyboard can trigger. */
export interface ShortcutHandlers {
  /** `A` — approve the selected item and advance. */
  onApprove?: () => void;
  /** `F` — focus or open the feedback composer for the selected item. */
  onFeedback?: () => void;
  /** `J` — select the next review item, skipping unchanged context rows. */
  onNextItem?: () => void;
  /** `K` — select the previous review item, skipping unchanged context rows. */
  onPreviousItem?: () => void;
  /** `/` — open search. */
  onSearch?: () => void;
  /** `N` — open Notes for the selected symbol. */
  onNotes?: () => void;
  /** `Escape` — close a popover or search, or return from type navigation. */
  onEscape?: () => void;
}

/** Options for {@link useShortcuts}. */
export interface UseShortcutsOptions extends ShortcutHandlers {
  /**
   * Turn the whole keyboard off. Use it while a blocking screen is up, so a
   * stray keystroke cannot act on a session the reviewer is not looking at.
   * Defaults to `true`.
   */
  enabled?: boolean;
  /** Where to listen. Defaults to `document`. A seam for tests. */
  eventTarget?: Document | HTMLElement | null;
}

/**
 * The key each action is bound to, for tooltips and the command palette.
 *
 * Exported because discoverability is supposed to come from tooltips and the
 * palette rather than from a permanently displayed cheat-sheet bar, and both of
 * those need to name the key without hard-coding a second copy of this table.
 */
export const SHORTCUT_KEYS = {
  approve: "A",
  feedback: "F",
  nextItem: "J",
  previousItem: "K",
  search: "/",
  notes: "N",
  escape: "Escape",
} as const;

/**
 * Elements and subtrees where a bare letter is text, not a command.
 *
 * `[cmdk-root]` covers every `Command` surface — the search palette and the
 * feedback preset popover both render one — and `[data-shortcuts="off"]` is the
 * explicit opt-out any other worker can put on a container of their own.
 *
 * `[role="dialog"]` is deliberately **not** in this list: the inspector renders
 * inside a `Sheet` on narrow screens, and blocking the whole dialog would
 * silently disable `A` on exactly the layout where a keyboard matters most.
 */
const NON_SHORTCUT_CONTAINERS = '[cmdk-root], [data-shortcuts="off"]';

/**
 * Whether a keystroke on this target is the reviewer editing text.
 *
 * Covers the three editable surfaces named in the spec — a text input, a
 * textarea, and a contenteditable region — plus the search palette, plus any
 * subtree that opted out. `<select>` is included because a bare letter there is
 * type-ahead selection.
 */
export function isEditableTarget(target: EventTarget | null): boolean {
  if (target === null || !(target instanceof Element)) return false;

  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;

  if (target instanceof HTMLElement && target.isContentEditable) return true;
  // `isContentEditable` is `false` on a detached or `display: none` element even
  // inside an editable region, so the attribute is checked on ancestors too.
  if (target.closest('[contenteditable=""], [contenteditable="true"]') !== null) return true;

  return target.closest(NON_SHORTCUT_CONTAINERS) !== null;
}

/**
 * Whether this event must not be treated as a review shortcut.
 *
 * Four independent reasons, each of which has bitten a keyboard UI before:
 *
 * - something downstream already handled it (`defaultPrevented`);
 * - a modifier is held, so it belongs to the browser or the OS
 *   (`Cmd`/`Ctrl`/`Alt`) — `Shift` is excluded from that list because `Shift+A`
 *   is just how a keyboard produces `A`;
 * - the key is being auto-repeated by a held-down finger, which must never
 *   approve a run of items;
 * - focus is in an editing context.
 */
export function shouldIgnoreShortcut(event: KeyboardEvent): boolean {
  if (event.defaultPrevented) return true;
  if (event.ctrlKey || event.metaKey || event.altKey) return true;
  if (event.repeat) return true;
  return isEditableTarget(event.target);
}

function handlerFor(key: string, handlers: ShortcutHandlers): (() => void) | undefined {
  switch (key) {
    case "a":
      return handlers.onApprove;
    case "f":
      return handlers.onFeedback;
    case "j":
      return handlers.onNextItem;
    case "k":
      return handlers.onPreviousItem;
    case "n":
      return handlers.onNotes;
    case "/":
      return handlers.onSearch;
    default:
      return undefined;
  }
}

/**
 * Bind the review keyboard for as long as the calling component is mounted.
 *
 * Mount it once, high in the tree. Handlers are read through a ref, so passing
 * fresh closures on every render neither rebinds the listener nor requires the
 * caller to memoize anything.
 *
 * `Escape` is handled apart from the letters. It is not a typed character, so
 * the editing-context guard does not apply to it: pressing `Escape` while
 * typing in the feedback composer or the search palette is precisely how a
 * reviewer expects to get out of them. The modifier and `defaultPrevented`
 * guards still apply, and a primitive that consumes `Escape` itself — a Radix
 * popover closing — marks the event handled before this listener sees it.
 */
export function useShortcuts(options: UseShortcutsOptions): void {
  const { enabled = true, eventTarget } = options;

  // Handlers are read through a ref that is refreshed after every render, so a
  // caller may pass fresh closures without rebinding the document listener.
  const latest = useRef(options);
  useEffect(() => {
    latest.current = options;
  });

  useEffect(() => {
    if (!enabled) return;
    const target: Document | HTMLElement = eventTarget ?? document;

    function onKeyDown(event: Event): void {
      const keyEvent = event as KeyboardEvent;
      const handlers = latest.current;

      if (keyEvent.key === "Escape") {
        if (keyEvent.defaultPrevented) return;
        if (keyEvent.ctrlKey || keyEvent.metaKey || keyEvent.altKey) return;
        const onEscape = handlers.onEscape;
        if (onEscape === undefined) return;
        onEscape();
        return;
      }

      if (shouldIgnoreShortcut(keyEvent)) return;

      const handler = handlerFor(keyEvent.key.toLowerCase(), handlers);
      if (handler === undefined) return;

      // Claim the key so the browser does not also act on it. `/` opens Firefox
      // quick-find otherwise, and quick-find then swallows every following
      // keystroke into a find box the reviewer never asked for.
      keyEvent.preventDefault();
      handler();
    }

    target.addEventListener("keydown", onKeyDown);
    return () => {
      target.removeEventListener("keydown", onKeyDown);
    };
  }, [enabled, eventTarget]);
}
