import { backendRoute } from "./backend";
import { expect, type Page, test } from "./protocol-capture";

/**
 * FE0X — DL-27 F1: the HTTP transport's per-request deadline
 * ({@link HTTP_TIMEOUT_MS}, transport.ts). WHY a dedicated probe (the FE1b suite
 * only exercises `route.abort()` = a FAST reject): a route that HANGS
 * (never settles) is the real defect — without `AbortSignal.timeout` the fetch
 * promise pends FOREVER, latching `useGraphData`'s `inFlight` guard so no
 * `[role="alert"]` ever fires and the poller can never re-arm. This test stalls
 * the bootstrap `list_artifacts` fetch (never fulfilled), asserts the alert
 * appears WITHIN the deadline, then unstalls and asserts the always-armed poller
 * recovers to `ready` — the exact F1 mechanism, vs the LIVE devserver.
 *
 * Runs once (desktop) — timeout wiring is viewport-agnostic.
 */

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
async function allowCors(page: Page): Promise<void> {
  await page.route(backendRoute(), async (route) => {
    const cors = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET,POST,OPTIONS",
      "access-control-allow-headers": "content-type",
    };
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: cors });
      return;
    }
    const res = await route.fetch();
    await route.fulfill({
      response: res,
      headers: { ...res.headers(), ...cors },
    });
  });
}

test.describe("HTTP transport deadline (live devserver)", () => {
  // The 2s poll keeps firing CORS-passthrough routes; drain them before teardown
  // (Playwright-recommended) so a `route.fetch()` racing the close is not a stray
  // error (see FE1b graph-data.spec allowCors note).
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("a hung route surfaces an alert within the deadline, then the poller recovers", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "timeout wiring is viewport-agnostic — runs once",
    );
    await allowCors(page);

    // Stall the bootstrap's FIRST fetch (`/artifacts`) by never settling the
    // route → the browser fetch pends until `AbortSignal.timeout` aborts it.
    // Last-registered route wins; `route.fallback()` defers to allowCors once
    // healed.
    let stall = true;
    await page.route("**/artifacts", async (route) => {
      if (stall) {
        // Never resolve: the ONLY thing that ends this request is the client's
        // AbortSignal firing at HTTP_TIMEOUT_MS — the behavior under test.
        await new Promise<void>(() => {});
        return;
      }
      await route.fallback();
    });

    await page.goto("/graph.html");

    // The hung request must reject within the 10s deadline (+ margin) and surface
    // a user-visible error — NOT a permanently pending, alert-less dead page.
    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 14_000 });
    await page.screenshot({
      path: `.playwright-mcp/fe0x-timeout-alert-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Heal: unstall so the next always-armed poll tick re-runs bootstrap and
    // reaches ready — proves `inFlight` unlatched (timeout rejection ran the
    // `finally`) and the poll chain re-armed.
    stall = false;
    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeVisible({ timeout: 15_000 });
    await expect(alert).toHaveCount(0);
  });
});
