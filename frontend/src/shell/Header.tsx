/**
 * The application header.
 *
 * Three things, and there is no fourth: the repository's short display name, an
 * unobtrusive search trigger, and the single `Sign` control.
 *
 * What is deliberately absent, and must stay absent: pending / approved /
 * rejected / changed totals, a progress bar, status prose, an activity feed, a
 * status-card grid, a sidebar, breadcrumbs, unrelated navigation, and a
 * keyboard cheat-sheet bar. The tree already shows which rows remain undecided
 * and the `Sign` button's enabled state is the global readiness signal — that
 * is the entire status surface this product has.
 *
 * The header renders no session state of its own, which is what keeps a counter
 * from ever growing back into it: it has nothing to count.
 */

import type { ReactNode } from "react";
import { Search } from "lucide-react";

import { Button } from "@/components/ui/button";

/** The search trigger's accessible name. */
export const SEARCH_TRIGGER_LABEL = "Search symbols";

/** Props for {@link Header}. */
export interface HeaderProps {
  /**
   * The repository root directory's file name.
   *
   * Never an absolute path: `docs/REVIEW-API.md` guarantees the server sends a
   * bare display name, and the review experience shows no filesystem paths.
   */
  displayName: string;
  /** Open the search/command palette. Also bound to `/` at the shell level. */
  onOpenSearch: () => void;
  /** The `Sign` control, composed in by the root. */
  sign: ReactNode;
}

/** The repository identity, search access, and signing access. */
export function Header({ displayName, onOpenSearch, sign }: HeaderProps) {
  return (
    <header className="flex h-10 shrink-0 items-center gap-2 border-b border-border px-sg-gutter">
      <h1 className="font-mono text-sg-name">{displayName}</h1>

      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="ml-auto h-7 w-7 text-muted-foreground"
        // The one keyboard hint in the shell, attached to the control it
        // describes. A cheat-sheet bar listing every shortcut is chrome.
        aria-keyshortcuts="/"
        onClick={onOpenSearch}
      >
        <Search aria-hidden="true" />
        <span className="sr-only">{SEARCH_TRIGGER_LABEL}</span>
      </Button>

      {sign}
    </header>
  );
}
