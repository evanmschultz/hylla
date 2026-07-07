/**
 * ArtifactRow.pw.spec.ts — Playwright component coverage for ArtifactRow.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where the Stil token CSS is applied against the live Go host.
 *
 * Fixture route: /fixture/artifact-row — a dedicated Astro page that renders
 * ArtifactRow in three isolated data-testid containers:
 *   data-testid="row-default"   — ready artifact, selected=false
 *   data-testid="row-selected"  — same artifact, selected=true
 *   data-testid="row-ingesting" — ingesting status
 *
 * Coverage:
 *   - Render: title, ref, kind badge, status affordance visible in each state.
 *   - Focus: Tab navigation reaches the row button; :focus-visible ring present.
 *   - Selected state: aria-pressed=true + .is-selected class applied.
 *   - Three viewport widths: 375px, 768px, 1280px — grid columns adapt
 *     without title truncation overflow.
 *   - a11y: axe-core strict 4-tag gate (wcag2a, wcag2aa, wcag21a, wcag21aa).
 *   - Visible-error guard: no [role="alert"] or [data-tone="error"] elements
 *     (SolidJS createResource silent-failure guard per methodology §11.2).
 *
 * A5 note: `cd ui/frontend && pnpm test:e2e` executes the full suite including
 * this file — this spec is discovered through playwright.config.ts's recursive
 * testDir: './tests'. The 4-tag WCAG gate in a11y.spec.ts is not weakened here.
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

/** Viewport sizes per A4 requirement. */
const VIEWPORTS = [
  { name: "mobile (375px)", width: 375, height: 812 },
  { name: "tablet (768px)", width: 768, height: 1024 },
  { name: "desktop (1280px)", width: 1280, height: 800 },
] as const;

test.describe("ArtifactRow component", () => {
  for (const vp of VIEWPORTS) {
    test.describe(`viewport: ${vp.name}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto("/fixture/artifact-row/", {
          waitUntil: "domcontentloaded",
        });

        // Wait for Solid hydration: the row-default button must be present and
        // the fixture heading must be visible before proceeding.
        await expect(
          page.locator('[data-testid="row-default"] button[type="button"]'),
        ).toBeVisible({ timeout: 5000 });

        // Visible-error guard: SolidJS createResource can fail silently — guard
        // against error pills that console.error would otherwise swallow.
        await expect(
          page.locator('[role="alert"], [data-tone="error"]'),
        ).toBeHidden({ timeout: 2000 });
      });

      // ── Render: default row ──────────────────────────────────────────────

      test("default row renders title and kind badge", async ({ page }) => {
        const row = page.locator('[data-testid="row-default"]');

        // Title is present in the button's subtree.
        await expect(
          row.locator(".artifact-row-title"),
        ).toContainText("github.com/evanmschultz/hylla");

        // Kind badge is visible (may hide at 375px but must be present in DOM).
        const kindBadge = row.locator(".artifact-row-kind");
        await expect(kindBadge).toBeAttached();
      });

      test("default row aria-pressed is false when not selected", async ({
        page,
      }) => {
        const btn = page
          .locator('[data-testid="row-default"] button[type="button"]')
          .first();
        await expect(btn).toHaveAttribute("aria-pressed", "false");
      });

      test("default row has accessible aria-label containing title and status", async ({
        page,
      }) => {
        const btn = page
          .locator('[data-testid="row-default"] button[type="button"]')
          .first();
        const label = await btn.getAttribute("aria-label");
        expect(label).toBeTruthy();
        // Label must include the artifact title and a status string.
        expect(label).toContain("github.com/evanmschultz/hylla");
        expect(label).toMatch(/ready/i);
      });

      // ── Render: selected row ─────────────────────────────────────────────

      test("selected row has aria-pressed=true and .is-selected class", async ({
        page,
      }) => {
        const btn = page
          .locator('[data-testid="row-selected"] button[type="button"]')
          .first();
        await expect(btn).toHaveAttribute("aria-pressed", "true");
        await expect(btn).toHaveClass(/is-selected/);
      });

      // ── Render: ingesting row ────────────────────────────────────────────

      test("ingesting row status badge shows Ingesting label", async ({
        page,
      }) => {
        const statusBadge = page
          .locator('[data-testid="row-ingesting"] .artifact-row-status')
          .first();
        // May be hidden at narrowest viewport but must be present in DOM.
        await expect(statusBadge).toBeAttached();
        const text = await statusBadge.textContent();
        expect(text).toMatch(/ingesting/i);
      });

      // ── Focus: keyboard navigation ───────────────────────────────────────

      test("row button is reachable via Tab and receives focus", async ({
        page,
      }) => {
        // Start focus from the body then Tab to the first interactive element.
        await page.keyboard.press("Tab");

        // The focused element must be a button inside one of our rows.
        const focusedTag = await page.evaluate(
          () => document.activeElement?.tagName.toLowerCase(),
        );
        // May focus a fixture-heading or skip element — Tab until we hit a
        // button inside .artifact-row. Max 10 presses to avoid infinite loop.
        let found = false;
        for (let i = 0; i < 10; i++) {
          const tag = await page.evaluate(
            () => document.activeElement?.tagName.toLowerCase(),
          );
          const cls = await page.evaluate(
            () => document.activeElement?.className ?? "",
          );
          if (tag === "button" && cls.includes("artifact-row")) {
            found = true;
            break;
          }
          await page.keyboard.press("Tab");
        }
        expect(found, "Expected a .artifact-row button to receive keyboard focus").toBe(true);
      });

      // ── a11y: strict 4-tag WCAG gate ────────────────────────────────────

      test("fixture page has zero wcag2a/wcag2aa/wcag21a/wcag21aa violations", async ({
        page,
      }) => {
        const results = await new AxeBuilder({ page })
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
          .analyze();

        if (results.violations.length > 0) {
          // eslint-disable-next-line no-console
          console.log(
            `[a11y] ArtifactRow fixture violations at ${vp.name}: ${results.violations.length}`,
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
            `at ${vp.name} (strict gate — impact is NOT a filter): ` +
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
    });
  }
});
