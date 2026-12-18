import { transitionsDone } from "./a11y-ipc";
import { BACKEND_ADDR, BACKEND_URL } from "./backend";
import { ownCard } from "./board-own-card";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
  noticesUndeclared,
} from "./tauri-shell-bridge";
import { workWrites } from "./work-writes";

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "desktop window resized by the test",
);

test("a comment notice leaves Send reachable after a long refusal at 360x640", async ({
  page,
  browserErrors,
}, info) => {
  const card = ownCard(info, "long-refusal", {
    column: "backlog",
    title: "Real app send long-refusal",
    body: "A comment with missing recipients.",
  });
  const text = "Retained definite refusal";
  const to = Array.from(
    { length: 40 },
    (_, i) => `missing-fixture-person-${i}`,
  );
  const saved = await page.request.post(`${BACKEND_URL}/draft_save`, {
    data: { card_id: card.id, text, to, links: [] },
  });
  expect(await saved.json()).toMatchObject({ outcome: "saved" });

  // Only the native notice preferences and delivery decision stand in for
  // the desktop. The notices bridge finds the new comment on the live board.
  await installTauriShellBridge(page, BACKEND_ADDR, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
    hylla_draft_get: "POST /draft_get",
    hylla_draft_save: "POST /draft_save",
    hylla_notices_get: "GET /notice-settings",
    hylla_notice_post: "POST /notice-delivery",
  });
  const { shipped } = noticesUndeclared();
  await page.route(`${BACKEND_URL}/notice-settings`, (route) =>
    route.fulfill({
      json: { shipped, notices: { ...Object(shipped), question_poll_ms: 250 } },
    }),
  );
  await page.route(`${BACKEND_URL}/notice-delivery`, (route) =>
    route.fulfill({
      json: {
        desktop:
          route.request().postDataJSON().body === card.title
            ? "in_app"
            : "seen",
        phone: "off",
      },
    }),
  );
  await page.goto("/?artifact_id=hylla-fixture/e2e-seed&branch=main");
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const tile = await boardTile(page, card.id);
  await tile.click();
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  const box = form.getByRole("textbox");
  await expect(box).toHaveValue(text);
  const send = form.locator('button[type="submit"]');
  const refusal = page.waitForResponse(`${BACKEND_URL}/card_comment`);
  await send.click();
  const status = (await refusal).status();
  expect(status).toBeGreaterThanOrEqual(400);
  expect(status).toBeLessThan(500);
  browserErrors.expect(
    new RegExp(
      `^Failed to load resource: the server responded with a status of ${status}`,
    ),
  );
  await expect(form.getByRole("alert")).toContainText("Comment not saved");
  await page.setViewportSize({ width: 360, height: 640 });
  await expect(
    form.getByRole("region", { name: "What went wrong" }),
  ).toBeVisible();

  const agentId = "e2e-notice-builder";
  workWrites(
    [
      [
        "hylla_card_comment",
        { card_id: card.key, agent_id: agentId, body: "Built it." },
      ],
    ],
    { cardKey: card.key, agentId },
  );
  const toast = page
    .locator('[data-sonner-toast][data-mounted="true"]')
    .filter({ hasText: card.title });
  await expect(toast.getByText("New comment on a card")).toBeVisible();
  await transitionsDone(page);
  await expect(box).toHaveValue(text);
  const reach = await send.evaluate((button) => {
    button.scrollIntoView({ block: "center", behavior: "instant" });
    const r = button.getBoundingClientRect();
    const hit = document.elementFromPoint(
      r.left + r.width / 2,
      r.top + r.height / 2,
    );
    return {
      inView:
        r.top >= 0 &&
        r.bottom <= innerHeight &&
        r.left >= 0 &&
        r.right <= innerWidth,
      reachable: button.contains(hit),
      onTop: hit?.outerHTML.slice(0, 160),
    };
  });
  expect(reach, JSON.stringify(reach)).toMatchObject({
    inView: true,
    reachable: true,
  });
  await expect(
    page.locator('[aria-live="polite"]').getByText("New comment on a card"),
  ).toBeVisible();
  await expect(toast.getByRole("button", { name: "Open" })).toBeInViewport();
  // The label can scroll away when the dock holds a long refusal. Reach it
  // at its leading edge, clear of the other switches on the fold bar.
  const fold = form.getByRole("button", { name: "Hide comment box" });
  for (const control of [send, box, fold]) {
    if (control === fold) await fold.scrollIntoViewIfNeeded();
    await expect(control).toBeInViewport();
    const rect = await control.boundingBox();
    const notice = await toast.boundingBox();
    expect(rect && notice && rect.y + rect.height <= notice.y).toBe(true);
  }
  await fold.click({ position: { x: 16, y: 12 } });
  await expect(fold).toBeHidden();
  await expect(toast).toBeVisible();
});
