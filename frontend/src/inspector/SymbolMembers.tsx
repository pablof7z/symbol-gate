/**
 * A declaration's parts, shown on the declaration itself.
 *
 * A parameter is not a thing you approve — it is part of the signature of the
 * callable that declares it, and a reviewer reads it there. The same is true of
 * an enum's variants and a struct's fields. None of them is a row of its own,
 * and none is signed on its own: they sit inside the owner's declaration text,
 * so approving the owner covers them and nothing is ever signed twice.
 *
 * The set is the server's. `MemberView` is exactly what `hosts_member` in
 * `crates/symbol-gate-core/src/declaration.rs` folded into this declaration, so
 * this component filters nothing and adds nothing — a member the renderer put
 * in the signed text and a member shown here are the same list by construction.
 */

import type { MemberView, SymbolKind } from "./deps";
import { FactValue } from "./Facts";
import type { TypeResolver } from "./factFormat";

/**
 * The heading for a homogeneous member list, by member kind.
 *
 * A `Map` rather than an object literal: `SymbolKind` contains `constructor`,
 * and a `Record` keyed by it inherits `Object.prototype.constructor`'s type.
 */
const KIND_HEADING: ReadonlyMap<SymbolKind, string> = new Map<SymbolKind, string>([
  ["parameter", "Parameters"],
  ["type_parameter", "Type parameters"],
  ["lifetime_parameter", "Lifetimes"],
  ["enum_variant", "Variants"],
  ["field", "Fields"],
]);

/**
 * The heading for a member list.
 *
 * "Parts" is the honest answer for a mix — a Rust function with both parameters
 * and type parameters is one declaration with two sorts of part, and inventing
 * two sections would imply two things to approve.
 */
export function membersHeading(members: readonly MemberView[]): string {
  const kinds = new Set(members.map((member) => member.kind));
  if (kinds.size === 1) {
    const [only] = [...kinds];
    if (only !== undefined) return KIND_HEADING.get(only) ?? "Parts";
  }
  return "Parts";
}

export interface SymbolMembersProps {
  /** The declaration's own members, in the server's order. */
  members: readonly MemberView[];
  resolveType?: TypeResolver;
  onNavigateToSymbol?: (symbolKey: string) => void;
}

/** The type text a member declares, by the shape slot its kind uses. */
function memberType(member: MemberView): string | null {
  if (member.kind === "enum_variant") return member.shape.payload ?? null;
  return member.shape.declared_type ?? null;
}

export function SymbolMembers({
  members,
  resolveType,
  onNavigateToSymbol,
}: SymbolMembersProps) {
  if (members.length === 0) return null;

  const label = membersHeading(members);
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
          // The prose the source author wrote about this part. It exists only
          // here; there is no row to carry it.
          const description = member.summary;
          return (
            <div key={member.key} data-testid="symbol-member" data-member-key={member.key}>
              <dt className="flex flex-wrap items-baseline gap-x-1.5">
                <span className="text-sg-name text-[hsl(var(--sg-name))]">{member.name}</span>
                {type !== null ? (
                  <span className="text-sg-type text-[hsl(var(--sg-type))]">
                    {member.kind === "enum_variant" ? null : <span aria-hidden="true">: </span>}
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
