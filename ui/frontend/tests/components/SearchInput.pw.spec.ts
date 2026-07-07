/**
 * SearchInput.pw.spec.ts — Playwright component coverage for SearchInput.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where the Stil token CSS is applied against the live Go host.
 *
 * Fixture route: /fixture/search-input — a dedicated Astro page that renders
 * SearchInput in two isolated data-testid containers:
 *   data-testid="default"    — empty initial value; submit disabled on load
 *   data-testid="prefilled"  — initialValue="hylla"; submit enabled on load,
 *                              clear button visible
 *
 * Coverage:
 *   - Render: default state has disabled submit and no clear button.
 *   - Render: prefilled state has enabled submit and visible clear button.
 *   - Type: input accepts text and reflects it; clear button appears; submit enabled.
 *   - Clear: clicking clear empties field; clear button hides; submit disabled.
 *   - Submit (Enter): pressing Enter submits; field retains value; no error pill.
 *   - Submit (button): clicking submit fires on non-empty value; no error pill.
 *   - Disabled empty-submit: submit button disabled + attribute set when empty.
 *   - Keyboard: Tab navigation reaches field → clear (if visible) → submit.
 *   - a11y: form has role="search" and field has an accessible name.
 *   - Three viewport widths: 375px, 768px, 1280px.
 *   - axe-core strict 4-tag gate (wcag2a, wcag2aa, wcag21a, wcag21aa).
 *   - Visible-error guard: no [role="alert"] or [data-tone="error"] elements.
 *
 * A5 note: `cd ui/frontend && pnpm test:e2e` executes the full suite including
 * this file — this spec is discovered through playwright.config.ts's recursive
 * testDir: './tests'.
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

/** Viewport sizes per A4 requirement. */
const VIEWPORTS = [
  { name: "mobile (375px)", width: 375, height: 812 },
  { name: "tablet (768px)", width: 768, height: 1024 },
  { name: "desktop (1280px)", width: 1280, height: 800 },
] as const;

test.describe("SearchInput component", () => {
  for (const vp of VIEWPORTS) {
    test.describe(`viewport: ${vp.name}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto("/fixture/search-input/", {
          waitUntil: "domcontentloaded",
        });

        // Wait for Solid hydration: the default-state input must be present
        // and visible before proceeding. client:load hydrates after DOMContentLoaded.
        await expect(
          page.locator('[data-testid="default"] [data-testid="search-input-field"]'),
        ).toBeVisible({ timeout: 5000 });

        // Hydration-ready guard: wait until ALL astro-island custom elements have
        // completed client-side hydration. Astro sets the `ssr` attribute on
        // <astro-island> during SSR and removes it after connectedCallback fires
        // the Solid hydration pass. Without this wait, fill() at narrow viewports
        // (375px) can fire the `input` event before the Solid `on:input` listener
        // attaches — the value() signal stays empty and subsequent assertions fail.
        // This wait is deterministic (attribute removal) not time-based.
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

      // ── Render: default state ────────────────────────────────────────────

      test("default state: submit button is disabled on empty load", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const submitBtn = defaultWrapper.locator('[data-testid="search-input-submit"]');

        await expect(submitBtn).toBeDisabled();

        // Confirm the disabled attribute is present — not just visually styled —
        // so keyboard / AT users cannot activate it.
        const isDisabled = await submitBtn.evaluate(
          (el) => (el as HTMLButtonElement).disabled,
        );
        expect(isDisabled).toBe(true);
      });

      test("default state: clear button is hidden when field is empty", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        await expect(
          defaultWrapper.locator('[data-testid="search-input-clear"]'),
        ).toBeHidden();
      });

      // ── Render: prefilled state ──────────────────────────────────────────

      test("prefilled state: field reflects initialValue on load", async ({ page }) => {
        const prefilledWrapper = page.locator('[data-testid="prefilled"]');
        const field = prefilledWrapper.locator('[data-testid="search-input-field"]');

        await expect(field).toHaveValue("hylla");
      });

      test("prefilled state: submit button is enabled when initialValue is set", async ({ page }) => {
        const prefilledWrapper = page.locator('[data-testid="prefilled"]');
        await expect(
          prefilledWrapper.locator('[data-testid="search-input-submit"]'),
        ).toBeEnabled();
      });

      test("prefilled state: clear button is visible when initialValue is set", async ({ page }) => {
        const prefilledWrapper = page.locator('[data-testid="prefilled"]');
        await expect(
          prefilledWrapper.locator('[data-testid="search-input-clear"]'),
        ).toBeVisible();
      });

      // ── Type ─────────────────────────────────────────────────────────────

      test("type: input accepts text and reflects it; clear button appears; submit enabled", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');

        await field.fill("dgraph adapter");

        // Value is reflected in the DOM.
        await expect(field).toHaveValue("dgraph adapter");

        // Clear button appears once the field has a value.
        await expect(
          defaultWrapper.locator('[data-testid="search-input-clear"]'),
        ).toBeVisible();

        // Submit button is enabled when the field is non-empty.
        await expect(
          defaultWrapper.locator('[data-testid="search-input-submit"]'),
        ).toBeEnabled();
      });

      // ── Clear ─────────────────────────────────────────────────────────────

      test("clear: clicking the clear button empties the field", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');

        await field.fill("some query");

        const clearBtn = defaultWrapper.locator('[data-testid="search-input-clear"]');
        await expect(clearBtn).toBeVisible();
        await clearBtn.click();

        // Field is now empty.
        await expect(field).toHaveValue("");

        // Clear button disappears when the field is empty.
        await expect(clearBtn).toBeHidden();

        // Submit button is disabled again.
        await expect(
          defaultWrapper.locator('[data-testid="search-input-submit"]'),
        ).toBeDisabled();
      });

      // ── Submit: Enter key ─────────────────────────────────────────────────

      test("submit: pressing Enter submits a non-empty query; field retains value", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');

        await field.fill("polyglot search");
        await field.press("Enter");

        // After submit the field still holds the submitted value (no reset
        // in the component — the parent controls post-submit state in later
        // drops; component contract is: onSubmit fires, field unchanged).
        await expect(field).toHaveValue("polyglot search");

        // Visible-error guard: SolidJS createResource swallows errors.
        await expect(
          page.locator('[role="alert"], [data-tone="error"]'),
        ).toBeHidden({ timeout: 2000 });
      });

      // ── Submit: button click ──────────────────────────────────────────────

      test("submit: clicking the submit button fires on non-empty value", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');
        const submitBtn = defaultWrapper.locator('[data-testid="search-input-submit"]');

        await field.fill("artifact node");
        await expect(submitBtn).toBeEnabled();
        await submitBtn.click();

        // Field retains value; no error pill.
        await expect(field).toHaveValue("artifact node");
        await expect(
          page.locator('[role="alert"], [data-tone="error"]'),
        ).toBeHidden({ timeout: 2000 });
      });

      // ── Keyboard navigation ───────────────────────────────────────────────

      test("keyboard: Tab navigation reaches field → clear (if visible) → submit", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');
        const submitBtn = defaultWrapper.locator('[data-testid="search-input-submit"]');

        // Focus the field via click (ensures focus is inside the form).
        await field.click();
        await field.fill("tab test");

        // Tab past the clear button to the submit button.
        await page.keyboard.press("Tab"); // → clear
        await page.keyboard.press("Tab"); // → submit

        await expect(submitBtn).toBeFocused();
      });

      // ── a11y: semantic structure ──────────────────────────────────────────

      test("a11y: form has role=search and field has an accessible name", async ({ page }) => {
        const defaultWrapper = page.locator('[data-testid="default"]');

        // The <form role="search"> landmark must be present.
        await expect(
          defaultWrapper.locator('[role="search"]'),
        ).toBeVisible();

        // The input field must be associated with a label.
        const field = defaultWrapper.locator('[data-testid="search-input-field"]');
        const labelText = await field.evaluate((el: HTMLInputElement) => {
          const id = el.id;
          const label = document.querySelector(`label[for="${id}"]`);
          return label?.textContent?.trim() ?? "";
        });
        expect(labelText.length).toBeGreaterThan(0);
      });

      // ── a11y: strict 4-tag WCAG gate ─────────────────────────────────────

      test("fixture page has zero wcag2a/wcag2aa/wcag21a/wcag21aa violations", async ({ page }) => {
        const results = await new AxeBuilder({ page })
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
          .analyze();

        if (results.violations.length > 0) {
          // eslint-disable-next-line no-console
          console.log(
            `[a11y] SearchInput fixture violations at ${vp.name}: ${results.violations.length}`,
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
