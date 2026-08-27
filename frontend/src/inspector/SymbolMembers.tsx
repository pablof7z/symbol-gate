/**
 * A symbol's parts, shown on the symbol itself.
 *
 * A parameter is not a thing you approve — it is part of the signature of the
 * callable that declares it, and a reviewer reads it there. The same is true of
 * an enum's variants. Neither belongs on the tree as a row of its own, so this
 * panel is the only place their names, types and prose appear.
 *
 * The members come from the projected tree, where they are still nodes; the
 * panel is given them by key rather than reaching for them, because the
 * Inspector describes one subject and never queries the session.
 *
 * A symbol reached through a type reference rather than the tree has no member
 * list to draw on — `GET /symbol` describes one symbol, not its children — so
 * nothing renders for it. That is the honest result: an empty section here
 * would read as "this function takes no arguments".
 */

import type { SymbolKind, TreeNode } from "./deps";
import { FactValue } from "./CanonicalFacts";
import type { TypeResolver } from "./factFormat";

/** Kinds whose parameters are part of their own declaration. */
const CALLABLE_KINDS: ReadonlySet<SymbolKind> = new Set<SymbolKind>([
  "function",
  "method",
  "constructor",
  "macro",
]);

/** Kinds whose variants are part of their own declaration. */
const VARIANT_OWNER_KINDS: ReadonlySet<SymbolKind> = new Set<SymbolKind>(["enum", "union"]);

/**
 * The member kind a subject owns, or null when it owns none.
 *
 * Deliberately not "every child": a struct's fields and a module's contents are
 * declarations in their own right, each with its own reviewable identity. Only
 * parameters and variants are parts of the declaration that contains them.
 */
export function memberKindFor(kind: SymbolKind): SymbolKind | null {
  if (CALLABLE_KINDS.has(kind)) return "parameter";
  if (VARIANT_OWNER_KINDS.has(kind)) return "enum_variant";
  return null;
}

/** The subject's own members, in the server's order, or an empty list. */
export function selectMembers(
  subjectKind: SymbolKind,
  candidates: readonly TreeNode[],
): readonly TreeNode[] {
  const wanted = memberKindFor(subjectKind);
  if (wanted === null) return [];
  return candidates.filter((child) => child.kind === wanted);
}

export interface SymbolMembersProps {
  subjectKind: SymbolKind;
  /**
   * The subject's direct children as the tree holds them, unfiltered.
   *
   * Named `candidates` rather than `children` so it cannot be confused with
   * React's own prop of that name.
   */
  candidates: readonly TreeNode[];
  resolveType?: TypeResolver;
  onNavigateToSymbol?: (symbolKey: string) => void;
}

/** The type text a member declares, by the shape slot its kind uses. */
function memberType(member: TreeNode): string | null {
  if (member.kind === "enum_variant") return member.shape.payload ?? null;
  return member.shape.declared_type ?? null;
}

export function SymbolMembers({
  subjectKind,
  candidates,
  resolveType,
  onNavigateToSymbol,
}: SymbolMembersProps) {
  const members = selectMembers(subjectKind, candidates);
  if (members.length === 0) return null;

  const parameters = memberKindFor(subjectKind) === "parameter";
  const label = parameters ? "Parameters" : "Variants";
  const navigation = {
    ...(resolveType !== undefined ? { resolveType } : {}),
    ...(onNavigateToSymbol !== undefined ? { onNavigateToSymbol } : {}),
  };

  return (
    <section aria-label={label} data-testid="symbol-members" data-member-count={members.length}>
      <h3 className="mb-1.5 text-sg-secondary text-[hsl(var(--sg-secondary))]">{label}</h3>
      <dl className="space-y-2">
        {members.map((member) => {
          const type = memberType(member);
          // The prose the source author wrote about this parameter. It exists
          // only here now; there is no row to carry it.
          const description = member.summary;
          return (
            <div key={member.key} data-testid="symbol-member" data-member-key={member.key}>
              <dt className="flex flex-wrap items-baseline gap-x-1.5">
                <span
                  className={
                    member.presence === "removed"
                      ? "text-sg-name text-[hsl(var(--sg-name))] line-through decoration-1"
                      : "text-sg-name text-[hsl(var(--sg-name))]"
                  }
                >
                  {member.name}
                </span>
                {type !== null ? (
                  <span className="text-sg-type text-[hsl(var(--sg-type))]">
                    {parameters ? <span aria-hidden="true">: </span> : null}
                    <FactValue value={type} {...navigation} />
                  </span>
                ) : null}
                {member.shape.default_value !== undefined &&
                member.shape.default_value.length > 0 ? (
                  <span className="text-sg-secondary text-[hsl(var(--sg-secondary))]">
                    {`= ${member.shape.default_value}`}
                  </span>
                ) : null}
              </dt>
              <dd className="text-sg-summary text-muted-foreground">
                {description !== null && description.length > 0 ? (
                  description
                ) : (
                  <span
                    className="italic text-[hsl(var(--sg-muted))]"
                    data-testid="member-undocumented"
                  >
                    undocumented
                  </span>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
    </section>
  );
}
