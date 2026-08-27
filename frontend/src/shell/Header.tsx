/**
 * The application header.
 *
 * The repository's short display name, and — right-aligned — the tree's
 * per-kind filter immediately to the left of an unobtrusive search trigger.
 * The filter is optional and owned by `ReviewShell`, not by this component:
 * it still narrows only the tree's own rows, the same as it always has, and
 * lives here purely because that is where the reviewer's eye already goes for
 * the other control that changes what the tree shows.
 *
 * `Sign` deliberately lives at the foot of the application rather than here.
 * Review is one decision per symbol, and signing is the single act that follows
 * every one of them — at the top it competed with the tree for attention while
 * being the one control the reviewer cannot use yet.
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
  /**
   * The tree's kind filter, rendered immediately to the left of search.
   * Omitted (not merely `null`) when the session has no kinds to filter by —
   * `KindFilter` itself renders nothing then, but the slot stays optional so
   * this component never has to know that.
   */
  filter?: ReactNode;
}

/** The repository identity, the tree's kind filter, and search access. */
export function Header({ displayName, onOpenSearch, filter }: HeaderProps) {
  return (
    <header className="flex h-11 shrink-0 items-center gap-2 border-b border-border px-sg-gutter">
      <h1 className="font-mono text-sg-name">{displayName}</h1>

      <div className="ml-auto flex items-center gap-1">
        {filter}

        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="h-8 w-8 text-muted-foreground"
          // The one keyboard hint in the shell, attached to the control it
          // describes. A cheat-sheet bar listing every shortcut is chrome.
          aria-keyshortcuts="/"
          onClick={onOpenSearch}
        >
          <Search aria-hidden="true" />
          <span className="sr-only">{SEARCH_TRIGGER_LABEL}</span>
        </Button>
      </div>
    </header>
  );
}
