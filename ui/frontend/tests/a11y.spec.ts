/**
 * a11y.spec.ts — axe-core accessibility baseline for the Hylla dashboard.
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12 — committed Playwright + axe-core a11y gate against the Hylla
 * Wails dev AssetServer at http://localhost:34917 (NOT the bare Astro
 * standalone on localhost:4348, which lacks the `window.go.main.App.*` IPC
 * bindings). Port 34917 is set via `wails dev -devserver localhost:34917` in
 * magefile.go UiDev — Wails' factory default 34115 collides with other
 * locally-running Wails apps (notably the dev's Tillsyn desktop app).
 *
 * Strict-gate rationale (R2, per QA falsification decision 2026-05-22, CE-4):
 *   axe-core exposes two INDEPENDENT dimensions on every violation:
 *     1. `tags`   — which rule set fired the violation (e.g. `wcag2a`,
 *                   `wcag2aa`, `wcag21a`, `best-practice`). Selecting tags
 *                   via `AxeBuilder.withTags(...)` chooses WHICH RULES RUN.
 *     2. `impact` — severity of an individual violation that fires
 *                   (∈ {minor, moderate, serious, critical}). `impact`
 *                   reports SEVERITY, NOT conformance level.
 *   These dimensions are orthogonal: a `wcag2aa`-tagged rule can fire with
 *   `impact: moderate` and still represent a real WCAG 2.1 AA defect. The
 *   R1 build filtered `impact === 'serious' || 'critical'`, which silently
 *   allowed `impact: moderate` WCAG A/AA violations to pass the build —
 *   the QA falsification pass on 2026-05-22 flagged this as CE-4: an impact-
 *   based gate is not a WCAG conformance gate.
 *
 *   R2 removes the impact gate entirely. The assertion is
 *   `expect(results.violations).toHaveLength(0)` after
 *   `.withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze()`.
 *   ANY violation in those tag families fails the build regardless of impact
 *   severity. This is the correct strict gate for the project's stated WCAG
 *   2.1 AA target.
 *
 *   For triage visibility, all violations are enumerated via `console.log`
 *   BEFORE the assertion so the log fires even when the assertion fails.
 *
 * Tags: `wcag2a` + `wcag2aa` (WCAG 2.0 Level A/AA) and `wcag21a` + `wcag21aa`
 * (WCAG 2.1 Level A/AA) — both tag families together cover the full WCAG 2.1
 * AA rule set. `wcag2a`/`wcag2aa` alone only trigger WCAG 2.0 rules; the
 * `wcag21a`/`wcag21aa` tags activate the additional WCAG 2.1-specific rules
 * (e.g. SC 1.3.4 Orientation, SC 2.5.3 Label in Name) that are absent from
 * the WCAG 2.0 tag family. Omitting them silently allows WCAG 2.1-only
 * violations to pass the build.
 */

import { expect, test } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

test.describe('a11y — dashboard route', () => {
  test('dashboard ("/") has zero wcag2a/wcag2aa/wcag21a/wcag21aa axe violations', async ({ page }) => {
    await page.goto('/', { waitUntil: 'domcontentloaded' });

    // Pre-flight: ensure the page has actually rendered before axe runs.
    // A bare DOMContentLoaded fires before Solid hydrates; waiting on the
    // visible Hylla heading guarantees the dashboard chrome is present.
    // Both assertions are required: toContainText() checks text content but
    // passes on hidden elements; toBeVisible() ensures the heading is
    // actually rendered in the viewport (not display:none / visibility:hidden).
    const heading = page.locator('main h1');
    await expect(heading).toContainText('Hylla');
    await expect(heading).toBeVisible();

    const results = await new AxeBuilder({ page })
      .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'])
      .analyze();

    if (results.violations.length > 0) {
      // Triage-visibility info-log. Emitted BEFORE the assertion so it
      // always runs when violations exist. `impact` is reported here for
      // debugging context only — it is NOT used as a gate (see Godoc).
      // eslint-disable-next-line no-console
      console.log(
        `[a11y] wcag2a/wcag2aa/wcag21a/wcag21aa violations on "/": ${results.violations.length}`,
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
});
