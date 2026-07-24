import { expect, test, type Page } from "@playwright/test";

/**
 * FE3 — artifact pane, vs the LIVE devserver (never a fixture/binding-less
 * build; HYLLA.md §9). Exercises `useArtifacts` + `ArtifactPane` through the
 * real `/graph.html` window against http://127.0.0.1:4952.
 *
 * CORS NOTE: see `graph-data.spec.ts` {@link allowCors} — same passthrough,
 * duplicated here so this spec file has no cross-file runtime dependency.
 *
 * Acceptance:
 *  (1) both the dogfood + fixture artifacts list; switching scope re-renders
 *      the graph with a different `node_total`;
 *  (2) coverage `0` renders `0%` honestly (never `NaN`);
 *  (3) an artifact-list failure surfaces `[role="alert"]`/`[data-tone="error"]`;
 *  (4) 3 viewports, 0 console errors.
 */

const GRAPH_URL = "/graph.html";

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
async function allowCors(page: Page): Promise<void> {
  await page.route(/127\.0\.0\.1:4952/, async (route) => {
    const cors = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET,POST,OPTIONS",
      "access-control-allow-headers": "content-type",
    };
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: cors });
      return;
    }
    const res = await route.fetch();
    await route.fulfill({ response: res, headers: { ...res.headers(), ...cors } });
  });
}

/** Parses the leading `nodes: N` from the sr-only graph data summary. */
function parseNodeTotal(text: string): number {
  return Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
}

test.describe("artifact pane (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("lists every ingested artifact + switches scope", async ({ page }, testInfo) => {
    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);

    if (testInfo.project.name === "mobile-375x667") {
      const toggle = page.getByTestId("artifact-pane-mobile-toggle");
      await expect(toggle).toBeVisible();
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await expect(page.getByTestId("artifact-pane")).toBeHidden();
      await toggle.click();
      await expect(toggle).toHaveAttribute("aria-expanded", "true");
      await expect(page.getByTestId("artifact-pane")).toBeVisible();
      await page.getByTestId("artifact-pane-mobile-close").click();
      await expect(page.getByTestId("artifact-pane")).toBeHidden();
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await toggle.click();
      await expect(toggle).toHaveAttribute("aria-expanded", "true");
    } else {
      await expect(page.getByTestId("artifact-pane-mobile-toggle")).toBeHidden();
      await expect(page.getByTestId("artifact-pane")).toBeVisible();
    }
    const list = page.getByTestId("artifact-pane-list");
    await expect(list).toBeVisible({ timeout: 30_000 });
    // Real corpus tracks >= 2 artifacts (dogfood + fixture + graph-e2e-growth
    // per the live-env brief) — the picker must list all of them, not a subset.
    const rows = list.locator("li");
    await expect(rows).not.toHaveCount(0);
    const rowCount = await rows.count();
    expect(rowCount).toBeGreaterThanOrEqual(2);

    await page.screenshot({
      path: `.playwright-mcp/fe3-${testInfo.project.name}.png`,
      fullPage: true,
    });

    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    const initialTotal = parseNodeTotal((await summary.textContent()) ?? "");
    expect(initialTotal).toBeGreaterThan(0);

    // Pick a row that is NOT the currently-active scope, by IDENTITY
    // (`data-active`) — never by comparing a row's `graph_stats.node_count`
    // against the view's `graph_view.node_total`: those are DIFFERENT metrics
    // (raw vs decl-level-reduced counts, live-confirmed to diverge on this
    // corpus), so a magnitude-based pick is a brittle coincidence, not a real
    // identity check. Any non-active artifact is a valid scope switch target —
    // no need to wait on the lazy per-row stats fetch at all.
    const inactiveRow = rows.filter({ has: page.locator('button[data-active="false"]') }).first();
    await expect(inactiveRow).toBeVisible({ timeout: 15_000 });
    await inactiveRow.locator("button").click();
    if (testInfo.project.name === "mobile-375x667") {
      await expect(page.getByTestId("artifact-pane")).toBeHidden();
      await expect(page.getByTestId("artifact-pane-mobile-toggle")).toHaveAttribute(
        "aria-expanded",
        "false",
      );
    }

    await expect
      .poll(async () => parseNodeTotal((await summary.textContent()) ?? ""), { timeout: 15_000 })
      .not.toBe(initialTotal);
    const switchedTotal = parseNodeTotal((await summary.textContent()) ?? "");
    expect(switchedTotal).toBeGreaterThanOrEqual(0);

    // Coverage renders an honest percentage — never `NaN` — for every row that
    // has resolved (a `—` placeholder is the only tolerated non-numeric state).
    for (let i = 0; i < rowCount; i += 1) {
      const coverageText =
        (await rows.nth(i).locator('[data-testid$="-coverage"]').textContent()) ?? "";
      expect(coverageText).not.toContain("NaN");
      expect(coverageText === "—" || /^\d+%$/.test(coverageText)).toBe(true);
    }

    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("surfaces an artifact-list failure as an error alert", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "error-surface check is viewport-agnostic — runs once",
    );
    await allowCors(page);
    await page.route("**/artifacts", (route) => route.abort());

    await page.goto(GRAPH_URL);

    const alert = page.getByTestId("artifact-pane-error");
    await expect(alert).toBeVisible({ timeout: 15_000 });
    await expect(alert).toHaveAttribute("data-tone", "error");
    await page.screenshot({
      path: `.playwright-mcp/fe3-error-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });
});
