/**
 * The composition root.
 *
 * Three regions and nothing else: a small header, the actual symbol tree, and
 * the selected-symbol panel. Everything the reviewer needs to know about global
 * state is carried by those three — the tree shows which rows are undecided,
 * and `Sign`'s enabled state is the readiness signal. There is no fourth region
 * to grow a counter in, and that is the point.
 *
 * This file owns the wiring and none of the behaviour:
 *
 * - the session store starts the event stream and refetches the **complete**
 *   session on every `session` event and every reconnect, never a patch;
 * - `useShortcuts` is mounted once, here, so the review keyboard is global and
 *   its editing-context guard lives in exactly one place;
 * - `SearchPalette` is controlled from here with `manageShortcuts={false}`, so
 *   `/` has one listener rather than two;
 * - type navigation and tree selection share the one selection store, so
 *   `Escape` cannot pop a history that something else is still holding.
 *
 * Before a complete session exists there is no shell at all — one blocking
 * screen, no tree, no approval control, no `Sign`.
 */

import { useCallback, useMemo, useRef, useState } from "react";

import type { ReviewItemView, SymbolKind, TreeNode } from "@/api/types";
import {
  ApproveButton,
  FeedbackComposer,
  indexItems,
  nextPendingItemAfter,
  nextReviewItemAfter,
  previousReviewItemBefore,
  useShortcuts,
} from "@/decisions";
import type { FeedbackComposerHandle } from "@/decisions";
import { Inspector, SplitLayout, useInspectorSheet } from "@/inspector";
import type { InspectorSubject, InspectorTab } from "@/inspector";
import { LabelEditor, LabelList } from "@/labels";
import { NotesTab } from "@/notes";
import { SearchPalette, useTypeNavigation } from "@/search";
import { usePreference } from "@/state/preferences";
import { useSelectedKey, useSelectedProjectedKey, useSelectionActions } from "@/state/selection";
import type { FatalReason, SessionStore } from "@/state/session";
import {
  sessionStore,
  useSessionIndex,
  useSessionLifecycle,
  useSessionPhase,
} from "@/state/session";
import { filterFromHiddenKinds, hiddenKindsFor, KindFilter, kindsPresent, SymbolTree } from "@/tree";

import { BlockingState } from "./shell/BlockingState";
import { Header } from "./shell/Header";
import { SignButton } from "./shell/SignButton";
import { Toaster } from "./shell/Toaster";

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
      // nothing else. Still no tree, no approval control, no `Sign`.
      return (
        <BlockingState
          blocking={{ code: phase.error.code, message: phase.error.message, remedy: null }}
          onRetry={() => {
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
  const selection = useSelectionActions();
  const selectedKey = useSelectedProjectedKey();

  // The whole selection, projected row or symbol reached by a type reference:
  // that is what the inspector describes, and therefore what the narrow-viewport
  // Sheet is a view of. Below the breakpoint the inspector has no pane to live
  // in, so without this the reviewer selects a symbol and sees nothing at all.
  const inspectorKey = useSelectedKey();
  const {
    open: sheetIsOpen,
    onOpenChange: onSheetOpenChange,
    show: showInspector,
  } = useInspectorSheet(inspectorKey);

  const [searchOpen, setSearchOpen] = useState(false);
  const [tab, setTab] = useState<InspectorTab>("review");
  const feedbackRef = useRef<FeedbackComposerHandle>(null);

  const nodeByKey = index?.nodeByKey ?? EMPTY_NODES_BY_KEY;
  const navigation = useTypeNavigation({ nodeByKey });

  const kinds = useMemo(
    () => kindsPresent(index?.nodes ?? EMPTY_NODES),
    [index],
  );

  // Presentation only: it narrows which real rows `SymbolTree` renders and
  // never touches a decision, `session.readiness`, or `Sign`. It is
  // nonetheless persisted (`src/state/preferences.ts`'s `kindFilters`),
  // because a reviewer who has narrowed a large tree to the kinds they care
  // about otherwise re-does that narrowing on every reload, and this app
  // reloads often mid-review.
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
  // invisible would be review work going unseen, which is the worse of the
  // two failures.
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

  const selectKey = useCallback(
    (key: string) => {
      selection.select({ kind: "projected", key });
      // Selecting what is already selected is a no-op in the store, so the key
      // alone cannot report it — and tapping the row again is exactly how a
      // reviewer asks for an inspector they dismissed back.
      showInspector();
    },
    [selection, showInspector],
  );

  const navigate = useCallback(
    (symbolKey: string) => {
      showInspector();
      void navigation.navigate(symbolKey);
    },
    [navigation, showInspector],
  );

  /**
   * The palette drives navigation itself, so choosing a result is the one route
   * to a selection this file does not otherwise sit on.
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

  /** Move selection to the next or previous review item, skipping context. */
  const moveToItem = useCallback(
    (direction: 1 | -1) => {
      if (index === null) return;
      const nodes = index.nodes;
      const itemsById = index.itemById;
      const from = selectedKey === null ? null : index.indexOfKey(selectedKey);
      const origin = from ?? (direction === 1 ? -1 : nodes.length);
      const cursor =
        direction === 1
          ? nextReviewItemAfter(nodes, itemsById, origin)
          : previousReviewItemBefore(nodes, itemsById, origin);
      if (cursor === null) return;
      selectKey(cursor.node.key);
    },
    [index, selectedKey, selectKey],
  );

  /**
   * Selection after a decision lands.
   *
   * Read from the store rather than from `index`, which is the render's older
   * snapshot: the item just decided must not still look pending.
   */
  const advancePast = useCallback(
    (item: ReviewItemView) => {
      const current = store.getState();
      if (current.phase.kind !== "ready") return;
      const session = current.phase.session;
      const at = session.nodes.findIndex((node: TreeNode) => node.item_id === item.id);
      const next = nextPending(session.nodes, session.items, at);
      if (next !== null) selectKey(next);
    },
    [store, selectKey],
  );

  const selectedItem = selectedKey === null ? null : (index?.itemByNodeKey.get(selectedKey) ?? null);

  useShortcuts({
    onApprove: () => {
      // Exactly one item digest, never a subtree. The store sends the digest
      // and the revision it holds, and a stale write is rejected, not applied.
      if (selectedItem === null || !selectedItem.approvable) return;
      if (selectedItem.decision === "approved") return;
      void store.approveItem(selectedItem.id).then((outcome) => {
        if (outcome.kind === "applied") advancePast(selectedItem);
      });
    },
    onFeedback: () => {
      setTab("review");
      feedbackRef.current?.focus();
    },
    onNextItem: () => {
      moveToItem(1);
    },
    onPreviousItem: () => {
      moveToItem(-1);
    },
    onSearch: () => {
      setSearchOpen(true);
    },
    onNotes: () => {
      setTab("notes");
    },
    onEscape: () => {
      if (searchOpen) {
        setSearchOpen(false);
        return;
      }
      // Returns false when the reviewer did not arrive here by following a
      // type reference, in which case `Escape` means nothing here.
      navigation.escape();
    },
  });

  if (index === null) return null;

  const external = navigation.externalSymbol;
  const selectedNode = selectedKey === null ? null : (index.nodeByKey.get(selectedKey) ?? null);
  const externalItem =
    external?.item_id == null ? null : (index.itemById.get(external.item_id) ?? null);

  const subject: InspectorSubject =
    external !== null
      ? { kind: "symbol", symbol: external, item: externalItem }
      : selectedNode !== null
        ? { kind: "node", node: selectedNode, item: selectedItem }
        : { kind: "empty" };

  // A callable's parameters and an enum's variants are shown on the symbol
  // itself. They are parts of its declaration, not declarations of their own,
  // so the panel reads them from the tree rather than from a decision.
  const members =
    selectedNode === null
      ? undefined
      : (index.childKeysByParent.get(selectedNode.key) ?? EMPTY_KEYS)
          .map((key) => index.nodeByKey.get(key))
          .filter((node): node is TreeNode => node !== undefined);

  const revision = index.session.revision;

  // A Sheet over an empty panel would be a door onto nothing. `sheetIsOpen`
  // already says a symbol is selected; this says the panel can describe it.
  const sheetOpen = sheetIsOpen && subject.kind !== "empty";
  const subjectName =
    subject.kind === "node"
      ? subject.node.name
      : subject.kind === "symbol"
        ? subject.symbol.name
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
            className="h-8 w-8"
          />
        }
      />

      <SplitLayout
        className="min-h-0 flex-1"
        // Below the breakpoint the same inspector element is shown in a Sheet.
        // Open state is a view concern and lives here; the selection store is
        // untouched by it, so dismissing the Sheet keeps the selection and the
        // next selection moves the Sheet rather than closing it.
        sheetOpen={sheetOpen}
        onSheetOpenChange={onSheetOpenChange}
        // The Sheet is a dialog: name it after what it is showing rather than
        // after the region, which the panel inside already names.
        {...(subjectName !== null ? { sheetTitle: subjectName } : {})}
        tree={
          <SymbolTree
            nodes={index.nodes}
            items={index.session.items}
            selectedKey={selectedKey}
            onSelectKey={selectKey}
            onNavigateToType={navigate}
            kindFilter={kindFilter}
            reviewPolicy={index.session.policy.review ?? null}
          />
        }
        inspector={
          <Inspector
            subject={subject}
            tab={tab}
            onTabChange={setTab}
            onNavigateToSymbol={navigate}
            {...(members !== undefined ? { members } : {})}
            {...(navigation.canGoBack
              ? {
                  onNavigateBack: () => {
                    navigation.back();
                  },
                }
              : {})}
            slots={{
              renderDecisions: (context) => (
                <div className="space-y-3">
                  <ApproveButton
                    item={context.item}
                    node={selectedNode}
                    revision={revision}
                    onAdvance={() => {
                      advancePast(context.item);
                    }}
                  />
                  <FeedbackComposer ref={feedbackRef} item={context.item} revision={revision} />
                </div>
              ),
              renderNotes: (context) => (
                <NotesTab symbolKey={context.symbolKey} symbolName={context.symbolName} />
              ),
              renderLabels: (context) => (
                <span className="inline-flex items-baseline gap-2">
                  <LabelList labels={context.labels} />
                  <LabelEditor
                    symbolKey={context.symbolKey}
                    labels={context.labels}
                    sessionRevision={revision}
                    supported={context.editable}
                  />
                </span>
              ),
            }}
          />
        }
      />

      {/*
        Signing sits after the review surface, not above it. The work is one
        decision per symbol; signing is the single act that follows every one of
        them, so it reads last. In the header it competed with the tree for the
        reviewer's attention while being the one thing they cannot do yet.
      */}
      <footer className="flex shrink-0 items-center justify-end border-t border-border px-sg-gutter py-2">
        <SignButton store={store} />
      </footer>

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

/**
 * The key of the next row awaiting a decision, strictly after `at`.
 *
 * Does not wrap: after the final decision the reviewer's next move is `Sign`,
 * not another lap, and wrapping in a large tree reads as losing one's place.
 */
function nextPending(
  nodes: readonly TreeNode[],
  items: readonly ReviewItemView[],
  at: number,
): string | null {
  return nextPendingItemAfter(nodes, indexItems(items), at)?.node.key ?? null;
}

const EMPTY_NODES_BY_KEY: ReadonlyMap<string, TreeNode> = new Map<string, TreeNode>();
const EMPTY_NODES: readonly TreeNode[] = [];
/** No children, shared so an empty member list keeps a stable identity. */
const EMPTY_KEYS: readonly string[] = [];
