import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./protocol-capture";

/**
 * The Archived lane against the LIVE devserver (HYLLA.md §9): read only once
 * it is shown, a page at a time, and a card in it restored to the board.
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
  // The repeat in it too: repeats in one millisecond would share a column.
  const stamp = `${testInfo.project.name}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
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

  const lane = page.getByRole("region", { name: "Archived" });
  const restore = lane.getByRole("button", { name: `Restore ${title}` });
  await expect(restore).toBeAttached({ timeout: 30_000 });
  await restore.scrollIntoViewIfNeeded();
  await expect(restore).toBeVisible();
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

  // Pressed twice: the second press, while the first is on its way, is
  // ignored, so no refusal blames the person's own press on someone else.
  await restore.dblclick();
  await expect(page.getByTestId("kanban-notice")).toHaveText(
    `Restored “${title}”.`,
  );
  await expect(page.getByTestId("kanban-move-error")).toHaveCount(0);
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
  // A poll still in flight through the rewrite must not outlive the test.
  await page.unrouteAll({ behavior: "ignoreErrors" });
  await post("/card_delete", {
    card_id: made.node_id,
    card_version: card.free_card.version,
    thread: card.free_card.comments.map((c) => c.id),
  });
  await post("/board_column", { op: "remove", name: home });
  expect(errors, errors.join("\n")).toHaveLength(0);
});
