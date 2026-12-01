import { AxeBuilder } from "./a11y-scan";
import { backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { pressOn } from "./press-on";
import { expect, type Page, type Route, test } from "./protocol-capture";
import { makeStandaloneRepo, type StandaloneRepo } from "./standalone-repo";

/**
 * An ingest waits the declared `ingest.wait`, never the 10 s read deadline,
 * against the LIVE devserver.
 *
 * The slow case holds the real `/ingest` reply past 10 s and shows the form
 * counting up, then landing, at every viewport.
 *
 * The timeout case declares a 2 s wait in the `/ingest_choices` reply and holds
 * `/ingest` forever, so no request reaches the corpus. That a stored
 * `ingest.wait` row reaches `/ingest_choices` is proven in `hylla-fe-api`.
 *
 * PROVISIONS ITS OWN tree per test: the launcher names the artifact after the
 * directory, so every real ingest here adds a new artifact and touches none
 * another spec reads.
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

/**
 * Opens the ingest form. The graph lays out by its own width
 * (`graphLayout.ts`): in the narrow and phone bands the form is a box behind
 * the bar's "Ingest a repository" button; the wide band's docked column shows
 * it already.
 */
async function openIngest(page: Page): Promise<void> {
  await expect(page.getByTestId("graph-frame")).toBeVisible({
    timeout: 30_000,
  });
  const bar = page.getByRole("toolbar", { name: "Graph boxes" });
  if ((await bar.count()) === 0) return;
  // A running ingest adds its state to the name.
  const button = bar.getByRole("button", { name: /^Ingest a repository/ });
  if ((await button.getAttribute("aria-expanded")) !== "true")
    await button.click();
  await expect(button).toHaveAttribute("aria-expanded", "true");
}

async function fillForm(page: Page, path: string): Promise<void> {
  await openIngest(page);
  const type = page.getByRole("combobox", { name: "Type", exact: true });
  await expect(type).toBeEnabled({ timeout: 30_000 });
  await page.getByTestId("ingest-repo-input").fill(path);
  await type.selectOption("code");
  await page.getByTestId("ingest-prompt-set").selectOption("default");
}

test.describe("an ingest waits the declared time", () => {
  let repo: StandaloneRepo;

  test.beforeEach(() => {
    repo = makeStandaloneRepo("ingest-wait");
  });

  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
    repo.remove();
  });

  test("an ingest slower than 10 s counts up, then lands", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const consoleErrors = collectBrowserErrors(page);
    await routeBackend(page, async (route, path) => {
      if (path !== "/ingest") return false;
      const asked = Date.now();
      const body = await (await route.fetch({ timeout: 0 })).text();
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

  // The devserver's real reply, with servers named in the one field a tiny
  // Rust tree cannot fill on every machine: which servers lack a ready signal
  // depends on what is installed. That the field reaches this wire from the
  // ingest report is `ingest_summary_names_every_server_without_a_ready_signal`
  // in `hylla-fe-api`, run by the gate's Rust test tier.
  test("a landed ingest names the servers queried without a ready signal", async ({
    page,
  }, testInfo) => {
    test.setTimeout(180_000);
    const consoleErrors = collectBrowserErrors(page);
    let real: { status: number; reply: Record<string, unknown> } | null = null;
    await routeBackend(page, async (route, path) => {
      if (path !== "/ingest") return false;
      const res = await route.fetch({ timeout: 0 });
      const reply = (await res.json()) as Record<string, unknown>;
      real = { status: res.status(), reply };
      await route.fulfill({
        status: res.status(),
        headers: { "content-type": "application/json", ...CORS },
        body: JSON.stringify({
          ...reply,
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
    await expect.poll(() => real, { timeout: 150_000 }).not.toBeNull();
    const landed = real as unknown as {
      status: number;
      reply: Record<string, unknown>;
    };
    expect(landed.status, JSON.stringify(landed.reply)).toBe(200);
    // Nothing named by the real ingest, so every name shown is the one added.
    expect(landed.reply.servers_without_ready_signal).toEqual([]);
    const written = landed.reply.nodes_written;
    await expect(warning).toBeVisible();
    await expect(warning).toHaveAttribute("role", "alert");
    await expect(warning).toHaveAttribute("data-tone", "warning");
    await expect(warning).toContainText("Edges may be missing");
    await expect(warning).toContainText("python (pyright-langserver)");
    await expect(warning).toContainText("typescript (tsc)");
    expect(typeof written === "number" && written > 0, "nodes written").toBe(
      true,
    );
    await expect(page.getByTestId("ingest-status")).toContainText(
      `Ingested ${written} nodes`,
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
