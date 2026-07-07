import { expect, test } from "@playwright/test";

/**
 * The killed-backend case: every data loader in this app must render a
 * `[role="alert"][data-tone="error"]` element when its call to
 * `hylla-fe-api` fails, rather than swallowing the `createResource`
 * rejection silently. Simulated here by aborting the request at the
 * network layer (Playwright's `page.route`), which reproduces the exact
 * `TypeError` a `fetch()` throws when the real axum devserver process is
 * killed — the same catch branch `src/api/client.ts`'s `FetchTransport`
 * takes either way.
 *
 * `src/api/client.ts` calls same-origin relative paths (`/artifacts`,
 * `/search`) which `vite.config.ts`'s `server.proxy` forwards to the
 * devserver server-side — the browser never issues a request to
 * `http://127.0.0.1:4952` directly, so `page.route` (a browser-level
 * network intercept) must match the same-origin path Playwright's page
 * actually requests, not the devserver's own origin.
 */

test("artifact list shows an alert when the backend is unreachable", async ({
  page,
}) => {
  await page.route("**/artifacts", (route) => route.abort());
  await page.goto("/");
  const alert = page.locator('[role="alert"][data-tone="error"]');
  await expect(alert).toHaveCount(1);
  await expect(alert).toContainText("Failed to load artifacts");
});

test("search shows an alert when the backend is unreachable", async ({
  page,
}) => {
  await page.route("**/search", (route) => route.abort());
  await page.goto("/");
  await page.getByRole("button", { name: "Search" }).click();
  await page.getByRole("searchbox", { name: "Search query" }).fill("Node");
  const alert = page.locator('[role="alert"][data-tone="error"]');
  await expect(alert).toHaveCount(1);
  await expect(alert).toContainText("Search failed");
});
