/**
 * GraphView.pw.spec.ts — Playwright component coverage for the GraphView stub.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where `window.go.main.App.*` IPC bindings are injected against
 * the live Go backend. See docs/wails-e2e-playwright-best-practices-2026-05-22.md.
 *
 * Fixture route: /fixture/graph-view — a dedicated Astro page that renders
 * GraphView in a single isolated data-testid="default" container. GraphView
 * carries all mock data internally (zero props), so one fixture state covers
 * the full deterministic render surface.
 *
 * Coverage:
 *   1. Deterministic node render — all 3 mock nodes are present by data-node-id.
 *   2. Deterministic edge render — both mock edges are present by data-edge-id.
 *   3. SVG accessible title/desc — aria-labelledby points at <title> + <desc>.
 *   4. Viewport stability — no overflow or horizontal scrollbar at 375/768/1280.
 *   5. WCAG 4-tag axe gate — zero violations (wcag2a, wcag2aa, wcag21a, wcag21aa).
 *   6. Visible-error guard — no [role="alert"] or [data-tone="error"] present
 *      after island hydration (SolidJS createResource failure mode).
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// ─── Shared preflight ────────────────────────────────────────────────────────

/**
 * Navigate to /fixture/graph-view and wait until the GraphView island has
 * hydrated.
 *
 * `client:load` causes Solid to mount synchronously on DOMContentLoaded in
 * Chromium, so `waitForSelector` with the default timeout is sufficient.
 * The container `[data-graph-view]` is rendered by GraphView itself — its
 * presence proves the Solid component mounted and the SVG is in the DOM.
 */
async function gotoFixture(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.goto("/fixture/graph-view/");
  await page.waitForLoadState("domcontentloaded");
  // Wait for the Solid island to hydrate; [data-graph-view] is the outer div
  // rendered by GraphView.tsx.
  await page.waitForSelector("[data-graph-view]", {
    state: "attached",
    timeout: 8000,
  });
}

// ─── Tests ───────────────────────────────────────────────────────────────────

test.describe("GraphView — /fixture/graph-view", () => {
  test("renders all 3 mock nodes by data-node-id", async ({ page }) => {
    await gotoFixture(page);

    // GraphView renders <g data-node-id="n1|n2|n3"> for each mock node.
    const nodeIds = ["n1", "n2", "n3"] as const;
    for (const id of nodeIds) {
      await expect(
        page.locator(`[data-node-id="${id}"]`),
      ).toBeAttached({ timeout: 4000 });
    }
  });

  test("renders both mock edges by data-edge-id", async ({ page }) => {
    await gotoFixture(page);

    const edgeIds = ["e1", "e2"] as const;
    for (const id of edgeIds) {
      await expect(
        page.locator(`[data-edge-id="${id}"]`),
      ).toBeAttached({ timeout: 4000 });
    }
  });

  test('SVG carries role="img" and aria-labelledby referencing title + desc', async ({
    page,
  }) => {
    await gotoFixture(page);

    const svg = page.locator("[data-graph-view] svg");
    await expect(svg).toBeAttached();

    // role="img" is required for the accessible SVG image pattern.
    await expect(svg).toHaveAttribute("role", "img");

    // aria-labelledby must reference the embedded <title> and <desc> ids.
    const labelledBy = await svg.getAttribute("aria-labelledby");
    expect(labelledBy).toContain("graph-view-title");
    expect(labelledBy).toContain("graph-view-desc");

    // The <title> element must have non-empty text content.
    const title = page.locator("#graph-view-title");
    await expect(title).toBeAttached();
    const titleText = await title.textContent();
    expect(titleText?.trim().length).toBeGreaterThan(0);

    // The <desc> element must have non-empty text content.
    const desc = page.locator("#graph-view-desc");
    await expect(desc).toBeAttached();
    const descText = await desc.textContent();
    expect(descText?.trim().length).toBeGreaterThan(0);
  });

  test("node label text is visible for each mock node", async ({ page }) => {
    await gotoFixture(page);

    // Each node group contains a <text class="graph-node-label"> element.
    // .toBeVisible() confirms the element is not hidden by CSS.
    const labelLocators = [
      page.locator('[data-node-id="n1"] text.graph-node-label'),
      page.locator('[data-node-id="n2"] text.graph-node-label'),
      page.locator('[data-node-id="n3"] text.graph-node-label'),
    ];
    for (const label of labelLocators) {
      await expect(label).toBeVisible({ timeout: 4000 });
    }
  });

  test.describe("viewport stability", () => {
    // At each breakpoint: set the viewport, navigate, confirm the SVG is
    // present and there is no horizontal overflow (scrollWidth ≤ innerWidth).
    // The SVG uses viewBox + width:100%/height:auto so it never forces
    // horizontal scrolling.

    const viewports = [
      { label: "375px mobile", width: 375, height: 812 },
      { label: "768px tablet", width: 768, height: 1024 },
      { label: "1280px desktop", width: 1280, height: 800 },
    ] as const;

    for (const vp of viewports) {
      test(`${vp.label} — SVG present + no horizontal overflow`, async ({
        page,
      }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await gotoFixture(page);

        // SVG must be visible.
        const svg = page.locator("[data-graph-view] svg");
        await expect(svg).toBeVisible({ timeout: 4000 });

        // Verify the document body does not require horizontal scrolling.
        // `document.body.scrollWidth > window.innerWidth` indicates overflow.
        const hasHorizontalOverflow = await page.evaluate(
          () => document.body.scrollWidth > window.innerWidth,
        );
        expect(
          hasHorizontalOverflow,
          `Horizontal overflow detected at ${vp.width}px viewport`,
        ).toBe(false);
      });
    }
  });

  test("wcag2a/wcag2aa/wcag21a/wcag21aa — zero axe violations on fixture page", async ({
    page,
  }) => {
    await gotoFixture(page);

    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();

    if (results.violations.length > 0) {
      // Triage-visibility log — fires before the assertion so it always
      // appears when violations exist. `impact` is context only, not a gate.
      // eslint-disable-next-line no-console
      console.log(
        `[a11y] wcag2a/wcag2aa/wcag21a/wcag21aa violations on "/fixture/graph-view": ${results.violations.length}`,
        results.violations.map((v) => ({
          id: v.id,
          impact: v.impact,
          help: v.help,
          tags: v.tags,
        })),
      );
    }

    expect(
      results.violations,
      `axe-core reported ${results.violations.length} wcag2a/wcag2aa/wcag21a/wcag21aa violation(s) ` +
        `(strict gate — impact severity is NOT a filter): ` +
        JSON.stringify(
          results.violations.map((v) => ({
            id: v.id,
            impact: v.impact,
            help: v.help,
          })),
          null,
          2,
        ),
    ).toHaveLength(0);
  });

  test("no visible error elements after island hydration", async ({ page }) => {
    await gotoFixture(page);

    // SolidJS createResource swallows thrown errors and can render an error
    // pill while console.error stays clean. See smoke.spec.ts for rationale.
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toBeHidden({ timeout: 2000 });
  });
});
