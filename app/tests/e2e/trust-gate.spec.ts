import { expect, test, type Page } from "@playwright/test";

import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { makeStandaloneRepo } from "./standalone-repo";

/**
 * T4b — trust dialog + FE pre-gate, vs the LIVE devserver D2 routes
 * (`/trust_check`, `/trust_set`, `/trust_list`, `/ingest`) at 127.0.0.1:4952
 * (never a binding-less build; HYLLA.md §9). Drives the real {@link IngestLauncher}
 * on `/graph.html` and asserts the ratified trust-boundary flow (DL-26 R3):
 * unknown → dialog, deny → no ingest + alert, trust-folder → persist + silent,
 * trust-once → not persisted.
 *
 * CORS: same passthrough as graph-data.spec — real backend bytes + added ACAO.
 */

const BACKEND = BACKEND_ADDR;
const GRAPH_URL = "/graph.html";

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
async function allowCors(page: Page): Promise<void> {
  await page.route(backendRoute(), async (route) => {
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
    await route.fulfill({
      response: res,
      headers: { ...res.headers(), ...cors },
    });
  });
}

/** Unique never-pre-trusted path so `trust_check` deterministically = unknown. */
function freshPath(tag: string): string {
  return `/tmp/hylla-trust-e2e-${tag}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
}

/**
 * Creates a DISPOSABLE, walkable source tree under the OS temp dir (one `.rs`
 * file → walker parses ≥1 node) for the pre-trusted ingest test. NEVER a
 * load-bearing workspace path: the teardown revokes seeded trust to `"denied"`
 * (no `/trust_delete` route), and DL-12 deeper-denied-wins would then block a
 * future legitimate ingest of any real repo we touched — a disposable tmp path
 * can never be a legitimate future target, so its residual `denied` row is inert.
 *
 * Standalone by requirement — see `standalone-repo.ts`.
 */
function makeDisposableRepo(): string {
  return makeStandaloneRepo("trust-gate").path;
}

/** Types `path`, chooses the type and prompt set, and clicks Ingest. */
async function driveIngest(page: Page, path: string): Promise<void> {
  await page.getByTestId("ingest-repo-input").fill(path);
  await page.getByTestId("ingest-type").selectOption("code");
  await page.getByTestId("ingest-prompt-set").selectOption("default");
  await page.getByTestId("ingest-submit").click();
}

/**
 * Paths this run PERSISTED into the shared settings.db (real `/trust_set`).
 * Tracked so the teardown can revoke them — no lingering live authority in the
 * dogfood trust table. ALL tracked paths are unique/disposable (`freshPath` tmp
 * paths + `makeDisposableRepo` tmp dirs), NEVER a load-bearing workspace path, so
 * the revoke-to-`denied` residue is inert (no future legitimate ingest target).
 * There is no `/trust_delete` route, so the row itself cannot be removed here;
 * FULL teardown needs a backend delete route — CROSS-UNIT (surface to orch).
 */
const dirtiedPaths = new Set<string>();

test.describe("trust pre-gate (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    // Revoke every trust this test persisted (overwrite trusted → denied) so no
    // real path is left trusted in the shared settings.db across runs. Best
    // effort: a transport failure here must not fail the test (why-swallow).
    for (const p of dirtiedPaths) {
      await page.request
        .post(`http://${BACKEND}/trust_set`, {
          data: { path: p, kind: "repo", decision: "denied" },
        })
        .catch(() => undefined);
    }
    dirtiedPaths.clear();
  });

  test("unknown path raises one dialog with the exact path; deny → no ingest + alert", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    // Acceptance (2): deny must issue ZERO /ingest POSTs.
    let ingestCalls = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/ingest"))
        ingestCalls += 1;
    });

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });

    const path = freshPath("deny");
    await driveIngest(page, path);

    // Acceptance (1) + (5): exactly ONE role=dialog carrying the verbatim path.
    const dialog = page.locator('[role="dialog"]');
    await expect(dialog).toHaveCount(1, { timeout: 10_000 });
    await expect(page.getByTestId("trust-path")).toHaveText(path);
    await expect(page.getByTestId("trust-kind")).toHaveText("repo");

    await page.screenshot({
      path: `.playwright-mcp/t4b-dialog-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // Acceptance (2): deny → dialog closes, alert shows, zero /ingest network.
    await page.getByTestId("trust-deny").click();
    await expect(dialog).toHaveCount(0);
    const alert = page.locator('[role="alert"], [data-tone="error"]');
    await expect(alert.first()).toBeVisible();
    expect(ingestCalls, "deny must not issue any /ingest").toBe(0);

    await page.screenshot({
      path: `.playwright-mcp/t4b-deny-${testInfo.project.name}.png`,
      fullPage: true,
    });
    // Only OUR flow ran — no unrelated console errors.
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("trust-once is not persisted (reload re-asks)", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "mutation test — runs once",
    );
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });

    const path = freshPath("once");
    await driveIngest(page, path);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({
      timeout: 10_000,
    });
    await page.getByTestId("trust-once").click();
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);

    // Not persisted: the live trust_list must NOT carry the path.
    const rows = (await (
      await page.request.get(`http://${BACKEND}/trust_list`)
    ).json()) as {
      path: string;
    }[];
    expect(rows.some((r) => r.path === path)).toBe(false);

    // Reload clears the session once-map → the SAME path is asked again.
    await page.reload();
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });
    await driveIngest(page, path);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({
      timeout: 10_000,
    });
  });

  test("trust-folder persists via /trust_set; second attempt is silent", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "mutation test — runs once",
    );
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });

    const path = freshPath("folder");
    dirtiedPaths.add(path);
    await driveIngest(page, path);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({
      timeout: 10_000,
    });
    await page.getByTestId("trust-folder").click();
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);

    // Persisted: trust_list now carries the path as trusted (real /trust_set).
    await expect
      .poll(
        async () => {
          const rows = (await (
            await page.request.get(`http://${BACKEND}/trust_list`)
          ).json()) as {
            path: string;
            decision: string;
          }[];
          return rows.find((r) => r.path === path)?.decision ?? null;
        },
        { timeout: 10_000 },
      )
      .toBe("trusted");

    // Second attempt on the same (now-trusted) path is SILENT — no dialog.
    await driveIngest(page, path);
    await page.waitForTimeout(1500);
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);
  });

  test("pre-trusted path proceeds silently and the ingest runs", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "mutation test — runs once",
    );
    await allowCors(page);
    // Seed a DISPOSABLE tmp repo as trusted directly, so the gate must PROCEED
    // (no dialog) and the guarded action (ingest) actually runs to completion.
    // Never a load-bearing workspace path — see makeDisposableRepo doc.
    const repo = makeDisposableRepo();
    dirtiedPaths.add(repo);
    const seed = await page.request.post(`http://${BACKEND}/trust_set`, {
      data: { path: repo, kind: "repo", decision: "trusted" },
    });
    expect(seed.ok(), `seed trust failed: ${seed.status()}`).toBe(true);

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });
    await driveIngest(page, repo);

    // No dialog (trusted) → the guarded ingest runs → status surfaces.
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);
    await expect(page.getByTestId("ingest-status")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId("ingest-status")).toContainText("Ingested");
  });
});
