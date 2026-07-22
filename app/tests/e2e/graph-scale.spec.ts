import { expect, test, type APIRequestContext, type Locator, type Page } from "@playwright/test";

/**
 * FE1G — DOGFOOD-SCALE lock. Drives the real `/graph.html` window against the
 * LIVE devserver (http://127.0.0.1:4952) backed by `.hylla/dogfood.db` (~179k
 * nodes) — never a fixture/binding-less build (HYLLA.md §9). Where the other
 * graph specs prove the CONTRACT at 20-64k, this one proves the contract still
 * holds — and how fast it degrades — at the FULL dogfood corpus, so a scale
 * regression (load stall, unresponsive camera, fold blow-up) surfaces as a loud
 * product signal instead of hiding behind a small-corpus green suite.
 *
 * GUARD (acceptance a): every scale test SKIPS-with-a-loud-reason unless the
 * largest tracked artifact's head.node_count ≥ {@link DOGFOOD_MIN_NODES}. Running
 * this spec against a small/empty db would false-PASS a "scale lock" that never
 * touched scale — so a below-floor corpus is an explicit SKIP, never a silent
 * green (HYLLA.md §3: env-gated tiers report SKIP, never false PASS).
 *
 * CORS: the devserver sends no ACAO (product path = Tauri invoke, no CORS);
 * {@link allowCors} performs the REAL request server-side and only ADDS the
 * header — bytes stay 100% live (mirrors graph-data.spec.ts / FE1b).
 *
 * BUDGETS are constants with rationale. They are PRODUCT-SIGNAL thresholds, not
 * spec-tuning knobs: a RED budget at 179k is reported as a FINDING (the FA2
 * 4s-settle class does not necessarily hold at 3x the proven corpus), never
 * relaxed to force green.
 *
 * Acceptance:
 *  (a) guard — largest head.node_count < DOGFOOD_MIN_NODES → test.skip(loud);
 *  (b) full-corpus self-consistency: rendered === nodes (>0), renderer ready,
 *      within LOAD_BUDGET_MS;
 *  (c) post-settle wheel-zoom changes camera ratio within CAM_BUDGET_MS, drag-pan
 *      moves camera x/y within CAM_BUDGET_MS;
 *  (d) fold a hasChildren node → folded-count === 1 within FOLD_BUDGET_MS;
 *  (e) canvas fills the viewport + a WebGL canvas is mounted at 375x667 /
 *      768x1024 / 1280x800;
 *  (f) 0 console/page errors, 0 `[role=alert]`/`[data-tone=error]` surfaces.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const GRAPH_URL = "/graph.html";

/** Scale floor: below this the corpus is NOT the ~179k dogfood.db — guard SKIP.
 * 100k sits well under the ~179k target yet far above the 20-64k corpora the
 * other specs exercise, so it cleanly discriminates "at scale" from "not". */
const DOGFOOD_MIN_NODES = 100_000;

/** Load+layout budget: full graph_view fetch (~179k nodes) → graphology build →
 * FA2 first-paint at 3x the proven corpus, under cross-project devserver
 * contention (3 viewport projects load concurrently over one connection). VERY
 * generous — a load that misses THIS is a real stall, reported as a finding. */
const LOAD_BUDGET_MS = 120_000;

/** Camera-response budget (acceptance c): after settle, a wheel/drag must move
 * the camera within 2s. This is the interactivity signal at scale — sigma's
 * camera animation is O(1), so >2s means the render loop is starved by node
 * count (FINDING), not a slow animation. */
const CAM_BUDGET_MS = 2_000;

/** Fold budget (acceptance d): a fold hides a contains-subtree + refreshes the
 * WebGL program. 10s is generous headroom over the graph-canvas.spec cadence,
 * absorbing a heavier hide/refresh pass at dogfood density. */
const FOLD_BUDGET_MS = 10_000;

/** Settle wait before nav: FA2 SETTLE_BUDGET_MS is WALL-TIME (~4s) — the worker
 * stops on a timer regardless of node count — so 4.6s freezes node coords before
 * a click/hover resolves them, same as graph-canvas.spec.ts. Serial mode keeps
 * this off the concurrent-load path. */
const SETTLE_MS = 4_600;

/** DEV-only Sigma seam (`window.__hyllaSigma`, GraphCanvas.tsx, import.meta.env
 * .DEV-gated) — typed narrowly to kill `any` in the in-page evaluate closures. */
interface SigmaSeam {
  on(event: "enterNode", cb: (e: { node: string }) => void): void;
  getGraph(): { getNodeAttribute(id: string, attr: string): unknown };
  getCamera(): { ratio: number; x: number; y: number };
}
type SigmaWindow = Window & {
  __hyllaSigma?: SigmaSeam;
  __hn?: string | null;
  __armed?: boolean;
};

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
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

/** Live-computed max head.node_count across every tracked artifact — the guard
 * signal (no magic corpus number; if dogfood.db grows/shrinks this tracks it). */
async function largestArtifactNodeCount(request: APIRequestContext): Promise<number> {
  const artifacts = (await (await request.get(`http://${BACKEND}/artifacts`)).json()) as {
    artifact: { artifact_id: string; branch: string };
  }[];
  let max = 0;
  for (const a of artifacts) {
    const q = `artifact_id=${a.artifact.artifact_id}&branch=${a.artifact.branch}`;
    const head = (await (await request.get(`http://${BACKEND}/graph_head?${q}`)).json()) as {
      node_count: number;
    };
    max = Math.max(max, head.node_count);
  }
  return max;
}

/** Parses `nodes: N` and `rendered: R` from the graph-data-summary text. */
function parseSummary(text: string): { nodes: number; rendered: number } {
  return {
    nodes: Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
    rendered: Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
  };
}

/** LOUD product-signal message for the renderer-crash failure mode. At the full
 * dogfood corpus the graph tab seeds ALL ~179k nodes into graphology + FA2 with
 * no render/view cap; the renderer process OOM-crashes (~3.6s after the ~97MB
 * graph_view payload) BEFORE any ready surface mounts. Without this guard that
 * crash surfaces as an opaque "Target page has been closed" / "element(s) not
 * found" — hiding the real signal. This spec's contract (docstring) is that a
 * scale regression is a LOUD product signal, so we detect the crash and fail
 * with the diagnosis. NOT a budget to relax: RED here means the product needs a
 * render-cap / progressive-load / WebGL-native path before 179k is navigable. */
const SCALE_CRASH_FINDING =
  "PRODUCT FINDING (renderer crash at dogfood scale): the graph tab crashed the " +
  "renderer BEFORE a ready surface mounted at ~179k nodes. Cause: GraphPage seeds " +
  "the FULL corpus into graphology + ForceAtlas2 with no render/view cap (SigmaContainer " +
  "key={revision}), OOM-crashing the WebGL context. This is the scale regression FE1G " +
  "locks — fix is a render-cap / progressive / WebGL-native path in the renderer, NOT a " +
  "budget change. (Load reached crash faster than LOAD_BUDGET_MS, so this is a hard crash, " +
  "not a slow layout.)";

/**
 * Awaits a post-load `ready` surface (summary/HUD) at scale, converting a
 * renderer CRASH into the LOUD {@link SCALE_CRASH_FINDING} instead of an opaque
 * "page closed". WHY a helper: all three scale tests depend on the corpus first
 * mounting a Sigma surface; the crash mode is shared, so the diagnosis must be
 * single-sourced. Still RED on crash (throws) — never swallowed to force green.
 * `page.on("crash")` catches the renderer OOM; the isClosed/message fallback
 * catches close-races where `toBeVisible` throws before the crash event lands. */
async function awaitScaleReady(page: Page, ready: Locator): Promise<void> {
  let crashed = false;
  const onCrash = (): void => {
    crashed = true;
  };
  page.on("crash", onCrash);
  try {
    // (b) LOAD_BUDGET_MS: the corpus must reach a ready surface at scale.
    await expect(ready).toBeVisible({ timeout: LOAD_BUDGET_MS });
  } catch (err) {
    if (crashed || page.isClosed() || /closed|crash/i.test(String(err))) {
      throw new Error(SCALE_CRASH_FINDING);
    }
    throw err;
  } finally {
    page.off("crash", onCrash);
  }
}

/** Reads a `data-testid` count line ("label: N") as a number. */
async function hudCount(page: Page, testid: string): Promise<number> {
  const t = (await page.getByTestId(testid).textContent()) ?? "";
  return Number(/:\s*(\d+)/.exec(t)?.[1] ?? "NaN");
}

/** Current camera pose via the DEV seam ({-1} sentinel if the seam is absent). */
function camera(page: Page): Promise<{ ratio: number; x: number; y: number }> {
  return page.evaluate(() => {
    const s = (window as unknown as SigmaWindow).__hyllaSigma;
    if (!s) return { ratio: -1, x: -1, y: -1 };
    const c = s.getCamera();
    return { ratio: c.ratio, x: c.x, y: c.y };
  });
}

/**
 * Scans the canvas until sigma's REAL mouse captor reports a hovered node
 * (`enterNode`), returning that node id + the screen coords under the cursor.
 * WHY scan (not compute+click a coord): sigma hit-detects against its spatial
 * index; at dogfood density a computed point can fall in a pick gap — moving the
 * cursor is what a user does and what fires the captor. `needChildren` narrows to
 * a foldable (hasChildren) node. Copied verbatim from graph-canvas.spec.ts. */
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

// MANDATORY serial mode: at dogfood scale a concurrent second graph_view fetch
// saturates the single-conn devserver and tips the per-test budget (ENV-2
// lineage). Cross-project (3 viewport-fill runs) stays parallel — that IS the
// scale-under-contention load this spec is meant to exercise.
//
// timeout: the default 30s per-test cap is BELOW this spec's LOAD_BUDGET_MS
// (120s) — a scale load legitimately runs longer than any small-corpus spec, so
// the per-test timeout is raised to LOAD_BUDGET_MS + settle + nav headroom. NOT
// spec-tuning: LOAD_BUDGET_MS itself is the product-signal threshold; this only
// stops Playwright's harness cap from firing before that budget is even reached.
const TEST_TIMEOUT_MS = LOAD_BUDGET_MS + 60_000;
test.describe.configure({ mode: "serial", timeout: TEST_TIMEOUT_MS });

test.describe("graph @ dogfood scale (~179k, live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("loads the full corpus + fills the viewport, zero errors", async ({
    page,
    request,
  }, testInfo) => {
    const max = await largestArtifactNodeCount(request);
    test.skip(
      max < DOGFOOD_MIN_NODES,
      `SCALE GUARD: largest artifact node_count=${max} < ${DOGFOOD_MIN_NODES} — ` +
        `NOT the ~179k dogfood.db (point :4952 at .hylla/dogfood.db). SKIP (never false-PASS).`,
    );

    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);
    const summary = page.getByTestId("graph-data-summary");
    await awaitScaleReady(page, summary);
    await expect(page.getByTestId("graph-canvas-root")).toBeVisible();

    await page.screenshot({
      path: `.playwright-mcp/fe1g-${testInfo.project.name}.png`,
      fullPage: true,
    });

    const text = (await summary.textContent()) ?? "";
    const { nodes, rendered } = parseSummary(text);
    // (b) self-consistency: every returned view node made it into graphology
    // (rendered === graph.order === node_total) and the WebGL renderer is live.
    expect(nodes).toBeGreaterThan(0);
    expect(rendered).toBe(nodes);
    expect(text).toContain("renderer: ready");

    // (e) canvas fills the viewport (no letterboxing) + a WebGL canvas is mounted.
    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    const vp = page.viewportSize();
    expect(box).not.toBeNull();
    expect(vp).not.toBeNull();
    if (box && vp) {
      expect(box.width).toBeGreaterThanOrEqual(vp.width - 1);
      expect(box.height).toBeGreaterThanOrEqual(vp.height - 1);
    }
    expect(await root.locator("canvas").count()).toBeGreaterThan(0);

    // (f) no error surface on the happy path, console clean.
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("camera stays responsive after settle (wheel + drag < 2s)", async ({
    page,
    request,
  }, testInfo) => {
    // Interactivity is viewport-agnostic — run the scale camera probe once.
    test.skip(testInfo.project.name !== "desktop-1280x800", "camera check runs once");
    const max = await largestArtifactNodeCount(request);
    test.skip(
      max < DOGFOOD_MIN_NODES,
      `SCALE GUARD: largest artifact node_count=${max} < ${DOGFOOD_MIN_NODES} — not dogfood.db. SKIP.`,
    );

    await allowCors(page);
    await page.goto(GRAPH_URL);
    await awaitScaleReady(page, page.getByTestId("graph-hud"));
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    if (!box) throw new Error("no canvas box");
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;

    const before = await camera(page);
    // (c) wheel-zoom must change the camera ratio within CAM_BUDGET_MS — the
    // render loop responds, not starved by node count (FINDING if it misses).
    await page.mouse.move(cx, cy);
    await page.mouse.wheel(0, -500);
    await expect
      .poll(async () => (await camera(page)).ratio, { timeout: CAM_BUDGET_MS })
      .not.toBe(before.ratio);

    // (c) drag-pan must move the camera center within CAM_BUDGET_MS.
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    await page.mouse.move(cx - 200, cy - 120, { steps: 10 });
    await page.mouse.up();
    await expect
      .poll(
        async () => {
          const c = await camera(page);
          return c.x !== before.x || c.y !== before.y;
        },
        { timeout: CAM_BUDGET_MS },
      )
      .toBe(true);
  });

  test("folds a hasChildren node within budget at scale", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "desktop-1280x800", "fold check runs once");
    const max = await largestArtifactNodeCount(request);
    test.skip(
      max < DOGFOOD_MIN_NODES,
      `SCALE GUARD: largest artifact node_count=${max} < ${DOGFOOD_MIN_NODES} — not dogfood.db. SKIP.`,
    );

    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);
    await awaitScaleReady(page, page.getByTestId("graph-hud"));
    await page.waitForTimeout(SETTLE_MS);

    const root = page.getByTestId("graph-canvas-root");
    const rootBox = await root.boundingBox();
    expect(rootBox).not.toBeNull();
    if (!rootBox) return;
    // Scan for a hoverable node WITH a contains-subtree (hasChildren) to fold.
    const foldable = await scanForNode(page, rootBox, true);
    expect(foldable, "dogfood corpus must contain a foldable (hasChildren) node").not.toBeNull();
    if (!foldable) return;

    expect(await hudCount(page, "graph-folded-count")).toBe(0);

    // (d) fold: double-click hides the contains-descendants → folded-count === 1
    // within FOLD_BUDGET_MS (heavier hide/refresh at density is the signal).
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect.poll(async () => hudCount(page, "graph-folded-count"), { timeout: FOLD_BUDGET_MS }).toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);

    // (f) fold re-render stays clean at scale.
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
