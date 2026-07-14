import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect, test, type Page, type TestInfo } from "@playwright/test";

/**
 * T4c — DURABLE trust e2e suite. Locks the four ratified trust-boundary clauses
 * (DL-26 R3) at ALL THREE viewports (never skipped-to-one, unlike the T4b
 * mutation tests) against the LIVE devserver D2 routes (`/trust_check`,
 * `/trust_set`, `/trust_list`, `/ingest`) at 127.0.0.1:4952 — never a
 * binding-less build (HYLLA.md §9). Beyond T4b it adds the DURABILITY leg the
 * pre-gate promise rests on: a folder grant persists across a full page RELOAD
 * (new session load re-reads the backend → silent, no re-ask), and the deny
 * path ABORTS with zero `/ingest` network + a loud `[role="alert"]`/
 * `[data-tone="error"]` surface.
 *
 * Clauses (each × 3 viewports):
 *   (1) unknown       → exactly one dialog carrying the verbatim path + kind.
 *   (2) deny          → dialog closes, ZERO `/ingest`, alert (role=alert AND
 *                       data-tone=error).
 *   (3) trust-folder  → persists via `/trust_set` AND stays silent across a page
 *                       RELOAD, and the guarded ingest then runs (durability).
 *   (4) trust-once    → NOT persisted (`/trust_list` absent) AND reload re-asks.
 *
 * ISOLATION: every clause invents a UNIQUE never-pre-trusted path keyed by
 * viewport+timestamp+random, so `trust_check` is deterministically `unknown`
 * and the `fullyParallel` viewport runs never collide on the shared in-memory
 * settings.db (no cross-run assumptions). CORS: real backend bytes + added ACAO
 * (same passthrough as graph-data / trust-gate specs).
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

/**
 * Unique, never-pre-trusted path so `trust_check` is deterministically
 * `unknown`. Keyed by viewport (`testInfo.project.name`) + time + random so the
 * three parallel viewport runs of one clause never target the same row.
 */
function freshPath(info: TestInfo, tag: string): string {
  return `/tmp/hylla-trust-t4c-${info.project.name}-${tag}-${Date.now()}-${Math.floor(
    Math.random() * 1e6,
  )}`;
}

/**
 * DISPOSABLE walkable source tree (one `.rs` → walker parses ≥1 node) for the
 * durability clause, where the guarded ingest must actually RUN post-reload.
 * Never a load-bearing workspace path: teardown revokes the seeded trust to
 * `denied` (no `/trust_delete` route), and a disposable tmp dir can never be a
 * legitimate FUTURE ingest target, so its residual `denied` row is inert.
 *
 * Every dir is registered in `leakedRepoDirs` so `afterEach` unlinks the fs tree
 * — a mkdtemp per run otherwise leaks a tmp dir every suite pass.
 */
function makeDisposableRepo(): string {
  const dir = mkdtempSync(join(tmpdir(), "hylla-trust-t4c-repo-"));
  leakedRepoDirs.add(dir);
  writeFileSync(join(dir, "lib.rs"), "pub fn answer() -> i32 {\n    42\n}\n");
  return dir;
}

/** Attaches a console-error + pageerror collector (acceptance (3): zero). */
function collectConsoleErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  return errors;
}

/** Types `path` into the launcher + clicks Ingest. */
async function driveIngest(page: Page, path: string): Promise<void> {
  await page.getByTestId("ingest-repo-input").fill(path);
  await page.getByTestId("ingest-submit").click();
}

/** Opens the graph page and waits for the trust-gated launcher to mount. */
async function openLauncher(page: Page): Promise<void> {
  await page.goto(GRAPH_URL);
  await expect(page.getByTestId("ingest-repo-input")).toBeVisible({ timeout: 30_000 });
}

/**
 * Paths this run PERSISTED into the shared in-memory settings.db (real
 * `/trust_set`). Tracked so the teardown revokes them (overwrite → `denied`) —
 * no lingering live authority. All are unique/disposable, so the revoke residue
 * is inert. Row-removal needs a backend `/trust_delete` route — CROSS-UNIT.
 */
const dirtiedPaths = new Set<string>();

/**
 * Disposable mkdtemp repo trees this run created. Tracked so `afterEach` unlinks
 * them — the fs tree is orthogonal to the settings.db revoke and would otherwise
 * leak one tmp dir per suite pass.
 */
const leakedRepoDirs = new Set<string>();

test.describe("durable trust pre-gate (live devserver, 3 viewports)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    // Revoke every trust this test persisted so no real path is left trusted in
    // the shared settings.db. Best-effort: a transport failure here must not
    // fail the test (why-swallow).
    for (const p of dirtiedPaths) {
      await page.request
        .post(`http://${BACKEND}/trust_set`, {
          data: { path: p, kind: "repo", decision: "denied" },
        })
        .catch(() => undefined);
    }
    dirtiedPaths.clear();
    // Unlink the disposable mkdtemp trees (fs leak, distinct from the db revoke
    // above). force → tolerate an already-gone dir; recursive → drop lib.rs.
    for (const dir of leakedRepoDirs) {
      rmSync(dir, { recursive: true, force: true });
    }
    leakedRepoDirs.clear();
  });

  // Clause (1): unknown → exactly one dialog carrying the verbatim path + kind.
  test("unknown path raises exactly one dialog with the verbatim path", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectConsoleErrors(page);

    await openLauncher(page);
    const path = freshPath(testInfo, "unknown");
    await driveIngest(page, path);

    const dialog = page.locator('[role="dialog"]');
    await expect(dialog).toHaveCount(1, { timeout: 10_000 });
    await expect(page.getByTestId("trust-path")).toHaveText(path);
    await expect(page.getByTestId("trust-kind")).toHaveText("repo");

    await page.screenshot({
      path: `.playwright-mcp/t4c-dialog-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Clause (2): deny → dialog closes, ZERO /ingest, alert (role=alert AND
  // data-tone=error). Deny-abort is the load-bearing safety guarantee.
  test("deny aborts: no /ingest network + role=alert AND data-tone=error", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectConsoleErrors(page);
    let ingestCalls = 0;
    page.on("request", (r) => {
      if (r.method() === "POST" && r.url().includes("/ingest")) ingestCalls += 1;
    });

    await openLauncher(page);
    const path = freshPath(testInfo, "deny");
    await driveIngest(page, path);

    const dialog = page.locator('[role="dialog"]');
    await expect(dialog).toHaveCount(1, { timeout: 10_000 });
    await page.getByTestId("trust-deny").click();
    await expect(dialog).toHaveCount(0);

    // Acceptance (2): the deny-CAUSED surface (`ingest-error`, GraphPage.tsx:105)
    // carries BOTH role=alert AND data-tone=error. Scoped to the testid — an
    // unscoped `[role=alert].first()` would false-PASS on a competing alert (e.g.
    // GraphPage graph-load error, GraphPage.tsx:160), never proving deny raised it.
    const denyAlert = page.getByTestId("ingest-error");
    await expect(denyAlert).toBeVisible();
    await expect(denyAlert).toHaveAttribute("role", "alert");
    await expect(denyAlert).toHaveAttribute("data-tone", "error");
    // Deny must never touch the ingest wire.
    expect(ingestCalls, "deny must issue zero /ingest").toBe(0);

    await page.screenshot({
      path: `.playwright-mcp/t4c-deny-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Clause (3): trust-folder persists AND survives a full page RELOAD (silent
  // re-attempt + guarded ingest runs) — the durability leg T4b did not cover.
  test("trust-folder persists across a page RELOAD and stays silent", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectConsoleErrors(page);

    const repo = makeDisposableRepo();
    dirtiedPaths.add(repo);

    await openLauncher(page);
    await driveIngest(page, repo);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({ timeout: 10_000 });
    await page.getByTestId("trust-folder").click();
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);

    // Persisted: /trust_list now carries the path as trusted (real /trust_set).
    await expect
      .poll(
        async () => {
          const rows = (await (await page.request.get(`http://${BACKEND}/trust_list`)).json()) as {
            path: string;
            decision: string;
          }[];
          return rows.find((r) => r.path === repo)?.decision ?? null;
        },
        { timeout: 10_000 },
      )
      .toBe("trusted");

    // DURABILITY: a full reload drops all session/once state → the ONLY thing
    // that can keep the path silent is the persisted backend decision.
    await page.reload();
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({ timeout: 30_000 });
    await driveIngest(page, repo);

    // Silent (no dialog) AND the guarded ingest ran to completion post-reload.
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);
    await expect(page.getByTestId("ingest-status")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("ingest-status")).toContainText("Ingested");

    await page.screenshot({
      path: `.playwright-mcp/t4c-folder-reload-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // Clause (4): trust-once is session-only → NOT persisted AND reload re-asks.
  test("trust-once is not persisted and a reload re-asks", async ({ page }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectConsoleErrors(page);

    // A DISPOSABLE walkable repo (not a nonexistent /tmp path): the once-grant
    // re-dispatches the guarded ingest, which must reach a real tree so the
    // backend does not 500 (a 500 surfaces as a browser network console error,
    // tripping acceptance (3)); the point under test is persistence, not the
    // ingest result.
    const repo = makeDisposableRepo();

    await openLauncher(page);
    await driveIngest(page, repo);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({ timeout: 10_000 });
    await page.getByTestId("trust-once").click();
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);

    // Not persisted: the live /trust_list must NOT carry the path.
    const rows = (await (await page.request.get(`http://${BACKEND}/trust_list`)).json()) as {
      path: string;
    }[];
    expect(rows.some((r) => r.path === repo)).toBe(false);

    // Reload clears the session once-map → the SAME path is asked again.
    await page.reload();
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({ timeout: 30_000 });
    await driveIngest(page, repo);
    await expect(page.getByTestId("trust-dialog")).toBeVisible({ timeout: 10_000 });

    await page.screenshot({
      path: `.playwright-mcp/t4c-once-reask-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
