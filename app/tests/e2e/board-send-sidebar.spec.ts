import { writeFile } from "node:fs/promises";
import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { workWrite, workWrites } from "./work-writes";

/**
 * WRITING ON A CARD IN THE BOARD SIDEBAR OF A SHORT DESKTOP WINDOW, the app's
 * first window, 800 by 600, against the live devserver:
 *
 * - the card's header folds while the person writes, so the "To" row and the
 *   box both show in the pinned area, and opens again when they go back to
 *   the thread;
 * - moving the board to the main area (Expand) keeps who the comment goes
 *   to, as it keeps the text;
 * - each delivery line takes one or two readable lines in the narrow pane,
 *   never a word a line.
 *
 * One window size, so it runs in the desktop project only.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const ORCH = "e2e-orchestrator";
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "one window size, set by the test: the desktop project runs it",
);

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/** A board card made by the orchestrator, then commented on by two agents. */
function mint(info: TestInfo) {
  const s = stamp(info);
  const key = `e2e-side-${s}`;
  const builder = `e2e-builder-${s}`;
  const reviewer = `e2e-reviewer-${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Sidebar send ${s}`,
    body: "Minted by board-send-sidebar.spec.ts.",
  }) as { node_id: string };
  // The builder's comment is folded at open, so its words are not drawn: a
  // test finds it by its node id.
  const [builtId] = (
    [
      [builder, "Built it."],
      [reviewer, "Reviewed it."],
    ] as const
  ).map(
    ([agentId, body]) =>
      (
        workWrites(
          [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
          { cardKey: key, agentId },
        )[0] as { node_id: string }
      ).node_id,
  );
  return { id: card.node_id, builder, reviewer, builtId };
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const file = info.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await info.attach(name, { path: file, contentType: "image/png" });
}

/** The app in a short window, its board in the Hylla sidebar, a card open there. */
async function cardInSidebar(page: Page, id: string): Promise<Locator> {
  await page.setViewportSize({ width: 800, height: 600 });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const side = page.locator('aside [data-feature-surface="kanban"]');
  const opener = await boardTile(side, id, { firstRead: 60_000 });
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = side.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  return detail;
}

/**
 * Folds the Workspace sidebar with the header's button, as a person does. The
 * workspace keeps its least share of the row, so with the Workspace sidebar
 * open the Hylla pane cannot reach 440 px in an 800 px window.
 */
async function foldWorkspace(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Toggle sidebar" }).click();
  await expect(
    page.locator('aside[data-sidebar-group="Workspace"]'),
  ).toHaveAttribute("data-folded", "true");
  await transitionsDone(page);
}

/** Whom the comment box addresses, as its row carries them. */
async function recipients(form: Locator): Promise<string[]> {
  const row = form
    .locator(
      '[data-composer-to], [data-testid="composer-to-line"][data-recipients]',
    )
    .filter({ visible: true });
  await expect(row).toHaveCount(1);
  return JSON.parse(
    (await row.getAttribute("data-recipients")) ?? "null",
  ) as string[];
}

/**
 * What of the pinned box is out of sight: the "To" row's parts, the text box
 * and Send, each inside the pinned area and the window and drawn on top.
 */
async function outOfSight(form: Locator): Promise<string[]> {
  return form.evaluate((f) => {
    const dock = f.closest("[data-card-dock]");
    if (dock === null) return ["no pinned area"];
    const area = dock.getBoundingClientRect();
    const row = f.querySelector("[data-composer-to]");
    const parts: [string, Element | null][] = [
      ["To", row?.querySelector("span") ?? null],
      ...[...(row?.querySelectorAll("button") ?? [])].map(
        (b) => [b.getAttribute("aria-label") ?? "", b] as [string, Element],
      ),
      ["the box", f.querySelector("textarea")],
      ["Send", f.querySelector('button[type="submit"]')],
    ];
    return parts.flatMap(([name, el]) => {
      if (el === null) return [`${name}: missing`];
      const r = el.getBoundingClientRect();
      // Sideways, inside the form, which keeps the pinned area's own margin.
      const across = f.getBoundingClientRect();
      const inside =
        r.height > 0 &&
        r.left >= across.left - 1 &&
        r.right <= across.right + 1 &&
        r.top >= Math.max(area.top, 0) - 1 &&
        r.bottom <= Math.min(area.bottom, window.innerHeight) + 1;
      const hit = document.elementFromPoint(
        r.left + r.width / 2,
        r.top + Math.min(r.height / 2, 10),
      );
      const onTop = hit !== null && el.contains(hit);
      return inside && onTop
        ? []
        : [
            `${name} at ${Math.round(r.top)}-${Math.round(r.bottom)} in ${Math.round(area.top)}-${Math.round(area.bottom)}${onTop ? "" : ", covered"}`,
          ];
    });
  });
}

async function sidebarGeometry(form: Locator) {
  return form.evaluate(
    (f) => {
      const describe = (el: Element | null) => {
        if (el === null) return null;
        const r = el.getBoundingClientRect();
        const s = getComputedStyle(el);
        return {
          tag: el.tagName,
          classes: el.getAttribute("class"),
          role: el.getAttribute("role"),
          slot: el.getAttribute("data-slot"),
          testId: el.getAttribute("data-testid"),
          rect: {
            top: r.top,
            bottom: r.bottom,
            left: r.left,
            right: r.right,
            width: r.width,
            height: r.height,
          },
          scrollTop: el.scrollTop,
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
          position: s.position,
          top: s.top,
          zIndex: s.zIndex,
          height: s.height,
          maxHeight: s.maxHeight,
          overflowX: s.overflowX,
          overflowY: s.overflowY,
          rowGap: s.rowGap,
          paddingTop: s.paddingTop,
          paddingBottom: s.paddingBottom,
          lineHeight: s.lineHeight,
        };
      };
      const row = f.querySelector("[data-composer-to]");
      const buttons = [...(row?.querySelectorAll("button") ?? [])];
      const parts: [string, Element | null][] = [
        ["To", row?.querySelector("span") ?? null],
        ...buttons
          .slice(0, 16)
          .map(
            (b) => [b.getAttribute("aria-label") ?? "", b] as [string, Element],
          ),
        ["the box", f.querySelector("textarea")],
        ["Send", f.querySelector('button[type="submit"]')],
      ];
      const selectors = [
        "[data-composer-top]",
        "[data-composer-head]",
        "[data-composer-to]",
        "[data-composer-body]",
        "[data-composer-box]",
        "textarea",
        "[data-composer-send-row]",
        'button[type="submit"]',
      ];
      const held = [...f.querySelectorAll("[data-composer-held]")];
      return {
        viewport: { width: window.innerWidth, height: window.innerHeight },
        dock: describe(f.closest("[data-card-dock]")),
        composer: describe(f),
        composerLine: f.hasAttribute("data-composer-line"),
        composerWriting: f.hasAttribute("data-composer-writing"),
        composerSqueezed: f.hasAttribute("data-composer-squeezed"),
        nodes: selectors.map((selector) => ({
          selector,
          ...describe(f.querySelector(selector)),
        })),
        held: held.slice(0, 8).map(describe),
        omittedHeld: Math.max(0, held.length - 8),
        omittedRecipientButtons: Math.max(0, buttons.length - 16),
        hits: parts.map(([name, el]) => {
          if (el === null) return { name, missing: true };
          const r = el.getBoundingClientRect();
          const x = r.left + r.width / 2;
          const y = r.top + Math.min(r.height / 2, 10);
          const hit = document.elementFromPoint(x, y);
          return {
            name,
            x,
            y,
            onTop: hit !== null && el.contains(hit),
            target: describe(el),
            covering: describe(hit),
          };
        }),
      };
    },
    undefined,
    { timeout: 2_000 },
  );
}

test.describe("the board in a short window's sidebar (live devserver)", () => {
  test("the To row, the box, Send and some of the thread all show while the person writes, down to the sidebar's narrowest", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id, builtId } = mint(info);
    const detail = await cardInSidebar(page, id);
    // Opened with nothing open on it (DL-605 item 3): one bar.
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    await shot(page, info, "side-1-card-open");

    await detail
      .locator("[data-entry-id]")
      .filter({ hasText: "Reviewed it." })
      .getByRole("button", { name: /^Respond all/ })
      .click();
    const form = detail.getByTestId("kanban-comment-form");
    await expect(form.getByRole("textbox")).toBeFocused();
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    // Something typed, so Send is live: a disabled button takes no pointer and
    // so cannot be hit-tested as drawn on top. Long enough to wrap and grow
    // the box (card 652ef8a9 item 4).
    await form
      .getByRole("textbox")
      .fill(
        `${"Looks right to me. ".repeat(12)}\nA second line.\nA third line.`,
      );
    /** How much of the thread shows above the pinned box, px. */
    const threadShown = () =>
      detail.getByTestId("kanban-card-body").evaluate((el) => el.clientHeight);
    const check = async (step: string) => {
      await expect
        .poll(() => outOfSight(form))
        .toEqual([])
        .catch(async (e) => {
          try {
            let geometry: unknown;
            try {
              geometry = await sidebarGeometry(form);
            } catch (diagnosticError) {
              geometry = { measurementError: String(diagnosticError) };
            }
            const file = info.outputPath(`side-${step}-geometry.json`);
            await writeFile(file, JSON.stringify(geometry, null, 2), "utf8");
            await info.attach(`side-${step}-geometry`, {
              path: file,
              contentType: "application/json",
            });
          } catch (diagnosticError) {
            // A failed attachment must not replace the visibility failure.
            console.warn("Sidebar geometry attachment failed", diagnosticError);
          }
          try {
            await shot(page, info, `side-${step}-out-of-sight`);
          } catch (diagnosticError) {
            // A failed capture must not replace the visibility failure.
            console.warn("Sidebar screenshot failed", diagnosticError);
          }
          throw e;
        });
      // At least two lines of the thread stay in sight (card 652ef8a9 items
      // 4 and 5).
      expect(await threadShown(), `${step}: the thread`).toBeGreaterThan(40);
      await shot(page, info, `side-${step}`);
    };
    await check("2-writing");
    expect(
      (
        await new AxeBuilder({ page })
          .include('[data-testid="kanban-card-detail"]')
          .withTags(WCAG)
          .analyze()
      ).violations,
    ).toEqual([]);

    // The sidebar at its narrowest: Send is never cut at its edge (card
    // 652ef8a9 items 2 and 3).
    await foldWorkspace(page);
    const handle = page.locator('[data-slot="resizable-handle"]').nth(1);
    const grip = await handle.boundingBox();
    if (grip === null) throw new Error("the Hylla sidebar has no handle");
    const y = grip.y + grip.height / 2;
    const header = detail.locator('[data-slot="card-header"]');
    const stateRow = detail.locator("[data-card-state-row]");
    const state = stateRow.getByRole("combobox", {
      name: /^State of Sidebar send /,
    });
    const headerShape = () =>
      header.evaluate((el) => {
        const style = getComputedStyle(el);
        return {
          contentWidth:
            el.clientWidth -
            Number.parseFloat(style.paddingLeft) -
            Number.parseFloat(style.paddingRight),
          borderWidth: Number.parseFloat(style.borderLeftWidth),
          borderStyle: style.borderLeftStyle,
          colour: style.borderLeftColor,
        };
      });
    // The same short window must still offer the full state when its pane has room.
    await page.mouse.move(grip.x + grip.width / 2, y);
    await page.mouse.down();
    // A 440 px pane: room for the state's words in the one bar.
    await page.mouse.move(360, y, { steps: 6 });
    await page.mouse.up();
    await transitionsDone(page);
    expect(page.viewportSize()).toEqual({ width: 800, height: 600 });
    await expect(stateRow).toBeVisible();
    await expect(state).toBeVisible();
    await expect(state.locator("option:checked")).toHaveText("Backlog");
    await state.click({ trial: true });
    expect(
      await state.evaluate((el) => {
        const words = el.previousElementSibling;
        if (words === null) throw new Error("the state has no label sizer");
        const range = document.createRange();
        range.selectNodeContents(words);
        return (
          el.getBoundingClientRect().width >=
          range.getBoundingClientRect().width
        );
      }),
      "the whole state label fits in its control",
    ).toBe(true);
    const wideHeader = await headerShape();
    await shot(page, info, "side-3-wide-state");

    const wideGrip = await handle.boundingBox();
    if (wideGrip === null) throw new Error("the Hylla sidebar has no handle");
    await page.mouse.move(wideGrip.x + wideGrip.width / 2, y);
    await page.mouse.down();
    // Its least open width is 220px: further folds it to its edge.
    await page.mouse.move(800 - 222, y, { steps: 6 });
    await page.mouse.up();
    const aside = page.getByRole("complementary", { name: "Hylla" });
    expect(
      await aside.evaluate((el) =>
        Math.round(el.getBoundingClientRect().width),
      ),
      "the sidebar at its narrowest, still open",
    ).toBeLessThanOrEqual(230);
    await check("3-narrowest");
    expect(page.viewportSize()).toEqual({ width: 800, height: 600 });
    const narrowHeader = await headerShape();
    expect(narrowHeader.contentWidth).toBeLessThan(wideHeader.contentWidth);
    expect(
      narrowHeader.borderWidth,
      "the state colour bar remains",
    ).toBeGreaterThan(0);
    expect(narrowHeader.borderStyle).toBe("solid");
    expect(narrowHeader.colour).not.toBe("rgba(0, 0, 0, 0)");
    expect(narrowHeader.colour).toBe(wideHeader.colour);
    for (const control of [
      detail.getByTestId("kanban-card-back"),
      detail.getByTestId("kanban-card-head-toggle"),
      detail.getByRole("button", { name: "Card actions", exact: true }),
    ]) {
      await control.click({ trial: true });
    }
    await expect(
      stateRow,
      "the redundant state row gives room to the thread",
    ).toBeHidden();

    // Back to the thread: the header stays as the person left it.
    await detail.locator(`[data-entry-id="${builtId}"]`).focus();
    await page.waitForTimeout(200);
    await expect(detail).toHaveAttribute("data-card-head", "hidden");
    // The shared layout as it was, for the specs that follow.
    const back = await handle.boundingBox();
    if (back !== null) {
      await page.mouse.move(back.x + back.width / 2, y);
      await page.mouse.down();
      await page.mouse.move(540, y, { steps: 6 });
      await page.mouse.up();
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the state row hides only in a narrow container and returns when widened", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id } = mint(info);
    const detail = await cardInSidebar(page, id);
    await foldWorkspace(page);
    const handle = page.locator('[data-slot="resizable-handle"]').nth(1);
    const header = detail.locator('[data-slot="card-header"]');
    const stateRow = detail.locator("[data-card-state-row]");
    const state = stateRow.getByRole("combobox", {
      name: /^State of Sidebar send /,
    });
    const resize = async (x: number) => {
      const grip = await handle.boundingBox();
      if (grip === null) throw new Error("the Hylla sidebar has no handle");
      const y = grip.y + grip.height / 2;
      await page.mouse.move(grip.x + grip.width / 2, y);
      await page.mouse.down();
      await page.mouse.move(x, y, { steps: 6 });
      await page.mouse.up();
      await transitionsDone(page);
      expect(page.viewportSize()).toEqual({ width: 800, height: 600 });
    };
    const headerShape = () =>
      header.evaluate((el) => {
        const style = getComputedStyle(el);
        return {
          contentWidth:
            el.clientWidth -
            Number.parseFloat(style.paddingLeft) -
            Number.parseFloat(style.paddingRight),
          borderWidth: Number.parseFloat(style.borderLeftWidth),
          borderStyle: style.borderLeftStyle,
          colour: style.borderLeftColor,
        };
      });
    const fullState = async () => {
      await expect(stateRow).toBeVisible();
      await expect(state).toBeVisible();
      await expect(state.locator("option:checked")).toHaveText("Backlog");
      await state.click({ trial: true });
      expect(
        await state.evaluate((el) => {
          const words = el.previousElementSibling;
          if (words === null) throw new Error("the state has no label sizer");
          const range = document.createRange();
          range.selectNodeContents(words);
          return (
            el.getBoundingClientRect().width >=
            range.getBoundingClientRect().width
          );
        }),
        "the whole state label fits in its control",
      ).toBe(true);
    };

    // A 440 px pane: room for the state's words in the one bar.
    await resize(360);
    await fullState();
    const wideHeader = await headerShape();
    await shot(page, info, "state-row-1-wide");

    // These are open pane sizes, not a prescribed container-query threshold.
    await resize(800 - 222);
    const aside = page.getByRole("complementary", { name: "Hylla" });
    expect(
      await aside.evaluate((el) =>
        Math.round(el.getBoundingClientRect().width),
      ),
      "the sidebar at its narrowest, still open",
    ).toBeLessThanOrEqual(230);
    await shot(page, info, "state-row-2-narrow");
    await expect(
      stateRow,
      "the redundant state row gives room to the thread",
    ).toBeHidden();
    const narrowHeader = await headerShape();
    expect(narrowHeader.contentWidth).toBeLessThan(wideHeader.contentWidth);
    expect(
      narrowHeader.borderWidth,
      "the state colour bar remains",
    ).toBeGreaterThan(0);
    expect(narrowHeader.borderStyle).toBe("solid");
    expect(narrowHeader.colour).not.toBe("rgba(0, 0, 0, 0)");
    expect(narrowHeader.colour).toBe(wideHeader.colour);
    const back = detail.getByTestId("kanban-card-back");
    const toggle = detail.getByTestId("kanban-card-head-toggle");
    const actions = detail.getByRole("button", {
      name: "Card actions",
      exact: true,
    });
    for (const control of [back, toggle, actions]) {
      await control.click({ trial: true });
    }
    // Too narrow for the words beside the title: the one bar (DL-607) keeps
    // the state's colour dot, named for a screen reader and on hover; the
    // words are in the details, and "Move to…" changes it.
    const compactState = header.locator(
      "[data-card-head-bar] [data-card-state-short]",
    );
    await expect(
      compactState,
      "the compact header keeps the state in its one bar",
    ).toBeVisible();
    await expect(compactState).toHaveAttribute("title", "Backlog");
    await expect(compactState).toContainText("State: Backlog");
    expect(
      await header
        .locator("[data-card-head-bar]")
        .evaluate((bar) => bar.getBoundingClientRect().height),
      "one bar",
    ).toBeLessThanOrEqual(56);
    // The title remains the next keyboard stop after Back and still opens.
    await pressTab(back);
    await expect(toggle).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    await page.keyboard.press("Enter");
    await expect(detail).toHaveAttribute("data-card-head", "hidden");

    await resize(360);
    await fullState();
    expect((await headerShape()).colour).toBe(wideHeader.colour);
    await shot(page, info, "state-row-3-wide-again");
    await resize(540);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("Expand keeps who the comment goes to, and its text", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id, builder, reviewer } = mint(info);
    const detail = await cardInSidebar(page, id);
    await detail
      .locator("[data-entry-id]")
      .filter({ hasText: "Reviewed it." })
      .getByRole("button", { name: /^Respond all/ })
      .click();
    const form = detail.getByTestId("kanban-comment-form");
    const all = await recipients(form);
    expect(all).toEqual(expect.arrayContaining([ORCH, builder, reviewer]));
    const text = `Both of you ${stamp(info)}`;
    await form.getByRole("textbox").fill(text);

    await page
      .locator('aside [data-feature-surface="kanban"]')
      .getByRole("button", { name: "Expand board" })
      .click();
    const main = page.locator(
      '[data-main-view="board"] [data-feature-surface="kanban"]',
    );
    await expect(main).toBeVisible();
    const moved = main.getByTestId("kanban-comment-form");
    await expect(moved.getByRole("textbox")).toHaveValue(text);
    expect(await recipients(moved)).toEqual(all);
    await shot(page, info, "side-3-expanded");

    const sent = page.waitForRequest(
      (r) => r.method() === "POST" && r.url().endsWith("/card_comment"),
    );
    await moved.getByRole("button", { name: "Send comment" }).click();
    expect(((await sent).postDataJSON() as { to: unknown }).to).toEqual(all);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("each delivery line takes at most three readable lines in the narrow pane", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id } = mint(info);
    const detail = await cardInSidebar(page, id);
    await detail
      .locator("[data-entry-id]")
      .filter({ hasText: "Reviewed it." })
      .getByRole("button", { name: /^Respond all/ })
      .click();
    const form = detail.getByTestId("kanban-comment-form");
    const text = `Everyone ${stamp(info)}`;
    await form.getByRole("textbox").fill(text);
    // Folded to one button in the narrow pane: the first name takes no more
    // room than its letters, so "+2" follows it with no gap.
    const folded = form
      .locator(
        '[data-testid="composer-to-folded"], [data-testid="composer-to-line"]',
      )
      .filter({ visible: true })
      .first();
    await expect(folded).toBeVisible();
    await expect(folded).toContainText("+2");
    const gap = await folded.evaluate((b) => {
      const first = b.querySelector("[data-composer-to-first]") as HTMLElement;
      const range = document.createRange();
      range.selectNodeContents(first);
      const words = range.getBoundingClientRect();
      const cut = first.scrollWidth > first.clientWidth;
      return {
        name: first.textContent,
        cut,
        after: first.getBoundingClientRect().right - words.right,
      };
    });
    if (!gap.cut)
      expect(
        gap.after,
        `room after the first name: ${JSON.stringify(gap)}`,
      ).toBeLessThanOrEqual(1);
    await form.getByRole("textbox").press("Control+Enter");
    const mine = detail.locator("[data-entry-id]").filter({ hasText: text });
    const line = mine.locator("[data-delivery-state]");
    await expect(line).toHaveCount(1, { timeout: 30_000 });
    // Its own words, then the first name and how many more.
    await expect(line).toHaveText(/^Not delivered to \S+ and 2 more$/);
    const shape = await line.evaluate((li) => {
      const lineHeight = Number.parseFloat(getComputedStyle(li).lineHeight);
      // The line boxes of its words, by their tops: a word a line is as many
      // lines as words.
      const walk = document.createTreeWalker(li, NodeFilter.SHOW_TEXT);
      const tops: number[] = [];
      const words: { top: number; left: number }[] = [];
      for (let n = walk.nextNode(); n !== null; n = walk.nextNode()) {
        const range = document.createRange();
        range.selectNodeContents(n);
        for (const r of range.getClientRects())
          if (r.width > 0) {
            tops.push(r.top);
            if (n.textContent?.trim() !== "")
              words.push({ top: r.top, left: r.left });
          }
      }
      tops.sort((a, b) => a - b);
      const lines = tops.filter(
        (t, i) => i === 0 || t - tops[i - 1] > lineHeight / 2,
      ).length;
      // Where each line of words starts.
      words.sort((a, b) => a.top - b.top);
      const lefts: number[] = [];
      let lineTop = Number.NEGATIVE_INFINITY;
      for (const w of words) {
        if (w.top - lineTop > lineHeight / 2) {
          lineTop = w.top;
          lefts.push(Math.round(w.left));
        } else
          lefts[lefts.length - 1] = Math.min(
            lefts[lefts.length - 1],
            Math.round(w.left),
          );
      }
      const name = li.querySelector("[data-delivery-first]") as HTMLElement;
      const box = name.getBoundingClientRect();
      const probe = document.createElement("span");
      probe.textContent = "0".repeat(10);
      probe.style.font = getComputedStyle(name).font;
      probe.style.position = "absolute";
      probe.style.whiteSpace = "pre";
      document.body.append(probe);
      const ten = probe.getBoundingClientRect().width;
      probe.remove();
      return {
        lines,
        lefts,
        height: li.getBoundingClientRect().height,
        lineHeight,
        width: li.getBoundingClientRect().width,
        name: box.width,
        nameWhole: name.scrollWidth <= name.clientWidth,
        room: li.getBoundingClientRect().right - box.left,
        ten,
      };
    });
    // The words, the name and "and 2 more": in a pane too narrow for the
    // name's first letters beside "and 2 more", that goes under it.
    expect(shape.lines, JSON.stringify(shape)).toBeLessThanOrEqual(3);
    // Each line it runs on to starts where the first does, never part way
    // along under the name.
    expect(
      new Set(shape.lefts).size,
      `every line starts at one left: ${JSON.stringify(shape)}`,
    ).toBe(1);
    expect(shape.height, JSON.stringify(shape)).toBeLessThanOrEqual(
      shape.lineHeight * 3 + 2,
    );
    // The name is never cut to nothing: whole, or its first ten letters, or
    // the whole of a line narrower than that.
    if (!shape.nameWhole)
      expect(shape.name, JSON.stringify(shape)).toBeGreaterThanOrEqual(
        Math.min(shape.ten, shape.room) - 1,
      );
    const delivery = mine.getByTestId("delivery");
    await delivery.scrollIntoViewIfNeeded();
    await transitionsDone(page);
    const file = info.outputPath("side-4-delivery-line.png");
    await delivery.screenshot({ path: file });
    await info.attach("side-4-delivery-line", {
      path: file,
      contentType: "image/png",
    });
    // The times and every name, on request.
    await delivery
      .getByRole("button", { name: /^Show delivery times/ })
      .click();
    await expect(delivery.locator("[data-fold-body]")).toContainText(
      "not delivered yet",
    );
    await delivery.screenshot({
      path: info.outputPath("side-5-delivery-times.png"),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * In the narrow sidebar the one bar holds back, the title cut to one line,
   * then the view's own controls and the card's ONE "⋯" at its right, all on
   * one row. Pressed, a long title takes the row beside back, whole, and the
   * controls stand on the line under it, still at the right: the title is
   * never squeezed to a word a line.
   */
  test("in the narrow sidebar, the bar keeps one ⋯ at its right, and an opened title its own row", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id } = mint(info);
    const detail = await cardInSidebar(page, id);
    const rows = () =>
      detail.evaluate((d) => {
        const bar = d.querySelector("[data-card-head-bar]");
        const title = d.querySelector("[data-card-head-toggle]");
        const back = d.querySelector('[data-testid="kanban-card-back"]');
        if (bar === null || title === null || back === null) return null;
        const t = title.getBoundingClientRect();
        const b = bar.getBoundingClientRect();
        const mid = (el: Element) => {
          const r = el.getBoundingClientRect();
          return r.top + r.height / 2;
        };
        const controls = [...bar.querySelectorAll("button")].filter(
          (x) => x.getClientRects().length > 0 && x !== title && x !== back,
        );
        const actions = controls.find(
          (x) => x.getAttribute("aria-label") === "Card actions",
        );
        const range = document.createRange();
        range.selectNodeContents(title);
        const lines = new Set(
          [...range.getClientRects()].map((r) => Math.round(r.top)),
        ).size;
        return {
          controls: controls.length,
          onBackRow: controls.map((x) => Math.abs(mid(x) - mid(back)) < 2),
          actionsAtRight:
            actions === undefined
              ? null
              : Math.round(b.right - actions.getBoundingClientRect().right),
          inside: controls.every((x) => {
            const r = x.getBoundingClientRect();
            return r.left >= b.left - 1 && r.right <= b.right + 1;
          }),
          titleWidth: Math.round(t.width),
          titleLines: lines,
          titleOnBackRow:
            Math.abs(t.top - back.getBoundingClientRect().top) < 2,
        };
      });
    const folded = await rows();
    expect(folded?.controls, "the view's controls and the ⋯").toBeGreaterThan(
      1,
    );
    expect(folded?.onBackRow.every(Boolean), "folded: one row").toBe(true);
    expect(folded?.actionsAtRight ?? 99).toBeLessThanOrEqual(1);
    expect(folded?.titleLines).toBe(1);
    expect(folded?.inside).toBe(true);
    await detail.getByTestId("kanban-card-head-toggle").click();
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    const open = await rows();
    await shot(page, info, "side-6-header-open");
    expect(open?.titleOnBackRow, "the title beside back").toBe(true);
    expect(open?.onBackRow.some(Boolean), "the controls under it").toBe(false);
    // Whole, a few words to a line: never a word or a letter a line.
    expect(open?.titleWidth ?? 0).toBeGreaterThan(120);
    expect(open?.actionsAtRight ?? 99).toBeLessThanOrEqual(1);
    expect(open?.inside).toBe(true);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
