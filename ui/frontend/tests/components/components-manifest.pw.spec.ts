/**
 * components-manifest.pw.spec.ts — Playwright aggregation manifest for component fixtures.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where the Stil token CSS is applied against the live Go host.
 *
 * Purpose: Coverage aggregation manifest that exercises the 6 shipped component
 * fixtures at representative breakpoints (375px, 768px, 1280px) to prove the
 * component set renders stably across viewports without console errors or silent
 * Solid resource failures (error pills). This manifest DOES NOT re-test each
 * component's internals — that belongs to per-component specs (ArtifactRow.pw.spec.ts,
 * etc.). Instead, it provides smoke coverage and accessible-name verification across
 * the entire component set.
 *
 * Fixtures:
 *   - /fixture/artifact-row        — ArtifactRow component
 *   - /fixture/search-input        — SearchInput component
 *   - /fixture/search-result-row   — SearchResultRow component
 *   - /fixture/graph-view          — GraphView component (stub)
 *   - /fixture/ingest-progress-bar — IngestProgressBar component
 *   - /fixture/settings-panel-form — SettingsPanelForm component
 *
 * A5 note: `cd ui/frontend && pnpm test:e2e` executes the full suite including
 * this file — this spec is discovered through playwright.config.ts's recursive
 * testDir: './tests'. The 4-tag WCAG gate in a11y.spec.ts is not weakened here.
 */

import { expect, test } from "@playwright/test";

/** Viewport sizes per A4 requirement. */
const VIEWPORTS = [
  { name: "mobile (375px)", width: 375, height: 812 },
  { name: "tablet (768px)", width: 768, height: 1024 },
  { name: "desktop (1280px)", width: 1280, height: 800 },
] as const;

/** Component fixtures to exercise. */
const COMPONENTS = [
  {
    name: "ArtifactRow",
    path: "/fixture/artifact-row/",
    locator: '[data-testid="row-default"] button[type="button"]',
    accessible: "artifact row button with accessible label",
  },
  {
    name: "SearchInput",
    path: "/fixture/search-input/",
    locator: '[data-testid="default"] [role="search"]',
    accessible: "search form with role=search",
  },
  {
    name: "SearchResultRow",
    path: "/fixture/search-result-row/",
    locator: '[data-testid="row-default"] button.search-result-action',
    accessible: "search result action button with aria-label",
  },
  {
    name: "GraphView",
    path: "/fixture/graph-view/",
    locator: "[role=img]",
    accessible: "graph SVG with role=img and aria-labelledby",
  },
  {
    name: "IngestProgressBar",
    path: "/fixture/ingest-progress-bar/",
    locator: '[data-testid="pending"] [role="progressbar"]',
    accessible: "progress bar with role=progressbar",
  },
  {
    name: "SettingsPanelForm",
    path: "/fixture/settings-panel-form/",
    locator: 'form[aria-label="Settings"]',
    accessible: "settings form with aria-label and fieldsets",
  },
] as const;

test.describe("Component Fixtures Manifest", () => {
  for (const vp of VIEWPORTS) {
    test.describe(`viewport: ${vp.name}`, () => {
      for (const component of COMPONENTS) {
        test.describe(`${component.name}`, () => {
          test.beforeEach(async ({ page }) => {
            await page.setViewportSize({ width: vp.width, height: vp.height });
            await page.goto(component.path, {
              waitUntil: "domcontentloaded",
            });

            // Wait for Solid hydration: the representative locator must be visible.
            // Timeout matches per-component spec timing.
            await expect(page.locator(component.locator)).toBeVisible({
              timeout: 5000,
            });

            // Hydration-ready guard: wait until ALL astro-island custom elements have
            // completed client-side hydration. Astro sets the `ssr` attribute on
            // <astro-island> during SSR and removes it after connectedCallback fires
            // the Solid hydration pass. This deterministic wait prevents race conditions
            // on input fill() at narrow viewports (375px).
            await page.waitForFunction(
              () => {
                const islands = document.querySelectorAll("astro-island");
                return (
                  islands.length > 0 &&
                  Array.from(islands).every((i) => !i.hasAttribute("ssr"))
                );
              },
              { timeout: 5000 },
            );

            // Visible-error guard: SolidJS createResource can fail silently — guard
            // against error pills that console.error would otherwise swallow.
            await expect(
              page.locator('[role="alert"], [data-tone="error"]'),
            ).toBeHidden({ timeout: 2000 });
          });

          test(`renders stably at ${vp.name}`, async ({ page }) => {
            // Representative locator is visible.
            const element = page.locator(component.locator);
            await expect(element).toBeVisible();

            // Element has bounding box (not hidden by overflow or layout).
            const box = await element.boundingBox();
            expect(box).toBeTruthy();
            if (box) {
              expect(box.width).toBeGreaterThan(0);
              expect(box.height).toBeGreaterThan(0);
            }
          });

          test(`has no console errors at ${vp.name}`, async ({ page }) => {
            // Collect console errors and verify zero.
            const errors: Array<{ type: string; text: string }> = [];
            page.on("console", (msg) => {
              if (msg.type() === "error") {
                errors.push({ type: msg.type(), text: msg.text() });
              }
            });

            // Re-navigate to trigger fresh load and collect errors.
            await page.reload({ waitUntil: "domcontentloaded" });

            expect(
              errors,
              `Expected 0 console errors at ${vp.name} on ${component.name}; got: ${JSON.stringify(errors)}`,
            ).toHaveLength(0);
          });

          test(`has no visible error alerts at ${vp.name}`, async ({ page }) => {
            const errorElements = await page
              .locator('[role="alert"], [data-tone="error"]')
              .all();

            expect(
              errorElements,
              `Expected 0 visible error elements ([role="alert"] or [data-tone="error"]) at ${vp.name} on ${component.name}; got count: ${errorElements.length}`,
            ).toHaveLength(0);
          });

          test(`accessible names are present for ${component.accessible} at ${vp.name}`, async ({
            page,
          }) => {
            // Light smoke check: verify the fixture includes accessible content
            // (label association, aria-label, role, etc.).
            const element = page.locator(component.locator).first();
            const accessibleName = await element.evaluate((el: Element) => {
              const label = (el as HTMLElement).getAttribute("aria-label") ||
                (el as HTMLElement).getAttribute("aria-labelledby") ||
                (el as HTMLElement).textContent?.trim() || "";
              return label;
            });

            expect(
              accessibleName.length,
              `Expected non-empty accessible name for ${component.name} at ${vp.name}; element: ${component.locator}`,
            ).toBeGreaterThan(0);
          });
        });
      }
    });
  }
});
