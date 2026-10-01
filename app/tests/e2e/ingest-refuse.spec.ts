import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * Parse-or-refuse through the product's own ingest form, against the LIVE
 * devserver (DL-383 item 3, SPEC INV-218). A repo holding a `.jl` file refuses
 * the whole ingest with an alert naming the file; the same call with `*.jl`
 * left out ingests. The type and prompt set start empty and required; the set
 * fills only from the user's saved choice for the chosen type. Every file the
 * walk leaves out before routing is named, in the refusal and in the summary.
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

const FORM = '[aria-label="Ingest a repository"]';

test.describe("ingest refuses what it cannot parse", () => {
  // Made and removed per worker: a module-level tree would outlive its own
  // removal within one worker.
  let juliaRepo: StandaloneRepo;

  test.beforeAll(() => {
    juliaRepo = makeStandaloneRepo("ingest-refuse-julia");
    writeFileSync(join(juliaRepo.path, "solver.jl"), "solve(x) = x + 1\n");
    // Left out before routing, so named rather than parsed.
    writeFileSync(join(juliaRepo.path, ".env"), "KEY=not-a-real-secret\n");
    mkdirSync(join(juliaRepo.path, "vendor"), { recursive: true });
    writeFileSync(join(juliaRepo.path, "vendor", "dep.jl"), "dep() = 1\n");
    // Left out of the main walk but read as dependency data.
    writeFileSync(
      join(juliaRepo.path, "Cargo.lock"),
      'version = 3\n\n[[package]]\nname = "hylla_e2e_ingest_refuse_julia"\nversion = "0.1.0"\n',
    );
  });

  test.afterAll(() => {
    juliaRepo.remove();
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the type and prompt set start empty and required", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    await page.goto(GRAPH_URL);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    const set = page.getByRole("combobox", { name: "Prompt set", exact: true });
    await expect(type).toBeVisible({ timeout: 30_000 });
    await expect(set).toBeVisible();
    await expect(type).toHaveValue("");
    await expect(type).toContainText("Choose a type");
    await expect(set).toHaveValue("");
    await expect(set).toContainText("Type first");
    await expect(set).toBeDisabled();
    await page.getByTestId("ingest-repo-input").fill(juliaRepo.path);
    await expect(page.getByTestId("ingest-submit")).toBeDisabled();
    await axeClean(page, FORM);
    await page.screenshot({
      path: `.playwright-mcp/ingest-form-empty-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });

  test("choosing a type fills the prompt set from the saved choice", async ({
    page,
    request,
  }, testInfo) => {
    // Idempotent, so every project may write it: the same value each time.
    const saved = await request.post(`http://${BACKEND}/ingest_type_default`, {
      data: { artifact_type: "code", prompt_set: "default" },
    });
    expect(saved.ok(), `save failed: ${saved.status()}`).toBe(true);

    await allowCors(page);
    await page.goto(GRAPH_URL);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    await expect(type).toBeEnabled({ timeout: 30_000 });
    await type.selectOption("code");
    await expect(
      page.getByRole("combobox", { name: "Prompt set", exact: true }),
    ).toHaveValue("default");
    await expect(page.getByTestId("ingest-submit")).toBeDisabled();
    await page.getByTestId("ingest-repo-input").fill(juliaRepo.path);
    await expect(page.getByTestId("ingest-submit")).toBeEnabled();
    await axeClean(page, FORM);
    await page.screenshot({
      path: `.playwright-mcp/ingest-form-saved-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });

  test("a .jl file refuses with an alert naming it; ignoring it ingests", async ({
    page,
  }, testInfo) => {
    // The tablet leg runs a real ingest, language server included.
    test.setTimeout(180_000);
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    await expect(type).toBeEnabled({ timeout: 30_000 });

    await page.getByTestId("ingest-repo-input").fill(juliaRepo.path);
    await type.selectOption("code");
    await page.getByTestId("ingest-prompt-set").selectOption("default");
    await expect(page.getByTestId("ingest-ignore")).toBeHidden();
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
    // The refusal names what the walk left out, too.
    await alert.getByText(/^Show all/).click();
    await expect(alert).toContainText("Not read: 2 files.");
    await expect(alert).toContainText(".env");
    await expect(alert).toContainText("vendor/dep.jl");
    await expect(alert).toContainText("Read another way: 1 file.");
    await expect(alert).toContainText("As dependency data: 1 file: Cargo.lock");
    // Section headings stand apart from the items they head.
    await expect(alert.getByTestId("ingest-error-heading")).toHaveText([
      "Not read: 2 files.",
      "Read another way: 1 file.",
    ]);
    // The plain-text opt-in (DL-386) heads nothing, so it is a plain line.
    await expect(alert.getByTestId("ingest-error-line")).toHaveText([
      "Or split the unsupported text files as plain text, a weaker result: declare plain_text on this call.",
    ]);
    await expect(alert.locator("li", { hasText: /^Not read/ })).toHaveCount(0);
    await expect(
      alert.locator("li", { hasText: /^Read another way/ }),
    ).toHaveCount(0);
    // Opened by the typed refusal.
    await expect(page.getByTestId("ingest-ignore")).toBeVisible();
    await page.screenshot({
      path: `.playwright-mcp/ingest-refusal-${testInfo.project.name}.png`,
      fullPage: true,
    });
    await axeClean(page, FORM, '[data-testid="ingest-error"]');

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
    const status = page.getByTestId("ingest-status");
    await expect(status).toContainText("Ingested", { timeout: 120_000 });
    await expect(page.getByTestId("ingest-error")).toHaveCount(0);
    const notRead = page.getByTestId("ingest-not-read");
    await expect(notRead).toContainText("Not read: 2 files");
    await notRead.locator("summary").click();
    await expect(notRead).toContainText(
      "Never ingested (may hold secrets): .env",
    );
    await expect(notRead).toContainText("On the skip list: vendor/dep.jl");
    await expect(notRead).not.toContainText("Cargo.lock");
    const readElsewhere = page.getByTestId("ingest-read-another-way");
    await expect(readElsewhere).toContainText("Read another way: 1 file");
    await readElsewhere.locator("summary").click();
    await expect(readElsewhere).toContainText("As dependency data: Cargo.lock");
    await axeClean(page, FORM, '[data-testid="ingest-status"]');
    await page.screenshot({
      path: `.playwright-mcp/ingest-ignored-${testInfo.project.name}.png`,
      fullPage: true,
    });
    expect(unexpected(), unexpected().join("\n")).toHaveLength(0);
  });
});

/**
 * A project its language server cannot load refuses the ingest (DL-416): the
 * real devserver runs the real rust-analyzer on a crate whose dependency is
 * not there, and the form shows the server's own words. Nothing is ingested,
 * so every project may run it against the shared corpus.
 */
test.describe("ingest refuses a project its language server cannot load", () => {
  let unloadable: StandaloneRepo;

  test.beforeAll(() => {
    unloadable = makeStandaloneRepo("ingest-refuse-unloadable");
    writeFileSync(
      join(unloadable.path, "Cargo.toml"),
      '[package]\nname = "unloadable"\nversion = "0.1.0"\nedition = "2021"\n\n[lib]\npath = "lib.rs"\n\n[workspace]\n\n[dependencies]\nabsent = { path = "does-not-exist" }\n',
    );
    writeFileSync(
      join(unloadable.path, "lib.rs"),
      "pub fn f() -> u32 {\n    g()\n}\n\npub fn g() -> u32 {\n    1\n}\n",
    );
  });

  test.afterAll(() => {
    unloadable.remove();
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the alert carries the server's own message, one fact per line", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    await expect(type).toBeEnabled({ timeout: 30_000 });
    await page.getByTestId("ingest-repo-input").fill(unloadable.path);
    await type.selectOption("code");
    await page.getByTestId("ingest-prompt-set").selectOption("default");
    await page.getByTestId("ingest-submit").click();

    const alert = page.getByTestId("ingest-error");
    await expect(alert).toBeVisible({ timeout: 120_000 });
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(page.getByTestId("ingest-error-headline")).toHaveText(
      /^rust language server rust-analyzer did not load .+@main: Failed to load workspaces\. No edge was read from it and nothing was published\.$/,
    );
    await expect(page.getByTestId("ingest-status")).toHaveCount(0);
    await page.screenshot({
      path: `.playwright-mcp/ingest-not-loaded-${testInfo.project.name}.png`,
      fullPage: true,
    });
    await alert.getByText(/^Show all/).click();
    await expect(alert.getByTestId("ingest-error-heading").first()).toHaveText(
      "The server reported a failed load through experimental/serverStatus:",
    );
    await expect(alert.locator("li").first()).toHaveText(
      "Failed to load workspaces.",
    );
    await expect(alert).toContainText("does-not-exist");
    await page.screenshot({
      path: `.playwright-mcp/ingest-not-loaded-open-${testInfo.project.name}.png`,
      fullPage: true,
    });
    await axeClean(page, FORM, '[data-testid="ingest-error"]');
    const unexpected = consoleErrors.filter(
      (e) => !e.includes("responded with a status of 400"),
    );
    expect(unexpected, unexpected.join("\n")).toHaveLength(0);
  });
});
