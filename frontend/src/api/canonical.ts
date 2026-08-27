/**
 * Canonical JSON, the indented form the approval statement is signed in.
 *
 * This is one half of a two-implementation format. The other half is
 * `symbol_gate_core::canonical::to_canonical_indented_bytes`, and the two must
 * produce **byte-identical** output for the same document, because the browser
 * composes the statement and the local process re-derives it and compares. A
 * divergence of one space is a signature the server refuses.
 *
 * The rules, all of them:
 *
 * - Object members are sorted by UTF-16 code unit — which is exactly what
 *   `Array.prototype.sort` does to strings, and exactly what RFC 8785 requires.
 * - Numbers must be integers. Canonical JSON has no floating point, because two
 *   correct implementations can spell the same float differently.
 * - Strings are escaped as `JSON.stringify` escapes them: `"`, `\`, and the C0
 *   controls, with `\b \f \n \r \t` spelled short and the rest as lowercase
 *   `\u00xx`. Non-ASCII stays literal.
 * - Two spaces per nesting level, LF line breaks, `": "` between a member's name
 *   and its value, and `[]` / `{}` for anything empty.
 *
 * Indentation is a pure function of depth, so the output is as deterministic as
 * the minified form — and unlike the minified form, a person can read it. That
 * matters here and nowhere else: the statement is the document a reviewer sees
 * in their signer's prompt, and the whole point of putting the reviewed material
 * in it is that they can check it.
 */

/** Any value canonical JSON can carry. */
export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };

/** Spaces one nesting level adds. */
const INDENT_WIDTH = 2;

/**
 * Serialize one value as indented canonical JSON.
 *
 * @throws if the value contains a non-integer number, a non-finite number, or
 * anything JSON cannot represent. Those are programming errors: a statement
 * that cannot be canonicalized cannot be signed, and silently coercing one
 * would produce bytes the server would refuse anyway.
 */
export function canonicalJson(value: JsonValue): string {
  return write(value, 0);
}

function write(value: JsonValue, depth: number): string {
  if (value === null) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") return writeNumber(value);
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) return writeArray(value, depth);
  return writeObject(value, depth);
}

function writeNumber(value: number): string {
  if (!Number.isSafeInteger(value)) {
    throw new TypeError(
      `canonical JSON carries integers only, and ${String(value)} is not one; a float has more ` +
        "than one correct spelling, so two implementations could sign different bytes",
    );
  }
  return String(value);
}

function writeArray(items: JsonValue[], depth: number): string {
  // A line break around nothing is whitespace with no content to separate.
  if (items.length === 0) return "[]";
  const inner = " ".repeat(INDENT_WIDTH * (depth + 1));
  const body = items.map((item) => inner + write(item, depth + 1)).join(",\n");
  return `[\n${body}\n${" ".repeat(INDENT_WIDTH * depth)}]`;
}

function writeObject(value: { [key: string]: JsonValue }, depth: number): string {
  // Default string sort is by UTF-16 code unit, which is the ordering the
  // canonical form is defined in. Nothing here may substitute `localeCompare`.
  const keys = Object.keys(value).sort();
  if (keys.length === 0) return "{}";
  const inner = " ".repeat(INDENT_WIDTH * (depth + 1));
  const body = keys
    .map((key) => `${inner}${JSON.stringify(key)}: ${write(value[key] as JsonValue, depth + 1)}`)
    .join(",\n");
  return `{\n${body}\n${" ".repeat(INDENT_WIDTH * depth)}}`;
}
