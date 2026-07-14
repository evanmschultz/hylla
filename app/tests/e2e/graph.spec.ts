import { expect, test, type Page } from "@playwright/test";

/**
 * FE1e — the DURABLE graph e2e suite: locks the full FE1a–d lifecycle end to
 * end against the LIVE devserver 64k corpus (http://127.0.0.1:4952), driven
 * through the real `/graph.html` window (HYLLA.md §9 — never a binding-less
 * static build; a dead backend = a loud failure, never a fixture false-PASS).
 *
 * NATIVE CORS (D3, devserver `dev_cors`): unlike the FE1b/FE1c specs, this
 * suite installs NO `page.route` CORS passthrough — the browser fetches
 * :1420 → :4952 over the devserver's own `Access-Control-Allow-Origin: *`
 * layer. So the bytes AND the transport are 100% product-path: this is the
 * regression that proves D3 removed the header-injection workaround. Zero
 * route interception anywhere = every request/response is genuinely live.
 * (Complements, does not duplicate, graph-data.spec.ts / graph-canvas.spec.ts,
 * which retain their pre-D3 passthrough + finer-grained data/render locks.)
 *
 * Covers (GREEN, live-locked): (1) load-at-scale + 0 console errors across 3
 * viewports; (2) FE1d select→detail panel + edge-row nav; (3) FE1c fold/expand
 * (select→dblclick-same-node folds the contains-subtree, dblclick again expands);
 * (4) F1 head-poll live-growth (out-of-process /ingest → poll observes max_snapshot
 * + drives a graph_view refetch, surface survives the re-render); (5) bad-scope
 * fail-loud surfacing BOTH `[role="alert"]` AND `[data-tone="error"]`, tied to the
 * live backend's genuine bad-scope 4xx contract.
 *
 * (3)+(4) were first surfaced RED here on FE1c defects FE1c's own interaction
 * script missed (DL-29 FC1/FC2/FC3); unit FE1cX landed the fixes — each test's
 * block comment cites the VERIFIED root cause + the fix. No `test.fixme` remains:
 * every assertion drives a real-user code path against the live backend, so a
 * green here is a genuine green (never a fixme/defect false-PASS).
 */

const GRAPH_URL = "/graph.html";
const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
/** > GraphCanvas.SETTLE_BUDGET_MS (4s): FA2 must freeze so node hit-coords are
 * stable before a click/dblclick resolves against sigma's spatial index. */
const SETTLE_MS = 4600;

/** Isolated throwaway artifact for the live-growth test — NEVER the shared
 * corpus. Re-ingesting the same xtask files upserts (monotonic max_snapshot),
 * so it stays xtask-sized + repeatable across runs (no corpus pollution). */
const GROWTH_ARTIFACT = { artifact_id: "graph-e2e-growth", branch: "main" };
const XTASK_REPO = "/Users/evanschultz/Developer/hylla/hylla/main/xtask";

/**
 * The narrow slice of sigma's API the DEV `__hyllaSigma` seam (GraphCanvas,
 * `import.meta.env.DEV`-gated) exposes — typed here so the in-page `evaluate`
 * closures need no `any` (product source types the seam as `unknown`). `__hn`/
 * `__armed` = probe-local hover latch set by the `enterNode` listener.
 */
interface SigmaSeam {
  on(event: "enterNode", cb: (e: { node: string }) => void): void;
  getGraph(): { getNodeAttribute(id: string, attr: string): unknown };
}
type SigmaWindow = Window & {
  __hyllaSigma?: SigmaSeam;
  __hn?: string | null;
  __armed?: boolean;
};

/** Reads the leading `nodes: N` + `rendered: R` from the sr-only summary. */
function parseSummary(text: string): { nodes: number; rendered: number } {
  return {
    nodes: Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
    rendered: Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
  };
}

/** Reads the trailing `max_snapshot` from the head summary (`n/e/snap`). */
function parseMaxSnapshot(text: string): number {
  return Number(/\d+\/\d+\/(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Reads a `data-testid` HUD count line ("label: N") as a number. */
async function hudCount(page: Page, testid: string): Promise<number> {
  const t = (await page.getByTestId(testid).textContent()) ?? "";
  return Number(/:\s*(\d+)/.exec(t)?.[1] ?? "NaN");
}

/**
 * Sweeps the cursor over the canvas until sigma's REAL mouse captor fires
 * `enterNode`, returning that node id + the screen coords under the cursor.
 * WHY sweep (not compute+click a node coord): sigma hit-detects against its
 * spatial index, and at corpus density a computed point can fall in a pick
 * gap — moving the cursor is what a user does + what fires the captor.
 * `needChildren` filters to a container (foldable, edge-bearing) node.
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
            (window as unknown as SigmaWindow).__hyllaSigma
              ?.getGraph()
              .getNodeAttribute(id, "hasChildren"),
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

// Serial within each project worker: the desktop/tablet nav tests fetch the
// 20k-node graph_view; running them concurrently saturates the single-conn
// devserver and tips the 30s per-test budget (ENV-2 lineage). The 3-viewport
// load test still runs parallel ACROSS projects — that is the intended load.
test.describe.configure({ mode: "serial" });

test.describe("graph durable e2e (live devserver, native CORS)", () => {
  test("loads the corpus at scale with zero console errors", async ({ page }, testInfo) => {
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);
    const summary = page.getByTestId("graph-data-summary");
    const root = page.getByTestId("graph-canvas-root");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    await expect(root).toBeVisible();

    await page.screenshot({
      path: `.playwright-mcp/fe1e-load-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Self-consistency: every drained node reached the graphology model
    // (node_total === graph.order), at real corpus scale (> 0).
    const { nodes, rendered } = parseSummary((await summary.textContent()) ?? "");
    expect(nodes).toBeGreaterThan(0);
    expect(rendered).toBe(nodes);
    expect((await summary.textContent()) ?? "").toContain("renderer: ready");
    // A real WebGL canvas is mounted + fills the viewport (no letterboxing).
    expect(await root.locator("canvas").count()).toBeGreaterThan(0);
    const box = await root.boundingBox();
    const vp = page.viewportSize();
    if (box && vp) {
      expect(box.width).toBeGreaterThanOrEqual(vp.width - 1);
      expect(box.height).toBeGreaterThanOrEqual(vp.height - 1);
    }
    // Head marker is live (the poll target); happy path = clean surface.
    expect(parseMaxSnapshot((await page.getByTestId("graph-head-summary").textContent()) ?? "")).toBeGreaterThan(0);
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("opens the node-detail panel on select + navigates via edge rows", async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "nav runs once (viewport-agnostic)");
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // A container node (hasChildren) guarantees `contains` outgoing edges → the
    // edge-row nav sub-assertion has rows to click.
    const pick = await scanForNode(page, rootBox, true);
    expect(pick, "corpus must expose a hoverable container node").not.toBeNull();
    if (!pick) return;

    await page.mouse.click(pick.sx, pick.sy);

    // Selection wired → FE1d panel opens + fetches node_detail (live 200).
    await expect
      .poll(async () => (await page.getByTestId("graph-selection").textContent()) ?? "", {
        timeout: 8_000,
      })
      .not.toContain("none");
    const panel = page.getByTestId("node-detail-panel");
    await expect(panel).toBeVisible({ timeout: 8_000 });
    const idNode = page.getByTestId("node-detail-id");
    await expect(idNode).toBeVisible({ timeout: 8_000 });
    const firstId = (await idNode.textContent())?.trim() ?? "";
    expect(firstId.length).toBeGreaterThan(0);
    // Panel identity matches the store selection (no cross-wire).
    expect((await page.getByTestId("graph-selection").textContent()) ?? "").toContain(firstId);
    expect(((await page.getByTestId("node-detail-kind").textContent()) ?? "").trim().length).toBeGreaterThan(0);

    await page.screenshot({
      path: `.playwright-mcp/fe1e-detail-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Edge-row nav: clicking a peer row re-selects it (panel doubles as a nav
    // surface, no second GraphCanvas round-trip). Best-effort — asserted only
    // when the node exposes an edge row (a container's `contains` peers do).
    const edgeRow = page
      .getByTestId("node-detail-outgoing")
      .locator("button")
      .or(page.getByTestId("node-detail-incoming").locator("button"))
      .first();
    if ((await edgeRow.count()) > 0) {
      await edgeRow.click();
      await expect
        .poll(async () => (await idNode.textContent())?.trim() ?? firstId, { timeout: 8_000 })
        .not.toBe(firstId);
    }

    // Esc closes the inspector (selection cleared).
    await page.keyboard.press("Escape");
    await expect(panel).toHaveCount(0, { timeout: 8_000 });
    await expect(page.getByTestId("graph-selection")).toHaveText("selected: none", { timeout: 8_000 });
  });

  // FE1c fold lock: select→dblclick the SAME node → `doubleClickNode`→`fold.toggle`
  // (GraphCanvas.tsx:148) hides the contains-subtree; a 2nd dblclick restores it.
  // The `useFold` wiring was always CORRECT (an injected doubleClickNode toggles
  // `graph-folded-count`) — the red was upstream, in node pickability.
  //
  // FE1e first surfaced this RED; the verified root cause was NOT sigma's pick
  // framebuffer (FE1c's guess) but a LAYOUT shift (DL-29 FC2, live-proven):
  // NodeDetailPanel docked as a `md:w-80` flex sibling shrank the `flex-1` canvas
  // 320px on select → sigma re-fit the view → the just-selected node JUMPED ~half
  // the panel width off the click pixel, so the fold dblclick's 2nd click landed
  // on empty stage → resolved to `clickStage`, never paired into `doubleClickNode`
  // → `fold.toggle` never fired (folded stayed 0). FE1cX fix: GraphPage OVERLAYS
  // the panel (`md:absolute right-0`, GraphPage.tsx) so the canvas stays full-width
  // + node coords STABLE across select → the same-pixel fold dblclick resolves.
  // The identical layout serves real mouse events, so this green is a genuine
  // real-user green (no false-PASS).
  //
  // SCOPE (honest): locks the SINGLE-node path only (select→dblclick-same→fold=1
  // →expand→0). The MULTI-node path (fold A, select+fold B, re-select A, unfold A)
  // is NOT covered here — live-probed defective (folded-count stays 2, A's unfold
  // never registers): `sigma.refresh({skipIndexation:true})` (GraphCanvas.tsx:128)
  // leaves hidden folded nodes in the stale pick index → same-pixel dblclick
  // resolves to a hidden node, not A. FIX = GraphCanvas.tsx (cross-unit, out of
  // this suite's scope); its regression test lands WITH that fix, never before
  // (a multi-node assertion now would fixme-block on a defect this suite can't fix).
  test("folds a subtree and expands it back (counts asserted)", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "tablet-768x1024", "fold runs once (viewport-agnostic)");
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-hud")).toBeVisible({ timeout: 30_000 });
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    const foldable = await scanForNode(page, rootBox, true);
    expect(foldable, "corpus must contain a foldable (hasChildren) node").not.toBeNull();
    if (!foldable) return;

    expect(await hudCount(page, "graph-folded-count")).toBe(0);
    expect(await hudCount(page, "graph-hidden-count")).toBe(0);

    // Fold hides the contains-descendants; expand restores every one.
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count")).toBe(0);
    await expect.poll(async () => hudCount(page, "graph-hidden-count")).toBe(0);
  });

  // F1 head-poll live-growth: an out-of-process POST /ingest advances the pinned
  // artifact's max_snapshot; the 2s poll observes it AND drives a graph_view
  // refetch. Asserts BOTH legs — head marker moving (poll DETECTED) AND the ready
  // surface surviving the refetch re-render (no GraphErrorBoundary unmount).
  //
  // FE1e first surfaced this RED as head-poll STALENESS — the head-summary froze
  // while /ingest kept advancing max_snapshot (the OBSERVED failure was a stale
  // poll, NOT a bare render crash). Verified root cause (DL-29 FC3, FE1cX): the
  // head-delta refetch let react-sigma KILL+RECREATE the Sigma in place, racing
  // GraphCanvas's `sigma.refresh()` effect (GraphCanvas.tsx:128) against
  // `Sigma.kill()` (which empties `nodePrograms`) → `no suitable program for node
  // type "circle"` throw → GraphErrorBoundary → the boundary UNMOUNTED the head
  // poller, which is why growth stopped reflecting (staleness downstream of the
  // crash, never surfaced as a bare error). FE1cX fix (two parts): GraphPage keys
  // `<SigmaContainer>` on the store `revision` (store.ts) so a refetch REMOUNTS the
  // renderer cleanly (unmount→kill, THEN mount→fresh Sigma — no in-place race), and
  // baseSigmaSettings now registers `nodeProgramClasses:{circle}` + `defaultNodeType`
  // (sigmaSettings.ts) so every (re)construction is self-sufficient. Backend growth
  // is genuinely live (`/graph_head` max_snapshot advances +1e6 per `/ingest`), so
  // BOTH legs — poll→DETECT and poll→REFETCH survive — now hold under real growth.
  test("reflects an out-of-process ingest within a poll cycle", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", "live-growth runs once (viewport-agnostic)");

    // Console must stay clean through the refetch re-render (a circle-program /
    // GraphErrorBoundary unmount would emit an error here — this is the guard
    // that a refetch crash cannot pass silently).
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    /** Ingests xtask into the throwaway artifact; returns nodes_written. */
    async function ingestGrowth(): Promise<number> {
      const res = await request.post(`http://${BACKEND}/ingest`, {
        data: { repo: XTASK_REPO, artifact: GROWTH_ARTIFACT, version: `0.1.${Date.now() % 100_000}` },
      });
      expect(res.ok(), `ingest failed: ${res.status()} ${await res.text()}`).toBe(true);
      return ((await res.json()) as { nodes_written: number }).nodes_written;
    }

    // Seed + pin the ISOLATED scope so growth is observed without touching the
    // shared corpus. `?artifact_id=&branch=` deep-link overrides the default pick.
    expect(await ingestGrowth()).toBeGreaterThan(0);
    await page.goto(`${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}&branch=${GROWTH_ARTIFACT.branch}`);
    const summary = page.getByTestId("graph-data-summary");
    const headSummary = page.getByTestId("graph-head-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    const beforeSnap = parseMaxSnapshot((await headSummary.textContent()) ?? "");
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
      .poll(async () => parseMaxSnapshot((await headSummary.textContent()) ?? ""), {
        timeout: 15_000,
        intervals: [500, 1000, 1000, 2000],
      })
      .toBeGreaterThan(beforeSnap);

    // REFETCH leg: a fresh graph_view fired (poll→refetch, not just poll→detect),
    // and the re-rendered surface stayed live + self-consistent + non-shrinking —
    // i.e. the refetch re-render did NOT crash/unmount into the error boundary.
    await expect.poll(() => viewRefetches, { timeout: 8_000 }).toBeGreaterThanOrEqual(1);
    await expect(summary).toBeVisible();
    const afterText = (await summary.textContent()) ?? "";
    const { nodes: afterNodes, rendered: afterRendered } = parseSummary(afterText);
    expect(afterNodes).toBeGreaterThanOrEqual(beforeNodes);
    expect(afterRendered).toBe(afterNodes);
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("fails loud on a bad scope: both error markers + live 4xx contract", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "error surface runs once (viewport-agnostic)");

    // The live backend's bad-scope 4xx contract: a scope missing its (mandatory
    // non-empty) branch is `InvalidInput` → 400 (FeError→BAD_REQUEST,
    // api.rs:103). Asserted directly so the UI surface below is tied to a REAL
    // backend rejection, not just a client-side guard.
    const res = await request.get(
      `http://${BACKEND}/node?artifact_id=${GROWTH_ARTIFACT.artifact_id}&id=1`,
    );
    expect(res.status(), "bad scope (no branch) must be a 4xx").toBeGreaterThanOrEqual(400);
    expect(res.status()).toBeLessThan(500);

    // Same bad scope through the UI: a partial deep-link (artifact_id, no branch)
    // must fail loud — never a silent default pick, never a lying empty canvas
    // (SPEC §1.1.22 no-silent / never-false-empty). The FE fail-loud-guards it
    // and surfaces the destructive Alert (shadcn `role="alert"` + `data-tone`).
    await page.goto(`${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}`);
    await expect(page.locator('[role="alert"]').first()).toBeVisible({ timeout: 15_000 });
    // BOTH markers present (§9 error-surface contract).
    expect(await page.locator('[role="alert"]').count()).toBeGreaterThanOrEqual(1);
    expect(await page.locator('[data-tone="error"]').count()).toBeGreaterThanOrEqual(1);
    // The lying-empty + happy surfaces must NOT appear.
    await expect(page.getByTestId("graph-empty")).toHaveCount(0);
    await expect(page.getByTestId("graph-data-summary")).toHaveCount(0);

    await page.screenshot({
      path: `.playwright-mcp/fe1e-error-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });
});
