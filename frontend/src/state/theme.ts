/**
 * Turns the stored `theme` preference into the `.light` / `.dark` override
 * class that `src/styles/globals.css` and `tailwind.config.ts` both key off
 * of. `"system"` needs no class at all — `prefers-color-scheme` already
 * drives the default tokens — so this only ever adds at most one class.
 *
 * `useLayoutEffect` rather than `useEffect`: it runs before the browser
 * paints, so an explicit override applies before the reviewer sees a frame in
 * the wrong theme. It cannot run before *first* paint on a cold load — the
 * CSP here forbids the inline bootstrap script that trick usually relies on
 * (see `index.html`) — so a `"light"`/`"dark"` override on a system set to
 * the other scheme may flash once, for one frame, on load only.
 */

import { useLayoutEffect } from "react";

import type { Theme } from "./preferences";
import { usePreference } from "./preferences";

export type { Theme } from "./preferences";

/** The cycle order a single toggle control steps through. */
export const THEME_CYCLE: readonly Theme[] = ["system", "light", "dark"];

/** Read and write the stored theme, in the shape of `useState`. */
export function useTheme(): [Theme, (next: Theme) => void] {
  return usePreference("theme");
}

/**
 * Keep `<html>`'s override class in sync with the stored theme.
 *
 * Mounted exactly once, at the composition root — see `App.tsx` — the same
 * way `useShortcuts` is, so there is exactly one writer of this class.
 */
export function useApplyTheme(): void {
  const [theme] = useTheme();
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.classList.remove("light", "dark");
    if (theme !== "system") {
      root.classList.add(theme);
    }
  }, [theme]);
}
