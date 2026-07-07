import { expect, test } from "@playwright/test";

/**
 * Exercises the real `hylla-fe-api` axum devserver (`--seed-fixture`,
 * started out-of-process before this suite runs — see
 * `playwright.config.ts`'s `webServer` doc). The seeded fixture ingests
 * `crates/hylla-model/src` (18 real source files, hundreds of decl-level
 * nodes once `registry.SlotAnchor`/`code.ImportTarget` bookkeeping kinds
 * are excluded), so "node count > 100 rendered" is asserted against a
 * real, not fabricated, corpus.
 */

async function openGraph(page: import("@playwright/test").Page) {
  await page.goto("/");
  await page.getByRole("button", { name: "Graph" }).click();
  const view = page.getByTestId("graph-view");
  await expect(view).toBeVisible();
  return view;
}

test("graph renders 100+ decl-level nodes from the seeded corpus", async ({
  page,
}) => {
  const view = await openGraph(page);
  const canvas = view.getByTestId("graph-canvas");
  await expect(canvas).toHaveAttribute("data-rendered-node-count", /^\d+$/, {
    timeout: 15_000,
  });
  const count = Number(
    await canvas.getAttribute("data-rendered-node-count"),
  );
  expect(count).toBeGreaterThan(100);

  const errors = page.locator('[role="alert"][data-tone="error"]');
  await expect(errors).toHaveCount(0);
});

test("folding a root node hides its children, unfolding restores them", async ({
  page,
}) => {
  const view = await openGraph(page);
  const canvas = view.getByTestId("graph-canvas");
  await expect(canvas).toHaveAttribute("data-rendered-node-count", /^\d+$/, {
    timeout: 15_000,
  });
  const before = Number(
    await canvas.getAttribute("data-rendered-node-count"),
  );

  const toggle = view.getByTestId("node-tree").locator("button.hy-node-tree__toggle").first();
  await toggle.click();
  await expect(canvas).not.toHaveAttribute(
    "data-rendered-node-count",
    String(before),
  );
  const folded = Number(await canvas.getAttribute("data-rendered-node-count"));
  expect(folded).toBeLessThan(before);

  await toggle.click();
  await expect
    .poll(async () => canvas.getAttribute("data-rendered-node-count"))
    .toBe(String(before));
});

test("a concept community renders as a visibly-grouped, non-empty legend entry", async ({
  page,
}) => {
  const view = await openGraph(page);
  const communities = view.getByTestId("community-list").locator("li");
  const count = await communities.count();
  test.skip(
    count === 0,
    "seeded fixture has no submitted concept communities yet",
  );
  const first = communities.first();
  const members = Number(await first.getAttribute("data-member-count"));
  expect(members).toBeGreaterThan(0);
});

test("graph view shows an alert when the backend is unreachable", async ({
  page,
}) => {
  // `src/api/client.ts` calls same-origin relative paths (`/artifacts`,
  // `/graph_view`) which `vite.config.ts`'s `server.proxy` forwards to the
  // devserver server-side — the browser never issues a request to
  // `http://127.0.0.1:4952` directly, so `page.route` (a browser-level
  // network intercept) must match the same-origin path Playwright's page
  // actually requests, not the devserver's own origin.
  await page.route("**/artifacts", (route) => route.abort());
  await page.goto("/");
  await page.getByRole("button", { name: "Graph" }).click();
  const alert = page.locator('[role="alert"][data-tone="error"]');
  await expect(alert).toHaveCount(1);
  await expect(alert).toContainText("Failed to load graph");
});
