import type {
  APIRequestContext,
  Locator,
  Page,
  TestInfo,
} from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
  savedLayout,
  seededStoreWrites,
  UI_LAYOUT_ROUTES,
  windowRequests,
} from "./tauri-shell-bridge";

/**
 * THE BOARD AND THE GRAPH LIVE IN THE HYLLA SIDEBAR, OPEN BESIDE THE TABS IN
 * THE MAIN AREA, AND MOVE, SWAP AND MINIMIZE THERE — one app, one live
 * instance per view.
 *
 * Every step asserts WHERE the view is, not only that it rendered: a view in
 * two places at once is two copies polling the backend, and a view that left
 * one place without arriving in the other is lost. Moves also assert the SAME
 * DOM node arrives: a view that reloads on the way loses what the user was
 * doing, and only node identity tells a move from a remount.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Pinned to the seeded fixture, so the graph never follows another spec's ingest. */
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";

/**
 * How long a space's saved tabs may take to appear. The app saves three
 * seconds behind the LAST tab change, so the default five leaves two for a
 * page still opening its views.
 */
const SAVE_WAIT_MS = 15_000;

async function shot(page: Page, testInfo: TestInfo, name: string) {
  const file = testInfo.outputPath(`${name}-${testInfo.project.name}.png`);
  // The DOM can be ready, and every wait before this pass, ahead of the
  // page's first paint. A capture asked for in that gap fails at once instead
  // of waiting for the paint.
  await page.waitForFunction(
    () => performance.getEntriesByType("paint").length > 0,
  );
  await page.screenshot({ path: file });
  await testInfo.attach(name, { path: file, contentType: "image/png" });
}

async function openShell(page: Page, routes: Record<string, string> = {}) {
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
    ...routes,
  });
  await page.goto(FIRST_SCREEN);
  return unfoldHylla(page);
}

async function unfoldHylla(page: Page) {
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  // Below 1024 the Hylla sidebar STARTS folded to its edge; it must still open.
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await expect(
    hylla.getByRole("toolbar", { name: "Hylla panels" }),
  ).toBeVisible();
  return hylla;
}

const inSidebar = (page: Page, kind: string) =>
  page.locator(`aside [data-feature-surface="${kind}"]`);
/** A view open in the main area, by its view id. */
const inMain = (page: Page, view: string, kind: string) =>
  page.locator(`[data-main-view="${view}"] [data-feature-surface="${kind}"]`);

async function showBoardInSidebar(page: Page, hylla: Locator) {
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const side = inSidebar(page, "kanban");
  await expect(
    side.getByRole("heading", { name: "Board", level: 1 }),
  ).toBeVisible({ timeout: 60_000 });
  await expect(
    side.getByTestId("kanban-board").or(side.getByTestId("kanban-empty")),
  ).toBeVisible({ timeout: 60_000 });
  return side;
}

/** Tags the board's heading node, so a later check can tell a move from a remount. */
async function tagBoard(scope: Locator) {
  await scope
    .getByRole("heading", { name: "Board", level: 1 })
    .evaluate((el) => {
      el.setAttribute("data-e2e-same-node", "yes");
    });
}

async function expectSameBoard(scope: Locator) {
  await expect(
    scope.getByRole("heading", { name: "Board", level: 1 }),
  ).toHaveAttribute("data-e2e-same-node", "yes");
}

async function holdsFocus(scope: Locator): Promise<boolean> {
  return scope.evaluate((el) => el.contains(document.activeElement));
}

/** Main-area view ids, left to right. */
async function mainOrder(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll("[data-main-view]"))
      .map((el) => ({
        id: el.getAttribute("data-main-view") ?? "",
        x: el.getBoundingClientRect().left,
      }))
      .sort((a, b) => a.x - b.x)
      .map((v) => v.id),
  );
}

/**
 * Presses a main-area view's own action: its button, or, in a view too narrow
 * for the buttons beside its title (a tablet's main area), the same action in
 * the view's one menu, as a person there finds it.
 */
async function viewAction(
  scope: Locator,
  view: "board" | "graph",
  action: "Minimize" | "To sidebar",
) {
  const more = scope.getByRole("button", { name: `More for ${view}` });
  await expect(more).toBeVisible();
  const button = scope.getByRole("button", {
    name:
      action === "Minimize" ? `Minimize ${view}` : `Move ${view} to sidebar`,
  });
  if (await button.isVisible()) {
    await button.click();
    return;
  }
  // A menu still closing from the last action is not this one.
  await expect(scope.page().getByRole("menu")).toHaveCount(0);
  await more.click();
  await scope.page().getByRole("menuitem", { name: action }).click();
}

async function expectClean(page: Page, errors: string[]) {
  expect(await windowRequests(page)).toEqual([]);
  await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(
    0,
  );
  expect(errors, errors.join("\n")).toHaveLength(0);
}

test.describe("Hylla views: sidebar, main area, and back", () => {
  test.skip(
    ({ viewport }) => (viewport?.width ?? 0) < 768,
    "a 375 desktop window leaves the main area too narrow for a second sidebar; phone builds use the drawer",
  );

  test("the board moves sidebar → main → sidebar as ONE live instance, named once", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const hylla = await openShell(page);
    const side = await showBoardInSidebar(page, hylla);

    // Named once: the heading, with the controls beside it, and no bar above.
    await expect(hylla.locator("[data-view-frame]")).toHaveCount(0);
    await expect(
      side.getByRole("button", { name: "Expand board" }),
    ).toBeVisible();
    // A sidebar-width page lays out by its own box: nothing spills sideways.
    const spill = await side.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(spill).toBeLessThanOrEqual(1);
    await tagBoard(side);
    await shot(page, testInfo, "1-board-in-sidebar");

    await side.getByRole("button", { name: "Expand board" }).click();
    const main = inMain(page, "board", "kanban");
    await expect(main).toBeVisible();
    await expect(main).toBeFocused();
    await expect(inSidebar(page, "kanban")).toHaveCount(0);
    await expectSameBoard(main);
    await expect(
      page.getByRole("button", { name: "Show Hylla" }),
    ).toBeVisible();
    await expect(
      main.getByRole("heading", { name: "Board", exact: true, level: 1 }),
    ).toHaveCount(1);
    await expect(main.locator("[data-view-frame]")).toHaveCount(0);
    await expect(page.locator('[data-main-view="terminal"]')).toBeVisible();
    await shot(page, testInfo, "2-board-beside-the-tabs");

    await viewAction(main, "board", "To sidebar");
    await expect(page.locator('[data-main-view="board"]')).toHaveCount(0);
    const back = inSidebar(page, "kanban");
    await expect(back).toBeVisible();
    await expect(back).toBeFocused();
    await expectSameBoard(back);
    await expect(page.getByRole("main")).toHaveCount(1);
    await shot(page, testInfo, "3-board-back-in-sidebar");

    await expectClean(page, errors);
  });

  test("the board keeps its heading at the narrowest main split", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 768, height: 1024 });
    const side = await showBoardInSidebar(page, await openShell(page));
    await side.getByRole("button", { name: "Expand board" }).click();
    const board = page.locator('[data-main-view="board"]');
    await expect(board.getByTestId("kanban-columns-open")).toBeVisible();
    const edge = board.locator(
      "xpath=ancestor::*[@data-panel][1]/preceding-sibling::*[@data-slot='resizable-handle'][1]",
    );
    const handle = await edge.boundingBox();
    if (!handle) throw new Error("Board divider is missing");
    const y = handle.y + handle.height / 2;
    await page.mouse.move(handle.x + handle.width / 2, y);
    await page.mouse.down();
    await page.mouse.move(760, y, { steps: 8 });
    await page.mouse.up();
    await expect
      .poll(() => board.evaluate((el) => el.clientWidth))
      .toBeLessThan(160);
    const heading = board.getByRole("heading", { name: "Board", level: 1 });
    await expect(heading).toBeVisible();
    const more = board.getByRole("button", { name: "More for board" });
    await more.focus();
    for (const name of ["Search cards", "Columns", "Layout", "New card"]) {
      await pressTab(page, true);
      const tool = board.getByRole("button", { name, exact: true });
      await expect(tool).toBeFocused();
      await expect(tool).toBeInViewport({ ratio: 1 });
      await expect(heading).toBeInViewport({ ratio: 1 });
      await expect(more).toBeInViewport({ ratio: 1 });
    }
  });

  /**
   * With nothing else open beside it, sending the board back must leave the
   * tabs exactly as they were: the board is a view, never a tab to close, so
   * the last tab of the space is never at stake.
   */
  test("the board goes back when it is the only view beside the tabs, and the tabs stay", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const hylla = await openShell(page);
    const tabs = page.locator("[data-tab-activation]");
    const before = await tabs.count();
    expect(before).toBeGreaterThan(0);

    await page.getByRole("button", { name: "Command palette" }).click();
    await page.getByPlaceholder("Type a command").fill("board");
    await page
      .getByRole("option", { name: "Open the board", exact: true })
      .click();
    const main = inMain(page, "board", "kanban");
    await expect(main).toBeVisible();
    expect(await mainOrder(page)).toEqual(["terminal", "board"]);
    await expect(tabs).toHaveCount(before);

    await viewAction(main, "board", "To sidebar");
    expect(await mainOrder(page)).toEqual(["terminal"]);
    await expect(tabs).toHaveCount(before);
    await expect(inSidebar(page, "kanban")).toBeFocused();
    await expect(hylla.getByText("Open in the main area.")).toHaveCount(0);
  });

  test("opening the board from the palette leaves the sidebar a way back, not a copy", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const hylla = await openShell(page);
    const side = await showBoardInSidebar(page, hylla);
    await tagBoard(side);

    await page.getByRole("button", { name: "Command palette" }).click();
    await page.getByPlaceholder("Type a command").fill("board");
    await page
      .getByRole("option", { name: "Open the board", exact: true })
      .click();

    const main = inMain(page, "board", "kanban");
    await expect(main).toBeVisible();
    await expectSameBoard(main);
    await expect(inSidebar(page, "kanban")).toHaveCount(0);
    // Opening it wide folded the sidebar it left; unfolded, it shows the view
    // chosen in it, the board's way back.
    await unfoldHylla(page);
    await expect(
      hylla
        .getByRole("toolbar", { name: "Hylla panels" })
        .getByRole("button", { name: "Board" }),
    ).toHaveAttribute("aria-pressed", "true");
    await expect(hylla.getByText("Open in the main area.")).toBeVisible();
    await shot(page, testInfo, "4-board-open-in-main-sidebar-placeholder");

    await page.evaluate(() => {
      const ids = new WeakMap<Element, number>();
      let nextId = 0;
      const identify = (node: Element | null) => {
        if (!node) return null;
        if (!ids.has(node)) ids.set(node, ++nextId);
        return ids.get(node);
      };
      const samples: object[] = [];
      const sample = () => {
        const side = document.querySelector(
          '[aria-label="Hylla"][role="complementary"], aside[aria-label="Hylla"]',
        );
        const button =
          side?.querySelector('[aria-label="Move board here"]') ?? null;
        const ancestors: object[] = [];
        for (let node = button; node; node = node.parentElement) {
          const animations = node.getAnimations().map((animation) => ({
            state: animation.playState,
            time: animation.currentTime,
          }));
          ancestors.push({
            id: identify(node),
            tag: node.tagName,
            folded: node.getAttribute("data-folded"),
            animations,
          });
        }
        const rect = button?.getBoundingClientRect();
        samples.push({
          at: Date.now(),
          timeOrigin: performance.timeOrigin,
          button: identify(button),
          connected: button?.isConnected,
          sideWidth: side?.getBoundingClientRect().width,
          rect: rect?.toJSON(),
          ancestors,
        });
      };
      sample();
      const timer = window.setInterval(sample, 100);
      (
        window as unknown as {
          __boardMoveEvidence: { samples: object[]; timer: number };
        }
      ).__boardMoveEvidence = { samples, timer };
    });
    try {
      await hylla.getByRole("button", { name: "Move board here" }).click();
    } catch (error) {
      const evidence = await page
        .evaluate(
          () =>
            (
              window as unknown as {
                __boardMoveEvidence?: { samples: object[] };
              }
            ).__boardMoveEvidence?.samples ?? null,
        )
        .catch(() => null);
      await testInfo.attach("board-move-actionability", {
        body: JSON.stringify(evidence),
        contentType: "application/json",
      });
      throw error;
    } finally {
      await page
        .evaluate(() => {
          const state = window as unknown as {
            __boardMoveEvidence?: { timer: number };
          };
          if (state.__boardMoveEvidence)
            window.clearInterval(state.__boardMoveEvidence.timer);
          delete state.__boardMoveEvidence;
        })
        .catch(() => {});
    }
    await expect(page.locator('[data-main-view="board"]')).toHaveCount(0);
    await expect(inSidebar(page, "kanban")).toBeVisible();
    await expectSameBoard(inSidebar(page, "kanban"));
  });

  /**
   * The graph's floating panes cover its whole canvas at sidebar width, so the
   * sidebar offers it wide instead of running a canvas nobody can use — with
   * ONE button, and never a second copy.
   */
  test("the graph opens wide from its sidebar and goes back", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    const hylla = await openShell(page);

    const rail = hylla.getByRole("toolbar", { name: "Hylla panels" });
    const graphButton = rail.getByRole("button", { name: "Graph" });
    if ((await graphButton.getAttribute("aria-pressed")) !== "true")
      await graphButton.click();
    await expect(hylla.getByText("The graph needs more room.")).toBeVisible();
    await expect(inSidebar(page, "graph")).toHaveCount(0);
    const panel = hylla.locator("div", {
      has: page.getByText("The graph needs more room."),
    });
    await expect(panel.last().getByRole("button")).toHaveCount(1);
    await shot(page, testInfo, "5-graph-in-sidebar");

    await hylla
      .getByRole("button", { name: "Open graph in the main area" })
      .click();
    const main = inMain(page, "graph", "graph");
    await expect(main.getByTestId("graph-canvas-root")).toBeVisible({
      timeout: 120_000,
    });
    await expect(main).toBeFocused();
    await shot(page, testInfo, "6-graph-expanded");

    await viewAction(main, "graph", "To sidebar");
    await expect(page.locator('[data-main-view="graph"]')).toHaveCount(0);
    await expect(hylla.getByText("The graph needs more room.")).toBeVisible();
    await expect(
      hylla.getByRole("button", { name: "Open graph in the main area" }),
    ).toBeFocused();

    await expectClean(page, errors);
  });

  /**
   * A folded edge is held as a PERCENTAGE, so a growing window briefly reports
   * it wider; saved as the open width, that made "Show Hylla" unfold to the
   * edge's own width and snap shut again.
   */
  test("after the window grows, Show Hylla still unfolds the sidebar", async ({
    page,
  }) => {
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    await page.setViewportSize({ width: 900, height: 800 });
    await page.goto(FIRST_SCREEN);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    const unfold = hylla.getByRole("button", { name: "Show Hylla" });
    await expect(unfold).toBeVisible();

    // Grown, still short of room for both sidebars: it stays as it started.
    await page.setViewportSize({ width: 1000, height: 800 });
    await unfold.click();
    await expect(
      hylla.getByRole("toolbar", { name: "Hylla panels" }),
    ).toBeVisible();
    const width = await hylla.evaluate(
      (el) => el.getBoundingClientRect().width,
    );
    expect(width).toBeGreaterThanOrEqual(220);
  });

  /**
   * A window too narrow for both sidebars starts the second folded; once
   * there is room for both, it opens as the layout holds it (DL-606: a size
   * the window could not fit comes back when room does).
   */
  test("a sidebar the window started folded opens once the window has room for both", async ({
    page,
  }) => {
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    await page.setViewportSize({ width: 900, height: 800 });
    await page.goto(FIRST_SCREEN);
    const hylla = page.getByRole("complementary", { name: "Hylla" });
    await expect(
      hylla.getByRole("button", { name: "Show Hylla" }),
    ).toBeVisible();
    await page.setViewportSize({ width: 1400, height: 800 });
    await expect(
      hylla.getByRole("toolbar", { name: "Hylla panels" }),
    ).toBeVisible();
    expect(
      await hylla.evaluate((el) => el.getBoundingClientRect().width),
    ).toBeGreaterThanOrEqual(220);
  });

  test("views minimize, move and swap in the main area, by button and by key", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    await openShell(page);
    const palette = async (command: string) => {
      await page.getByRole("button", { name: "Command palette" }).click();
      await page.getByPlaceholder("Type a command").fill(command);
      await page.getByRole("option", { name: command, exact: true }).click();
    };

    await palette("Open the board");
    const board = inMain(page, "board", "kanban");
    await expect(
      board.getByRole("heading", { name: "Board", level: 1 }),
    ).toBeVisible({ timeout: 60_000 });
    await tagBoard(board);
    await palette("Open the graph");
    await expect(inMain(page, "graph", "graph")).toBeVisible();
    expect(await mainOrder(page)).toEqual(["terminal", "board", "graph"]);
    await shot(page, testInfo, "7-three-views");

    // Minimize: the view folds to a named edge that takes focus and brings it back.
    await viewAction(board, "board", "Minimize");
    const edge = page.getByRole("button", { name: "Show board" });
    await expect(edge).toBeFocused();
    await expect(board).toHaveCount(0);
    // Folded to its edge, not a blank column the old width wide.
    await expect
      .poll(() => edge.evaluate((el) => el.getBoundingClientRect().width))
      .toBeLessThanOrEqual(40);
    await expect(
      page.getByRole("status").filter({ hasText: "Board minimized" }),
    ).toHaveCount(1);
    await shot(page, testInfo, "8-board-minimized");
    await edge.click();
    await expect(board).toBeFocused();
    await expectSameBoard(board);
    await expect(
      page.getByRole("status").filter({ hasText: "Board restored" }),
    ).toHaveCount(1);

    // Move across the tab stack, from the menu: the SAME board arrives.
    await board.getByRole("button", { name: "More for board" }).click();
    await page.getByRole("menuitem", { name: "Move left" }).click();
    await expect
      .poll(() => mainOrder(page))
      .toEqual(["board", "terminal", "graph"]);
    // Focus stays with the moved view's controls, so the next key acts on it.
    await expect.poll(() => holdsFocus(board)).toBe(true);
    await expectSameBoard(board);

    // And back by key, from the focused view. The browser build has no OS
    // plugin to say it runs on a Mac, so the app's Mod key here is Control.
    await page.keyboard.press("Control+Alt+Shift+ArrowRight");
    await expect
      .poll(() => mainOrder(page))
      .toEqual(["terminal", "board", "graph"]);
    await expectSameBoard(board);

    await board.getByRole("button", { name: "More for board" }).click();
    await page.getByRole("menuitem", { name: "Swap with Graph" }).click();
    await expect
      .poll(() => mainOrder(page))
      .toEqual(["terminal", "graph", "board"]);
    await expectSameBoard(board);
    await shot(page, testInfo, "9-swapped");

    // Minimize by key from inside the graph, and bring the board forward by key.
    // A click, as a person moves focus: it also ends the swap's short focus
    // hold, which a scripted focus() would lose to.
    const graph = page
      .locator('[data-main-view="graph"]')
      .getByRole("region", { name: "Graph", exact: true });
    await graph
      .locator('[data-view-frame="Graph"] [data-panel-title]')
      .filter({ hasText: /^Graph$/ })
      .click();
    await expect(graph).toBeFocused();
    await page.keyboard.press("Control+Alt+Shift+M");
    await expect(
      page.getByRole("button", { name: "Show graph" }),
    ).toBeFocused();
    const boardWidth = () =>
      page
        .locator('[data-main-view="board"]')
        .evaluate((el) => el.getBoundingClientRect().width);
    const before = await boardWidth();
    await viewAction(board, "board", "Minimize");
    await page.keyboard.press("Control+Alt+Shift+B");
    await expect(board).toBeFocused();
    await expectSameBoard(board);
    // Back at the width it had, and the screen reader hears it came back.
    await expect.poll(boardWidth).toBeGreaterThanOrEqual(before - 2);
    await expect(
      page.getByRole("status").filter({ hasText: "Board restored" }),
    ).toHaveCount(1);
    await shot(page, testInfo, "9b-board-restored-by-key");

    await expectClean(page, errors);
  });

  /**
   * The row is laid out again whenever a view opens, closes or moves, from the
   * sizes last held for that SET of views. A folded view that once stood wide
   * beside the tabs must not come back as a blank column that wide.
   */
  test("a minimized view stays at its edge when a neighbour closes or moves", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    await openShell(page);
    const palette = async (command: string) => {
      await page.getByRole("button", { name: "Command palette" }).click();
      await page.getByPlaceholder("Type a command").fill(command);
      await page.getByRole("option", { name: command, exact: true }).click();
    };
    const edge = page.getByRole("button", { name: "Show graph" });
    const edgeWidth = () =>
      edge.evaluate((el) => el.getBoundingClientRect().width);
    /** Folded now, and still folded once the row has settled. */
    const expectFolded = async (step: string) => {
      await expect.poll(edgeWidth, { message: step }).toBeLessThanOrEqual(40);
      await page.evaluate(
        () =>
          new Promise((done) =>
            requestAnimationFrame(() =>
              requestAnimationFrame(() => setTimeout(done, 300)),
            ),
          ),
      );
      expect(await edgeWidth(), step).toBeLessThanOrEqual(40);
    };

    // The graph stands wide beside the tabs first, so the row remembers it wide.
    await palette("Open the graph");
    await expect(inMain(page, "graph", "graph")).toBeVisible();
    await palette("Open the board");
    const board = inMain(page, "board", "kanban");
    // The view's frame is drawn at once; the board, and its actions beside its
    // heading, only once its page has loaded.
    await expect(
      board.getByRole("heading", { name: "Board", level: 1 }),
    ).toBeVisible({ timeout: 60_000 });
    expect(await mainOrder(page)).toEqual(["terminal", "graph", "board"]);

    await viewAction(
      page.locator('[data-main-view="graph"]'),
      "graph",
      "Minimize",
    );
    await expectFolded("after minimizing");

    await viewAction(board, "board", "To sidebar");
    await expect(page.locator('[data-main-view="board"]')).toHaveCount(0);
    await expectFolded("after its neighbour went to the sidebar");
    await shot(page, testInfo, "10-edge-after-neighbour-left");

    await palette("Open the board");
    await expect(
      board.getByRole("heading", { name: "Board", level: 1 }),
    ).toBeVisible({ timeout: 60_000 });
    await expectFolded("after its neighbour came back");

    await board.getByRole("button", { name: "More for board" }).click();
    await page.getByRole("menuitem", { name: "Move left" }).click();
    await expect
      .poll(() => mainOrder(page))
      .toEqual(["terminal", "board", "graph"]);
    await expectFolded("after its neighbour moved");

    await board.getByRole("button", { name: "More for board" }).click();
    await page.getByRole("menuitem", { name: "Move left" }).click();
    await expect
      .poll(() => mainOrder(page))
      .toEqual(["board", "terminal", "graph"]);
    await expectFolded("after its neighbour crossed the tabs");

    await expectClean(page, errors);
  });

  /**
   * A space saved with board or graph TABS (the phone's way) opens them as
   * views beside the tabs on the desktop, and the tabs go. A space holding
   * nothing else gets a fresh shell first, since a space's last tab cannot
   * close.
   */
  test("saved board and graph tabs open as views, and their tabs close", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const space = (id: string, name: string) => ({
      id,
      name,
      root: null,
      env: { kind: "local" },
      createdAt: 1,
      updatedAt: 1,
    });
    await installTauriShellBridge(
      page,
      BACKEND,
      { ...KANBAN_ROUTES, ...GRAPH_ROUTES },
      {
        store: "spaces",
        entries: [
          ["spaces", [space("sp-work", "Work"), space("sp-board", "Plans")]],
          ["activeId", "sp-work"],
          [
            "state:sp-work",
            {
              tabs: [
                { kind: "terminal", tree: { kind: "leaf" } },
                { kind: "feature", feature: "graph" },
              ],
              activeTabIndex: 1,
            },
          ],
          [
            "state:sp-board",
            {
              tabs: [{ kind: "feature", feature: "kanban" }],
              activeTabIndex: 0,
            },
          ],
        ],
      },
    );
    await page.goto(FIRST_SCREEN);

    await expect(inMain(page, "graph", "graph")).toBeVisible({
      timeout: 60_000,
    });
    await expect(inMain(page, "board", "kanban")).toBeVisible();
    expect(await mainOrder(page)).toEqual(["terminal", "graph", "board"]);
    await expect(
      page.locator("[data-tab-activation]").filter({ hasText: /Graph|Board/ }),
    ).toHaveCount(0);
    await shot(page, testInfo, "11-saved-tabs-adopted");

    // What each space now saves: no feature tab anywhere, and the space that
    // held only the board keeps one fresh shell.
    const saved = async (id: string) => {
      const writes = (await seededStoreWrites(page)).filter(
        (w) => w.key === `state:${id}`,
      );
      const last = writes.at(-1)?.value as
        | { tabs: Array<{ kind: string }> }
        | undefined;
      return last?.tabs.map((t) => t.kind) ?? null;
    };
    await expect
      .poll(() => saved("sp-work"), { timeout: SAVE_WAIT_MS })
      .toEqual(["terminal"]);
    await expect
      .poll(() => saved("sp-board"), { timeout: SAVE_WAIT_MS })
      .toEqual(["terminal"]);

    await expectClean(page, errors);
  });

  test("the layout survives a reload", async ({ page }) => {
    test.setTimeout(120_000);
    await openShell(page);
    await page.getByRole("button", { name: "Command palette" }).click();
    await page.getByPlaceholder("Type a command").fill("Open the board");
    await page
      .getByRole("option", { name: "Open the board", exact: true })
      .click();
    const board = inMain(page, "board", "kanban");
    await board.getByRole("button", { name: "More for board" }).click();
    await page.getByRole("menuitem", { name: "Move left" }).click();
    await viewAction(board, "board", "Minimize");
    await expect
      .poll(() => savedLayout(page))
      .toMatchObject({
        regions: { main: ["board", "terminal"] },
        minimized: ["board"],
      });

    await page.reload();
    await expect(
      page.getByRole("button", { name: "Show board" }),
    ).toBeVisible();
    expect(await mainOrder(page)).toEqual(["board", "terminal"]);
  });
});

/**
 * The real path: the app's layout commands reach the devserver's settings.db
 * row. That row is ONE per backend, so this runs in one project, serially, and
 * leaves the row as it found it: absent.
 */
test.describe("the layout row in settings.db", () => {
  test.describe.configure({ mode: "serial" });

  test("a real drag saves the chosen sidebar width in settings.db", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "one project owns the backend layout row",
    );
    const row = `http://${BACKEND}/ui_layout`;
    expect((await request.delete(row)).ok()).toBe(true);
    try {
      await installTauriShellBridge(page, BACKEND, UI_LAYOUT_ROUTES);
      await page.goto("/", { waitUntil: "load" });
      const aside = page.getByRole("complementary", { name: "Workspace" });
      await expect(aside).toBeVisible();
      const handle = page.locator('[data-slot="resizable-handle"]').first();
      const chosen = 280;
      await handle.hover();
      const start = await handle.boundingBox();
      const before = await aside.boundingBox();
      if (!start || !before)
        throw new Error("the sidebar or its handle is not drawn");
      expect(
        Math.abs(before.width - chosen),
        "the drag must change the width",
      ).toBeGreaterThan(10);
      const x = start.x + start.width / 2;
      const y = start.y + start.height / 2;
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + chosen - before.width, y, { steps: 8 });
      await page.mouse.up();
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(chosen);
      const saved = async () => {
        const response = await request.get(row);
        expect(response.ok()).toBe(true);
        return response.json();
      };
      await expect.poll(saved).toMatchObject({ sizes: { primary: chosen } });
      await page.reload();
      await expect
        .poll(async () => Math.round((await aside.boundingBox())?.width ?? 0))
        .toBe(chosen);
      await expect.poll(saved).toMatchObject({ sizes: { primary: chosen } });
      await testInfo.attach("chosen-saved-restored.json", {
        body: JSON.stringify({
          chosen,
          saved: await saved(),
          restored: (await aside.boundingBox())?.width,
        }),
        contentType: "application/json",
      });
      await page.screenshot({
        path: testInfo.outputPath("drag-saved-restored.png"),
      });
    } finally {
      expect((await request.delete(row)).ok()).toBe(true);
    }
  });

  test("a change is saved to settings.db and read back on the next launch", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "one shared row per backend: one project owns it",
    );
    test.setTimeout(120_000);
    const row = `http://${BACKEND}/ui_layout`;
    await request.delete(row);
    try {
      await openShell(page, UI_LAYOUT_ROUTES);
      await page.getByRole("button", { name: "Command palette" }).click();
      await page.getByPlaceholder("Type a command").fill("Open the board");
      await page
        .getByRole("option", { name: "Open the board", exact: true })
        .click();
      await expect(inMain(page, "board", "kanban")).toBeVisible();

      await expect
        .poll(async () => (await request.get(row)).json())
        .toMatchObject({
          version: 1,
          regions: { main: ["terminal", "board"] },
        });

      await page.reload();
      await expect(inMain(page, "board", "kanban")).toBeVisible();
    } finally {
      const reset = await request.delete(row);
      expect(reset.ok()).toBe(true);
    }
  });

  /**
   * The view chosen in a sidebar folded before a relaunch comes back when it
   * is unfolded, never the first view in its rail.
   */
  test("a folded sidebar unfolds on the view chosen before the next launch", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "one shared row per backend: one project owns it",
    );
    test.setTimeout(120_000);
    const row = `http://${BACKEND}/ui_layout`;
    await request.delete(row);
    try {
      const hylla = await openShell(page, UI_LAYOUT_ROUTES);
      const rail = hylla.getByRole("toolbar", { name: "Hylla panels" });
      const views = rail.locator("button[data-panel-id]");
      await expect(views).toHaveCount(2);
      // The second view, so the rail's first can never pass for the choice.
      const chosen = views.nth(1);
      const id = await chosen.getAttribute("data-panel-id");
      expect(id).not.toBeNull();
      if ((await chosen.getAttribute("aria-pressed")) !== "true")
        await chosen.click();
      await expect(chosen).toHaveAttribute("aria-pressed", "true");
      // Pressing the showing view folds its sidebar.
      await chosen.click();
      await expect(
        hylla.getByRole("button", { name: "Show Hylla" }),
      ).toBeVisible();

      // The sidebar holding the view, as the settings.db row has it.
      const saved = async () => {
        const body = (await (await request.get(row)).json()) as {
          regions: Record<string, string[]>;
          active: Record<string, string | null>;
          chosen: Record<string, string | null>;
        } | null;
        if (body === null) return "no row";
        const group = Object.keys(body.regions).find(
          (g) => id !== null && body.regions[g]?.includes(id),
        );
        if (group === undefined) return "no sidebar holds it";
        return { showing: body.active[group], chosen: body.chosen[group] };
      };
      // Saved folded, with the choice kept.
      await expect.poll(saved).toEqual({ showing: null, chosen: id });

      await page.reload();
      const show = hylla.getByRole("button", { name: "Show Hylla" });
      await expect(show).toBeVisible();
      await show.click();
      await expect(
        rail.locator(`button[data-panel-id="${id}"]`),
      ).toHaveAttribute("aria-pressed", "true");
      await shot(page, testInfo, "chosen-after-relaunch");
    } finally {
      const reset = await request.delete(row);
      expect(reset.ok()).toBe(true);
    }
  });

  /**
   * DL-615: with nothing saved, both sidebars open at their least width; a
   * width the person sets, by key as by drag, is the width saved and the one
   * the next launch opens at, the last press included.
   */
  test("both sidebars open at their least on a fresh row, and keep the widths set by key through the next launch", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "one shared row per backend: one project owns it",
    );
    test.setTimeout(120_000);
    const row = `http://${BACKEND}/ui_layout`;
    await request.delete(row);
    const width = (name: string) =>
      page
        .getByRole("complementary", { name })
        .evaluate((el) => Math.round(el.getBoundingClientRect().width));
    try {
      await openShell(page, UI_LAYOUT_ROUTES);
      await expect.poll(() => width("Workspace")).toBe(220);
      await expect.poll(() => width("Hylla")).toBe(220);
      await shot(page, testInfo, "fresh-least-widths");

      // The person's own keys on each sidebar's edge.
      const edges = page.locator('[data-slot="resizable-handle"]');
      await edges.nth(0).focus();
      await page.keyboard.press("ArrowRight");
      await edges.nth(1).focus();
      await page.keyboard.press("ArrowLeft");
      await page.keyboard.press("ArrowLeft");
      const set = {
        Workspace: await width("Workspace"),
        Hylla: await width("Hylla"),
      };
      expect(set.Workspace).toBeGreaterThan(220);
      expect(set.Hylla).toBeGreaterThan(set.Workspace);

      // Saved as drawn: the last press too.
      await expect
        .poll(async () => {
          const body = (await (await request.get(row)).json()) as {
            sizes: Record<string, number>;
          } | null;
          return (
            body && {
              primary: Math.round(body.sizes.primary),
              secondary: Math.round(body.sizes.secondary),
            }
          );
        })
        .toEqual({ primary: set.Workspace, secondary: set.Hylla });

      await page.reload();
      await expect.poll(() => width("Workspace")).toBe(set.Workspace);
      await expect.poll(() => width("Hylla")).toBe(set.Hylla);
      await shot(page, testInfo, "widths-after-relaunch");
    } finally {
      const reset = await request.delete(row);
      expect(reset.ok()).toBe(true);
    }
  });

  /**
   * DL-615: the board beside the tabs keeps the width the person set by key
   * through the next launch, the last press included: in a wide window, and
   * in the app's own 800-wide first window, where the Hylla sidebar starts
   * folded and the row the board is drawn in grows as the app starts.
   */
  for (const [w, h, presses] of [
    [1280, 800, 3],
    [800, 600, 2],
  ] as const)
    test(`the board beside the tabs keeps the width set by key through the next launch, ${w} wide`, async ({
      page,
      request,
    }, testInfo) => {
      test.skip(
        testInfo.project.name !== "desktop-1280x800",
        "one shared row per backend: one project owns it",
      );
      test.setTimeout(120_000);
      await page.setViewportSize({ width: w, height: h });
      await boardKeptThroughRelaunch(page, request, testInfo, presses);
    });
});

async function boardKeptThroughRelaunch(
  page: Page,
  request: APIRequestContext,
  testInfo: TestInfo,
  presses: number,
): Promise<void> {
  {
    const row = `http://${BACKEND}/ui_layout`;
    await request.delete(row);
    const board = page.locator('[data-main-view="board"]');
    const boardWidth = () =>
      board.evaluate((el) => Math.round(el.getBoundingClientRect().width));
    try {
      const hylla = await openShell(page, UI_LAYOUT_ROUTES);
      await hylla
        .getByRole("toolbar", { name: "Hylla panels" })
        .getByRole("button", { name: "Board" })
        .click();
      await page
        .locator('aside [data-feature-surface="kanban"]')
        .getByRole("button", { name: "Expand board" })
        .click();
      await expect(board).toBeVisible();
      const before = await boardWidth();
      // Opening the board puts focus in it; then the person's own keys on
      // the board's edge.
      await expect(board.getByRole("region", { name: "Board" })).toBeFocused();
      const edge = board.locator(
        "xpath=ancestor::*[@data-panel][1]/preceding-sibling::*[@data-slot='resizable-handle'][1]",
      );
      await expect(async () => {
        await edge.focus();
        await expect(edge).toBeFocused({ timeout: 500 });
      }).toPass({ timeout: 10_000 });
      for (let i = 0; i < presses; i++) await page.keyboard.press("ArrowLeft");
      await expect.poll(boardWidth).toBeGreaterThan(before);
      const set = await boardWidth();

      // Saved as drawn: the last press too.
      await expect
        .poll(async () => {
          const body = (await (await request.get(row)).json()) as {
            sizes: Record<string, number>;
          } | null;
          return body?.sizes?.["main-board"];
        })
        .toBe(set);

      await page.reload();
      await expect(board).toBeVisible();
      await expect.poll(boardWidth).toBe(set);
      await shot(page, testInfo, "board-width-after-relaunch");

      // A launch whose window starts narrower and then grows, as the app's
      // own window can as it opens: the row grows under a board drawn
      // narrower than its width, and gives that width back once it fits.
      const size = page.viewportSize();
      if (size === null) throw new Error("no viewport");
      await page.setViewportSize({
        width: size.width - 100,
        height: size.height,
      });
      await page.reload();
      await expect(board).toBeVisible();
      await page.waitForTimeout(400);
      await page.setViewportSize(size);
      await expect.poll(boardWidth).toBe(set);
    } finally {
      const reset = await request.delete(row);
      expect(reset.ok()).toBe(true);
    }
  }
}
