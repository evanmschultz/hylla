import { BACKEND_URL } from "./backend";
import { ownStamp, showOnlyColumn } from "./board-own-column";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

/**
 * A finger moves a card by a long press, then a drag (DL-531 item 2), on the
 * real devserver: real touch input through the browser's own input pipeline
 * (Chromium's `Input.dispatchTouchEvent`), never a synthetic DOM event. A
 * press that moves before it is long scrolls instead, and moves nothing.
 *
 * Chromium's touch is not the phone's WKWebView: the simulator run is the
 * phone's own proof. This one runs on every push.
 */
test.use({ hasTouch: true });

async function shown(page: Page, column: string): Promise<string[]> {
  return page
    .locator(`section[data-column="${column}"] [data-board-card-id]`)
    .evaluateAll((els) =>
      els.map((e) => e.getAttribute("data-board-card-id") ?? ""),
    );
}

async function centre(
  page: Page,
  id: string,
): Promise<{ x: number; y: number }> {
  const box = await page.locator(`[data-board-card-id="${id}"]`).boundingBox();
  if (box === null) throw new Error(`card ${id} is not drawn`);
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

test.describe("moving a card by touch", () => {
  test("a long press lifts a card and a drag puts it where the finger lets go", async ({
    page,
    browserName,
  }, testInfo) => {
    // The fixture, not the project's `use`: a device sets the engine through
    // `defaultBrowserType`, which leaves `use.browserName` unset.
    test.skip(browserName !== "chromium", "real touch input is Chromium's CDP");
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const stamp = ownStamp(testInfo);
    const home = `e2e-touch-${stamp}`.toLowerCase();
    const added = await page.request.post(`${BACKEND_URL}/board_column`, {
      // Labelled with its own id, so the Column filter names it exactly.
      data: { op: "add", name: home, label: home },
    });
    expect(added.ok(), `add ${home}: ${added.status()}`).toBe(true);
    const ids: string[] = [];
    for (const name of ["a", "b", "c"]) {
      const made = await page.request.post(`${BACKEND_URL}/card_create`, {
        data: {
          key: `e2e-touch-${name}-${stamp}`,
          title: `Touch ${name} ${stamp}`,
          body: "",
          column: home,
          to: ["orchestrator"],
        },
      });
      expect(made.ok(), `create ${name}: ${await made.text()}`).toBe(true);
      ids.push(((await made.json()) as { node_id: string }).node_id);
    }
    const [a, b, c] = ids;
    const cdp = await page.context().newCDPSession(page);
    const touch = (
      type: "touchStart" | "touchMove" | "touchEnd",
      at?: { x: number; y: number },
    ) =>
      cdp.send("Input.dispatchTouchEvent", {
        type,
        touchPoints: at === undefined ? [] : [{ x: at.x, y: at.y }],
      });

    try {
      await page.goto("/kanban.html");
      await expect.poll(() => shown(page, home)).toEqual([c, b, a]);
      await showOnlyColumn(page, home);
      await page
        .locator(`section[data-column="${home}"]`)
        .scrollIntoViewIfNeeded();

      // A quick swipe from c is a scroll: nothing moves.
      const from = await centre(page, c);
      await touch("touchStart", from);
      await touch("touchMove", { x: from.x, y: from.y + 40 });
      await touch("touchEnd");
      await page.waitForTimeout(800);
      expect(await shown(page, home)).toEqual([c, b, a]);

      // Held still past the long press, c lifts; let go below a, it lands there.
      const start = await centre(page, c);
      const below = await centre(page, a);
      await touch("touchStart", start);
      await page.waitForTimeout(700);
      await expect(page.locator("[data-drag-ghost]")).toBeVisible();
      const target = { x: below.x, y: below.y + 30 };
      for (let i = 1; i <= 10; i += 1) {
        await touch("touchMove", {
          x: start.x + ((target.x - start.x) * i) / 10,
          y: start.y + ((target.y - start.y) * i) / 10,
        });
      }
      // The lifted card's title stays inside the board, even at its edge.
      const ghost = await page.locator("[data-drag-ghost]").boundingBox();
      const board = await page.locator("[data-board-page]").boundingBox();
      expect(ghost, "the ghost is drawn").not.toBeNull();
      expect(board, "the board is drawn").not.toBeNull();
      if (ghost === null || board === null) return;
      expect(ghost.x).toBeGreaterThanOrEqual(board.x);
      expect(ghost.x + ghost.width).toBeLessThanOrEqual(board.x + board.width);
      expect(ghost.y).toBeGreaterThanOrEqual(board.y);
      expect(ghost.y + ghost.height).toBeLessThanOrEqual(
        board.y + board.height,
      );
      await page.screenshot({
        path: testInfo.outputPath(
          `board-touch-drag-${testInfo.project.name}.png`,
        ),
      });
      await touch("touchEnd");
      await expect(page.locator("[data-drag-ghost]")).toHaveCount(0);
      await expect
        .poll(() => shown(page, home), { message: "c went below a" })
        .toEqual([b, a, c]);
      await expect(page.getByTestId("kanban-notice")).toContainText(
        `Moved “Touch c ${stamp}”`,
      );
      // The drag opened nothing: the board, and the card on it, still show.
      await expect(page.locator(`[data-board-card-id="${c}"]`)).toBeVisible();
      expect(errors, errors.join("\n")).toHaveLength(0);
    } finally {
      await page.evaluate(
        async ({ backend, ids, home }) => {
          const clientModule = "/src/lib/hylla/client.ts";
          const mod = await import(clientModule);
          const client = mod.createHyllaClient({
            transport: { kind: "http", baseUrl: backend },
          });
          type Card = {
            id: string;
            version: string;
            comments: { id: string }[];
          };
          const board = await client.kanbanBoard();
          for (const id of ids) {
            const card = (board.free_cards as Card[]).find((x) => x.id === id);
            if (!card) continue;
            await client.kanbanCardDelete(
              id,
              card.version,
              card.comments.map((x) => x.id),
            );
          }
          await client.boardColumnChange({ op: "remove", name: home });
        },
        { backend: BACKEND_URL, ids, home },
      );
    }
  });
});
