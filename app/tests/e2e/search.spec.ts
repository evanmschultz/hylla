import { expect, test, type Page } from "@playwright/test";

/**
 * FE2 — search pane (SEARCH-FIRST, SPEC §1.1.23) vs the LIVE devserver's exact
 * 65,275-declaration hylla@main view (never a fixture/binding-less build;
 * HYLLA.md §9). Drives the real `/graph.html` Cosmos canvas + the mounted
 * {@link SearchPane} against http://127.0.0.1:4952.
 *
 * Scope is deep-linked to the `hylla-fixture/hylla-model@main` artifact (~3.8k
 * nodes) so the decl-level view + scoped search hit a KNOWN-populated graph
 * deterministically and light enough under three parallel viewport projects.
 * The devserver's native `dev_cors` layer owns ACAO; no test-side response
 * re-serving or header injection remains.
 *
 * Membership is proved from the live `graph_view` product response; the narrow
 * DEV `window.__hyllaCosmos` seam exposes only readiness, camera data, and a
 * derived point screen position. Search focus therefore proves the real
 * capability without leaking renderer methods.
 *
 * Acceptance:
 *  (1) a query returns hits; clicking a hit that is on-canvas selects it (store)
 *      AND flies the camera to it (`k` → GraphCanvas `FOCUS_SCALE`);
 *  (2) a truncated page shows load-more w/ honest counts (grows on click); a
 *      drained page shows none;
 *  (3) a backend error surfaces `[role="alert"]`/`[data-tone="error"]`; an empty
 *      result set shows an explicit empty state (never blank);
 *  (4) 3 viewports (config projects), 0 console errors.
 */

const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture%2Fhylla-model&branch=main";
const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const SEARCH_ARTIFACT = {
  artifact_id: "hylla-fixture/hylla-model",
  branch: "main",
};
/** Current GraphCanvas product focus target (`FOCUS_SCALE`). */
const FOCUS_SCALE = 3;

/** Narrow, data-only DEV seam; no renderer instance escapes. */
interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  getCamera(): { x: number; y: number; k: number };
  getPointScreenPosition(id: string): { x: number; y: number } | null;
}
type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

/** Collects console.error text; asserted 0 at end (errors are a hard fail, §9). */
function trackConsoleErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Navigate and wait until the live projection reaches Cosmos. */
async function bootGraph(page: Page): Promise<void> {
  await page.goto(GRAPH_URL);
  await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("search-pane")).toBeVisible();
  await page.waitForFunction(
    () => (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
    undefined,
    { timeout: 20_000 },
  );
}

/** Type a query into the search box (fires the debounced search). */
async function typeQuery(page: Page, q: string): Promise<void> {
  const input = page.getByTestId("search-input");
  await input.fill(q);
}

test.describe("FE2 search pane vs live corpus", () => {
  test("query returns hits; clicking an on-canvas hit selects + focuses it", async ({
    page,
    request,
  }, testInfo) => {
    test.setTimeout(90_000);
    const errors = trackConsoleErrors(page);
    await bootGraph(page);
    if (testInfo.project.name === "mobile-375x667") {
      await expect(page.getByTestId("artifact-pane-mobile-toggle")).toBeVisible();
      await expect(page.getByTestId("artifact-pane")).toBeHidden();
    }

    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-results")).toBeVisible({ timeout: 10_000 });
    const hitCount = await page.getByTestId("search-hit").count();
    expect(hitCount).toBeGreaterThan(0);

    // Search spans the whole scope while the canvas renders a decl-level subset.
    // Prove membership from the live product graph_view response, never from a
    // renderer object or a test-only coordinate API.
    const hitIds = await page.getByTestId("search-hit").evaluateAll((els) =>
      els.map((e) => e.getAttribute("data-node-id") ?? ""),
    );
    const viewResponse = await request.post(`http://${BACKEND}/graph_view`, {
      data: {
        scope: { Artifact: SEARCH_ARTIFACT },
        kinds: [],
        include_communities: false,
      },
    });
    expect(
      viewResponse.ok(),
      `graph_view failed: ${viewResponse.status()} ${await viewResponse.text()}`,
    ).toBe(true);
    const view = (await viewResponse.json()) as {
      nodes: { id: string }[];
      node_total: number;
    };
    expect(view.nodes).toHaveLength(view.node_total);
    const viewIds = new Set(view.nodes.map((node) => node.id));
    const onCanvas = hitIds.find((id) => viewIds.has(id)) ?? null;
    expect(onCanvas, "at least one hit must be on-canvas to prove focus").toBeTruthy();
    const targetId = onCanvas as string;

    const cameraBefore = await page.evaluate(
      () =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera() ?? {
          x: -1,
          y: -1,
          k: -1,
        },
    );

    await page.locator(`[data-testid="search-hit"][data-node-id="${targetId}"]`).click();

    // Selection recorded in the store (surfaced in the canvas HUD).
    await expect(page.getByTestId("graph-selection")).toContainText(targetId);
    await expect(page.getByTestId("search-offcanvas")).toHaveCount(0);

    // GraphCanvas calls Cosmos `zoomToPointByIndex` with FOCUS_SCALE=3 and a
    // 500ms duration. Poll the data-only camera transform through completion.
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera().k ??
              -1,
          ),
        { timeout: 3000 },
      )
      .toBeCloseTo(FOCUS_SCALE, 1);

    // `spaceToScreenPosition` is canvas-local and top-left-oriented. The target,
    // not merely the camera scale, must land at the canvas center.
    const canvasBox = await page
      .getByTestId("cosmos-graph")
      .locator("canvas")
      .boundingBox();
    expect(canvasBox).not.toBeNull();
    if (!canvasBox) throw new Error("Cosmos canvas has no bounding box");
    const center = { x: canvasBox.width / 2, y: canvasBox.height / 2 };
    await expect
      .poll(
        async () => {
          const point = await page.evaluate(
            (id) =>
              (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.getPointScreenPosition(id) ?? null,
            targetId,
          );
          if (!point) return Number.POSITIVE_INFINITY;
          return Math.max(
            Math.abs(point.x - center.x),
            Math.abs(point.y - center.y),
          );
        },
        { timeout: 3000 },
      )
      .toBeLessThanOrEqual(2);
    const targetPosition = await page.evaluate(
      (id) =>
        (
          window as unknown as CosmosWindow
        ).__hyllaCosmos?.getPointScreenPosition(id) ?? null,
      targetId,
    );
    expect(targetPosition).not.toBeNull();
    if (!targetPosition) throw new Error("focused point position is unavailable");
    expect(Math.abs(targetPosition.x - center.x)).toBeLessThanOrEqual(2);
    expect(Math.abs(targetPosition.y - center.y)).toBeLessThanOrEqual(2);
    await expect(page.getByTestId("graph-selection")).toContainText(targetId);
    await expect(page.getByTestId("search-offcanvas")).toHaveCount(0);

    const cameraAfter = await page.evaluate(
      () =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera() ?? {
          x: -1,
          y: -1,
          k: -1,
        },
    );
    expect(cameraAfter).not.toEqual(cameraBefore);

    await page.screenshot({
      path: `.playwright-mcp/fe2-focus-${testInfo.project.name}.png`,
      fullPage: true,
    });
    const alerts = await page.locator('[role="alert"],[data-tone="error"]').count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("truncated page shows honest load-more that grows; drained page shows none", async ({
    page,
  }, testInfo) => {
    const errors = trackConsoleErrors(page);
    await bootGraph(page);

    // Truncated: a broad query hits the 20-row page cap → load-more + honest count.
    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-count")).toContainText("more available", {
      timeout: 10_000,
    });
    const firstCount = await page.getByTestId("search-hit").count();
    expect(firstCount).toBe(20);
    const loadMore = page.getByTestId("search-load-more");
    await expect(loadMore).toBeVisible();

    await loadMore.click();
    await expect
      .poll(() => page.getByTestId("search-hit").count(), { timeout: 10_000 })
      .toBeGreaterThan(firstCount);

    await page.screenshot({
      path: `.playwright-mcp/fe2-loadmore-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Drained: cursor-walk that exact active query to exhaustion. Corpus growth
    // may add pages, so cardinality is discovered from the real continuation
    // contract rather than frozen in this test.
    while ((await loadMore.count()) > 0) {
      const before = await page.getByTestId("search-hit").count();
      await loadMore.click();
      await expect
        .poll(() => page.getByTestId("search-hit").count(), {
          timeout: 10_000,
        })
        .toBeGreaterThan(before);
    }
    await expect(page.getByTestId("search-count")).toContainText("(all)");
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    const alerts = await page.locator('[role="alert"],[data-tone="error"]').count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("empty result set shows an explicit empty state, never blank", async ({ page }, testInfo) => {
    const errors = trackConsoleErrors(page);
    await bootGraph(page);

    await typeQuery(page, "zz9qxnonsensetokenxyz");
    await expect(page.getByTestId("search-empty")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("search-results")).toHaveCount(0);
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe2-empty-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("backend search error surfaces a role=alert / data-tone=error node", async ({ page }) => {
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await bootGraph(page);
    // Force the NEXT /search to fail (still live for every other route). Registered
    // BEFORE typing so the debounced request lands on the 500.
    await page.route(/127\.0\.0\.1:4952\/search/, async (route) => {
      await route.fulfill({
        status: 500,
        headers: { "access-control-allow-origin": "*" },
        body: "forced search failure",
      });
    });

    await typeQuery(page, "anything");
    const alert = page.getByTestId("search-error");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    // The Alert primitive carries BOTH surfaces (§9): role=alert + data-tone=error.
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toHaveAttribute("role", "alert");
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
    // Chromium may report the intentional 500 as a failed-resource console
    // error. It is the documented exception; every other console error fails.
    const unexpectedConsoleErrors = consoleErrors.filter(
      (message) => !/Failed to load resource:.*500/.test(message),
    );
    expect(
      unexpectedConsoleErrors,
      unexpectedConsoleErrors.join("\n"),
    ).toHaveLength(0);
  });
});
