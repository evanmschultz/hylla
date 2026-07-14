import { expect, test, type Page } from "@playwright/test";

/**
 * FE1b — graph data wiring @ corpus scale, vs the LIVE devserver (never a
 * fixture/binding-less build; HYLLA.md §9). Exercises the store + `useGraphData`
 * poll through the real `/graph.html` window against http://127.0.0.1:4952.
 *
 * CORS NOTE: the devserver sends no `Access-Control-Allow-Origin`, so a plain
 * cross-origin browser fetch (:1420 → :4952) is blocked. The PRODUCT path is
 * Tauri `invoke` (no CORS); the browser+devserver combo is a dev/test harness.
 * {@link allowCors} therefore performs the REAL backend request server-side
 * (`route.fetch`) and only ADDS the ACAO header the browser needs — the bytes
 * are 100% live-devserver, no mock. (Orch: devserver should grow a permissive
 * dev-CORS layer, or vite a `/api` proxy, so this workaround isn't needed.)
 *
 * Acceptance:
 *  (1) full-corpus self-consistency: rendered order === node_total (> 0);
 *  (2) out-of-process POST /ingest → view refetches within ~2 poll ticks;
 *  (3) StrictMode: exactly one poll chain (no `/graph_view` storm at steady state);
 *  (4) fetch failure → store error → `[role="alert"]`/`[data-tone="error"]`.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const GRAPH_URL = "/graph.html";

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

/** Parses the leading `nodes: N` and `rendered: R` from the summary text. */
function parseSummary(text: string): { nodes: number; rendered: number } {
  const nodes = Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
  const rendered = Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
  return { nodes, rendered };
}

/** Parses the leading `node_count` from the head summary (`n/e/snap`). */
function parseHeadNodeCount(text: string): number {
  return Number(/head n\/e\/snap:\s*(\d+)\//.exec(text)?.[1] ?? "NaN");
}

/** Parses the trailing `max_snapshot` from the head summary (`n/e/snap`). */
function parseMaxSnapshot(text: string): number {
  return Number(/\d+\/\d+\/(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Isolated throwaway artifact for the live-growth test — NEVER the shared
 * corpus/fixture. Re-ingesting the same xtask files upserts, so it stays
 * xtask-sized across runs (no pollution, never wins the largest-artifact pick). */
const GROWTH_ARTIFACT = { artifact_id: "graph-e2e-growth", branch: "main" };
const XTASK_REPO = "/Users/evanschultz/Developer/hylla/hylla/main/xtask";

test.describe("graph data wiring (live devserver)", () => {
  // Drain in-flight CORS-passthrough routes before context teardown: the ~2s
  // poll keeps firing, so a `route.fetch()` can race the page close and surface
  // as a stray (non-test) route-callback error. `ignoreErrors` is the
  // Playwright-recommended drain (see allowCors).
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("renders the corpus self-consistently with zero console errors", async ({
    page,
    request,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(GRAPH_URL);

    const summary = page.getByTestId("graph-data-summary");
    const headSummary = page.getByTestId("graph-head-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });

    await page.screenshot({
      path: `.playwright-mcp/fe1b-${testInfo.project.name}.png`,
      fullPage: true,
    });

    const text = (await summary.textContent()) ?? "";
    const { nodes, rendered } = parseSummary(text);
    // Acceptance (1): every node made it into the graphology model — the
    // node_total === nodes.length === graph.order self-consistency chain.
    expect(nodes).toBeGreaterThan(0);
    expect(rendered).toBe(nodes);
    expect(text).toContain("renderer: ready");

    // Locks the default = LARGEST-artifact pick (the real dogfood corpus, not a
    // tiny fixture that sorts first): the VIEWED scope's head.node_count must
    // equal the max head.node_count across every tracked artifact. Non-brittle
    // (computed live, no magic number); verifies the selection logic, not a size.
    const artifacts = (await (await request.get(`http://${BACKEND}/artifacts`)).json()) as {
      artifact: { artifact_id: string; branch: string };
    }[];
    let maxNodeCount = 0;
    for (const a of artifacts) {
      const q = `artifact_id=${a.artifact.artifact_id}&branch=${a.artifact.branch}`;
      const head = (await (await request.get(`http://${BACKEND}/graph_head?${q}`)).json()) as {
        node_count: number;
      };
      maxNodeCount = Math.max(maxNodeCount, head.node_count);
    }
    const viewedNodeCount = parseHeadNodeCount((await headSummary.textContent()) ?? "");
    expect(viewedNodeCount).toBe(maxNodeCount);

    // No error surface on the happy path, console clean.
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("refetches within ~2 poll ticks after an out-of-process ingest", async ({
    page,
    request,
  }, testInfo) => {
    // Growth observation is viewport-agnostic + MUTATES the db — run once
    // (mobile project), not 3x. Mutation targets an ISOLATED throwaway artifact
    // (never the shared corpus/fixture), so it is safe + repeatable.
    test.skip(
      testInfo.project.name !== "mobile-375x667",
      "live-growth is viewport-agnostic — runs once",
    );
    await allowCors(page);

    /** Ingests xtask into the throwaway artifact; returns nodes_written. */
    async function ingestGrowth(): Promise<number> {
      const res = await request.post(`http://${BACKEND}/ingest`, {
        data: { repo: XTASK_REPO, artifact: GROWTH_ARTIFACT, version: `0.1.${Date.now() % 100_000}` },
      });
      expect(res.ok(), `ingest failed: ${res.status()} ${await res.text()}`).toBe(true);
      return ((await res.json()) as { nodes_written: number }).nodes_written;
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
    const beforeSnap = parseMaxSnapshot((await headSummary.textContent()) ?? "");
    expect(before).toBeGreaterThan(0);

    // Forward ingest INTO THE PINNED artifact: a new ingest advances its
    // max_snapshot (re-runnable — upserts the same files), so the poll's head
    // marker MUST move and the view MUST refetch — the exact F1 mechanism.
    expect(await ingestGrowth()).toBeGreaterThan(0);

    // Poll cadence ~2s: the head's max_snapshot must advance within ~2 ticks,
    // proving the poll observed growth and drove a `graph_view` refetch.
    await expect
      .poll(async () => parseMaxSnapshot((await headSummary.textContent()) ?? ""), {
        timeout: 15_000,
        intervals: [500, 1000, 1000, 2000],
      })
      .toBeGreaterThan(beforeSnap);
    // The refetched view stayed self-consistent and did not shrink.
    const after = parseSummary((await summary.textContent()) ?? "").nodes;
    expect(after).toBeGreaterThanOrEqual(before);
  });

  test("runs exactly one poll chain (no graph_view storm at steady state)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "poll-cadence check is viewport-agnostic — runs once",
    );
    await allowCors(page);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("graph-data-summary")).toBeVisible({ timeout: 30_000 });

    // Count STEADY-STATE polls only (listener attached AFTER bootstrap): the
    // single-chain invariant is about the poll loop, not bootstrap's one-shot
    // largest-artifact head probes (N per artifact) or StrictMode's dev-only
    // double bootstrap. `headCount` is the single-chain signal: one 2s chain
    // fires `graph_head` ~2-3x in 5s; a duplicated chain would fire ~5-6x.
    // `viewCount` guards against a refetch STORM (≥2); ≤1 tolerates a single
    // legitimate refetch (a PARALLEL growth spec can move an unrelated artifact,
    // but this scope's head is stable, so a refetch here is not expected).
    let headCount = 0;
    let viewCount = 0;
    page.on("request", (r) => {
      const u = r.url();
      if (r.method() === "OPTIONS") return; // ignore CORS preflights
      if (u.includes("/graph_head")) headCount += 1;
      if (u.includes("/graph_view")) viewCount += 1;
    });
    await page.waitForTimeout(5000);

    expect(
      headCount,
      `graph_head polled ${headCount}x in 5s (single chain ≈ 2-3)`,
    ).toBeLessThanOrEqual(3);
    expect(headCount).toBeGreaterThanOrEqual(1);
    // ≤1 refetch = no storm (double-chain would refetch ≥2 on any delta).
    expect(viewCount, `graph_view refetched ${viewCount}x (storm ≥2)`).toBeLessThanOrEqual(1);
  });

  test("surfaces a fetch failure as an error alert", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "error-surface check is viewport-agnostic — runs once",
    );
    // CORS passthrough for the corpus, THEN a specific abort of the bootstrap
    // `list_artifacts` fetch (last-registered route wins) → proves OUR handler
    // surfaces a genuine fetch failure, not merely the CORS gap.
    await allowCors(page);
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
    await allowCors(page);
    await page.goto(`${GRAPH_URL}?artifact_id=does-not-exist-${Date.now()}&branch=main`);

    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible({ timeout: 15_000 });
    // The lying empty surface must NOT appear.
    await expect(page.getByTestId("graph-empty")).toHaveCount(0);
  });

  test("fails loud on a half-specified scope deep-link", async ({ page }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "deep-link validation is viewport-agnostic — runs once",
    );
    // A partial pair (artifact_id without branch) is a malformed deep-link:
    // surface it, never silently fall back to the largest-artifact default.
    await allowCors(page);
    await page.goto(`${GRAPH_URL}?artifact_id=graph-e2e-growth`);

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
    await allowCors(page);
    let failHead = true;
    await page.route(/\/graph_head/, async (route) => {
      if (failHead) {
        await route.abort();
        return;
      }
      const res = await route.fetch();
      await route.fulfill({
        response: res,
        headers: { ...res.headers(), "access-control-allow-origin": "*" },
      });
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
