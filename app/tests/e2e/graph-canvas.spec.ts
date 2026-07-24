import { expect, test, type Page } from "@playwright/test";

/**
 * FE1c — GraphCanvas render + nav vs the LIVE devserver's exact 65,275-
 * declaration hylla@main view (never a fixture/binding-less build; HYLLA.md
 * §9). Drives the real Cosmos WebGL canvas through `/graph.html` against
 * http://127.0.0.1:4952.
 *
 * CORS: the slim devserver ships NATIVE ACAO headers (`*`), so the browser
 * fetches :1420 → :4952 directly — no route shim (the old `allowCors`
 * route.fetch()+fulfill double-wrap mangled re-served bodies; removed).
 *
 * Node targeting uses the DEV-only narrow `window.__hyllaCosmos` seam
 * (GraphCanvas, import.meta.env.DEV-gated). Tests scan with the real mouse and
 * consume Cosmos's own hover picking; no renderer object escapes to Playwright.
 *
 * Acceptance:
 *  (1) canvas fills the viewport (375x667 incl.), 0 console errors, 3 viewports;
 *  (2) click-select drives the DOM/HUD store-selection surface;
 *  (3) zoom + pan operate (camera responds);
 *  (4) fold hides descendants, expand restores (counts asserted).
 */

const GRAPH_URL = "/graph.html";
/**
 * Exact DEV seam exposed by GraphCanvas. This is deliberately data-only:
 * renderer methods and internal point coordinates never become a test API.
 */
interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  readonly focusedNodeId: string | null;
  hasChildren(id: string): boolean;
  getCamera(): { x: number; y: number; k: number };
}
type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

/** Waits until projected arrays have reached the live Cosmos renderer. */
async function awaitCosmosReady(page: Page): Promise<void> {
  await page.waitForFunction(
    () => (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
    undefined,
    { timeout: 30_000 },
  );
}

/** Reads a `data-testid` count line ("label: N") as a number. */
async function hudCount(page: Page, testid: string): Promise<number> {
  const t = (await page.getByTestId(testid).textContent()) ?? "";
  return Number(/:\s*(\d+)/.exec(t)?.[1] ?? "NaN");
}

/** Cosmos hover picking is throttled four frames; five binds id to this point. */
async function awaitHoverPick(page: Page): Promise<void> {
  await page.evaluate(async () => {
    for (let frame = 0; frame < 5; frame += 1) {
      await new Promise<void>((resolveFrame) =>
        requestAnimationFrame(() => resolveFrame()),
      );
    }
  });
}

/**
 * Scans the canvas until Cosmos's REAL mouse picker reports a hovered node, then
 * returns that id plus the user cursor coordinates. `needChildren` filters via
 * the semantic graph predicate exposed by the narrow seam.
 */
async function scanForNode(
  page: Page,
  box: { x: number; y: number; width: number; height: number },
  needChildren = false,
): Promise<{ id: string; sx: number; sy: number } | null> {
  for (let gy = 0.25; gy <= 0.75; gy += 0.05) {
    for (let gx = 0.15; gx <= 0.85; gx += 0.025) {
      const sx = box.x + box.width * gx;
      const sy = box.y + box.height * gy;
      await page.mouse.move(sx, sy);
      await awaitHoverPick(page);
      const hn = await page.evaluate(
        () =>
          (window as unknown as CosmosWindow).__hyllaCosmos?.hoveredNodeId ??
          null,
      );
      if (!hn) continue;
      if (needChildren) {
        const has = await page.evaluate(
          (id) =>
            (window as unknown as CosmosWindow).__hyllaCosmos?.hasChildren(
              id,
            ) ?? false,
          hn,
        );
        if (!has) continue;
      }
      return { id: hn, sx, sy };
    }
  }
  return null;
}

// Serial within each project worker: the desktop-only nav tests otherwise
// fetch the 65,275-declaration hylla@main graph_view concurrently and saturate the single-conn
// devserver, tipping the 30s per-test budget (ENV-2 lineage). Cross-project
// (3 viewport-fill runs) stays parallel — that's the FE1b-proven load.
test.describe.configure({ mode: "serial" });

test.describe("graph canvas render + nav (live devserver)", () => {
  test("fills the viewport with zero console errors", async ({
    page,
  }, testInfo) => {
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);
    const root = page.getByTestId("graph-canvas-root");
    await expect(root).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("graph-hud")).toBeVisible();
    await awaitCosmosReady(page);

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

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("click-selects a node through the DOM/HUD", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "nav is viewport-agnostic — runs once",
    );
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const pick = await scanForNode(page, rootBox);
    expect(pick, "a hoverable node must be found on the canvas").not.toBeNull();
    if (!pick) return;

    await page.mouse.click(pick.sx, pick.sy);

    await expect
      .poll(
        async () =>
          (await page.getByTestId("graph-selection").textContent()) ?? "",
        {
          timeout: 8_000,
        },
      )
      .toBe(`selected: ${pick.id}`);
    const selId = (
      (await page.getByTestId("graph-selection").textContent()) ?? ""
    ).replace("selected: ", "");
    expect(selId).toBe(pick.id);
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              (window as unknown as CosmosWindow).__hyllaCosmos
                ?.focusedNodeId ?? null,
          ),
        { timeout: 8_000 },
      )
      .toBe(pick.id);

    // Click empty stage → selection clears. Target the TOP-CENTER edge: with a
    // selection active the FE1d detail panel overlays the RIGHT edge (DL-29 FC2
    // fix — full-width stable canvas), the IngestLauncher owns the bottom-left,
    // and the HUD (top-left) is `pointer-events-none`; top-center is empty canvas
    // stage at every viewport, so the click resolves to `clickStage`.
    await page.mouse.click(rootBox.x + rootBox.width * 0.5, rootBox.y + 6);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      "selected: none",
      {
        timeout: 8_000,
      },
    );
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              (window as unknown as CosmosWindow).__hyllaCosmos
                ?.focusedNodeId ?? null,
          ),
        { timeout: 8_000 },
      )
      .toBeNull();
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("zoom + pan operate (camera responds)", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "camera check runs once",
    );
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    if (!box) throw new Error("no canvas box");
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;

    const cam = () =>
      page.evaluate(() => {
        const s = (window as unknown as CosmosWindow).__hyllaCosmos;
        if (!s) return { k: -1, x: -1, y: -1 };
        const c = s.getCamera();
        return { k: c.k, x: c.x, y: c.y };
      });

    const before = await cam();
    // Zoom: wheel-in changes Cosmos's scale transform.
    await page.mouse.move(cx, cy);
    await page.mouse.wheel(0, -500);
    await expect
      .poll(async () => (await cam()).k, { timeout: 10_000 })
      .not.toBe(before.k);

    // Pan: drag moves the camera center (x/y).
    const afterWheel = await cam();
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    await page.mouse.move(cx - 200, cy - 120, { steps: 10 });
    await page.mouse.up();
    await expect
      .poll(
        async () => {
          const c = await cam();
          return c.x !== afterWheel.x || c.y !== afterWheel.y;
        },
        { timeout: 10_000 },
      )
      .toBe(true);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("folds a subtree and expands it back (counts asserted)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "fold check runs once",
    );
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // Scan for a hoverable node WITH a contains-subtree (hasChildren) to fold.
    const foldable = await scanForNode(page, rootBox, true);
    expect(
      foldable,
      "corpus must contain a foldable (hasChildren) node",
    ).not.toBeNull();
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
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  // DL-29 FC2 regression: selecting opens the detail overlay without resizing
  // the canvas, so the same user-picked pixel stays foldable and expandable.
  test("select then double-click the SAME node folds + expands (canvas stable)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "select+fold nav runs once (md+ dock path)",
    );
    // Console MUST stay clean across load + select + fold re-renders — the FC1
    // `no program for node type "circle"` crash would surface here (acceptance 3).
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // Scan the LEFT ~70% only: the overlay panel covers the right edge post-
    // select, so a node there could be occluded — the fix keeps LEFT nodes put.
    const leftBox = { ...rootBox, width: rootBox.width * 0.72 };
    const foldable = await scanForNode(page, leftBox, true);
    expect(
      foldable,
      "corpus must expose a foldable node in the left canvas",
    ).not.toBeNull();
    if (!foldable) return;

    // Single-click selects → the panel opens as an OVERLAY (canvas unchanged).
    await page.mouse.click(foldable.sx, foldable.sy);
    await expect
      .poll(
        async () =>
          (await page.getByTestId("graph-selection").textContent()) ?? "",
        { timeout: 8_000 },
      )
      .not.toContain("none");
    await expect(page.getByTestId("node-detail-panel")).toBeVisible({
      timeout: 8_000,
    });
    // Canvas width is UNCHANGED by the select (the whole point — node coords stable).
    const afterBox = await root.boundingBox();
    expect(afterBox?.width).toBeCloseTo(rootBox.width, 0);

    // Fold the SAME pixel, then expand the SAME pixel — both must land the node.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("md+ detail overlay scrolls its own content (no below-fold clip)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "md+ overlay scroll path only",
    );
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on("console", (message) => {
      if (message.type() === "error") consoleErrors.push(message.text());
    });
    page.on("pageerror", (error) => pageErrors.push(error.message));
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const leftBox = { ...rootBox, width: rootBox.width * 0.72 };
    const node = await scanForNode(page, leftBox);
    expect(node, "corpus must expose a selectable node").not.toBeNull();
    if (!node) return;

    await page.mouse.click(node.sx, node.sy);
    await expect(page.getByTestId("node-detail-panel")).toBeVisible({
      timeout: 8_000,
    });

    // DL-29 FC2 fix-round REGRESSION LOCK: the `md:static` panel is content-height,
    // so its own `overflow-y-auto` is inert — the md+ scroll MUST live on the
    // wrapper (parentElement). Assert the wrapper is a height-pinned scroll
    // container: `overflow-y: auto` + clientHeight bounded to the viewport (NOT
    // content-driven), so any taller detail scrolls in place instead of clipping
    // below GraphBody's `overflow-hidden`. A content-height wrapper (the
    // regression) would blow clientHeight past the viewport → fail here.
    const wrap = await page.getByTestId("node-detail-panel").evaluate((el) => {
      const w = el.parentElement as HTMLElement;
      const cs = getComputedStyle(w);
      return {
        overflowY: cs.overflowY,
        clientHeight: w.clientHeight,
        scrollHeight: w.scrollHeight,
        vh: window.innerHeight,
      };
    });
    expect(wrap.overflowY).toBe("auto");
    expect(wrap.clientHeight).toBeLessThanOrEqual(wrap.vh);
    // Content fully reachable: either it fits, or the wrapper can scroll to it.
    expect(wrap.scrollHeight).toBeGreaterThanOrEqual(wrap.clientHeight);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  // Durable out-of-process ingest → poll → graph_view refetch coverage lives in
  // active graph.spec.ts. It is serialized there because ingestion holds the
  // write-serialized devserver path; this suite remains navigation-only.
});
