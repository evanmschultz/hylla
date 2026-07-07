/**
 * IngestProgressBar.pw.spec.ts — Playwright component coverage for
 * IngestProgressBar.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12. Targets the Wails AssetServer at http://localhost:34917 — the
 * only surface where the Stil token CSS is applied against the live Go host.
 *
 * Fixture route: /fixture/ingest-progress-bar — a dedicated Astro page that
 * renders IngestProgressBar in four isolated data-testid containers:
 *   data-testid="pending"  — pending state (indeterminate)
 *   data-testid="running"  — running with mid-progress (35%)
 *   data-testid="complete" — complete state (100%)
 *   data-testid="error"    — error state (48% frozen)
 *
 * Coverage:
 *   - A1: All 4 states render; label, track, status text visible per state.
 *   - A2: aria-valuenow absent for pending (indeterminate per ARIA 1.2 §6.6).
 *   - A3: aria-label, aria-valuemin, aria-valuemax, aria-valuenow, aria-valuetext
 *         present and correct on the progressbar element.
 *   - A4: Three viewport widths: 375px, 768px, 1280px — header row stacks at
 *         375px, aligns at 768px+; track fills component width; status row
 *         does not overflow.
 *   - A5: axe-core strict 4-tag gate (wcag2a, wcag2aa, wcag21a, wcag21aa).
 *   - A6: Visible-error guard: no [role="alert"] or [data-tone="error"] elements
 *         (SolidJS createResource silent-failure guard per methodology §11.2).
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

/** Viewport sizes per A4 requirement. */
const VIEWPORTS = [
  { name: "mobile (375px)", width: 375, height: 812 },
  { name: "tablet (768px)", width: 768, height: 1024 },
  { name: "desktop (1280px)", width: 1280, height: 800 },
] as const;

/** State testids as declared in the fixture page. */
const STATES = ["pending", "running", "complete", "error"] as const;
type StateId = (typeof STATES)[number];

// ── Navigation + hydration guard ──────────────────────────────────────────

/**
 * Navigate to the fixture and wait for SolidJS hydration.
 * The pending progressbar must be attached before any test assertion runs.
 */
async function gotoFixture(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.goto("/fixture/ingest-progress-bar/", {
    waitUntil: "domcontentloaded",
  });

  // Wait for the pending state's progressbar to be present — confirms Solid
  // hydration has completed for at least one island before proceeding.
  await expect(
    page.locator('[data-testid="pending"] [role="progressbar"]'),
  ).toBeVisible({ timeout: 5000 });

  // Visible-error guard: SolidJS createResource can fail silently — guard
  // against error pills that console.error would otherwise swallow.
  await expect(
    page.locator('[role="alert"], [data-tone="error"]'),
  ).toBeHidden({ timeout: 2000 });
}

// ── A1: State rendering ───────────────────────────────────────────────────

test.describe("IngestProgressBar — A1: state rendering", () => {
  test("pending state renders label, indeterminate track, and status text", async ({
    page,
  }) => {
    await gotoFixture(page);
    const root = page.locator('[data-testid="pending"]');
    await expect(root).toBeVisible();

    await expect(root.locator(".ipb-label")).toContainText(
      "Ingesting hylla/main",
    );

    const track = root.locator('[role="progressbar"]');
    await expect(track).toBeVisible();
    await expect(track).toHaveAttribute("aria-label", "Ingesting hylla/main");
    await expect(track).toHaveAttribute("aria-valuemin", "0");
    await expect(track).toHaveAttribute("aria-valuemax", "100");
    // aria-valuenow must be ABSENT for indeterminate (pending) per ARIA 1.2 §6.6
    await expect(track).not.toHaveAttribute("aria-valuenow");

    await expect(root.locator(".ipb-status-text")).toContainText("Queued");
    await expect(root.locator(".ipb-status-icon")).toHaveAttribute(
      "aria-hidden",
      "true",
    );
    // Percent label NOT rendered for pending state
    await expect(root.locator(".ipb-percent")).toHaveCount(0);
  });

  test("running state renders aria-valuenow + percent text + fill", async ({
    page,
  }) => {
    await gotoFixture(page);
    const root = page.locator('[data-testid="running"]');
    const track = root.locator('[role="progressbar"]');

    await expect(track).toHaveAttribute("aria-valuenow", "35");
    await expect(track).toHaveAttribute("aria-valuemin", "0");
    await expect(track).toHaveAttribute("aria-valuemax", "100");
    await expect(track).toHaveAttribute("aria-valuetext", "35% — Ingesting");

    await expect(root.locator(".ipb-status-text")).toContainText("Ingesting");
    await expect(root.locator(".ipb-status-icon")).toContainText("…");
    await expect(root.locator(".ipb-percent")).toContainText("35%");

    const fill = root.locator(".ipb-fill");
    await expect(fill).toBeVisible();
    const box = await fill.boundingBox();
    expect(box?.width).toBeGreaterThan(0);
  });

  test("complete state renders aria-valuenow=100 + success text + icon", async ({
    page,
  }) => {
    await gotoFixture(page);
    const root = page.locator('[data-testid="complete"]');
    const track = root.locator('[role="progressbar"]');

    await expect(track).toHaveAttribute("aria-valuenow", "100");
    await expect(track).toHaveAttribute(
      "aria-valuetext",
      "100% — Complete",
    );

    await expect(root.locator(".ipb-status-icon")).toContainText("✓");
    await expect(root.locator(".ipb-status-text")).toContainText("Complete");
    await expect(root.locator(".ipb-percent")).toContainText("100%");

    // Fill must span the full track width at 100%
    const fill = root.locator(".ipb-fill");
    const trackEl = root.locator(".ipb-track");
    const fillBox = await fill.boundingBox();
    const trackBox = await trackEl.boundingBox();
    expect(fillBox?.width).toBeCloseTo(trackBox?.width ?? 0, 0);
  });

  test("error state renders aria-valuenow + error text + icon", async ({
    page,
  }) => {
    await gotoFixture(page);
    const root = page.locator('[data-testid="error"]');
    const track = root.locator('[role="progressbar"]');

    await expect(track).toHaveAttribute("aria-valuenow", "48");
    await expect(track).toHaveAttribute("aria-valuetext", "48% — Error");

    await expect(root.locator(".ipb-status-icon")).toContainText("✗");
    await expect(root.locator(".ipb-status-text")).toContainText("Error");
    await expect(root.locator(".ipb-percent")).toContainText("48%");
  });
});

// ── A2 / A3: Accessible name and value ───────────────────────────────────

test.describe("IngestProgressBar — A2/A3: accessible name and value", () => {
  test("progressbar role is present on each state's track element", async ({
    page,
  }) => {
    await gotoFixture(page);
    for (const id of STATES) {
      await expect(
        page.locator(`[data-testid="${id}"] [role="progressbar"]`),
      ).toBeAttached();
    }
  });

  test("aria-label matches the label prop on the track element", async ({
    page,
  }) => {
    await gotoFixture(page);
    for (const id of STATES) {
      await expect(
        page.locator(`[data-testid="${id}"] [role="progressbar"]`),
      ).toHaveAttribute("aria-label", "Ingesting hylla/main");
    }
  });

  test("aria-valuemin is 0 and aria-valuemax is 100 on all states", async ({
    page,
  }) => {
    await gotoFixture(page);
    for (const id of STATES) {
      const track = page.locator(
        `[data-testid="${id}"] [role="progressbar"]`,
      );
      await expect(track).toHaveAttribute("aria-valuemin", "0");
      await expect(track).toHaveAttribute("aria-valuemax", "100");
    }
  });

  test("count row has an aria-label pairing processed/total for running", async ({
    page,
  }) => {
    await gotoFixture(page);
    await expect(
      page.locator('[data-testid="running"] .ipb-count'),
    ).toHaveAttribute("aria-label", "42 of 120 items");
  });

  test("status icon is aria-hidden on all states (non-text cue)", async ({
    page,
  }) => {
    await gotoFixture(page);
    for (const id of STATES) {
      await expect(
        page.locator(`[data-testid="${id}"] .ipb-status-icon`),
      ).toHaveAttribute("aria-hidden", "true");
    }
  });
});

// ── A4: Responsive layout ─────────────────────────────────────────────────

test.describe("IngestProgressBar — A4: responsive layout", () => {
  for (const vp of VIEWPORTS) {
    test.describe(`viewport: ${vp.name}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await gotoFixture(page);
      });

      /**
       * At 375px the header row must stack (label above count).
       * Triggered by `@media (max-width: 420px)` in IngestProgressBar.css.
       */
      if (vp.width === 375) {
        test("375px: header label and count stack vertically", async ({
          page,
        }) => {
          const label = page.locator(
            '[data-testid="running"] .ipb-label',
          );
          const count = page.locator(
            '[data-testid="running"] .ipb-count',
          );
          await expect(label).toBeVisible();
          await expect(count).toBeVisible();

          const labelBox = await label.boundingBox();
          const countBox = await count.boundingBox();

          // Stacked: label bottom edge is at or above count top edge (+4px tolerance).
          expect(
            (labelBox?.y ?? 0) + (labelBox?.height ?? 0),
          ).toBeLessThanOrEqual((countBox?.y ?? 0) + 4);
        });
      }

      /**
       * At 768px+ label and count are on the same horizontal row.
       */
      if (vp.width >= 768) {
        test(`${vp.width}px: header label and count are on the same row`, async ({
          page,
        }) => {
          const label = page.locator(
            '[data-testid="running"] .ipb-label',
          );
          const count = page.locator(
            '[data-testid="running"] .ipb-count',
          );
          await expect(label).toBeVisible();
          await expect(count).toBeVisible();

          const labelBox = await label.boundingBox();
          const countBox = await count.boundingBox();

          const labelMidY =
            (labelBox?.y ?? 0) + (labelBox?.height ?? 0) / 2;
          const countMidY =
            (countBox?.y ?? 0) + (countBox?.height ?? 0) / 2;

          // Midpoints within 8px → same row.
          expect(Math.abs(labelMidY - countMidY)).toBeLessThanOrEqual(8);
        });
      }

      /**
       * At 1280px the component stays compact (max-width cap — does not fill
       * the entire viewport width).
       */
      if (vp.width === 1280) {
        test("1280px: component does not over-expand beyond max-width", async ({
          page,
        }) => {
          const root = page.locator('[data-testid="complete"] .ipb-root');
          await expect(root).toBeVisible();

          const box = await root.boundingBox();
          // ipb-root max-width is 560px — root width must be significantly
          // less than viewport width.
          expect(box?.width ?? 1281).toBeLessThanOrEqual(640);
        });
      }

      /**
       * At every breakpoint the progress track fills the full component width.
       */
      test("progress track fills component width", async ({ page }) => {
        const root = page.locator('[data-testid="running"] .ipb-root');
        const track = page.locator('[data-testid="running"] .ipb-track');

        const rootBox = await root.boundingBox();
        const trackBox = await track.boundingBox();

        // Track width within 2px of root width (accounting for padding).
        expect(
          Math.abs((trackBox?.width ?? 0) - (rootBox?.width ?? 0)),
        ).toBeLessThanOrEqual(2);
      });

      /**
       * Status row text does not overflow at any breakpoint.
       */
      test("status row does not overflow horizontally", async ({ page }) => {
        const root = page.locator('[data-testid="running"] .ipb-root');
        const statusRow = page.locator(
          '[data-testid="running"] .ipb-status',
        );

        const rootBox = await root.boundingBox();
        const statusBox = await statusRow.boundingBox();

        const rootRight = (rootBox?.x ?? 0) + (rootBox?.width ?? 0);
        const statusRight = (statusBox?.x ?? 0) + (statusBox?.width ?? 0);
        expect(statusRight).toBeLessThanOrEqual(rootRight + 1);
      });
    });
  }
});

// ── A5: axe 4-tag WCAG gate ───────────────────────────────────────────────

test.describe("IngestProgressBar — A5: axe strict 4-tag gate", () => {
  for (const vp of VIEWPORTS) {
    test(`fixture page has zero wcag2a/wcag2aa/wcag21a/wcag21aa violations at ${vp.name}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await gotoFixture(page);

      const results = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
        .analyze();

      if (results.violations.length > 0) {
        // eslint-disable-next-line no-console
        console.log(
          `[a11y] IngestProgressBar fixture violations at ${vp.name}: ${results.violations.length}`,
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
  }
});

// ── A6: Visible-error guard ────────────────────────────────────────────────
// Covered in gotoFixture() above — no [role="alert"] or [data-tone="error"]
// elements may be visible after hydration. This dedicated test runs the guard
// explicitly so it appears in the report as a named AC item.

test("A6: no visible error alerts after hydration on all states", async ({
  page,
}) => {
  await gotoFixture(page);

  // Guard fires on every state's container.
  for (const id of STATES) {
    const container = page.locator(`[data-testid="${id}"]`);
    await expect(container).toBeVisible();
    await expect(
      container.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
  }
});
