/**
 * The composition root.
 *
 * Three regions and nothing else: a small header, the actual symbol tree, and
 * the panel for whatever the cursor is on. There is no fourth region to grow a
 * counter in, and that is the point — and no footer to accumulate a batch in
 * either. Signing happens in the panel, on the one declaration it is showing.
 *
 * This file owns the wiring and none of the behaviour:
 *
 * - the session store starts the event stream and refetches the **complete**
 *   session on every `session` event and every reconnect, never a patch;
 * - `useShortcuts` is mounted once, here, so the review keyboard is global and
 *   its editing-context guard lives in exactly one place;
 * - `SearchPalette` is controlled from here with `manageShortcuts={false}`, so
 *   `/` has one listener rather than two;
 * - type navigation and the tree cursor share the one selection store, so
 *   `Escape` cannot pop a history that something else is still holding.
 *
 * Before a complete session exists there is no shell at all — one blocking
 * screen, no tree, no signing.
 */

import { useCallback, useMemo, useRef, useState } from "react";

import type { SymbolKind, TreeNode } from "@/api/types";
import { Inspector, SplitLayout, useInspectorSheet } from "@/inspector";
import type { InspectorSubject } from "@/inspector";
import { SearchPalette, useTypeNavigation } from "@/search";
import { usePreference } from "@/state/preferences";
import { useSelectedKey, useSelectedProjectedKey, useSelectionActions } from "@/state/selection";
import type { FatalReason, SessionStore, SignOutcome } from "@/state/session";
import {
  sessionStore,
  useSessionActions,
  useSessionIndex,
  useSessionLifecycle,
  useSessionPhase,
} from "@/state/session";
import { useApplyTheme, useTheme } from "@/state/theme";
import { filterFromHiddenKinds, hiddenKindsFor, KindFilter, kindsPresent, SymbolTree } from "@/tree";

import { BlockingState } from "./shell/BlockingState";
import { Header } from "./shell/Header";
import { LoginScreen } from "./shell/LoginScreen";
import { QuestionComposer } from "./shell/QuestionComposer";
import type { QuestionComposerHandle } from "./shell/QuestionComposer";
import { SignButton, reportSignOutcome } from "./shell/SignButton";
import { ThemeToggle } from "./shell/ThemeToggle";
import { Toaster } from "./shell/Toaster";
import { useShortcuts } from "./shell/useShortcuts";

/** Props for {@link App}. Only tests pass anything. */
export interface AppProps {
  /** The session store. Defaults to the application's. */
  store?: SessionStore;
}

/** The application. */
export function App({ store = sessionStore }: AppProps = {}) {
  // Loads the session and opens the event stream for as long as the app is
  // mounted. A `session` event or a stream reconnect refetches everything.
  useSessionLifecycle(store);
  const phase = useSessionPhase(store);
  // Mounted here, above every phase, so a loading or blocked screen respects
  // an explicit theme override too — not only the shell the tree lives in.
  useApplyTheme();

  switch (phase.kind) {
    case "loading":
      return <LoadingScreen />;
    case "fatal":
      return <FatalScreen reason={phase.reason} />;
    case "blocked":
      // The core's own blocking screen. Never a partial tree.
      return <BlockingState blocking={phase.blocking} />;
    case "unavailable":
      // This client could not load the session at all. Unlike a core `blocked`
      // state, retrying is meaningful — so the screen offers exactly that and
      // nothing else. Still no tree and no signing.
      return (
        <BlockingState
          blocking={{ code: phase.error.code, message: phase.error.message, remedy: null }}
          onRetry={() => {
            void store.refresh();
          }}
        />
      );
    case "unauthorized":
      // The server wants a session token this browser has none for. A login
      // with a trusted key is the whole remedy, so that is the entire screen.
      return (
        <LoginScreen
          onSignedIn={() => {
            void store.refresh();
          }}
        />
      );
    case "ready":
      return <ReviewShell store={store} />;
  }
}

/**
 * The three-region shell.
 *
 * Split out so that every hook below runs only once a complete session exists:
 * the blocking screens mount none of it.
 */
function ReviewShell({ store }: { store: SessionStore }) {
  const index = useSessionIndex(store);
  const actions = useSessionActions(store);
  const selection = useSelectionActions();
  const cursorKey = useSelectedProjectedKey();

  // The whole cursor, projected row or member reached by a type reference:
  // that is what the inspector describes, and therefore what the narrow-viewport
  // Sheet is a view of. Below the breakpoint the inspector has no pane to live
  // in, so without this the reviewer picks a symbol and sees nothing at all.
  const inspectorKey = useSelectedKey();
  const {
    open: sheetIsOpen,
    onOpenChange: onSheetOpenChange,
    show: showInspector,
  } = useInspectorSheet(inspectorKey);

  const [searchOpen, setSearchOpen] = useState(false);
  const questionRef = useRef<QuestionComposerHandle>(null);

  const nodeByKey = index?.byKey ?? EMPTY_NODES_BY_KEY;
  const memberByKey = index?.memberByKey ?? EMPTY_MEMBERS_BY_KEY;
  const navigation = useTypeNavigation({ nodeByKey, memberByKey });

  const kinds = useMemo(() => kindsPresent(index?.nodes ?? EMPTY_NODES), [index]);

  // Presentation only: it narrows which real rows `SymbolTree` renders and
  // touches nothing that is signed. It is nonetheless persisted
  // (`src/state/preferences.ts`'s `kindFilters`), because a reviewer who has
  // narrowed a large tree to the kinds they care about otherwise re-does that
  // narrowing on every reload, and this app reloads often mid-review.
  //
  // Keyed by `session.repository.id`, one entry per repository in the single
  // stored map: a filter tuned for one repository says nothing about another,
  // and two repositories reviewed in two tabs must not overwrite each other's
  // choice.
  //
  // Stored as the *hidden* kinds rather than the *shown* ones — see
  // `hiddenKindsFor` / `filterFromHiddenKinds` in `tree/rowVisibility.ts` —
  // so a kind that appears for the first time after a rescan is shown by
  // default, since it was never named in the stored exclusion list, rather
  // than hidden by a selection made before it existed. A stored kind that no
  // longer exists in the session is simply inert; a kind newly arrived being
  // invisible would be work going unseen, which is the worse of the two
  // failures.
  const repositoryId = index?.session.repository.id ?? null;
  const [kindFilters, setKindFilters] = usePreference("kindFilters");
  const storedHiddenKinds = repositoryId === null ? undefined : kindFilters[repositoryId];
  const kindFilter = useMemo(
    () => filterFromHiddenKinds(kinds, storedHiddenKinds),
    [kinds, storedHiddenKinds],
  );
  const setKindFilter = useCallback(
    (next: ReadonlySet<SymbolKind> | null) => {
      if (repositoryId === null) return;
      setKindFilters({ ...kindFilters, [repositoryId]: hiddenKindsFor(kinds, next) });
    },
    [repositoryId, kinds, kindFilters, setKindFilters],
  );

  // Whether rows a stored signature already covers are hidden. The same
  // per-repository persistence as the kind filter above, and the same reason:
  // two repositories reviewed in two tabs must not share one reviewer's choice.
  const [hideSignedByRepository, setHideSignedByRepository] =
    usePreference("hideSignedByRepository");
  const hideSigned =
    repositoryId === null ? false : (hideSignedByRepository[repositoryId] ?? false);
  const setHideSigned = useCallback(
    (next: boolean) => {
      if (repositoryId === null) return;
      setHideSignedByRepository({ ...hideSignedByRepository, [repositoryId]: next });
    },
    [repositoryId, hideSignedByRepository, setHideSignedByRepository],
  );

  const [theme, setTheme] = useTheme();

  const placeCursor = useCallback(
    (key: string) => {
      selection.select({ kind: "projected", key });
      // Placing the cursor where it already is is a no-op in the store, so the
      // key alone cannot report it — and tapping the row again is exactly how a
      // reviewer asks for an inspector they dismissed back.
      showInspector();
    },
    [selection, showInspector],
  );

  const navigate = useCallback(
    (symbolKey: string) => {
      showInspector();
      navigation.navigate(symbolKey);
    },
    [navigation, showInspector],
  );

  /**
   * The palette drives navigation itself, so choosing a result is the one route
   * to a cursor move this file does not otherwise sit on.
   */
  const searchNavigation = useMemo(
    () => ({
      ...navigation,
      reveal: (symbolKey: string) => {
        showInspector();
        return navigation.reveal(symbolKey);
      },
    }),
    [navigation, showInspector],
  );

  /**
   * Move the cursor to the next or previous declaration that is not yet
   * covered by a stored event.
   *
   * Does not wrap: after the last one the reviewer's next move is to sign, and
   * wrapping in a large tree reads as losing one's place.
   */
  const moveToUnsigned = useCallback(
    (direction: 1 | -1): boolean => {
      if (index === null) return false;
      const nodes = index.nodes;
      const from = cursorKey === null ? -1 : nodes.findIndex((n) => n.key === cursorKey);
      const origin = from >= 0 ? from : direction === 1 ? -1 : nodes.length;
      for (let at = origin + direction; at >= 0 && at < nodes.length; at += direction) {
        const node = nodes[at];
        if (node !== undefined && node.reviewable && !node.signed) {
          placeCursor(node.key);
          return true;
        }
      }
      return false;
    },
    [index, cursorKey, placeCursor],
  );

  const cursorNode = cursorKey === null ? null : (index?.byKey.get(cursorKey) ?? null);

  // After a signature stores, move to the next declaration still needing one, so
  // signing walks the list without a trip back to the tree. When none remain,
  // dismiss the panel: there is nothing left here to act on.
  const advanceAfterSign = useCallback(
    (outcome: SignOutcome) => {
      if (outcome.kind !== "stored") return;
      if (!moveToUnsigned(1)) onSheetOpenChange(false);
    },
    [moveToUnsigned, onSheetOpenChange],
  );

  useShortcuts({
    // `S` signs the declaration under the cursor, immediately. The reviewer's
    // extension raises its own prompt over that declaration's text, which is
    // the ceremony — a keystroke can ask for it and cannot answer it. The store
    // refuses a second round while one prompt is open.
    onSign: () => {
      if (cursorNode === null || !cursorNode.reviewable || cursorNode.signed) return;
      void actions.sign(cursorNode.key).then((outcome) => {
        reportSignOutcome(outcome);
        advanceAfterSign(outcome);
      });
    },
    onNext: () => {
      moveToUnsigned(1);
    },
    onPrevious: () => {
      moveToUnsigned(-1);
    },
    onAsk: () => {
      questionRef.current?.focus();
    },
    onSearch: () => {
      setSearchOpen(true);
    },
    onEscape: () => {
      if (searchOpen) {
        setSearchOpen(false);
        return;
      }
      // A type-reference back-step wins if there is one to take.
      if (navigation.escape()) return;
      // Otherwise Escape dismisses the inspector panel. On the wide split there
      // is no Sheet and this is ignored; on a narrow viewport it closes it.
      if (sheetIsOpen) onSheetOpenChange(false);
    },
  });

  if (index === null) return null;

  const member = navigation.externalMember;

  const subject: InspectorSubject =
    member !== null
      ? { kind: "member", member: member.member, owner: member.owner }
      : cursorNode !== null
        ? { kind: "node", node: cursorNode }
        : { kind: "empty" };

  // A Sheet over an empty panel would be a door onto nothing. `sheetIsOpen`
  // already says the cursor is somewhere; this says the panel can describe it.
  const sheetOpen = sheetIsOpen && subject.kind !== "empty";
  const subjectName =
    subject.kind === "node"
      ? subject.node.name
      : subject.kind === "member"
        ? subject.member.name
        : null;

  return (
    <div className="flex h-dvh flex-col bg-background text-foreground">
      <Header
        displayName={index.session.repository.display_name}
        onOpenSearch={() => {
          setSearchOpen(true);
        }}
        // Presentation only: it still controls which of the tree's own rows
        // render and nothing else. It lives in the header, not a row of its
        // own above the tree, immediately to the left of search.
        filter={
          <KindFilter
            kinds={kinds}
            value={kindFilter}
            onChange={setKindFilter}
            hideSigned={hideSigned}
            onHideSignedChange={setHideSigned}
            className="h-8 w-8"
          />
        }
        themeToggle={<ThemeToggle theme={theme} onChange={setTheme} />}
      />

      {/*
        The tree and the panel are the page's main content, and a landmark is
        how a screen-reader user skips the header to reach them.
      */}
      <main className="flex min-h-0 flex-1 flex-col" aria-label="Symbol review">
        <SplitLayout
          className="min-h-0 flex-1"
          // Below the breakpoint the same inspector element is shown in a Sheet.
          // Open state is a view concern and lives here; the selection store is
          // untouched by it, so dismissing the Sheet keeps the cursor and the
          // next cursor move reopens the Sheet rather than closing it.
          sheetOpen={sheetOpen}
          onSheetOpenChange={onSheetOpenChange}
          // The Sheet is a dialog: name it after what it is showing rather than
          // after the region, which the panel inside already names.
          {...(subjectName !== null ? { sheetTitle: subjectName } : {})}
          tree={
            <SymbolTree
              nodes={index.nodes}
              cursorKey={cursorKey}
              onCursorKey={placeCursor}
              onNavigateToType={navigate}
              kindFilter={kindFilter}
              reviewPolicy={index.session.policy.review}
              hideSigned={hideSigned}
            />
          }
          inspector={
            <Inspector
              subject={subject}
              onNavigateToSymbol={navigate}
              {...(navigation.canGoBack
                ? {
                    onNavigateBack: () => {
                      navigation.back();
                    },
                  }
                : {})}
              slots={{
                // The one control that produces a signature, beside the exact
                // text it would cover. It renders nothing for a declaration a
                // stored event already covers.
                renderSign: (context) => (
                  <SignButton
                  key={context.symbolKey}
                  symbolKey={context.symbolKey}
                  store={store}
                  onOutcome={advanceAfterSign}
                />
                ),
                renderAsk: (context) => (
                  <QuestionComposer
                    ref={questionRef}
                    store={store}
                    symbol={context.symbol}
                    symbolName={context.symbolName}
                    question={context.question}
                  />
                ),
              }}
            />
          }
        />
      </main>

      <SearchPalette
        nodes={index.nodes}
        navigation={searchNavigation}
        open={searchOpen}
        onOpenChange={setSearchOpen}
        // `/` and `Cmd/Ctrl+K` belong to the one shortcut layer above, which
        // already carries the editing-context guard. Two listeners on `/` is a
        // real bug, not a redundancy.
        manageShortcuts={false}
      />

      <Toaster />
    </div>
  );
}

/** Nothing to say yet. Deliberately not a progress bar. */
function LoadingScreen() {
  return (
    <main className="flex min-h-dvh items-center justify-center">
      <p role="status" className="text-sm text-muted-foreground">
        Loading the review session…
      </p>
    </main>
  );
}

/**
 * The unrecoverable startup conditions.
 *
 * Both mean this page no longer belongs to a live review process. Neither is
 * retried.
 */
function FatalScreen({ reason }: { reason: FatalReason }) {
  return <BlockingState blocking={{ code: reason.kind, message: reason.message, remedy: null }} />;
}

const EMPTY_NODES_BY_KEY: ReadonlyMap<string, TreeNode> = new Map<string, TreeNode>();
const EMPTY_NODES: readonly TreeNode[] = [];
const EMPTY_MEMBERS_BY_KEY = new Map<
  string,
  { member: TreeNode["members"][number]; owner: TreeNode }
>();
