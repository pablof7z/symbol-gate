/**
 * The panel for whatever the reviewer's cursor is on.
 *
 * It is secondary to the tree by construction. It holds four things and
 * nothing else: the exact declaration text a signature would cover, the
 * documentation the reviewer judges that text against, the parts of the
 * declaration, and the question channel. No source path, no line number, no
 * generated rationale, no importance score, no related-symbols section, and no
 * control that touches any symbol other than this one.
 *
 * # The declaration is the product
 *
 * `node.declaration` is the string the browser hands to `window.nostr` and the
 * string `symbol-gate verify` re-renders and compares. It is rendered verbatim:
 * never re-indented, never re-wrapped, never syntax-coloured into a different
 * sequence of characters. A signature covers bytes, and a panel that prettified
 * them would be showing the reviewer something other than what they signed.
 *
 * The documentation is deliberately *outside* it. An agent answering a question
 * rewrites documentation, and if documentation were part of the signed text
 * every answer would invalidate the signature that prompted it.
 *
 * # "Signature stored" is not "approved"
 *
 * `node.signed` says an event covering this exact text is in the repository.
 * Nothing in the browser checked who signed it, and a coding agent with write
 * access can produce such an event at will. `symbol-gate verify` is what
 * decides, against the repository's trusted keys, and no string in this panel
 * may claim otherwise.
 */

import * as React from "react";

import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";

import type {
  DocLink,
  MemberView,
  Shape,
  SymbolKind,
  TreeNode,
  TypeRefRole,
  TypeReference,
  Visibility,
} from "./deps";
import { buildTypeResolver, firstResolver, visibilityLabel } from "./factFormat";
import type { TypeResolver } from "./factFormat";
import { FactList, FactRow, FactValue } from "./Facts";
import { SymbolDocs } from "./SymbolDocs";
import { SymbolHeader } from "./SymbolHeader";
import { SymbolMembers } from "./SymbolMembers";

/** What the panel is currently describing. */
export type InspectorSubject =
  /** The cursor is nowhere. */
  | { kind: "empty" }
  /** A row of the projected tree. */
  | { kind: "node"; node: TreeNode }
  /**
   * A member reached by following a type reference: a parameter, a variant or a
   * field. It has no row and nothing of its own to sign, so it is shown
   * read-only, named against the declaration that owns it.
   */
  | { kind: "member"; member: MemberView; owner: TreeNode };

/** Passed to the question form the shell owns. */
export interface AskSlotContext {
  /** The readable symbol path — the `symbol` tag on this declaration's event. */
  symbol: string;
  symbolName: string;
  /** The reviewer's open question, when one has been asked. */
  question: string | null;
  /** The agent's answer, read from the note file, when one has been written. */
  note: string | null;
}

/** Passed to the signing control the shell owns. */
export interface SignSlotContext {
  /** The canonical key of the declaration on screen. */
  symbolKey: string;
  /** Its readable symbol path — the `symbol` tag its event would carry. */
  symbol: string;
  /** Whether a stored event already covers this exact text. */
  signed: boolean;
}

export interface InspectorSlots {
  /**
   * Rendered inside the declaration block, directly beneath the exact text a
   * signature would cover, and **only** where there is text to cover.
   *
   * The panel offers the place and the shell supplies the control, for the same
   * reason it supplies the question form: producing a signature needs the
   * session store and the reviewer's extension, and this panel is allowed to
   * know about neither. Whether the control appears at all — for a declaration
   * a stored event already covers, say — is the slot's decision, not the
   * panel's.
   */
  renderSign?: (context: SignSlotContext) => React.ReactNode;
  /**
   * Rendered at the end of the panel, and **only** for a reviewable
   * declaration. A member and an excluded symbol never call it: there is no
   * symbol path to address a question to.
   */
  renderAsk?: (context: AskSlotContext) => React.ReactNode;
}

export interface InspectorProps {
  subject: InspectorSubject;
  slots?: InspectorSlots;
  /**
   * Resolves a type name that appears inside a value to a symbol key.
   *
   * The panel already resolves the subject's own `type_references`. Pass this
   * to resolve names the subject does not reference. It is consulted after the
   * local references.
   */
  resolveType?: TypeResolver;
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
  typeReferences: readonly TypeReference[];
  labels: readonly string[];
  members: readonly MemberView[];
  /**
   * The declaration this symbol is part of, for a member. `null` for a row,
   * whose place is already drawn by the hierarchy above it.
   */
  owner: string | null;
  /** Whether a human approves this declaration on its own. */
  reviewable: boolean;
  /** The exact text a signature covers, `null` when there is nothing to sign. */
  declaration: string | null;
  /** The readable symbol path, `null` when the symbol is not approvable. */
  symbol: string | null;
  /** Whether a stored event covers this exact declaration. Never authorization. */
  signed: boolean;
  question: string | null;
  note: string | null;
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
      members: node.members,
      owner: null,
      reviewable: node.reviewable,
      declaration: node.declaration,
      symbol: node.symbol,
      signed: node.signed,
      question: node.question,
      note: node.note,
    };
  }

  const { member, owner } = subject;
  return {
    key: member.key,
    name: member.name,
    symbolKind: member.kind,
    // A member's own visibility is not on the wire: it is part of the owner's
    // declaration text, which is the only place its accessibility is decided.
    visibility: "unspecified",
    summary: member.summary,
    extendedDocumentation: null,
    docLinks: [],
    shape: member.shape,
    typeReferences: member.type_references,
    labels: [],
    members: [],
    owner: owner.name,
    reviewable: false,
    declaration: null,
    symbol: null,
    signed: false,
    question: null,
    note: null,
  };
}

// Roles the tree row already renders as part of the symbol's compact shape.
// Repeating them in the panel would say nothing the reviewer cannot see.
const ROLES_ALREADY_IN_ROW: readonly TypeRefRole[] = [
  "declared_type",
  "return_type",
  "payload",
];

const ROLE_LABELS: Readonly<Record<TypeRefRole, string>> = {
  declared_type: "type",
  return_type: "returns",
  payload: "payload",
  bound: "bounds",
  implements: "implements",
  extends: "extends",
};

const ROLE_ORDER: readonly TypeRefRole[] = [
  "declared_type",
  "return_type",
  "payload",
  "bound",
  "implements",
  "extends",
];

/**
 * Why this symbol has nothing to sign, said in one line.
 *
 * A reviewer must never have to infer this from a missing control, and the two
 * reasons are not interchangeable: a member is covered by the declaration that
 * contains it and always will be, whereas a policy-excluded symbol is outside
 * review altogether.
 *
 * Only what the payload proves. A member is `reviewable: false` with an owner;
 * everything else non-reviewable was excluded by the signed policy. Visibility
 * is stated beside the reason rather than as the reason: it is one of several
 * rules the policy may apply, and the wire does not say which one fired.
 */
function absenceReason(resolved: Resolved): { text: string; statesVisibility: boolean } {
  if (resolved.owner !== null) {
    return { text: `Part of ${resolved.owner}. Signed with it.`, statesVisibility: false };
  }
  if (resolved.visibility === "private") {
    return { text: "Not up for review. Declared private.", statesVisibility: true };
  }
  return { text: "Not up for review. The policy excludes it.", statesVisibility: false };
}

/** The panel for whatever the cursor is on. */
export function Inspector({
  subject,
  slots,
  resolveType,
  onNavigateToSymbol,
  onNavigateBack,
  backLabel = "Back",
  className,
}: InspectorProps) {
  const resolved = resolveSubject(subject);

  const localResolver = React.useMemo(
    () => buildTypeResolver([...(resolved?.typeReferences ?? [])]),
    [resolved?.typeReferences],
  );
  const resolver = React.useMemo(
    () =>
      resolveType === undefined ? localResolver : firstResolver(localResolver, resolveType),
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
          className="text-[0.75rem] text-[hsl(var(--sg-secondary))]"
          data-testid="inspector-empty"
        >
          Select a symbol.
        </p>
      </section>
    );
  }

  const navigation = {
    resolveType: resolver,
    ...(onNavigateToSymbol !== undefined ? { onNavigateToSymbol } : {}),
  };

  const absence = resolved.reviewable ? null : absenceReason(resolved);
  // When the absence line names visibility, the fact row below it would be the
  // same fact twice — one line apart.
  const facts = symbolFacts(resolved, navigation, absence?.statesVisibility ?? false);
  const ask = slots?.renderAsk;
  const sign = slots?.renderSign;

  return (
    <section
      aria-label="Selected symbol"
      className={cn("flex h-full min-h-0 flex-col gap-3 p-4", className)}
      data-testid="inspector"
      data-symbol-key={resolved.key}
      data-reviewable={resolved.reviewable}
      data-signed={resolved.signed}
    >
      {back}

      <SymbolHeader
        name={resolved.name}
        kind={resolved.symbolKind}
        summary={resolved.summary}
        labels={[...resolved.labels]}
        {...(resolved.owner !== null ? { owner: resolved.owner } : {})}
      />

      <ScrollArea className="min-h-0 flex-1">
        <div className="space-y-4" data-testid="inspector-body">
          {absence !== null ? (
            <p
              className="text-[0.75rem] text-[hsl(var(--sg-secondary))]"
              data-testid="inspector-read-only"
            >
              {absence.text}
            </p>
          ) : null}

          {resolved.declaration !== null ? (
            <DeclarationBlock
              declaration={resolved.declaration}
              signed={resolved.signed}
              sign={
                sign !== undefined && resolved.symbol !== null
                  ? sign({
                      symbolKey: resolved.key,
                      symbol: resolved.symbol,
                      signed: resolved.signed,
                    })
                  : null
              }
            />
          ) : null}

          <SymbolDocs
            extended={resolved.extendedDocumentation}
            links={[...resolved.docLinks]}
            {...(navigation.onNavigateToSymbol !== undefined
              ? { onNavigateToSymbol: navigation.onNavigateToSymbol }
              : {})}
          />

          <SymbolMembers members={resolved.members} {...navigation} />

          {facts.length > 0 ? (
            <section aria-label="Symbol facts">
              <FactList testId="symbol-facts">{facts}</FactList>
            </section>
          ) : null}

          {resolved.note !== null ? (
            <section aria-label="Answer" data-testid="symbol-note">
              <h3 className="mb-1.5 text-sg-secondary text-[hsl(var(--sg-secondary))]">
                Answer
              </h3>
              {/* The agent wrote this into the repository. It is prose about
                  the symbol and is not part of anything signed, which is
                  exactly why answering a question can never invalidate a
                  signature. */}
              <p className="whitespace-pre-wrap text-sg-summary text-muted-foreground">
                {resolved.note}
              </p>
            </section>
          ) : null}

          {ask !== undefined && resolved.symbol !== null
            ? ask({
                symbol: resolved.symbol,
                symbolName: resolved.name,
                question: resolved.question,
                note: resolved.note,
              })
            : null}
        </div>
      </ScrollArea>
    </section>
  );
}

interface DeclarationBlockProps {
  /** The exact text a signature covers. Rendered verbatim. */
  declaration: string;
  signed: boolean;
  /** The shell's signing control, or `null` where there is none to offer. */
  sign: React.ReactNode;
}

/**
 * The declaration, the way to sign it, and what is already stored.
 *
 * The text is inside a `<pre>` so every space and newline the renderer produced
 * survives to the screen. This is the one block in the application whose
 * rendering is load-bearing rather than presentational — and the control sits
 * immediately under it, because the thing being approved is the thing directly
 * above the button.
 */
function DeclarationBlock({ declaration, signed, sign }: DeclarationBlockProps) {
  return (
    <section aria-label="Declaration" data-testid="declaration">
      <div className="mb-1.5 flex items-baseline justify-between gap-2">
        <h3 className="text-sg-secondary text-[hsl(var(--sg-secondary))]">Declaration</h3>
        {signed ? (
          <span
            className="text-[0.6875rem] text-[hsl(var(--sg-signed))]"
            data-testid="declaration-signed"
          >
            signature stored
          </span>
        ) : null}
      </div>

      <pre
        className="overflow-x-auto whitespace-pre rounded-[var(--radius)] bg-muted p-2 font-mono text-[0.75rem] leading-[1.125rem] text-[hsl(var(--sg-name))]"
        data-testid="declaration-text"
      >
        {declaration}
      </pre>

      {sign}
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
 * The facts the tree row and the declaration block cannot carry.
 *
 * Row anatomy already shows name, compact shape, kind, labels and summary, and
 * the declaration block above shows the signed text in full, so none of those
 * appear here. What is left is visibility, modifiers, bounds, default value,
 * and the type occurrences a row has no slot for.
 *
 * `visibilityStated` suppresses the visibility row when the absence line above
 * already gave it, which is where it earns a more prominent place.
 */
function symbolFacts(
  resolved: Resolved,
  navigation: { resolveType: TypeResolver; onNavigateToSymbol?: (key: string) => void },
  visibilityStated: boolean,
): React.ReactNode[] {
  const rows: React.ReactNode[] = [];
  const { shape } = resolved;
  // A member has no row of its own, so the shape slots a row would have shown
  // have to be shown here instead.
  const hasRow = resolved.owner === null;

  const visibility = visibilityLabel(resolved.visibility);
  if (visibility !== null && !visibilityStated) {
    rows.push(
      <FactRow key="visibility" label="visibility">
        <span className="font-mono">{visibility}</span>
      </FactRow>,
    );
  }

  if (shape.modifiers.length > 0) {
    rows.push(
      <FactRow key="modifiers" label="modifiers">
        <span className="font-mono">{shape.modifiers.join(" ")}</span>
      </FactRow>,
    );
  }

  const byRole = new Map<TypeRefRole, TypeReference[]>();
  for (const reference of resolved.typeReferences) {
    if (hasRow && ROLES_ALREADY_IN_ROW.includes(reference.role)) continue;
    if (ROLE_FIELDS[reference.role] === null && !hasRow) continue;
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
  if (shape.bounds.length > 0 && !byRole.has("bound")) {
    rows.push(
      <FactRow key="bounds" label="bounds">
        <span className="font-mono">{shape.bounds.join(" + ")}</span>
      </FactRow>,
    );
  }

  if (shape.default_value !== undefined && shape.default_value.length > 0) {
    rows.push(
      <FactRow key="default" label="default value">
        <span className="font-mono">{shape.default_value}</span>
      </FactRow>,
    );
  }

  return rows;
}
