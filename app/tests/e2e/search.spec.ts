import { expect, test, type Page } from "@playwright/test";

/**
 * FE2 — search pane (SEARCH-FIRST, SPEC §1.1.23) vs the LIVE devserver 64k
 * corpus (never a fixture/binding-less build; HYLLA.md §9). Drives the real
 * `/graph.html` Sigma canvas + the mounted {@link SearchPane} against
 * http://127.0.0.1:4952.
 *
 * Scope is deep-linked to the `hylla-fixture/hylla-model@main` artifact (~3.8k
 * nodes) so the decl-level view + scoped search hit a KNOWN-populated graph
 * deterministically AND light enough to settle fast under 3 parallel viewport
 * projects (the 60k main artifact starves the debounce under parallel load).
 * CORS: the devserver sends no ACAO (product path =
 * Tauri invoke); {@link allowCors} performs the REAL request server-side and only
 * ADDS the header — bytes stay 100% live (mirrors graph-canvas.spec.ts).
 *
 * Node targeting uses the DEV-only `window.__hyllaSigma` seam (GraphCanvas,
 * import.meta.env.DEV-gated) to read which nodes are actually on-canvas + the
 * camera state, so the "click a hit → focus + select" acceptance asserts against
 * the REAL renderer, not a DOM proxy.
 *
 * Acceptance:
 *  (1) a query returns hits; clicking a hit that is on-canvas selects it (store)
 *      AND flies the camera to it (ratio → FOCUS_RATIO);
 *  (2) a truncated page shows load-more w/ honest counts (grows on click); a
 *      drained page shows none;
 *  (3) a backend error surfaces `[role="alert"]`/`[data-tone="error"]`; an empty
 *      result set shows an explicit empty state (never blank);
 *  (4) 3 viewports (config projects), 0 console errors.
 */

const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture%2Fhylla-model&branch=main";
const SETTLE_MS = 4600; // > FA2 SETTLE_BUDGET_MS (4s): node coords frozen before focus.
const FOCUS_RATIO = 0.35; // must track SearchPane.FOCUS_RATIO.

/** The subset of the DEV `__hyllaSigma` seam these probes drive. */
interface SigmaSeam {
  getGraph(): { nodes(): string[]; hasNode(id: string): boolean };
  getCamera(): { ratio: number; x: number; y: number };
}
type SigmaWindow = Window & { __hyllaSigma?: SigmaSeam };

async function allowCors(page: Page): Promise<void> {
  await page.route(/127\.0\.0\.1:4952/, async (route) => {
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
    await route.fulfill({ response: res, headers: { ...res.headers(), ...cors } });
  });
}

/** Collects console.error text; asserted 0 at end (errors are a hard fail, §9). */
function trackConsoleErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Navigate + wait for the canvas HUD, then for FA2 to settle (frozen coords). */
async function bootGraph(page: Page): Promise<void> {
  await allowCors(page);
  await page.goto(GRAPH_URL);
  await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("search-pane")).toBeVisible();
  await page.waitForTimeout(SETTLE_MS);
}

/** Type a query into the search box (fires the debounced search). */
async function typeQuery(page: Page, q: string): Promise<void> {
  const input = page.getByTestId("search-input");
  await input.fill(q);
}

test.describe("FE2 search pane vs live corpus", () => {
  test("query returns hits; clicking an on-canvas hit selects + focuses it", async ({
    page,
  }, testInfo) => {
    test.setTimeout(90_000); // FA2 settle (4.6s) + canvas mount under 3 parallel projects.
    const errors = trackConsoleErrors(page);
    await bootGraph(page);

    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-results")).toBeVisible({ timeout: 10_000 });
    const hitCount = await page.getByTestId("search-hit").count();
    expect(hitCount).toBeGreaterThan(0);

    // Find a returned hit whose node is actually on-canvas (search spans the
    // whole scope; the view renders a decl-level subset). Only those can focus.
    // Membership is resolved IN-PAGE (hasNode per hit) to avoid serializing the
    // whole decl-level node set across the evaluate boundary.
    const hitIds = await page.getByTestId("search-hit").evaluateAll((els) =>
      els.map((e) => e.getAttribute("data-node-id") ?? ""),
    );
    const onCanvas = await page.evaluate((ids) => {
      const g = (window as unknown as SigmaWindow).__hyllaSigma?.getGraph();
      return g ? (ids.find((id) => g.hasNode(id)) ?? null) : null;
    }, hitIds);
    expect(onCanvas, "at least one hit must be on-canvas to prove focus").toBeTruthy();
    const targetId = onCanvas as string;

    const ratioBefore = await page.evaluate(
      () => (window as unknown as SigmaWindow).__hyllaSigma?.getCamera().ratio ?? -1,
    );

    await page.locator(`[data-testid="search-hit"][data-node-id="${targetId}"]`).click();

    // Selection recorded in the store (surfaced in the canvas HUD).
    await expect(page.getByTestId("graph-selection")).toContainText(targetId);

    // Camera flew to the node: ratio animates to FOCUS_RATIO (wait > duration).
    await page.waitForTimeout(800);
    const ratioAfter = await page.evaluate(
      () => (window as unknown as SigmaWindow).__hyllaSigma?.getCamera().ratio ?? -1,
    );
    expect(Math.abs(ratioAfter - FOCUS_RATIO)).toBeLessThan(0.05);
    expect(ratioAfter).not.toBe(ratioBefore);

    await page.screenshot({
      path: `.playwright-mcp/fe2-focus-${testInfo.project.name}.png`,
      fullPage: true,
    });
    const alerts = await page.locator('[role="alert"],[data-tone="error"]').count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("truncated page shows honest load-more that grows; drained page shows none", async ({
    page,
  }, testInfo) => {
    const errors = trackConsoleErrors(page);
    await bootGraph(page);

    // Truncated: a broad query hits the 20-row page cap → load-more + honest count.
    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-count")).toContainText("more available", {
      timeout: 10_000,
    });
    const firstCount = await page.getByTestId("search-hit").count();
    expect(firstCount).toBe(20);
    await expect(page.getByTestId("search-load-more")).toBeVisible();

    await page.getByTestId("search-load-more").click();
    await expect
      .poll(() => page.getByTestId("search-hit").count(), { timeout: 10_000 })
      .toBeGreaterThan(firstCount);

    await page.screenshot({
      path: `.playwright-mcp/fe2-loadmore-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Drained: a narrow query returns < one page → NO load-more, count says "all".
    await typeQuery(page, "SnapshotWindow");
    await expect(page.getByTestId("search-count")).toContainText("(all)", { timeout: 10_000 });
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    const alerts = await page.locator('[role="alert"],[data-tone="error"]').count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("empty result set shows an explicit empty state, never blank", async ({ page }, testInfo) => {
    const errors = trackConsoleErrors(page);
    await bootGraph(page);

    await typeQuery(page, "zz9qxnonsensetokenxyz");
    await expect(page.getByTestId("search-empty")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("search-results")).toHaveCount(0);
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe2-empty-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("backend search error surfaces a role=alert / data-tone=error node", async ({ page }) => {
    await bootGraph(page);
    // Force the NEXT /search to fail (still live for every other route). Registered
    // BEFORE typing so the debounced request lands on the 500.
    await page.route(/127\.0\.0\.1:4952\/search/, async (route) => {
      await route.fulfill({
        status: 500,
        headers: { "access-control-allow-origin": "*" },
        body: "forced search failure",
      });
    });

    await typeQuery(page, "anything");
    const alert = page.getByTestId("search-error");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    // The Alert primitive carries BOTH surfaces (§9): role=alert + data-tone=error.
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toHaveAttribute("role", "alert");
  });
});
