import { graphLayoutFor } from "../../src/features/graph/graphLayout";
import {
  aimedBox,
  focusTarget,
  type ShownBox,
  sheetViewFor,
} from "../../src/features/graph/stage";
import { BACKEND_ADDR, backendRoute } from "./backend";
import {
  collectBrowserErrors,
  collectConsoleErrors,
  collectPageErrors,
} from "./console-collectors";
import { skipUnlessDogfoodCorpus } from "./corpus-scope";
import { expect, type Page, test } from "./protocol-capture";

/**
 * FE2 — search pane (SEARCH-FIRST) vs the LIVE devserver's exact
 * 65,275-declaration hylla@main view (never a fixture/binding-less build).
 * Drives the real `/graph.html` Cosmos canvas + the mounted
 * {@link SearchPane} against http://127.0.0.1:4952.
 *
 * Scope is deep-linked to the canonical `hylla@main` artifact, whose tracked
 * manifest locks the exact 65,275-declaration view, so the decl-level view +
 * scoped search hit the same KNOWN-populated graph in every viewport project.
 * The devserver's native `dev_cors` layer owns ACAO; no test-side response
 * re-serving or header injection remains.
 *
 * Membership is proved from the live `graph_view` product response; the narrow
 * DEV `window.__hyllaCosmos` seam exposes only readiness, camera/style samples,
 * stable semantic indices, and a derived point screen position. Search focus
 * therefore proves the real capability without leaking renderer methods.
 *
 * Acceptance:
 *  (1) a query returns hits; clicking an on-canvas hit selects the exact NodeId,
 *      locks its neighborhood style through camera settlement, AND flies the
 *      camera to it (`k` → GraphCanvas `FOCUS_SCALE`);
 *  (2) a truncated page shows load-more w/ honest counts (grows on click); a
 *      drained page shows none;
 *  (3) a backend error surfaces `[role="alert"]`/`[data-tone="error"]`; an empty
 *      result set shows an explicit empty state (never blank);
 *  (4) 3 viewports (config projects), 0 console errors.
 */

const GRAPH_URL = "/graph.html?artifact_id=hylla&branch=main";
const BACKEND = BACKEND_ADDR;
const SEARCH_ARTIFACT = {
  artifact_id: "hylla",
  branch: "main",
};
const CANONICAL_NODE_TOTAL = 65_275;
const CANONICAL_EDGE_TOTAL = 72_896;
/** Current GraphCanvas product focus target (`FOCUS_SCALE`). */
const FOCUS_SCALE = 3;

/** Narrow, data-only DEV seam; no renderer instance escapes. */
interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  readonly focusedNodeId: string | null;
  getCamera(): { x: number; y: number; k: number };
  getPointIndex(id: string): number | null;
  getPointScreenPosition(id: string): { x: number; y: number } | null;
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

/** The selection's chain is drawn solid; what is off it nearly vanishes. In a
 * codebase-sized graph a point off the chain dims to 0.1. */
const LIT_ALPHA = 1;
const OFF_CHAIN_POINT_ALPHA = 0.1;
const OFF_CHAIN_LINK_ALPHA = 0.03;

/**
 * The theme's `--primary` as renderer channels: the selection is drawn in the
 * theme's accent.
 */
async function themeSelection(page: Page): Promise<{ primary: number[] }> {
  return page.evaluate(() => {
    const root = document.documentElement;
    const css = getComputedStyle(root).getPropertyValue("--primary").trim();
    const context = document.createElement("canvas").getContext("2d");
    if (context === null) return { primary: [] };
    context.fillStyle = css;
    context.fillRect(0, 0, 1, 1);
    const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
    return { primary: [r / 255, g / 255, b / 255] };
  });
}

/** Navigate and wait until the live projection reaches Cosmos. */
async function bootGraph(page: Page): Promise<void> {
  await page.goto(GRAPH_URL);
  await expect(page.getByTestId("graph-hud")).toBeAttached({ timeout: 20_000 });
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
  test.beforeEach(async ({ request }) => {
    // Whole canonical-corpus setup/search/screenshot orchestration only; the
    // camera-focus polls below remain independently capped at 3 seconds.
    test.setTimeout(180_000);
    await skipUnlessDogfoodCorpus(request);
  });

  test("query returns hits; clicking an on-canvas hit selects + focuses it", async ({
    page,
    request,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    await bootGraph(page);
    if (testInfo.project.name === "mobile-375x667") {
      // On the phone the picker waits behind its bar button, closed, so the
      // search field has the bar's first row to itself.
      await expect(
        page
          .getByRole("toolbar", { name: "Graph boxes" })
          .getByRole("button", { name: "Artifacts", exact: true }),
      ).toHaveAttribute("aria-expanded", "false");
      await expect(page.getByTestId("artifact-pane")).toBeHidden();
    }

    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-results")).toBeVisible({
      timeout: 30_000,
    });
    const hitCount = await page.getByTestId("search-hit").count();
    expect(hitCount).toBeGreaterThan(0);

    // Search spans the whole scope while the canvas renders a decl-level subset.
    // Prove membership from the live product graph_view response, never from a
    // renderer object or a test-only coordinate API.
    const hitIds = await page
      .getByTestId("search-hit")
      .evaluateAll((els) =>
        els.map((e) => e.getAttribute("data-node-id") ?? ""),
      );
    const viewResponse = await request.post(`http://${BACKEND}/graph_view`, {
      data: {
        scope: { Artifact: SEARCH_ARTIFACT },
        kinds: [],
        include_concept_groups: false,
      },
    });
    expect(
      viewResponse.ok(),
      `graph_view failed: ${viewResponse.status()} ${await viewResponse.text()}`,
    ).toBe(true);
    const view = (await viewResponse.json()) as {
      nodes: { id: string }[];
      edges: unknown[];
      node_total: number;
      edge_total: number;
    };
    expect(view.node_total).toBe(CANONICAL_NODE_TOTAL);
    expect(view.nodes).toHaveLength(CANONICAL_NODE_TOTAL);
    expect(view.edge_total).toBe(CANONICAL_EDGE_TOTAL);
    expect(view.edges).toHaveLength(CANONICAL_EDGE_TOTAL);
    const viewIds = new Set(view.nodes.map((node) => node.id));
    const onCanvas = hitIds.filter((id) => viewIds.has(id));
    expect(
      onCanvas.length,
      "at least one hit must be on-canvas to prove focus",
    ).toBeGreaterThan(0);
    // FE3c-C needs a live, product-proven search hit whose rendered neighborhood
    // can lock every selection-style relation. The DEV seam chooses only among
    // ids already established as members by graph_view above; it is not a
    // substitute membership authority.
    const targetId = await page.evaluate((candidateIds) => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      return (
        candidateIds.find((id) => {
          const style = seam?.readSelectionStyle(id) ?? null;
          return (
            style !== null &&
            style.neighbor !== null &&
            style.unrelated !== null &&
            style.incidentLink !== null &&
            style.unrelatedLink !== null
          );
        }) ?? null
      );
    }, onCanvas);
    expect(
      targetId,
      "an on-canvas search hit must expose neighbor/unrelated point and link samples",
    ).not.toBeNull();
    if (targetId === null) {
      throw new Error("no style-complete on-canvas search hit");
    }
    const expectedIndex = view.nodes.findIndex((node) => node.id === targetId);
    expect(
      expectedIndex,
      "the selected NodeId must retain its authoritative graph_view index",
    ).toBeGreaterThanOrEqual(0);

    const cameraBefore = await page.evaluate(
      () =>
        (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera() ?? {
          x: -1,
          y: -1,
          k: -1,
        },
    );

    // The info box as the pick finds it: the focus aims above it when it
    // already shows the picked node, else above the sheet's cap. Nothing may
    // be selected yet, and then no box is in the page.
    const selectionAtPick = await page
      .getByTestId("graph-selection")
      .textContent();
    const panelAtPick = page.getByTestId("node-detail-panel");
    const sheetAtPick =
      (await panelAtPick.count()) === 0
        ? null
        : await panelAtPick.boundingBox();
    const boxAtPick: ShownBox | null =
      sheetAtPick === null
        ? null
        : {
            pinned: (await panelAtPick.getAttribute("data-pinned")) === "true",
            top: sheetAtPick.y,
            left: sheetAtPick.x,
          };

    await page
      .locator(`[data-testid="search-hit"][data-node-id="${targetId}"]`)
      .click();

    // Selection recorded in the store (surfaced in the canvas HUD).
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${targetId}`,
    );
    await expect(page.getByTestId("search-offcanvas")).toHaveCount(0);
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              (window as unknown as CosmosWindow).__hyllaCosmos
                ?.focusedNodeId ?? null,
          ),
        { timeout: 8000 },
      )
      .toBe(targetId);
    await expect
      .poll(
        () =>
          page.evaluate(
            (id) =>
              (
                window as unknown as CosmosWindow
              ).__hyllaCosmos?.readSelectionStyle(id)?.unrelated?.color[3] ??
              -1,
            targetId,
          ),
        { timeout: 8000 },
      )
      .toBeCloseTo(OFF_CHAIN_POINT_ALPHA);

    // Selection styling must converge independently of the camera animation:
    // exact semantic id/index, full typed-array cardinality, and the complete
    // selected-neighborhood alpha/link relations all lock before camera checks.
    const styleBeforeCameraSettle = await page.evaluate((id) => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      return {
        focusedNodeId: seam?.focusedNodeId ?? null,
        nodeCount: seam?.nodeCount ?? -1,
        pointIndex: seam?.getPointIndex(id) ?? null,
        style: seam?.readSelectionStyle(id) ?? null,
      };
    }, targetId);
    expect(styleBeforeCameraSettle.focusedNodeId).toBe(targetId);
    expect(styleBeforeCameraSettle.pointIndex).not.toBeNull();
    expect(styleBeforeCameraSettle.nodeCount).toBe(CANONICAL_NODE_TOTAL);
    expect(styleBeforeCameraSettle.pointIndex).toBe(expectedIndex);
    expect(styleBeforeCameraSettle.style).not.toBeNull();
    expect(styleBeforeCameraSettle.style?.selected.id).toBe(targetId);
    expect(styleBeforeCameraSettle.style?.selected.index).toBe(expectedIndex);
    expect(styleBeforeCameraSettle.style?.selected.index).toBe(
      styleBeforeCameraSettle.pointIndex,
    );
    expect(styleBeforeCameraSettle.style?.pointColorCount).toBe(
      CANONICAL_NODE_TOTAL * 4,
    );
    expect(styleBeforeCameraSettle.style?.pointColorCount).toBe(
      styleBeforeCameraSettle.nodeCount * 4,
    );
    expect(styleBeforeCameraSettle.style?.linkColorCount).toBe(
      (styleBeforeCameraSettle.style?.linkCount ?? 0) * 4,
    );
    const theme = await themeSelection(page);
    expect(styleBeforeCameraSettle.style?.selected.color.slice(0, 3)).toEqual(
      theme.primary.map((c) => expect.closeTo(c, 2)),
    );
    expect(styleBeforeCameraSettle.style?.selected.color[3]).toBe(1);
    // A neighbour is on the selection's chain (`toCosmos.ts`), so it is lit.
    expect(styleBeforeCameraSettle.style?.neighbor?.color[3]).toBeCloseTo(
      LIT_ALPHA,
    );
    expect(styleBeforeCameraSettle.style?.unrelated?.color[3]).toBeCloseTo(
      OFF_CHAIN_POINT_ALPHA,
    );
    expect(styleBeforeCameraSettle.style?.incidentLink?.color[3]).toBeCloseTo(
      LIT_ALPHA,
    );
    expect(styleBeforeCameraSettle.style?.unrelatedLink?.color[3]).toBeCloseTo(
      OFF_CHAIN_LINK_ALPHA,
    );
    expect(
      styleBeforeCameraSettle.style?.incidentLink?.color[3] ?? 0,
    ).toBeGreaterThan(
      styleBeforeCameraSettle.style?.unrelatedLink?.color[3] ?? 1,
    );

    // GraphCanvas's focus glides to FOCUS_SCALE=3 over 500ms. Poll the
    // data-only camera transform through completion.
    await expect
      .poll(
        () =>
          page.evaluate(
            () =>
              (window as unknown as CosmosWindow).__hyllaCosmos?.getCamera()
                .k ?? -1,
          ),
        { timeout: 3000 },
      )
      .toBeCloseTo(FOCUS_SCALE, 1);

    // `spaceToScreenPosition` is canvas-local and top-left-oriented. The target,
    // not merely the camera scale, must land where the focus puts it, in one
    // move: the canvas centre, or, when the centre lies under the info box,
    // the least pan out from under it. It aims beside the box shown at the
    // pick, or the box at its largest when none was shown. The graph lays
    // itself out by its own frame, and the target comes from the same
    // functions the canvas uses.
    const canvasBox = await page
      .getByTestId("cosmos-graph")
      .locator("canvas")
      .boundingBox();
    expect(canvasBox).not.toBeNull();
    if (!canvasBox) throw new Error("Cosmos canvas has no bounding box");
    const frameBox = await page.getByTestId("graph-frame").boundingBox();
    if (!frameBox) throw new Error("the graph frame has no bounding box");
    const layout = graphLayoutFor(frameBox.width, frameBox.height);
    const expectedAt = (): { x: number; y: number } =>
      focusTarget(
        canvasBox,
        sheetViewFor(
          {
            width: canvasBox.width,
            height: canvasBox.height,
            bottom: canvasBox.y + canvasBox.height,
            right: canvasBox.x + canvasBox.width,
          },
          aimedBox({
            mounted: boxAtPick,
            shown:
              selectionAtPick === `selected: ${targetId}` ? targetId : null,
            target: targetId,
            sheetGiven: true,
          }),
          layout,
        ),
      );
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
          const expected = expectedAt();
          return Math.max(
            Math.abs(point.x - expected.x),
            Math.abs(point.y - expected.y),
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
    if (!targetPosition)
      throw new Error("focused point position is unavailable");
    const expected = expectedAt();
    expect(Math.abs(targetPosition.x - expected.x)).toBeLessThanOrEqual(2);
    expect(Math.abs(targetPosition.y - expected.y)).toBeLessThanOrEqual(2);

    // An anchor measured from the page alone: once the picked node's detail
    // has loaded, the sheet is at its full height, and the node's point still
    // sits above the sheet's top edge.
    if (layout.sheet) {
      await expect(page.getByTestId("node-detail-id")).toHaveText(targetId);
      const sheetLoaded = await page
        .getByTestId("node-detail-panel")
        .boundingBox();
      expect(sheetLoaded).not.toBeNull();
      if (!sheetLoaded) throw new Error("the loaded sheet has no bounding box");
      const pointLoaded = await page.evaluate(
        (id) =>
          (
            window as unknown as CosmosWindow
          ).__hyllaCosmos?.getPointScreenPosition(id) ?? null,
        targetId,
      );
      expect(pointLoaded).not.toBeNull();
      if (!pointLoaded)
        throw new Error("focused point position is unavailable");
      expect(canvasBox.y + pointLoaded.y).toBeLessThan(sheetLoaded.y);
    }
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${targetId}`,
    );
    await expect(page.getByTestId("search-offcanvas")).toHaveCount(0);

    // Camera settlement must not clear, retarget, or neutralize the search-
    // originated selection. The sampled styles and typed-array cardinalities
    // remain byte-for-byte stable across the focus animation.
    const styleAfterCameraSettle = await page.evaluate((id) => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      return {
        focusedNodeId: seam?.focusedNodeId ?? null,
        nodeCount: seam?.nodeCount ?? -1,
        pointIndex: seam?.getPointIndex(id) ?? null,
        style: seam?.readSelectionStyle(id) ?? null,
      };
    }, targetId);
    expect(styleAfterCameraSettle).toEqual(styleBeforeCameraSettle);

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
    const alerts = await page
      .locator('[role="alert"],[data-tone="error"]')
      .count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("truncated page shows honest load-more that grows; drained page shows none", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    await bootGraph(page);

    // Truncated: a broad query hits the 20-row page cap → load-more + honest count.
    await typeQuery(page, "Snapshot");
    await expect(page.getByTestId("search-count")).toContainText(
      "more available",
      {
        timeout: 10_000,
      },
    );
    const firstCount = await page.getByTestId("search-hit").count();
    expect(firstCount).toBe(20);
    const loadMore = page.getByTestId("search-load-more");
    await expect(loadMore).toBeVisible();
    await expect(loadMore).toBeEnabled();

    await loadMore.press("Enter");
    await expect
      .poll(() => page.getByTestId("search-hit").count(), { timeout: 10_000 })
      .toBeGreaterThan(firstCount);

    await page.screenshot({
      path: `.playwright-mcp/fe2-loadmore-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Drained: a deterministic canonical nonempty query fits on one page, so it
    // proves the no-continuation state without scanning an unbounded broad query.
    await typeQuery(page, "PromoteDivergence");
    await expect(page.getByTestId("search-count")).toContainText("(all)", {
      timeout: 30_000,
    });
    await expect(page.getByTestId("search-results")).toBeVisible();
    const drainedCount = await page.getByTestId("search-hit").count();
    expect(drainedCount).toBeGreaterThan(0);
    expect(drainedCount).toBeLessThan(20);
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    const alerts = await page
      .locator('[role="alert"],[data-tone="error"]')
      .count();
    expect(alerts).toBe(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("hits sharing a name are told apart by a visible location", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    await bootGraph(page);

    // `expected_snapshot` is pinned because the live corpus answers it with a
    // page whose rows share a name, and three of which share a name, a kind AND
    // a file — so only a segment BELOW the file can separate them. A query
    // returning varied names would pass without the location being shown at all.
    await typeQuery(page, "expected_snapshot");
    await expect(page.getByTestId("search-results")).toBeVisible({
      timeout: 30_000,
    });
    const rows = page.getByTestId("search-hit");
    await expect
      .poll(() => rows.count(), { timeout: 10_000 })
      .toBeGreaterThan(1);

    // Every row carries a location, and it is TEXT — an id hidden in an
    // attribute is not something a person can read off the screen.
    const wheres = await page
      .getByTestId("search-hit-where")
      .evaluateAll((els) => els.map((e) => (e.textContent ?? "").trim()));
    expect(wheres).toHaveLength(await rows.count());
    expect(wheres.every((w) => w.length > 0)).toBe(true);

    // The acceptance: no two rows read the same. A duplicate pair is a person
    // being asked to choose between two things that look identical.
    const rendered = await rows.evaluateAll((els) =>
      els.map((e) => (e.textContent ?? "").replace(/\s+/g, " ").trim()),
    );
    const duplicates = rendered.filter(
      (text, i) => rendered.indexOf(text) !== i,
    );
    expect(
      duplicates,
      `rows that read identically: ${duplicates.join(" | ")}`,
    ).toHaveLength(0);

    await page.screenshot({
      path: `.playwright-mcp/fe2-distinguishable-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("empty result set shows an explicit empty state, never blank", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    await bootGraph(page);

    // Compose at runtime so the exact token is absent from this self-ingested source.
    const emptyQuery = ["zz9qx", "runtime", "never", "token"].join("");
    await typeQuery(page, emptyQuery);
    await expect(page.getByTestId("search-empty")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId("search-results")).toHaveCount(0);
    await expect(page.getByTestId("search-load-more")).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe2-empty-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("backend search error surfaces a role=alert / data-tone=error node", async ({
    page,
  }) => {
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);
    await bootGraph(page);
    // Force the NEXT /search to fail (still live for every other route). Registered
    // BEFORE typing so the debounced request lands on the 500.
    await page.route(backendRoute("\\/search"), async (route) => {
      await route.fulfill({
        status: 500,
        headers: { "access-control-allow-origin": "*" },
        body: "forced search failure",
      });
    });

    await typeQuery(page, "anything");
    const alert = page.getByTestId("search-error");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    // The Alert primitive carries BOTH surfaces: role=alert + data-tone=error.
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
