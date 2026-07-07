/**
 * SearchResultRow.pw.spec.ts — Playwright component coverage for SearchResultRow.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where the Stil token CSS is applied against the live Go host.
 *
 * Fixture route: /fixture/search-result-row — a dedicated Astro page that
 * renders SearchResultRow in three isolated data-testid containers:
 *   data-testid="row-default"   — standard result, selected=false, with summary
 *   data-testid="row-selected"  — same result, selected=true
 *   data-testid="row-nosummary" — result without optional summary field
 *
 * Coverage (per AC A2 / A4 / A5):
 *   - Render: title, source, kind badge, score, action button visible in DOM.
 *   - Summary: present in default/selected rows, absent in no-summary row.
 *   - Selected state: .is-selected class applied to row-selected container.
 *   - Focus: Tab navigation reaches the action button; Enter activates it.
 *   - Three viewport widths: 375px, 768px, 1280px — layout adapts without
 *     action button becoming unreachable or title overflowing its container.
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

test.describe("SearchResultRow component", () => {
  for (const vp of VIEWPORTS) {
    test.describe(`viewport: ${vp.name}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto("/fixture/search-result-row/", {
          waitUntil: "domcontentloaded",
        });

        // Wait for Solid hydration: the default row's action button must be
        // present and visible before any assertion runs.
        await expect(
          page.locator('[data-testid="row-default"] button.search-result-action'),
        ).toBeVisible({ timeout: 5000 });

        // Visible-error guard: SolidJS createResource can fail silently —
        // guard against error pills that console.error would otherwise swallow.
        await expect(
          page.locator('[role="alert"], [data-tone="error"]'),
        ).toBeHidden({ timeout: 2000 });
      });

      // ── Render: default row ────────────────────────────────────────────────

      test("default row renders title, kind badge, score, and source", async ({
        page,
      }) => {
        const row = page.locator('[data-testid="row-default"]');

        // Title (inside .search-result-title)
        await expect(row.locator(".search-result-title")).toContainText(
          "Adapter.Search",
        );

        // Kind badge — may be hidden at 375px via CSS but must be in DOM.
        const kindBadge = row.locator(".search-result-kind");
        await expect(kindBadge).toBeAttached();

        // Score — always visible regardless of viewport
        await expect(row.locator(".search-result-score")).toContainText("87%");

        // Source
        await expect(row.locator(".search-result-source")).toContainText(
          "github.com/evanmschultz/hylla",
        );
      });

      test("default row renders summary text", async ({ page }) => {
        const summary = page
          .locator('[data-testid="row-default"] .search-result-summary')
          .first();
        await expect(summary).toBeAttached();
        await expect(summary).toContainText("hybrid keyword");
      });

      test("default row action button has accessible aria-label containing title", async ({
        page,
      }) => {
        const btn = page
          .locator('[data-testid="row-default"] button.search-result-action')
          .first();
        const label = await btn.getAttribute("aria-label");
        expect(label).toBeTruthy();
        expect(label).toContain("Adapter.Search");
      });

      // ── Render: selected row ───────────────────────────────────────────────

      test("selected row has .is-selected class on the row element", async ({
        page,
      }) => {
        const row = page
          .locator('[data-testid="row-selected"] .search-result-row')
          .first();
        await expect(row).toHaveClass(/is-selected/);
      });

      // ── Render: no-summary row ─────────────────────────────────────────────

      test("no-summary row omits the .search-result-summary element", async ({
        page,
      }) => {
        // The summary span must not be present when `summary` prop is not passed.
        const summary = page.locator(
          '[data-testid="row-nosummary"] .search-result-summary',
        );
        await expect(summary).toHaveCount(0);
      });

      test("no-summary row still renders title and score", async ({ page }) => {
        const row = page.locator('[data-testid="row-nosummary"]');
        await expect(row.locator(".search-result-title")).toBeAttached();
        await expect(row.locator(".search-result-score")).toBeAttached();
      });

      // ── Focus: keyboard navigation ─────────────────────────────────────────

      test("action button is reachable via Tab and receives focus", async ({
        page,
      }) => {
        // Tab from body until we reach a .search-result-action button.
        // Max 15 presses to avoid infinite loop on deep fixture layout.
        let found = false;
        for (let i = 0; i < 15; i++) {
          await page.keyboard.press("Tab");
          const tag = await page.evaluate(
            () => document.activeElement?.tagName.toLowerCase(),
          );
          const cls = await page.evaluate(
            () => document.activeElement?.className ?? "",
          );
          if (tag === "button" && cls.includes("search-result-action")) {
            found = true;
            break;
          }
        }
        expect(found, "Expected a .search-result-action button to receive keyboard focus via Tab").toBe(true);
      });

      test("Enter key activates the focused action button", async ({ page }) => {
        // Navigate to the first action button via Tab.
        let found = false;
        for (let i = 0; i < 15; i++) {
          await page.keyboard.press("Tab");
          const tag = await page.evaluate(
            () => document.activeElement?.tagName.toLowerCase(),
          );
          const cls = await page.evaluate(
            () => document.activeElement?.className ?? "",
          );
          if (tag === "button" && cls.includes("search-result-action")) {
            found = true;
            break;
          }
        }
        expect(found, "Tab must reach a .search-result-action button before Enter test").toBe(true);

        // Attach a click-listener via evaluate to confirm activation.
        await page.evaluate(() => {
          const btn = document.activeElement as HTMLButtonElement | null;
          if (btn) {
            btn.addEventListener("click", () => {
              btn.setAttribute("data-activated", "true");
            });
          }
        });

        await page.keyboard.press("Enter");

        // Verify the click fired.
        const activated = await page.evaluate(() =>
          document.activeElement?.getAttribute("data-activated"),
        );
        expect(activated).toBe("true");
      });

      // ── Layout: no overflow at this viewport ───────────────────────────────

      test("row does not overflow its fixture-list container", async ({
        page,
      }) => {
        const list = page
          .locator('[data-testid="row-default"]')
          .first();
        const li = list.locator(".search-result-row").first();

        const listBox = await list.boundingBox();
        const liBox = await li.boundingBox();

        if (listBox && liBox) {
          // Allow 2px tolerance for rounding.
          expect(liBox.width).toBeLessThanOrEqual(listBox.width + 2);
        }
      });

      test("action button remains visible at this viewport", async ({
        page,
      }) => {
        const btn = page
          .locator('[data-testid="row-default"] button.search-result-action')
          .first();
        await expect(btn).toBeVisible();
      });

      // ── a11y: strict 4-tag WCAG gate ──────────────────────────────────────

      test("fixture page has zero wcag2a/wcag2aa/wcag21a/wcag21aa violations", async ({
        page,
      }) => {
        const results = await new AxeBuilder({ page })
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
          .analyze();

        if (results.violations.length > 0) {
          // Triage-visibility log — emitted before assertion so it always fires.
          // eslint-disable-next-line no-console
          console.log(
            `[a11y] SearchResultRow fixture violations at ${vp.name}: ${results.violations.length}`,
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
