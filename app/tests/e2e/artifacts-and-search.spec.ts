import { expect, test } from "@playwright/test";

/**
 * Exercises the real `hylla-fe-api` axum devserver (`--seed-fixture`,
 * started out-of-process before this suite runs — see
 * `playwright.config.ts`'s `webServer` doc). Never a binding-less/fixture-
 * only server: the seeded fixture ingests `crates/hylla-model/src` for
 * real, so these are real rows over a real HTTP round trip.
 */

test("artifact list renders real seeded rows", async ({ page }) => {
  await page.goto("/");
  const list = page.getByTestId("artifact-list");
  await expect(list).toBeVisible();
  // The devserver process is long-lived and shared across this whole e2e
  // suite (see `playwright.config.ts`'s `webServer` doc) — other spec files
  // (`tests/ingest.spec.ts`) start real ingests against it, so the row
  // count can exceed the fixture's single seeded artifact depending on run
  // order/history. Assert at-least-one real row plus the known fixture
  // identity rather than an exact count.
  await expect(list.locator("li").first()).toBeVisible({ timeout: 15_000 });
  await expect(list).toContainText("hylla-fixture/hylla-model");
});

test("search returns real rows for a known seeded symbol", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("searchbox", { name: "Search query" }).fill("Node");
  const results = page.locator(".hy-search__results li");
  await expect(results.first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("search-view")).not.toContainText(
    "No matches.",
  );
});
