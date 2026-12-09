import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { openIngest } from "./graph-frame";
import { pressOn } from "./press-on";
import { expect, type Page, test } from "./protocol-capture";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * Parse-or-refuse through the product's own ingest form, against the LIVE
 * devserver. A text file with no parser is split as plain text by default,
 * so what still refuses is a paged document no reader takes: a repo holding
 * an `.epub` file refuses the whole ingest with an alert naming the file; the
 * same call with `*.epub` left out ingests. The type and prompt set start
 * empty and required; the set
 * fills only from the user's saved choice for the chosen type. Every file the
 * walk leaves out before routing is named, in the refusal and in the summary.
 *
 * PROVISIONS ITS OWN tree, with a LITERAL artifact id: the tree has no git
 * origin, so the core refuses it unnamed, and the form gives it a name no
 * other tree has.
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

/** The ingest form, by its role: the bar's button has the same name. */
const FORM = 'form[aria-label="Ingest a repository"]';

test.describe("ingest refuses what it cannot parse", () => {
  // Made and removed per worker: a module-level tree would outlive its own
  // removal within one worker.
  let bookRepo: StandaloneRepo;

  test.beforeAll(() => {
    bookRepo = makeStandaloneRepo("ingest-refuse-epub");
    // Refused by its name before any read, so its bytes do not matter.
    writeFileSync(join(bookRepo.path, "book.epub"), "not a real book\n");
    // Left out before routing, so named rather than parsed.
    writeFileSync(join(bookRepo.path, ".env"), "KEY=not-a-real-secret\n");
    mkdirSync(join(bookRepo.path, "vendor"), { recursive: true });
    writeFileSync(join(bookRepo.path, "vendor", "dep.jl"), "dep() = 1\n");
    // Left out of the main walk but read as dependency data.
    writeFileSync(
      join(bookRepo.path, "Cargo.lock"),
      'version = 3\n\n[[package]]\nname = "hylla_e2e_ingest_refuse_epub"\nversion = "0.1.0"\n',
    );
  });

  test.afterAll(() => {
    bookRepo.remove();
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("the type and prompt set start empty and required", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    await page.goto(GRAPH_URL);
    await openIngest(page);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    const set = page.getByRole("combobox", { name: "Prompt set", exact: true });
    await expect(type).toBeVisible({ timeout: 30_000 });
    await expect(set).toBeVisible();
    await expect(type).toHaveValue("");
    await expect(type).toContainText("Choose a type");
    await expect(set).toHaveValue("");
    await expect(set).toContainText("Type first");
    await expect(set).toBeDisabled();
    await page.getByTestId("ingest-repo-input").fill(bookRepo.path);
    await expect(page.getByTestId("ingest-submit")).toBeDisabled();
    await axeClean(page, FORM);
    await page.screenshot({
      path: testInfo.outputPath("ingest-form-empty.png"),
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
    await openIngest(page);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    await expect(type).toBeEnabled({ timeout: 30_000 });
    await type.selectOption("code");
    await expect(
      page.getByRole("combobox", { name: "Prompt set", exact: true }),
    ).toHaveValue("default");
    await expect(page.getByTestId("ingest-submit")).toBeDisabled();
    await page.getByTestId("ingest-repo-input").fill(bookRepo.path);
    await expect(page.getByTestId("ingest-submit")).toBeEnabled();
    await axeClean(page, FORM);
    await page.screenshot({
      path: testInfo.outputPath("ingest-form-saved.png"),
      fullPage: true,
    });
  });

  test("an .epub file refuses with an alert naming it; ignoring it ingests", async ({
    page,
  }, testInfo) => {
    // The tablet leg runs a real ingest, language server included.
    test.setTimeout(180_000);
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);
    await page.goto(GRAPH_URL);
    await openIngest(page);
    const type = page.getByRole("combobox", { name: "Type", exact: true });
    await expect(type).toBeEnabled({ timeout: 30_000 });

    await page.getByTestId("ingest-repo-input").fill(bookRepo.path);
    await page.getByTestId("ingest-name").fill(bookRepo.name);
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
    await expect(alert).toContainText("book.epub");
    await expect(alert).toContainText("*.epub");
    await expect(alert).not.toContainText("{");
    // The refusal names what the walk left out, too.
    await pressOn(page, alert.getByText(/^All \d+ lines$/));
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
    // No plain-text split stands in for a paged document, so the refusal
    // offers none. The CLI's paste line is absent: the form's own box is the
    // remedy.
    await expect(alert.getByTestId("ingest-error-line")).toHaveCount(0);
    await expect(alert).not.toContainText("plain text");
    await expect(alert).not.toContainText("--ignore");
    await expect(alert.locator("li", { hasText: /^Not read/ })).toHaveCount(0);
    await expect(
      alert.locator("li", { hasText: /^Read another way/ }),
    ).toHaveCount(0);
    // Opened by the typed refusal.
    await expect(page.getByTestId("ingest-ignore")).toBeVisible();
    await page.screenshot({
      path: testInfo.outputPath("ingest-refusal.png"),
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
    await page.getByTestId("ingest-ignore").fill("*.epub");
    await page.getByTestId("ingest-submit").click();
    const status = page.getByTestId("ingest-status");
    await expect(status).toContainText("Ingested", { timeout: 120_000 });
    await expect(page.getByTestId("ingest-error")).toHaveCount(0);
    const notRead = page.getByTestId("ingest-not-read");
    await expect(notRead).toContainText("Not read: 2 files");
    await pressOn(page, notRead.getByText("Not read: 2 files"));
    await expect(notRead).toContainText(
      "Never ingested (may hold secrets): .env",
    );
    await expect(notRead).toContainText("On the skip list: vendor/dep.jl");
    await expect(notRead).not.toContainText("Cargo.lock");
    const readElsewhere = page.getByTestId("ingest-read-another-way");
    await expect(readElsewhere).toContainText("Read another way: 1 file");
    await pressOn(page, readElsewhere.getByText("Read another way: 1 file"));
    await expect(readElsewhere).toContainText("As dependency data: Cargo.lock");
    await axeClean(page, FORM, '[data-testid="ingest-status"]');
    await page.screenshot({
      path: testInfo.outputPath("ingest-ignored.png"),
      fullPage: true,
    });
    expect(unexpected(), unexpected().join("\n")).toHaveLength(0);
  });
});
