import { collectBrowserErrors } from "./console-collectors";
import { expect, type Request, test } from "./protocol-capture";
import {
  ingestStandalone,
  makeStandaloneRepo,
  type StandaloneRepo,
} from "./standalone-repo";

/**
 * FE1b — graph data wiring @ corpus scale, vs the LIVE devserver (never a
 * fixture/binding-less build; HYLLA.md §9). Exercises the store + `useGraphData`
 * poll through the real `/graph.html` window against http://127.0.0.1:4952.
 *
 * CORS NOTE: the slim devserver now ships a NATIVE permissive dev-CORS layer
 * (ACAO `*`), so the browser fetches :1420 → :4952 directly — no route shim. The
 * old `allowCors` route.fetch()+fulfill double-wrap re-served the body with a
 * stale content-length → "malformed JSON", so it was removed. The fault-injection
 * routes below (abort/fail-then-heal) stay — they inject FAILURES, not CORS.
 *
 * Acceptance:
 *  (1) full-corpus self-consistency: rendered order === node_total (> 0);
 *  (2) out-of-process POST /ingest → view refetches within ~2 poll ticks;
 *  (3) a held head suppresses overlapping polls; polling resumes after release;
 *  (4) fetch failure → store error → `[role="alert"]`/`[data-tone="error"]`.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const GRAPH_URL = "/graph.html";

/** Parses the leading `nodes: N` and `rendered: R` from the summary text. */
function parseSummary(text: string): { nodes: number; rendered: number } {
  const nodes = Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
  const rendered = Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
  return { nodes, rendered };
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

/** Parses the leading `node_count` from the head summary (`n/e/snap`). */
function parseHeadNodeCount(text: string): number {
  return Number(/head n\/e\/snap:\s*(\d+)\//.exec(text)?.[1] ?? "NaN");
}

/** Parses the trailing `max_snapshot` from the head summary (`n/e/snap`). */
function parseMaxSnapshot(text: string): number {
  return Number(/\d+\/\d+\/(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Spec-owned throwaway artifact for the live-growth test — never the seeded
 * fixture, so no other spec's node counts move. The id is a literal owned by
 * this file alone, so "no other spec reads it" is greppable. Each ingest
 * replaces the same two functions, so it stays tiny across runs and never wins the
 * largest-artifact pick. It DOES add its own row to the shared artifact LIST
 * that every scope-listing spec reads. */
const GROWTH_ARTIFACT = {
  artifact_id: "graph-data-e2e-growth",
  branch: "main",
};

/** Synthesised: see `standalone-repo.ts` for why no in-repo crate can be an
 * ingest root, and why this tree is smaller than the seeded fixture. */
let growthRepo: StandaloneRepo;

/** Spec-owned artifact for the not-drawn arithmetic. A literal owned by this
 * file alone, and DISTINCT from {@link GROWTH_ARTIFACT}: the growth test
 * re-ingests that one mid-run, which would move these counts under the poll.
 * Smaller than the seeded fixture, so it never wins the largest-artifact pick
 * and never becomes another spec's default scope. */
const EXCLUSION_ARTIFACT = {
  artifact_id: "graph-data-e2e-exclusions",
  branch: "main",
};

let exclusionRepo: StandaloneRepo;

test.beforeAll(() => {
  growthRepo = makeStandaloneRepo("graph-data-growth");
  exclusionRepo = makeStandaloneRepo("graph-data-exclusions");
});
test.afterAll(() => {
  growthRepo?.remove();
  exclusionRepo?.remove();
});

test.describe("graph data wiring (live devserver)", () => {
  // Drain in-flight fault-injection routes (abort/heal) before context teardown:
  // the ~2s poll keeps firing, so a route callback can race the page close and
  // surface as a stray (non-test) error. `ignoreErrors` is the
  // Playwright-recommended drain.
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("renders the corpus self-consistently with zero console errors", async ({
    page,
    request,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(GRAPH_URL);

    const summary = page.getByTestId("graph-data-summary");
    const headSummary = page.getByTestId("graph-head-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    // Readiness flips two animation frames AFTER the canvas resolves, so the
    // paragraph is visible long before it can read "ready". Acceptance (1) —
    // every node reached the graphology model, node_total === nodes.length ===
    // graph.order, at real scale — rides in this ONE match, ahead of the
    // screenshot so no incidental page work can be mistaken for the wait.
    await expect(summary).toContainText(SETTLED_SUMMARY, { timeout: 30_000 });

    await page.screenshot({
      path: `.playwright-mcp/fe1b-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Locks the default = LARGEST-artifact pick (the real dogfood corpus, not a
    // tiny fixture that sorts first): the VIEWED scope's head.node_count must
    // equal the max head.node_count across every tracked artifact. Non-brittle
    // (computed live, no magic number); verifies the selection logic, not a size.
    const artifacts = (await (
      await request.get(`http://${BACKEND}/artifacts`)
    ).json()) as {
      artifact: { artifact_id: string; branch: string };
    }[];
    let maxNodeCount = 0;
    for (const a of artifacts) {
      const q = `artifact_id=${a.artifact.artifact_id}&branch=${a.artifact.branch}`;
      const head = (await (
        await request.get(`http://${BACKEND}/graph_head?${q}`)
      ).json()) as {
        node_count: number;
      };
      maxNodeCount = Math.max(maxNodeCount, head.node_count);
    }
    const viewedNodeCount = parseHeadNodeCount(
      (await headSummary.textContent()) ?? "",
    );
    expect(viewedNodeCount).toBe(maxNodeCount);

    // No error surface on the happy path, console clean.
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("HUD accounts for every raw node: rendered + not drawn === graph_stats", async ({
    page,
    request,
  }, testInfo) => {
    // Pure arithmetic over two numbers on screen and one off the wire — nothing
    // about it is viewport-dependent, so it runs once.
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "count arithmetic is viewport-agnostic — runs once",
    );
    // PROVISION ITS OWN, and PIN to it. The default pick is the largest
    // artifact, which on a dogfood machine is a corpus whose `graph_view` is
    // measured at 12.3s to first byte — past the client's `HTTP_TIMEOUT_MS`, so
    // the page never renders and this test would fail on someone else's defect.
    await ingestStandalone(request, {
      repo: exclusionRepo.path,
      artifact: EXCLUSION_ARTIFACT,
      // `Date.now() % 100_000` REPEATS every 100s and a re-mapped snapshot is
      // rejected; the second term keeps the version unique across a re-run.
      version: `0.1.${(Date.now() % 100_000) + (process.pid % 1000)}`,
    });

    const scopeQuery = `artifact_id=${EXCLUSION_ARTIFACT.artifact_id}&branch=${EXCLUSION_ARTIFACT.branch}`;
    await page.goto(`${GRAPH_URL}?${scopeQuery}`);
    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    await expect(summary).toContainText(SETTLED_SUMMARY, { timeout: 30_000 });
    await expect(page.getByTestId("graph-hud")).toBeVisible({
      timeout: 30_000,
    });

    /** `raw − rendered − notDrawn`; 0 = the HUD accounts for every raw node. */
    async function residual(): Promise<number> {
      // Re-read the raw count INSIDE the poll: the corpus is shared and mutable,
      // so a sibling spec's ingest between two separate reads would present as a
      // HUD defect. Re-reading together lets the pair settle.
      const stats = (await (
        await request.get(`http://${BACKEND}/graph_stats?${scopeQuery}`)
      ).json()) as { node_count: number };
      const rendered = Number(
        /rendered:\s*(\d+)/.exec(
          (await page.getByTestId("graph-rendered-count").textContent()) ?? "",
        )?.[1] ?? "NaN",
      );
      const notDrawn = Number(
        /(\d+)\s*nodes/.exec(
          (await page.getByTestId("graph-not-drawn-nodes").textContent()) ?? "",
        )?.[1] ?? "NaN",
      );
      return stats.node_count - rendered - notDrawn;
    }

    // POSITIVE CONTROL on the instrument, before trusting a zero from it.
    // (a) both numbers were really parsed out of the DOM — a missing element
    //     yields NaN, and NaN would sail past a `.not.toBe(0)`-shaped check;
    // (b) the subtraction DISCRIMINATES: a HUD under-reporting not-drawn by a
    //     single node must not still land on zero.
    const rawNodes = (
      (await (
        await request.get(`http://${BACKEND}/graph_stats?${scopeQuery}`)
      ).json()) as {
        node_count: number;
      }
    ).node_count;
    const rendered = Number(
      /rendered:\s*(\d+)/.exec(
        (await page.getByTestId("graph-rendered-count").textContent()) ?? "",
      )?.[1] ?? "NaN",
    );
    const notDrawn = Number(
      /(\d+)\s*nodes/.exec(
        (await page.getByTestId("graph-not-drawn-nodes").textContent()) ?? "",
      )?.[1] ?? "NaN",
    );
    expect(Number.isFinite(rendered) && Number.isFinite(notDrawn)).toBe(true);
    expect(rendered).toBeGreaterThan(0);
    // A real ingest emits bookkeeping kinds the decl-level filter drops, so a
    // zero here would mean the HUD is reading nothing and the arithmetic below
    // would close trivially.
    expect(notDrawn).toBeGreaterThan(0);
    expect(rawNodes - rendered - (notDrawn + 1)).not.toBe(0);

    await expect
      .poll(residual, { timeout: 20_000, intervals: [500, 1000, 2000, 2000] })
      .toBe(0);

    // The edge line is the other half of the same rule: a number on screen, not
    // an sr-only paragraph nobody can see.
    await expect(page.getByTestId("graph-not-drawn-edges")).toContainText(
      /\d+\s*edges/,
    );
  });

  test("refetches within ~2 poll ticks after an out-of-process ingest", async ({
    page,
    request,
  }, testInfo) => {
    // Growth observation is viewport-agnostic + MUTATES the db — run once
    // (mobile project), not 3x. Mutation is confined to a spec-owned throwaway
    // artifact, so it is repeatable and leaves the seeded fixture's counts
    // untouched; the shared artifact LIST still grows by that artifact's row.
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "live-growth is viewport-agnostic — runs once",
    );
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

    // Seed the isolated artifact so the pinned scope has a non-empty view. Pin
    // the page to it via the `?artifact_id=&branch=` override so the poll marker
    // is THIS artifact's — growth is observed in isolation, corpus untouched.
    expect(await ingestGrowth()).toBeGreaterThan(0);
    await page.goto(
      `${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}&branch=${GROWTH_ARTIFACT.branch}`,
    );
    const summary = page.getByTestId("graph-data-summary");
    const headSummary = page.getByTestId("graph-head-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    const before = parseSummary((await summary.textContent()) ?? "").nodes;
    const beforeSnap = parseMaxSnapshot(
      (await headSummary.textContent()) ?? "",
    );
    expect(before).toBeGreaterThan(0);

    // Forward ingest INTO THE PINNED artifact: a new ingest advances its
    // max_snapshot (re-runnable — a changed body in the same file), so the poll's head
    // marker MUST move and the view MUST refetch — the exact F1 mechanism.
    expect(await ingestGrowth()).toBeGreaterThan(0);

    // Poll cadence ~2s: the head's max_snapshot must advance within ~2 ticks,
    // proving the poll observed growth and drove a `graph_view` refetch.
    await expect
      .poll(
        async () => parseMaxSnapshot((await headSummary.textContent()) ?? ""),
        {
          timeout: 15_000,
          intervals: [500, 1000, 1000, 2000],
        },
      )
      .toBeGreaterThan(beforeSnap);
    // The refetched view stayed self-consistent and did not shrink.
    const after = parseSummary((await summary.textContent()) ?? "").nodes;
    expect(after).toBeGreaterThanOrEqual(before);
  });

  test("suppresses overlapping head polls and resumes after release", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "poll-overlap check is viewport-agnostic — runs once",
    );
    const stages: { stage: string; ms: number }[] = [];
    let stageStart = performance.now();
    const mark = (stage: string) => {
      const now = performance.now();
      stages.push({ stage, ms: Math.round(now - stageStart) });
      stageStart = now;
    };
    await page.clock.install({ time: new Date("2026-01-01T00:00:00Z") });
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-data-summary")).toBeVisible({
      timeout: 30_000,
    });

    mark("shell and summary");
    let releaseHead!: () => void;
    const gate = new Promise<void>((resolve) => {
      releaseHead = resolve;
    });
    let heldRequest: Request | undefined;
    let responseHeld = false;
    const active = new Set<Request>();
    let maxActive = 0;
    let started = 0;
    let completed = 0;
    const isHead = (request: Request) =>
      request.method() !== "OPTIONS" &&
      new URL(request.url()).pathname === "/graph_head";
    const onRequest = (request: Request) => {
      if (!isHead(request)) return;
      started += 1;
      active.add(request);
      maxActive = Math.max(maxActive, active.size);
    };
    const onFinished = (request: Request) => {
      if (active.delete(request)) completed += 1;
    };
    const onFailed = (request: Request) => active.delete(request);
    page.on("request", onRequest);
    page.on("requestfinished", onFinished);
    page.on("requestfailed", onFailed);
    try {
      // Freeze and drain the setup jump before creating the held request:
      // otherwise that jump can consume its transport deadline.
      await page.clock.pauseAt(new Date("2026-01-02T00:00:00Z"));
      await expect.poll(() => active.size).toBe(0);
      await page.route(/\/graph_head(?:\?|$)/, async (route) => {
        const request = route.request();
        if (!isHead(request) || heldRequest) {
          await route.continue();
          return;
        }
        heldRequest = request;
        const response = await route.fetch();
        expect(response.ok()).toBe(true);
        responseHeld = true;
        await gate;
        await route.fulfill({ response });
      });
      await page.clock.fastForward(2000);
      mark("pause and start held head");
      await expect.poll(() => responseHeld).toBe(true);
      mark("real head response");
      const held = heldRequest;
      if (!held) throw new Error("head response barrier has no request");
      // A healthy slow reply suppresses ticks, rather than meeting a start quota.
      // Five seconds crosses multiple poll ticks without reaching the 10 s deadline.
      const before = started;
      await page.clock.fastForward(2000);
      await page.clock.fastForward(2000);
      await page.clock.fastForward(1000);
      mark("advance occupied ticks");
      expect(started).toBe(before);
      expect(maxActive).toBe(1);
      expect(active.has(held)).toBe(true);
      const finished = page.waitForEvent("requestfinished", {
        predicate: (request) => request === held,
      });
      releaseHead();
      await finished;
      mark("release head");
      const afterRelease = started;
      const resumed = page.waitForResponse(
        (response) => isHead(response.request()) && response.request() !== held,
      );
      await page.clock.fastForward(2000);
      mark("advance resumed tick");
      await expect.poll(() => started).toBeGreaterThan(afterRelease);
      const resumedResponse = await resumed;
      expect(resumedResponse.ok()).toBe(true);
      expect(await resumedResponse.finished()).toBeNull();
      await expect.poll(() => completed).toBeGreaterThanOrEqual(2);
      expect(maxActive).toBe(1);
      await expect(
        page.locator('[role="alert"], [data-tone="error"]'),
      ).toHaveCount(0);
    } finally {
      releaseHead();
      await page.unrouteAll({ behavior: "wait" });
      page.off("request", onRequest);
      page.off("requestfinished", onFinished);
      page.off("requestfailed", onFailed);
      mark("assertions and route cleanup");
      console.info("[graph-poll-stages]", JSON.stringify(stages));
    }
  });

  test("surfaces a fetch failure as an error alert", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "error-surface check is viewport-agnostic — runs once",
    );
    // Abort the bootstrap `list_artifacts` fetch → proves OUR handler surfaces a
    // genuine fetch failure (native CORS is present, so this is a real failure,
    // not a CORS gap).
    await page.route("**/artifacts", (route) => route.abort());

    await page.goto(GRAPH_URL);

    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 15_000 });
    await expect(alert).not.toHaveCount(0);
    await page.screenshot({
      path: `.playwright-mcp/fe1b-error-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });

  test("fails loud on an unknown scope deep-link (never false-empty)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "deep-link validation is viewport-agnostic — runs once",
    );
    // Regression lock (QA falsif): a nonexistent artifact override must NOT
    // masquerade as "ingest first" on a populated corpus — graph_head returns a
    // zero-marker for a missing artifact, so bootstrap MUST validate existence
    // against list_artifacts and surface an error (never-false-empty).
    await page.goto(
      `${GRAPH_URL}?artifact_id=does-not-exist-${Date.now()}&branch=main`,
    );

    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 15_000 });
    // The lying empty surface must NOT appear.
    await expect(page.getByTestId("graph-empty")).toHaveCount(0);
  });

  test("fails loud on a half-specified scope deep-link", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "deep-link validation is viewport-agnostic — runs once",
    );
    // A partial pair (artifact_id without branch) is a malformed deep-link:
    // surface it, never silently fall back to the largest-artifact default.
    await page.goto(`${GRAPH_URL}?artifact_id=${GROWTH_ARTIFACT.artifact_id}`);

    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("graph-data-summary")).toHaveCount(0);
  });

  test("recovers from a transient failure once the backend heals", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "recovery is viewport-agnostic — runs once",
    );
    // MUST-FIX regression lock: a load-time backend blip must NOT be a permanent
    // dead page. Fail the bootstrap `graph_head` probe (→ error alert), then heal
    // it — the always-armed poller must retry bootstrap and clear the alert.
    let failHead = true;
    await page.route(/\/graph_head/, async (route) => {
      if (failHead) {
        await route.abort();
        return;
      }
      // Heal = pass through untouched; the devserver's native ACAO is intact, so
      // NO fulfill-merge (that stale-content-length double-wrap mangled the body).
      await route.continue();
    });

    await page.goto(GRAPH_URL);
    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 15_000 });

    // Heal the backend: the poll loop must re-arm and reach ready within ticks.
    failHead = false;
    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeVisible({ timeout: 15_000 });
    await expect(alert).toHaveCount(0);
  });
});
