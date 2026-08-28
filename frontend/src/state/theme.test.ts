/**
 * The theme preference and the `.light` / `.dark` class it drives on `<html>`.
 *
 * `useApplyTheme` is the only writer of that class (see its own docstring),
 * so what matters here is that it never leaves a stale class behind when the
 * preference changes, and that `"system"` leaves no class at all — the CSS
 * default already handles it via `prefers-color-scheme`.
 */

import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import { resetPreferenceCacheForTests } from "./preferences";
import { THEME_CYCLE, useApplyTheme, useTheme } from "./theme";

beforeEach(() => {
  window.localStorage.clear();
  resetPreferenceCacheForTests();
  document.documentElement.classList.remove("light", "dark");
});

describe("useTheme", () => {
  it("defaults to system", () => {
    const { result } = renderHook(() => useTheme());
    expect(result.current[0]).toBe("system");
  });

  it("persists a change across a remount", () => {
    const { result, unmount } = renderHook(() => useTheme());
    act(() => {
      result.current[1]("dark");
    });
    unmount();

    const { result: reread } = renderHook(() => useTheme());
    expect(reread.current[0]).toBe("dark");
  });
});

describe("useApplyTheme", () => {
  it("adds no override class for the default, system", () => {
    renderHook(() => useApplyTheme());
    expect(document.documentElement.classList.contains("light")).toBe(false);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });

  it("adds .dark for an explicit dark preference", () => {
    const themeHook = renderHook(() => useTheme());
    act(() => {
      themeHook.result.current[1]("dark");
    });
    renderHook(() => useApplyTheme());

    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(document.documentElement.classList.contains("light")).toBe(false);
  });

  it("swaps .dark for .light rather than stacking both", () => {
    const themeHook = renderHook(() => useTheme());
    const applied = renderHook(() => useApplyTheme());
    act(() => {
      themeHook.result.current[1]("dark");
    });
    applied.rerender();
    act(() => {
      themeHook.result.current[1]("light");
    });
    applied.rerender();

    expect(document.documentElement.classList.contains("dark")).toBe(false);
    expect(document.documentElement.classList.contains("light")).toBe(true);
  });

  it("removes the override class on returning to system", () => {
    const themeHook = renderHook(() => useTheme());
    const applied = renderHook(() => useApplyTheme());
    act(() => {
      themeHook.result.current[1]("light");
    });
    applied.rerender();
    act(() => {
      themeHook.result.current[1]("system");
    });
    applied.rerender();

    expect(document.documentElement.classList.contains("light")).toBe(false);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
  });
});

describe("THEME_CYCLE", () => {
  it("is system, light, dark, in that order — what the header's toggle steps through", () => {
    expect(THEME_CYCLE).toEqual(["system", "light", "dark"]);
  });
});
