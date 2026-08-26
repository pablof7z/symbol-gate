/**
 * Row virtualization for the symbol tree.
 *
 * Written rather than taken from a library because the pinned dependency set
 * has no virtualizer, and because this one has a requirement a generic
 * virtualizer does not: the window is the client's *presentation* only. The
 * full row model, `aria-setsize`, `aria-posinset`, and the session's set of
 * required decisions are all computed over every row, never over the window.
 */

import type { RefObject } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

/** One tree row's height in CSS pixels; matches the `sg-row` spacing token. */
export const ROW_HEIGHT = 24;

/**
 * Viewport height assumed before the container has been measured.
 *
 * A jsdom element reports `clientHeight === 0`, and a real container reports 0
 * for the first paint. Rendering nothing in that state would make the tree
 * appear empty; rendering everything would defeat virtualization. One screen's
 * worth is the honest middle.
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
  /**
   * Bring one row fully into view.
   *
   * Must be called in the same update as any change of the focused row: the
   * rendered window is derived from scroll position, so a focus move that did
   * not also move the scroll position would target a row that is not in the
   * DOM and focus would be lost.
   */
  scrollToIndex: (index: number) => void;
}

interface Options {
  /** Total number of visible rows. Never the rendered count. */
  count: number;
  /** The scrolling element. */
  containerRef: RefObject<HTMLElement | null>;
  /** Rows rendered above and below the viewport. */
  overscan?: number;
  /** Fixed row height. */
  rowHeight?: number;
}

export function useVirtualRows({
  count,
  containerRef,
  overscan = 6,
  rowHeight = ROW_HEIGHT,
}: Options): VirtualWindow {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);

  // The hook owns the scroll position rather than reading it from the DOM on
  // every render: that keeps the window deterministic and keeps keyboard
  // navigation working in environments without layout.
  const scrollTopRef = useRef(0);
  scrollTopRef.current = scrollTop;

  const height = viewport > 0 ? viewport : UNMEASURED_VIEWPORT;
  const heightRef = useRef(height);
  heightRef.current = height;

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

  // A shrinking row set must not leave the view scrolled past the last row.
  const maxScroll = Math.max(0, count * rowHeight - height);
  useEffect(() => {
    if (scrollTopRef.current > maxScroll) {
      setScrollTop(maxScroll);
      const element = containerRef.current;
      if (element) element.scrollTop = maxScroll;
    }
  }, [maxScroll, containerRef]);

  const scrollToIndex = useCallback(
    (index: number) => {
      if (index < 0 || index >= count) return;
      const top = index * rowHeight;
      const bottom = top + rowHeight;
      const current = scrollTopRef.current;
      let next = current;
      if (top < current) next = top;
      else if (bottom > current + heightRef.current) {
        next = bottom - heightRef.current;
      }
      next = Math.max(0, Math.min(next, Math.max(0, count * rowHeight - heightRef.current)));
      if (next === current) return;
      scrollTopRef.current = next;
      setScrollTop(next);
      const element = containerRef.current;
      if (element) element.scrollTop = next;
    },
    [count, rowHeight, containerRef],
  );

  return useMemo(() => {
    const first = Math.max(0, Math.floor(scrollTop / rowHeight));
    const span = Math.ceil(height / rowHeight) + 1;
    const startIndex = Math.max(0, first - overscan);
    const endIndex = Math.min(count, first + span + overscan);
    return {
      startIndex,
      endIndex: Math.max(startIndex, endIndex),
      totalHeight: count * rowHeight,
      offsetY: startIndex * rowHeight,
      scrollToIndex,
    };
  }, [scrollTop, height, rowHeight, overscan, count, scrollToIndex]);
}
