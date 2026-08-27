/**
 * On-demand symbol search.
 *
 * Search is a lens, never an authority. It reads the loaded projection, ranks
 * it, and moves the reviewer somewhere. It has no path to a signature: this
 * component is handed the nodes and a navigation controller and nothing else,
 * so filtering, narrowing, or dismissing it cannot change which items are
 * pending, which are approvable, or whether the session may be signed.
 *
 * It also never restructures the hierarchy. Results are a flat ranked list;
 * choosing one reveals the symbol where it actually lives in the tree, or opens
 * it read-only when the projection does not contain it. No result becomes a
 * parent, a section, or a grouping node.
 */

import * as React from "react";

import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import type { TreeNode } from "@/api/types";

import {
  DEFAULT_SEARCH_LIMIT,
  EMPTY_SEARCH_INDEX,
  buildSearchIndex,
  searchSymbols,
} from "./searchIndex";
import type { SearchDocument, SearchIndex, SearchResult } from "./searchIndex";
import type { TypeNavigationController } from "./useTypeNavigation";

// ---------------------------------------------------------------------------
// Shortcut guard
// ---------------------------------------------------------------------------

/**
 * Whether a key event landed somewhere the reviewer is typing.
 *
 * `/` is a printable character. Opening a palette when it is typed into the
 * feedback composer or a note would eat the keystroke and lose the reviewer's
 * text, so the guard is not optional and is deliberately generous: anything
 * that can receive text counts, including the palette's own input.
 */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (
    target === null ||
    typeof (target as Partial<Element>).tagName !== "string"
  )
    return false;
  const element = target as HTMLElement;

  const tag = element.tagName.toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;

  if (element.isContentEditable) return true;
  // `isContentEditable` is `false` on a detached or hidden element even inside
  // an editable region, so the attribute is checked on ancestors too. This
  // mirrors `isEditableTarget` in `useShortcuts`: the two guards must agree, or
  // `/` behaves differently depending on which layer saw the keystroke first.
  if (element.closest?.('[contenteditable=""], [contenteditable="true"]') != null) return true;

  const role = element.getAttribute?.("role");
  return role === "textbox" || role === "searchbox" || role === "combobox";
}

/** Whether a keydown is the `/` that opens search. */
export function isSearchKey(event: KeyboardEvent): boolean {
  return (
    event.key === "/" &&
    !event.metaKey &&
    !event.ctrlKey &&
    !event.altKey &&
    !isTypingTarget(event.target)
  );
}

/**
 * Whether a keydown is the command shortcut.
 *
 * A modifier chord is unambiguous inside a text field, so it needs no typing
 * guard: `Cmd/Ctrl+K` opens search from anywhere, including the notes editor.
 */
export function isCommandKey(event: KeyboardEvent): boolean {
  return (
    (event.key === "k" || event.key === "K") && (event.metaKey || event.ctrlKey)
  );
}

// ---------------------------------------------------------------------------
// Component
// ---------------------------------------------------------------------------

/** How to drive {@link SearchPalette}. */
export interface SearchPaletteProps {
  /**
   * The loaded projection to search.
   *
   * Identity is the rebuild trigger: keep the same array while the session is
   * the same and the index is built once. Replace it when the session is
   * replaced, and only then.
   */
  nodes: readonly TreeNode[];
  /** Where a chosen result goes. */
  navigation: TypeNavigationController;
  /** Controlled open state. Omit to let the palette own it. */
  open?: boolean;
  /** Called on every open/close, controlled or not. */
  onOpenChange?: (open: boolean) => void;
  /**
   * Install the document-level `/` and `Cmd/Ctrl+K` listeners.
   *
   * Pass `false` when a central shortcut layer owns those keys and calls
   * `onOpenChange` itself, so the guard lives in exactly one place.
   */
  manageShortcuts?: boolean;
  /** Maximum results rendered. Ranking still runs over every symbol. */
  limit?: number;
  /** A prebuilt index, when one is already cached elsewhere. */
  index?: SearchIndex;
}

/** The Command-based search palette. */
export function SearchPalette({
  nodes,
  navigation,
  open: controlledOpen,
  onOpenChange,
  manageShortcuts = true,
  limit = DEFAULT_SEARCH_LIMIT,
  index: providedIndex,
}: SearchPaletteProps): React.JSX.Element {
  const [uncontrolledOpen, setUncontrolledOpen] = React.useState(false);
  const isControlled = controlledOpen !== undefined;
  const open = isControlled ? controlledOpen : uncontrolledOpen;
  const [query, setQuery] = React.useState("");

  const setOpen = React.useCallback(
    (next: boolean) => {
      if (!isControlled) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [isControlled, onOpenChange],
  );

  // Built once per session. `nodes` identity is the only rebuild trigger, so a
  // signing round that replaces the session does not re-index 40,000 symbols.
  const index = React.useMemo(() => {
    if (providedIndex !== undefined) return providedIndex;
    return nodes.length === 0 ? EMPTY_SEARCH_INDEX : buildSearchIndex(nodes);
  }, [providedIndex, nodes]);

  const results = React.useMemo(
    () => searchSymbols(index, query, { limit }),
    [index, query, limit],
  );

  React.useEffect(() => {
    if (!manageShortcuts) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (isCommandKey(event)) {
        event.preventDefault();
        setOpen(!open);
        return;
      }
      if (!open && isSearchKey(event)) {
        event.preventDefault();
        setOpen(true);
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [manageShortcuts, open, setOpen]);

  // Each opening starts clean. A stale query would silently narrow what the
  // reviewer sees next time without them having typed anything.
  //
  // Adjusted during render rather than in an effect: React re-runs this render
  // before painting, so the palette never shows one frame of the closed state
  // still holding the previous query.
  const [wasOpen, setWasOpen] = React.useState(open);
  if (wasOpen !== open) {
    setWasOpen(open);
    if (!open && query !== "") setQuery("");
  }

  const handleSelect = React.useCallback(
    (doc: SearchDocument) => {
      setOpen(false);
      // A chosen result is ordinary selection, not a detour: it records no
      // history entry, so `Escape` keeps meaning "return from the type I
      // followed" rather than "undo my search".
      void navigation.reveal(doc.key);
    },
    [navigation, setOpen],
  );

  return (
    // `CommandDialog` is not used: it wraps its children in its own `Command`
    // with cmdk's default filtering on, and this palette must rank with its own
    // deterministic scorer rather than cmdk's fuzzy default.
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="max-w-2xl gap-0 overflow-hidden p-0">
        <DialogTitle className="sr-only">Search symbols</DialogTitle>
        <DialogDescription className="sr-only">
          Search the loaded review surface by name, hierarchy path, kind,
          summary, label, or declaration shape. Choosing a result moves you to
          that symbol; it changes nothing about what would be signed.
        </DialogDescription>
        <Command shouldFilter={false} label="Search symbols">
          <CommandInput
            value={query}
            onValueChange={setQuery}
            placeholder="Search…"
          />
          <CommandList>
            {query.trim() === "" ? null : results.length === 0 ? (
              <CommandEmpty>No symbol matches that.</CommandEmpty>
            ) : (
              results.map((result) => (
                <SearchResultRow
                  key={result.document.key}
                  result={result}
                  onSelect={handleSelect}
                />
              ))
            )}
          </CommandList>
        </Command>
      </DialogContent>
    </Dialog>
  );
}

/** One flat result. Never a parent, a section, or a grouping node. */
function SearchResultRow({
  result,
  onSelect,
}: {
  result: SearchResult;
  onSelect: (doc: SearchDocument) => void;
}): React.JSX.Element {
  const doc = result.document;
  const shape = doc.shapeText.trim();
  return (
    <CommandItem
      value={doc.key}
      onSelect={() => onSelect(doc)}
      className="flex-col items-start gap-0.5 py-1.5"
    >
      <span className="flex w-full items-baseline gap-2">
        <span className="font-mono text-sg-name">{doc.name}</span>
        {shape === "" ? null : (
          <span className="truncate font-mono text-sg-type">{shape}</span>
        )}
        <span className="text-sg-secondary">{doc.kind.replace(/_/g, " ")}</span>
        {doc.projected ? null : (
          <span className="ml-auto text-sg-secondary">
            outside the reviewed tree
          </span>
        )}
      </span>
      <AncestorContext names={doc.ancestorNames} />
      {doc.summary === null ? null : (
        <span className="w-full truncate text-sg-summary text-sg-muted">
          {doc.summary}
        </span>
      )}
    </CommandItem>
  );
}

/**
 * The result's real ancestor chain.
 *
 * This is what makes two symbols called `Config` distinguishable at a glance,
 * and it is the actual hierarchy — the same ancestors the tree shows — not a
 * synthesized label. The separators are hidden from assistive technology and
 * replaced by a spoken `in`, so the chain is read as prose rather than as a
 * run of punctuation.
 */
function AncestorContext({
  names,
}: {
  names: readonly string[];
}): React.JSX.Element | null {
  if (names.length === 0) return null;
  return (
    <span className="flex w-full items-baseline gap-1 truncate">
      <span className="sr-only">in </span>
      {names.map((name, position) => (
        <React.Fragment key={`${position}:${name}`}>
          {position === 0 ? null : (
            <span
              aria-hidden="true"
              className="text-sg-secondary text-sg-muted"
            >
              ›
            </span>
          )}
          <span className="font-mono text-sg-secondary">{name}</span>
        </React.Fragment>
      ))}
    </span>
  );
}
