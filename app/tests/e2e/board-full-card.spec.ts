import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { moveViewToSidebar } from "./view-dock";
import { workWrite, workWrites } from "./work-writes";

/**
 * AN OPEN CARD FILLS THE BOARD'S PLACE UNDER ONE BAR (DL-583, DL-605,
 * DL-607), against the live devserver and Hylla's own backend: the cards are
 * made by the product's CLI, read through the real board routes, and the
 * page is the app. The same promises `KanbanPage.fullcard.test.tsx` holds at
 * Tauri's IPC boundary, here with nothing standing in for Hylla.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const ORCH = "e2e-orchestrator";

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "the board beside the tabs: the 1280x800 projects run it",
);
test.describe.configure({ mode: "serial" });

function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/**
 * Two cards: Alpha with two comments and a question already replied to, and
 * Beta, only a question asked of it in the card's words, which keeps its own
 * heading: only a question the card itself raised is drawn without one.
 */
function mint(info: TestInfo) {
  const s = stamp(info);
  const alphaKey = `e2e-full-a-${s}`;
  const betaKey = `e2e-full-b-${s}`;
  const alphaTitle = `Alpha ${s} with a long title that runs past one line in a narrow place`;
  const betaTitle = `Beta ${s} asks one thing`;
  const alpha = workWrite("hylla_card_create", {
    card_id: alphaKey,
    author: ORCH,
    column: "backlog",
    title: alphaTitle,
    body: "Alpha's own words.",
  }) as { node_id: string };
  const asked = workWrite("hylla_question_ask", {
    card_id: alphaKey,
    author: ORCH,
    title: `Ship ${s}?`,
    body: `Ship ${s}?`,
  }) as { node_id: string };
  workWrite("hylla_question_answer", {
    question_id: asked.node_id,
    author: "e2e-developer",
    body: "Yes.",
  });
  for (const [agentId, body] of [
    [`e2e-builder-${s}`, "First comment."],
    [`e2e-reviewer-${s}`, "Second comment."],
  ] as const)
    workWrites(
      [["hylla_card_comment", { card_id: alphaKey, agent_id: agentId, body }]],
      {
        cardKey: alphaKey,
        agentId,
      },
    );
  const beta = workWrite("hylla_card_create", {
    card_id: betaKey,
    author: ORCH,
    column: "backlog",
    title: betaTitle,
    // Its question in its own words, as an agent often asks one.
    body: betaTitle,
  }) as { node_id: string };
  workWrite("hylla_question_ask", {
    card_id: betaKey,
    author: ORCH,
    title: betaTitle,
    body: betaTitle,
  });
  return {
    alpha: { id: alpha.node_id, title: alphaTitle },
    beta: { id: beta.node_id, title: betaTitle },
  };
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const file = info.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await info.attach(name, { path: file, contentType: "image/png" });
}

/** The board beside the tabs, its first screen, in a wide window. */
async function boardInMain(page: Page): Promise<Locator> {
  await page.setViewportSize({ width: 1920, height: 900 });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.goto(FIRST_SCREEN);
  await page.getByRole("button", { name: "Command palette" }).click();
  await page.getByPlaceholder("Type a command").fill("Open the board");
  await page
    .getByRole("option", { name: "Open the board", exact: true })
    .click();
  const board = page.locator(
    '[data-main-view="board"] [data-feature-surface="kanban"]',
  );
  await expect(board.getByTestId("kanban-board")).toBeVisible({
    timeout: 60_000,
  });
  return board;
}

async function open(board: Locator, id: string): Promise<Locator> {
  const opener = await boardTile(board, id, { firstRead: 60_000 });
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const card = board.getByTestId("kanban-card-detail");
  await expect(card).toHaveAttribute("data-card-id", id);
  return card;
}

function layout(card: Locator) {
  return card.evaluate((c) => {
    const head = c.querySelector('[data-slot="card-header"]');
    const details = c.querySelector('[data-testid="kanban-card-details"]');
    const comments = [...c.querySelectorAll("h3")].find((h) =>
      h.textContent?.startsWith("Comments"),
    );
    const dock = c.querySelector("[data-card-dock]");
    if (!head || !details || !comments || !dock) return null;
    return {
      gap: Math.round(
        details.getBoundingClientRect().top -
          head.getBoundingClientRect().bottom,
      ),
      commentsBelow:
        comments.getBoundingClientRect().top >
        details.getBoundingClientRect().bottom,
      dockAtFoot: Math.round(
        c.getBoundingClientRect().bottom - dock.getBoundingClientRect().bottom,
      ),
    };
  });
}

/** Hold only this card's real whole-thread reply, not the light board list. */
async function holdWholeCard(page: Page, id: string) {
  let release!: () => void;
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  let received = false;
  await page.route(
    (url) =>
      url.origin === `http://${BACKEND}` &&
      url.pathname === "/kanban_card" &&
      url.searchParams.get("card_id") === id,
    async (route) => {
      const response = await route.fetch();
      expect(response.ok()).toBe(true);
      received = true;
      await released;
      await route.fulfill({ response });
    },
  );
  return { received: () => received, release };
}

const folds = (card: Locator) =>
  Promise.all(
    ["kanban-card-head-toggle", "composer-fold"].map((id) =>
      card.getByTestId(id).getAttribute("aria-expanded"),
    ),
  );

test("the open card fills the board's place under one bar, with nothing open", async ({
  page,
}, info) => {
  test.setTimeout(150_000);
  const errors = collectBrowserErrors(page);
  const { alpha, beta } = mint(info);
  const board = await boardInMain(page);
  const held = await holdWholeCard(page, alpha.id);
  try {
    const card = await open(board, alpha.id);
    await expect.poll(held.received).toBe(true);
    await expect(card.locator('[data-slot="card-header"]')).toBeVisible();
    await expect(card.getByTestId("kanban-card-details")).toBeAttached();
    await expect(card.locator("[data-card-dock]")).toBeVisible();
    await expect(card.getByTestId("kanban-thread-loading")).toBeVisible();
    await expect(
      card.getByRole("heading", { name: "Comments (2)", exact: true }),
    ).toHaveCount(0);
    expect(
      await layout(card),
      "the shell alone has no Comments geometry",
    ).toBeNull();

    // No box, border or padding round it, and none on the page around it.
    const frame = await card.evaluate((c) => {
      const s = getComputedStyle(c);
      const page = c.closest<HTMLElement>("[data-board-page]");
      const p = page === null ? null : getComputedStyle(page);
      return {
        border: s.borderTopWidth,
        radius: s.borderTopLeftRadius,
        pagePadding: p?.paddingTop ?? null,
        pageGap: p?.rowGap ?? null,
      };
    });
    expect(frame).toEqual({
      border: "0px",
      radius: "0px",
      pagePadding: "0px",
      pageGap: "normal",
    });
    await expect(board.getByText("Back to board")).toHaveCount(0);
    // One ⋯ for the card's actions, named for a screen reader only (DL-610).
    await expect(
      board.getByRole("button", { name: "Card actions", exact: true }),
    ).toHaveCount(1);
    await expect(board.getByText("Card actions")).toHaveCount(0);
    await expect(
      board.getByRole("heading", { name: "Board", level: 1 }),
    ).toBeHidden();

    // One bar: back, the title, the view's own controls, then the card's.
    const bar = card.getByTestId("kanban-card-bar");
    const order = await bar.evaluate((b) =>
      [...b.querySelectorAll("button, h2")]
        .filter((x) => x.getClientRects().length > 0)
        .map((x) =>
          x.tagName === "H2"
            ? "title"
            : // Its words as drawn: each action lays out its busy words too,
              // unseen.
              (x.getAttribute("aria-label") ??
              (x as HTMLElement).innerText.trim()),
        ),
    );
    expect(order[0]).toBe("Back");
    expect(order[1]).toBe("title");
    expect(order.at(-1)).toBe("Card actions");
    for (const named of ["Move", "Archive…", "Delete…", "Actions"])
      expect(order).not.toContain(named);
    await expect(bar.locator("[data-fold-arrow]")).toHaveCount(0);
    // The ⋯ at the bar's right edge, on the title's row.
    const placed = await bar.evaluate((b) => {
      const r = b.getBoundingClientRect();
      const more = b.querySelector('[aria-label="Card actions"]');
      const back = b.querySelector('[data-testid="kanban-card-back"]');
      if (more === null || back === null) return null;
      const m = more.getBoundingClientRect();
      const k = back.getBoundingClientRect();
      return {
        gapRight: Math.round(r.right - m.right),
        sameRow: Math.abs(m.top + m.height / 2 - (k.top + k.height / 2)) < 2,
      };
    });
    expect(placed?.sameRow, "the ⋯ on the title's row").toBe(true);
    expect(placed?.gapRight ?? 99).toBeLessThanOrEqual(1);

    // A light card has its frame, but not the thread the geometry needs.
    const ready = expect(
      card.getByRole("heading", { name: "Comments (2)", exact: true }),
    ).toBeVisible();
    held.release();
    await ready;

    // Details touch the header (DL-610 item 2); Comments come below them, and
    // every section folds (item 3); the reply box sits at the card's foot.
    const laid = await layout(card);
    expect(laid).toEqual({ gap: 0, commentsBelow: true, dockAtFoot: 0 });
    const hideComments = card.getByRole("button", {
      name: "Hide comments",
      exact: true,
    });
    // It opens on its last comment, the one before folded (DL-613).
    await expect(card.getByText("Second comment.")).toBeVisible();
    await expect(card.getByText("First comment.")).toBeHidden();
    await hideComments.click();
    await expect(card.getByText("Second comment.")).toBeHidden();
    await card
      .getByRole("button", { name: "Show comments", exact: true })
      .click();
    await expect(card.getByText("Second comment.")).toBeVisible();

    // The title is one line, cut, until pressed.
    const toggle = card.getByTestId("kanban-card-head-toggle");
    // One line of text: its words' own boxes all on one line, cut with an
    // ellipsis; pressed, as many lines as the words take.
    const lines = () =>
      toggle.evaluate((t) => {
        const range = document.createRange();
        range.selectNodeContents(t);
        const tops = new Set(
          [...range.getClientRects()].map((r) => Math.round(r.top)),
        );
        return { lines: tops.size, cut: getComputedStyle(t).textOverflow };
      });
    expect(await folds(card)).toEqual(["false", "false"]);
    expect(await lines()).toEqual({ lines: 1, cut: "ellipsis" });
    await shot(page, info, "full-1-alpha-open");
    // Narrow enough that the long title takes more than one line once whole.
    await page.setViewportSize({ width: 1280, height: 900 });
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect((await lines()).lines).toBeGreaterThan(1);
    await shot(page, info, "full-2-alpha-title-whole");

    // Comments (n) counts comments alone.
    await expect(
      card.getByRole("heading", { name: "Comments (2)" }),
    ).toBeVisible();

    // Opened again, after another card or straight back, all folded again.
    await card.getByTestId("composer-fold").click();
    await card.getByTestId("kanban-card-back").click();
    let next = await open(board, beta.id);
    // A card only of a question shows no Comments heading, and its question once.
    await expect(next.getByRole("heading", { name: /^Comments/ })).toHaveCount(
      0,
    );
    await expect(next.locator("[data-question-id]")).toHaveCount(1);
    expect(await folds(next)).toEqual(["false", "false"]);
    await shot(page, info, "full-3-beta-question-only");
    await next.getByTestId("kanban-card-back").click();
    next = await open(board, alpha.id);
    expect(await folds(next), "after another card").toEqual(["false", "false"]);
    await next.getByTestId("composer-fold").click();
    await next.getByTestId("kanban-card-back").click();
    next = await open(board, alpha.id);
    expect(await folds(next), "straight back").toEqual(["false", "false"]);

    // No debug footer.
    await next.getByTestId("kanban-card-back").click();
    await expect(board.getByTestId("kanban-footer")).toHaveCount(0);
    await expect(board.getByText(/events: \d/)).toHaveCount(0);
    await moveViewToSidebar(
      page,
      page.locator('[data-main-view="board"]'),
      "board",
    );
    expect(errors, errors.join("\n")).toHaveLength(0);
  } finally {
    held.release();
  }
});
