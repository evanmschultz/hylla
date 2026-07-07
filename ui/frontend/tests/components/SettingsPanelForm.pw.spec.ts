/**
 * SettingsPanelForm.pw.spec.ts — Playwright component-level spec for the
 * Settings panel form. Targets the Hylla Wails dev AssetServer at
 * http://localhost:34917 (configured via playwright.config.ts baseURL).
 *
 * Methodology reference: docs/wails-e2e-playwright-best-practices-2026-05-22.md
 * §11.4 + §12.
 *
 * Fixture route: /fixture/settings-panel-form — a dedicated Astro page that
 * mounts SettingsPanelForm directly with client:load and wraps it in a
 * data-testid="default" container. SettingsPanelForm has zero external props
 * and zero Wails IPC calls; all state is internal createSignal from DEFAULTS.
 *
 * This spec does NOT navigate to /settings — that route is owned by drop_018
 * and may or may not have the form wired depending on 18_4 completion state.
 * Using the fixture page decouples component coverage from route wiring.
 *
 * Live-backend rule: `mage uiDev` must be running before this suite executes.
 * Port 34917 is Hylla-specific. Never aim at the bare Astro standalone port
 * (4348) — Stil token CSS is absent there (see best-practices doc §2).
 *
 * Covered AC:
 *   A1 — fixture page at /fixture/settings-panel-form mounts form with no
 *        route coupling.
 *   A2 — component is prop-less and IPC-free; static fixture state is
 *        sufficient.
 *   A3 — keyboard navigation order within fieldsets.
 *   A4 — control-change without save/API side effect.
 *   A5 — responsive at 375px / 768px / 1280px.
 *   A6 — strict 4-tag WCAG axe gate (wcag2a, wcag2aa, wcag21a, wcag21aa).
 */

import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// ─── Constants ───────────────────────────────────────────────────────────────

/** Locator for the settings form root element. */
const FORM_SELECTOR = "form[aria-label='Settings']";

/** Strict axe tags — must match the 4-tag gate in a11y.spec.ts exactly. */
const AXE_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] as const;

/** Fixture route — component-scoped, NOT the /settings app route. */
const FIXTURE_ROUTE = "/fixture/settings-panel-form/";

// ─── Helpers ─────────────────────────────────────────────────────────────────

/**
 * Navigate to the fixture page and wait for the SettingsPanelForm to be
 * visible. This is the live-backend pre-flight shared by all tests in this
 * file.
 */
async function gotoFixture(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.goto(FIXTURE_ROUTE, { waitUntil: "domcontentloaded" });

  // Wait for the fixture heading to confirm the route rendered.
  await expect(page.locator(".fixture-heading")).toContainText(
    "SettingsPanelForm",
  );

  // Form is rendered by Solid (client:load island). Allow up to 5s for
  // SolidJS hydration to complete after DOMContentLoaded.
  await expect(page.locator(FORM_SELECTOR)).toBeVisible({ timeout: 5000 });

  // Hydration-ready guard: wait until ALL astro-island custom elements have
  // completed client-side hydration. Astro sets the `ssr` attribute on
  // <astro-island> during SSR and removes it after connectedCallback fires
  // the Solid hydration pass. Without this wait, fill() calls can fire
  // before Solid event listeners attach, leaving signal state stale.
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

  // Visible-error guard: SolidJS createResource swallows thrown errors and
  // can render an error pill while console.error stays clean. toBeHidden with
  // a timeout is the retrying form per methodology §11.2.
  await expect(
    page.locator('[role="alert"], [data-tone="error"]'),
  ).toBeHidden({ timeout: 2000 });
}

// ─── Tests ───────────────────────────────────────────────────────────────────

// ── A4: Control change without save side effect ───────────────────────────────

test.describe("SettingsPanelForm — control change without save side effect", () => {
  test("changing a text input fires no network request", async ({ page }) => {
    // Capture ALL outgoing requests during this test. Any network call made
    // after a form control change is a side-effect violation.
    const requests: string[] = [];
    page.on("request", (req) => {
      // Track URLs so the assertion message is clear if a request fires.
      requests.push(req.url());
    });

    await gotoFixture(page);

    // Drain the page-load requests that fired during navigation so we only
    // count anything new from control interactions.
    requests.length = 0;

    // Change the DGraph endpoint text input.
    const endpointInput = page.locator("#spf-dgraph-endpoint");
    await endpointInput.fill("myhost:9080");

    // Change the LLM model input.
    const modelInput = page.locator("#spf-llm-model");
    await modelInput.fill("claude-opus-4");

    // Toggle the TLS checkbox.
    const tlsCheckbox = page.locator("#spf-dgraph-tls");
    await tlsCheckbox.check();

    // Change the LLM provider select.
    const providerSelect = page.locator("#spf-llm-provider");
    await providerSelect.selectOption("anthropic");

    // Change the ingestion enrichment select.
    const enrichmentSelect = page.locator("#spf-enrichment");
    await enrichmentSelect.selectOption("partial_enrichment");

    // Allow a short idle period for any async side effects to manifest.
    await page.waitForTimeout(200);

    // Zero network requests must have fired from control interactions alone.
    // The form is a pure UI shell with no persistence side effect.
    expect(
      requests,
      `Expected zero network requests after control changes, but got: ${JSON.stringify(requests)}`,
    ).toHaveLength(0);

    // Verify Save button is now enabled (changes were detected by hasChanges()).
    const saveBtn = page.locator(".spf-btn--primary");
    await expect(saveBtn).not.toBeDisabled();

    // Clicking Save should also produce no network request.
    requests.length = 0;
    await saveBtn.click();
    await page.waitForTimeout(200);
    expect(
      requests,
      `Expected zero network requests after Save click, but got: ${JSON.stringify(requests)}`,
    ).toHaveLength(0);
  });

  test("Reset to defaults restores all fields and disables Save", async ({
    page,
  }) => {
    await gotoFixture(page);

    // Make a change to enable Save.
    await page.locator("#spf-dgraph-endpoint").fill("changed:9090");
    const saveBtn = page.locator(".spf-btn--primary");
    await expect(saveBtn).not.toBeDisabled();

    // Click Reset.
    await page.locator(".spf-btn--secondary").click();

    // After reset, Save should be disabled again (no pending changes).
    await expect(saveBtn).toBeDisabled();

    // Input value should be restored to the default value.
    await expect(page.locator("#spf-dgraph-endpoint")).toHaveValue(
      "localhost:9080",
    );
  });
});

// ── A3: Keyboard navigation order ────────────────────────────────────────────

test.describe("SettingsPanelForm — keyboard navigation", () => {
  test("Tab key traverses all form controls in logical DOM order", async ({
    page,
  }) => {
    await gotoFixture(page);

    const form = page.locator(FORM_SELECTOR);

    // Focus the first interactive control in the form. Clicking then tabbing
    // gives reliable traversal without depending on shell-chrome tab start.
    await page.locator("#spf-dgraph-endpoint").focus();

    // Expected focus order within the form (DOM order):
    // 1. #spf-dgraph-endpoint (text)
    // 2. #spf-dgraph-pool (number)
    // 3. #spf-dgraph-tls (checkbox)
    // 4. #spf-llm-provider (select)
    // 5. #spf-llm-key (password)
    // 6. #spf-llm-model (text)
    // 7. #spf-enrichment (select)
    // 8. #spf-ingestion-override (checkbox)
    // 9. .spf-btn--secondary (Reset button)
    // 10. .spf-btn--primary (Save button — disabled removes from tab order)

    const expectedIds = [
      "#spf-dgraph-endpoint",
      "#spf-dgraph-pool",
      "#spf-dgraph-tls",
      "#spf-llm-provider",
      "#spf-llm-key",
      "#spf-llm-model",
      "#spf-enrichment",
      "#spf-ingestion-override",
    ];

    // Verify starting focus position.
    await expect(form.locator("#spf-dgraph-endpoint")).toBeFocused();

    // Tab through each expected control.
    for (let i = 1; i < expectedIds.length; i++) {
      await page.keyboard.press("Tab");
      await expect(
        form.locator(expectedIds[i]),
        `Expected focus on ${expectedIds[i]} after ${i} Tab press(es)`,
      ).toBeFocused();
    }

    // One more Tab should reach the Reset button (always enabled/tabbable).
    await page.keyboard.press("Tab");
    await expect(
      form.locator(".spf-btn--secondary"),
      "Expected focus on Reset button after tabbing past all inputs",
    ).toBeFocused();
  });
});

// ── A5: Responsive layout ─────────────────────────────────────────────────────

test.describe("SettingsPanelForm — responsive layout", () => {
  const viewports: ReadonlyArray<{
    name: string;
    width: number;
    height: number;
  }> = [
    { name: "mobile 375px", width: 375, height: 812 },
    { name: "tablet 768px", width: 768, height: 1024 },
    { name: "desktop 1280px", width: 1280, height: 800 },
  ];

  for (const vp of viewports) {
    test(`form is visible and controls are reachable at ${vp.name}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await gotoFixture(page);

      const form = page.locator(FORM_SELECTOR);
      await expect(form).toBeVisible();

      // Every fieldset must be visible (no overflow hidden, no display:none).
      const fieldsets = form.locator("fieldset.spf-fieldset");
      await expect(fieldsets).toHaveCount(3);
      for (let i = 0; i < 3; i++) {
        await expect(fieldsets.nth(i)).toBeVisible();
      }

      // All labels must be visible (confirms readability at this viewport).
      const labels = form.locator("label.spf-label");
      const labelCount = await labels.count();
      expect(labelCount).toBeGreaterThanOrEqual(8);
      for (let i = 0; i < labelCount; i++) {
        await expect(labels.nth(i)).toBeVisible();
      }

      // All inputs and selects must be visible.
      const controls = form.locator("input, select");
      const controlCount = await controls.count();
      expect(controlCount).toBeGreaterThanOrEqual(7);
      for (let i = 0; i < controlCount; i++) {
        await expect(controls.nth(i)).toBeVisible();
      }

      // Action buttons must be visible.
      await expect(form.locator(".spf-btn--secondary")).toBeVisible();
      await expect(form.locator(".spf-btn--primary")).toBeVisible();
    });
  }
});

// ── A6: WCAG 2.1 AA accessibility gate ───────────────────────────────────────

test.describe("SettingsPanelForm — WCAG 2.1 AA accessibility gate", () => {
  const viewports: ReadonlyArray<{
    name: string;
    width: number;
    height: number;
  }> = [
    { name: "mobile 375px", width: 375, height: 812 },
    { name: "tablet 768px", width: 768, height: 1024 },
    { name: "desktop 1280px", width: 1280, height: 800 },
  ];

  for (const vp of viewports) {
    test(`fixture page has zero ${AXE_TAGS.join("/")} violations at ${vp.name}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await gotoFixture(page);

      const results = await new AxeBuilder({ page })
        .withTags([...AXE_TAGS])
        .analyze();

      if (results.violations.length > 0) {
        // Triage-visibility info-log. impact is for debugging only —
        // it is NOT used as a gate (see a11y.spec.ts for rationale).
        // eslint-disable-next-line no-console
        console.log(
          `[a11y] ${AXE_TAGS.join("/")} violations on "${FIXTURE_ROUTE}" (${vp.name}): ${results.violations.length}`,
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
        `axe-core reported ${results.violations.length} ${AXE_TAGS.join("/")} violation(s) ` +
          `at viewport ${vp.width}x${vp.height} ` +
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
  }
});
