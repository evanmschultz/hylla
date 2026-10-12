import { expect, test } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * The Archived lane against the LIVE devserver (HYLLA.md §9): read only once
 * it is shown, a page at a time, and a card in it put back on the board.
 *
 * Whether the lane shows is one setting every spec running beside this one
 * shares, so this spec never flips it: the page is shown the lane by the
 * board's own answer, rewritten on its way in, and every other read and
 * write is the real route on the real stores. The card is this spec's own.
 */
test("the Archived lane reads its page when shown, and puts a card back", async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const stamp = `${testInfo.project.name}-${Date.now().toString(36)}`;
  const home = `e2e-archive-${stamp}`.toLowerCase();
  const title = `Archived ${stamp}`;
  const post = async (path: string, data: unknown) => {
    const res = await page.request.post(`${BACKEND_URL}${path}`, { data });
    expect(res.ok(), `${path}: ${await res.text()}`).toBe(true);
    return res.json();
  };
  await post("/board_column", { op: "add", name: home });
  const made = (await post("/card_create", {
    key: `e2e-archive-${stamp}`,
    title,
    body: "Archived by board-archived-lane.spec.ts.",
    column: home,
    to: ["orchestrator"],
  })) as { node_id: string };
  const version = async () => {
    const res = await page.request.get(
      `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(made.node_id)}`,
    );
    return ((await res.json()) as { free_card: { version: string } }).free_card
      .version;
  };
  await post("/card_archive", {
    card_id: made.node_id,
    card_version: await version(),
  });

  // The lane shown, as the person's switch would show it.
  await page.route(backendRoute("/kanban_board_since"), async (route) => {
    const res = await route.fetch();
    const body = (await res.json()) as {
      looks: { archived_lane_shown: boolean } | null;
    };
    if (body.looks !== null) body.looks.archived_lane_shown = true;
    await route.fulfill({ response: res, json: body });
  });
  const pages: string[] = [];
  page.on("request", (r) => {
    if (r.url().includes("/kanban_archived")) pages.push(r.postData() ?? "");
  });
  await page.goto("/kanban.html");

  const lane = page.getByRole("region", { name: "Archived cards" });
  const putBack = lane.getByRole("button", { name: `Put back ${title}` });
  await expect(putBack).toBeVisible({ timeout: 30_000 });
  expect(pages[0], "the first page, from the top").toBe('{"cursor":null}');
  await lane.scrollIntoViewIfNeeded();
  // Kept beside the run, so the lane as drawn can be looked at.
  const shot = testInfo.outputPath("archived-lane.png");
  await lane.screenshot({ path: shot });
  await testInfo.attach("archived-lane", {
    path: shot,
    contentType: "image/png",
  });
  const scan = await new AxeBuilder({ page })
    .include('[data-testid="kanban-archived"]')
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .analyze();
  expect(scan.violations.map((v) => v.id)).toEqual([]);

  await putBack.click();
  await expect(
    lane.getByText(`Put “${title}” back on the board.`),
  ).toBeVisible();
  await expect(
    page.locator(`[data-board-card-id="${made.node_id}"]`),
  ).toBeVisible({ timeout: 30_000 });

  const card = (await (
    await page.request.get(
      `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(made.node_id)}`,
    )
  ).json()) as {
    free_card: {
      version: string;
      archived: boolean;
      comments: { id: string }[];
    };
  };
  expect(card.free_card.archived).toBe(false);
  await post("/card_delete", {
    card_id: made.node_id,
    card_version: card.free_card.version,
    thread: card.free_card.comments.map((c) => c.id),
  });
  await post("/board_column", { op: "remove", name: home });
  expect(errors, errors.join("\n")).toHaveLength(0);
});
