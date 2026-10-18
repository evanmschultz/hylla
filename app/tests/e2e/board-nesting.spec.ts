import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { backendRoute } from "./backend";
import { ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { openCardHeader, pickCardAction } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { workWrite } from "./work-writes";

/**
 * Sub-cards on the board against the LIVE devserver (DL-665 items 1-3):
 * inside their parent with a bubble counting them by column, as their own
 * cards with a chip naming the parent once that view is on, and put under a
 * card and taken out again from the card's own actions. Every viewport runs
 * it, WebKit's too: the phone renders this same screen.
 *
 * The cards are this spec's own. The separate view is the person's one
 * setting every spec shares, so it is never flipped here: the page is shown
 * it by the board's answer, as the Archived lane spec shows its lane.
 */

const KANBAN_URL = "/kanban.html";

/** Where a run asked for them, screenshots of each state, else nowhere. */
async function shot(page: Page, info: TestInfo, name: string): Promise<void> {
  const dir = process.env.HYLLA_NESTING_SHOTS;
  if (dir === undefined) return;
  await page.screenshot({
    path: `${dir}/${name}-${info.project.name}.png`,
    fullPage: false,
  });
}

/** A parent in Backlog with three sub-cards, two of them in other columns. */
function family(info: TestInfo) {
  const parent = ownCard(info, "nest-parent", {
    column: "backlog",
    title: "Release plan",
    body: "A parent made by board-nesting.spec.ts.",
  });
  const stamp = ownStamp(info);
  const kids = ["ready", "done", "backlog"].map((column, i) => {
    const key = `e2e-nest-kid${i}-${stamp}`.toLowerCase();
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: "orchestrator",
      column,
      title: `${["Check the build", "Write the notes", "A sub-card whose long title has to wrap on a phone without widening anything"][i]} ${stamp}`,
      body: "A sub-card made by board-nesting.spec.ts.",
      parent_card_id: parent.key,
    }) as { node_id: string };
    return made.node_id;
  });
  return { parent, kids };
}

async function noSideScroll(page: Page): Promise<void> {
  expect(
    await page.evaluate(
      () =>
        document.documentElement.scrollWidth <=
        document.documentElement.clientWidth,
    ),
  ).toBe(true);
}

test.describe("sub-cards (live devserver)", () => {
  test("sit inside their parent, counted by column, and open from there", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids } = family(info);
    await page.goto(KANBAN_URL);
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    await tile.scrollIntoViewIfNeeded();
    for (const kid of kids) {
      await expect(tile.locator(`[data-sub-card-id="${kid}"]`)).toBeVisible();
      // Never a tile of its own while its parent is on the board.
      await expect(page.locator(`[data-board-card-id="${kid}"]`)).toHaveCount(
        0,
      );
    }
    const bubble = tile.locator("[data-sub-card-counts]");
    await expect(bubble).toContainText("Sub-cards");
    await expect(
      page.locator(`[data-board-card-id="${parent.id}"]`),
    ).toHaveAccessibleName(/3 sub-cards: 1 in Backlog, 1 in Ready, 1 in Done/);
    await noSideScroll(page);
    // Every sub-card row is a full touch target.
    for (const kid of kids) {
      const box = await tile
        .locator(`[data-sub-card-id="${kid}"]`)
        .boundingBox();
      expect(box?.height ?? 0).toBeGreaterThanOrEqual(24);
    }
    await shot(page, info, "e2e-nested");
    const scan = await new AxeBuilder({ page })
      .include(`[data-board-tile="${parent.id}"]`)
      .analyze();
    expect(scan.violations).toEqual([]);

    await tile.locator(`[data-sub-card-id="${kids[0]}"]`).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await openCardHeader(detail);
    await expect(
      detail.locator('[data-slot="card-description"]'),
    ).toContainText(`under “${parent.title}”`);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("put under a card and taken out again from the card's own actions", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const parent = ownCard(info, "nest-target", {
      column: "ready",
      title: "Target parent",
      body: "A parent made by board-nesting.spec.ts.",
    });
    const loose = ownCard(info, "nest-loose", {
      column: "backlog",
      title: "Loose card",
      body: "A card made by board-nesting.spec.ts.",
    });
    await page.goto(KANBAN_URL);
    const button = page.locator(`[data-board-card-id="${loose.id}"]`);
    await expect(button).toBeVisible({ timeout: 30_000 });
    await button.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await pickCardAction(page, detail, "Put under a card…");
    const pick = page.getByTestId("kanban-card-parent-pick");
    await expect(pick).toBeVisible();
    await pick.getByLabel("Find a card").fill(parent.title);
    await shot(page, info, "e2e-attach-picker");
    await pick.locator(`[data-parent-choice="${parent.id}"]`).click();
    await expect(page.getByTestId("kanban-answer-status")).toHaveText(
      `Put under “${parent.title}”.`,
    );
    await page.getByTestId("kanban-card-back").click();
    const tile = page.locator(`[data-board-tile="${parent.id}"]`);
    await expect(tile.locator(`[data-sub-card-id="${loose.id}"]`)).toBeVisible({
      timeout: 30_000,
    });
    await tile.scrollIntoViewIfNeeded();
    await shot(page, info, "e2e-attached");

    await tile.locator(`[data-sub-card-id="${loose.id}"]`).click();
    await expect(detail).toBeVisible();
    await pickCardAction(page, detail, `Take out from under “${parent.title}”`);
    await expect(page.getByTestId("kanban-answer-status")).toHaveText(
      `Taken out from under “${parent.title}”.`,
    );
    await page.getByTestId("kanban-card-back").click();
    await expect(
      page.locator(`[data-board-card-id="${loose.id}"]`),
    ).toBeVisible({ timeout: 30_000 });
    await shot(page, info, "e2e-detached");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("as their own cards, each wears a chip naming its parent", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { parent, kids } = family(info);
    await page.route(backendRoute("/kanban_board_since"), async (route) => {
      const res = await route.fetch();
      const body = (await res.json()) as {
        looks: { sub_cards_separate?: boolean } | null;
      };
      if (body.looks !== null) body.looks.sub_cards_separate = true;
      await route.fulfill({ response: res, json: body });
    });
    await page.goto(KANBAN_URL);
    const kid = page.locator(`[data-board-card-id="${kids[2]}"]`);
    await expect(kid).toBeVisible({ timeout: 30_000 });
    await expect(page.locator(`[data-board-tile="${parent.id}"]`)).toHaveCount(
      0,
    );
    await expect(kid.locator("[data-parent-chip]")).toHaveText(
      `Under ${parent.title}`,
    );
    await kid.scrollIntoViewIfNeeded();
    await noSideScroll(page);
    await shot(page, info, "e2e-separate");
    await page.unrouteAll({ behavior: "ignoreErrors" });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
