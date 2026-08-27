/**
 * Page objects for the review application.
 *
 * Every locator here prefers a role and an accessible name over a class or a
 * `data-testid`, for two reasons. It keeps the specs stable while six workers
 * reshape `src/**`, and — more importantly — a locator that can only find a
 * control through its accessible name is itself an accessibility assertion. If
 * a spec here stops finding a button, a screen-reader user stopped finding it
 * too.
 *
 * The handful of `data-testid` hooks used below already exist in `src/**`; they
 * are listed in `e2e/README.md` so the owning worker knows a spec depends on
 * them.
 */

import { expect } from "@playwright/test";
import type { Locator, Page } from "@playwright/test";
import type { StubServer } from "./stub-server.ts";

/** Text the inspector and header render, kept in one place. */
export const UI = {
  /** The inspector's checkbox for putting one declaration in the set to sign. */
  signThis: "Sign this declaration",
  /** The footer control that actually produces signatures. */
  sign: "Sign selected",
  ask: "Ask",
  searchTrigger: "Search symbols",
} as const;

/** The whole application, as a spec drives it. */
export class AppPage {
  readonly tree: TreeView;
  readonly inspector: InspectorPanel;
  readonly search: SearchPalette;

  constructor(
    readonly page: Page,
    readonly stub: StubServer,
  ) {
    this.tree = new TreeView(page);
    this.inspector = new InspectorPanel(page);
    this.search = new SearchPalette(page);
  }

  /**
   * Open the app the way the CLI does: a plain URL, no fragment, no query.
   *
   * Waits for the tree, because every spec that calls this needs a session. A
   * spec expecting the blocking screen calls {@link openBlocked} instead.
   */
  async open(): Promise<void> {
    await this.page.goto(this.stub.appUrl);
    await this.tree.root.waitFor({ state: "visible" });
  }

  /** Open the app and wait for the single blocking screen. */
  async openBlocked(): Promise<Locator> {
    await this.page.goto(this.stub.appUrl);
    const alert = this.page.getByRole("alert");
    await alert.waitFor({ state: "visible" });
    return alert;
  }

  /** The repository identity in the header. */
  get repositoryName(): Locator {
    return this.page.getByRole("banner").getByRole("heading");
  }

  /** The one control that produces signatures. */
  get signButton(): Locator {
    return this.page.getByRole("button", { name: /^Sign selected/ });
  }

  /** Whether signing is currently actionable. */
  async signEnabled(): Promise<boolean> {
    return (await this.signButton.getAttribute("aria-disabled")) !== "true";
  }

  /**
   * Click the signing control even while the page marks it unavailable.
   *
   * The control is `aria-disabled` rather than `disabled`, deliberately, so a
   * keyboard user can reach the reason it is unavailable. That leaves it
   * clickable in the DOM, and "clicking it does nothing" is a claim worth
   * asserting — Playwright's actionability check would otherwise refuse to try.
   */
  async clickSignAnyway(): Promise<void> {
    await this.signButton.click({ force: true });
  }

  /**
   * Install a stand-in for the reviewer's NIP-07 extension.
   *
   * Playwright's browser has no extension, and there must be no way to reach a
   * key from the page, so the stand-in is injected before any script runs and
   * signs whatever it is handed. It records every event, which is the
   * assertion that matters: what the browser asks a key-holder to sign has to
   * be the declaration text the reviewer read.
   */
  async installSigner(options: { refuseAfter?: number } = {}): Promise<void> {
    await this.page.addInitScript((refuseAfter: number) => {
      const signed: unknown[] = [];
      (window as unknown as { __signed: unknown[] }).__signed = signed;
      (window as unknown as { nostr: unknown }).nostr = {
        signEvent: (event: { content: string }) => {
          if (signed.length >= refuseAfter) {
            return Promise.reject(new Error("user rejected"));
          }
          signed.push(event);
          return Promise.resolve({
            ...event,
            id: "a".repeat(64),
            pubkey: "b".repeat(64),
            sig: "c".repeat(128),
          });
        },
      };
    }, options.refuseAfter ?? Number.MAX_SAFE_INTEGER);
  }

  /** Every event the stand-in extension was asked to sign, in order. */
  async signedEvents(): Promise<{ content: string; tags: string[][] }[]> {
    return this.page.evaluate(
      () => (window as unknown as { __signed?: { content: string; tags: string[][] }[] }).__signed ?? [],
    );
  }

  /** The header's search trigger. */
  get searchTrigger(): Locator {
    return this.page.getByRole("button", { name: UI.searchTrigger });
  }

  /** A toast by its title text. */
  toast(text: string | RegExp): Locator {
    return this.page.getByRole("status").filter({ hasText: text });
  }

  /**
   * Everything the page currently has in web storage.
   *
   * Used to prove the reviewer's selection and every signature stay out of it.
   */
  async storageDump(): Promise<{ local: Record<string, string>; session: Record<string, string> }> {
    return this.page.evaluate(() => {
      const read = (store: Storage): Record<string, string> => {
        const out: Record<string, string> = {};
        for (let at = 0; at < store.length; at += 1) {
          const key = store.key(at);
          if (key !== null) out[key] = store.getItem(key) ?? "";
        }
        return out;
      };
      return { local: read(window.localStorage), session: read(window.sessionStorage) };
    });
  }

  /** Every piece of text the rendered document shows a human. */
  async visibleText(): Promise<string> {
    return this.page.evaluate(() => document.body.innerText);
  }

  /** The whole rendered DOM, attributes included. */
  async html(): Promise<string> {
    return this.page.evaluate(() => document.documentElement.outerHTML);
  }
}

/** The symbol tree. Virtualized: only a window of rows is in the DOM. */
export class TreeView {
  constructor(private readonly page: Page) {}

  /** The `tree` element. */
  get root(): Locator {
    return this.page.getByRole("tree");
  }

  /** Every `treeitem` currently rendered. */
  get rows(): Locator {
    return this.page.getByRole("treeitem");
  }

  /** One row by canonical symbol key. */
  row(key: string): Locator {
    return this.page.locator(`[role="treeitem"][data-key="${key}"]`);
  }

  /** The first row whose visible name matches. */
  rowNamed(name: string): Locator {
    return this.rows.filter({ hasText: name }).first();
  }

  /** The currently selected row. */
  get selected(): Locator {
    return this.page.locator('[role="treeitem"][aria-selected="true"]');
  }

  /** The canonical key of the selected row, or `null`. */
  async selectedKey(): Promise<string | null> {
    const count = await this.selected.count();
    if (count === 0) return null;
    return this.selected.first().getAttribute("data-key");
  }

  /** The canonical key of the row holding DOM focus, or `null`. */
  async focusedKey(): Promise<string | null> {
    return this.page.evaluate(() => {
      const active = document.activeElement;
      if (active === null) return null;
      const row = active.closest('[role="treeitem"]');
      return row?.getAttribute("data-key") ?? null;
    });
  }

  /** Click a row into selection, scrolling it into view first. */
  async select(key: string): Promise<void> {
    const row = this.row(key);
    await row.scrollIntoViewIfNeeded();
    await row.click();
    await expect(row).toHaveAttribute("aria-selected", "true");
  }

  /** Move DOM focus onto a row without changing anything else. */
  async focus(key: string): Promise<void> {
    await this.select(key);
    await this.row(key).focus();
  }

  /** A row's accessible name — where every row state is exposed as words. */
  async accessibleName(key: string): Promise<string> {
    return (await this.row(key).getAttribute("aria-label")) ?? "";
  }

  /**
   * Whether a row says a signature over its current declaration is stored.
   *
   * "Stored", never "approved": nothing in the browser consulted a trusted key,
   * and `symbol-gate verify` is what decides.
   */
  async isSigned(key: string): Promise<boolean> {
    return (await this.accessibleName(key)).includes("signature stored");
  }

  /** Whether a row is in the set the reviewer intends to sign. */
  async isSelected(key: string): Promise<boolean> {
    return (await this.accessibleName(key)).includes("selected for signing");
  }

  /** The row's checkbox, present only when there is something to sign. */
  selectBox(key: string): Locator {
    return this.row(key).getByRole("checkbox");
  }

  /** Put one declaration in the set to sign, from its own row. */
  async choose(key: string): Promise<void> {
    await this.row(key).scrollIntoViewIfNeeded();
    await this.selectBox(key).click();
    await expect(this.selectBox(key)).toHaveAttribute("aria-checked", "true");
  }

  /**
   * Every currently rendered row's state, keyed by symbol.
   *
   * Read from accessible names rather than from classes, so this asserts what
   * assistive technology is told and not merely what is painted — the same
   * reason row state may never be carried by colour alone.
   *
   * Only rendered rows: the tree is virtualized, so this is a comparison of
   * what the reviewer can see before and after one action. That is the claim
   * worth making here, and the exhaustive one is made over the wire in the
   * Rust contract suite.
   */
  async stateMarkers(): Promise<Record<string, string>> {
    return this.rows.evaluateAll((elements) => {
      const marked: Record<string, string> = {};
      for (const element of elements) {
        const key = element.getAttribute("data-key");
        if (key === null) continue;
        const name = element.getAttribute("aria-label") ?? "";
        marked[key] = name.includes("signature stored")
          ? "signed"
          : name.includes("selected for signing")
            ? "selected"
            : "untouched";
      }
      return marked;
    });
  }

  /**
   * The scroll offset of the element that actually scrolls the tree.
   *
   * Found by walking up from the `tree` element rather than by class name, so a
   * layout change in `SymbolTree` does not silently turn this into `0`.
   */
  async scrollTop(): Promise<number> {
    return this.root.evaluate((element) => {
      let node: HTMLElement | null = element as HTMLElement;
      while (node !== null && node.scrollHeight <= node.clientHeight + 1) {
        node = node.parentElement;
      }
      return node?.scrollTop ?? 0;
    });
  }

  /** Scroll the tree by a number of pixels and settle. */
  async scrollBy(delta: number): Promise<void> {
    await this.root.evaluate((element, amount) => {
      let node: HTMLElement | null = element as HTMLElement;
      while (node !== null && node.scrollHeight <= node.clientHeight + 1) {
        node = node.parentElement;
      }
      if (node !== null) node.scrollTop += amount;
    }, delta);
    await this.page.waitForTimeout(50);
  }

  /**
   * How many rows the flattened projection holds in total.
   *
   * The virtualizer sizes a spacer to the full set, so this counts every
   * currently-visible row, not just the rendered window. That is what makes a
   * "nothing was capped" assertion possible on a 40 000-node surface.
   */
  async totalRowCount(): Promise<number> {
    return this.root.evaluate((element) => {
      const spacer = element.parentElement;
      const first = element.querySelector('[role="treeitem"]');
      if (spacer === null || first === null) return 0;
      const rowHeight = (first as HTMLElement).getBoundingClientRect().height;
      if (rowHeight <= 0) return 0;
      return Math.round(spacer.getBoundingClientRect().height / rowHeight);
    });
  }

  /** The `data-key` of every row currently in the DOM, in order. */
  async renderedKeys(): Promise<string[]> {
    return this.page.evaluate(() =>
      Array.from(document.querySelectorAll('[role="treeitem"]')).map(
        (row) => row.getAttribute("data-key") ?? "",
      ),
    );
  }

  /** Collapse a row from the keyboard, the way a reviewer would. */
  async collapse(key: string): Promise<void> {
    await this.focus(key);
    await this.page.keyboard.press("ArrowLeft");
    await expect(this.row(key)).toHaveAttribute("aria-expanded", "false");
  }

  /** Expand a row from the keyboard. */
  async expand(key: string): Promise<void> {
    await this.focus(key);
    await this.page.keyboard.press("ArrowRight");
    await expect(this.row(key)).toHaveAttribute("aria-expanded", "true");
  }

  /**
   * Open every branch, the way `*` on a focused root does.
   *
   * The tree loads fully collapsed, and a collapsed branch's rows are genuinely
   * absent from the DOM — not merely scrolled away — so a spec about what a
   * deep row shows has to open the tree first. This uses the product's own
   * recursive expand rather than reaching into its state.
   */
  async expandAll(): Promise<void> {
    const roots = this.page.locator('[role="treeitem"][aria-level="1"]');
    for (let at = 0; at < (await roots.count()); at += 1) {
      const root = roots.nth(at);
      if ((await root.getAttribute("aria-expanded")) === null) continue;
      await root.focus();
      await this.page.keyboard.press("*");
    }
    await this.page.waitForTimeout(50);
  }

  /** A type-reference link inside a row, by the type's name. */
  typeLink(key: string, typeName: string): Locator {
    return this.row(key).getByRole("button", { name: `Go to type ${typeName}` });
  }

  /** Set the scroll offset of the element that scrolls the tree. */
  async scrollTo(offset: number): Promise<void> {
    await this.root.evaluate((element, top) => {
      let node: HTMLElement | null = element as HTMLElement;
      while (node !== null && node.scrollHeight <= node.clientHeight + 1) {
        node = node.parentElement;
      }
      if (node !== null) node.scrollTop = top;
    }, offset);
    await this.page.waitForTimeout(30);
  }

  /** The scroll geometry of the tree's scrolling ancestor. */
  async scrollMetrics(): Promise<{ top: number; height: number; client: number }> {
    return this.root.evaluate((element) => {
      let node: HTMLElement | null = element as HTMLElement;
      while (node !== null && node.scrollHeight <= node.clientHeight + 1) {
        node = node.parentElement;
      }
      return {
        top: node?.scrollTop ?? 0,
        height: node?.scrollHeight ?? 0,
        client: node?.clientHeight ?? 0,
      };
    });
  }

  /**
   * Scroll until a row enters the virtualizer's rendered window.
   *
   * A virtualized row that is scrolled away is genuinely absent from the DOM,
   * so `scrollIntoViewIfNeeded` cannot find it. This sweeps from the top in
   * viewport-sized steps, which is what a reviewer does and what keeps the
   * assertion honest: a row this never finds really is unreachable by
   * scrolling.
   */
  async scrollUntilRendered(key: string): Promise<void> {
    if ((await this.row(key).count()) > 0) {
      await this.row(key).scrollIntoViewIfNeeded();
      return;
    }

    const metrics = await this.scrollMetrics();
    const step = Math.max(metrics.client - 80, 120);

    for (let offset = 0; offset <= metrics.height; offset += step) {
      await this.scrollTo(offset);
      if ((await this.row(key).count()) > 0) {
        await this.row(key).scrollIntoViewIfNeeded();
        return;
      }
    }

    throw new Error(`no tree row for ${key} was reachable by scrolling`);
  }
}

/** The selected-symbol panel. */
export class InspectorPanel {
  constructor(private readonly page: Page) {}

  /** The panel itself. */
  get root(): Locator {
    return this.page.getByTestId("inspector");
  }

  /** The selected symbol's short name. */
  get name(): Locator {
    return this.page.getByTestId("symbol-name");
  }

  /** The complete one-line summary. */
  get summary(): Locator {
    return this.page.getByTestId("symbol-summary");
  }

  /**
   * The exact text a signature would cover.
   *
   * Read with `textContent`, never with a whitespace-collapsing helper: a
   * signature covers bytes, and one changed space is a different declaration.
   */
  get declaration(): Locator {
    return this.page.getByTestId("declaration-text");
  }

  /** The declaration text, verbatim. */
  async declarationText(): Promise<string> {
    return (await this.declaration.textContent()) ?? "";
  }

  /** The checkbox that puts this declaration in the set to sign. */
  get signThis(): Locator {
    return this.page.getByTestId("declaration-select");
  }

  /** The "signature stored" line, present only when an event covers this text. */
  get signedNote(): Locator {
    return this.page.getByTestId("declaration-signed");
  }

  /** The reviewer's question box. */
  get questionBox(): Locator {
    return this.root.getByRole("textbox", { name: /^Ask about/ });
  }

  /** The control that records the question. */
  get askButton(): Locator {
    return this.root.getByRole("button", { name: UI.ask, exact: true });
  }

  /** The reviewer's already-recorded question. */
  get openQuestion(): Locator {
    return this.page.getByTestId("open-question");
  }

  /** The agent's answer, once it has been written into the repository. */
  get note(): Locator {
    return this.page.getByTestId("symbol-note");
  }

  /** The read-only line shown for a symbol with nothing to sign. */
  get readOnly(): Locator {
    return this.page.getByTestId("inspector-read-only");
  }

  /** The type-navigation back control. */
  get back(): Locator {
    return this.page.getByTestId("inspector-back");
  }

  /** A navigable type reference in the inspector. */
  typeLink(typeName: string): Locator {
    return this.page.getByRole("button", { name: `Go to ${typeName}` });
  }
}

/** The `/` command palette. */
export class SearchPalette {
  constructor(private readonly page: Page) {}

  /** The palette dialog. */
  get root(): Locator {
    return this.page.getByRole("dialog", { name: UI.searchTrigger });
  }

  /** The query input. */
  get input(): Locator {
    return this.page.getByPlaceholder("Search symbols, paths, kinds, summaries, labels, shapes");
  }

  /** Every result row. */
  get results(): Locator {
    return this.page.getByRole("option");
  }

  /** Open the palette from the keyboard, the way the design specifies. */
  async open(): Promise<void> {
    await this.page.keyboard.press("/");
    await this.input.waitFor({ state: "visible" });
  }

  /** Type a query and wait for the result list to settle. */
  async query(text: string): Promise<void> {
    await this.input.fill(text);
    await this.page.waitForTimeout(50);
  }

  /** Choose the first result. */
  async chooseFirst(): Promise<void> {
    await this.results.first().click();
    await this.input.waitFor({ state: "hidden" });
  }
}
