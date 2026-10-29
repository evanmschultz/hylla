import { BACKEND_URL, backendRoute } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { openPinnedBox } from "./card-box";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";

/**
 * A card open on a small phone when the board stops loading, against the LIVE
 * devserver (HYLLA.md §9). The notices that the board and its workflow runs
 * cannot be read are said inside the card's scrolling part: drawn above the
 * card, they took the room the card needs, and on an iPhone SE pushed the
 * reply box off the bottom of the screen, where the page clips it and nothing
 * scrolls it back.
 *
 * Runs in Chromium and in WebKit, the engine the phone renders with, at an
 * SE's screen and at the room Safari's bars leave on one.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one long card per
 * viewport size keyed `e2e-long-<device>-<width>x<height>`. This spec only
 * reads it and never answers, as `board-long-question.spec.ts` does.
 */

const HEADLINE = "Which way should long board questions be shown?";

/** An iPhone SE's screen, and what Safari's bars leave of it, in points. */
const ROOMS = [
  { name: "screen", height: 667 },
  { name: "safari", height: 568 },
] as const;

async function longCardId(page: Page, testInfo: TestInfo): Promise<string> {
  const viewport = testInfo.project.use.viewport;
  if (viewport == null) throw new Error("the project declares no viewport");
  const size = `${viewport.width}x${viewport.height}`;
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const board = (await res.json()) as { free_cards: { id: string }[] };
  const card = board.free_cards.find(
    (c) => c.id.includes("/e2e-long-") && c.id.endsWith(`-${size}`),
  );
  if (card === undefined)
    throw new Error(
      `no long card seeded for ${size}; the devserver runs without --seed-board`,
    );
  // A draft left by another test grows the box this spec measures.
  await clearCardDrafts(page.request, card.id);
  return card.id;
}

test.describe("board read fails with a card open (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  for (const room of ROOMS) {
    test(`the notices scroll with the card and its reply box stays on screen: ${room.name}`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !["mobile-375x667", "webkit-375x667"].includes(testInfo.project.name),
        "the small-phone case, once per engine",
      );
      const cardId = await longCardId(page, testInfo);
      await page.setViewportSize({ width: 375, height: room.height });
      // The backend goes away on cue, as a stopped server does.
      let offline = false;
      await page.route(backendRoute(), (route) =>
        offline ? route.abort() : route.fallback(),
      );

      await page.goto("/kanban.html");
      const opener = page.locator(`[data-board-card-id="${cardId}"]`);
      await expect(opener).toBeVisible({ timeout: 30_000 });
      await opener.click();
      const detail = page.getByTestId("kanban-card-detail");
      const body = detail.getByTestId("kanban-card-body");
      // A card opens with its reply folded; the person opens it to answer.
      await openPinnedBox(detail);
      const box = detail.getByRole("textbox", {
        name: `Your reply to: ${HEADLINE}`,
      });
      await expect(box).toBeInViewport({ ratio: 1 });
      const threadBefore = await body.evaluate((el) => el.clientHeight);

      offline = true;
      const said = (title: string) =>
        page.locator('[role="alert"][data-tone="error"]').filter({
          hasText: title,
        });
      await expect(said("Board unavailable")).toBeVisible({ timeout: 30_000 });
      await expect(said("Workflow feed unavailable")).toBeVisible();
      await page.screenshot({
        path: testInfo.outputPath(
          `card-load-error-${room.name}-${testInfo.project.name}.png`,
        ),
      });

      // The thread keeps the room it had, and the card, reply box and all,
      // stays inside the screen.
      expect(
        await body.evaluate((el) => el.clientHeight),
        `the thread kept its room (was ${threadBefore}px)`,
      ).toBeGreaterThanOrEqual(threadBefore - 1);
      const placed = await detail.boundingBox();
      if (placed === null) throw new Error("the card is not laid out");
      expect(
        placed.y + placed.height,
        "the card's bottom edge is on screen",
      ).toBeLessThanOrEqual(room.height + 1);
      await expect(box).toBeInViewport({ ratio: 1 });
      await expect(
        detail.getByRole("button", { name: "Send reply" }),
      ).toBeInViewport({ ratio: 1 });

      // Every notice is in the card's scrolling part; none above the card.
      const board = page.getByTestId("kanban-card-load-error");
      await expect(board).toBeVisible();
      await expect(page.getByTestId("kanban-card-feed-error")).toBeVisible();
      await expect(page.getByTestId("kanban-error")).toHaveCount(0);
      await expect(page.getByTestId("kanban-feed-error")).toHaveCount(0);
      expect(
        await page
          .locator('[role="alert"]')
          .evaluateAll((alerts) =>
            alerts.every(
              (a) => a.closest('[data-testid="kanban-card-body"]') !== null,
            ),
          ),
        "every alert sits in the card's scrolling part",
      ).toBe(true);

      // The notice is reached by scrolling the thread to its top.
      await body.evaluate((el) => {
        el.scrollTop = 0;
      });
      await expect(board).toBeInViewport();
    });
  }
});
