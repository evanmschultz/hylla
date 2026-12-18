import {
  collectBrowserErrors,
  collectConsoleErrors,
  collectPageErrors,
} from "./console-collectors";
import { expectCanvasFillsItsArea } from "./graph-frame";
import { awaitHoverPick, pickCandidateNode } from "./hover-sweep";
import { expect, type Page, test } from "./protocol-capture";

/**
 * FE1c — GraphCanvas render + nav vs the LIVE devserver's exact 65,275-
 * declaration hylla@main view (never a fixture/binding-less build).
 * Drives the real Cosmos WebGL canvas through `/graph.html` against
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
 *  (1) canvas fills its area of the frame (375x667 incl.), 0 console errors,
 *      3 viewports;
 *  (2) click-select drives the DOM/HUD store-selection surface;
 *  (3) zoom + pan operate (camera responds);
 *  (4) fold hides descendants, expand restores (counts asserted).
 */

/**
 * Scope PINNED: the corpus is shared and mutable, so an unpinned page takes
 * `useGraphData`'s largest-artifact default and a sibling spec's ingest can
 * re-scope this one mid-run.
 */
const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture/e2e-seed&branch=main";

/**
 * The shipped styling in `src/features/graph/toCosmos.ts`, restated because the
 * page exposes colours, not constants; `toCosmos.test.ts` locks the same
 * values at the source. Links rest fainter on a light canvas.
 */
const NEUTRAL_LINK_ALPHA = { dark: 0.3, light: 0.16 } as const;
/** A point off the selection's chain dims less on a board than in a codebase. */
const offChainPointAlpha = (nodeCount: number): number =>
  nodeCount < 1000 ? 0.3 : 0.1;
/** The selection's chain is drawn solid; links off it nearly vanish. */
const LIT_ALPHA = 1;
const OFF_CHAIN_LINK_ALPHA = 0.03;
/** Summarised nodes rest solid, unsummarised ones faded. */
const RESTING_POINT_ALPHAS = [1, 0.55];
/**
 * Exact DEV seam exposed by GraphCanvas. This is deliberately data-only:
 * renderer methods and internal point coordinates never become a test API.
 */
interface CosmosSeam {
  readonly ready: boolean;
  readonly rendererGeneration: number;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  readonly focusedNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: "connected" | "foldable",
  ): readonly { id: string; x: number; y: number }[];
  getCamera(): { x: number; y: number; k: number };
  armCameraProbe(action: string): void;
  readCameraProbe(): {
    action: string;
    userDriven: boolean;
    startedAt: number | null;
    firstMoveAt: number | null;
    firstPaintAt: number | null;
  } | null;
  getPointIndex(id: string): number | null;
  getPointPosition(id: string): { x: number; y: number } | null;
  readSelectionStyle(id: string): {
    pointColorCount: number;
    linkCount: number;
    linkColorCount: number;
    selected: { id: string; index: number; color: number[] };
    neighbor: { id: string; index: number; color: number[] } | null;
    unrelated: { id: string; index: number; color: number[] } | null;
    incidentLink: { index: number; color: number[] } | null;
    unrelatedLink: { index: number; color: number[] } | null;
  } | null;
}
type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

/** The mode the theme set on the root, as the graph reads it. */
async function pageMode(page: Page): Promise<"light" | "dark"> {
  return page.evaluate(() => {
    const root = document.documentElement;
    const scheme = root.style.colorScheme;
    if (scheme === "light" || scheme === "dark") return scheme;
    return root.classList.contains("light") ? "light" : "dark";
  });
}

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

/**
 * What must hold still while a pointer rests: the camera, where several
 * points lie, and each name on the canvas with its place.
 */
async function mapStill(page: Page, ids: readonly string[]): Promise<unknown> {
  const labels = await page.getByTestId("graph-label").evaluateAll((els) =>
    els.map((el) => {
      const r = el.getBoundingClientRect();
      return [el.textContent, r.x, r.y, r.width, r.height];
    }),
  );
  const renderer = await page.evaluate((points) => {
    const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
    return {
      camera: seam?.getCamera() ?? null,
      points: points.map((id) => [id, seam?.getPointPosition(id) ?? null]),
    };
  }, ids);
  return { ...renderer, labels };
}

/**
 * Moves the pointer onto empty stage: the top centre of the canvas, which no
 * panel covers at any size and the camera's fit leaves bare.
 */
async function toEmptyStage(page: Page): Promise<void> {
  const root = await page.getByTestId("graph-canvas-root").boundingBox();
  if (root === null) throw new Error("no canvas on the page");
  await page.mouse.move(root.x + root.width * 0.5, root.y + 6);
}

/** Up to eight points the renderer draws in view now. */
async function somePoints(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    (
      (
        window as unknown as CosmosWindow
      ).__hyllaCosmos?.getVisiblePointCandidates("connected") ?? []
    )
      .slice(0, 8)
      .map((c) => c.id),
  );
}

/** The alpha of a link at `id` as the renderer draws it now. */
async function incidentLinkAlpha(
  page: Page,
  id: string,
): Promise<number | null> {
  return page.evaluate((nodeId) => {
    const style = (
      window as unknown as CosmosWindow
    ).__hyllaCosmos?.readSelectionStyle(nodeId);
    return style?.incidentLink?.color[3] ?? null;
  }, id);
}

/** Snapshots live renderer identity/layout invariants for one semantic id. */
async function livePointInvariant(
  page: Page,
  id: string,
): Promise<{
  rendererGeneration: number | null;
  nodeCount: number;
  index: number | null;
  position: { x: number; y: number } | null;
}> {
  return page.evaluate((nodeId) => {
    const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
    return {
      rendererGeneration: seam?.rendererGeneration ?? null,
      nodeCount: seam?.nodeCount ?? -1,
      index: seam?.getPointIndex(nodeId) ?? null,
      position: seam?.getPointPosition(nodeId) ?? null,
    };
  }, id);
}

// Serial within each project worker: the desktop-only nav tests otherwise
// fetch the 65,275-declaration hylla@main graph_view concurrently and saturate the single-conn
// devserver, tipping the 30s per-test budget (ENV-2 lineage). Cross-project
// (3 viewport-fill runs) stays parallel — that's the FE1b-proven load.
test.describe.configure({ mode: "serial" });

test("a failed link offers Retry inside the pane without a shader window", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const gl = WebGL2RenderingContext.prototype;
    const link = gl.linkProgram;
    gl.linkProgram = function (program) {
      const fragment = this.getAttachedShaders(program)?.find(
        (shader) =>
          this.getShaderParameter(shader, this.SHADER_TYPE) ===
          this.FRAGMENT_SHADER,
      );
      if (fragment) {
        gl.linkProgram = link;
        this.shaderSource(fragment, "invalid fragment");
        this.compileShader(fragment);
      }
      link.call(this, program);
    };
  });
  await page.goto(GRAPH_URL);
  const alert = page.getByTestId("graph-canvas-root").getByRole("alert");
  await expect(alert).toContainText("Could not draw the graph");
  await expect(page.getByText("Copy source", { exact: true })).toHaveCount(0);
  await alert.getByRole("button", { name: "Retry" }).click();
  await awaitCosmosReady(page);
  await expect(alert).toHaveCount(0);
});

test("a lost graphics context rebuilds the drawing", async ({ page }) => {
  await page.goto(GRAPH_URL);
  await awaitCosmosReady(page);
  const summary = page.getByTestId("graph-data-summary");
  await expect(summary).toContainText("renderer: ready");
  const loseContext = () =>
    page.evaluate(() => {
      const canvas = document.querySelector<HTMLCanvasElement>(
        '[data-testid="graph-canvas-root"] canvas',
      );
      const loss = canvas
        ?.getContext("webgl2")
        ?.getExtension("WEBGL_lose_context");
      if (!loss) throw new Error("WebGL context loss is unavailable");
      const previous = (window as CosmosWindow).__hyllaCosmos
        ?.rendererGeneration;
      loss.loseContext();
      return previous;
    });
  await page.waitForFunction(
    (previous) => {
      const current = (window as CosmosWindow).__hyllaCosmos;
      return current?.ready && current.rendererGeneration !== previous;
    },
    await loseContext(),
  );
  await expect(summary).toContainText("renderer: ready");
  await loseContext();
  const alert = page.getByTestId("graph-canvas-root").getByRole("alert");
  await expect(alert).toContainText("Could not draw the graph");
  await expect(page.getByText("Copy source", { exact: true })).toHaveCount(0);
  await expect(summary).toContainText("renderer: missing");
  await alert.getByRole("button", { name: "Retry" }).click();
  await awaitCosmosReady(page);
  await expect(summary).toContainText("renderer: ready");
});

test.describe("graph canvas render + nav (live devserver)", () => {
  test("fills the viewport with zero console errors", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(GRAPH_URL);
    const root = page.getByTestId("graph-canvas-root");
    await expect(root).toBeVisible({ timeout: 30_000 });
    // In the narrow and phone bands the status box waits, closed, behind its
    // bar button.
    await expect(page.getByTestId("graph-hud")).toBeAttached();
    await awaitCosmosReady(page);

    await page.screenshot({
      path: testInfo.outputPath("fe1c.png"),
      fullPage: true,
    });

    // Canvas root fills its area (no letterboxing at any breakpoint).
    await expectCanvasFillsItsArea(page, root);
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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const pick = await pickCandidateNode(page, "connected");
    expect(
      pick,
      "a hoverable node with an immediate neighbor must be found",
    ).not.toBeNull();
    if (!pick) return;

    const invariantBefore = await livePointInvariant(page, pick.id);
    const linkAlpha = NEUTRAL_LINK_ALPHA[await pageMode(page)];
    // The resting picture is read with no pointer on a node: a pointer that
    // rests on one lights its links. Top centre is empty stage (below).
    await page.mouse.move(rootBox.x + rootBox.width * 0.5, rootBox.y + 6);
    await expect
      .poll(async () => (await incidentLinkAlpha(page, pick.id)) ?? -1)
      .toBeCloseTo(linkAlpha);
    const initialNeutralStyle = await page.evaluate(
      (id) =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.readSelectionStyle(
          id,
        ) ?? null,
      pick.id,
    );
    expect(initialNeutralStyle).not.toBeNull();
    expect(initialNeutralStyle?.linkColorCount).toBe(
      (initialNeutralStyle?.linkCount ?? 0) * 4,
    );
    expect(initialNeutralStyle?.incidentLink).not.toBeNull();
    expect(initialNeutralStyle?.unrelatedLink).not.toBeNull();
    expect(initialNeutralStyle?.incidentLink?.color[3]).toBeCloseTo(linkAlpha);
    expect(initialNeutralStyle?.unrelatedLink?.color[3]).toBeCloseTo(linkAlpha);
    // A point's resting alpha carries its enrichment state, so each sample's
    // own neutral value is what selection must keep or restore.
    const restingAlpha = {
      selected: initialNeutralStyle?.selected.color[3] ?? -1,
      neighbor: initialNeutralStyle?.neighbor?.color[3] ?? -1,
      unrelated: initialNeutralStyle?.unrelated?.color[3] ?? -1,
    };
    // Float32 on the GPU side, so membership is by closeness, not identity.
    for (const alpha of Object.values(restingAlpha)) {
      expect(
        RESTING_POINT_ALPHAS.some((a) => Math.abs(a - alpha) < 1e-3),
        `resting point alpha ${alpha}`,
      ).toBe(true);
    }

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
    await expect
      .poll(
        () =>
          page.evaluate(
            (id) =>
              (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.readSelectionStyle(id)?.unrelated?.color[3] ??
              -1,
            pick.id,
          ),
        { timeout: 8_000 },
      )
      .toBeCloseTo(offChainPointAlpha(invariantBefore.nodeCount));
    const selectedStyle = await page.evaluate(
      (id) =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.readSelectionStyle(
          id,
        ) ?? null,
      pick.id,
    );
    expect(selectedStyle).not.toBeNull();
    expect(selectedStyle?.pointColorCount).toBe(invariantBefore.nodeCount * 4);
    expect(selectedStyle?.linkColorCount).toBe(
      (selectedStyle?.linkCount ?? 0) * 4,
    );
    expect(selectedStyle?.selected.color[3]).toBe(1);
    // A neighbour is on the chain, so it is lit whatever its resting alpha.
    expect(selectedStyle?.neighbor?.color[3]).toBeCloseTo(LIT_ALPHA);
    expect(selectedStyle?.unrelated?.color[3]).toBeCloseTo(
      offChainPointAlpha(invariantBefore.nodeCount),
    );
    expect(selectedStyle?.incidentLink).not.toBeNull();
    expect(selectedStyle?.unrelatedLink).not.toBeNull();
    expect(selectedStyle?.incidentLink?.color[3]).toBeCloseTo(LIT_ALPHA);
    expect(selectedStyle?.unrelatedLink?.color[3]).toBeCloseTo(
      OFF_CHAIN_LINK_ALPHA,
    );
    expect(selectedStyle?.incidentLink?.color[3] ?? 0).toBeGreaterThan(
      selectedStyle?.unrelatedLink?.color[3] ?? 1,
    );
    expect(await livePointInvariant(page, pick.id)).toEqual(invariantBefore);

    // Click empty stage → selection clears. Target the TOP-CENTER edge: with a
    // selection active the FE1d detail panel overlays the RIGHT edge (the
    // detail overlay keeps the canvas full width), the IngestLauncher owns the bottom-left,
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
    await expect
      .poll(
        () =>
          page.evaluate(
            (id) =>
              (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.readSelectionStyle(id)?.unrelated?.color[3] ??
              -1,
            pick.id,
          ),
        { timeout: 8_000 },
      )
      .toBeCloseTo(restingAlpha.unrelated);
    const neutralStyle = await page.evaluate(
      (id) =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.readSelectionStyle(
          id,
        ) ?? null,
      pick.id,
    );
    expect(neutralStyle?.selected.color[3]).toBeCloseTo(restingAlpha.selected);
    expect(neutralStyle?.neighbor?.color[3]).toBeCloseTo(restingAlpha.neighbor);
    expect(neutralStyle?.unrelated?.color[3]).toBeCloseTo(
      restingAlpha.unrelated,
    );
    expect(neutralStyle?.incidentLink?.color[3]).toBeCloseTo(linkAlpha);
    expect(neutralStyle?.unrelatedLink?.color[3]).toBeCloseTo(linkAlpha);
    expect(await livePointInvariant(page, pick.id)).toEqual(invariantBefore);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("dots, links and the legend follow a theme change with no reload", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "theme follow runs once",
    );
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const pick = await pickCandidateNode(page, "connected");
    expect(pick, "a node with a neighbour must be found").not.toBeNull();
    if (!pick) return;

    // Each new hue clears 3:1 on white, so the graph draws it as written.
    const theme: Record<string, [number, number, number]> = {
      "--terminal-ansi-blue": [29, 78, 216],
      "--terminal-ansi-magenta": [134, 25, 143],
      "--terminal-ansi-yellow": [133, 77, 14],
      "--terminal-ansi-green": [22, 101, 52],
      "--terminal-ansi-cyan": [21, 94, 117],
      "--terminal-ansi-red": [153, 27, 27],
      "--muted-foreground": [63, 63, 70],
    };
    await page.evaluate((vars) => {
      (window as unknown as { __notReloaded?: boolean }).__notReloaded = true;
      const root = document.documentElement;
      root.classList.remove("dark");
      root.classList.add("light");
      root.style.colorScheme = "light";
      root.style.setProperty("--background", "#ffffff");
      for (const [name, [r, g, b]] of Object.entries(vars)) {
        root.style.setProperty(name, `rgb(${r}, ${g}, ${b})`);
        root.style.removeProperty(name.replace("ansi-", "ansi-bright-"));
      }
    }, theme);

    const firstSwatch = page
      .getByTestId("graph-legend")
      .locator('span[aria-hidden="true"]')
      .first();
    await expect(firstSwatch).toHaveCSS("background-color", "rgb(29, 78, 216)");
    const drawn = Object.values(theme).map((rgb) =>
      rgb.map((c) => c / 255).join(),
    );
    await expect
      .poll(
        () =>
          page.evaluate(
            ({ id, drawn }) => {
              const color = (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.readSelectionStyle(id)?.selected.color;
              if (color === undefined) return false;
              const rgb = color
                .slice(0, 3)
                .map((c) => Math.round(c * 255) / 255)
                .join();
              return drawn.includes(rgb);
            },
            { id: pick.id, drawn },
          ),
        { timeout: 8_000 },
      )
      .toBe(true);
    const style = await page.evaluate(
      (id) =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.readSelectionStyle(
          id,
        ) ?? null,
      pick.id,
    );
    expect(style?.incidentLink?.color[3]).toBeCloseTo(NEUTRAL_LINK_ALPHA.light);
    expect(
      await page.evaluate(
        () => (window as unknown as { __notReloaded?: boolean }).__notReloaded,
      ),
    ).toBe(true);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("zoom + pan operate (camera responds)", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "camera check runs once",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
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

    const arm = (action: string) =>
      page.evaluate((name) => {
        const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
        if (!seam) throw new Error("Cosmos seam unavailable");
        seam.armCameraProbe(name);
      }, action);
    const expectUserPaint = async (action: string) => {
      await expect
        .poll(
          () =>
            page.evaluate((name) => {
              const probe = (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.readCameraProbe();
              return (
                probe?.action === name &&
                probe.userDriven &&
                probe.startedAt !== null &&
                probe.firstMoveAt !== null &&
                probe.firstPaintAt !== null
              );
            }, action),
          { timeout: 10_000 },
        )
        .toBe(true);
    };
    const before = await cam();
    // Zoom: wheel-in changes Cosmos's scale transform.
    await page.mouse.move(cx, cy);
    await arm("wheel");
    await page.mouse.wheel(0, -500);
    await expectUserPaint("wheel");
    await expect
      .poll(async () => (await cam()).k, { timeout: 10_000 })
      .not.toBe(before.k);

    // Pan: drag moves the camera center (x/y).
    const afterWheel = await cam();
    await page.mouse.move(cx, cy);
    await arm("drag");
    await page.mouse.down();
    await page.mouse.move(cx - 200, cy - 120, { steps: 10 });
    await page.mouse.up();
    await expectUserPaint("drag");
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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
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

    // Fold: the F key hides the selected node's contains-descendants.
    await page.keyboard.press("f");
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    const hiddenFolded = await hudCount(page, "graph-hidden-count");
    expect(hiddenFolded).toBeGreaterThan(0);

    // Expand: F again restores every hidden node.
    await page.keyboard.press("f");
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  // The seam names an id alongside a coordinate; every test built on it inherits
  // that pairing, so it is asserted directly rather than through a consumer.
  test("seam pick coordinates resolve to the ids the seam named", async ({
    page,
  }, testInfo) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const candidates = await page.evaluate(
      () =>
        (
          window as unknown as CosmosWindow
        ).__hyllaCosmos?.getVisiblePointCandidates("foldable") ?? [],
    );
    expect(candidates.length).toBeGreaterThan(0);

    let hoverHits = 0;
    let idMatches = 0;
    let childMatches = 0;
    for (const target of candidates) {
      await page.mouse.move(target.x, target.y);
      await awaitHoverPick(page);
      const hovered = await page.evaluate(
        () =>
          (window as unknown as CosmosWindow).__hyllaCosmos?.hoveredNodeId ??
          null,
      );
      if (hovered === null) continue;
      hoverHits += 1;
      if (hovered === target.id) idMatches += 1;
      const stillFoldable = await page.evaluate(
        (id) =>
          (window as unknown as CosmosWindow).__hyllaCosmos?.hasChildren(id) ??
          false,
        target.id,
      );
      if (stillFoldable) childMatches += 1;
    }
    await page.screenshot({
      path: testInfo.outputPath("md-41.png"),
      fullPage: true,
    });
    const measured = `viewport=${testInfo.project.name} candidates=${candidates.length} hoverHits=${hoverHits} idMatches=${idMatches} childMatches=${childMatches}`;
    console.log(measured);
    await testInfo.attach("seam-pick-resolution", {
      body: measured,
      contentType: "text/plain",
    });

    expect(hoverHits).toBeGreaterThan(0);
    expect(idMatches).toBe(hoverHits);
    expect(childMatches).toBe(candidates.length);
  });

  // Nothing moves on hover. A pointer that rests on a node shows its hover
  // box beside it and lights its chain's links while nothing is selected;
  // no point, label or camera moves, and nothing is selected.
  test("a pointer resting on a node shows its hover box and lights its links, and moves nothing", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const points = await somePoints(page);
    expect(points.length).toBeGreaterThan(0);
    const before = await mapStill(page, points);

    const target = await pickCandidateNode(page, "connected");
    expect(target, "a hoverable node must be found").not.toBeNull();
    if (target === null) return;
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();
    await expect(hover.locator(".flow-hover-title")).not.toHaveText("");
    await expect(hover.locator(".flow-hover-detail")).not.toHaveText("");
    // Beside the point, never over it.
    const box = await hover.boundingBox();
    expect(box).not.toBeNull();
    if (box === null) return;
    expect(
      target.sx >= box.x &&
        target.sx <= box.x + box.width &&
        target.sy >= box.y &&
        target.sy <= box.y + box.height,
    ).toBe(false);
    // Its links are lit as a selection lights them.
    await expect
      .poll(async () => (await incidentLinkAlpha(page, target.id)) ?? -1)
      .toBe(LIT_ALPHA);
    expect(await mapStill(page, points)).toEqual(before);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      "selected: none",
    );
    await expect(
      page.locator('[data-testid="graph-label"][data-pinned="true"]'),
    ).toHaveCount(0);
  });

  test("the hover box goes when the pointer leaves the node, and on Esc", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const points = await somePoints(page);
    expect(points.length).toBeGreaterThan(0);
    const before = await mapStill(page, points);
    const mode = await pageMode(page);

    const target = await pickCandidateNode(page, "connected");
    expect(target, "a hoverable node must be found").not.toBeNull();
    if (target === null) return;
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();

    // Leaving the node ends it, and puts the links back as they rest.
    await toEmptyStage(page);
    await expect(hover).toHaveCount(0);
    await expect
      .poll(async () => (await incidentLinkAlpha(page, target.id)) ?? -1)
      .toBeCloseTo(NEUTRAL_LINK_ALPHA[mode]);

    // Esc ends it, and steps back from nothing else.
    await page.mouse.move(target.sx, target.sy);
    await expect(hover).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(hover).toHaveCount(0);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      "selected: none",
    );
    expect(await mapStill(page, points)).toEqual(before);
  });

  test("a pointer already resting where the map appears shows its box from the place its arrival gives, with no move", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    // A point that shows a box is found first; the mouse then leaves the map,
    // so the box it showed goes.
    const target = await pickCandidateNode(page, "connected");
    expect(target, "a hoverable node must be found").not.toBeNull();
    if (target === null) return;
    const hover = page.getByRole("tooltip");
    await toEmptyStage(page);
    await expect(hover).toHaveCount(0);
    // WebKit tells of a mouse under a new element by its arrival alone, with
    // its place and no move; Chromium waits for a move, so the arrival is
    // sent here once, as WebKit sends it.
    await page.evaluate(
      ({ x, y }) => {
        const canvas = document.querySelector(
          '[data-testid="cosmos-graph"] canvas',
        );
        if (canvas === null) throw new Error("no renderer canvas");
        const init: PointerEventInit = {
          pointerType: "mouse",
          pointerId: 1,
          isPrimary: true,
          buttons: 0,
          clientX: x,
          clientY: y,
          composed: true,
        };
        canvas.dispatchEvent(
          new PointerEvent("pointerover", { ...init, bubbles: true }),
        );
        canvas.dispatchEvent(new PointerEvent("pointerenter", init));
      },
      { x: target.sx, y: target.sy },
    );
    await expect(hover).toBeVisible();
  });

  test("a window resize while the map's hover box shows takes the box away: no box is left where the point was", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const target = await pickCandidateNode(page, "connected");
    expect(target, "a hoverable node must be found").not.toBeNull();
    if (target === null) return;
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();
    const size = page.viewportSize();
    if (size === null) throw new Error("no viewport size");
    await page.setViewportSize({
      width: Math.round(size.width * 0.8),
      height: Math.round(size.height * 0.8),
    });
    await expect(hover).toHaveCount(0);
  });

  test("an Esc from a field outside the canvas is the field's: the hover box stays", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const target = await pickCandidateNode(page, "connected");
    expect(target, "a hoverable node must be found").not.toBeNull();
    if (target === null) return;
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();

    // The keys move to the search field with the pointer still on the node.
    const field = page.getByTestId("search-input");
    await field.focus();
    await page.keyboard.press("Escape");
    await expect(field).toBeFocused();
    await expect(hover).toBeVisible();
  });

  test("a pen that rests on a node shows its hover box, and leaving the canvas takes it away", async ({
    page,
  }) => {
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const candidates = await page.evaluate(
      () =>
        (
          window as unknown as CosmosWindow
        ).__hyllaCosmos?.getVisiblePointCandidates("connected") ?? [],
    );
    expect(candidates.length).toBeGreaterThan(0);
    // A pen as the browser reports it: enter and move on the renderer's
    // canvas; on leaving, the canvas and then its host are left.
    const pen = (type: string, x: number, y: number) =>
      page.evaluate(
        ({ type, x, y }) => {
          const host = document.querySelector('[data-testid="cosmos-graph"]');
          const canvas = host?.querySelector("canvas");
          if (!host || !canvas) throw new Error("no renderer canvas");
          const init = (bubbles: boolean): PointerEventInit => ({
            pointerType: "pen",
            pointerId: 7,
            isPrimary: true,
            buttons: 0,
            clientX: x,
            clientY: y,
            bubbles,
            composed: true,
          });
          if (type === "pointerleave") {
            canvas.dispatchEvent(new PointerEvent(type, init(false)));
            host.dispatchEvent(new PointerEvent(type, init(false)));
            return;
          }
          canvas.dispatchEvent(
            new PointerEvent(type, init(type !== "pointerenter")),
          );
        },
        { type, x, y },
      );
    const hover = page.getByRole("tooltip");
    let rested: { x: number; y: number } | null = null;
    for (const c of candidates.slice(0, 12)) {
      await pen("pointerenter", c.x, c.y);
      await pen("pointermove", c.x, c.y);
      const shown = await expect(hover)
        .toBeVisible({ timeout: 2_000 })
        .then(
          () => true,
          () => false,
        );
      if (shown) {
        rested = c;
        break;
      }
    }
    expect(rested, "a pen must rest on a node").not.toBeNull();
    if (rested === null) return;
    await pen("pointerleave", rested.x, -10);
    await expect(hover).toHaveCount(0);
  });

  test("keyboard fold control collapses and expands the selected subtree", async ({
    page,
  }) => {
    // This is a semantic interaction lock, not a camera/fold performance
    // measurement. The real 65,275-node cold load remains explicit telemetry.
    test.setTimeout(90_000);

    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const foldable = await pickCandidateNode(page, "foldable");
    expect(
      foldable,
      "the live corpus must expose a Cosmos-picked foldable node",
    ).not.toBeNull();
    if (!foldable) return;

    const invariantBefore = await livePointInvariant(page, foldable.id);
    expect(invariantBefore.rendererGeneration).not.toBeNull();
    expect(invariantBefore.rendererGeneration).toBeGreaterThan(0);
    expect(invariantBefore.index).not.toBeNull();
    expect(invariantBefore.position).not.toBeNull();
    expect(await hudCount(page, "graph-folded-count")).toBe(0);
    expect(await hudCount(page, "graph-hidden-count")).toBe(0);

    // Cosmos picking is setup only. All fold/expand input below is keyboard
    // activation of the viewport-visible native button.
    await page.mouse.click(foldable.sx, foldable.sy);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
      { timeout: 8_000 },
    );
    await expect(page.getByTestId("node-detail-panel")).toBeVisible({
      timeout: 8_000,
    });

    const canvasAction = page.getByTestId("graph-fold-selected");
    const panelAction = page.getByTestId("node-detail-fold-selected");
    // Where the info box is a sheet (the narrow and phone bands) it carries
    // the action; in the wide band the status box in the docked column does.
    const sheet =
      (await page
        .getByTestId("graph-frame")
        .getAttribute("data-graph-band")) !== "wide";
    const visibleAction = sheet ? panelAction : canvasAction;
    const hiddenAction = sheet ? canvasAction : panelAction;
    await expect(visibleAction).toBeVisible();
    await expect(hiddenAction).toBeHidden();

    const collapseByRole = page.getByRole("button", {
      name: "Collapse selected subtree",
    });
    await expect(collapseByRole).toHaveCount(1);
    await expect(collapseByRole).toBeEnabled();
    await expect(collapseByRole).toHaveAttribute("aria-pressed", "false");
    await collapseByRole.focus();
    await expect(visibleAction).toBeFocused();

    await page.keyboard.press("Enter");
    await expect(visibleAction).toHaveAttribute("aria-pressed", "true");
    await expect(visibleAction).toHaveAccessibleName("Expand selected subtree");
    await expect(visibleAction).toBeFocused();
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
    );
    expect(await livePointInvariant(page, foldable.id)).toEqual(
      invariantBefore,
    );
    const foldedRootStyle = await page.evaluate(
      (id) =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.readSelectionStyle(
          id,
        ) ?? null,
      foldable.id,
    );
    expect(foldedRootStyle?.selected.id).toBe(foldable.id);
    expect(foldedRootStyle?.selected.color[3]).toBe(1);

    await page.keyboard.press("Space");
    await expect(visibleAction).toHaveAttribute("aria-pressed", "false");
    await expect(visibleAction).toHaveAccessibleName(
      "Collapse selected subtree",
    );
    await expect(visibleAction).toBeFocused();
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
    );
    expect(await livePointInvariant(page, foldable.id)).toEqual(
      invariantBefore,
    );

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  // Selecting opens the detail overlay without resizing the canvas, so the
  // same user-picked pixel still holds the node for the second click, which
  // pins it.
  test("a second click on the SAME node pins its chain; Esc steps back (canvas stable)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "select+pin nav runs once (md+ dock path)",
    );
    // Console MUST stay clean across load + select + fold re-renders — the FC1
    // `no program for node type "circle"` crash would surface here (acceptance 3).
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const foldable = await pickCandidateNode(page, "foldable");
    expect(
      foldable,
      "corpus must expose a foldable node in the left canvas",
    ).not.toBeNull();
    if (!foldable) return;

    const invariantBefore = await livePointInvariant(page, foldable.id);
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
    expect(await livePointInvariant(page, foldable.id)).toEqual(
      invariantBefore,
    );

    const panel = page.getByTestId("node-detail-panel");
    await expect(panel).toHaveAttribute("data-pinned", "false");
    await expect(page.getByTestId("graph-pin")).toHaveCount(0);

    // The second click on the SAME pixel pins: the graph shows only the chain
    // and says how many nodes it hides. A pin hides nothing by fold.
    await page.mouse.click(foldable.sx, foldable.sy);
    await expect(panel).toHaveAttribute("data-pinned", "true");
    await expect(page.getByTestId("graph-pin")).toContainText("hidden off");
    expect(await hudCount(page, "graph-hidden-count")).toBe(0);
    expect(await livePointInvariant(page, foldable.id)).toEqual(
      invariantBefore,
    );

    // A background click does nothing while pinned. Top-center is empty
    // canvas at every viewport (see the select test above).
    await page.mouse.click(rootBox.x + rootBox.width * 0.5, rootBox.y + 6);
    await expect(panel).toHaveAttribute("data-pinned", "true");

    // Esc steps back once per press: first the pin, then the selection.
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("graph-pin")).toHaveCount(0);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
    );
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("graph-selection")).toHaveText(
      "selected: none",
    );
    // The clear gives the whole graph back in a glide from the pin's frame:
    // the picked pixel holds the node again once the camera has stopped.
    let lastCamera: { x: number; y: number; k: number } | null = null;
    await expect
      .poll(async () => {
        const camera = await page.evaluate(
          () =>
            (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera() ??
            null,
        );
        const still =
          camera !== null &&
          lastCamera !== null &&
          camera.x === lastCamera.x &&
          camera.y === lastCamera.y &&
          camera.k === lastCamera.k;
        lastCamera = camera;
        return still;
      })
      .toBe(true);

    // Two quick clicks are a first click and a second click: select, then pin.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
      { timeout: 8_000 },
    );
    await expect(panel).toHaveAttribute("data-pinned", "true");
    expect(await livePointInvariant(page, foldable.id)).toEqual(
      invariantBefore,
    );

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
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const node = await pickCandidateNode(page, "connected");
    expect(node, "corpus must expose a selectable node").not.toBeNull();
    if (!node) return;

    await page.mouse.click(node.sx, node.sy);
    await expect(page.getByTestId("node-detail-panel")).toBeVisible({
      timeout: 8_000,
    });

    // The box is pinned to the graph's height, and its own body scrolls under
    // a header that stays put, so tall detail scrolls in place instead of
    // growing the box past the viewport and clipping below GraphBody's
    // `overflow-hidden`. Filler taller than any screen proves it with any
    // corpus: the box keeps its height, the body scrolls, and the filler's end
    // is reached.
    const panel = page.getByTestId("node-detail-panel");
    const body = page.getByTestId("node-detail-body");
    const measure = () =>
      panel.evaluate((el) => {
        const b = el.querySelector<HTMLElement>(
          '[data-testid="node-detail-body"]',
        );
        if (!b) throw new Error("node-detail-body missing");
        const box = el.getBoundingClientRect();
        return {
          top: box.top,
          bottom: box.bottom,
          height: box.height,
          vh: window.innerHeight,
          bodyOverflowY: getComputedStyle(b).overflowY,
          bodyClient: b.clientHeight,
          bodyScroll: b.scrollHeight,
        };
      });
    const before = await measure();
    expect(before.bodyOverflowY).toBe("auto");
    expect(before.top).toBeGreaterThanOrEqual(0);
    expect(before.bottom).toBeLessThanOrEqual(before.vh);

    await body.evaluate((el) => {
      const filler = document.createElement("div");
      filler.dataset.testid = "e2e-tall-filler";
      filler.style.height = `${window.innerHeight * 3}px`;
      filler.style.flexShrink = "0";
      el.appendChild(filler);
    });
    const tall = await measure();
    expect(tall.height, "the box never grows with its content").toBe(
      before.height,
    );
    expect(tall.bottom).toBeLessThanOrEqual(tall.vh);
    expect(tall.bodyScroll).toBeGreaterThan(tall.bodyClient);
    const reach = await body.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
      const filler = el.querySelector<HTMLElement>(
        '[data-testid="e2e-tall-filler"]',
      );
      if (!filler) throw new Error("filler missing");
      const end = filler.getBoundingClientRect().bottom;
      const bodyBottom = el.getBoundingClientRect().bottom;
      const scrolled = el.scrollTop;
      filler.remove();
      return { end, bodyBottom, scrolled };
    });
    expect(reach.scrolled).toBeGreaterThan(0);
    expect(reach.end).toBeLessThanOrEqual(reach.bodyBottom + 1);
    await expect(page.getByTestId("node-detail-header")).toBeInViewport();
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

test.describe("graph canvas under a finger", () => {
  test.use({ hasTouch: true });

  test("a tap shows no hover box; it selects as it always has", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "touch is viewport-agnostic — runs once",
    );
    test.setTimeout(90_000);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);
    const candidates = await page.evaluate(
      () =>
        (
          window as unknown as CosmosWindow
        ).__hyllaCosmos?.getVisiblePointCandidates("connected") ?? [],
    );
    expect(candidates.length).toBeGreaterThan(0);
    const selection = page.getByTestId("graph-selection");
    let tapped: string | null = null;
    for (const target of candidates.slice(0, 12)) {
      await page.touchscreen.tap(target.x, target.y);
      const landed = await expect(selection)
        .not.toHaveText("selected: none", { timeout: 2_000 })
        .then(
          () => true,
          () => false,
        );
      if (landed) {
        tapped = target.id;
        break;
      }
    }
    expect(tapped, "a tap must land on a node").not.toBeNull();
    // Past the rest a pointer would take: a finger never shows the box.
    await page.waitForTimeout(300);
    await expect(page.getByRole("tooltip")).toHaveCount(0);
  });
});
