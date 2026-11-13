import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
  type SeededStore,
  seededStoreWrites,
} from "./tauri-shell-bridge";
import { moveViewToSidebar } from "./view-dock";
import { workWrite } from "./work-writes";

/**
 * AN OPEN CARD ON THE DESKTOP, against the live devserver and cards the
 * product's own CLI makes:
 *
 * - on every card bar, narrow or wide, the card's actions are ONE "⋯" at
 *   the right of the title's row (DL-610 item 1);
 * - the sidebar rail's Board item goes to the board's home, closing an open
 *   card, as the phone's Board icon does;
 * - ‹ goes back to wherever the person came from, a view a bell row took
 *   them from included;
 * - the Hylla sidebar's Board comes back as the Board, never the Graph, and
 *   the Welcome tab as Welcome, after a relaunch.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const ORCH = "e2e-orchestrator";

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "the desktop's sidebar and main area: the 1280x800 projects run it",
);
// One saved layout on the one devserver: each test sets what the sidebar
// shows, so none runs beside another.
test.describe.configure({ mode: "serial" });

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/** A board card, made by the orchestrator, asking one question. */
function mint(info: TestInfo): {
  id: string;
  questionId: string;
  title: string;
} {
  const s = stamp(info);
  const key = `e2e-back-${s}`;
  const title = `Way back ${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title,
    body: "Minted by board-way-back.spec.ts.",
  }) as { node_id: string };
  const asked = workWrite("hylla_question_ask", {
    card_id: key,
    author: ORCH,
    title: `Ship ${s}?`,
    body: "Asked by board-way-back.spec.ts.",
  }) as { node_id: string };
  return { id: card.node_id, questionId: asked.node_id, title };
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const file = info.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await info.attach(name, { path: file, contentType: "image/png" });
}

async function openShell(
  page: Page,
  store: SeededStore | null = null,
): Promise<Locator> {
  await installTauriShellBridge(
    page,
    BACKEND,
    { ...KANBAN_ROUTES, ...GRAPH_ROUTES },
    store,
  );
  await page.goto(FIRST_SCREEN);
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  // The saved layout lands a moment after the page: it may fold the sidebar
  // after a first look found it open.
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  await expect(async () => {
    if (await unfold.isVisible()) await unfold.click();
    await expect(rail(hylla)).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 20_000 });
  return hylla;
}

function rail(hylla: Locator): Locator {
  return hylla.getByRole("toolbar", { name: "Hylla panels" });
}
const sideBoard = (page: Page) =>
  page.locator('aside [data-feature-surface="kanban"]');

async function boardInSidebar(page: Page, hylla: Locator): Promise<Locator> {
  if (!(await sideBoard(page).isVisible()))
    await rail(hylla).getByRole("button", { name: "Board" }).click();
  const side = sideBoard(page);
  await expect(side.getByTestId("kanban-board")).toBeVisible({
    timeout: 60_000,
  });
  return side;
}

async function openCard(scope: Locator, id: string): Promise<Locator> {
  const opener = await boardTile(scope, id, { firstRead: 60_000 });
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = scope.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", id);
  return detail;
}

test("a card bar holds one ⋯ at the right, narrow or wide (DL-610 item 1)", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const { id, title } = mint(info);
  const hylla = await openShell(page);
  const side = await boardInSidebar(page, hylla);
  const detail = await openCard(side, id);
  const bar = detail.getByTestId("kanban-card-bar");
  const actions = bar.getByRole("button", { name: "Card actions" });
  await expect(actions).toBeVisible();
  for (const name of ["Move", "Archive…", "Delete…", "Actions"])
    await expect(
      bar.getByRole("button", { name, exact: true }),
      `${name} waits behind the ⋯`,
    ).toHaveCount(0);
  // At the right of the title's row: its right edge at the bar's, its middle
  // on the back arrow's line.
  const placed = await bar.evaluate((b) => {
    const r = b.getBoundingClientRect();
    const a = b.querySelector('[aria-label="Card actions"]');
    const back = b.querySelector('[data-testid="kanban-card-back"]');
    if (!a || !back) return null;
    const ar = a.getBoundingClientRect();
    const br = back.getBoundingClientRect();
    return {
      gapRight: Math.round(r.right - ar.right),
      sameRow: Math.abs(ar.top + ar.height / 2 - (br.top + br.height / 2)) < 2,
    };
  });
  expect(placed?.sameRow, "on the title's row").toBe(true);
  expect(placed?.gapRight ?? 99).toBeLessThanOrEqual(20);
  await shot(page, info, "way-back-1-narrow-one-more");

  await actions.click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  const items = (await menu.getByRole("menuitem").allTextContents()).map((t) =>
    t.trim(),
  );
  // Attach sits behind the same ⋯: a card is put under another from the
  // screen (DL-665 item 1), and the ⋯ is where every card action lives.
  expect(items.map((t) => t.replace(/ to .*$/, ""))).toEqual([
    "Move left",
    "Move right",
    "Move to…",
    "Pin",
    "Put under a card…",
    "Archive…",
    "Delete…",
  ]);
  await shot(page, info, "way-back-2-actions-menu");
  await menu.getByRole("menuitem", { name: "Archive…" }).click();
  const ask = page.getByRole("alertdialog", { name: `Archive “${title}”?` });
  await expect(ask).toBeVisible();
  await ask.getByRole("button", { name: "Cancel" }).click();
  await expect(ask).toBeHidden();
  await expect(actions).toBeFocused();

  // Beside the tabs in a wide window: the same one ⋯, and nothing named.
  await page.setViewportSize({ width: 1920, height: 900 });
  await side.getByRole("button", { name: "Expand board" }).click();
  const main = page.locator('[data-main-view="board"]');
  const wide = main.getByTestId("kanban-card-bar");
  await expect(wide).toBeVisible();
  await expect(
    wide.getByRole("button", { name: "Card actions" }),
  ).toBeVisible();
  for (const name of ["Move", "Archive…", "Delete…", "Actions"])
    await expect(wide.getByRole("button", { name, exact: true })).toHaveCount(
      0,
    );
  await shot(page, info, "way-back-3-wide-one-more");
  await moveViewToSidebar(page, main, "board");
  expect(errors, errors.join("\n")).toHaveLength(0);
});

test("the rail's Board item closes an open card and shows the board's top; pressed again it folds the sidebar", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const { id } = mint(info);
  const hylla = await openShell(page);
  const side = await boardInSidebar(page, hylla);
  await openCard(side, id);
  await rail(hylla).getByRole("button", { name: "Board" }).click();
  await expect(side.getByTestId("kanban-card-detail")).toHaveCount(0);
  await expect(
    side.getByRole("heading", { name: "Board", level: 1 }),
  ).toBeInViewport();
  await expect(hylla).not.toHaveAttribute("data-folded", "true");
  await shot(page, info, "way-back-4-rail-home");
  // Home already: the press does what it does on every item.
  await rail(hylla).getByRole("button", { name: "Board" }).click();
  await expect(hylla).toHaveAttribute("data-folded", "true");
  // And unfolded again, it is the Board it was, not the rail's first view.
  await hylla.getByRole("button", { name: "Show Hylla" }).click();
  await expect(side.getByTestId("kanban-board")).toBeVisible();
  expect(errors, errors.join("\n")).toHaveLength(0);
});

/**
 * Puts a question's row in the bell, handed to the bell's own store as a
 * notice sends it: the browser build has no OS notices to carry one
 * (`bell-place.spec.ts`).
 */
async function bellRow(
  page: Page,
  questionId: string,
  title: string,
): Promise<void> {
  await page.evaluate(
    async ([q, t]) => {
      const { useAgentStore } = (await import(
        "/src/modules/agents/store/agentStore.ts" as string
      )) as {
        useAgentStore: {
          getState: () => { pushNotification: (n: unknown) => void };
        };
      };
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "e2e-orchestrator",
        kind: "question",
        tabId: 0,
        leafId: 0,
        title: t,
        questionId: q,
      });
    },
    [questionId, title] as const,
  );
}

const bell = (page: Page) =>
  page.getByRole("button", { name: /^Agent notifications/ });

async function onGraph(hylla: Locator): Promise<Locator> {
  const graphItem = rail(hylla).getByRole("button", { name: "Graph" });
  if ((await graphItem.getAttribute("aria-pressed")) !== "true")
    await graphItem.click();
  await expect(graphItem).toHaveAttribute("aria-pressed", "true");
  return graphItem;
}

test("‹ on a card a bell row opened goes back to the view the person was on, focus on the bell", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const { id, questionId, title } = mint(info);
  const hylla = await openShell(page);
  const graphItem = await onGraph(hylla);
  await bellRow(page, questionId, title);
  await bell(page).click();
  await page
    .getByRole("dialog")
    .getByRole("button", { name: /Way back/ })
    .click();
  const detail = sideBoard(page).getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", id, {
    timeout: 60_000,
  });
  await shot(page, info, "way-back-5-from-bell");
  await detail.getByTestId("kanban-card-back").click();
  await expect(graphItem).toHaveAttribute("aria-pressed", "true");
  await expect(sideBoard(page)).toHaveCount(0);
  // Focus goes back to what opened the row's list, never the page's body:
  // in WebKit too, where a click focuses no button and the list itself
  // holds focus as it closes.
  await expect(bell(page)).toBeFocused();
  await shot(page, info, "way-back-6-back-to-graph");
  expect(errors, errors.join("\n")).toHaveLength(0);
});

test("by keyboard, ‹ on a card a bell row opened puts focus on the bell with its ring shown", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const { id, questionId, title } = mint(info);
  const hylla = await openShell(page);
  await onGraph(hylla);
  await bellRow(page, questionId, title);
  await bell(page).focus();
  await page.keyboard.press("Enter");
  const row = page
    .getByRole("dialog")
    .getByRole("button", { name: /Way back/ });
  await row.focus();
  await page.keyboard.press("Enter");
  const detail = sideBoard(page).getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", id, {
    timeout: 60_000,
  });
  await detail.getByTestId("kanban-card-back").focus();
  await page.keyboard.press("Enter");
  await expect(sideBoard(page)).toHaveCount(0);
  await expect(bell(page)).toBeFocused();
  // Rule Zero: focus put back after keys is SEEN, a ring round the bell. It
  // fades in, so it is read once the bell's transitions are done.
  await transitionsDone(page);
  const ring = await bell(page).evaluate((b) => ({
    visible: b.matches(":focus-visible"),
    shadow: getComputedStyle(b).boxShadow,
  }));
  expect(ring.visible, "the bell matches :focus-visible").toBe(true);
  // A ring is a shadow layer with no offset and no blur, spread past 0: the
  // zero-width layers drawn on every button are no ring.
  const spreads = [
    ...ring.shadow.matchAll(/0px 0px 0px (\d+(?:\.\d+)?)px/g),
  ].map((m) => Number(m[1]));
  expect(
    Math.max(0, ...spreads),
    `the bell draws its focus ring (${ring.shadow})`,
  ).toBeGreaterThanOrEqual(2);
  await shot(page, info, "way-back-6b-bell-ring-by-keys");
  expect(errors, errors.join("\n")).toHaveLength(0);
});

test("keys that move focus on a card a bell row opened keep it there when the card's thread lands", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const { id, questionId, title } = mint(info);
  const hylla = await openShell(page);
  await onGraph(hylla);
  // The card's own read, which brings its thread, held back a while: the
  // card shows from the board's light list first, as on a slow machine.
  let release: () => void = () => {};
  const held = new Promise<void>((r) => {
    release = r;
  });
  await page.route(/\/kanban_card\?/, async (route) => {
    await held;
    await route.fallback();
  });
  await bellRow(page, questionId, title);
  await bell(page).focus();
  await page.keyboard.press("Enter");
  const row = page
    .getByRole("dialog")
    .getByRole("button", { name: /Way back/ });
  await row.focus();
  await page.keyboard.press("Enter");
  const detail = sideBoard(page).getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", id, {
    timeout: 60_000,
  });
  // Precondition: the thread is not here yet.
  await expect(
    detail.locator(`[data-question-id="${questionId}"]`),
  ).toHaveCount(0);
  const back = detail.getByTestId("kanban-card-back");
  await back.focus();
  // The thread lands: the question it names is drawn, and focus stays on ‹.
  const landed = page.waitForResponse(/\/kanban_card\?/);
  release();
  await landed;
  await expect(
    detail.locator(`[data-question-id="${questionId}"]`),
  ).toHaveCount(1);
  await transitionsDone(page);
  await expect(back).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(sideBoard(page)).toHaveCount(0);
  await expect(bell(page)).toBeFocused();
  expect(errors, errors.join("\n")).toHaveLength(0);
});

test("a relaunch opens on the Welcome tab and the Hylla sidebar's Board, as they were left", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  // The spaces store as a new desktop has it: empty, with every write the
  // app makes to it kept for the next launch.
  const hylla = await openShell(page, { store: "spaces", entries: [] });
  await boardInSidebar(page, hylla);
  const tabs = page.getByRole("group", { name: "Open tabs" });
  const welcome = tabs.getByRole("button", { name: "Welcome", exact: true });
  // Away and back, so the tabs are saved with Welcome the one on show.
  await tabs.getByRole("button", { name: "shell", exact: true }).click();
  await welcome.click();
  await expect(welcome).toHaveAttribute("aria-pressed", "true");
  // Tabs save three seconds behind the last change.
  const saved = async () => {
    const last = new Map<string, unknown>();
    for (const w of await seededStoreWrites(page)) last.set(w.key, w.value);
    return last;
  };
  await expect
    .poll(
      async () => {
        const state = (await saved()).get("state:default") as
          | { tabs: Array<{ kind: string }>; activeTabIndex: number }
          | undefined;
        return state === undefined
          ? null
          : (state.tabs[state.activeTabIndex]?.kind ?? null);
      },
      { message: "the tab saved as the one on show", timeout: 15_000 },
    )
    .toBe("home");

  // The next launch, from what this one saved; the layout row rides in the
  // same browser profile.
  const relaunched = await page.context().newPage();
  const again = await openShell(relaunched, {
    store: "spaces",
    entries: [...(await saved())],
  });
  await expect(
    relaunched
      .getByRole("group", { name: "Open tabs" })
      .getByRole("button", { name: "Welcome", exact: true }),
  ).toHaveAttribute("aria-pressed", "true", { timeout: 30_000 });
  await expect(sideBoard(relaunched).getByTestId("kanban-board")).toBeVisible({
    timeout: 60_000,
  });
  await expect(
    rail(again).getByRole("button", { name: "Board" }),
  ).toHaveAttribute("aria-pressed", "true");
  await shot(relaunched, info, "way-back-7-after-relaunch");
  expect(errors, errors.join("\n")).toHaveLength(0);
});
