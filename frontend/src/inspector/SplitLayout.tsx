import * as React from "react";

import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { cn } from "@/lib/utils";
import { usePreference } from "@/state/preferences";

/** Below this the two panes stop fitting side by side and the inspector becomes a Sheet. */
export const NARROW_VIEWPORT_QUERY = "(max-width: 767px)";

/** The tree keeps the larger share of the split: the tree is the product. */
export const MIN_TREE_SIZE = 35;
export const MIN_INSPECTOR_SIZE = 20;

// jsdom and older embedded webviews have no matchMedia. The wide layout is the
// safe default there because it never hides the inspector behind a control.
function mediaSupported(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function";
}

function useNarrowViewport(query: string, override: boolean | undefined): boolean {
  const subscribe = React.useCallback(
    (onStoreChange: () => void) => {
      if (!mediaSupported()) return () => {};
      const list = window.matchMedia(query);
      list.addEventListener("change", onStoreChange);
      return () => list.removeEventListener("change", onStoreChange);
    },
    [query],
  );

  const getSnapshot = React.useCallback(
    () => (mediaSupported() ? window.matchMedia(query).matches : false),
    [query],
  );

  const matches = React.useSyncExternalStore(subscribe, getSnapshot, () => false);
  return override ?? matches;
}

export interface SplitLayoutProps {
  tree: React.ReactNode;
  /**
   * The inspector element. It is rendered from this one prop in both layouts,
   * so moving between the split and the Sheet cannot alter what is selected:
   * this component owns no selection and passes none through.
   */
  inspector: React.ReactNode;
  /**
   * Forces the layout instead of consulting `matchMedia`. Tests use it; so does
   * any caller that has already measured.
   */
  narrow?: boolean;
  narrowQuery?: string;
  /**
   * Percent of the split given to the **tree** at mount, matching F-CLIENT's
   * `splitWidthPercent` preference. Omit it and the layout reads and writes
   * that preference itself; supply it to take control, as the tests do.
   */
  treeSizePercent?: number;
  /** Called with the tree's new percentage after a drag. */
  onTreeSizeChange?: (percent: number) => void;
  sheetOpen?: boolean;
  defaultSheetOpen?: boolean;
  onSheetOpenChange?: (open: boolean) => void;
  /** Accessible name for the Sheet. Not rendered visually. */
  sheetTitle?: string;
  className?: string;
}

/**
 * The desktop two-pane split, and its narrow-viewport Sheet fallback.
 *
 * V1 is not optimised for phones beyond functional access: on a narrow viewport
 * the tree stays whole and the inspector is reachable, and that is the goal.
 */
export function SplitLayout({
  tree,
  inspector,
  narrow,
  narrowQuery = NARROW_VIEWPORT_QUERY,
  treeSizePercent,
  onTreeSizeChange,
  sheetOpen,
  defaultSheetOpen = false,
  onSheetOpenChange,
  sheetTitle = "Selected symbol",
  className,
}: SplitLayoutProps) {
  const isNarrow = useNarrowViewport(narrowQuery, narrow);
  // Panel width is presentation only, which is exactly what the preferences
  // store is permitted to hold. Read once for the initial size; write back on
  // every drag.
  const [storedTreeSize, setStoredTreeSize] = usePreference("splitWidthPercent");
  const treeSize = treeSizePercent ?? storedTreeSize;

  const [uncontrolledOpen, setUncontrolledOpen] = React.useState(defaultSheetOpen);
  const open = sheetOpen ?? uncontrolledOpen;

  const handleOpenChange = React.useCallback(
    (next: boolean) => {
      if (sheetOpen === undefined) setUncontrolledOpen(next);
      onSheetOpenChange?.(next);
    },
    [sheetOpen, onSheetOpenChange],
  );

  const handleLayout = React.useCallback(
    (sizes: number[]) => {
      const next = sizes[0];
      if (next === undefined) return;
      if (onTreeSizeChange !== undefined) onTreeSizeChange(next);
      else if (treeSizePercent === undefined) setStoredTreeSize(next);
    },
    [onTreeSizeChange, treeSizePercent, setStoredTreeSize],
  );

  if (isNarrow) {
    return (
      <div className={cn("flex h-full min-h-0 w-full flex-col", className)} data-layout="sheet">
        <div className="min-h-0 flex-1">{tree}</div>
        <Sheet open={open} onOpenChange={handleOpenChange}>
          <SheetContent
            side="right"
            className="flex w-[min(24rem,90vw)] flex-col gap-0 p-4 sm:max-w-none"
            aria-describedby={undefined}
            data-testid="inspector-sheet"
          >
            <SheetTitle className="sr-only">{sheetTitle}</SheetTitle>
            <div className="min-h-0 flex-1 pt-2">{inspector}</div>
          </SheetContent>
        </Sheet>
      </div>
    );
  }

  return (
    <ResizablePanelGroup
      direction="horizontal"
      className={cn("h-full min-h-0 w-full", className)}
      onLayout={handleLayout}
      data-layout="split"
    >
      <ResizablePanel
        id="symbol-tree"
        order={1}
        defaultSize={treeSize}
        minSize={MIN_TREE_SIZE}
        className="min-h-0"
      >
        {tree}
      </ResizablePanel>
      {/*
        The handle is a focusable `separator`, so ARIA requires a current
        value. react-resizable-panels derives one from measured layout and
        therefore publishes none before its first measurement, which leaves a
        keyboard user on a control that never says where it is. The split
        percentage is the value, and this component already knows it.
      */}
      <ResizableHandle
        aria-label="Resize the selected-symbol panel"
        aria-valuemin={MIN_TREE_SIZE}
        aria-valuemax={100 - MIN_INSPECTOR_SIZE}
        aria-valuenow={Math.round(treeSize)}
        aria-valuetext={`Tree ${Math.round(treeSize)} percent of the width`}
      />
      <ResizablePanel
        id="symbol-inspector"
        order={2}
        defaultSize={100 - treeSize}
        minSize={MIN_INSPECTOR_SIZE}
        className="min-h-0"
      >
        {inspector}
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
