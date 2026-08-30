import { expect, test, type Page } from "@playwright/test";

/**
 * FE1F — closes the §9 breakpoint gap. graph-canvas.spec.ts asserts the full
 * nav contract (select/highlight, zoom/pan camera, fold/expand) ONLY at
 * desktop-1280x800 (test.skip on every other project); this spec runs that SAME
 * contract at mobile-375x667 + tablet-768x1024 vs the LIVE devserver
 * (http://127.0.0.1:4952), so a touch/small-viewport-only regression can't hide
 * behind a desktop-green suite.
 *
 * Helpers mirror graph-canvas.spec.ts's narrow, data-only
 * `window.__hyllaCosmos` seam. The real mouse still drives Cosmos's own picker;
 * the only axis under test here is viewport size. The desktop project SKIPS with
 * a reason because graph-canvas.spec.ts already owns desktop.
 *
 * Acceptance (per non-desktop project):
 *  (a) click-select → DOM/HUD `graph-selection` non-none;
 *  (b) wheel zoom changes camera k, drag pan moves camera x/y;
 *  (c) dblclick fold → folded-count=1 + hidden>0, dblclick expand → both 0;
 *  (d) 0 `[role=alert]`/`[data-tone=error]` + 0 console/page errors;
 *  (e) desktop-1280x800 skips-with-reason (delegated to graph-canvas.spec.ts).
 */

const GRAPH_URL = "/graph.html";

/** Exact DEV data seam; no renderer object escapes to Playwright. */
interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  readonly focusedNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: "connected" | "foldable",
  ): readonly { id: string; x: number; y: number }[];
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
 * Enumerates the renderer's own addressable points and confirms one through
 * Cosmos's real hover picker. Mirrors graph-canvas.spec.ts. A blind viewport
 * grid sweep pays a throttled hover round trip per empty pixel and cannot
 * finish inside the 30s budget at 375x667 under six-worker load.
 */
async function pickSeamNode(
  page: Page,
  requirement: "connected" | "foldable",
): Promise<{ id: string; sx: number; sy: number } | null> {
  const candidates = await page.evaluate(
    (needed) =>
      (window as unknown as CosmosWindow).__hyllaCosmos?.getVisiblePointCandidates(
        needed,
      ) ?? [],
    requirement,
  );
  for (const target of candidates) {
    await page.mouse.move(target.x, target.y);
    await awaitHoverPick(page);
    const hovered = await page.evaluate(
      () =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.hoveredNodeId ??
        null,
    );
    if (hovered === null) continue;
    const matches = await page.evaluate(
      ({ id, needed }) => {
        const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
        return needed === "foldable"
          ? (seam?.hasChildren(id) ?? false)
          : (seam?.hasVisibleNeighbor(id) ?? false);
      },
      { id: hovered, needed: requirement },
    );
    if (matches) return { id: hovered, sx: target.x, sy: target.y };
  }
  return null;
}

// Serial within each project worker: fetching the 65,275-declaration hylla@main graph_view
// concurrently across the nav tests would saturate the single-conn devserver and
// tip the 30s per-test budget (ENV-2 lineage). Same discipline as
// graph-canvas.spec.ts.
test.describe.configure({ mode: "serial" });

// Every nav test here targets the NON-desktop breakpoints; desktop is owned by
// graph-canvas.spec.ts, so it skips-with-reason (acceptance e).
const DESKTOP = "desktop-1280x800";

test.describe("graph canvas nav at mobile + tablet (live devserver)", () => {
  test("click-selects a node through the DOM/HUD", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name === DESKTOP,
      "desktop owned by graph-canvas.spec.ts",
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

    await expect(page.getByTestId("graph-canvas-root")).toBeVisible();
    const pick = await pickSeamNode(page, "connected");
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
    // A real single click still opens detail after the bounded double-click
    // discrimination window; on mobile this is the full-screen overlay whose
    // premature mount previously swallowed a double-click's second half.
    await expect(page.getByTestId("node-detail-panel")).toBeVisible({
      timeout: 8_000,
    });
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("zoom + pan operate (camera responds)", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name === DESKTOP,
      "desktop owned by graph-canvas.spec.ts",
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
      testInfo.project.name === DESKTOP,
      "desktop owned by graph-canvas.spec.ts",
    );
    // Console + error surfaces MUST stay clean across load + select + fold
    // re-renders at the small viewport (acceptance d).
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

    await expect(page.getByTestId("graph-canvas-root")).toBeVisible();
    const foldable = await pickSeamNode(page, "foldable");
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
    if (testInfo.project.name === "mobile-375x667") {
      await expect(page.getByTestId("node-detail-panel")).toHaveCount(0);
    } else {
      await expect(page.getByTestId("node-detail-panel")).toBeVisible();
    }

    // Expand: double-click again restores every hidden node.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
    if (testInfo.project.name === "mobile-375x667") {
      await expect(page.getByTestId("node-detail-panel")).toHaveCount(0);
    }

    // Error surfaces stay empty at the small viewport (acceptance d).
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });
});
