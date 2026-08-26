/**
 * Row virtualization for the symbol tree.
 *
 * Written rather than taken from a library because the pinned dependency set
 * has no virtualizer, and because this one has a requirement a generic
 * virtualizer does not: the window is presentation only. The full row model,
 * `aria-setsize`, `aria-posinset`, and the session's set of required decisions
 * are all computed over every row, never over the window.
 */

import type { RefObject } from "react";
import { useEffect, useMemo, useState } from "react";

/**
 * One tree row's height in CSS pixels.
 *
 * Must equal the `sg-row` spacing token in `tailwind.config.ts`. Virtualization
 * positions rows arithmetically, so a value that disagrees with the rendered
 * height drifts further from the truth the further you scroll — and the rows a
 * reviewer cannot reach are review work they never see.
 */
export const ROW_HEIGHT = 28;

/// Sentinel for "no row is focused", and for a pin that has never been set.
///
/// Every real index is non-negative, so this can never collide with one.
const NO_ROW = -1;

/**
 * Viewport height assumed before the container has been measured.
 *
 * An element reports `clientHeight === 0` before first layout, and always in a
 * test environment without layout. Rendering nothing in that state would make
 * the tree appear empty; rendering everything would defeat virtualization. One
 * screen's worth is the honest middle.
 */
const UNMEASURED_VIEWPORT = 600;

/** The contiguous slice of rows to render, plus its placement. */
export interface VirtualWindow {
  /** First row index to render. */
  startIndex: number;
  /** One past the last row index to render. */
  endIndex: number;
  /** Height of the full row set, so the scrollbar reflects every row. */
  totalHeight: number;
  /** Pixel offset of `startIndex` inside the full set. */
  offsetY: number;
}

interface Options {
  /** Total number of visible rows. Never the rendered count. */
  count: number;
  /** The scrolling element. */
  containerRef: RefObject<HTMLElement | null>;
  /**
   * The row that must stay rendered.
   *
   * The window follows the scroll position, so a focus move that did not also
   * move the scroll position would target a row that is not mounted and focus
   * would be lost. Passing the focused row here makes the two inseparable.
   */
  focusIndex: number;
  /** Rows rendered above and below the viewport. */
  overscan?: number;
  /** Fixed row height. */
  rowHeight?: number;
}

/** The smallest scroll offset that brings `index` fully into view. */
function scrollToShow(
  current: number,
  index: number,
  rowHeight: number,
  height: number,
): number {
  const top = index * rowHeight;
  const bottom = top + rowHeight;
  if (top < current) return top;
  if (bottom > current + height) return bottom - height;
  return current;
}

export function useVirtualRows({
  count,
  containerRef,
  focusIndex,
  overscan = 6,
  rowHeight = ROW_HEIGHT,
}: Options): VirtualWindow {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);
  // Deliberately not `useState(focusIndex)`. Seeding it with the focused index
  // makes the two agree on the very first render, so the reveal below never
  // runs at mount — and a tree opened with a selection already deep inside a
  // large sibling set would leave that row outside the window and unmounted.
  // A row the reviewer cannot see is review work they cannot see. `NO_ROW` can
  // never equal a valid index, so the first render always reveals.
  const [pinnedIndex, setPinnedIndex] = useState(NO_ROW);

  useEffect(() => {
    const element = containerRef.current;
    if (!element) return;

    const measure = () => setViewport(element.clientHeight);
    measure();

    const onScroll = () => setScrollTop(element.scrollTop);
    element.addEventListener("scroll", onScroll, { passive: true });

    if (typeof ResizeObserver === "undefined") {
      return () => element.removeEventListener("scroll", onScroll);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => {
      element.removeEventListener("scroll", onScroll);
      observer.disconnect();
    };
  }, [containerRef]);

  const height = viewport > 0 ? viewport : UNMEASURED_VIEWPORT;
  const maxScroll = Math.max(0, count * rowHeight - height);

  // Adjusting during render, not in an effect: the window and the focused row
  // must agree in the very first commit after a keyboard move, or the row the
  // tree is about to focus is not in the DOM yet.
  let offset = Math.min(scrollTop, maxScroll);
  if (pinnedIndex !== focusIndex) {
    setPinnedIndex(focusIndex);
    if (focusIndex >= 0 && focusIndex < count) {
      offset = Math.min(
        scrollToShow(offset, focusIndex, rowHeight, height),
        maxScroll,
      );
      if (offset !== scrollTop) setScrollTop(offset);
    }
  }

  // The element's own scroll position is an external system to keep in step
  // with the state above; it is never read back as the source of truth.
  useEffect(() => {
    const element = containerRef.current;
    if (element && element.scrollTop !== scrollTop) element.scrollTop = scrollTop;
  }, [scrollTop, containerRef]);

  return useMemo(() => {
    const first = Math.max(0, Math.floor(offset / rowHeight));
    const span = Math.ceil(height / rowHeight) + 1;
    const startIndex = Math.max(0, first - overscan);
    const endIndex = Math.min(count, first + span + overscan);
    return {
      startIndex,
      endIndex: Math.max(startIndex, endIndex),
      totalHeight: count * rowHeight,
      offsetY: startIndex * rowHeight,
    };
  }, [offset, height, rowHeight, overscan, count]);
}
