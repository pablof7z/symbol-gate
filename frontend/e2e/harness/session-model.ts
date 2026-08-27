/**
 * The mutable review session the stub server operates.
 *
 * This is the part of the harness that has to be *right*, because it is what
 * makes an end-to-end assertion mean something. Three rules from
 * `docs/REVIEW-API.md` are enforced here and nowhere else:
 *
 * - **Approval is derived per symbol, never recorded.** `signed` is computed
 *   fresh from the stored events every time the session is serialized, by
 *   comparing each row's current declaration against the event contents. There
 *   is no field a stub bug could set directly.
 * - **The store validates nothing.** Every event handed to {@link store} is
 *   written. One whose content matches no declaration is simply inert, which is
 *   the property that makes "the server decides nothing" testable.
 * - **A changed declaration loses its own approval and only its own.** Because
 *   `signed` is a comparison and not a flag, editing one row's declaration can
 *   only ever affect that row.
 */

import type { SessionView, SignedEvent, TreeNode } from "./wire.ts";

/** The tag naming the symbol an approval event is about. */
const SYMBOL_TAG = "symbol";

/**
 * One review session, plus the events stored against the repository.
 *
 * There is no revision counter and nothing to be stale against: a session is
 * whatever the last scan produced, and an event is evidence about a string.
 */
export class SessionModel {
  #session: SessionView;
  /** Every event the reviewer has stored, in arrival order. */
  #events: SignedEvent[] = [];

  constructor(session: SessionView) {
    this.#session = session;
  }

  /** The session as `GET /session` serves it, with `signed` derived. */
  get view(): SessionView {
    return { ...this.#session, nodes: this.#session.nodes.map((node) => this.decorate(node)) };
  }

  /** The rows, with `signed` derived. */
  get nodes(): readonly TreeNode[] {
    return this.view.nodes;
  }

  /** Every event stored so far, in arrival order. */
  get events(): readonly SignedEvent[] {
    return this.#events;
  }

  /** One row by canonical key, with `signed` derived. */
  node(key: string): TreeNode | undefined {
    const found = this.#session.nodes.find((node) => node.key === key);
    return found === undefined ? undefined : this.decorate(found);
  }

  /** One row by its readable symbol path. */
  bySymbol(symbol: string): TreeNode | undefined {
    const found = this.#session.nodes.find((node) => node.symbol === symbol);
    return found === undefined ? undefined : this.decorate(found);
  }

  /** Every row a human approves on its own. */
  get reviewable(): readonly TreeNode[] {
    return this.nodes.filter((node) => node.reviewable);
  }

  /** Reviewable rows no stored event covers. */
  get unsigned(): readonly TreeNode[] {
    return this.nodes.filter((node) => node.reviewable && !node.signed);
  }

  /**
   * Write events into the repository, exactly as handed over.
   *
   * Nothing is validated and nothing is refused. An event whose content matches
   * no declaration is stored and stays inert — which is what the server storing
   * rather than deciding actually means.
   */
  store(events: readonly SignedEvent[]): number {
    this.#events.push(...events);
    return events.length;
  }

  /** Record the reviewer's question against one symbol. */
  ask(symbol: string, question: string): boolean {
    const at = this.#session.nodes.findIndex((node) => node.symbol === symbol);
    if (at < 0) return false;
    const nodes = [...this.#session.nodes];
    nodes[at] = { ...nodes[at]!, question };
    this.#session = { ...this.#session, nodes };
    return true;
  }

  /** Write the agent's answer, the way an external process would. */
  answer(symbol: string, note: string): boolean {
    const at = this.#session.nodes.findIndex((node) => node.symbol === symbol);
    if (at < 0) return false;
    const nodes = [...this.#session.nodes];
    nodes[at] = { ...nodes[at]!, note };
    this.#session = { ...this.#session, nodes };
    return true;
  }

  /**
   * Replace the whole projection, as a rescan does.
   *
   * The stored events survive, untouched. That is the whole point: a
   * declaration that did not change keeps its approval across the rescan, and
   * one that did loses it without anything having been recorded or deleted.
   */
  replace(session: SessionView): void {
    this.#session = session;
  }

  /** Rewrite one row's declaration, as an edit to the source would. */
  redeclare(key: string, declaration: string): boolean {
    const at = this.#session.nodes.findIndex((node) => node.key === key);
    if (at < 0) return false;
    const nodes = [...this.#session.nodes];
    nodes[at] = { ...nodes[at]!, declaration };
    this.#session = { ...this.#session, nodes };
    return true;
  }

  /**
   * Whether a stored event covers this exact declaration.
   *
   * Byte equality on the content, and the `symbol` tag has to match too — an
   * event is a claim about one symbol's text, and the same text under another
   * symbol's tag approves nothing here.
   */
  private isSigned(node: TreeNode): boolean {
    if (!node.reviewable || node.declaration === null || node.symbol === null) return false;
    return this.#events.some(
      (event) =>
        event.content === node.declaration &&
        event.tags.some((tag) => tag[0] === SYMBOL_TAG && tag[1] === node.symbol),
    );
  }

  private decorate(node: TreeNode): TreeNode {
    return { ...node, signed: this.isSigned(node) };
  }
}

/**
 * A session in which every reviewable declaration is already covered.
 *
 * Built by signing rather than by setting a flag, so it exercises the same
 * derivation the real one does. Returns the events a reviewer would have had to
 * produce; hand them to {@link SessionModel.store}.
 */
export function eventsCovering(session: SessionView): SignedEvent[] {
  return session.nodes
    .filter((node) => node.reviewable && node.symbol !== null && node.declaration !== null)
    .map((node, at) => ({
      kind: 29999,
      created_at: 1_735_689_600 + at,
      tags: [[SYMBOL_TAG, node.symbol!]],
      content: node.declaration!,
      id: String(at).padStart(64, "0"),
      pubkey: "b".repeat(64),
      sig: "c".repeat(128),
    }));
}
