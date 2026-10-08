import { expect, type Page, type Route, test } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * An ingest waits the declared `ingest.wait`, never the 10 s read deadline,
 * against the LIVE devserver.
 *
 * The slow case holds the real `/ingest` reply past 10 s and shows the form
 * counting up, then landing. Only the tablet project sends the ingest to the
 * backend (it mutates the shared corpus); the others hold a reply of the same
 * shape, so every viewport renders the wait.
 *
 * The timeout case declares a 2 s wait in the `/ingest_choices` reply and holds
 * `/ingest` forever, so no request reaches the corpus. That a stored
 * `ingest.wait` row reaches `/ingest_choices` is proven in `hylla-fe-api`.
 *
 * PROVISIONS ITS OWN tree: the launcher names the artifact after the directory.
 */

/** Pinned to the seeded fixture, so the page never waits on a large corpus. */
const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture/e2e-seed&branch=main";
const FORM = '[aria-label="Ingest a repository"]';
/** Past the 10 s read deadline the ingest used to share. */
const HOLD_MS = 12_000;

const CORS = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET,POST,OPTIONS",
  "access-control-allow-headers": "content-type",
};

/** Routes every backend call through CORS, handing `/ingest*` to `on`. */
async function routeBackend(
  page: Page,
  on: (route: Route, path: string) => Promise<boolean>,
): Promise<void> {
  await page.route(backendRoute(), async (route) => {
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: CORS });
      return;
    }
    if (await on(route, new URL(route.request().url()).pathname)) return;
    const res = await route.fetch();
    await route.fulfill({
      response: res,
      headers: { ...res.headers(), ...CORS },
    });
  });
}

async function axeClean(page: Page, ...selectors: string[]): Promise<void> {
  let builder = new AxeBuilder({ page }).withTags([
    "wcag2a",
    "wcag2aa",
    "wcag21a",
    "wcag21aa",
  ]);
  for (const selector of selectors) builder = builder.include(selector);
  const a11y = await builder.analyze();
  expect(
    a11y.violations.map(
      (v) =>
        `${v.id}: ${v.help} :: ${v.nodes
          .map((n) => `${n.target.join(" ")} -> ${n.failureSummary}`)
          .join(" | ")}`,
    ),
    `no axe violation in ${selectors.join(", ")}`,
  ).toEqual([]);
}

async function fillForm(page: Page, path: string): Promise<void> {
  const type = page.getByRole("combobox", { name: "Type", exact: true });
  await expect(type).toBeEnabled({ timeout: 30_000 });
  await page.getByTestId("ingest-repo-input").fill(path);
  await type.selectOption("code");
  await page.getByTestId("ingest-prompt-set").selectOption("default");
}

test.describe("an ingest waits the declared time", () => {
  let repo: StandaloneRepo;

  test.beforeAll(() => {
    repo = makeStandaloneRepo("ingest-wait");
  });

  test.afterAll(() => {
    repo.remove();
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("an ingest slower than 10 s counts up, then lands", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const real = testInfo.project.name === "tablet-768x1024";
    const consoleErrors = collectBrowserErrors(page);
    await routeBackend(page, async (route, path) => {
      if (path !== "/ingest") return false;
      const asked = Date.now();
      const body = real
        ? await (await route.fetch({ timeout: 0 })).text()
        : JSON.stringify({
            files_walked: 2,
            files_ingested: 2,
            files_skipped: 0,
            nodes_written: 4,
            edges_written: 1,
            not_read: { groups: [] },
          });
      const left = HOLD_MS - (Date.now() - asked);
      if (left > 0) await new Promise((r) => setTimeout(r, left));
      await route.fulfill({
        status: 200,
        headers: { "content-type": "application/json", ...CORS },
        body,
      });
      return true;
    });

    await page.goto(GRAPH_URL);
    await fillForm(page, repo.path);
    await page.getByTestId("ingest-submit").click();

    const progress = page.getByTestId("ingest-progress");
    await expect(progress).toBeVisible();
    await expect(progress.getByRole("status")).toHaveText("Ingesting…");
    await expect(progress).toContainText("Waits up to 30 min.");
    await expect(page.getByTestId("ingest-elapsed")).toHaveText(
      /^1[01] s so far$/,
      { timeout: 15_000 },
    );
    await expect(page.getByRole("alert")).toHaveCount(0);
    await axeClean(page, FORM, '[data-testid="ingest-progress"]');
    await page.screenshot({
      path: `.playwright-mcp/ingest-waiting-${testInfo.project.name}.png`,
      fullPage: true,
    });

    await expect(page.getByTestId("ingest-status")).toContainText(
      `from ${repo.path}.`,
      { timeout: 150_000 },
    );
    await expect(progress).toHaveCount(0);
    await expect(page.getByRole("alert")).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  // The reply is held here, never sent on: the form's rendering is the
  // property, and which servers a real ingest names is proven in `hylla-ingest`.
  test("a landed ingest names the servers queried without a ready signal", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await routeBackend(page, async (route, path) => {
      if (path !== "/ingest") return false;
      await route.fulfill({
        status: 200,
        headers: { "content-type": "application/json", ...CORS },
        body: JSON.stringify({
          files_walked: 2,
          files_ingested: 2,
          files_skipped: 0,
          nodes_written: 4,
          edges_written: 1,
          not_read: { groups: [] },
          servers_without_ready_signal: [
            { language: "python", command: "pyright-langserver" },
            { language: "typescript", command: "tsc" },
          ],
        }),
      });
      return true;
    });

    await page.goto(GRAPH_URL);
    await fillForm(page, repo.path);
    await page.getByTestId("ingest-submit").click();

    const warning = page.getByTestId("ingest-no-ready-signal");
    await expect(warning).toBeVisible({ timeout: 10_000 });
    await expect(warning).toHaveAttribute("role", "alert");
    await expect(warning).toHaveAttribute("data-tone", "warning");
    await expect(warning).toContainText("Edges may be missing");
    await expect(warning).toContainText("python (pyright-langserver)");
    await expect(warning).toContainText("typescript (tsc)");
    await expect(page.getByTestId("ingest-status")).toContainText(
      "Ingested 4 nodes",
    );
    await pressOn(page, warning.getByText("What this means"));
    await expect(warning).toContainText(
      "hylla lsp add <language> --ready-signal",
    );
    await axeClean(page, FORM, '[data-testid="ingest-no-ready-signal"]');
    await page.screenshot({
      path: `.playwright-mcp/ingest-no-ready-signal-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("a declared wait that runs out says the ingest may still be running", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectBrowserErrors(page);
    await routeBackend(page, async (route, path) => {
      if (path === "/ingest_choices") {
        const choices = await (await route.fetch()).json();
        expect(choices.wait_timeout_ms, "the backend declares a wait").toBe(
          1_800_000,
        );
        await route.fulfill({
          status: 200,
          headers: CORS,
          json: { ...choices, wait_timeout_ms: 2_000 },
        });
        return true;
      }
      // Never answered, and never sent on: the wait is what ends it.
      return path === "/ingest";
    });

    await page.goto(GRAPH_URL);
    await fillForm(page, repo.path);
    await page.getByTestId("ingest-submit").click();
    await expect(page.getByTestId("ingest-progress")).toContainText(
      "Waits up to 2 s.",
    );

    const alert = page.getByTestId("ingest-timeout");
    await expect(alert).toBeVisible({ timeout: 10_000 });
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "warning");
    await expect(alert).toContainText("Stopped waiting");
    await expect(page.getByTestId("ingest-timeout-headline")).toHaveText(
      "No answer after 2 s.",
    );
    await expect(alert).toContainText("The ingest may still be running.");
    await expect(alert).toContainText(
      "Check the artifact list before you ingest again.",
    );
    await expect(alert).not.toContainText("blocked");
    await expect(alert).not.toContainText("timed out after");
    await expect(page.getByTestId("ingest-progress")).toHaveCount(0);
    await expect(page.getByTestId("ingest-submit")).toBeEnabled();
    await pressOn(page, alert.getByText("How to wait longer"));
    await expect(alert).toContainText(
      `hylla settings set ingest.wait '{"timeout_ms": 4000}'`,
    );
    await axeClean(page, FORM, '[data-testid="ingest-timeout"]');
    await page.screenshot({
      path: `.playwright-mcp/ingest-wait-ran-out-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });
});
