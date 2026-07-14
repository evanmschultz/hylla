import { expect, test, type Page } from "@playwright/test";

/**
 * FE1c — GraphCanvas render + nav vs the LIVE devserver 64k corpus (never a
 * fixture/binding-less build; HYLLA.md §9). Drives the real Sigma WebGL canvas
 * through `/graph.html` against http://127.0.0.1:4952.
 *
 * CORS: devserver sends no ACAO (product path = Tauri invoke, no CORS); the
 * browser+devserver combo is a dev/test harness, so {@link allowCors} performs
 * the REAL request server-side and only ADDS the ACAO header — bytes stay 100%
 * live (mirrors graph-data.spec.ts / FE1b).
 *
 * Node targeting uses the DEV-only `window.__hyllaSigma` seam (GraphCanvas,
 * import.meta.env.DEV-gated) to map a node → viewport coords so clicks land on a
 * real node. FA2 settles at a 4s budget, so coords are read AFTER settle (stable).
 *
 * Acceptance:
 *  (1) canvas fills the viewport (375x667 incl.), 0 console errors, 3 viewports;
 *  (2) click-select highlights the node + drives the store selection;
 *  (3) zoom + pan operate (camera responds);
 *  (4) fold hides descendants, expand restores (counts asserted).
 */

const GRAPH_URL = "/graph.html";
const SETTLE_MS = 4600; // > FA2 SETTLE_BUDGET_MS (4s): wait for the worker to
// stop so node coords are FROZEN before a click resolves them (serial mode
// keeps this off the concurrent-load path).

/**
 * The exact subset of Sigma's API the DEV `__hyllaSigma` seam (GraphCanvas.tsx)
 * exposes to these probes — typed narrowly to kill `any` escape hatches in the
 * in-page `evaluate` closures (product source types the seam as `unknown`, so
 * the test owns the shape it drives). `__hn`/`__armed` = probe-local hover latch.
 */
interface SigmaSeam {
  on(event: "enterNode", cb: (e: { node: string }) => void): void;
  getGraph(): { getNodeAttribute(id: string, attr: string): unknown };
  getNodeDisplayData(id: string): { highlighted?: boolean } | undefined;
  getCamera(): { ratio: number; x: number; y: number };
}
type SigmaWindow = Window & {
  __hyllaSigma?: SigmaSeam;
  __hn?: string | null;
  __armed?: boolean;
};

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

/** Reads a `data-testid` count line ("label: N") as a number. */
async function hudCount(page: Page, testid: string): Promise<number> {
  const t = (await page.getByTestId(testid).textContent()) ?? "";
  return Number(/:\s*(\d+)/.exec(t)?.[1] ?? "NaN");
}

/**
 * Scans the canvas until sigma's REAL mouse captor reports a hovered node
 * (`enterNode`), then returns that node id + the screen coords under the cursor.
 * WHY scan (not compute a node's viewport coord + click it): sigma hit-detects
 * against its spatial index, and at corpus density a single computed point can
 * fall in a pick gap — moving the cursor over the canvas is what a user does and
 * what fires the captor. `needChildren` filters to a foldable node.
 */
async function scanForNode(
  page: Page,
  box: { x: number; y: number; width: number; height: number },
  needChildren = false,
): Promise<{ id: string; sx: number; sy: number } | null> {
  await page.evaluate(() => {
    const w = window as unknown as SigmaWindow;
    w.__hn = null;
    if (!w.__armed) {
      w.__armed = true;
      w.__hyllaSigma?.on("enterNode", (e: { node: string }) => {
        (window as unknown as SigmaWindow).__hn = e.node;
      });
    }
  });
  for (let gy = 0.25; gy <= 0.75; gy += 0.05) {
    for (let gx = 0.15; gx <= 0.85; gx += 0.025) {
      const sx = box.x + box.width * gx;
      const sy = box.y + box.height * gy;
      await page.mouse.move(sx, sy);
      const hn = await page.evaluate(() => (window as unknown as SigmaWindow).__hn ?? null);
      if (!hn) continue;
      if (needChildren) {
        const has = await page.evaluate(
          (id) =>
            (window as unknown as SigmaWindow).__hyllaSigma?.getGraph().getNodeAttribute(id, "hasChildren"),
          hn,
        );
        if (!has) {
          await page.evaluate(() => {
            (window as unknown as SigmaWindow).__hn = null;
          });
          continue;
        }
      }
      return { id: hn, sx, sy };
    }
  }
  return null;
}

// Serial within each project worker: the desktop-only nav tests otherwise
// fetch the 20k-node graph_view concurrently and saturate the single-conn
// devserver, tipping the 30s per-test budget (ENV-2 lineage). Cross-project
// (3 viewport-fill runs) stays parallel — that's the FE1b-proven load.
test.describe.configure({ mode: "serial" });

test.describe("graph canvas render + nav (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("fills the viewport with zero console errors", async ({ page }, testInfo) => {
    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);
    const root = page.getByTestId("graph-canvas-root");
    await expect(root).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("graph-hud")).toBeVisible();
    await page.waitForTimeout(SETTLE_MS);

    await page.screenshot({
      path: `.playwright-mcp/fe1c-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Canvas root fills the viewport (no letterboxing at any breakpoint).
    const box = await root.boundingBox();
    const vp = page.viewportSize();
    expect(box).not.toBeNull();
    expect(vp).not.toBeNull();
    if (box && vp) {
      expect(box.width).toBeGreaterThanOrEqual(vp.width - 1);
      expect(box.height).toBeGreaterThanOrEqual(vp.height - 1);
    }
    // A real WebGL canvas is mounted and sized.
    const canvasCount = await root.locator("canvas").count();
    expect(canvasCount).toBeGreaterThan(0);

    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("click-selects a node and highlights it", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "nav is viewport-agnostic — runs once");
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const pick = await scanForNode(page, rootBox);
    expect(pick, "a hoverable node must be found on the canvas").not.toBeNull();
    if (!pick) return;

    await page.mouse.click(pick.sx, pick.sy);

    // A node was selected (identity-agnostic: dense hubs overlap, so the exact
    // node under the cursor may be a neighbor — the wiring, not the pick, is
    // under test). Read back whatever got selected.
    await expect
      .poll(async () => (await page.getByTestId("graph-selection").textContent()) ?? "", {
        timeout: 8_000,
      })
      .not.toContain("none");
    const selId = ((await page.getByTestId("graph-selection").textContent()) ?? "").replace(
      "selected: ",
      "",
    );
    // Reducer highlighted the selected node (highlight/dim regime engaged).
    const highlighted = await page.evaluate((id) => {
      const s = (window as unknown as SigmaWindow).__hyllaSigma;
      return s?.getNodeDisplayData(id)?.highlighted ?? false;
    }, selId);
    expect(highlighted).toBe(true);

    // Click empty stage → selection clears.
    await page.mouse.click(rootBox.x + rootBox.width - 4, rootBox.y + rootBox.height - 4);
    await expect(page.getByTestId("graph-selection")).toHaveText("selected: none", {
      timeout: 8_000,
    });
  });

  test("zoom + pan operate (camera responds)", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "camera check runs once");
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    if (!box) throw new Error("no canvas box");
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;

    const cam = () =>
      page.evaluate(() => {
        const s = (window as unknown as SigmaWindow).__hyllaSigma;
        if (!s) return { ratio: -1, x: -1, y: -1 };
        const c = s.getCamera();
        return { ratio: c.ratio, x: c.x, y: c.y };
      });

    const before = await cam();
    // Zoom: wheel-in shrinks the camera ratio (sigma animates it).
    await page.mouse.move(cx, cy);
    await page.mouse.wheel(0, -500);
    await expect.poll(async () => (await cam()).ratio, { timeout: 10_000 }).not.toBe(before.ratio);

    // Pan: drag moves the camera center (x/y).
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    await page.mouse.move(cx - 200, cy - 120, { steps: 10 });
    await page.mouse.up();
    await expect
      .poll(
        async () => {
          const c = await cam();
          return c.x !== before.x || c.y !== before.y;
        },
        { timeout: 10_000 },
      )
      .toBe(true);
  });

  test("folds a subtree and expands it back (counts asserted)", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "fold check runs once");
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // Scan for a hoverable node WITH a contains-subtree (hasChildren) to fold.
    const foldable = await scanForNode(page, rootBox, true);
    expect(foldable, "corpus must contain a foldable (hasChildren) node").not.toBeNull();
    if (!foldable) return;

    const hiddenBefore = await hudCount(page, "graph-hidden-count");
    const foldedBefore = await hudCount(page, "graph-folded-count");
    expect(hiddenBefore).toBe(0);
    expect(foldedBefore).toBe(0);

    // Fold: double-click hides the contains-descendants.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    const hiddenFolded = await hudCount(page, "graph-hidden-count");
    expect(hiddenFolded).toBeGreaterThan(0);

    // Expand: double-click again restores every hidden node.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
  });
});
