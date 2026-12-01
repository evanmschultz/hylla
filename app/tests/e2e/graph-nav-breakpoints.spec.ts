import { PHONE_SHEET_SHARE } from "../../src/features/graph/stage";
import { collectConsoleErrors, collectPageErrors } from "./console-collectors";
import { pickCandidateNode } from "./hover-sweep";
import { expect, type Page, test } from "./protocol-capture";

/**
 * FE1F — closes the breakpoint gap. graph-canvas.spec.ts asserts the full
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
 *  (c) select, then the Fold button → folded-count=1 + hidden>0, the
 *      Expand button → both 0; at both widths the info box is a bottom sheet
 *      (the narrow and phone bands of `graphLayout.ts`); at mobile it leaves
 *      the node above it, the Pin button pins the selection, and so does a
 *      second tap on the same node, which lands on the canvas;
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
  getPointScreenPosition(id: string): { x: number; y: number } | null;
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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    await expect(page.getByTestId("graph-canvas-root")).toBeVisible();
    const pick = await pickCandidateNode(page, "connected");
    expect(pick, "a tappable node must be found on the canvas").not.toBeNull();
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
    // A single click opens the info box at once; on mobile it is a bottom
    // sheet.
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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    await expect(page.getByTestId("graph-canvas-root")).toBeVisible();
    const foldable = await pickCandidateNode(page, "foldable");
    expect(
      foldable,
      "corpus must contain a foldable (hasChildren) node",
    ).not.toBeNull();
    if (!foldable) return;

    const hiddenBefore = await hudCount(page, "graph-hidden-count");
    const foldedBefore = await hudCount(page, "graph-folded-count");
    expect(hiddenBefore).toBe(0);
    expect(foldedBefore).toBe(0);

    await page.mouse.click(foldable.sx, foldable.sy);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
      { timeout: 8_000 },
    );
    await expect(page.getByTestId("node-detail-panel")).toBeVisible();

    // Fold: the Fold button hides the contains-descendants. Only one copy of
    // the button is in the page: the info sheet's here, the canvas's beside
    // the wide box.
    await page
      .getByRole("button", { name: "Collapse selected subtree" })
      .click();
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    const hiddenFolded = await hudCount(page, "graph-hidden-count");
    expect(hiddenFolded).toBeGreaterThan(0);
    await expect(page.getByTestId("node-detail-panel")).toBeVisible();

    // Expand: the same button restores every hidden node.
    await page.getByRole("button", { name: "Expand selected subtree" }).click();
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);

    // Error surfaces stay empty at the small viewport (acceptance d).
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  // At phone width the info box is a bottom sheet of at most
  // PHONE_SHEET_SHARE of the screen, with no backdrop. A tap keeps the zoom:
  // the camera pans only when the node lies under the sheet, and then just
  // far enough to lift it above it, so a second tap on the node lands on the
  // canvas and pins through the normal click path. The legend never lies over
  // the canvas: it waits, closed, behind its bar button, sheet or no sheet.
  // While pinned the box sits in the lower half and the pinned chain shows
  // above it.
  test("a second tap on the same node pins at phone width", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "the info box is a bottom sheet only at phone width",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const pick = await pickCandidateNode(page, "connected");
    expect(pick, "a tappable node must be found on the canvas").not.toBeNull();
    if (!pick) return;
    const cameraOf = () =>
      page.evaluate(() =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera(),
      );
    const before = await cameraOf();
    expect(before).toBeDefined();
    const legendButton = page
      .getByRole("toolbar", { name: "Graph boxes" })
      .getByRole("button", { name: "Colour legend", exact: true });
    await expect(legendButton).toHaveAttribute("aria-expanded", "false");
    await expect(page.getByTestId("graph-legend")).toBeHidden();
    await page.mouse.click(pick.sx, pick.sy);
    const panel = page.getByTestId("node-detail-panel");
    await expect(panel).toBeVisible({ timeout: 8_000 });
    await expect(panel).toHaveAttribute("data-pinned", "false");
    await expect(page.getByTestId("graph-legend")).toBeHidden();
    await expect(legendButton).toHaveAttribute("aria-expanded", "false");

    // The sheet: anchored to the bottom, no taller than its share of the
    // screen.
    const viewport = page.viewportSize();
    const sheet = await panel.boundingBox();
    const root = await page.getByTestId("graph-canvas-root").boundingBox();
    expect(viewport).not.toBeNull();
    expect(sheet).not.toBeNull();
    expect(root).not.toBeNull();
    if (!viewport || !sheet || !root) return;
    expect(sheet.y + sheet.height).toBeCloseTo(viewport.height, 0);
    expect(sheet.height).toBeLessThanOrEqual(
      viewport.height * PHONE_SHEET_SHARE + 1,
    );

    // The node's point settles above the sheet's top edge, at the zoom the
    // tap found.
    const nodeAt = () =>
      page.evaluate(
        (id) =>
          (
            window as unknown as CosmosWindow
          ).__hyllaCosmos?.getPointScreenPosition(id) ?? null,
        pick.id,
      );
    await expect
      .poll(
        async () => {
          const at = await nodeAt();
          return at !== null && root.y + at.y < sheet.y;
        },
        { timeout: 8_000 },
      )
      .toBe(true);
    const at = await nodeAt();
    expect(at).not.toBeNull();
    if (!at) return;
    expect((await cameraOf())?.k).toBeCloseTo(before?.k ?? Number.NaN, 5);

    // The same node again, now above the sheet: the second tap pins.
    await page.mouse.click(root.x + at.x, root.y + at.y);
    await expect(panel).toHaveAttribute("data-pinned", "true");
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${pick.id}`,
    );
    await expect(page.getByTestId("graph-pin")).toContainText("hidden off");

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("the Pin button pins at phone width and Esc unpins", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "the Pin button is the phone's way to the pin",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const pick = await pickCandidateNode(page, "connected");
    expect(pick, "a tappable node must be found on the canvas").not.toBeNull();
    if (!pick) return;
    await page.mouse.click(pick.sx, pick.sy);
    const panel = page.getByTestId("node-detail-panel");
    await expect(panel).toBeVisible({ timeout: 8_000 });
    await expect(panel).toHaveAttribute("data-pinned", "false");

    await page.getByRole("button", { name: "Pin", exact: true }).click();
    await expect(panel).toHaveAttribute("data-pinned", "true");
    await expect(page.getByTestId("graph-pin")).toContainText("hidden off");
    const viewport = page.viewportSize();
    const box = await panel.boundingBox();
    expect(viewport).not.toBeNull();
    expect(box).not.toBeNull();
    if (viewport && box) {
      expect(box.y).toBeGreaterThanOrEqual(viewport.height / 2 - 1);
    }

    // Esc steps back once: the pin goes, the selection stays.
    await page.keyboard.press("Escape");
    await expect(panel).toHaveAttribute("data-pinned", "false");
    await expect(page.getByTestId("graph-pin")).toHaveCount(0);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${pick.id}`,
    );

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });
});
