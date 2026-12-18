import { collectBrowserErrors } from "./console-collectors";
import { pressTab } from "./focus-tab";
import { expectCanvasFillsItsArea } from "./graph-frame";
import { pickCandidateNode } from "./hover-sweep";
import { expect, type Page, test } from "./protocol-capture";
import {
  ingestStandalone,
  makeStandaloneRepo,
  type StandaloneRepo,
} from "./standalone-repo";

/**
 * FE1e — the DURABLE graph e2e suite: locks the full FE1a–d lifecycle end to
 * end against the LIVE devserver's exact 65,275-declaration hylla@main view
 * (http://127.0.0.1:4952), driven through the real `/graph.html` window
 * (never a binding-less static build; a dead backend = a loud
 * failure, never a fixture false-PASS).
 *
 * NATIVE CORS (devserver `dev_cors`): the browser fetches :1420 → :4952 over
 * the product's own `Access-Control-Allow-Origin: *` layer. No test-side CORS
 * passthrough remains; fault-injection routes elsewhere alter failures only.
 *
 * Covers (GREEN, live-locked): (1) load-at-scale + 0 console errors across 3
 * viewports; (2) FE1d select→detail panel + edge-row nav; (3) fold/expand
 * (select, then the F key folds the contains-subtree, F again expands);
 * (4) F1 head-poll live-growth (out-of-process /ingest → poll observes max_snapshot
 * + drives a graph_view refetch, surface survives the re-render); (5) bad-scope
 * fail-loud surfacing BOTH `[role="alert"]` AND `[data-tone="error"]`, tied to the
 * live backend's genuine bad-scope 4xx contract.
 *
 * Each test's block comment names the failure it guards against. No
 * `test.fixme` remains:
 * every assertion drives a real-user code path against the live backend, so a
 * green here is a genuine green (never a fixme/defect false-PASS).
 */

const GRAPH_URL = "/graph.html";
const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Isolated throwaway artifact for the live-growth test — NEVER the shared
 * corpus. The id is a literal owned by this file alone, so "no other spec reads
 * it" is greppable. Each ingest replaces the same two functions (monotonic
 * max_snapshot), so it stays tiny + repeatable across runs (no corpus
 * pollution). */
const GROWTH_ARTIFACT = { artifact_id: "graph-e2e-growth", branch: "main" };

/** Synthesised: see `standalone-repo.ts` for why no in-repo crate can be an
 * ingest root, and why this tree is smaller than the seeded fixture. */
let growthRepo: StandaloneRepo;

test.beforeAll(() => {
  growthRepo = makeStandaloneRepo("graph-growth");
});
test.afterAll(() => growthRepo?.remove());

/**
 * Narrow, data-only DEV seam. Renderer methods and point coordinates remain
 * private; Playwright drives the real mouse through Cosmos's own picker.
 */
interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  hasChildren(id: string): boolean;
  getCamera(): { x: number; y: number; k: number };
}
type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

/** Waits until projected arrays reach the live Cosmos renderer. */
async function awaitCosmosReady(page: Page): Promise<void> {
  await page.waitForFunction(
    () => (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
    undefined,
    { timeout: 30_000 },
  );
}

/** Reads the leading `nodes: N` + `rendered: R` from the sr-only summary. */
function parseSummary(text: string): { nodes: number; rendered: number } {
  return {
    nodes: Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
    rendered: Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
  };
}

/**
 * ONE settled-summary match, asserted atomically. Readiness is NON-MONOTONIC:
 * GraphPage clears it on every view rebuild and the ~2s head poll can rebuild at
 * any moment, so reading readiness out of a snapshot taken AFTER a separate
 * barrier asserts a TRANSIENT state and races the next cycle. The backreference
 * binds `rendered === nodes` and readiness to a SINGLE snapshot; Playwright's
 * web-first retry settles it, and a renderer that never flips still times out red.
 * The readiness term is last, so without a bound it matches any longer word that
 * merely starts with it: the lookahead rules that out, keeping a future state
 * spelled `readying` or `ready-stale` from reading as settled.
 */
const SETTLED_SUMMARY =
  /nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready(?![\w-])/;

/** Reads the trailing `max_snapshot` from the head summary (`n/e/snap`). */
function parseMaxSnapshot(text: string): number {
  return Number(/\d+\/\d+\/(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Reads a `data-testid` HUD count line ("label: N") as a number. */
async function hudCount(page: Page, testid: string): Promise<number> {
  const t = (await page.getByTestId(testid).textContent()) ?? "";
  return Number(/:\s*(\d+)/.exec(t)?.[1] ?? "NaN");
}

/** Native selects can clip the selected word without reporting overflow. */
async function expectSmallBar(page: Page): Promise<void> {
  const bar = page.getByTestId("graph-bar");
  const kind = bar.getByRole("combobox", { name: "Filter by kind" });
  await expect(kind.locator("option:checked")).toHaveText("Any");
  const room = await kind.evaluate((select: HTMLSelectElement) => {
    const style = getComputedStyle(select);
    const context = document.createElement("canvas").getContext("2d");
    if (!context) throw new Error("Cannot measure the filter label");
    context.font = style.font;
    const word = context.measureText(select.selectedOptions[0].text).width;
    // Leave one em for the native disclosure arrow as well as both paddings.
    return (
      select.clientWidth -
      parseFloat(style.paddingLeft) -
      parseFloat(style.paddingRight) -
      parseFloat(style.fontSize) -
      word
    );
  });
  expect(
    room,
    "space left after the selected word and arrow",
  ).toBeGreaterThanOrEqual(0);

  const search = bar.getByRole("searchbox");
  const reload = bar.getByRole("button", { name: "Reload graph" });
  const graph = bar.getByRole("radio", { name: "Graph" });
  const flow = bar.getByRole("radio", { name: "Flow" });
  const buttons = bar.getByRole("toolbar").getByRole("button");
  await expect(buttons).toHaveCount(5);
  const boxes = await buttons.all();
  // The switch's whole label is a touch target, not only the thumb.
  for (const control of [
    search,
    reload,
    kind,
    graph,
    flow,
    bar.getByTestId("graph-packages"),
    ...boxes,
  ]) {
    const box = await control.boundingBox();
    expect(box?.width).toBeGreaterThanOrEqual(24);
    expect(box?.height).toBeGreaterThanOrEqual(24);
    await expect(control).toBeInViewport({ ratio: 1 });
    expect(
      await control.evaluate(
        (el) =>
          el.scrollWidth <= el.clientWidth &&
          el.scrollHeight <= el.clientHeight,
      ),
    ).toBe(true);
  }
  await expect(bar.getByTestId("graph-bar-not-drawn")).toBeInViewport({
    ratio: 1,
  });
  for (const target of [
    search,
    reload,
    kind,
    graph,
    bar.getByRole("switch"),
    ...boxes,
  ]) {
    await pressTab(page);
    await expect(target).toBeFocused();
    if (target === graph) {
      await page.keyboard.press("ArrowRight");
      await expect(flow).toBeFocused();
    }
    if (target === kind) {
      expect(
        await kind.evaluate(
          (el) =>
            el.matches(":focus-visible") &&
            getComputedStyle(el).outlineStyle !== "none",
        ),
      ).toBe(true);
    }
  }
}

// Serial within each project worker: the desktop/tablet nav tests fetch the
// 65,275-declaration hylla@main graph_view; concurrent runs saturate the single-conn
// devserver and tips the 30s per-test budget (ENV-2 lineage). The 3-viewport
// load test still runs parallel ACROSS projects — that is the intended load.
test.describe.configure({ mode: "serial" });

test.describe("graph durable e2e (live devserver, native CORS)", () => {
  test("loads the corpus at scale with zero console errors", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(GRAPH_URL);
    const summary = page.getByTestId("graph-data-summary");
    const root = page.getByTestId("graph-canvas-root");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    await expect(root).toBeVisible();
    await awaitCosmosReady(page);
    // The seam flips in the SAME tick as the React state update, so
    // awaitCosmosReady releases before the summary text re-renders. This single
    // match carries the whole data-layer acceptance — node_total > 0,
    // node_total === graph.order, renderer ready — off ONE snapshot, ahead of
    // the screenshot so nothing incidental can stand in for the wait.
    await expect(summary).toContainText(SETTLED_SUMMARY, { timeout: 30_000 });

    await page.screenshot({
      path: testInfo.outputPath("fe1e-load.png"),
      fullPage: true,
    });

    await expectCanvasFillsItsArea(page, root);
    if (testInfo.project.name === "mobile-375x667") {
      await page.setViewportSize({ width: 360, height: 640 });
      await expectSmallBar(page);
      await expectCanvasFillsItsArea(page, root);
    }
    // Head marker is live (the poll target); happy path = clean surface.
    expect(
      parseMaxSnapshot(
        (await page.getByTestId("graph-head-summary").textContent()) ?? "",
      ),
    ).toBeGreaterThan(0);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("opens the node-detail panel on select + navigates via edge rows", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "nav runs once (viewport-agnostic)",
    );
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeAttached({
      timeout: 30_000,
    });
    await awaitCosmosReady(page);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // A container node (hasChildren) guarantees `contains` outgoing edges → the
    // edge-row nav sub-assertion has rows to click.
    const pick = await pickCandidateNode(page, "foldable");
    expect(
      pick,
      "corpus must expose a hoverable container node",
    ).not.toBeNull();
    if (!pick) return;

    // Hold a real successful reply so loading cannot disappear before we see it.
    function holdNodeResponse(id: string) {
      let release!: () => void;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      return { id, gate, release, claimed: false, responseHeld: false };
    }
    let heldDetail = holdNodeResponse(pick.id);
    try {
      await page.route(/\/node(?:\?|$)/, async (route) => {
        const request = route.request();
        const hold = heldDetail;
        if (
          request.method() !== "GET" ||
          new URL(request.url()).searchParams.get("id") !== hold.id ||
          hold.claimed
        ) {
          await route.continue();
          return;
        }
        hold.claimed = true;
        const response = await route.fetch();
        expect(response.ok()).toBe(true);
        hold.responseHeld = true;
        await hold.gate;
        await route.fulfill({ response });
      });

      await page.mouse.click(pick.sx, pick.sy);
      await expect(page.getByTestId("graph-selection")).toHaveText(
        `selected: ${pick.id}`,
        { timeout: 8_000 },
      );

      const panel = page.getByTestId("node-detail-panel");
      const idNode = page.getByTestId("node-detail-id");
      const loading = panel.getByRole("status", {
        name: "Loading node detail",
      });
      await expect.poll(() => heldDetail.responseHeld).toBe(true);
      await expect(panel).toBeVisible({ timeout: 8_000 });
      await expect(loading).toBeVisible();
      await expect(idNode).toHaveCount(0);
      heldDetail.release();

      // Selection wired → FE1d panel opens + fetches node_detail (live 200).
      await expect(idNode).toBeVisible({ timeout: 8_000 });
      const firstId = (await idNode.textContent())?.trim() ?? "";
      expect(firstId).toBe(pick.id);
      // Panel identity matches the store selection (no cross-wire).
      expect(
        (await page.getByTestId("graph-selection").textContent()) ?? "",
      ).toContain(firstId);
      expect(
        (
          (await page.getByTestId("node-detail-kind").textContent()) ?? ""
        ).trim().length,
      ).toBeGreaterThan(0);

      await page.screenshot({
        path: testInfo.outputPath("fe1e-detail.png"),
        fullPage: true,
      });

      // Edge-row nav: clicking a peer row re-selects it (panel doubles as a nav
      // surface, no second GraphCanvas round-trip). A container must expose at
      // least one outgoing `contains` row; absence is a contract failure.
      const outgoingEdgeRows = page
        .getByTestId("node-detail-outgoing")
        .locator("button");
      expect(
        await outgoingEdgeRows.count(),
        "container detail must expose an outgoing edge row",
      ).toBeGreaterThan(0);
      const peerId = await outgoingEdgeRows
        .first()
        .getAttribute("data-node-id");
      expect(peerId).toBeTruthy();
      if (!peerId) throw new Error("outgoing edge row has no peer id");
      heldDetail = holdNodeResponse(peerId);
      await outgoingEdgeRows.first().click();
      await expect.poll(() => heldDetail.responseHeld).toBe(true);
      await expect(loading).toBeVisible();
      await expect(idNode).toHaveCount(0);
      heldDetail.release();
      await expect(idNode).toHaveText(peerId, { timeout: 8_000 });
      const navigatedId = (await idNode.textContent())?.trim() ?? "";
      expect(navigatedId.length).toBeGreaterThan(0);
      await expect(page.getByTestId("graph-selection")).toHaveText(
        `selected: ${navigatedId}`,
      );

      // Esc closes the inspector (selection cleared).
      await page.keyboard.press("Escape");
      await expect(panel).toHaveCount(0, { timeout: 8_000 });
      await expect(page.getByTestId("graph-selection")).toHaveText(
        "selected: none",
        { timeout: 8_000 },
      );
      await expect(
        page.locator('[role="alert"], [data-tone="error"]'),
      ).toHaveCount(0);
      expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    } finally {
      heldDetail.release();
      await page.unrouteAll({ behavior: "wait" });
    }
  });

  // Locks the real-user single-node fold/expand path through HUD counts: a
  // click selects, and the F key folds and expands the selected node.
  test("folds a subtree and expands it back (counts asserted)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "fold runs once (viewport-agnostic)",
    );
    const consoleErrors = collectBrowserErrors(page);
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

    expect(await hudCount(page, "graph-folded-count")).toBe(0);
    expect(await hudCount(page, "graph-hidden-count")).toBe(0);

    await page.mouse.click(foldable.sx, foldable.sy);
    await expect(page.getByTestId("graph-selection")).toHaveText(
      `selected: ${foldable.id}`,
      { timeout: 8_000 },
    );
    // Fold hides the contains-descendants; expand restores every one.
    await page.keyboard.press("f");
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);
    await page.keyboard.press("f");
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // F1 head-poll live-growth: an out-of-process POST /ingest advances the pinned
  // artifact's max_snapshot; the 2s poll observes it AND drives a graph_view
  // refetch. Asserts BOTH legs — head marker moving (poll DETECTED) AND the ready
  // surface surviving the refetch re-render (no error-boundary unmount).
  //
  // A renderer rebuilt in place could crash and make a live head poll appear
  // stale; GraphPage revision-keys GraphCanvas, so cleanup destroys the old
  // Cosmos instance before the replacement mounts. Both poll→detect and
  // poll→refetch stay locked against real growth.
  test("reflects an out-of-process ingest within a poll cycle", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "live-growth runs once (viewport-agnostic)",
    );

    // Console must stay clean through the Cosmos destroy/recreate cycle; this
    // prevents a refetch crash from passing as mere poll staleness.
    const consoleErrors = collectBrowserErrors(page);

    /**
     * Changes the throwaway tree and ingests it into the throwaway artifact;
     * returns nodes_written. Unchanged, the tree's rows would all be kept.
     */
    async function ingestGrowth(): Promise<number> {
      growthRepo.change();
      const report = await ingestStandalone(request, {
        repo: growthRepo.path,
        artifact: GROWTH_ARTIFACT,
        version: `0.1.${Date.now() % 100_000}`,
      });
      return report.nodes_written;
    }

    // Seed + pin the ISOLATED scope so growth is observed without touching the
    // shared corpus. `?artifact_id=&branch=` deep-link overrides the default pick.
    expect(await ingestGrowth()).toBeGreaterThan(0);
    await page.goto(
      `${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}&branch=${GROWTH_ARTIFACT.branch}`,
    );
    const summary = page.getByTestId("graph-data-summary");
    const headSummary = page.getByTestId("graph-head-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    const beforeSnap = parseMaxSnapshot(
      (await headSummary.textContent()) ?? "",
    );
    const beforeNodes = parseSummary((await summary.textContent()) ?? "").nodes;
    expect(beforeSnap).toBeGreaterThan(0);
    expect(beforeNodes).toBeGreaterThan(0);

    // Count graph_view refetches AFTER the initial bootstrap render: the poll
    // must drive at least one fresh graph_view fetch (proving poll→REFETCH, not
    // merely poll→detect). Preflights excluded.
    let viewRefetches = 0;
    page.on("request", (r) => {
      if (r.method() === "OPTIONS") return;
      if (r.url().includes("/graph_view")) viewRefetches += 1;
    });

    // Forward ingest advances max_snapshot; the F1 poll must observe it + drive
    // a graph_view refetch within ~2 ticks — the exact poll→refetch mechanism.
    expect(await ingestGrowth()).toBeGreaterThan(0);
    await expect
      .poll(
        async () => parseMaxSnapshot((await headSummary.textContent()) ?? ""),
        {
          timeout: 15_000,
          intervals: [500, 1000, 1000, 2000],
        },
      )
      .toBeGreaterThan(beforeSnap);

    // REFETCH leg: a fresh graph_view fired (poll→refetch, not just poll→detect),
    // and the re-rendered surface stayed live + self-consistent + non-shrinking —
    // i.e. the refetch re-render did NOT crash/unmount into the error boundary.
    await expect
      .poll(() => viewRefetches, { timeout: 8_000 })
      .toBeGreaterThanOrEqual(1);
    await expect(summary).toBeVisible();
    await expect(summary).toContainText(SETTLED_SUMMARY, { timeout: 30_000 });
    // NON-SHRINK is the one property the settled match cannot carry: it relates
    // this snapshot to a PRIOR one, so it needs its own read. It holds only while
    // this artifact has a SINGLE ingesting writer — concurrent same-artifact
    // ingest (`--repeat-each` above one worker) interleaves snapshots and this
    // read has been observed at 411 against a `before` of 413.
    const { nodes: afterNodes } = parseSummary(
      (await summary.textContent()) ?? "",
    );
    expect(afterNodes).toBeGreaterThanOrEqual(beforeNodes);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("fails loud on a bad scope: both error markers + live 4xx contract", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "error surface runs once (viewport-agnostic)",
    );

    // The live backend's bad-scope 4xx contract: a scope missing its (mandatory
    // non-empty) branch is `InvalidInput` → 400 (FeError→BAD_REQUEST,
    // api.rs:103). Asserted directly so the UI surface below is tied to a REAL
    // backend rejection, not just a client-side guard.
    const res = await request.get(
      `http://${BACKEND}/node?artifact_id=${GROWTH_ARTIFACT.artifact_id}&id=1`,
    );
    expect(
      res.status(),
      "bad scope (no branch) must be a 4xx",
    ).toBeGreaterThanOrEqual(400);
    expect(res.status()).toBeLessThan(500);

    // Same bad scope through the UI: a partial deep-link (artifact_id, no branch)
    // must fail loud — never a silent default pick, never a lying empty canvas
    // (no silent coercion, never a false empty). The FE fail-loud-guards it
    // and surfaces the destructive Alert (shadcn `role="alert"` + `data-tone`).
    await page.goto(`${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}`);
    await expect(page.locator('[role="alert"]').first()).toBeVisible({
      timeout: 15_000,
    });
    // BOTH markers present (the error-surface contract).
    expect(await page.locator('[role="alert"]').count()).toBeGreaterThanOrEqual(
      1,
    );
    expect(
      await page.locator('[data-tone="error"]').count(),
    ).toBeGreaterThanOrEqual(1);
    // The lying-empty + happy surfaces must NOT appear.
    await expect(page.getByTestId("graph-empty")).toHaveCount(0);
    await expect(page.getByTestId("graph-data-summary")).toHaveCount(0);

    await page.screenshot({
      path: testInfo.outputPath("fe1e-error.png"),
      fullPage: true,
    });
  });
});
