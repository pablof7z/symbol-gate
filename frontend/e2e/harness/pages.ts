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
  approve: "Approve",
  undoApproval: "Undo approval",
  /** Opens the collapsed composer. Distinct from the submit inside it. */
  openComposer: "Request changes\u2026",
  requestChanges: "Send",
  updateFeedback: "Update feedback",
  clearFeedback: "Clear feedback",
  presetTrigger: "Feedback presets",
  savePreset: "Save current text as a preset",
  labelsTrigger: "Labels",
  searchTrigger: "Search symbols",
  reviewTab: "Review",
  notesTab: "Notes",
  sign: "Sign",
  signBaseline: "Sign baseline",
  saveNote: "Save now",
  loadFromDisk: "Load the version on disk",
  keepMyText: "Keep my text",
} as const;

/** The whole application, as a spec drives it. */
export class AppPage {
  readonly tree: TreeView;
  readonly inspector: InspectorPanel;
  readonly notes: NotesPanel;
  readonly search: SearchPalette;

  constructor(
    readonly page: Page,
    readonly stub: StubServer,
  ) {
    this.tree = new TreeView(page);
    this.inspector = new InspectorPanel(page);
    this.notes = new NotesPanel(page);
    this.search = new SearchPalette(page);
  }

  /**
   * Open the app the way the CLI does: the token rides in the URL fragment.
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

  /** The single `Sign` / `Sign baseline` control. */
  get signButton(): Locator {
    return this.page.getByRole("button", { name: /^Sign( baseline)?$|^Signing…$/ });
  }

  /** Whether `Sign` is currently actionable. */
  async signEnabled(): Promise<boolean> {
    return (await this.signButton.getAttribute("aria-disabled")) !== "true";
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
   * Used to prove no decision, feedback, signing state, or token is persisted.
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

  /** A row's accessible name — where change type and decision are exposed. */
  async accessibleName(key: string): Promise<string> {
    return (await this.row(key).getAttribute("aria-label")) ?? "";
  }

  /** Whether a row announces itself as approved. */
  async isApproved(key: string): Promise<boolean> {
    return (await this.accessibleName(key)).includes("approved");
  }

  /** Whether a row announces unresolved feedback. */
  async hasFeedback(key: string): Promise<boolean> {
    return (await this.accessibleName(key)).includes("feedback requested");
  }

  /**
   * Every currently rendered row's decision state, keyed by symbol.
   *
   * Read from accessible names rather than from classes, so this asserts what
   * assistive technology is told and not merely what is painted — the same
   * reason decision state may never be carried by colour alone.
   *
   * Only rendered rows: the tree is virtualized, so this is a comparison of
   * what the reviewer can see before and after one decision. That is the claim
   * worth making here, and the exhaustive one is made over the wire in the
   * Rust contract suite.
   */
  async decisionMarkers(): Promise<Record<string, string>> {
    return this.rows.evaluateAll((elements) => {
      const marked: Record<string, string> = {};
      for (const element of elements) {
        const key = element.getAttribute("data-key");
        if (key === null) continue;
        const name = element.getAttribute("aria-label") ?? "";
        marked[key] = name.includes("approved")
          ? "approved"
          : name.includes("feedback requested")
            ? "feedback"
            : "pending";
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

  /** The primary approval control. */
  get approve(): Locator {
    return this.root.getByRole("button", { name: UI.approve, exact: true });
  }

  /** The undo control, present only after an approval this sitting. */
  get undo(): Locator {
    return this.root.getByRole("button", { name: UI.undoApproval });
  }

  /** Opens the collapsed feedback composer. */
  get openComposer(): Locator {
    return this.root.getByRole("button", { name: UI.openComposer });
  }

  /**
   * The composer's textarea, opening the composer first when it is collapsed.
   *
   * Approving is the common case by a wide margin, so the composer is a button
   * until it is asked for. Every flow below is about what happens once a
   * reviewer has asked, so opening it is setup rather than the behaviour under
   * test.
   */
  async feedbackBoxOpened(): Promise<Locator> {
    const box = this.root.getByRole("textbox", { name: /feedback/i });
    if ((await box.count()) === 0) {
      await this.openComposer.click();
    }
    return box;
  }

  /** The composer's textarea, assuming it is already open. */
  get feedbackBox(): Locator {
    return this.root.getByRole("textbox", { name: /feedback/i });
  }

  /** The feedback submit control, whichever of its two labels applies. */
  get submitFeedback(): Locator {
    return this.root.getByRole("button", {
      name: new RegExp(`^(${UI.requestChanges}|${UI.updateFeedback})$`),
    });
  }

  /** The feedback clear control. */
  get clearFeedback(): Locator {
    return this.root.getByRole("button", { name: UI.clearFeedback });
  }

  /** The `+` preset popover trigger. */
  get presetTrigger(): Locator {
    return this.root.getByRole("button", { name: UI.presetTrigger });
  }

  /** The label editor trigger. */
  get labelsTrigger(): Locator {
    return this.root.getByRole("button", { name: /^Edit labels/ });
  }

  /** One canonical before/after fact, by its canonical field name. */
  change(field: string): Locator {
    return this.page.locator(`[data-testid="canonical-change"][data-field="${field}"]`);
  }

  /** Every canonical change currently shown. */
  get changes(): Locator {
    return this.page.getByTestId("canonical-change");
  }

  /** Switch to the Review or Notes tab. */
  async openTab(name: "Review" | "Notes"): Promise<void> {
    await this.page.getByRole("tab", { name, exact: true }).click();
    await expect(this.page.getByRole("tab", { name, exact: true })).toHaveAttribute(
      "aria-selected",
      "true",
    );
  }

  /** The read-only banner shown for a symbol outside the review session. */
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

/** The Notes tab. */
export class NotesPanel {
  constructor(private readonly page: Page) {}

  /** The Markdown editor. */
  get editor(): Locator {
    return this.page.getByRole("textbox", { name: /^Markdown note/ });
  }

  /** The explicit save control, shown only while there is unsaved text. */
  get saveNow(): Locator {
    return this.page.getByRole("button", { name: UI.saveNote });
  }

  /** The external-edit conflict banner. */
  get conflict(): Locator {
    return this.page.getByRole("alert").filter({ hasText: "changed outside the browser" });
  }

  /** Take the version an external process wrote. */
  get loadFromDisk(): Locator {
    return this.page.getByRole("button", { name: UI.loadFromDisk });
  }

  /** Keep the reviewer's own text for a manual merge. */
  get keepMyText(): Locator {
    return this.page.getByRole("button", { name: UI.keepMyText });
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
