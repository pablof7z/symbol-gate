/**
 * The review keyboard: `S`, `J`, `K`, `A`, `/`, `Escape`.
 *
 * The entire hook exists to serve one hard requirement and one hard guard:
 *
 * - reading a declaration, signing it, and moving to the next one must be
 *   possible without a mouse;
 * - a reviewer typing the word "signature" into the question box must not ask
 *   their extension to sign anything.
 *
 * The second is not a nicety. These shortcuts are unmodified single letters, so
 * every letter a reviewer types anywhere in the application would otherwise be
 * a potential signing request. {@link shouldIgnoreShortcut} is therefore
 * written to fail closed: anything it cannot positively identify as "not an
 * editing context" is left alone, and an auto-repeating held-down key is
 * refused outright so a leaning finger cannot walk a run of declarations.
 *
 * `S` reaches the extension, and the extension's own prompt — showing the
 * declaration text itself — is what actually produces the signature. A stray
 * keystroke can raise that prompt; it cannot answer it.
 */

import { useEffect, useRef } from "react";

/** The actions the review keyboard can trigger. */
export interface ShortcutHandlers {
  /** `S` — sign the declaration under the cursor, now. */
  onSign?: () => void;
  /** `J` — move the cursor to the next unsigned declaration. */
  onNext?: () => void;
  /** `K` — move the cursor to the previous unsigned declaration. */
  onPrevious?: () => void;
  /** `A` — focus the question box for the symbol under the cursor. */
  onAsk?: () => void;
  /** `/` — open search. */
  onSearch?: () => void;
  /** `Escape` — close search, or return from type navigation. */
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
  sign: "S",
  next: "J",
  previous: "K",
  ask: "A",
  search: "/",
  escape: "Escape",
} as const;

/**
 * Elements and subtrees where a bare letter is text, not a command.
 *
 * `[cmdk-root]` covers every `Command` surface — the search palette renders one
 * — and `[data-shortcuts="off"]` is the explicit opt-out any other container
 * can use.
 *
 * `[role="dialog"]` is deliberately **not** in this list: the inspector renders
 * inside a `Sheet` on narrow screens, and blocking the whole dialog would
 * silently disable `S` on exactly the layout where a keyboard matters most.
 */
const NON_SHORTCUT_CONTAINERS = '[cmdk-root], [data-shortcuts="off"]';

/**
 * Whether a keystroke on this target is the reviewer editing text.
 *
 * Covers the three editable surfaces — a text input, a textarea, and a
 * contenteditable region — plus the search palette, plus any subtree that opted
 * out. `<select>` is included because a bare letter there is type-ahead
 * selection.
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
 *   (`Cmd`/`Ctrl`/`Alt`) — `Shift` is excluded from that list because `Shift+S`
 *   is just how a keyboard produces `S`;
 * - the key is being auto-repeated by a held-down finger, which must never
 *   select a run of declarations;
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
    case "s":
      return handlers.onSign;
    case "j":
      return handlers.onNext;
    case "k":
      return handlers.onPrevious;
    case "a":
      return handlers.onAsk;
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
 * typing a question or searching is precisely how a reviewer expects to get out
 * of them. The modifier and `defaultPrevented` guards still apply, and a
 * primitive that consumes `Escape` itself — a Radix popover closing — marks the
 * event handled before this listener sees it.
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
