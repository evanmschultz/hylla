import { fileURLToPath } from "node:url";
import path from "node:path";
import { expect, test } from "@playwright/test";

/**
 * Exercises the real `hylla-fe-api` axum devserver (`--seed-fixture`,
 * started out-of-process before this suite runs — see
 * `playwright.config.ts`'s `webServer` doc). Triggers a REAL ingest of a
 * real, small, in-repo Rust source tree (`crates/hylla-model/src`, the same
 * fixture the devserver's own `--seed-fixture` flag ingests) through the
 * UI, under a distinct artifact identity so it never collides with the
 * `--seed-fixture` run's own forward-only version guard, then asserts the
 * enrichment-coverage view reports real non-zero counts for that same
 * freshly-ingested artifact.
 *
 * Both the artifact id and the version are suffixed/seeded with
 * `Date.now()` rather than hardcoded: the devserver process this suite
 * targets is long-lived and reused across repeated local
 * `pnpm test:e2e`/Playwright-MCP invocations (see `playwright.config.ts`'s
 * `webServer.reuseExistingServer` and the house rule to probe-and-reuse an
 * already-running devserver rather than restart it), and its in-memory
 * artifact store persists across those invocations. A hardcoded
 * artifact/version pair would collide with itself on the second run
 * against the same process — `ingest_start`'s forward-only version guard
 * would reject the re-ingest, and `IngestStatus::Failed(String)` cannot
 * round-trip through the SSE encoder (see `src/lib/events.ts`'s doc),
 * degrading to a silently-dropped empty SSE frame the UI never surfaces as
 * an error, leaving it stuck at "Queued" forever. A timestamp keeps every
 * invocation's ingest genuinely fresh instead.
 */

const REPO_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
  "crates",
  "hylla-model",
  "src",
);

const RUN_STAMP = Date.now();
const ARTIFACT_ID = `hylla-fixture/ingest-e2e-probe-${RUN_STAMP}`;

test("triggering ingest through the UI streams SSE progress to a real completion", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Ingest" }).click();
  const panel = page.getByTestId("ingest-panel");
  await expect(panel).toBeVisible();

  await page.getByRole("textbox", { name: "Repo path" }).fill(REPO_ROOT);
  await page
    .getByRole("textbox", { name: "Artifact ID" })
    .fill(ARTIFACT_ID);
  await page.getByRole("textbox", { name: "Branch" }).fill("main");
  await page
    .getByRole("spinbutton", { name: "Version" })
    .fill(String(RUN_STAMP));
  await page.getByRole("button", { name: "Start Ingest" }).click();

  const events = page.getByTestId("ingest-events");
  await expect(events.locator("li")).not.toHaveCount(0, { timeout: 15_000 });

  const currentState = page.getByTestId("ingest-current-state");
  await expect(currentState).toHaveText("Completed", { timeout: 15_000 });

  const nodesWritten = page.getByTestId("ingest-nodes-written");
  await expect(nodesWritten).toBeVisible();
  const nodesWrittenValue = Number(await nodesWritten.textContent());
  expect(nodesWrittenValue).toBeGreaterThan(0);

  const errors = page.locator('[role="alert"][data-tone="error"]');
  await expect(errors).toHaveCount(0);
});

test("coverage view reports real non-zero counts for a freshly-ingested artifact", async ({
  page,
}) => {
  // Ingest first (this suite's `webServer` reuses one Vite instance but the
  // devserver's in-memory store is fresh per process, and Playwright does
  // not guarantee test ordering across files/projects) so this test is
  // self-sufficient rather than depending on the prior test's run.
  await page.goto("/");
  await page.getByRole("button", { name: "Ingest" }).click();
  await page.getByRole("textbox", { name: "Repo path" }).fill(REPO_ROOT);
  await page
    .getByRole("textbox", { name: "Artifact ID" })
    .fill(`${ARTIFACT_ID}-coverage`);
  await page.getByRole("textbox", { name: "Branch" }).fill("main");
  await page
    .getByRole("spinbutton", { name: "Version" })
    .fill(String(RUN_STAMP));
  await page.getByRole("button", { name: "Start Ingest" }).click();
  await expect(page.getByTestId("ingest-current-state")).toHaveText(
    "Completed",
    { timeout: 15_000 },
  );

  await page.getByRole("button", { name: "Coverage" }).click();
  const view = page.getByTestId("coverage-view");
  await expect(view).toBeVisible();

  await page
    .getByRole("combobox", { name: "Artifact" })
    .selectOption({ value: `${ARTIFACT_ID}-coverage@main` });

  const total = page.getByTestId("coverage-total");
  await expect(total).toBeVisible({ timeout: 15_000 });
  const totalValue = Number(await total.textContent());
  expect(totalValue).toBeGreaterThan(0);

  const errors = page.locator('[role="alert"][data-tone="error"]');
  await expect(errors).toHaveCount(0);
});
