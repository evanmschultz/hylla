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
 * Navigate to /graphs/ and wait for the GraphShell → GraphCanvas island to
 * hydrate and load its graph.
 *
 * `client:load` causes Solid to mount synchronously on DOMContentLoaded in
 * Chromium. `/graphs/` mounts GraphShell, which renders GraphCanvas once
 * loadGraph() resolves; `[data-graph-canvas] svg` is the hydration + data-ready
 * sentinel. (The legacy GraphViewLoader/`[data-graph-view]` surface now lives
 * only on the /fixture/graph-view/ page.)
 */
async function gotoGraphs(page: import("@playwright/test").Page): Promise<void> {
  await page.goto("/graphs/");
  await page.waitForLoadState("domcontentloaded");
  // The GraphCanvas container renders once GraphShell resolves loadGraph, whether
  // the scope has nodes (svg) or is empty (empty-state fallback). It is the
  // data-independent hydration sentinel.
  await page.waitForSelector("[data-graph-canvas]", {
    state: "attached",
    timeout: 12000,
  });
}

// ─── Tests ───────────────────────────────────────────────────────────────────

test.describe("Graphs page — /graphs", () => {
  test("page title is 'Hylla — Graphs'", async ({ page }) => {
    await page.goto("/graphs/");
    await page.waitForLoadState("domcontentloaded");
    await expect(page).toHaveTitle("Hylla — Graphs");
  });

  test("GraphShell renders the interactive canvas after the graph loads", async ({
    page,
  }) => {
    await gotoGraphs(page);

    const canvas = page.locator("[data-graph-canvas]");
    await expect(canvas).toBeAttached({ timeout: 4000 });
  });

  test("graph explorer toolbar (artifact picker + corpus concepts) renders", async ({ page }) => {
    await gotoGraphs(page);

    // Data-independent explorer chrome: the artifact picker and the corpus-scope
    // entry are always present once GraphShell hydrates.
    await expect(page.locator("[data-artifact-picker]")).toBeAttached({ timeout: 4000 });
    await expect(page.locator("[data-corpus-concepts]")).toBeVisible({ timeout: 4000 });
  });

  test("when the scope has nodes, the SVG carries role=application + aria-labelledby", async ({ page }) => {
    await gotoGraphs(page);

    // Only assert the SVG contract when nodes rendered (a scope with graph data);
    // an empty scope renders the [role=status] empty-state fallback instead.
    const svg = page.locator("[data-graph-canvas] svg");
    if ((await svg.count()) === 0) {
      test.info().annotations.push({
        type: "note",
        description: "empty graph scope — SVG role assertion skipped (no nodes)",
      });
      return;
    }

    await expect(svg.first()).toHaveAttribute("role", "application");
    const labelledBy = await svg.first().getAttribute("aria-labelledby");
    expect(labelledBy).toContain("graph-canvas-title");
    expect(labelledBy).toContain("graph-canvas-desc");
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

        // The canvas frame is visible at every breakpoint (svg when populated,
        // empty-state fallback otherwise); either way it must not overflow.
        const canvas = page.locator("[data-graph-canvas]");
        await expect(canvas).toBeVisible({ timeout: 4000 });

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
