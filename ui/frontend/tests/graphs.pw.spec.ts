/**
 * graphs.pw.spec.ts — Playwright e2e spec for the /graphs route.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * Targets the Wails AssetServer at http://localhost:34917 — the surface where
 * `window.go.main.App.*` IPC bindings are injected against the live Go backend.
 *
 * In the mock drop (drop_021), loadGraph() returns the normalGraph fixture, so
 * no live Wails binding is exercised. The spec verifies the /graphs route renders
 * the graph viewer correctly via the mock seam.
 *
 * Coverage:
 *   1. /graphs route loads with page title "Hylla — Graphs".
 *   2. GraphViewLoader hydrates — [data-testid="graph-view-loader"] transitions
 *      from "loading" to "ready".
 *   3. [data-graph-view] SVG is present after hydration.
 *   4. No [role="alert"][data-tone="error"] on the happy path.
 *   5. Viewport stability at 375×667, 768×1024, 1280×800 — no horizontal overflow.
 *   6. WCAG axe gate (wcag2a, wcag2aa, wcag21a, wcag21aa) — zero violations.
 *
 * NOTE: Do NOT run this file with `pnpm test:unit`. It is a Playwright spec
 * (named `.pw.spec.ts` under tests/) run by `pnpm test:e2e` against the live AssetServer.
 * The orch runs e2e at milestone boundaries.
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// ─── Shared preflight ─────────────────────────────────────────────────────────

/**
 * Navigate to /graphs and wait for the GraphViewLoader island to hydrate.
 *
 * `client:load` causes Solid to mount synchronously on DOMContentLoaded in
 * Chromium. `waitForSelector("[data-graph-view]")` confirms GraphView rendered
 * inside GraphViewLoader (the SVG container is the hydration sentinel).
 */
async function gotoGraphs(page: import("@playwright/test").Page): Promise<void> {
  await page.goto("/graphs");
  await page.waitForLoadState("domcontentloaded");
  // Wait for the GraphViewLoader → GraphView island to hydrate.
  // [data-graph-view] is emitted by GraphView.tsx once the DTO is loaded.
  await page.waitForSelector("[data-graph-view]", {
    state: "attached",
    timeout: 8000,
  });
}

// ─── Tests ───────────────────────────────────────────────────────────────────

test.describe("Graphs page — /graphs", () => {
  test("page title is 'Hylla — Graphs'", async ({ page }) => {
    await page.goto("/graphs");
    await page.waitForLoadState("domcontentloaded");
    await expect(page).toHaveTitle("Hylla — Graphs");
  });

  test("GraphViewLoader transitions from loading to ready state", async ({
    page,
  }) => {
    await page.goto("/graphs");
    await page.waitForLoadState("domcontentloaded");

    // Wait for data-state="ready" on the loader wrapper.
    await page.waitForSelector('[data-testid="graph-view-loader"][data-state="ready"]', {
      timeout: 8000,
    });

    const loader = page.locator('[data-testid="graph-view-loader"]');
    await expect(loader).toHaveAttribute("data-state", "ready");
  });

  test("[data-graph-view] SVG is present after hydration", async ({ page }) => {
    await gotoGraphs(page);

    const graphView = page.locator("[data-graph-view]");
    await expect(graphView).toBeAttached({ timeout: 4000 });

    const svg = page.locator("[data-graph-view] svg");
    await expect(svg).toBeAttached({ timeout: 4000 });
  });

  test("SVG carries role=img and aria-labelledby on /graphs", async ({ page }) => {
    await gotoGraphs(page);

    const svg = page.locator("[data-graph-view] svg");
    await expect(svg).toBeAttached();
    await expect(svg).toHaveAttribute("role", "img");

    const labelledBy = await svg.getAttribute("aria-labelledby");
    expect(labelledBy).toContain("graph-view-title");
    expect(labelledBy).toContain("graph-view-desc");
  });

  test("no [role=alert][data-tone=error] on the happy path", async ({ page }) => {
    await gotoGraphs(page);

    // SolidJS createResource failures surface as error alerts.
    // The mock loadGraph() always resolves, so none should appear.
    const errorAlert = page.locator('[role="alert"][data-tone="error"]');
    await expect(errorAlert).toHaveCount(0, { timeout: 2000 });
  });

  test.describe("viewport stability", () => {
    const viewports = [
      { label: "375px mobile",  width: 375,  height: 667  },
      { label: "768px tablet",  width: 768,  height: 1024 },
      { label: "1280px desktop",width: 1280, height: 800  },
    ] as const;

    for (const vp of viewports) {
      test(`${vp.label} — SVG visible + no horizontal overflow`, async ({
        page,
      }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await gotoGraphs(page);

        const svg = page.locator("[data-graph-view] svg");
        await expect(svg).toBeVisible({ timeout: 4000 });

        const hasHorizontalOverflow = await page.evaluate(
          () => document.body.scrollWidth > window.innerWidth,
        );
        expect(
          hasHorizontalOverflow,
          `Horizontal overflow at ${vp.width}px`,
        ).toBe(false);
      });
    }
  });

  test("wcag2a/wcag2aa/wcag21a/wcag21aa — zero axe violations on /graphs", async ({
    page,
  }) => {
    await gotoGraphs(page);

    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();

    if (results.violations.length > 0) {
      // eslint-disable-next-line no-console
      console.log(
        `[a11y] ${results.violations.length} violation(s) on "/graphs":`,
        results.violations.map((v) => ({
          id: v.id,
          impact: v.impact,
          help: v.help,
        })),
      );
    }

    expect(
      results.violations,
      `axe-core: ${results.violations.length} wcag violation(s):\n` +
        JSON.stringify(
          results.violations.map((v) => ({ id: v.id, impact: v.impact, help: v.help })),
          null,
          2,
        ),
    ).toHaveLength(0);
  });
});
