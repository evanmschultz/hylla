import { BACKEND_URL } from "./backend";
import { ownStamp, showOnlyColumn } from "./board-own-column";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

/**
 * The board follows activity (DL-616 item 1, DL-619 items 2-3), on the real
 * devserver and the real stores, seen on screen: a card the person drags
 * keeps its place only until something new happens on it, and pinned cards
 * sit on top, the latest activity first among them.
 *
 * The board is shared with every other spec, so this one works in a column
 * of its own, shows only that one, and takes its cards and the column away
 * again.
 */

/** The ids of the cards in `column` on screen, top first. */
async function shown(page: Page, column: string): Promise<string[]> {
  return page
    .locator(`section[data-column="${column}"] [data-board-card-id]`)
    .evaluateAll((els) =>
      els.map((e) => e.getAttribute("data-board-card-id") ?? ""),
    );
}

/**
 * The lines card `id`'s history holds for a move within its column, and how
 * many of its thread's entries are such a line (none: a move is history), as
 * the desktop sends them: read off the wire, not through the app's client,
 * which would move such a line out of the thread itself.
 */
async function movedLines(
  page: Page,
  id: string,
): Promise<{ history: string[]; inThread: number }> {
  const read = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(read.ok(), `board read: ${read.status()}`).toBe(true);
  type Line = { body: string; change?: { action: string } | null };
  type Card = { id: string; comments: Line[]; history?: Line[] };
  const board = (await read.json()) as { free_cards: Card[] };
  const card = board.free_cards.find((c) => c.id === id);
  const reordered = (lines: Line[]) =>
    lines.filter((c) => c.change?.action === "reordered");
  return {
    history: reordered(card?.history ?? []).map((c) => c.body),
    inThread: reordered(card?.comments ?? []).length,
  };
}

type Step =
  | { op: "comment"; id: string; key: string; text: string }
  | { op: "pin"; id: string }
  | { op: "clean"; ids: string[]; column: string };

/** One step through the app's own client on its HTTP arm, in the page. */
async function run(page: Page, step: Step): Promise<void> {
  await page.evaluate(
    async ({ backend, step }) => {
      const clientModule = "/src/lib/hylla/client.ts";
      const mod = await import(clientModule);
      const client = mod.createHyllaClient({
        transport: { kind: "http", baseUrl: backend },
      });
      type Card = { id: string; version: string; comments: { id: string }[] };
      const card = async (id: string): Promise<Card | undefined> =>
        ((await client.kanbanBoard()).free_cards as Card[]).find(
          (c) => c.id === id,
        );
      switch (step.op) {
        case "comment":
          await client.kanbanCardComment(
            step.id,
            step.key,
            step.text,
            ["orchestrator"],
            [],
          );
          return;
        case "pin": {
          const now = await card(step.id);
          if (!now) throw new Error(`no card ${step.id}`);
          await client.kanbanCardPin(step.id, now.version, true);
          return;
        }
        case "clean":
          for (const id of step.ids) {
            const now = await card(id);
            if (!now) continue;
            await client.kanbanCardDelete(
              id,
              now.version,
              now.comments.map((c) => c.id),
            );
          }
          await client.boardColumnChange({ op: "remove", name: step.column });
      }
    },
    { backend: BACKEND_URL, step },
  );
}

test.describe("what a move says", () => {
  // Found by the entropy pass on the real app: the notice after a move ran
  // a long unbroken title past the board's edge.
  test("a move of a card with a long unbroken title says so inside the board", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const stamp = ownStamp(testInfo);
    const home = `e2e-longtitle-${stamp}`.toLowerCase();
    const added = await page.request.post(`${BACKEND_URL}/board_column`, {
      // Labelled with its own id, so the Column filter names it exactly.
      data: { op: "add", name: home, label: home },
    });
    expect(added.ok(), `add ${home}: ${added.status()}`).toBe(true);
    const ids: string[] = [];
    for (const title of [`Short ${stamp}`, `${"x".repeat(180)}${stamp}`]) {
      const made = await page.request.post(`${BACKEND_URL}/card_create`, {
        data: {
          key: `e2e-longtitle-${ids.length}-${stamp}`,
          title,
          body: "",
          column: home,
          to: ["orchestrator"],
        },
      });
      expect(made.ok(), `create: ${await made.text()}`).toBe(true);
      ids.push(((await made.json()) as { node_id: string }).node_id);
    }
    try {
      await page.goto("/kanban.html");
      const long = page.locator(`[data-board-card-id="${ids[1]}"]`);
      await expect(long).toBeVisible();
      await showOnlyColumn(page, home);
      await long.focus();
      await long.press("Alt+ArrowDown");
      const notice = page.getByTestId("kanban-notice");
      await expect(notice).toContainText("Moved “xxxx");
      const fits = await notice.evaluate((el) => {
        const board = el.closest("[data-board-page]");
        const r = el.getBoundingClientRect();
        const b = board?.getBoundingClientRect();
        return {
          inside: b !== undefined && r.right <= b.right + 1,
          wraps: el.scrollWidth <= el.clientWidth + 1,
        };
      });
      expect(fits).toEqual({ inside: true, wraps: true });
    } finally {
      await run(page, { op: "clean", ids, column: home });
    }
  });
});

test.describe("board order follows activity", () => {
  test("a dragged card comes back to the top on new activity, and pins order by activity", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const stamp = ownStamp(testInfo);
    const home = `e2e-activity-${stamp}`.toLowerCase();
    const added = await page.request.post(`${BACKEND_URL}/board_column`, {
      // Labelled with its own id, so the Column filter names it exactly.
      data: { op: "add", name: home, label: home },
    });
    expect(added.ok(), `add ${home}: ${added.status()}`).toBe(true);
    const ids: string[] = [];
    for (const name of ["a", "b", "c"]) {
      const made = await page.request.post(`${BACKEND_URL}/card_create`, {
        data: {
          key: `e2e-activity-${name}-${stamp}`,
          title: `Activity ${name} ${stamp}`,
          body: "",
          column: home,
          to: ["orchestrator"],
        },
      });
      expect(made.ok(), `create ${name}: ${await made.text()}`).toBe(true);
      ids.push(((await made.json()) as { node_id: string }).node_id);
    }
    const [a, b, c] = ids;

    try {
      await page.goto("/kanban.html");
      await expect
        .poll(() => shown(page, home), { message: "newest first" })
        .toEqual([c, b, a]);
      await showOnlyColumn(page, home);

      // Down by key, once and then twice more in a run: c goes to the bottom,
      // and stays there.
      const cardC = page.locator(`[data-board-card-id="${c}"]`);
      await cardC.focus();
      await cardC.press("Alt+ArrowDown");
      await expect.poll(() => shown(page, home)).toEqual([b, c, a]);
      await cardC.press("Alt+ArrowDown");
      await cardC.press("Alt+ArrowDown");
      await expect.poll(() => shown(page, home)).toEqual([b, a, c]);
      // The run is one move, and the card's history says it once; its thread
      // says nothing of it.
      const notice = page.getByTestId("kanban-notice");
      await expect(notice).toHaveText(
        `Moved “Activity c ${stamp}” to place 3 in ${home}.`,
      );
      await expect
        .poll(() => movedLines(page, c), { message: "one line per move" })
        .toEqual({
          history: [
            `Moved to place 2 in ${home}.`,
            `Moved to place 3 in ${home}.`,
          ],
          inThread: 0,
        });

      // Opened, c shows no entry for its moves in its thread; they wait in
      // its closed History fold, one line each.
      await cardC.press("Enter");
      const detail = page.getByTestId("kanban-card-detail");
      await expect(detail).toBeVisible();
      const fold = detail.getByRole("button", {
        name: "Show history, 2 changes",
        exact: true,
      });
      await expect(fold).toBeVisible();
      await expect(
        detail.getByTestId("kanban-thread").locator("[data-entry-id]"),
      ).toHaveCount(0);
      await expect(
        detail.getByTestId("kanban-thread").getByText(/Moved to place/),
      ).toHaveCount(0);
      await fold.click();
      const lines = detail
        .getByTestId("kanban-history")
        .locator("[data-history-id]");
      await expect(lines).toHaveCount(2);
      await expect(
        lines.filter({ hasText: `Moved to place 3 in ${home}.` }),
      ).toBeVisible();
      await page.getByTestId("kanban-card-back").click();
      await expect(detail).toBeHidden();

      // A comment on c brings it back on top; b and a keep their places.
      await run(page, {
        op: "comment",
        id: c,
        key: `e2e-activity-say-${stamp}`,
        text: "New on c.",
      });
      await expect
        .poll(() => shown(page, home), { message: "activity tops c" })
        .toEqual([c, b, a]);

      // Pinned a then b: b, the latest, first; a comment on a puts a first.
      await run(page, { op: "pin", id: a });
      await run(page, { op: "pin", id: b });
      await expect.poll(() => shown(page, home)).toEqual([b, a, c]);
      await run(page, {
        op: "comment",
        id: a,
        key: `e2e-activity-pin-${stamp}`,
        text: "New on a.",
      });
      await expect
        .poll(() => shown(page, home), { message: "pins by activity" })
        .toEqual([a, b, c]);
      expect(errors, errors.join("\n")).toHaveLength(0);
    } finally {
      await run(page, { op: "clean", ids, column: home });
    }
  });
});
