import { execFileSync } from "node:child_process";
import path from "node:path";

import { expect, test, type Page } from "@playwright/test";

/**
 * K8 — kanban board UI vs the LIVE devserver (never a fixture/binding-less
 * build; HYLLA.md §9). Drives the real `/kanban.html` window against the K5-seeded
 * `settings.db` served on http://127.0.0.1:4952 (`GET /workflow_events`).
 *
 * SEED CONTRACT (orch runs before this spec — QA recipe in the K8 unit spec):
 *   cargo run -p hylla-workflow --example kanban_demo -- <settings.db>
 * seeds ≥3 runs: `wf-complete` (completed, 4 done steps), `wf-failed` (failed,
 * tail in `failed`), `wf-inflight` (running + waiting_on_human + blocked).
 *
 * CORS NOTE (mirrors graph-data.spec.ts): the devserver sends no ACAO header, so
 * a cross-origin browser fetch (:1420 → :4952) is blocked. The PRODUCT path is
 * Tauri `invoke` (no CORS); this browser+devserver combo is a dev/test harness.
 * {@link allowCors} performs the REAL backend request server-side (`route.fetch`)
 * and only ADDS the ACAO header — bytes are 100% live-devserver, no mock.
 *
 * Acceptance:
 *  (1) selector lists ≥3 runs; completed→[data-column=done] cards, failed→
 *      [data-column=failed] card (data-tone=error), inflight→running+
 *      waiting_on_human+blocked; 0 console errors per viewport;
 *  (2) live-update: re-seed mid-test → board grows within ~2 poll cycles, no reload;
 *  (3) backend unreachable (route.abort) → [role=alert][data-tone=error], no crash;
 *  (4) 375: columns horizontally scrollable, no horizontal BODY overflow.
 */

// The devserver origin is PINNED to :4952 ({@link DEFAULT_FE_API_URL}); the
// CORS-passthrough regex + the unreachable-leg abort route below match it
// literally. No env knob — a configurable host would be fake unless the FE's
// build-time VITE_HYLLA_FE_API_URL matched, which this process cannot set.
const KANBAN_URL = "/kanban.html";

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

/** Opens the run selector and picks the newest run of `status` (radix Select →
 * role=combobox trigger, role=option items carrying `data-run-status`). */
async function pickRun(page: Page, status: string): Promise<void> {
  await page.getByTestId("kanban-run-select").click();
  await page.locator(`[role="option"][data-run-status="${status}"]`).first().click();
  // Selected pill reflects the pick (board fold has re-scoped to this run).
  await expect(page.locator(`[data-slot="badge"][data-run-status="${status}"]`)).toBeVisible();
}

/** Reads the `events: N` counter from the footer. */
async function footerEventCount(page: Page): Promise<number> {
  const text = (await page.getByTestId("kanban-footer").textContent()) ?? "";
  return Number(/events:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Reads the `runs: N` counter from the footer (board-level growth signal). */
async function footerRunCount(page: Page): Promise<number> {
  const text = (await page.getByTestId("kanban-footer").textContent()) ?? "";
  return Number(/runs:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
}

/**
 * Re-seeds `settingsDb` through the kanban_demo example, out-of-process.
 *
 * Captures the child's streams so a FAILURE carries what the child actually
 * said: a discarded stderr is unrecoverable afterwards — no Playwright trace can
 * reconstruct bytes nobody read — and without it a red here cannot distinguish a
 * build error from a panic from a timeout. Captured, NEVER printed: a green run
 * stays as quiet as it was.
 */
function reseed(settingsDb: string, cwd: string): void {
  const argv = ["run", "-p", "hylla-workflow", "--example", "kanban_demo", "--", settingsDb];
  try {
    execFileSync("cargo", argv, { cwd, stdio: ["ignore", "pipe", "pipe"], timeout: 300_000 });
  } catch (cause) {
    // Only the child's OWN streams — never the environment it ran with, which
    // carries the devserver's declaration and may carry a key.
    const failed = cause as { status?: number | null; stdout?: Buffer | null; stderr?: Buffer | null };
    const said = `${failed.stderr?.toString() ?? ""}${failed.stdout?.toString() ?? ""}`.trim();
    throw new Error(
      `kanban_demo re-seed failed (exit ${failed.status ?? "none"}); subprocess said:\n${said}`,
      { cause },
    );
  }
}

test.describe("kanban board (live devserver)", () => {
  // Drain in-flight CORS-passthrough routes before teardown: the ~1s poll keeps
  // firing, so a `route.fetch()` can race the page close (see graph-data.spec.ts).
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("renders per-run columns from live events with zero console errors", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors: string[] = [];
    page.on("console", (m) => {
      if (m.type() === "error") consoleErrors.push(m.text());
    });
    page.on("pageerror", (e) => consoleErrors.push(e.message));

    await page.goto(KANBAN_URL);

    // Selector appears once runs load (≥3 seeded).
    await expect(page.getByTestId("kanban-run-select")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("kanban-board")).toBeVisible();

    await page.getByTestId("kanban-run-select").click();
    const optionCount = await page.locator('[role="option"]').count();
    expect(optionCount).toBeGreaterThanOrEqual(3);
    // Close the just-opened listbox before the per-status walk re-opens it.
    await page.keyboard.press("Escape");

    // completed → every step in `done`.
    await pickRun(page, "completed");
    await expect(
      page.locator('[data-column="done"] [data-step-key]'),
    ).toHaveCount(4);
    await expect(page.locator('[data-column="failed"] [data-step-key]')).toHaveCount(0);

    // failed → tail card in `failed` (data-tone=error), earlier steps `done`.
    await pickRun(page, "failed");
    const failedCards = page.locator('[data-column="failed"] [data-step-key]');
    await expect(failedCards).toHaveCount(1);
    await expect(failedCards.first()).toHaveAttribute("data-tone", "error");
    await expect(
      page.locator('[data-column="done"] [data-step-key]').first(),
    ).toBeVisible();

    // inflight → running + waiting_on_human + blocked each populated.
    await pickRun(page, "running");
    await expect(page.locator('[data-column="running"] [data-step-key]')).toHaveCount(1);
    await expect(
      page.locator('[data-column="waiting_on_human"] [data-step-key]'),
    ).toHaveCount(1);
    await expect(page.locator('[data-column="blocked"] [data-step-key]')).toHaveCount(1);

    await page.screenshot({
      path: `.playwright-mcp/k8-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // No error surface on the happy path; console clean.
    await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("375: columns scroll horizontally with no body overflow", async ({ page }, testInfo) => {
    // Column strip is the only horizontal scroller; the page body must not grow a
    // horizontal scrollbar (acceptance 4). Assert at every viewport (strongest at 375).
    await allowCors(page);
    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-board")).toBeVisible({ timeout: 30_000 });

    const bodyOverflows = await page.evaluate(() => {
      const el = document.scrollingElement ?? document.documentElement;
      return el.scrollWidth > el.clientWidth + 1;
    });
    expect(bodyOverflows, "page body must not overflow horizontally").toBe(false);

    // The column strip itself is horizontally scrollable (content wider than box).
    const stripScrollable = await page.evaluate(() => {
      const strip = document
        .querySelector('[data-testid="kanban-board"]')
        ?.querySelector(":scope > div");
      if (!strip) return false;
      return strip.scrollWidth > strip.clientWidth;
    });
    // Only enforce at the narrowest viewport, where 8 columns MUST overflow.
    if (testInfo.project.name === "mobile-375x667") {
      expect(stripScrollable, "column strip must scroll horizontally at 375").toBe(true);
    }
  });

  test("backend unreachable → error banner, no crash", async ({ page }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (e) => pageErrors.push(e.message));

    // Fail every backend call (unreachable-base-URL equivalent) — the poller must
    // catch the rejection, surface a retained error banner, and keep the page alive.
    await page.route(/127\.0\.0\.1:4952/, (route) => route.abort());
    await page.goto(KANBAN_URL);

    const banner = page.locator('[role="alert"][data-tone="error"]');
    await expect(banner).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("kanban-error")).toBeVisible();
    // Page stayed mounted (heading still there); no uncaught error escaped.
    await expect(page.getByRole("heading", { name: "Kanban" })).toBeVisible();
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("live-update: re-seed grows the board within ~2 poll cycles", async ({ page }, testInfo) => {
    // SEEDER-CONCURRENCY GUARD (k8 falsifier MAJOR): kanban_demo mints deterministic
    // EventIds (ms + counter, no entropy), so two seeders writing the SAME
    // settings.db in the same ms collide on the append-only PK (event.rs:386-391).
    // The base corpus is seeded ONCE in global-setup.ts (single process, pre-fork);
    // this is the ONLY MID-TEST re-seed, so pin it to a SINGLE project — running it
    // in all 3 viewport projects would spawn 3 concurrent seeders on one db. The
    // functional live-update behaviour is viewport-independent, so one run suffices.
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "live-update re-seed runs once (desktop project) to avoid concurrent seeders on one db",
    );
    const settingsDb = process.env.HYLLA_SETTINGS_DB;
    test.skip(
      !settingsDb,
      "set HYLLA_SETTINGS_DB to the devserver's --settings-db path to run the live-update leg",
    );
    await allowCors(page);
    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-footer")).toBeVisible({ timeout: 30_000 });

    const beforeEvents = await footerEventCount(page);
    const beforeRuns = await footerRunCount(page);
    expect(beforeEvents).toBeGreaterThan(0);
    expect(beforeRuns).toBeGreaterThan(0);

    // Re-seed the SAME settings.db out-of-process (appends 3 more runs / ≥30
    // events). cwd = workspace root (parent of app/) so cargo resolves the crate.
    const workspaceRoot = path.resolve(process.cwd(), "..");
    reseed(settingsDb!, workspaceRoot);

    // Poll cadence is 1000ms. Assert a BOARD-LEVEL change (new runs land), not just
    // the raw event counter — a partial tail would bump events without new runs.
    await expect
      .poll(() => footerRunCount(page), { timeout: 6_000 })
      .toBeGreaterThan(beforeRuns);
    expect(await footerEventCount(page)).toBeGreaterThan(beforeEvents);

    // PLACEMENT assertion (falsifier MINOR): the freshly-arrived events must FOLD
    // into real card placements, not merely bump counts — a dropped-placement fold
    // bug or partial tail fails HERE. A completed run places its 4 steps in `done`.
    await pickRun(page, "completed");
    await expect(page.locator('[data-column="done"] [data-step-key]')).toHaveCount(4);
  });
});
