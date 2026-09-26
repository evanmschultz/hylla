import AxeBuilder from "@axe-core/playwright";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";

import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * Parse-or-refuse through the product's own ingest form, against the LIVE
 * devserver (DL-383 item 3, SPEC INV-218). A repo holding a `.jl` file refuses
 * the whole ingest with an alert naming the file; the same call with `*.jl`
 * left out ingests. The form shows the type and the prompt set, pre-filled.
 *
 * PROVISIONS ITS OWN tree, with a LITERAL artifact id: the launcher names the
 * artifact after the directory, so the tmp dir is the id.
 */

const BACKEND = BACKEND_ADDR;
/** Pinned to the seeded fixture, so the page never waits on a large corpus. */
const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture/e2e-seed&branch=main";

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

test.describe("ingest refuses what it cannot parse", () => {
  // Made and removed per worker, beside the hooks that trust and untrust it:
  // a module-level tree would outlive its own removal within one worker.
  let juliaRepo: StandaloneRepo;

  test.beforeAll(async ({ request }) => {
    juliaRepo = makeStandaloneRepo("ingest-refuse-julia");
    writeFileSync(join(juliaRepo.path, "solver.jl"), "solve(x) = x + 1\n");
    const seed = await request.post(`http://${BACKEND}/trust_set`, {
      data: { path: juliaRepo.path, kind: "repo", decision: "trusted" },
    });
    expect(seed.ok(), `trust seed failed: ${seed.status()}`).toBe(true);
  });

  test.afterAll(async ({ request }) => {
    await request
      .post(`http://${BACKEND}/trust_set`, {
        data: { path: juliaRepo.path, kind: "repo", decision: "denied" },
      })
      .catch(() => undefined);
    juliaRepo.remove();
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the type and prompt set are visible and pre-filled", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    await page.goto(GRAPH_URL);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    const set = page.getByRole("combobox", { name: "Prompt set", exact: true });
    await expect(type).toBeVisible({ timeout: 30_000 });
    await expect(set).toBeVisible();
    await expect(type).toHaveValue("code");
    await expect(set).toHaveValue("default");
    await page.screenshot({
      path: `.playwright-mcp/ingest-form-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });

  test("a .jl file refuses with an alert naming it; ignoring it ingests", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    await expect(
      page.getByRole("combobox", { name: "Type", exact: true }),
    ).toHaveValue("code", { timeout: 30_000 });

    await page.getByTestId("ingest-repo-input").fill(juliaRepo.path);
    await page.getByTestId("ingest-submit").click();
    const alert = page.getByTestId("ingest-error");
    await expect(alert).toBeVisible({ timeout: 60_000 });
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(page.getByTestId("ingest-error-headline")).toHaveText(
      "Hylla cannot parse 1 file. Nothing was ingested.",
    );
    await expect(alert).toContainText("solver.jl");
    await expect(alert).toContainText("*.jl");
    await expect(alert).not.toContainText("{");
    await expect(page.getByTestId("ingest-ignore")).toBeVisible();
    await page.screenshot({
      path: `.playwright-mcp/ingest-refusal-${testInfo.project.name}.png`,
      fullPage: true,
    });

    const a11y = await new AxeBuilder({ page })
      .include('[aria-label="Ingest a repository"]')
      .include('[data-testid="ingest-error"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(
      a11y.violations.map((v) => `${v.id}: ${v.help}`),
      "the ingest form and its refusal carry no axe violation",
    ).toEqual([]);

    // The browser logs the refusal's own 400; anything else is a defect.
    const unexpected = () =>
      consoleErrors.filter(
        (e) => !e.includes("responded with a status of 400"),
      );
    // Only the tablet project mutates the shared corpus.
    if (testInfo.project.name !== "tablet-768x1024") {
      expect(unexpected(), unexpected().join("\n")).toHaveLength(0);
      return;
    }
    await page.getByTestId("ingest-ignore").fill("*.jl");
    await page.getByTestId("ingest-submit").click();
    await expect(page.getByTestId("ingest-status")).toContainText("Ingested", {
      timeout: 120_000,
    });
    await expect(page.getByTestId("ingest-error")).toHaveCount(0);
    await page.screenshot({
      path: `.playwright-mcp/ingest-ignored-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(unexpected(), unexpected().join("\n")).toHaveLength(0);
  });
});
