import { test, expect } from "@playwright/test";

/**
 * Live Wails IPC e2e — drives the REAL App bindings over the devserver
 * WebSocket, the thing every other spec historically could NOT do.
 *
 * Start the headless backend first (devcontainer): `bash scripts/e2e-headless.sh`
 * (or `mage uiDev` under Xvfb on a native FS), then `pnpm test:e2e --grep ipc-live`.
 * Default storage is the seeded `fake` adapter, so this runs without DGraph; set
 * HYLLA_UI_STORAGE=dgraph on the backend to drive real ingested data.
 *
 * REGRESSION GUARD: this caught a real, ship-blocking bug — bound App methods took
 * `ctx context.Context`, which Wails v2 does NOT inject (it treats ctx as a user
 * arg → "reflect: Call using zero Value argument" over IPC). Every data binding was
 * broken at runtime; no Go test saw it because they called the methods directly
 * with a real ctx. See memory [[wails-no-ctx-injection]]. If ctx params ever creep
 * back onto the bindings, `App.ListArtifacts()` below throws and this fails.
 */
test.describe("live Wails IPC", () => {
  test("window.go bindings are present and callable over real IPC", async ({ page }) => {
    await page.goto("/", { waitUntil: "domcontentloaded" });
    await page.waitForFunction(() => !!(window as any).go?.main?.App?.Ping, null, {
      timeout: 20000,
    });

    // Ping: a no-arg binding (never affected by the ctx bug) — baseline.
    const ping = await page.evaluate(() => (window as any).go.main.App.Ping());
    expect(ping).toContain("pong");

    // ListArtifacts: a ctx-only binding — the canonical regression case. Before the
    // fix this rejected with "reflect: Call using zero Value argument".
    const artifacts = await page.evaluate(() => (window as any).go.main.App.ListArtifacts());
    expect(Array.isArray(artifacts)).toBe(true);

    // GraphForArtifact: a ctx+args binding — proves arg alignment after dropping ctx.
    const first = artifacts[0];
    if (first) {
      const graph = await page.evaluate(
        ([id, br]) => (window as any).go.main.App.GraphForArtifact(id, br),
        [first.artifactID, first.branch],
      );
      expect(graph).toHaveProperty("nodes");
      expect(graph).toHaveProperty("metadata");
    }
  });

  test("graph explorer renders nodes with no error alert", async ({ page }) => {
    // Warm the dev server + establish the Wails runtime on the index route first
    // (astro dev compiles routes on demand; a cold direct hit to /graphs can race
    // the runtime injection), then navigate to the explorer — the real user flow.
    await page.goto("/", { waitUntil: "domcontentloaded" });
    await page.waitForFunction(() => !!(window as any).go?.main?.App, null, { timeout: 30000 });
    await page.goto("/graphs/", { waitUntil: "networkidle" });
    await page.waitForFunction(() => !!(window as any).go?.main?.App, null, { timeout: 30000 });
    // Give the SVG canvas a beat to draw the (live or seeded) graph.
    await page.waitForTimeout(2500);
    const nodeCount = await page.evaluate(
      () =>
        document.querySelectorAll(
          "svg rect.graph-node-rect, svg g.graph-node, svg [data-node-id], svg rect, svg circle",
        ).length,
    );
    expect(nodeCount).toBeGreaterThan(0);
    // SolidJS createResource swallows thrown errors — assert no error surface, per
    // the project FE-QA rule, not just the absence of a console error.
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
  });
});
