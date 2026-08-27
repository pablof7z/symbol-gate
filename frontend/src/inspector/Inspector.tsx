import * as React from "react";

import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import { usePreference } from "@/state/preferences";

import { CanonicalFacts, FactList, FactRow, FactValue } from "./CanonicalFacts";
import type {
  DocLink,
  ReviewItemView,
  Shape,
  SymbolAncestor,
  SymbolKind,
  SymbolView,
  TreeNode,
  TypeRefRole,
  TypeReference,
  Visibility,
} from "./deps";
import { buildTypeResolver, firstResolver, visibilityLabel } from "./factFormat";
import type { TypeResolver } from "./factFormat";
import { InspectorTabs } from "./InspectorTabs";
import type { InspectorTab } from "./InspectorTabs";
import { SymbolDocs } from "./SymbolDocs";
import { SymbolMembers } from "./SymbolMembers";
import { SymbolHeader } from "./SymbolHeader";

/** What the panel is currently describing. */
export type InspectorSubject =
  /** Nothing selected. */
  | { kind: "empty" }
  /**
   * A row of the projected tree. `item` is the review item the node names
   * through `item_id`, or `null` for unchanged context.
   */
  | { kind: "node"; node: TreeNode; item?: ReviewItemView | null }
  /**
   * A symbol reached by following a type reference, from `GET /symbol`. `item`
   * is non-null when that symbol is itself a current review item, in which case
   * its ordinary decision controls apply.
   */
  | { kind: "symbol"; symbol: SymbolView; item?: ReviewItemView | null };

/** Passed to the approval and feedback controls owned by F-DECISIONS. */
export interface DecisionSlotContext {
  /**
   * The one item this panel decides. There is never a second: no parent, child,
   * sibling, label peer, or referenced type is represented here.
   */
  item: ReviewItemView;
  symbolKey: string;
  symbolName: string;
}

/** Passed to the Markdown note editor owned by F-NOTES. */
export interface NotesSlotContext {
  symbolKey: string;
  symbolName: string;
  /** `note_path` from the item, when the selected symbol has one. */
  notePath: string | null;
}

/** Passed to the inline labels / label popover owned by F-NOTES. */
export interface LabelsSlotContext {
  symbolKey: string;
  labels: string[];
  /**
   * False for a symbol that comes from the approved surface — a removed node or
   * an approved-surface reference. A label edit regenerates a *current* item,
   * so there is nothing to regenerate for those.
   */
  editable: boolean;
}

export interface InspectorSlots {
  /**
   * Rendered at the end of the Review tab, and **only** when the subject
   * resolves to a review item. Unchanged context and out-of-projection
   * references never call it, which is how the panel guarantees it exposes no
   * approval action for them.
   */
  renderDecisions?: (context: DecisionSlotContext) => React.ReactNode;
  /**
   * Rendered as the Notes tab's content. When it is absent the Notes tab is not
   * rendered at all — an empty second tab would be chrome.
   */
  renderNotes?: (context: NotesSlotContext) => React.ReactNode;
  /** Rendered in the header in place of the plain label list. */
  renderLabels?: (context: LabelsSlotContext) => React.ReactNode;
}

export interface InspectorProps {
  subject: InspectorSubject;
  slots?: InspectorSlots;
  /**
   * Controlled tab. Omit it and the panel keeps the tab in F-CLIENT's
   * presentation-only `inspectorTab` preference, which is also what makes the
   * reviewer's tab survive the split ⇄ Sheet swap.
   */
  tab?: InspectorTab;
  onTabChange?: (tab: InspectorTab) => void;
  /**
   * Resolves a type name that appears inside a canonical value to a symbol key.
   *
   * The panel already resolves the selected symbol's own `type_references`.
   * Pass this to resolve names the selected symbol does not reference — most
   * importantly the *before* side of a change, whose types belong to the
   * previous surface. It is consulted after the local references.
   */
  resolveType?: TypeResolver;
  /**
   * The selected node's direct children, when the subject is a tree node.
   *
   * The panel shows a callable's parameters and an enum's variants here,
   * because those are parts of the declaration rather than declarations of
   * their own — there is no row for them and no decision to make about one.
   * The Inspector does not read the session, so the caller supplies them.
   */
  members?: readonly TreeNode[];
  /** Opens a symbol by canonical key. Type names are inert without it. */
  onNavigateToSymbol?: (symbolKey: string) => void;
  /**
   * Returns to the previously inspected symbol. Rendered as a control whenever
   * it is supplied. Tree scroll and expansion are untouched because the panel
   * neither owns nor re-renders the tree.
   */
  onNavigateBack?: () => void;
  backLabel?: string;
  className?: string;
}

interface Resolved {
  key: string;
  name: string;
  symbolKind: SymbolKind;
  visibility: Visibility;
  summary: string | null;
  /** Source-owned prose beyond the summary, `null` when there is none. */
  extendedDocumentation: string | null;
  /** Intra-doc links from the symbol's documentation. */
  docLinks: readonly DocLink[];
  shape: Shape;
  typeReferences: TypeReference[];
  labels: string[];
  /** Non-null only when the tree does not already show the ancestry. */
  ancestors: SymbolAncestor[] | null;
  /**
   * Name of the declaration this symbol was declared inside, when the payload
   * carries it. Only a member's absence statement uses it, to name the row the
   * decision was taken on instead.
   */
  owner: string | null;
  inProjection: boolean;
  /** From the current surface rather than the approved one. */
  current: boolean;
  item: ReviewItemView | null;
}

function resolveSubject(subject: InspectorSubject): Resolved | null {
  if (subject.kind === "empty") return null;

  if (subject.kind === "node") {
    const { node } = subject;
    return {
      key: node.key,
      name: node.name,
      symbolKind: node.kind,
      visibility: node.visibility,
      summary: node.summary,
      extendedDocumentation: node.extended_documentation,
      docLinks: node.doc_links,
      shape: node.shape,
      typeReferences: node.type_references,
      labels: node.labels,
      // A projected node's ancestors are the rows above it in the tree. The
      // panel repeating them would be the duplicated qualified path the design
      // rules out.
      ancestors: null,
      // A row carries only its parent's key, and the panel cannot resolve a key
      // to a name without reading the session it deliberately does not read.
      owner: null,
      inProjection: true,
      current: node.presence === "current",
      item: subject.item ?? null,
    };
  }

  const { symbol } = subject;
  return {
    key: symbol.key,
    name: symbol.name,
    symbolKind: symbol.kind,
    visibility: symbol.visibility,
    summary: symbol.summary,
    extendedDocumentation: symbol.extended_documentation,
    docLinks: symbol.doc_links,
    shape: symbol.shape,
    typeReferences: symbol.type_references,
    labels: symbol.labels,
    // Outside the projection there is no hierarchy on screen to read the
    // ancestry from, so showing it is the only way to disambiguate the name.
    ancestors: symbol.in_projection ? null : symbol.ancestors,
    owner: symbol.ancestors[0]?.name ?? null,
    inProjection: symbol.in_projection,
    current: symbol.source === "current",
    item: subject.item ?? null,
  };
}

// Roles the tree row already renders as part of the symbol's compact shape.
// Repeating them in the panel would say nothing the reviewer cannot see.
const ROLES_ALREADY_IN_ROW: readonly TypeRefRole[] = ["declared_type", "return_type", "payload"];

const ROLE_LABELS: Readonly<Record<TypeRefRole, string>> = {
  declared_type: "type",
  return_type: "returns",
  payload: "payload",
  bound: "bounds",
  implements: "implements",
  extends: "extends",
};

/** The stored tab is a free-form string; anything unrecognised falls back. */
function asTab(value: string): InspectorTab {
  return value === "notes" ? "notes" : "review";
}

/** Kinds the wire folds into the declaration that owns them (`MemberView`). */
const MEMBER_KINDS: readonly SymbolKind[] = ["parameter", "enum_variant"];

/**
 * Why the selected symbol has no decision, said in one line.
 *
 * A reviewer must never have to infer this from a missing button. The reasons
 * are not interchangeable: a member is decided elsewhere and always will be, a
 * reference is outside this review entirely, and an unchanged row simply did
 * not move — three different answers to "will I ever be asked about this?".
 *
 * Only what the payload proves. `REVIEW-API.md` guarantees a member carries no
 * `item_id` and that every decision concerning it is taken on its owner's row,
 * and `in_projection` is stated outright. Visibility is **not** such a proof:
 * `exclude_non_public` is a policy field the wire never sends — `PolicyState`
 * carries a digest and nothing else — and `typescript-app.json` ships a
 * `private` node with `reviewable: true`, so private does not imply excluded.
 * The private line therefore states visibility beside the absence rather than
 * as its cause, and earns its place by moving that fact out of the fact list
 * and up to where the decision would have been.
 */
function absenceReason(resolved: Resolved): { text: string; statesVisibility: boolean } {
  const plain = (text: string) => ({ text, statesVisibility: false });

  if (MEMBER_KINDS.includes(resolved.symbolKind)) {
    return plain(
      resolved.owner === null
        ? "Decided on the declaration it belongs to."
        : `Decided on ${resolved.owner}.`,
    );
  }
  if (!resolved.inProjection) return plain("Not part of the current review.");
  if (resolved.visibility === "private") {
    return { text: "Not up for review. Declared private.", statesVisibility: true };
  }
  return plain("Unchanged context. Nothing to decide here.");
}

const ROLE_ORDER: readonly TypeRefRole[] = [
  "declared_type",
  "return_type",
  "payload",
  "bound",
  "implements",
  "extends",
];

/**
 * The selected-symbol panel.
 *
 * It is secondary to the tree by construction: it holds the selected symbol's
 * decision, the canonical facts that actually changed, notes, labels and type
 * navigation, and nothing else. No source path, no line number, no copied
 * declaration, no generated rationale, no importance score, no related-symbols
 * section, and no control for any item other than the selected one.
 */
export function Inspector({
  subject,
  slots,
  tab,
  onTabChange,
  resolveType,
  members,
  onNavigateToSymbol,
  onNavigateBack,
  backLabel = "Back",
  className,
}: InspectorProps) {
  const resolved = resolveSubject(subject);
  const [storedTab, setStoredTab] = usePreference("inspectorTab");
  const activeTab: InspectorTab = tab ?? asTab(storedTab);
  const handleTabChange = React.useCallback(
    (next: InspectorTab) => {
      if (tab === undefined) setStoredTab(next);
      onTabChange?.(next);
    },
    [tab, setStoredTab, onTabChange],
  );

  const localResolver = React.useMemo(
    () => buildTypeResolver(resolved?.typeReferences ?? []),
    [resolved?.typeReferences],
  );
  const resolver = React.useMemo(
    () => (resolveType === undefined ? localResolver : firstResolver(localResolver, resolveType)),
    [localResolver, resolveType],
  );

  const back =
    onNavigateBack === undefined ? null : (
      <Button
        variant="ghost"
        size="sm"
        className="-ml-2 h-6 self-start px-2 text-[0.6875rem] text-[hsl(var(--sg-secondary))]"
        onClick={onNavigateBack}
        data-testid="inspector-back"
      >
        {backLabel}
      </Button>
    );

  if (resolved === null) {
    return (
      <section
        aria-label="Selected symbol"
        className={cn("flex h-full min-h-0 flex-col p-4", className)}
        data-testid="inspector"
        data-state="empty"
      >
        {back}
        <p
          className="text-[0.75rem] text-[hsl(var(--sg-muted))]"
          data-testid="inspector-empty"
        >
          Select a symbol.
        </p>
      </section>
    );
  }

  const { item } = resolved;
  const navigation = {
    resolveType: resolver,
    ...(onNavigateToSymbol !== undefined ? { onNavigateToSymbol } : {}),
  };

  // A field the change table already carries must not appear again below it.
  const changedFields = new Set((item?.changes ?? []).map((change) => change.field));
  const absence = item === null ? absenceReason(resolved) : null;
  // When the absence line names visibility, the fact row below it would be the
  // same fact twice — one line apart.
  const facts = symbolFacts(
    resolved,
    navigation,
    changedFields,
    absence?.statesVisibility ?? false,
  );

  const reviewContent = (
    <div className="space-y-4" data-testid="inspector-review">
      {absence !== null ? (
        <p
          className="text-[0.75rem] text-[hsl(var(--sg-secondary))]"
          data-testid="inspector-read-only"
        >
          {absence.text}
        </p>
      ) : null}

      <SymbolDocs
        extended={resolved.extendedDocumentation}
        links={resolved.docLinks}
        {...(navigation.onNavigateToSymbol !== undefined
          ? { onNavigateToSymbol: navigation.onNavigateToSymbol }
          : {})}
      />

      {members !== undefined ? (
        <SymbolMembers
          subjectKind={resolved.symbolKind}
          candidates={members}
          {...navigation}
        />
      ) : null}

      {item !== null && item.changes.length > 0 ? (
        <CanonicalFacts changes={item.changes} {...navigation} />
      ) : null}

      {facts.length > 0 ? (
        <section aria-label="Symbol facts">
          <FactList testId="symbol-facts">{facts}</FactList>
        </section>
      ) : null}

      {item === null
        ? null
        : slots?.renderDecisions?.({
            item,
            symbolKey: resolved.key,
            symbolName: resolved.name,
          })}
    </div>
  );

  const notesSlot = slots?.renderNotes;

  return (
    <section
      aria-label="Selected symbol"
      className={cn("flex h-full min-h-0 flex-col gap-3 p-4", className)}
      data-testid="inspector"
      data-symbol-key={resolved.key}
      data-in-projection={resolved.inProjection}
      data-reviewable={item !== null}
    >
      {back}

      <SymbolHeader
        name={resolved.name}
        kind={resolved.symbolKind}
        summary={resolved.summary}
        summaryMissing={item?.completeness.state === "missing_summary"}
        operation={item?.operation ?? null}
        labels={resolved.labels}
        {...(resolved.ancestors !== null ? { ancestors: resolved.ancestors } : {})}
        {...(slots?.renderLabels !== undefined
          ? {
              labelsSlot: slots.renderLabels({
                symbolKey: resolved.key,
                labels: resolved.labels,
                editable: resolved.current,
              }),
            }
          : {})}
      />

      <ScrollArea className="min-h-0 flex-1">
        {notesSlot === undefined ? (
          reviewContent
        ) : (
          <InspectorTabs
            value={activeTab}
            onValueChange={handleTabChange}
            review={reviewContent}
            notes={
              <div data-testid="inspector-notes">
                {notesSlot({
                  symbolKey: resolved.key,
                  symbolName: resolved.name,
                  notePath: item?.note_path ?? null,
                })}
              </div>
            }
          />
        )}
      </ScrollArea>
    </section>
  );
}

/** Canonical field names covered by each fact row, so neither is said twice. */
const ROLE_FIELDS: Readonly<Record<TypeRefRole, string | null>> = {
  declared_type: "shape.declared_type",
  return_type: "shape.return_type",
  payload: "shape.payload",
  bound: "shape.bounds",
  implements: null,
  extends: null,
};

/**
 * The canonical facts the tree row cannot carry.
 *
 * Row anatomy already shows name, compact shape, kind, labels and summary, so
 * none of those appear here. What is left is visibility, modifiers, bounds and
 * default value — and, only when there is no tree row to read them from, the
 * declared/return/payload types and the parameter count.
 *
 * `changedFields` removes anything the before/after table above already states.
 * The change is the fact worth reading; repeating the current value under it
 * would be the same fact twice. `visibilityStated` does the same for the
 * absence line, which promotes visibility to the top of the panel when it is
 * what distinguishes this symbol from a reviewable one.
 */
function symbolFacts(
  resolved: Resolved,
  navigation: { resolveType: TypeResolver; onNavigateToSymbol?: (key: string) => void },
  changedFields: ReadonlySet<string>,
  visibilityStated: boolean,
): React.ReactNode[] {
  const rows: React.ReactNode[] = [];
  const { shape, inProjection } = resolved;
  const stated = (field: string | null) =>
    field !== null && (changedFields.has(field) || changedFields.has("resolved_type_references"));

  const visibility = visibilityLabel(resolved.visibility);
  if (visibility !== null && !visibilityStated && !changedFields.has("visibility")) {
    rows.push(
      <FactRow key="visibility" label="visibility">
        <span className="font-mono">{visibility}</span>
      </FactRow>,
    );
  }

  if (shape.modifiers.length > 0 && !changedFields.has("shape.modifiers")) {
    rows.push(
      <FactRow key="modifiers" label="modifiers">
        <span className="font-mono">{shape.modifiers.join(" ")}</span>
      </FactRow>,
    );
  }

  const byRole = new Map<TypeRefRole, TypeReference[]>();
  for (const reference of resolved.typeReferences) {
    if (inProjection && ROLES_ALREADY_IN_ROW.includes(reference.role)) continue;
    if (stated(ROLE_FIELDS[reference.role])) continue;
    const existing = byRole.get(reference.role);
    if (existing === undefined) byRole.set(reference.role, [reference]);
    else existing.push(reference);
  }

  for (const role of ROLE_ORDER) {
    const references = byRole.get(role);
    if (references === undefined || references.length === 0) continue;
    rows.push(
      <FactRow key={`role-${role}`} label={ROLE_LABELS[role]}>
        <span data-testid="type-reference" data-role={role}>
          {references.map((reference, index) => (
            <React.Fragment key={`${reference.text}-${index}`}>
              {index > 0 ? <span aria-hidden="true">, </span> : null}
              <FactValue value={reference.text} {...navigation} />
            </React.Fragment>
          ))}
        </span>
      </FactRow>,
    );
  }

  // `shape.bounds` restates the `bound` references as plain strings; when the
  // navigable form is present the plain one would be the same fact twice.
  if (shape.bounds.length > 0 && !byRole.has("bound") && !changedFields.has("shape.bounds")) {
    rows.push(
      <FactRow key="bounds" label="bounds">
        <span className="font-mono">{shape.bounds.join(" + ")}</span>
      </FactRow>,
    );
  }

  if (
    shape.default_value !== undefined &&
    shape.default_value.length > 0 &&
    !changedFields.has("shape.default_value")
  ) {
    rows.push(
      <FactRow key="default" label="default value">
        <span className="font-mono">{shape.default_value}</span>
      </FactRow>,
    );
  }

  // A callable carries no parameter count. Any parent field derived from its
  // children would make adding one parameter produce two review items — the
  // parameter and the callable — which is the redundant parent approval the
  // child-independent design exists to prevent. The parameter rows are the
  // record, and in the projection every one of them is already on screen.

  return rows;
}
