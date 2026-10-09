import { rmSync } from "node:fs";

import { expect, test, type Page } from "@playwright/test";

import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { makeStandaloneRepo } from "./standalone-repo";

/**
 * Ingest has NO trust gate at MVP; the form says not to ingest untrusted code
 * instead, because that warning is the only control at the point of use
 * (DL-250). Drives the real {@link IngestLauncher} on `/graph.html` against the
 * LIVE devserver (never a binding-less build; HYLLA.md §9).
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

/** Types `path`, chooses the type and prompt set, and clicks Ingest. */
async function driveIngest(page: Page, path: string): Promise<void> {
  await page.getByTestId("ingest-repo-input").fill(path);
  await page.getByTestId("ingest-type").selectOption("code");
  await page.getByTestId("ingest-prompt-set").selectOption("default");
  await page.getByTestId("ingest-submit").click();
}

test.describe("ingest needs no trust (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the form warns against untrusted code, the reason one click away", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);

    const warning = page.getByTestId("ingest-untrusted-warning");
    await expect(warning).toBeVisible({ timeout: 30_000 });
    await expect(warning.locator("[data-fold-bar]")).toHaveText(
      "Do not ingest untrusted code.",
    );
    const reason = warning.getByText(
      "Ingest starts language servers, and they run code from the repo.",
    );
    await expect(reason).toBeHidden();
    await page.screenshot({
      path: `.playwright-mcp/ingest-warning-${testInfo.project.name}.png`,
    });
    // Its words open it, not only its arrow (DL-564).
    await pressOn(page, warning.getByText("Do not ingest untrusted code."));
    await expect(reason).toBeVisible();
    await page.screenshot({
      path: `.playwright-mcp/ingest-warning-open-${testInfo.project.name}.png`,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("a never-trusted repo ingests with no dialog and no trust call", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "tablet-768x1024",
      "mutation test — runs once",
    );
    await allowCors(page);
    const trustCalls: string[] = [];
    page.on("request", (r) => {
      if (/\/trust_(check|set)/.test(r.url())) trustCalls.push(r.url());
    });
    // Standalone by requirement — see `standalone-repo.ts`.
    const repo = makeStandaloneRepo("no-trust-gate").path;

    await page.goto(GRAPH_URL);
    await expect(page.getByTestId("ingest-repo-input")).toBeVisible({
      timeout: 30_000,
    });
    await driveIngest(page, repo);

    await expect(page.getByTestId("ingest-status")).toContainText("Ingested", {
      timeout: 60_000,
    });
    await expect(page.getByTestId("trust-dialog")).toHaveCount(0);
    expect(trustCalls, trustCalls.join("\n")).toHaveLength(0);

    const rows = (await (
      await page.request.get(`http://${BACKEND}/trust_list`)
    ).json()) as { path: string }[];
    expect(rows.some((r) => r.path === repo)).toBe(false);
    rmSync(repo, { recursive: true, force: true });
  });
});
